//! Docker-like lifecycle commands: `start`, `stop`, `restart` and `down`.
//! They drive the shared core, so they stop and start the same Runs as the
//! app. A background `hold` session keeps what `start` launched alive when
//! no app is open.

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use engine::remote::{Client, shared};
use engine::{AppdError, Id, Origin, Project, ProjectLibrary, RunRegistry, StopPolicy, default_storage_root};

use crate::resolve;
use crate::terminal::Terminal;

const START_WAIT: Duration = Duration::from_secs(15);

pub fn start(library: &ProjectLibrary, query: &str, queries: &[String], terminal: &Terminal) -> Result<(), String> {
    let project = resolve::project(&library.projects(), query)?;
    let requested = resolve_services(&project, queries)?;
    let targets: Vec<Id> = if requested.is_empty() {
        project
            .services
            .iter()
            .filter(|service| !service.is_excluded_from_start_all)
            .map(|service| service.id)
            .collect()
    } else {
        requested.clone()
    };
    if targets.is_empty() {
        return Err(format!("{} has no Services to start.", project.name));
    }
    let storage_root = default_storage_root();
    let live = crate::status::live_runs(&storage_root);
    if let Some(run) = live.iter().find(|run| targets.contains(&run.service_id)) {
        let key = project.service(run.service_id).map(|service| service.key.to_string()).unwrap_or_default();
        return Err(format!("{key} is already running (pid {}).", run.process_group_id));
    }

    let log = storage_root.join("session.log");
    let mut arguments = vec!["hold".to_string(), project.name.to_string()];
    for service_id in &requested {
        if let Some(service) = project.service(*service_id) {
            arguments.push(service.key.to_string());
        }
    }
    let mut child = crate::detached::spawn(&storage_root, &log, &arguments)
        .map_err(|error| format!("Couldn't start Services in {}: {error}", project.name))?;
    let deadline = Instant::now() + START_WAIT;
    let started = loop {
        if let Some(status) =
            child.try_wait().map_err(|error| format!("Couldn't wait for Services in {}: {error}", project.name))?
        {
            if status.success() {
                break true;
            }
            let output = tail(&log, 12);
            let output = if output.is_empty() { String::new() } else { format!("\n{output}") };
            return Err(format!(
                "Couldn't start Services in {} (exit {}).{output}",
                project.name,
                status.code().unwrap_or(1)
            ));
        }
        let live = crate::status::live_runs(&storage_root);
        if targets.iter().all(|service_id| live.iter().any(|run| run.service_id == *service_id)) {
            break true;
        }
        if Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let names: Vec<String> = targets
        .iter()
        .filter_map(|service_id| project.service(*service_id))
        .map(|service| service.key.to_string())
        .collect();
    if started {
        terminal.print(&format!("Started {} in {}.", names.join(", "), project.name));
    } else {
        terminal.print(&format!("Starting {} in {} in the background.", names.join(", "), project.name));
    }
    Ok(())
}

pub fn stop(library: &ProjectLibrary, query: &str, queries: &[String], terminal: &Terminal) -> Result<(), String> {
    let project = resolve::project(&library.projects(), query)?;
    let ids: Vec<Id> = if queries.is_empty() {
        project.services.iter().map(|service| service.id).collect()
    } else {
        resolve_services(&project, queries)?
    };
    if ids.is_empty() {
        return Err(format!("{} has no Services.", project.name));
    }
    let running: HashSet<Id> =
        crate::status::live_runs(&default_storage_root()).into_iter().map(|run| run.service_id).collect();
    stop_selection(library, &project, &ids)?;
    report_stopped(&project, &ids, &running, terminal);
    Ok(())
}

pub fn restart(library: &ProjectLibrary, query: &str, queries: &[String], terminal: &Terminal) -> Result<(), String> {
    let project = resolve::project(&library.projects(), query)?;
    let ids: Vec<Id> = if queries.is_empty() {
        project.services.iter().map(|service| service.id).collect()
    } else {
        resolve_services(&project, queries)?
    };
    if ids.is_empty() {
        return Err(format!("{} has no Services.", project.name));
    }
    stop_selection(library, &project, &ids)?;
    start(library, query, queries, terminal)
}

pub fn down(library: &ProjectLibrary, query: Option<&str>, terminal: &Terminal) -> Result<(), String> {
    let projects: Vec<Project> = match query {
        Some(query) => vec![resolve::project(&library.projects(), query)?],
        None => {
            let projects = library.projects();
            if projects.is_empty() {
                terminal.error("No Projects yet. Add one in appd.");
                return Ok(());
            }
            projects
        }
    };
    for project in &projects {
        let ids: Vec<Id> = project.services.iter().map(|service| service.id).collect();
        if ids.is_empty() {
            continue;
        }
        let running: HashSet<Id> =
            crate::status::live_runs(&default_storage_root()).into_iter().map(|run| run.service_id).collect();
        stop_selection(library, project, &ids)?;
        report_stopped(project, &ids, &running, terminal);
    }
    Ok(())
}

fn resolve_services(project: &Project, queries: &[String]) -> Result<Vec<Id>, String> {
    let mut ids = Vec::new();
    for query in queries {
        let service = resolve::service(project, query)?;
        if !ids.contains(&service.id) {
            ids.push(service.id);
        }
    }
    Ok(ids)
}

fn stop_selection(library: &ProjectLibrary, project: &Project, ids: &[Id]) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("Couldn't start: {error}"))?;
    runtime.block_on(stop_ids(library, project, ids))
}

async fn stop_ids(library: &ProjectLibrary, _project: &Project, ids: &[Id]) -> Result<(), String> {
    let root = default_storage_root();
    match shared::connect(&root, Client::Cli, None).await {
        Ok(remote) => {
            remote.set_projects(library.projects()).await.map_err(|error| error.message())?;
            for service_id in ids {
                remote.stop(*service_id, Origin::Cli).await.map_err(|error| error.message())?;
            }
            Ok(())
        }
        Err(AppdError::CoreUnavailable(_)) => {
            // A foreground `appd up` owns its Runs itself; stop them through
            // their Run records.
            let runs: Vec<_> =
                crate::status::live_runs(&root).into_iter().filter(|run| ids.contains(&run.service_id)).collect();
            if !runs.is_empty() {
                RunRegistry::new(&root).stop_orphans(&runs, StopPolicy::default()).await;
            }
            Ok(())
        }
        Err(error) => Err(error.message()),
    }
}

fn report_stopped(project: &Project, ids: &[Id], running: &HashSet<Id>, terminal: &Terminal) {
    let names: Vec<String> = ids
        .iter()
        .filter(|id| running.contains(id))
        .filter_map(|id| project.service(*id))
        .map(|service| service.key.to_string())
        .collect();
    if names.is_empty() {
        terminal.print(&format!("Nothing was running in {}.", project.name));
    } else {
        terminal.print(&format!("Stopped {} in {}.", names.join(", "), project.name));
    }
}

fn tail(path: &Path, lines: usize) -> String {
    let text = std::fs::read(path).ok().map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}
