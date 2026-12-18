//! `appd ps [project] [-a]`: which Services are running, across every
//! Project or one. Like `docker ps`, only running Services are listed unless
//! `-a` asks for all of them.

use std::collections::HashMap;
use std::time::SystemTime;

use engine::{Orphan, Project, ProjectLibrary, Service, default_storage_root};

use crate::resolve;
use crate::terminal::{Terminal, duration};

pub fn run(library: &ProjectLibrary, query: Option<&str>, all: bool, terminal: &Terminal) -> Result<(), String> {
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
    let live: HashMap<engine::Id, Orphan> =
        crate::status::live_runs(&default_storage_root()).into_iter().map(|run| (run.service_id, run)).collect();
    let header = ["PROJECT", "SERVICE", "STATE", "PORT", "PID", "UP"].map(String::from).to_vec();
    let mut rows = vec![header];
    for project in &projects {
        for service in &project.services {
            let run = live.get(&service.id);
            if !all && run.is_none() {
                continue;
            }
            rows.push(row(project, service, run));
        }
    }
    terminal.table(&rows);
    Ok(())
}

fn row(project: &Project, service: &Service, run: Option<&Orphan>) -> Vec<String> {
    let port = service.port.map(|port| port.to_string()).unwrap_or_default();
    let mut cells = vec![project.name.to_string(), service.key.to_string()];
    match run {
        Some(run) => {
            let up = SystemTime::now().duration_since(run.started_at).unwrap_or_default();
            cells.extend(["running".into(), port, run.process_group_id.to_string(), duration(up)]);
        }
        None => cells.extend(["not running".into(), port]),
    }
    cells
}
