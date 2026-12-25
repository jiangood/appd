//! `appd status [app]`: which Apps are running.
//!
//! The command runs in its own process, so it sees the Runs of every other
//! appd session (the app, an `appd up`) through their Run records:
//! an App is running when a recorded Run's process tree is still alive.
//! That is all another process can know; Starting, Exited or Failed are
//! states of the session that runs the App.

use std::path::Path;
use std::time::SystemTime;

use engine::{App, AppLibrary, Orphan, RunRegistry, default_storage_root};

use crate::resolve;
use crate::terminal::{Terminal, duration};

pub fn run(library: &AppLibrary, query: Option<&str>, terminal: &Terminal) -> Result<(), String> {
    let all_apps = library.apps();
    let apps: Vec<App> = match query {
        Some(query) => vec![resolve::app(&all_apps, query)?.clone()],
        None => all_apps,
    };
    if apps.is_empty() {
        terminal.error("No Apps yet. Add one in appd.");
        return Ok(());
    }
    let runs = live_runs(&default_storage_root());
    let header = ["APP", "STATE", "PORT", "PID", "UP"].map(String::from).to_vec();
    let rows = apps.iter().map(|app| {
        let port = app.port.map(|port| port.to_string()).unwrap_or_default();
        let mut row = vec![app.key.to_string()];
        match runs.iter().find(|run| run.app_id == app.id) {
            Some(run) => {
                let up = SystemTime::now().duration_since(run.started_at).unwrap_or_default();
                row.extend(["running".into(), port, run.process_group_id.to_string(), duration(up)]);
            }
            None => row.extend(["not running".into(), port]),
        }
        row
    });
    terminal.table(&std::iter::once(header).chain(rows).collect::<Vec<_>>());
    Ok(())
}

/// The live Runs of other appd sessions. To a separate process every
/// one of them looks like an Orphan: the Run records can't tell a session
/// that crashed from one that is still running.
pub fn live_runs(storage_root: &Path) -> Vec<Orphan> {
    RunRegistry::new(storage_root).orphans()
}
