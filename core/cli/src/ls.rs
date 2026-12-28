//! `appd ls [app] [--json] [--stats] [--watch]`: every configured App with
//! its state, from the shared core when one is running.

use std::collections::HashMap;
use std::time::{Duration, SystemTime};

use engine::remote::Remote;
use engine::{App, AppRunState, AppStatus, Id, RunStats, run_pid};
use serde_json::{Value, json};

use crate::context::Context;
use crate::resolve;
use crate::signals::Signals;
use crate::terminal::duration;

const WATCH_INTERVAL: Duration = Duration::from_secs(1);

pub fn run(context: &Context, query: Option<&str>, json: bool, stats: bool, watch: bool) -> Result<(), String> {
    let library = context.library()?;
    let apps = library.apps();
    if apps.is_empty() {
        if json {
            print_json(&json!([]), false);
        } else {
            context.terminal().error("No Apps yet. Add one with `appd add`.");
        }
        return Ok(());
    }
    let apps: Vec<App> = match query {
        Some(query) => vec![resolve::app(&apps, query)?.clone()],
        None => apps,
    };
    let remote = context.connect_existing()?;
    let runtime = context.runtime()?;
    runtime.block_on(async {
        let mut signals = if watch {
            Some(Signals::new().map_err(|error| format!("Couldn't watch for Ctrl-C: {error}"))?)
        } else {
            None
        };
        let mut previous: HashMap<Id, RunStats> = HashMap::new();
        loop {
            let rows = collect(context, &apps, remote.as_ref(), stats, &mut previous).await?;
            if json {
                let value = Value::Array(rows.iter().map(Row::json).collect());
                print_json(&value, !watch);
            } else {
                print_table(context, &rows, stats);
            }
            if !watch {
                return Ok(());
            }
            let signals = signals.as_mut().expect("watch has signals");
            tokio::select! {
                _ = signals.next() => return Ok(()),
                _ = tokio::time::sleep(WATCH_INTERVAL) => {}
            }
        }
    })
}

fn print_json(value: &Value, pretty: bool) {
    let text = if pretty { serde_json::to_string_pretty(value) } else { serde_json::to_string(value) }
        .expect("CLI status encodes");
    println!("{text}");
}

struct Row {
    app: App,
    status: AppStatus,
    port: Option<u16>,
    pid: Option<i32>,
    uptime: Option<Duration>,
    stats: Option<RunStats>,
    detail: Vec<String>,
    awaited: Vec<String>,
}

async fn collect(
    context: &Context,
    apps: &[App],
    remote: Option<&Remote>,
    with_stats: bool,
    previous: &mut HashMap<Id, RunStats>,
) -> Result<Vec<Row>, String> {
    let library = context.library().ok();
    let mut rows = Vec::new();
    let mut seen = Vec::new();
    for app in apps {
        let status = match remote {
            Some(remote) => remote.status(app.id),
            None => AppStatus::never_run(app.id),
        };
        let run = status.run.as_ref();
        let port = run.and_then(|run| run.port).or(app.port);
        let pid = run.and_then(|run| run_pid(context.storage_root(), run.id));
        let uptime = run.map(|run| {
            let end = run.ended_at.unwrap_or_else(SystemTime::now);
            end.duration_since(run.started_at).unwrap_or_default()
        });
        let stats = if with_stats {
            match (remote, run.filter(|run| run.ended_at.is_none())) {
                (Some(remote), Some(run)) => {
                    let prior = previous.get(&app.id).cloned();
                    let sample = remote.run_stats(app.id, prior).await.map_err(|error| error.message())?;
                    if let Some(sample) = &sample {
                        previous.insert(app.id, sample.clone());
                        seen.push(app.id);
                    }
                    let _ = run;
                    sample
                }
                _ => None,
            }
        } else {
            None
        };
        let detail = detail_lines(context, &status);
        let awaited: Vec<String> = status
            .awaited_dependencies
            .iter()
            .filter_map(|id| library.and_then(|library| library.app(*id).ok()).map(|app| app.key.to_string()))
            .collect();
        rows.push(Row { app: app.clone(), status, port, pid, uptime, stats, detail, awaited });
    }
    previous.retain(|app_id, _| seen.contains(app_id));
    Ok(rows)
}

fn detail_lines(context: &Context, status: &AppStatus) -> Vec<String> {
    let mut details = Vec::new();
    let library = context.library().ok();
    if status.state == AppRunState::Starting && !status.awaited_dependencies.is_empty() {
        let keys: Vec<String> = status
            .awaited_dependencies
            .iter()
            .filter_map(|id| library.and_then(|library| library.app(*id).ok()).map(|app| app.key.to_string()))
            .collect();
        if !keys.is_empty() {
            details.push(format!("waiting for {}", keys.join(", ")));
        }
    }
    if let Some(run) = &status.run {
        if let Some(change) = &run.port_change {
            details.push(format!("moved from {}", change.configured_port));
        }
        if run.is_port_unresponsive && matches!(status.state, AppRunState::Running | AppRunState::Starting) {
            details.push("port not responding".into());
        }
        if status.is_restart_needed {
            details.push("restart to apply".into());
        }
        if matches!(status.state, AppRunState::Failed | AppRunState::Exited)
            && let Some(reason) = Context::failure_reason(status)
        {
            details.push(reason);
        }
    }
    details
}

fn state_label(state: &AppRunState) -> &'static str {
    match state {
        AppRunState::Stopped => "stopped",
        AppRunState::Starting => "starting",
        AppRunState::Running => "running",
        AppRunState::Stopping => "stopping",
        AppRunState::Exited => "exited",
        AppRunState::Failed => "failed",
    }
}

fn print_table(context: &Context, rows: &[Row], with_stats: bool) {
    let mut header = vec!["APP", "STATE", "PORT", "PID"];
    if with_stats {
        header.extend(["CPU %", "MEM", "PIDS"]);
    }
    header.extend(["UPTIME", "DETAIL"]);
    let mut table = vec![header.into_iter().map(String::from).collect::<Vec<_>>()];
    for row in rows {
        let detail = row.detail.join("; ");
        let uptime = row.uptime.map(duration).unwrap_or_default();
        let cpu = row
            .stats
            .as_ref()
            .and_then(|stats| stats.cpu_percent)
            .map(|percent| format!("{percent:.1}%"))
            .unwrap_or_else(|| "--".into());
        let memory = row.stats.as_ref().map(|stats| memory(stats.memory_bytes)).unwrap_or_else(|| "--".into());
        let processes = row.stats.as_ref().map(|stats| stats.process_count.to_string()).unwrap_or_else(|| "--".into());
        let mut cells = vec![
            row.app.key.to_string(),
            state_label(&row.status.state).to_string(),
            row.port.map(|port| port.to_string()).unwrap_or_default(),
            row.pid.map(|pid| pid.to_string()).unwrap_or_default(),
        ];
        if with_stats {
            cells.extend([cpu, memory, processes]);
        }
        cells.extend([uptime, detail]);
        table.push(cells);
    }
    context.terminal().table(&table);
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

impl Row {
    fn json(&self) -> Value {
        let run = self.status.run.as_ref();
        json!({
            "key": self.app.key.to_string(),
            "state": state_label(&self.status.state),
            "port": self.port,
            "configuredPort": self.app.port,
            "movedFrom": run.and_then(|run| run.port_change.as_ref()).map(|change| change.configured_port),
            "pid": self.pid,
            "uptimeSeconds": self.uptime.map(|uptime| uptime.as_secs()),
            "detail": self.detail.join("; "),
            "failure": run.and_then(|run| run.failure.as_ref()).map(|failure| failure.message()),
            "awaitedDependencies": self.awaited,
            "isRestartNeeded": self.status.is_restart_needed,
            "isPortUnresponsive": run.is_some_and(|run| run.is_port_unresponsive),
            "stats": self.stats.as_ref().map(|stats| json!({
                "cpuPercent": stats.cpu_percent,
                "memoryBytes": stats.memory_bytes,
                "processCount": stats.process_count,
            })),
            "status": self.status,
        })
    }
}
