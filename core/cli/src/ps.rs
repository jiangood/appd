//! `appd ps [app] [-a]`: which Apps are running, or one of them. Like
//! Only running Apps are listed unless `-a` asks for all of them.

use std::collections::HashMap;
use std::time::SystemTime;

use engine::{App, AppLibrary, Orphan, default_storage_root};

use crate::resolve;
use crate::terminal::{Terminal, duration};

pub fn run(library: &AppLibrary, query: Option<&str>, all: bool, terminal: &Terminal) -> Result<(), String> {
    let all_apps = library.apps();
    let apps: Vec<App> = match query {
        Some(query) => vec![resolve::app(&all_apps, query)?.clone()],
        None => {
            if all_apps.is_empty() {
                terminal.error("No Apps yet. Add one in appd.");
                return Ok(());
            }
            all_apps
        }
    };
    let live: HashMap<engine::Id, Orphan> =
        crate::status::live_runs(&default_storage_root()).into_iter().map(|run| (run.app_id, run)).collect();
    let header = ["APP", "STATE", "PORT", "PID", "UP"].map(String::from).to_vec();
    let mut rows = vec![header];
    for app in &apps {
        let run = live.get(&app.id);
        if !all && run.is_none() {
            continue;
        }
        rows.push(row(app, run));
    }
    terminal.table(&rows);
    Ok(())
}

fn row(app: &App, run: Option<&Orphan>) -> Vec<String> {
    let port = app.port.map(|port| port.to_string()).unwrap_or_default();
    let mut cells = vec![app.key.to_string()];
    match run {
        Some(run) => {
            let up = SystemTime::now().duration_since(run.started_at).unwrap_or_default();
            cells.extend(["running".into(), port, run.process_group_id.to_string(), duration(up)]);
        }
        None => cells.extend(["not running".into(), port]),
    }
    cells
}
