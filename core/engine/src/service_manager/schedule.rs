//! Daily scheduled restarts: at each Service's local restart time, restart it
//! if it is Running. Runs inside the core, so it exists only while the core
//! (and the Services) do.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};
use std::time::Duration;

use super::{Inner, ServiceManager};
use crate::output::{OutputChannel, OutputLine};
use crate::platform::{self, LocalTime};
use crate::service_manager::{ServiceState, ServiceStatus};
use crate::{AppdError, Id, Origin};

/// A local minute (year, month, day, hour, minute): one occurrence of a
/// daily restart time.
type Tick = (i32, u32, u32, u32, u32);

/// Runs the scheduler until the ServiceManager is dropped.
pub(super) async fn run(weak: Weak<Inner>) {
    let mut fired: HashMap<Id, Tick> = HashMap::new();
    loop {
        let Some(inner) = weak.upgrade() else { return };
        let Some(now) = platform::local_time() else {
            drop(inner);
            tokio::time::sleep(Duration::from_secs(60)).await;
            continue;
        };
        inner.run_scheduled_restarts(now, &mut fired);
        drop(inner);
        tokio::time::sleep(until_next_minute(now)).await;
    }
}

/// How long to wait before the next local minute starts.
fn until_next_minute(now: LocalTime) -> Duration {
    let seconds = 60u64.saturating_sub(u64::from(now.second));
    Duration::from_secs(seconds.max(1))
}

impl Inner {
    fn run_scheduled_restarts(self: &Arc<Self>, now: LocalTime, fired: &mut HashMap<Id, Tick>) {
        let tick = (now.year, now.month, now.day, now.hour, now.minute);
        let scheduled_time = format!("{:02}:{:02}", now.hour, now.minute);
        let projects = self.library.projects();
        let service_ids: HashSet<Id> =
            projects.iter().flat_map(|project| project.services.iter().map(|service| service.id)).collect();
        fired.retain(|id, _| service_ids.contains(id));
        for service in projects.iter().flat_map(|project| &project.services) {
            if service.restart_time.as_deref() != Some(scheduled_time.as_str()) {
                continue;
            }
            // Each daily occurrence fires at most once, even if the local
            // clock repeats the minute (e.g. a DST change).
            if fired.get(&service.id) == Some(&tick) {
                continue;
            }
            fired.insert(service.id, tick);
            if self.status(service.id).state != ServiceState::Running {
                continue;
            }
            let service_id = service.id;
            let inner = self.clone();
            let time = scheduled_time.clone();
            tokio::spawn(async move {
                let manager = ServiceManager { inner };
                let _ = manager.scheduled_restart(service_id, &time, Origin::Schedule).await;
            });
        }
    }
}

impl ServiceManager {
    /// Restarts the Service in its place in the operation queue, only if it
    /// is Running when its turn comes. A Service that stopped in the meantime
    /// stays stopped; one waiting for a previous operation waits for it.
    async fn scheduled_restart(&self, service_id: Id, time: &str, origin: Origin) -> Result<ServiceStatus, AppdError> {
        let inner = self.inner.clone();
        let time = time.to_string();
        let operation = async move {
            let Ok((project, service)) = inner.library.service(service_id) else {
                return inner.status(service_id);
            };
            let status = inner.status(service_id);
            if status.state != ServiceState::Running {
                return status;
            }
            if let Some(run_id) = status.run.as_ref().map(|run| run.id) {
                let note = OutputLine::new(OutputChannel::Appd, format!("Scheduled restart at {time}"));
                inner.logs.append(&[note], run_id);
            }
            inner.clone().perform_stop(service_id, origin).await;
            if service.dependencies.is_empty() {
                inner.perform_start(service_id, None, origin).await
            } else {
                // Start its Dependencies and wait for them inside this queue
                // slot; Stop can still cancel the pending start meanwhile.
                let Some(token) = inner.lock_and(|inner, state| inner.begin_pending_start(state, service_id)) else {
                    return inner.status(service_id);
                };
                inner.clone().complete_pending_start(service_id, token, project, None, origin, true).await;
                inner.status(service_id)
            }
        };
        Ok(self.inner.serialized(service_id, operation).await)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;
    use crate::{LogStore, NewService, ProjectLibrary, RunRegistry, ServiceEvent, ServiceManagerOptions, StopPolicy};

    #[cfg(windows)]
    const SLEEPER: &str = r#"python -c "import time; time.sleep(1000)""#;
    #[cfg(unix)]
    const SLEEPER: &str = "sleep 1000";

    fn at(hour: u32, minute: u32, second: u32) -> LocalTime {
        LocalTime { year: 2026, month: 12, day: 16, hour, minute, second }
    }

    struct Fixture {
        _root: tempfile::TempDir,
        library: Arc<ProjectLibrary>,
        logs: Arc<LogStore>,
        manager: ServiceManager,
        project_id: Id,
    }

    impl Fixture {
        fn new() -> Fixture {
            let root = tempfile::tempdir().unwrap();
            let folder = root.path().join("project");
            std::fs::create_dir_all(&folder).unwrap();
            let library = Arc::new(ProjectLibrary::open(root.path()).unwrap());
            let logs = Arc::new(LogStore::new(root.path()));
            let project = library
                .add_project("App", crate::Key::new("app").unwrap(), folder.to_str().unwrap(), vec![], Origin::Cli)
                .unwrap();
            let base_environment = if cfg!(windows) {
                std::env::vars().collect::<BTreeMap<_, _>>()
            } else {
                [
                    ("PATH", "/usr/bin:/bin"),
                    ("HOME", std::env::var("HOME").unwrap_or_default().as_str()),
                    ("SHELL", "/bin/sh"),
                ]
                .into_iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect()
            };
            let options = ServiceManagerOptions {
                base_environment,
                grace_period: Duration::from_millis(100),
                port_timeout: Duration::from_secs(10),
                port_probe_interval: Duration::from_millis(50),
                stop_policy: StopPolicy {
                    interrupt_timeout: Duration::from_millis(500),
                    terminate_timeout: Duration::from_millis(500),
                },
            };
            let manager =
                ServiceManager::new(library.clone(), logs.clone(), Arc::new(RunRegistry::new(root.path())), options);
            Fixture { _root: root, library, logs, manager, project_id: project.id }
        }

        fn add(&self, key: &str, restart_time: Option<&str>) -> Id {
            let mut new = NewService::new("Web", crate::Key::new(key).unwrap(), SLEEPER);
            new.restart_time = restart_time.map(String::from);
            self.library.add_service(self.project_id, new, vec![], vec![], Origin::Cli).unwrap().id
        }

        fn trigger(&self, now: LocalTime, fired: &mut HashMap<Id, Tick>) {
            self.manager.inner.run_scheduled_restarts(now, fired);
        }
    }

    async fn wait_for(mut condition: impl FnMut() -> bool) {
        tokio::time::timeout(Duration::from_secs(20), async {
            while !condition() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("condition did not become true in time");
    }

    #[test]
    fn waits_for_the_next_minute_boundary() {
        assert_eq!(until_next_minute(at(3, 0, 0)), Duration::from_secs(60));
        assert_eq!(until_next_minute(at(3, 0, 1)), Duration::from_secs(59));
        assert_eq!(until_next_minute(at(3, 0, 59)), Duration::from_secs(1));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn restarts_a_running_service_at_its_scheduled_time_once() {
        let fixture = Fixture::new();
        let service_id = fixture.add("web", Some("03:00"));
        fixture.manager.start(service_id, None, Origin::MainWindow).await.unwrap();
        wait_for(|| fixture.manager.status(service_id).state == ServiceState::Running).await;
        let first_run = fixture.manager.status(service_id).run.unwrap().id;
        let (_, mut events) = fixture.manager.subscribe();
        let mut fired = HashMap::new();

        fixture.trigger(at(3, 0, 0), &mut fired);
        let mut new_run = None;
        tokio::time::timeout(Duration::from_secs(20), async {
            while let Some(event) = events.recv().await {
                if let ServiceEvent::RunStarted(run) = event
                    && run.service_id == service_id
                    && run.id != first_run
                {
                    new_run = Some(run);
                    break;
                }
            }
        })
        .await
        .expect("the scheduled restart did not start a new Run");
        let new_run = new_run.unwrap();
        assert_eq!(new_run.origin, Origin::Schedule);
        wait_for(|| fixture.manager.status(service_id).state == ServiceState::Running).await;
        assert_ne!(fixture.manager.status(service_id).run.unwrap().id, first_run);

        let old_log = std::fs::read_to_string(fixture.logs.log_file_path(first_run).unwrap()).unwrap();
        assert!(old_log.contains("Scheduled restart at 03:00"), "{old_log}");

        // The same local minute is already spent.
        fixture.trigger(at(3, 0, 0), &mut fired);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(fixture.manager.status(service_id).run.unwrap().id, new_run.id);

        fixture.manager.stop(service_id, Origin::MainWindow).await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn does_not_start_a_service_that_is_not_running() {
        let fixture = Fixture::new();
        let stopped = fixture.add("web", Some("03:00"));
        fixture.trigger(at(3, 0, 0), &mut HashMap::new());
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(fixture.manager.status(stopped).state, ServiceState::Stopped);
        assert_eq!(fixture.manager.status(stopped).run, None);

        let running = fixture.add("worker", Some("04:00"));
        // A different time does not touch it, and the first service at 03:00
        // is still never started.
        fixture.manager.start(running, None, Origin::MainWindow).await.unwrap();
        wait_for(|| fixture.manager.status(running).state == ServiceState::Running).await;
        let run_id = fixture.manager.status(running).run.unwrap().id;
        fixture.trigger(at(3, 0, 0), &mut HashMap::new());
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(fixture.manager.status(running).run.unwrap().id, run_id);
        assert_eq!(fixture.manager.status(stopped).state, ServiceState::Stopped);
        fixture.manager.stop(running, Origin::MainWindow).await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn restarts_a_running_service_with_dependencies_in_place() {
        let fixture = Fixture::new();
        let dependency = fixture.add("database", None);
        let service = fixture.add("api", Some("03:00"));
        fixture
            .library
            .edit_service(
                service,
                crate::ServiceChanges { dependencies: Some(vec![dependency]), ..Default::default() },
                Origin::Cli,
            )
            .unwrap();
        fixture.manager.start(service, None, Origin::MainWindow).await.unwrap();
        wait_for(|| fixture.manager.status(service).state == ServiceState::Running).await;
        let dependency_run = fixture.manager.status(dependency).run.unwrap().id;
        let first_run = fixture.manager.status(service).run.unwrap().id;

        fixture.trigger(at(3, 0, 0), &mut HashMap::new());
        wait_for(|| {
            let status = fixture.manager.status(service);
            status.state == ServiceState::Running && status.run.as_ref().is_some_and(|run| run.id != first_run)
        })
        .await;
        assert_eq!(fixture.manager.status(dependency).run.unwrap().id, dependency_run);

        fixture.manager.stop_all(fixture.project_id, Origin::MainWindow).await.unwrap();
    }
}
