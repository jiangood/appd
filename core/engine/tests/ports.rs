//! Readiness on a Port, `PORT`, detected URLs, Listener attribution and port
//! conflicts, against real processes. Listeners not started by appd are
//! process trees launched directly with `ProcessTree`. The listening process is
//! `nc`, or a Python fixture on Windows (see `commands`).

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::*;
use engine::{
    App, AppManagerOptions, AppRunState, AppdError, LaunchConfiguration, Listener, ListenerKind, ListenerOwner, NewApp,
    Origin, PortChange, PortChangeReason, ProcessTree, StopPolicy, VariableInput,
};

/// The tests' command lines, in the login shell's syntax with `nc`.
#[cfg(unix)]
mod commands {
    use std::path::Path;

    pub const LISTENER_NAME: &str = "nc";
    pub const SLEEPING: &str = "sleep 1000";

    /// Listens on `port` (a number or `$PORT`) until stopped.
    pub fn listening(port: &str) -> String {
        format!("exec nc -lk {port}")
    }

    pub fn listening_after(seconds: f64, port: &str) -> String {
        format!("sleep {seconds}; exec nc -lk {port}")
    }

    pub fn listening_on_ipv6_loopback(port: &str) -> String {
        format!("exec nc -6 -lk ::1 {port}")
    }

    pub fn writing_port_then_sleeping(marker: &Path) -> String {
        format!("echo $PORT > '{}'; exec sleep 1000", marker.display())
    }

    pub const PORT: &str = "$PORT";
}

/// The tests' command lines for cmd.exe, with `fixtures/listen.py`
/// standing in for `nc`. cmd stays the tree's root process, so the Listener
/// is its child, `python.exe`.
#[cfg(windows)]
mod commands {
    use std::path::Path;

    pub const LISTENER_NAME: &str = "python.exe";
    pub const SLEEPING: &str = r#"python -c "import time; time.sleep(1000)""#;

    fn listen_py() -> String {
        format!(r#"python "{}\tests\fixtures\listen.py""#, env!("CARGO_MANIFEST_DIR"))
    }

    /// Listens on `port` (a number or `%PORT%`) until stopped.
    pub fn listening(port: &str) -> String {
        format!("{} {port}", listen_py())
    }

    pub fn listening_after(seconds: f64, port: &str) -> String {
        format!("{} {port} --after {seconds}", listen_py())
    }

    pub fn listening_on_ipv6_loopback(port: &str) -> String {
        format!("{} {port} --ipv6-loopback", listen_py())
    }

    pub fn writing_port_then_sleeping(marker: &Path) -> String {
        format!(
            r#"python -c "import os, time; open(r'{}', 'w', newline='').write(os.environ['PORT'] + '\n'); time.sleep(1000)""#,
            marker.display()
        )
    }

    pub const PORT: &str = "%PORT%";
}

use commands::*;

fn port_options(port_timeout: Duration) -> AppManagerOptions {
    AppManagerOptions { port_timeout, ..test_options() }
}

fn with_port(s: &Apps, raw: &str, command_line: &str, port: Option<u16>, deps: &[&App]) -> App {
    let mut new = NewApp::new(key(raw), command_line);
    new.port = port.map(i64::from);
    s.add(new, vec![], deps.iter().map(|d| d.id).collect())
}

fn nc_app(s: &Apps, raw: &str, port: u16) -> App {
    with_port(s, raw, &listening(PORT), Some(port), &[])
}

/// Starts a process tree listening on `port` that appd doesn't run, in
/// `directory`, and waits until it shows up as a Listener.
async fn listen(s: &Apps, port: u16, directory: &Path, command_line: Option<&str>) -> ProcessTree {
    let default = listening(&port.to_string());
    let command_line = command_line.unwrap_or(&default);
    let configuration = if cfg!(windows) {
        LaunchConfiguration::new(command_line, directory, base_environment())
    } else {
        // No `HOME`, so the login shell reads no profile.
        LaunchConfiguration {
            command_line: command_line.into(),
            working_directory: directory.into(),
            environment: [("PATH".to_string(), "/usr/bin:/bin".to_string())].into(),
            shell: "/bin/sh".into(),
        }
    };
    let quick =
        StopPolicy { interrupt_timeout: Duration::from_millis(500), terminate_timeout: Duration::from_millis(500) };
    let tree = ProcessTree::launch(&configuration, quick).unwrap();
    listener_on(s, port).await;
    tree
}

/// The Listener on `port`, once there is one. Not probed with a connection:
/// `nc` stops listening while it serves one.
async fn listener_on(s: &Apps, port: u16) -> Listener {
    let find = async {
        loop {
            if let Some(listener) = s.manager.listeners().await.into_iter().find(|l| l.ports.contains(&port)) {
                return listener;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(PATIENCE, find).await.expect("no Listener appeared")
}

fn outside(s: &Apps) -> std::path::PathBuf {
    let folder = s.fixture.path().join("elsewhere");
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

// MARK: Readiness

#[tokio::test(flavor = "multi_thread")]
async fn with_a_port_stays_starting_until_the_port_accepts_connections() {
    let s = Apps::new();
    let port = free_port();
    let app = with_port(&s, "web", &listening_after(0.6, PORT), Some(port), &[]);
    let (_, mut events) = s.manager.subscribe();

    let started = Instant::now();
    let status = s.manager.start(app.id, None, Origin::MainWindow).await.unwrap();
    assert_eq!(status.run.unwrap().port, Some(port));
    let seen = statuses_until(&mut events, app.id, |s| s.state == AppRunState::Running).await;

    assert!(started.elapsed() >= Duration::from_millis(600));
    assert_eq!(seen.iter().map(|s| s.state).collect::<Vec<_>>(), [AppRunState::Starting, AppRunState::Running]);
    assert!(!seen.last().unwrap().run.as_ref().unwrap().is_port_unresponsive);
    s.manager.stop(app.id, Origin::MainWindow).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_port_that_never_opens_times_out_to_running_with_a_warning_cleared_once_it_opens() {
    let s = Apps::new();
    let port = free_port();
    // Opens well after the timeout, however slow the machine is.
    let app = with_port(&s, "web", &listening_after(3.0, PORT), Some(port), &[]);
    let manager = s.manager_with(port_options(Duration::from_millis(800)));
    let (_, mut events) = manager.subscribe();
    manager.start(app.id, None, Origin::MainWindow).await.unwrap();

    let seen = statuses_until(&mut events, app.id, |s| {
        s.state == AppRunState::Running && s.run.as_ref().is_some_and(|run| !run.is_port_unresponsive)
    })
    .await;

    assert_eq!(
        seen.iter().map(|s| s.state).collect::<Vec<_>>(),
        [AppRunState::Starting, AppRunState::Running, AppRunState::Running]
    );
    let warnings: Vec<bool> = seen.iter().map(|s| s.run.as_ref().unwrap().is_port_unresponsive).collect();
    assert_eq!(warnings, [false, true, false]);
    manager.stop(app.id, Origin::MainWindow).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_app_listening_on_ipv6_loopback_only_counts_as_accepting() {
    let s = Apps::new();
    let port = free_port();
    let app = with_port(&s, "web", &listening_on_ipv6_loopback(PORT), Some(port), &[]);
    let (_, mut events) = s.manager.subscribe();
    s.manager.start(app.id, None, Origin::MainWindow).await.unwrap();

    let seen = statuses_until(&mut events, app.id, |s| s.state == AppRunState::Running).await;
    assert!(!seen.last().unwrap().run.as_ref().unwrap().is_port_unresponsive);
    s.manager.stop(app.id, Origin::MainWindow).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_command_gets_the_port_as_port_overriding_a_app_variable() {
    let s = Apps::new();
    let marker = s.fixture.path().join("port.txt");
    let port = free_port();
    let mut web = NewApp::new(key("web"), writing_port_then_sleeping(&marker));
    web.port = Some(i64::from(port));
    let app = s.add(web, VariableInput::plain_all([("PORT", "1")]), vec![]);
    s.manager.start(app.id, None, Origin::MainWindow).await.unwrap();
    wait_until(|| std::fs::read_to_string(&marker).is_ok_and(|text| text.ends_with('\n'))).await;

    assert_eq!(std::fs::read_to_string(&marker).unwrap(), format!("{port}\n"));
    s.manager.stop(app.id, Origin::MainWindow).await.unwrap();
}

// MARK: Discovery

#[tokio::test(flavor = "multi_thread")]
async fn discovers_a_listeners_command_ports_and_working_directory_unmanaged_outside_every_project() {
    let s = Apps::new();
    let port = free_port();
    let folder = outside(&s);
    let tree = listen(&s, port, &folder, None).await;

    let listener = listener_on(&s, port).await;
    if cfg!(unix) {
        assert_eq!(listener.pid, tree.pid());
    }
    assert!(listener.name.eq_ignore_ascii_case(LISTENER_NAME), "{}", listener.name);
    assert!(listener.command.ends_with(&format!(" {port}")), "{}", listener.command);
    assert_eq!(listener.ports, [port]);
    let resolved = std::fs::canonicalize(&folder).unwrap();
    let resolved = resolved.to_str().unwrap();
    // Without Windows' `\\?\` prefix for long paths.
    assert_eq!(listener.working_directory.as_deref(), Some(resolved.strip_prefix(r"\\?\").unwrap_or(resolved)));
    assert_eq!(listener.owner, ListenerOwner::Unmanaged);
    assert_eq!(listener.launchd_label, None);
    assert_eq!(listener.kind, ListenerKind::Development);
    tree.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_listener_of_a_run_belongs_to_that_run() {
    let s = Apps::new();
    let port = free_port();
    let app = nc_app(&s, "web", port);
    let (_, mut events) = s.manager.subscribe();
    let status = s.manager.start(app.id, None, Origin::MainWindow).await.unwrap();
    statuses_until(&mut events, app.id, |s| s.state == AppRunState::Running).await;

    let run_id = status.run.unwrap().id;
    assert_eq!(listener_on(&s, port).await.owner, ListenerOwner::Run { app_id: app.id, run_id });
    s.manager.stop(app.id, Origin::MainWindow).await.unwrap();
}

// MARK: Stopping

#[tokio::test(flavor = "multi_thread")]
async fn stopping_a_runs_listener_stops_its_app() {
    let s = Apps::new();
    let port = free_port();
    let app = nc_app(&s, "web", port);
    s.manager.start(app.id, None, Origin::MainWindow).await.unwrap();

    s.manager.stop_listener(&listener_on(&s, port).await, Origin::MainWindow).await.unwrap();

    let status = s.manager.status(app.id);
    assert_eq!(status.state, AppRunState::Stopped);
    assert_eq!(status.run.unwrap().stop_origin, Some(Origin::MainWindow));
}

#[tokio::test(flavor = "multi_thread")]
async fn stops_an_unmanaged_listener() {
    let s = Apps::new();
    let port = free_port();
    let tree = listen(&s, port, &outside(&s), None).await;

    s.manager.stop_listener(&listener_on(&s, port).await, Origin::MainWindow).await.unwrap();

    tokio::time::timeout(PATIENCE, tree.wait_for_exit()).await.unwrap();
    assert!(s.manager.listeners().await.iter().all(|l| !l.ports.contains(&port)));
}

#[tokio::test(flavor = "multi_thread")]
async fn refuses_to_stop_the_app_itself_and_launchd_jobs() {
    let s = Apps::new();
    // This test process listens, so it is a Listener to refuse.
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    let me = listener_on(&s, port).await;
    assert_eq!(s.manager.stop_listener(&me, Origin::MainWindow).await, Err(AppdError::ListenerIsAppd));

    let mut job = me.clone();
    job.pid = 1;
    job.launchd_label = Some("homebrew.mxcl.redis".into());
    assert_eq!(
        s.manager.stop_listener(&job, Origin::MainWindow).await,
        Err(AppdError::ListenerIsLaunchdJob { label: "homebrew.mxcl.redis".into() })
    );
}

// MARK: Port conflicts

#[tokio::test(flavor = "multi_thread")]
async fn a_taken_port_fails_the_start_naming_its_owner() {
    let s = Apps::new();
    let port = free_port();
    let holder = listen(&s, port, &outside(&s), None).await;
    let held_by = listener_on(&s, port).await;
    let app = nc_app(&s, "web", port);

    let status = s.manager.start(app.id, None, Origin::MainWindow).await.unwrap();

    assert_eq!(status.state, AppRunState::Failed);
    let failure = status.run.unwrap().failure.unwrap();
    let AppdError::PortConflict { port: conflict, owner: Some(owner) } = &failure else { panic!("{failure:?}") };
    assert_eq!(*conflict, port);
    assert_eq!(owner.pid, held_by.pid);
    assert_eq!(failure.message(), format!("Port {port} is in use by {} (PID {}).", held_by.name, held_by.pid));
    holder.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_taken_port_fails_the_start_and_the_app_is_not_moved() {
    let s = Apps::new();
    let port = free_port();
    let holder = listen(&s, port, &outside(&s), None).await;
    let app = with_port(&s, "db", &listening(PORT), Some(port), &[]);

    let status = s.manager.start(app.id, None, Origin::MainWindow).await.unwrap();

    assert_eq!(status.state, AppRunState::Failed);
    let owner = listener_on(&s, port).await;
    assert_eq!(status.run.unwrap().failure, Some(AppdError::PortConflict { port, owner: Some(Box::new(owner)) }));
    holder.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_app_with_dependents_is_not_moved() {
    let s = Apps::new();
    let port = free_port();
    let holder = listen(&s, port, &outside(&s), None).await;
    let api = nc_app(&s, "api", port);
    with_port(&s, "web", SLEEPING, None, &[&api]);

    let status = s.manager.start(api.id, None, Origin::MainWindow).await.unwrap();

    assert_eq!(status.state, AppRunState::Failed);
    let owner = listener_on(&s, port).await;
    assert_eq!(status.run.unwrap().failure, Some(AppdError::PortConflict { port, owner: Some(Box::new(owner)) }));
    holder.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_port_held_inside_an_apps_folder_is_not_moved_away_from() {
    let s = Apps::new();
    let port = free_port();
    let holder = listen(&s, port, &s.folder(), None).await;
    let app = nc_app(&s, "web", port);

    let status = s.manager.start(app.id, None, Origin::MainWindow).await.unwrap();

    assert_eq!(status.state, AppRunState::Failed);
    let Some(AppdError::PortConflict { owner: Some(owner), .. }) = status.run.unwrap().failure else { panic!() };
    assert_eq!(owner.owner, ListenerOwner::Unmanaged);
    holder.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_next_free_port_skips_ports_configured_for_other_apps() {
    let s = Apps::new();
    let port = free_port();
    let holder = listen(&s, port, &outside(&s), None).await;
    let app = nc_app(&s, "web", port);
    with_port(&s, "api", SLEEPING, Some(port + 1), &[]);

    assert!(s.manager.next_free_port(app.id).await.unwrap().is_some_and(|free| free > port + 1));

    let status = s.manager.start(app.id, None, Origin::MainWindow).await.unwrap();
    assert_eq!(status.state, AppRunState::Failed);
    holder.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn starts_on_a_requested_port_for_that_run_only() {
    let s = Apps::new();
    let (port, other) = (free_port(), free_port());
    let app = nc_app(&s, "web", port);

    let status = s.manager.start(app.id, Some(other), Origin::MainWindow).await.unwrap();

    let run = status.run.unwrap();
    assert_eq!(run.port, Some(other));
    assert_eq!(run.port_change, Some(PortChange { configured_port: port, reason: PortChangeReason::Requested }));
    s.manager.stop(app.id, Origin::MainWindow).await.unwrap();
    let restarted = s.manager.start(app.id, None, Origin::MainWindow).await.unwrap().run.unwrap();
    assert_eq!(restarted.port, Some(port));
    assert_eq!(restarted.port_change, None);
    s.manager.stop(app.id, Origin::MainWindow).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn in_start_all_a_blocked_app_fails_with_port_conflict_and_its_dependents_with_dependency_failed() {
    let s = Apps::new();
    let port = free_port();
    let holder = listen(&s, port, &outside(&s), None).await;
    let api = nc_app(&s, "api", port);
    let web = with_port(&s, "web", SLEEPING, None, &[&api]);

    s.manager.start_all(Origin::MainWindow).await.unwrap();
    // Start All returns once every start has taken effect.
    wait_until(|| s.manager.status(web.id).state != AppRunState::Starting).await;

    let api_status = s.manager.status(api.id);
    assert_eq!(api_status.state, AppRunState::Failed);
    assert!(matches!(api_status.run.unwrap().failure, Some(AppdError::PortConflict { port: p, .. }) if p == port));
    assert_eq!(s.manager.status(web.id).run.unwrap().failure, Some(AppdError::DependencyFailed(api.key.clone())));
    holder.stop().await;
}
