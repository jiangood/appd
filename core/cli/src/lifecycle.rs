//! Lifecycle commands: `start`, `stop`, `restart` and `down`.
//! They drive the shared core, so they stop and start the same Runs as the
//! app. A background `hold` session keeps what `start` launched alive when
//! no app is open.

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use engine::remote::{Client, shared};
use engine::{App, AppLibrary, AppdError, Id, Origin, RunRegistry, StopPolicy, default_storage_root};

use crate::resolve;
use crate::terminal::Terminal;

const START_WAIT: Duration = Duration::from_secs(15);

pub fn start(library: &AppLibrary, queries: &[String], terminal: &Terminal) -> Result<(), String> {
    let apps = library.apps();
    let requested = resolve_apps(&apps, queries)?;
    if requested.is_empty() {
        let targets: Vec<Id> = apps.iter().filter(|app| !app.is_excluded_from_start_all).map(|app| app.id).collect();
        start_targets(&apps, &targets, true, terminal)
    } else {
        start_targets(&apps, &requested, false, terminal)
    }
}

fn start_targets(apps: &[App], targets: &[Id], use_start_all: bool, terminal: &Terminal) -> Result<(), String> {
    if targets.is_empty() {
        return Err(if apps.is_empty() { "No Apps yet. Add one in appd.".into() } else { "No Apps to start.".into() });
    }
    let storage_root = default_storage_root();
    let live = crate::status::live_runs(&storage_root);
    if let Some(run) = live.iter().find(|run| targets.contains(&run.app_id)) {
        let key = apps.iter().find(|app| app.id == run.app_id).map(|app| app.key.to_string()).unwrap_or_default();
        return Err(format!("{key} is already running (pid {}).", run.process_group_id));
    }

    let log = storage_root.join("session.log");
    let mut arguments = vec!["hold".to_string()];
    if !use_start_all {
        for app_id in targets {
            if let Some(app) = apps.iter().find(|app| app.id == *app_id) {
                arguments.push(app.key.to_string());
            }
        }
    }
    let mut child = crate::detached::spawn(&storage_root, &log, &arguments)
        .map_err(|error| format!("Couldn't start Apps: {error}"))?;
    let deadline = Instant::now() + START_WAIT;
    let started = loop {
        if let Some(status) = child.try_wait().map_err(|error| format!("Couldn't wait for Apps: {error}"))? {
            if status.success() {
                break true;
            }
            let output = tail(&log, 12);
            let output = if output.is_empty() { String::new() } else { format!("\n{output}") };
            return Err(format!("Couldn't start Apps (exit {}).{output}", status.code().unwrap_or(1)));
        }
        let live = crate::status::live_runs(&storage_root);
        if targets.iter().all(|app_id| live.iter().any(|run| run.app_id == *app_id)) {
            break true;
        }
        if Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let names: Vec<String> = targets
        .iter()
        .filter_map(|app_id| apps.iter().find(|app| app.id == *app_id))
        .map(|app| app.key.to_string())
        .collect();
    if started {
        terminal.print(&format!("Started {}.", names.join(", ")));
    } else {
        terminal.print(&format!("Starting {} in the background.", names.join(", ")));
    }
    Ok(())
}

pub fn stop(library: &AppLibrary, queries: &[String], terminal: &Terminal) -> Result<(), String> {
    let apps = library.apps();
    let ids: Vec<Id> =
        if queries.is_empty() { apps.iter().map(|app| app.id).collect() } else { resolve_apps(&apps, queries)? };
    if ids.is_empty() {
        return Err(if apps.is_empty() { "No Apps yet. Add one in appd.".into() } else { "No Apps to stop.".into() });
    }
    let running: HashSet<Id> =
        crate::status::live_runs(&default_storage_root()).into_iter().map(|run| run.app_id).collect();
    stop_selection(library, &ids)?;
    report_stopped(&apps, &ids, &running, terminal);
    Ok(())
}

pub fn restart(library: &AppLibrary, queries: &[String], terminal: &Terminal) -> Result<(), String> {
    let apps = library.apps();
    let ids: Vec<Id> =
        if queries.is_empty() { apps.iter().map(|app| app.id).collect() } else { resolve_apps(&apps, queries)? };
    if ids.is_empty() {
        return Err(if apps.is_empty() { "No Apps yet. Add one in appd.".into() } else { "No Apps to stop.".into() });
    }
    stop_selection(library, &ids)?;
    start_targets(&apps, &ids, false, terminal)
}

pub fn down(library: &AppLibrary, query: Option<&str>, terminal: &Terminal) -> Result<(), String> {
    let apps = library.apps();
    if apps.is_empty() {
        terminal.error("No Apps yet. Add one in appd.");
        return Ok(());
    }
    let ids: Vec<Id> = match query {
        Some(query) => vec![resolve::app(&apps, query)?.id],
        None => apps.iter().map(|app| app.id).collect(),
    };
    let running: HashSet<Id> =
        crate::status::live_runs(&default_storage_root()).into_iter().map(|run| run.app_id).collect();
    stop_selection(library, &ids)?;
    report_stopped(&apps, &ids, &running, terminal);
    Ok(())
}

fn resolve_apps(apps: &[App], queries: &[String]) -> Result<Vec<Id>, String> {
    let mut ids = Vec::new();
    for query in queries {
        let app = resolve::app(apps, query)?;
        if !ids.contains(&app.id) {
            ids.push(app.id);
        }
    }
    Ok(ids)
}

fn stop_selection(library: &AppLibrary, ids: &[Id]) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("Couldn't start: {error}"))?;
    runtime.block_on(stop_ids(library, ids))
}

async fn stop_ids(library: &AppLibrary, ids: &[Id]) -> Result<(), String> {
    let root = default_storage_root();
    match shared::connect(&root, Client::Cli, None).await {
        Ok(remote) => {
            remote.set_library(library.snapshot()).await.map_err(|error| error.message())?;
            for app_id in ids {
                remote.stop(*app_id, Origin::Cli).await.map_err(|error| error.message())?;
            }
            Ok(())
        }
        Err(AppdError::CoreUnavailable(_)) => {
            // A foreground `appd up` owns its Runs itself; stop them through
            // their Run records.
            let runs: Vec<_> =
                crate::status::live_runs(&root).into_iter().filter(|run| ids.contains(&run.app_id)).collect();
            if !runs.is_empty() {
                RunRegistry::new(&root).stop_orphans(&runs, StopPolicy::default()).await;
            }
            Ok(())
        }
        Err(error) => Err(error.message()),
    }
}

fn report_stopped(apps: &[App], ids: &[Id], running: &HashSet<Id>, terminal: &Terminal) {
    let names: Vec<String> = ids
        .iter()
        .filter(|id| running.contains(id))
        .filter_map(|id| apps.iter().find(|app| app.id == *id))
        .map(|app| app.key.to_string())
        .collect();
    if names.is_empty() {
        terminal.print("Nothing was running.");
    } else {
        terminal.print(&format!("Stopped {}.", names.join(", ")));
    }
}

fn tail(path: &Path, lines: usize) -> String {
    let text = std::fs::read(path).ok().map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}
