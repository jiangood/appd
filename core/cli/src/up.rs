//! `appd up [app…]`: runs Apps in the foreground, printing their output,
//! until Ctrl-C (or SIGTERM, or the terminal closing) stops them all, or
//! until every one has ended on its own.
//!
//! The Apps run in this process's own AppManager, so they start in
//! dependency order, move off a taken Port, and stop SIGINT → SIGTERM →
//! SIGKILL exactly as they do in the app.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use engine::{
    AppEvent, AppLibrary, AppManager, AppManagerOptions, AppOutputLine, AppRunState, AppStatus, Id, LogStore, Origin,
    RunRegistry, default_storage_root,
};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::JoinSet;

use crate::logs::prefix_width;
use crate::resolve;
use crate::signals::Signals;
use crate::terminal::Terminal;

/// How long to wait, once Runs have ended, for the last of their output.
/// Only a process that left the Run's process group can hold it up.
const OUTPUT_DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

pub fn run(library: AppLibrary, queries: &[String], terminal: &Terminal) -> Result<ExitCode, String> {
    let apps = library.apps();
    let mut requested: Vec<Id> = Vec::new();
    for query in queries {
        let app = resolve::app(&apps, query)?;
        if !requested.contains(&app.id) {
            requested.push(app.id);
        }
    }
    let included: Vec<Id> = if requested.is_empty() {
        apps.iter().filter(|app| !app.is_excluded_from_start_all).map(|app| app.id).collect()
    } else {
        requested.clone()
    };
    let starting = with_dependencies(&library, included);
    if starting.is_empty() {
        return Err(if apps.is_empty() { "No Apps yet. Add one in appd.".into() } else { "No Apps to start.".into() });
    }

    let storage_root = default_storage_root();
    let registry = Arc::new(RunRegistry::new(&storage_root));
    // Running an App twice would only fight over its Port and its files.
    if let Some(run) = crate::status::live_runs(&storage_root).iter().find(|run| starting.contains(&run.app_id)) {
        let key = apps.iter().find(|app| app.id == run.app_id).map(|app| app.key.to_string()).unwrap_or_default();
        return Err(format!(
            "{key} is already running (pid {}) in another appd session. Stop it there first.",
            run.process_group_id
        ));
    }

    let names: Vec<String> =
        starting.iter().filter_map(|id| apps.iter().find(|app| app.id == *id)).map(|app| app.key.to_string()).collect();
    terminal.error(&format!("Starting {}. Ctrl-C stops them.", names.join(", ")));

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("Couldn't start: {error}"))?;
    let logs = Arc::new(LogStore::new(&storage_root));
    let library = Arc::new(library);
    runtime.block_on(async move {
        let manager = AppManager::new(library.clone(), logs.clone(), registry, AppManagerOptions::default());
        let mut session = Session::new(terminal, &library, &manager, &logs);
        let mut signals = Signals::new().map_err(|error| format!("Couldn't watch for Ctrl-C: {error}"))?;

        let start = {
            let manager = manager.clone();
            tokio::spawn(async move {
                if requested.is_empty() {
                    let _ = manager.start_all(Origin::Cli).await;
                    return;
                }
                let mut starts = JoinSet::new();
                for app_id in requested {
                    let manager = manager.clone();
                    starts.spawn(async move { manager.start(app_id, None, Origin::Cli).await });
                }
                starts.join_all().await;
            })
        };
        let mut start = Some(start);

        let ended_on_its_own = session
            .while_printing(async {
                tokio::select! {
                    _ = signals.next() => false,
                    _ = async {
                        let _ = start.as_mut().unwrap().await;
                        start = None;
                        wait_until_nothing_is_active(&manager, &library).await;
                    } => true,
                }
            })
            .await;

        if !ended_on_its_own {
            terminal.error("Stopping…");
            session
                .while_printing(async {
                    manager.stop_every_run(Origin::Cli).await;
                    // A start that was launching when the stop began may
                    // have launched since; stop that one too.
                    if let Some(start) = start {
                        let _ = start.await;
                        manager.stop_every_run(Origin::Cli).await;
                    }
                })
                .await;
        }
        session.finish().await;
        Ok(if session.has_failure { ExitCode::FAILURE } else { ExitCode::SUCCESS })
    })
}

/// `app_ids` and every App they depend on, directly or not, in
/// dependency order.
pub(crate) fn with_dependencies(library: &AppLibrary, app_ids: Vec<Id>) -> Vec<Id> {
    let included: Vec<Id> = library.with_dependencies(&app_ids).into_iter().collect();
    library.dependency_order(&included)
}

async fn wait_until_nothing_is_active(manager: &AppManager, library: &AppLibrary) {
    while library.apps().iter().any(|app| manager.status(app.id).state.is_active()) {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Prints the Apps' output and state changes while `up` runs.
struct Session<'a> {
    terminal: &'a Terminal,
    library: &'a AppLibrary,
    logs: &'a LogStore,
    width: usize,
    output: UnboundedReceiver<AppOutputLine>,
    events: UnboundedReceiver<AppEvent>,
    /// The last note about each App, so none is printed twice in a row.
    notes: HashMap<Id, Option<String>>,
    runs: Vec<Id>,
    has_failure: bool,
}

impl<'a> Session<'a> {
    fn new(terminal: &'a Terminal, library: &'a AppLibrary, manager: &AppManager, logs: &'a LogStore) -> Session<'a> {
        let apps = library.apps();
        let app_ids: HashSet<Id> = apps.iter().map(|app| app.id).collect();
        let (_, output) = logs.subscribe_to_apps(app_ids);
        let (_, events) = manager.subscribe();
        Session {
            terminal,
            library,
            logs,
            width: prefix_width(&apps),
            output,
            events,
            notes: HashMap::new(),
            runs: Vec::new(),
            has_failure: false,
        }
    }

    /// Awaits `future`, printing output and state changes meanwhile.
    async fn while_printing<F: Future>(&mut self, future: F) -> F::Output {
        tokio::pin!(future);
        loop {
            tokio::select! {
                value = &mut future => return value,
                Some(line) = self.output.recv() => self.print_output(&line),
                Some(event) = self.events.recv() => self.report(event),
            }
        }
    }

    /// Prints what is left once every Run has ended. A Run's last lines (how
    /// it ended) are written after its end is announced, so this waits for
    /// each Run's output to end.
    async fn finish(&mut self) {
        let runs: Vec<Id> = self.runs.clone();
        let logs = self.logs;
        let ended = async {
            for run_id in runs {
                let (_, mut stream) = logs.subscribe_to_run(run_id);
                while stream.recv().await.is_some() {}
            }
        };
        let _ = tokio::time::timeout(OUTPUT_DRAIN_TIMEOUT, self.while_printing(ended)).await;
        while let Ok(line) = self.output.try_recv() {
            self.print_output(&line);
        }
        while let Ok(event) = self.events.try_recv() {
            self.report(event);
        }
    }

    fn prefix(&self, app_id: Id, separator: &str) -> String {
        let key = self.library.app(app_id).map(|app| app.key.to_string()).unwrap_or_else(|_| "?".into());
        format!("{key:<width$} {separator}", width = self.width)
    }

    fn print_output(&self, line: &AppOutputLine) {
        let text = self.terminal.output(&line.line.text);
        let text = if line.line.channel == engine::OutputChannel::Appd { self.terminal.dim(&text) } else { text };
        self.terminal.print(&format!("{} {text}", self.terminal.dim(&self.prefix(line.app_id, "|"))));
    }

    fn report(&mut self, event: AppEvent) {
        match event {
            AppEvent::RunStarted(run) => self.runs.push(run.id),
            AppEvent::RunEnded(_) => {}
            AppEvent::AppStateChanged(status) => {
                // The same state is announced again when its details change
                // (the Dependencies still awaited, a restart becoming needed).
                let note = self.note(&status);
                if self.notes.insert(status.app_id, note.clone()) == Some(note.clone()) {
                    return;
                }
                if let Some(note) = note {
                    let prefix = self.terminal.bold(&self.prefix(status.app_id, "▸"));
                    self.terminal.print(&format!("{prefix} {note}"));
                }
            }
        }
    }

    /// What to say about an App entering its state, if anything. Exits
    /// need nothing: the Run's log already says how it ended.
    fn note(&mut self, status: &AppStatus) -> Option<String> {
        self.library.app(status.app_id).ok()?;
        match status.state {
            AppRunState::Starting if !status.awaited_dependencies.is_empty() => {
                let keys: Vec<String> = status
                    .awaited_dependencies
                    .iter()
                    .filter_map(|id| self.library.app(*id).ok())
                    .map(|dependency| dependency.key.to_string())
                    .collect();
                Some(format!("waiting for {}", keys.join(", ")))
            }
            AppRunState::Running => {
                let run = status.run.as_ref();
                let moved = run
                    .and_then(|run| Some((run.port?, run.port_change.as_ref()?)))
                    .map(|(port, change)| format!(" on port {port} instead of {}", change.configured_port))
                    .unwrap_or_default();
                Some(format!("running{moved}"))
            }
            AppRunState::Failed => {
                self.has_failure = true;
                let run = status.run.as_ref();
                let reason = run
                    .and_then(|run| run.failure.as_ref().map(|failure| failure.message()))
                    .or_else(|| run.and_then(|run| run.termination).map(|termination| termination.summary()))
                    .unwrap_or_else(|| "it ended unexpectedly.".into());
                Some(format!("failed: {reason}"))
            }
            _ => None,
        }
    }
}
