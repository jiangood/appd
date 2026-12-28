//! `start`, `stop` and `restart`: lifecycle commands driving the shared
//! core, so they act on the same Runs as the desktop app. A background
//! `hold` session keeps what `start` launched alive when no app is open.

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use engine::{App, AppLibrary, Id, Origin, RunRegistry, StopPolicy};

use crate::context::Context;
use crate::resolve;

const START_WAIT: Duration = Duration::from_secs(15);

pub fn start(context: &Context, queries: &[String]) -> Result<(), String> {
    let library = context.library()?;
    let apps = library.apps();
    if apps.is_empty() {
        return Err("No Apps yet. Add one with `appd add`.".into());
    }
    let requested = resolve_apps(&apps, queries)?;
    let targets: Vec<Id> =
        if queries.is_empty() { apps.iter().filter(|app| !app.manual).map(|app| app.id).collect() } else { requested };
    start_targets(context, &apps, &targets, queries.is_empty(), "Started", "Starting")
}

pub fn stop(context: &Context, queries: &[String]) -> Result<(), String> {
    let library = context.library()?;
    let apps = library.apps();
    if apps.is_empty() {
        return Err("No Apps yet. Add one with `appd add`.".into());
    }
    let ids: Vec<Id> =
        if queries.is_empty() { apps.iter().map(|app| app.id).collect() } else { resolve_apps(&apps, queries)? };
    if ids.is_empty() {
        return Err("No Apps to stop.".into());
    }
    let running = stop_selected(context, library, &ids)?;
    report_stopped(context, &apps, &ids, &running);
    Ok(())
}

pub fn restart(context: &Context, queries: &[String]) -> Result<(), String> {
    let library = context.library()?;
    let apps = library.apps();
    if apps.is_empty() {
        return Err("No Apps yet. Add one with `appd add`.".into());
    }
    let ids: Vec<Id> =
        if queries.is_empty() { apps.iter().map(|app| app.id).collect() } else { resolve_apps(&apps, queries)? };
    if ids.is_empty() {
        return Err("No Apps to restart.".into());
    }
    stop_selected(context, library, &ids)?;
    start_targets(context, &apps, &ids, false, "Restarted", "Restarting")
}

fn start_targets(
    context: &Context,
    apps: &[App],
    targets: &[Id],
    use_start_all: bool,
    started_verb: &str,
    starting_verb: &str,
) -> Result<(), String> {
    if targets.is_empty() {
        return Err("No Apps to start.".into());
    }
    let storage_root = context.storage_root();
    let live = live_runs(storage_root);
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
    let mut child = crate::detached::spawn(storage_root, &log, &arguments)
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
        let live = live_runs(storage_root);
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
        context.terminal().print(&format!("{started_verb} {}.", names.join(", ")));
    } else {
        context.terminal().print(&format!("{starting_verb} {} in the background.", names.join(", ")));
    }
    Ok(())
}

/// Stops the selected Apps and returns which ones had a live Run.
fn stop_selected(context: &Context, library: &AppLibrary, ids: &[Id]) -> Result<HashSet<Id>, String> {
    if let Some(remote) = context.connect_existing()? {
        let runtime = context.runtime()?;
        return runtime.block_on(async {
            remote.set_library(library.snapshot()).await.map_err(|error| error.message())?;
            let running: HashSet<Id> =
                ids.iter().filter(|app_id| remote.status(**app_id).state.is_active()).copied().collect();
            for app_id in ids {
                remote.stop(*app_id, Origin::Cli).await.map_err(|error| error.message())?;
            }
            Ok(running)
        });
    }
    let storage_root = context.storage_root();
    let orphans: Vec<_> = live_runs(storage_root).into_iter().filter(|orphan| ids.contains(&orphan.app_id)).collect();
    let running: HashSet<Id> = orphans.iter().map(|orphan| orphan.app_id).collect();
    if !orphans.is_empty() {
        let runtime = context.runtime()?;
        runtime.block_on(RunRegistry::new(storage_root).stop_orphans(&orphans, StopPolicy::default()));
    }
    Ok(running)
}

fn live_runs(storage_root: &Path) -> Vec<engine::Orphan> {
    RunRegistry::new(storage_root).orphans()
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

fn report_stopped(context: &Context, apps: &[App], ids: &[Id], running: &HashSet<Id>) {
    let names: Vec<String> = ids
        .iter()
        .filter(|id| running.contains(id))
        .filter_map(|id| apps.iter().find(|app| app.id == *id))
        .map(|app| app.key.to_string())
        .collect();
    if names.is_empty() {
        context.terminal().print("Nothing was running.");
    } else {
        context.terminal().print(&format!("Stopped {}.", names.join(", ")));
    }
}

fn tail(path: &Path, lines: usize) -> String {
    let text = std::fs::read(path).ok().map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}
