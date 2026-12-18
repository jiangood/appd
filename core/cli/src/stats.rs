//! `appd stats [project] [service…]`: CPU and memory use of running
//! Services, like `docker stats`. Samples come from the Run records, so they
//! include Runs started by the app or a foreground `appd up`.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, SystemTime};

use engine::{Id, Project, ProjectLibrary, RunStats, Service, default_storage_root, sample_process_group};

use crate::resolve;
use crate::signals::Signals;
use crate::terminal::{Terminal, duration};

const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);

pub fn run(
    library: &ProjectLibrary,
    query: Option<&str>,
    service_queries: &[String],
    no_stream: bool,
    terminal: &Terminal,
) -> Result<(), String> {
    let targets = select(library, query, service_queries)?;
    let root = default_storage_root();
    let mut previous: HashMap<Id, RunStats> = HashMap::new();

    if no_stream {
        let first = sample(&targets, &root, &mut previous);
        if first.is_empty() {
            terminal.error("No running Services.");
            return Ok(());
        }
        std::thread::sleep(SAMPLE_INTERVAL);
        let rows = sample(&targets, &root, &mut previous);
        print_rows(&rows, terminal);
        return Ok(());
    }

    let initial = sample(&targets, &root, &mut previous);
    if initial.is_empty() {
        terminal.error("No running Services.");
        return Ok(());
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("Couldn't start: {error}"))?;
    runtime.block_on(async {
        let mut signals = Signals::new().map_err(|error| format!("Couldn't watch for Ctrl-C: {error}"))?;
        loop {
            tokio::select! {
                _ = signals.next() => break,
                _ = tokio::time::sleep(SAMPLE_INTERVAL) => {}
            }
            let rows = sample(&targets, &root, &mut previous);
            if rows.is_empty() {
                break;
            }
            print_rows(&rows, terminal);
        }
        Ok::<(), String>(())
    })
}

fn select(
    library: &ProjectLibrary,
    query: Option<&str>,
    service_queries: &[String],
) -> Result<Vec<(Project, Service)>, String> {
    match query {
        Some(query) => {
            let project = resolve::project(&library.projects(), query)?;
            if service_queries.is_empty() {
                return Ok(project.services.iter().cloned().map(|service| (project.clone(), service)).collect());
            }
            let mut seen = HashSet::new();
            let mut targets = Vec::new();
            for query in service_queries {
                let service = resolve::service(&project, query)?;
                if seen.insert(service.id) {
                    targets.push((project.clone(), service.clone()));
                }
            }
            Ok(targets)
        }
        None => {
            if !service_queries.is_empty() {
                return Err("Name a Project before its Services: appd stats <project> [service…].".into());
            }
            Ok(library
                .projects()
                .into_iter()
                .flat_map(|project| {
                    let services = project.services.clone();
                    services.into_iter().map(move |service| (project.clone(), service))
                })
                .collect())
        }
    }
}

struct Row {
    project: String,
    service: String,
    stats: RunStats,
    pid: i32,
    started_at: SystemTime,
}

fn sample(targets: &[(Project, Service)], root: &Path, previous: &mut HashMap<Id, RunStats>) -> Vec<Row> {
    let live: HashMap<Id, engine::Orphan> =
        crate::status::live_runs(root).into_iter().map(|run| (run.service_id, run)).collect();
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    for (project, service) in targets {
        let Some(run) = live.get(&service.id) else { continue };
        let prior = previous.get(&run.run_id).cloned();
        let stats = sample_process_group(run.run_id, run.process_group_id, prior.as_ref());
        previous.insert(run.run_id, stats.clone());
        seen.insert(run.run_id);
        rows.push(Row {
            project: project.name.to_string(),
            service: service.key.to_string(),
            stats,
            pid: run.process_group_id,
            started_at: run.started_at,
        });
    }
    previous.retain(|run_id, _| seen.contains(run_id));
    rows
}

fn print_rows(rows: &[Row], terminal: &Terminal) {
    if rows.is_empty() {
        return;
    }
    let header = ["PROJECT", "SERVICE", "CPU %", "MEM USAGE", "PIDS", "PID", "UPTIME"].map(String::from).to_vec();
    let mut table = vec![header];
    for row in rows {
        let cpu = row.stats.cpu_percent.map(|percent| format!("{percent:.2}%")).unwrap_or_else(|| "--".into());
        let up = SystemTime::now().duration_since(row.started_at).unwrap_or_default();
        table.push(vec![
            row.project.clone(),
            row.service.clone(),
            cpu,
            memory(row.stats.memory_bytes),
            row.stats.process_count.to_string(),
            row.pid.to_string(),
            duration(up),
        ]);
    }
    terminal.table(&table);
}

fn memory(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes}B")
    } else if value >= 100.0 {
        format!("{value:.0}{}", UNITS[unit])
    } else {
        format!("{value:.1}{}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_reads_like_dockers_units() {
        assert_eq!(memory(512), "512B");
        assert_eq!(memory(1536), "1.5KiB");
        assert_eq!(memory(12 * 1024 * 1024 + 300 * 1024), "12.3MiB");
        assert_eq!(memory(1024 * 1024 * 1024), "1.0GiB");
    }
}
