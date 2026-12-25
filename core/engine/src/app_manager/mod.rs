//! Runs Apps: owns each App's state and its at most one active Run.
//!
//! Start, Stop and Restart are safe to call in any state and from anywhere:
//! operations on one App run one at a time, in call order, and each
//! returns the App's status once it has taken effect.
//!
//! State lives behind a mutex that is only ever held for short synchronous
//! sections, never across an `.await`, so state may change while an
//! operation waits.

mod run;
mod schedule;

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::hash::{Hash, Hasher};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, SystemTime};

use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;

pub use run::{AppEvent, AppRunState, AppStatus, PortChange, PortChangeReason, Run};

use crate::listener::{self, Listener, ListenerKind, ListenerOwner};
use crate::logs::LogStore;
use crate::output::{OutputChannel, OutputLine};
use crate::platform::ProcessStartTime;
use crate::process::{LaunchConfiguration, ProcessTree, ProcessTreeExit, RUN_BEFORE_FAILED, StopPolicy, Termination};
use crate::run_registry::RunRegistry;
use crate::run_stats::{self, RunStats};
use crate::{App, AppLibrary, AppLibraryEvent, AppdError, Id, Key, Origin, RunEnvironment};

/// What `cmd.exe` prints to stderr for a command it can't find. `cmd /c`
/// then exits with 1, so the message is the only sign: on an English Windows
/// the sentence is fixed, elsewhere it is translated.
const COMMAND_NOT_RECOGNIZED_TEXT: &str = "is not recognized as an internal or external command";

/// The failure a Run's output line diagnoses, if any. `command_line` is the
/// App's, as launched.
fn diagnosis(line: &OutputLine, command_line: &str) -> Option<AppdError> {
    diagnoses_missing_command(line, command_line).then_some(AppdError::CommandNotFound)
}

/// Whether the line is `cmd.exe` saying it couldn't find the command. It
/// quotes the command it couldn't run, which is the same in every language:
/// `'runtime' 不是内部或外部命令…` or `'runtime' is not recognized…`. The
/// quoted part must be where the command line begins, so no program's own
/// `'text'` line counts.
fn diagnoses_missing_command(line: &OutputLine, command_line: &str) -> bool {
    if !cfg!(windows) || line.channel != OutputChannel::Stderr {
        return false;
    }
    if line.text.contains(COMMAND_NOT_RECOGNIZED_TEXT) {
        return true;
    }
    let Some(after_quote) = line.text.strip_prefix('\'') else {
        return false;
    };
    let Some((quoted, _)) = after_quote.split_once('\'') else {
        return false;
    };
    !quoted.is_empty() && command_line.to_lowercase().starts_with(&quoted.to_lowercase())
}

/// How a AppManager runs Apps.
#[derive(Clone, Debug)]
pub struct AppManagerOptions {
    /// The environment every Run starts from (see `RunEnvironment`). On
    /// Windows, variables put on top of the user's environment, which is read
    /// fresh at every start (`RunEnvironment::base`).
    pub base_environment: BTreeMap<String, String>,
    /// How long a Run without a Port must stay alive in Starting to be Running.
    pub grace_period: Duration,
    /// How long a Run with a Port waits in Starting for the Port to accept
    /// connections before it is Running anyway, with a warning.
    pub port_timeout: Duration,
    /// How often the Port is checked meanwhile.
    pub port_probe_interval: Duration,
    pub stop_policy: StopPolicy,
}

impl Default for AppManagerOptions {
    fn default() -> Self {
        AppManagerOptions {
            base_environment: if cfg!(windows) { BTreeMap::new() } else { RunEnvironment::current() },
            grace_period: Duration::from_millis(1500),
            port_timeout: Duration::from_secs(30),
            port_probe_interval: Duration::from_millis(250),
            stop_policy: StopPolicy::default(),
        }
    }
}

/// Runs Apps. Cheap to clone; every clone is the same manager. Must be
/// created inside a multi-threaded tokio runtime.
#[derive(Clone)]
pub struct AppManager {
    inner: Arc<Inner>,
}

struct Inner {
    library: Arc<AppLibrary>,
    logs: Arc<LogStore>,
    run_registry: Arc<RunRegistry>,
    options: AppManagerOptions,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    statuses: HashMap<Id, AppStatus>,
    /// The process tree of each App's active Run. It outlives the
    /// App's Starting/Running states while leftovers are being cleaned up.
    trees: HashMap<Id, ProcessTree>,
    /// The completion of each App's last queued operation.
    operation_tails: HashMap<Id, oneshot::Receiver<()>>,
    subscribers: Vec<mpsc::UnboundedSender<AppEvent>>,
    /// Apps that are Starting but still waiting for their Dependencies,
    /// with a token identifying that start request.
    pending_starts: HashMap<Id, Id>,
    /// Waiting for the next status update of an App.
    update_waiters: HashMap<Id, Vec<oneshot::Sender<()>>>,
    /// The port of each App's active Run, from launch until its tree has ended.
    run_ports: HashMap<Id, u16>,
    /// The launch configuration each App's latest Run was started with,
    /// hashed (it includes Secret values, so it is never stored or sent).
    launch_fingerprints: HashMap<Id, u64>,
    /// Failures diagnosed from a Run's output (`diagnosis`), the first per Run.
    diagnosed_failures: HashMap<Id, AppdError>,
}

#[derive(Clone)]
enum DependencyOutcome {
    Satisfied,
    Failed(Key),
    Stopped,
}

type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

impl AppManager {
    pub fn new(
        library: Arc<AppLibrary>,
        logs: Arc<LogStore>,
        run_registry: Arc<RunRegistry>,
        options: AppManagerOptions,
    ) -> AppManager {
        let mut events = library.events();
        let inner = Arc::new(Inner { library, logs, run_registry, options, state: Mutex::new(State::default()) });
        // Marks live Runs whose configuration changed. Weak, so the manager
        // can be dropped while the library lives on.
        let weak: Weak<Inner> = Arc::downgrade(&inner);
        tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                let Some(inner) = weak.upgrade() else { return };
                if let AppLibraryEvent::AppUpdated { app, .. } = event {
                    inner.configuration_changed(&app).await;
                }
            }
        });
        // Daily scheduled restarts, while the manager lives.
        tokio::spawn(schedule::run(Arc::downgrade(&inner)));
        AppManager { inner }
    }

    // MARK: Observing

    pub fn status(&self, app_id: Id) -> AppStatus {
        self.inner.status(app_id)
    }

    /// The status of every App that has run, plus a stream of every
    /// change after that snapshot. Taking both at once means no change falls
    /// between them.
    pub fn subscribe(&self) -> (HashMap<Id, AppStatus>, mpsc::UnboundedReceiver<AppEvent>) {
        let mut state = self.inner.lock();
        let (sender, receiver) = mpsc::unbounded_channel();
        state.subscribers.push(sender);
        (state.statuses.clone(), receiver)
    }

    // MARK: Lifecycle

    /// Starts a Run unless one is Starting or Running. If the App is
    /// Stopping, waits for that to finish first. A Run that cannot launch
    /// leaves the App Failed, with the reason in `run.failure`.
    ///
    /// Dependencies that are not Running or Exited are started first, and the
    /// App stays Starting until they are. If one Fails, the App Fails
    /// with `DependencyFailed`; if one is stopped meanwhile, it ends Stopped.
    ///
    /// An App with a Port whose Port is taken Fails with `PortConflict`.
    ///
    /// `on_port`: start on this port instead of the App's Port, for this
    /// Run only. Ignored for an App without a Port.
    pub async fn start(&self, app_id: Id, on_port: Option<u16>, origin: Origin) -> Result<AppStatus, AppdError> {
        let app = self.inner.library.app(app_id)?;
        if on_port == Some(0) {
            return Err(AppdError::InvalidPort(0));
        }
        let inner = &self.inner;
        if app.dependencies.is_empty() {
            let operation = { inner.clone() }.perform_start(app_id, on_port, origin);
            return Ok(inner.serialized(app_id, operation).await);
        }
        inner.clone().start_with_dependencies(app_id, on_port, origin).await;
        Ok(inner.status(app_id))
    }

    /// Stops the active Run, if any, and returns once its whole process tree
    /// has ended. A requested stop always ends Stopped, including a start
    /// still waiting for its Dependencies, and an App that already Exited
    /// or Failed (which is how that outcome is dismissed).
    pub async fn stop(&self, app_id: Id, origin: Origin) -> Result<AppStatus, AppdError> {
        self.inner.library.app(app_id)?;
        if self.inner.lock_and(|inner, state| inner.cancel_pending_start(state, app_id)) {
            return Ok(self.inner.status(app_id));
        }
        let operation = self.inner.clone().perform_stop(app_id, origin);
        Ok(self.inner.serialized(app_id, operation).await)
    }

    /// Stops the active Run, if any, then starts a new one (with its
    /// Dependencies, like `start`). Dependents are left alone.
    pub async fn restart(&self, app_id: Id, origin: Origin) -> Result<AppStatus, AppdError> {
        let app = self.inner.library.app(app_id)?;
        let is_pending = self.inner.lock().pending_starts.contains_key(&app_id);
        if app.dependencies.is_empty() && !is_pending {
            let inner = self.inner.clone();
            let operation = async move {
                inner.clone().perform_stop(app_id, origin).await;
                inner.perform_start(app_id, None, origin).await
            };
            return Ok(self.inner.serialized(app_id, operation).await);
        }
        self.stop(app_id, origin).await?;
        self.start(app_id, None, origin).await
    }

    /// Starts every App except those excluded from Start All, each after
    /// its Dependencies. Returns once every start has taken effect (launched,
    /// Failed, or cancelled).
    pub async fn start_all(&self, origin: Origin) -> Result<(), AppdError> {
        let apps = self.inner.library.apps();
        let app_ids: Vec<Id> = apps.iter().filter(|app| !app.is_excluded_from_start_all).map(|app| app.id).collect();
        // Mark every App Starting before any of them checks its
        // Dependencies, so none mistakes an earlier Run's Exited for this one.
        let begun: Vec<(Id, Id)> = self.inner.lock_and(|inner, state| {
            app_ids.iter().filter_map(|&id| inner.begin_pending_start(state, id).map(|token| (id, token))).collect()
        });
        let mut starts = JoinSet::new();
        for &(app_id, token) in &begun {
            let operation = self.inner.clone().complete_pending_start(app_id, token, None, origin, false);
            starts.spawn(operation);
        }
        for &app_id in &app_ids {
            if !begun.iter().any(|(id, _)| *id == app_id) {
                starts.spawn(self.inner.clone().start_with_dependencies(app_id, None, origin));
            }
        }
        starts.join_all().await;
        Ok(())
    }

    /// Stops every App, each after the Apps that depend on it. Starts still
    /// waiting for their Dependencies are cancelled.
    pub async fn stop_all(&self, origin: Origin) -> Result<(), AppdError> {
        let apps = self.inner.library.apps();
        self.inner.lock_and(|inner, state| {
            for app in &apps {
                inner.cancel_pending_start(state, app.id);
            }
        });
        let all: Vec<Id> = apps.iter().map(|app| app.id).collect();
        let mut stopped: HashMap<Id, watch::Receiver<bool>> = HashMap::new();
        let mut stops = JoinSet::new();
        for app_id in self.inner.library.dependency_order(&all).into_iter().rev() {
            let dependents: Vec<watch::Receiver<bool>> = self
                .inner
                .library
                .dependents(app_id)
                .iter()
                .filter_map(|dependent| stopped.get(&dependent.id).cloned())
                .collect();
            let (done, receiver) = watch::channel(false);
            stopped.insert(app_id, receiver);
            let inner = self.inner.clone();
            stops.spawn(async move {
                for mut dependent in dependents {
                    let _ = dependent.wait_for(|done| *done).await;
                }
                let operation = inner.clone().perform_stop(app_id, origin);
                inner.serialized(app_id, operation).await;
                done.send_replace(true);
            });
        }
        stops.join_all().await;
        Ok(())
    }

    /// Stops every live process tree in parallel, e.g. before quitting.
    /// Returns once all of them have ended.
    pub async fn stop_every_run(&self, origin: Origin) {
        let app_ids: Vec<Id> = self.inner.lock_and(|inner, state| {
            let pending: Vec<Id> = state.pending_starts.keys().copied().collect();
            for app_id in pending {
                inner.cancel_pending_start(state, app_id);
            }
            state.trees.keys().copied().collect()
        });
        let mut stops = JoinSet::new();
        for app_id in app_ids {
            let operation = self.inner.clone().perform_stop_for_quit(app_id, origin);
            stops.spawn(self.inner.serialized(app_id, operation));
        }
        stops.join_all().await;
    }

    // MARK: Listeners

    /// Every Listener on this machine, by first port, attributed to the Run
    /// whose process tree it is in, else to no one.
    pub async fn listeners(&self) -> Vec<Listener> {
        self.inner.listeners().await
    }

    /// Stops a Listener and returns once it has ended. One that belongs to a
    /// Run stops that App. Any other gets SIGINT → SIGTERM → SIGKILL on
    /// its process group (or, if the group is led by a session leader such as
    /// a terminal's shell, on its process and descendants). appd itself,
    /// launchd jobs are refused.
    pub async fn stop_listener(&self, listener: &Listener, origin: Origin) -> Result<(), AppdError> {
        if let ListenerOwner::Run { app_id, run_id } = listener.owner {
            if self.inner.status(app_id).run.is_some_and(|run| run.id == run_id) {
                self.stop(app_id, origin).await?;
            }
            return Ok(());
        }
        if let Some(reason) = listener.reason_not_stoppable() {
            return Err(reason);
        }
        listener::stop_listener(listener, self.inner.options.stop_policy).await;
        Ok(())
    }

    // MARK: Stats

    /// What the App's active Run uses now: its processes, memory and,
    /// given the previous sample of the same Run, its CPU use since then.
    /// `None` if the App has no active Run. Nothing is sampled between
    /// calls: a client asks again (every second or two) while it shows them.
    pub async fn run_stats(&self, app_id: Id, previous: Option<RunStats>) -> Result<Option<RunStats>, AppdError> {
        self.inner.library.app(app_id)?;
        let active = self.inner.lock_and(|_, state| {
            let run = state.statuses.get(&app_id)?.run.as_ref().filter(|run| run.ended_at.is_none())?;
            let tree = state.trees.get(&app_id).filter(|tree| tree.exit().is_none())?;
            Some((run.id, tree.clone()))
        });
        let Some((run_id, tree)) = active else { return Ok(None) };
        let (usage, sampled_at) = tokio::task::spawn_blocking(move || (tree.usage(), run_stats::sampling_clock()))
            .await
            .expect("sampling a process tree panicked");
        Ok(Some(RunStats::new(run_id, usage, sampled_at, previous.as_ref())))
    }

    /// The port a start of the App would move to if its Port were taken:
    /// the first free port above it, up to +100, that is not another
    /// App's Port. `None` if the App has no Port or none is free.
    pub async fn next_free_port(&self, app_id: Id) -> Result<Option<u16>, AppdError> {
        let app = self.inner.library.app(app_id)?;
        let Some(port) = app.port else { return Ok(None) };
        let listeners = self.inner.listeners().await;
        Ok(self.inner.next_free_port(port, app_id, &listeners).await)
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_and<T>(&self, body: impl FnOnce(&Inner, &mut State) -> T) -> T {
        body(self, &mut self.lock())
    }

    fn status(&self, app_id: Id) -> AppStatus {
        status_in(&self.lock(), app_id)
    }

    /// Runs `operation` after the App's previously queued ones. The
    /// place in the queue is taken when this is called, not when the result
    /// is awaited; the operation runs to completion even if the caller stops
    /// waiting.
    fn serialized<T: Send + 'static>(
        &self,
        app_id: Id,
        operation: impl Future<Output = T> + Send + 'static,
    ) -> impl Future<Output = T> + Send + 'static {
        let (done, tail) = oneshot::channel();
        let previous = self.lock().operation_tails.insert(app_id, tail);
        let task = tokio::spawn(async move {
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            let result = operation.await;
            let _ = done.send(());
            result
        });
        async move { task.await.expect("an App operation panicked") }
    }

    /// Waits while `condition` holds for the App's status. The check and
    /// the wait are registered together, so no update falls between them.
    async fn wait_while(&self, app_id: Id, condition: impl Fn(&AppStatus) -> bool) {
        loop {
            let update = {
                let mut state = self.lock();
                if !condition(&status_in(&state, app_id)) {
                    return;
                }
                next_update(&mut state, app_id)
            };
            let _ = update.await;
        }
    }

    // MARK: Listeners

    async fn listeners(&self) -> Vec<Listener> {
        let (processes, jobs) = tokio::task::spawn_blocking(listener::scan).await.unwrap_or_default();
        let runs: Vec<(ProcessTree, Id, Id)> = self.lock_and(|_, state| {
            state
                .trees
                .iter()
                .filter_map(|(app_id, tree)| {
                    let run_id = state.statuses.get(app_id)?.run.as_ref()?.id;
                    Some((tree.clone(), *app_id, run_id))
                })
                .collect()
        });
        let mut listeners: Vec<Listener> = processes
            .into_iter()
            .map(|process| {
                let run = runs.iter().find(|(tree, _, _)| tree.contains(&process));
                let owner = if let Some(&(_, app_id, run_id)) = run {
                    ListenerOwner::Run { app_id, run_id }
                } else {
                    ListenerOwner::Unmanaged
                };
                let launchd_label = jobs.get(&process.pid).or_else(|| jobs.get(&process.process_group_id)).cloned();
                let kind = ListenerKind::of(process.executable_path.as_deref(), launchd_label.as_deref(), owner);
                Listener {
                    pid: process.pid,
                    process_group_id: process.process_group_id,
                    name: process.name,
                    command: process.command,
                    executable_path: process.executable_path,
                    ports: process.ports,
                    working_directory: process.working_directory,
                    owner,
                    launchd_label,
                    kind,
                    start_time: process.start_time,
                }
            })
            .collect();
        listeners.sort_by_key(|listener| (listener.ports.first().copied().unwrap_or(0), listener.pid));
        listeners
    }

    /// The port a Run of `app` gets, and why it is not the Port if it isn't.
    async fn port_for_run(
        &self,
        app: &App,
        configured_port: u16,
        requested_port: Option<u16>,
    ) -> Result<(u16, Option<PortChange>), AppdError> {
        let listeners = self.listeners().await;
        if let Some(requested) = requested_port {
            let (is_taken, holder) = self.holder(requested, app.id, &listeners).await;
            if is_taken {
                return Err(AppdError::PortConflict { port: requested, owner: holder.map(Box::new) });
            }
            let change = (requested != configured_port)
                .then_some(PortChange { configured_port, reason: PortChangeReason::Requested });
            return Ok((requested, change));
        }
        let (is_taken, holder) = self.holder(configured_port, app.id, &listeners).await;
        if is_taken {
            return Err(AppdError::PortConflict { port: configured_port, owner: holder.map(Box::new) });
        }
        Ok((configured_port, None))
    }

    /// Whether `port` is taken, and by which Listener if appd can see it.
    async fn holder(&self, port: u16, app_id: Id, listeners: &[Listener]) -> (bool, Option<Listener>) {
        if let Some(listener) = listeners.iter().find(|listener| listener.ports.contains(&port)) {
            return (true, Some(listener.clone()));
        }
        // Another Run launched on it that isn't listening yet.
        let launched = self.lock().run_ports.iter().any(|(id, run_port)| *id != app_id && *run_port == port);
        if launched {
            return (true, None);
        }
        (crate::port_probe::is_accepting(port).await, None)
    }

    async fn next_free_port(&self, port: u16, app_id: Id, listeners: &[Listener]) -> Option<u16> {
        if port == u16::MAX {
            return None;
        }
        let mut taken: HashSet<u16> =
            self.library.apps().iter().filter(|app| app.id != app_id).filter_map(|app| app.port).collect();
        taken.extend(listeners.iter().flat_map(|listener| listener.ports.iter().copied()));
        taken.extend(self.lock().run_ports.iter().filter(|(id, _)| **id != app_id).map(|(_, port)| *port));
        let last = port.saturating_add(100);
        for candidate in port + 1..=last {
            if !taken.contains(&candidate) && !crate::port_probe::is_accepting(candidate).await {
                return Some(candidate);
            }
        }
        None
    }

    // MARK: Dependencies

    fn start_with_dependencies(
        self: Arc<Self>,
        app_id: Id,
        requested_port: Option<u16>,
        origin: Origin,
    ) -> BoxFuture<()> {
        Box::pin(async move {
            self.wait_while(app_id, |status| status.state == AppRunState::Stopping).await;
            let Some(token) = self.lock_and(|inner, state| inner.begin_pending_start(state, app_id)) else {
                return;
            };
            self.complete_pending_start(app_id, token, requested_port, origin, false).await;
        })
    }

    /// Marks the App Starting, waiting for its Dependencies. Returns
    /// `None` if it is already Starting, Running or Stopping.
    fn begin_pending_start(&self, state: &mut State, app_id: Id) -> Option<Id> {
        let mut status = status_in(state, app_id);
        if status.state.is_active() || state.pending_starts.contains_key(&app_id) {
            return None;
        }
        let token = Id::new();
        state.pending_starts.insert(app_id, token);
        status.state = AppRunState::Starting;
        update(state, status);
        Some(token)
    }

    /// Waits for the Dependencies of a pending start, then launches its Run
    /// unless the start was cancelled meanwhile.
    fn complete_pending_start(
        self: Arc<Self>,
        app_id: Id,
        token: Id,
        requested_port: Option<u16>,
        origin: Origin,
        inside_operation: bool,
    ) -> BoxFuture<()> {
        Box::pin(async move {
            let dependencies = self.library.app(app_id).map(|app| app.dependencies).unwrap_or_default();
            self.lock_and(|_, state| {
                if state.pending_starts.get(&app_id) == Some(&token) {
                    let mut status = status_in(state, app_id);
                    status.awaited_dependencies = dependencies.clone();
                    update(state, status);
                }
            });
            let mut waits = JoinSet::new();
            for dependency in dependencies {
                let inner = self.clone();
                waits.spawn(async move {
                    let outcome = inner.clone().await_dependency(dependency, origin).await;
                    inner.lock_and(|_, state| {
                        if state.pending_starts.get(&app_id) == Some(&token) {
                            let mut status = status_in(state, app_id);
                            status.awaited_dependencies.retain(|id| *id != dependency);
                            update(state, status);
                        }
                    });
                    outcome
                });
            }
            let outcomes = waits.join_all().await;

            let failed = outcomes.iter().find_map(|outcome| match outcome {
                DependencyOutcome::Failed(key) => Some(key.clone()),
                _ => None,
            });
            let stopped = outcomes.iter().any(|outcome| matches!(outcome, DependencyOutcome::Stopped));
            let should_launch = self.lock_and(|inner, state| {
                if state.pending_starts.get(&app_id) != Some(&token) {
                    return false;
                }
                if let Some(key) = failed {
                    state.pending_starts.remove(&app_id);
                    record_failed_launch(state, app_id, origin, AppdError::DependencyFailed(key));
                    return false;
                }
                if stopped {
                    inner.cancel_pending_start(state, app_id);
                    return false;
                }
                true
            });
            if should_launch {
                if inside_operation {
                    self.clone().launch_pending_start(app_id, token, requested_port, origin).await;
                } else {
                    let operation = self.clone().launch_pending_start(app_id, token, requested_port, origin);
                    self.serialized(app_id, operation).await;
                }
            }
        })
    }

    async fn launch_pending_start(
        self: Arc<Self>,
        app_id: Id,
        token: Id,
        requested_port: Option<u16>,
        origin: Origin,
    ) -> AppStatus {
        // Leftovers of the previous Run end while the App is still pending.
        self.wait_for_active_run_to_end(app_id).await;
        let is_current = self.lock_and(|_, state| {
            let is_current = state.pending_starts.get(&app_id) == Some(&token);
            if is_current {
                state.pending_starts.remove(&app_id);
            }
            is_current
        });
        if !is_current {
            return self.status(app_id);
        }
        self.launch(app_id, requested_port, origin).await
    }

    /// Waits until a Dependency is Running or Exited, starting it if needed.
    fn await_dependency(self: Arc<Self>, app_id: Id, origin: Origin) -> BoxFuture<DependencyOutcome> {
        Box::pin(async move {
            // A removed Dependency no longer holds anything up.
            let Some(key) = self.library.app(app_id).ok().map(|app| app.key) else {
                return DependencyOutcome::Satisfied;
            };
            // Once the Dependency is (being) started for us, its ending Failed
            // or Stopped is final; before that, it is a state to start it from.
            let mut is_engaged = false;
            loop {
                enum Next {
                    Done(DependencyOutcome),
                    Wait(oneshot::Receiver<()>),
                    Start(Id),
                }
                let next = self.lock_and(|inner, state| match status_in(state, app_id).state {
                    AppRunState::Running | AppRunState::Exited => Next::Done(DependencyOutcome::Satisfied),
                    AppRunState::Starting => {
                        is_engaged = true;
                        Next::Wait(next_update(state, app_id))
                    }
                    AppRunState::Stopping => Next::Wait(next_update(state, app_id)),
                    AppRunState::Failed if is_engaged => Next::Done(DependencyOutcome::Failed(key.clone())),
                    AppRunState::Stopped if is_engaged => Next::Done(DependencyOutcome::Stopped),
                    AppRunState::Stopped | AppRunState::Failed => {
                        is_engaged = true;
                        match inner.begin_pending_start(state, app_id) {
                            Some(token) => Next::Start(token),
                            None => Next::Wait(next_update(state, app_id)),
                        }
                    }
                });
                match next {
                    Next::Done(outcome) => return outcome,
                    Next::Wait(update) => {
                        let _ = update.await;
                    }
                    Next::Start(token) => {
                        let operation = self.clone().complete_pending_start(app_id, token, None, origin, false);
                        tokio::spawn(operation);
                    }
                }
            }
        })
    }

    /// Ends a start that is still waiting for its Dependencies as Stopped.
    /// Returns whether there was one.
    fn cancel_pending_start(&self, state: &mut State, app_id: Id) -> bool {
        if state.pending_starts.remove(&app_id).is_none() {
            return false;
        }
        let mut status = status_in(state, app_id);
        status.state = AppRunState::Stopped;
        status.awaited_dependencies.clear();
        update(state, status);
        true
    }

    // MARK: Operations

    async fn perform_start(self: Arc<Self>, app_id: Id, requested_port: Option<u16>, origin: Origin) -> AppStatus {
        let status = self.status(app_id);
        if matches!(status.state, AppRunState::Starting | AppRunState::Running) {
            return status;
        }
        self.launch(app_id, requested_port, origin).await
    }

    /// Launches a new Run once the previous one has fully ended.
    async fn launch(self: Arc<Self>, app_id: Id, requested_port: Option<u16>, origin: Origin) -> AppStatus {
        // A Run that ended on its own may still be stopping its leftovers.
        self.wait_for_active_run_to_end(app_id).await;

        let mut run = Run::new(app_id, origin);
        let mut launch_notes: Vec<String> = Vec::new();
        let launched: Result<(ProcessTree, String), AppdError> = async {
            let app = self.library.app(app_id)?;
            let variables = self.library.resolved_variables(app_id)?;
            let fingerprint = launch_fingerprint(&app, &variables);
            self.lock().launch_fingerprints.insert(app_id, fingerprint);
            if let Some(port) = app.port {
                let (port, change) = self.port_for_run(&app, port, requested_port).await?;
                (run.port, run.port_change) = (Some(port), change);
            }
            let environment =
                RunEnvironment::merged(&RunEnvironment::base(&self.options.base_environment), &variables, run.port);
            let working_directory = app.working_directory();
            let mut configuration =
                LaunchConfiguration::new(app.command_line.clone(), working_directory.clone(), environment);
            if let Some(run_before) = &app.run_before {
                launch_notes.push(format!("Run before: {run_before}"));
                configuration = configuration.running_first(run_before);
            }
            let tree = ProcessTree::launch(&configuration, self.options.stop_policy)?;
            Ok((tree, app.command_line.clone()))
        }
        .await;
        let (tree, command_line) = match launched {
            Ok(launched) => launched,
            Err(failure) => {
                self.lock_and(|_, state| record_failed_launch(state, app_id, origin, failure));
                return self.status(app_id);
            }
        };

        self.lock_and(|_, state| {
            state.trees.insert(app_id, tree.clone());
            match run.port {
                Some(port) => state.run_ports.insert(app_id, port),
                None => state.run_ports.remove(&app_id),
            };
        });
        if let Some(start_time) = ProcessStartTime::of(tree.pid()) {
            self.run_registry.record(run.id, app_id, run.started_at, tree.pid(), start_time);
        }
        self.logs.begin_run(run.id, app_id);
        if let (Some(port), Some(change)) = (run.port, &run.port_change) {
            launch_notes.insert(0, log_note_for_port(port, change));
        }
        if !launch_notes.is_empty() {
            let notes: Vec<OutputLine> =
                launch_notes.into_iter().map(|note| OutputLine::new(OutputChannel::Appd, note)).collect();
            self.logs.append(&notes, run.id);
        }
        self.lock_and(|_, state| {
            broadcast(state, AppEvent::RunStarted(run.clone()));
            update(
                state,
                AppStatus {
                    app_id,
                    state: AppRunState::Starting,
                    run: Some(run.clone()),
                    awaited_dependencies: Vec::new(),
                    is_restart_needed: false,
                },
            );
        });

        let run_id = run.id;
        tokio::spawn(self.clone().follow_output(app_id, run_id, tree.clone(), command_line));
        match run.port {
            Some(port) => {
                tokio::spawn(self.clone().watch_port(port, app_id, run_id));
            }
            None => {
                let inner = self.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(inner.options.grace_period).await;
                    inner.lock_and(|_, state| {
                        let mut status = status_in(state, app_id);
                        if is_run(&status, run_id) && status.state == AppRunState::Starting {
                            status.state = AppRunState::Running;
                            update(state, status);
                        }
                    });
                });
            }
        }
        let inner = self.clone();
        tokio::spawn(async move {
            let termination = tree.wait_for_shell_exit().await;
            inner.shell_exited(app_id, run_id, termination);
            let exit = tree.wait_for_exit().await;
            inner.run_ended(app_id, run_id, exit);
        });
        self.status(app_id)
    }

    /// Logs the Run's output, watching it for errors that explain a failure
    /// (`diagnosis`), then how it ended.
    async fn follow_output(self: Arc<Self>, app_id: Id, run_id: Id, tree: ProcessTree, command_line: String) {
        let mut has_diagnosed_failure = false;
        while let Some(mut lines) = tree.next_output().await {
            for line in &mut lines {
                if let Some(note) = run_before_failure_note(line) {
                    *line = OutputLine::new(OutputChannel::Appd, note);
                }
            }
            self.logs.append(&lines, run_id);
            for line in lines.iter().filter(|line| line.channel != OutputChannel::Appd) {
                if !has_diagnosed_failure && let Some(failure) = diagnosis(line, &command_line) {
                    has_diagnosed_failure = true;
                    self.failure_diagnosed(app_id, run_id, failure);
                }
            }
        }
        let exit = tree.wait_for_exit().await;
        let notes: Vec<OutputLine> =
            log_notes(&exit).into_iter().map(|note| OutputLine::new(OutputChannel::Appd, note)).collect();
        self.logs.append(&notes, run_id);
        self.logs.end_run(run_id);
    }

    async fn perform_stop(self: Arc<Self>, app_id: Id, origin: Origin) -> AppStatus {
        let target = self.lock_and(|_, state| {
            let mut status = status_in(state, app_id);
            if matches!(status.state, AppRunState::Exited | AppRunState::Failed) {
                return state.trees.get(&app_id).map(|tree| (tree.clone(), None));
            }
            if !matches!(status.state, AppRunState::Starting | AppRunState::Running) {
                return None;
            }
            let tree = state.trees.get(&app_id)?.clone();
            let run_id = status.run.as_ref()?.id;
            status.state = AppRunState::Stopping;
            if let Some(run) = &mut status.run {
                run.stop_origin = Some(origin);
            }
            update(state, status);
            Some((tree, Some(run_id)))
        });
        if let Some((tree, run_id)) = target {
            let exit = tree.stop().await;
            if let Some(run_id) = run_id {
                self.run_ended(app_id, run_id, exit);
                return self.status(app_id);
            }
            // The Run already Exited or Failed; only its leftovers were still alive.
            let run_id = self.lock_and(|_, state| Some(state.statuses.get(&app_id)?.run.as_ref()?.id));
            if let Some(run_id) = run_id {
                self.run_ended(app_id, run_id, exit);
            }
        }
        self.dismiss_ended_run(app_id);
        self.status(app_id)
    }

    /// A stop requested after the Run ended on its own (Exited or Failed)
    /// still ends Stopped: it is how the user dismisses that outcome. The
    /// Run, its failure and its logs are kept.
    fn dismiss_ended_run(&self, app_id: Id) {
        self.lock_and(|_, state| {
            let mut status = status_in(state, app_id);
            if !matches!(status.state, AppRunState::Exited | AppRunState::Failed) || state.trees.contains_key(&app_id) {
                return;
            }
            status.state = AppRunState::Stopped;
            update(state, status);
        });
    }

    /// Like `perform_stop`, but also ends a Run whose shell already exited and
    /// whose leftovers are still being cleaned up.
    async fn perform_stop_for_quit(self: Arc<Self>, app_id: Id, origin: Origin) -> AppStatus {
        let state = self.status(app_id).state;
        if matches!(state, AppRunState::Starting | AppRunState::Running) {
            return self.perform_stop(app_id, origin).await;
        }
        let target = self.lock_and(|_, state| {
            let tree = state.trees.get(&app_id)?.clone();
            Some((tree, state.statuses.get(&app_id)?.run.as_ref()?.id))
        });
        let Some((tree, run_id)) = target else { return self.status(app_id) };
        let exit = tree.stop().await;
        self.run_ended(app_id, run_id, exit);
        self.status(app_id)
    }

    async fn wait_for_active_run_to_end(&self, app_id: Id) {
        let target = self.lock_and(|_, state| {
            let tree = state.trees.get(&app_id)?.clone();
            Some((tree, state.statuses.get(&app_id)?.run.as_ref()?.id))
        });
        let Some((tree, run_id)) = target else { return };
        let exit = tree.wait_for_exit().await;
        self.run_ended(app_id, run_id, exit);
    }

    // MARK: Restart to apply

    /// Marks each live Run whose launch configuration changed.
    async fn configuration_changed(&self, app: &App) {
        let launched = self.lock_and(|_, state| {
            if !state.trees.contains_key(&app.id) {
                return None;
            }
            let fingerprint = *state.launch_fingerprints.get(&app.id)?;
            Some((fingerprint, state.statuses.get(&app.id)?.run.as_ref()?.id))
        });
        let Some((launched, run_id)) = launched else { return };
        // A Secret that can't be read any more is a change, too.
        let current = self.library.resolved_variables(app.id).ok().map(|variables| launch_fingerprint(app, &variables));
        self.lock_and(|_, state| {
            let mut status = status_in(state, app.id);
            if !is_run(&status, run_id) || !matches!(status.state, AppRunState::Starting | AppRunState::Running) {
                return;
            }
            status.is_restart_needed = current != Some(launched);
            update(state, status);
        });
    }

    // MARK: Transitions

    /// Keeps a Run Starting until its Port accepts connections. After the
    /// timeout it is Running with `is_port_unresponsive`, and the Port is still
    /// watched so the warning clears once it opens.
    async fn watch_port(self: Arc<Self>, port: u16, app_id: Id, run_id: Id) {
        let deadline = Instant::now() + self.options.port_timeout;
        loop {
            let status = self.status(app_id);
            if !is_run(&status, run_id) || !matches!(status.state, AppRunState::Starting | AppRunState::Running) {
                return;
            }
            if crate::port_probe::is_accepting(port).await {
                self.lock_and(|_, state| {
                    let mut status = status_in(state, app_id);
                    if is_run(&status, run_id) && matches!(status.state, AppRunState::Starting | AppRunState::Running) {
                        status.state = AppRunState::Running;
                        if let Some(run) = &mut status.run {
                            run.is_port_unresponsive = false;
                        }
                        update(state, status);
                    }
                });
                return;
            }
            if Instant::now() >= deadline {
                self.lock_and(|_, state| {
                    let mut status = status_in(state, app_id);
                    if is_run(&status, run_id) && status.state == AppRunState::Starting {
                        status.state = AppRunState::Running;
                        if let Some(run) = &mut status.run {
                            run.is_port_unresponsive = true;
                        }
                        update(state, status);
                    }
                });
            }
            tokio::time::sleep(self.options.port_probe_interval).await;
        }
    }

    /// The Run printed an error that explains a failure (e.g. a missing
    /// command). If it fails (or already has), that is the reason given.
    fn failure_diagnosed(&self, app_id: Id, run_id: Id, failure: AppdError) {
        self.lock_and(|_, state| {
            let mut status = status_in(state, app_id);
            let Some(run) = &mut status.run else { return };
            if run.id != run_id {
                return;
            }
            if run.ended_at.is_none() {
                state.diagnosed_failures.insert(run_id, failure.clone());
            }
            if status.state != AppRunState::Failed || run.failure.is_some() {
                return;
            }
            run.failure = Some(failure);
            update(state, status);
        });
    }

    /// The shell exited: the App is no longer up, even if leftovers in its
    /// process group are still being stopped.
    fn shell_exited(&self, app_id: Id, run_id: Id, termination: Termination) {
        self.lock_and(|_, state| {
            let mut status = status_in(state, app_id);
            if !status.run.as_ref().is_some_and(|run| run.id == run_id && run.ended_at.is_none()) {
                return;
            }
            status.state = state_after_ending(status.state, termination);
            let failure = if status.state == AppRunState::Failed {
                failure_of(state, run_id, Some(termination))
            } else {
                termination.launch_error()
            };
            if let Some(run) = &mut status.run {
                run.termination = Some(termination);
                run.failure = failure;
            }
            update(state, status);
        });
    }

    /// The whole process tree has ended. Safe to call more than once per Run.
    fn run_ended(&self, app_id: Id, run_id: Id, exit: ProcessTreeExit) {
        self.lock_and(|inner, state| {
            let mut status = status_in(state, app_id);
            let mut run = status.run.clone().filter(|run| run.id == run_id && run.ended_at.is_none())?;
            run.ended_at = Some(SystemTime::now());
            run.termination = Some(exit.termination);
            run.was_force_killed = exit.was_force_killed();
            // A pending start stays Starting while the previous Run's leftovers end.
            if !state.pending_starts.contains_key(&app_id) {
                status.state = state_after_ending(status.state, exit.termination);
            }
            run.failure = if status.state == AppRunState::Failed {
                failure_of(state, run_id, Some(exit.termination))
            } else {
                exit.termination.launch_error()
            };
            state.diagnosed_failures.remove(&run_id);
            status.run = Some(run.clone());
            state.trees.remove(&app_id);
            state.run_ports.remove(&app_id);
            // Before anyone hears of the end, so no one finds the record of an ended Run.
            inner.run_registry.remove(run_id);
            update(state, status);
            broadcast(state, AppEvent::RunEnded(run));
            Some(())
        });
    }
}

// MARK: State helpers (called with the state locked)

fn status_in(state: &State, app_id: Id) -> AppStatus {
    state.statuses.get(&app_id).cloned().unwrap_or_else(|| AppStatus::never_run(app_id))
}

fn is_run(status: &AppStatus, run_id: Id) -> bool {
    status.run.as_ref().is_some_and(|run| run.id == run_id)
}

/// A receiver that completes at the App's next status update.
fn next_update(state: &mut State, app_id: Id) -> oneshot::Receiver<()> {
    let (sender, receiver) = oneshot::channel();
    state.update_waiters.entry(app_id).or_default().push(sender);
    receiver
}

/// Stores `status`, broadcasting `AppStateChanged` if its state, Run,
/// awaited Dependencies, Port warning, detected URL, failure or restart need changed.
fn update(state: &mut State, mut status: AppStatus) {
    if !matches!(status.state, AppRunState::Starting | AppRunState::Running) {
        status.is_restart_needed = false;
    }
    let app_id = status.app_id;
    let previous = state.statuses.get(&app_id);
    let run_field = |status: Option<&AppStatus>| {
        status.and_then(|status| status.run.as_ref()).map(|run| (run.id, run.is_port_unresponsive, run.failure.clone()))
    };
    let changed = previous.is_none_or(|previous| {
        previous.state != status.state
            || previous.awaited_dependencies != status.awaited_dependencies
            || previous.is_restart_needed != status.is_restart_needed
    }) || run_field(previous) != run_field(Some(&status));
    if changed {
        broadcast(state, AppEvent::AppStateChanged(status.clone()));
    }
    state.statuses.insert(app_id, status);
    for waiter in state.update_waiters.remove(&app_id).unwrap_or_default() {
        let _ = waiter.send(());
    }
}

fn broadcast(state: &mut State, event: AppEvent) {
    state.subscribers.retain(|subscriber| subscriber.send(event.clone()).is_ok());
}

/// Records a Run that could not be launched at all, leaving the App Failed.
fn record_failed_launch(state: &mut State, app_id: Id, origin: Origin, failure: AppdError) {
    let mut run = Run::new(app_id, origin);
    run.failure = Some(failure);
    run.ended_at = Some(SystemTime::now());
    broadcast(state, AppEvent::RunStarted(run.clone()));
    update(
        state,
        AppStatus {
            app_id,
            state: AppRunState::Failed,
            run: Some(run.clone()),
            awaited_dependencies: Vec::new(),
            is_restart_needed: false,
        },
    );
    broadcast(state, AppEvent::RunEnded(run));
}

/// Why a Run that ended with `termination` failed, if there is a typed reason.
fn failure_of(state: &State, run_id: Id, termination: Option<Termination>) -> Option<AppdError> {
    termination
        .and_then(|termination| termination.launch_error())
        .or_else(|| state.diagnosed_failures.get(&run_id).cloned())
}

/// The state an App moves to when its command ends while in `state`.
fn state_after_ending(state: AppRunState, termination: Termination) -> AppRunState {
    match state {
        AppRunState::Stopping => AppRunState::Stopped,
        // A one-shot command (e.g. a migration) may finish within Starting.
        AppRunState::Starting | AppRunState::Running => {
            if termination == (Termination::Exited { code: 0 }) {
                AppRunState::Exited
            } else {
                AppRunState::Failed
            }
        }
        other => other,
    }
}

fn launch_fingerprint(app: &App, variables: &BTreeMap<String, String>) -> u64 {
    let mut hasher = DefaultHasher::new();
    app.command_line.hash(&mut hasher);
    app.working_directory().hash(&mut hasher);
    variables.hash(&mut hasher);
    app.port.hash(&mut hasher);
    app.run_before.hash(&mut hasher);
    hasher.finish()
}

/// The note that replaces the line the shell prints when a Run before
/// fails (see `LaunchConfiguration::running_first`).
fn run_before_failure_note(line: &OutputLine) -> Option<String> {
    if line.channel != OutputChannel::Stderr {
        return None;
    }
    let code = line.text.trim().strip_prefix(RUN_BEFORE_FAILED)?.trim();
    Some(match code {
        "" => "Run before failed, so the command didn’t run".to_string(),
        "0" => "Run before ended the shell, so the command didn’t run".to_string(),
        code => format!("Run before failed with exit code {code}, so the command didn’t run"),
    })
}

/// What appd writes into a Run's log when it starts on another port.
fn log_note_for_port(port: u16, change: &PortChange) -> String {
    match &change.reason {
        PortChangeReason::PortInUse { holder: Some(holder) } => format!(
            "Port {} is in use by {} (PID {}): starting on port {port} instead",
            change.configured_port, holder.name, holder.pid
        ),
        PortChangeReason::PortInUse { holder: None } => {
            format!("Port {} is in use: starting on port {port} instead", change.configured_port)
        }
        PortChangeReason::Requested => {
            format!("Starting on port {port} instead of {}, as requested", change.configured_port)
        }
    }
}

/// What appd writes into a Run's log once it has ended.
fn log_notes(exit: &ProcessTreeExit) -> Vec<String> {
    let mut notes = Vec::new();
    if exit.was_force_killed() {
        notes.push("Force-killed: the process group did not stop in time".to_string());
    }
    notes.push(exit.termination.summary());
    notes
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    use super::*;

    #[test]
    #[cfg(windows)]
    fn a_missing_command_is_diagnosed_in_any_language() {
        let chinese = OutputLine::new(OutputChannel::Stderr, "'runtime' 不是内部或外部命令，也不是可运行的程序");
        assert_eq!(diagnosis(&chinese, "runtime/python/python.exe main.py"), Some(AppdError::CommandNotFound));
        let english =
            OutputLine::new(OutputChannel::Stderr, "'nope' is not recognized as an internal or external command");
        assert_eq!(diagnosis(&english, "nope"), Some(AppdError::CommandNotFound));
    }

    #[test]
    #[cfg(windows)]
    fn a_programs_own_quoted_text_is_not_a_missing_command() {
        let other = OutputLine::new(OutputChannel::Stderr, "'text' is not a number");
        assert_eq!(diagnosis(&other, "python -c \"print('text')\""), None);
        let stdout = OutputLine::new(OutputChannel::Stdout, "'nope' is missing");
        assert_eq!(diagnosis(&stdout, "nope"), None);
    }
}
