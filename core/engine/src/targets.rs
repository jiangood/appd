//! Where each App runs, behind one interface. Each Execution Target is an
//! App manager in this process, or a core elsewhere driven through a
//! [`Remote`]: the shared core on this machine (`remote::shared`), a core
//! inside a WSL distro. A remote one is connected the first time something
//! needs it, or by `connect`. A client reaches them all the same way.
//!
//! The client keeps the one `AppLibrary`. Each connected core is sent the
//! Apps that run there whenever they change and before every start, Secret
//! values included. The statuses and events of every target are merged, so a
//! client observes them as it would one `AppManager`.
//!
//! When another client of a core says it saved the configuration
//! (`announce_library_saved`), the library reads it again from disk, so its
//! Apps change here as they would after an edit in this client.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::task::Poll;
use std::time::SystemTime;

use tokio::sync::mpsc;
use tokio::task::JoinSet;

use crate::remote::Remote;
use crate::{
    App, AppEvent, AppLibrary, AppManager, AppManagerOptions, AppOutputLine, AppRunState, AppScanner, AppStatus,
    AppSuggestion, AppdError, ExecutionTarget, Id, LibrarySnapshot, Listener, LogStore, Origin, Orphan, OutputLine,
    RunRegistry, RunStats,
};

/// A connection being made to the core, e.g. `Remote::spawn(…)`.
pub type Connecting = Pin<Box<dyn Future<Output = Result<Remote, AppdError>> + Send>>;

/// How this client reaches an Execution Target.
pub enum Link {
    /// Through the App manager in this process.
    InProcess,
    /// Through the core, once this connects.
    Remote(Connecting),
    /// Not from here: calls fail with `TargetUnavailable(reason)`.
    Unavailable(String),
}

/// Says how to reach a target. Asked again whenever a target isn't connected,
/// so a core that was lost is started anew.
pub type Launcher = Box<dyn Fn(&ExecutionTarget) -> Link + Send + Sync>;

/// Orphans that a core found as it connected: Runs of an earlier
/// session there that ended unexpectedly.
#[derive(Clone, Debug)]
pub struct FoundOrphans {
    pub target: ExecutionTarget,
    pub orphans: Vec<Orphan>,
}

/// Every Execution Target, as one App manager. Cheap to clone. Must be
/// used inside a tokio runtime.
#[derive(Clone)]
pub struct Targets {
    inner: Arc<Inner>,
}

struct Inner {
    library: Arc<AppLibrary>,
    launcher: Launcher,
    /// This process's App manager, made the first time the launcher
    /// says a target is reached in-process.
    local: OnceLock<Local>,
    root: PathBuf,
    options: AppManagerOptions,
    slots: Mutex<HashMap<ExecutionTarget, Arc<Slot>>>,
    /// Locked before `hub` whenever both are.
    feeds: Mutex<Vec<Feed>>,
    hub: Mutex<Hub>,
    next_source: AtomicU64,
}

struct Local {
    manager: AppManager,
    logs: Arc<LogStore>,
    runs: Arc<RunRegistry>,
}

/// One target's connection.
#[derive(Default)]
struct Slot {
    remote: Mutex<Option<Remote>>,
    /// Held while connecting, so a target is connected once at a time.
    connecting: tokio::sync::Mutex<()>,
    /// Held while sending Apps, so they arrive in the order they were read.
    sending: tokio::sync::Mutex<()>,
}

impl Slot {
    fn connected(&self) -> Option<Remote> {
        let remote = self.remote.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        remote.as_ref().filter(|remote| remote.is_connected()).cloned()
    }
}

/// A target's events on their way to the hub. A task moves them as they
/// come, and every read of the hub takes those already delivered, so it
/// reflects what a target had sent by the time a call to it returned.
struct Feed {
    source: u64,
    events: mpsc::UnboundedReceiver<AppEvent>,
}

/// The merged statuses, and who hears about them.
#[derive(Default)]
struct Hub {
    statuses: HashMap<Id, AppStatus>,
    /// The connection each status came from, so losing one fails only its Runs.
    sources: HashMap<Id, u64>,
    subscribers: Vec<mpsc::UnboundedSender<AppEvent>>,
    orphan_subscribers: Vec<mpsc::UnboundedSender<FoundOrphans>>,
}

/// What a call reaches.
enum Reached<'a> {
    Local(&'a Local),
    Remote(Remote),
}

const LOST: &str = "the connection to the core closed";

impl Targets {
    /// Asks `launcher` how to reach each target. Runs in this process keep
    /// their logs and records in `root`.
    pub fn open(library: Arc<AppLibrary>, root: &Path, options: AppManagerOptions, launcher: Launcher) -> Targets {
        let mut library_events = library.events();
        let inner = Arc::new(Inner {
            library,
            launcher,
            local: OnceLock::new(),
            root: root.to_path_buf(),
            options,
            slots: Mutex::new(HashMap::new()),
            feeds: Mutex::new(Vec::new()),
            hub: Mutex::new(Hub::default()),
            next_source: AtomicU64::new(0),
        });

        // Sends changed Apps to every connected target, so a Run there
        // shows "Restart to apply" as one here does.
        let weak = Arc::downgrade(&inner);
        tokio::spawn(async move {
            while library_events.recv().await.is_some() {
                while library_events.try_recv().is_ok() {}
                let Some(inner) = weak.upgrade() else { return };
                for (target, remote) in inner.connected() {
                    let _ = inner.send_library(&target, &remote).await;
                }
            }
        });
        Targets { inner }
    }

    pub fn library(&self) -> &Arc<AppLibrary> {
        &self.inner.library
    }

    /// Connects to `target` now rather than when something first needs it,
    /// e.g. this machine's shared core at launch, so the Runs it already
    /// has show at once.
    pub async fn connect(&self, target: &ExecutionTarget) -> Result<(), AppdError> {
        self.inner.reach(target, false).await.map(|_| ())
    }

    /// Tells the other clients of this machine's shared core, an open app
    /// among them, that this one saved the configuration, so they read it
    /// again. Nothing to tell when this machine's Apps run in this process.
    pub async fn announce_library_saved(&self, origin: Origin) -> Result<(), AppdError> {
        match self.inner.reach(&ExecutionTarget::ThisMachine, false).await? {
            Reached::Local(_) => Ok(()),
            Reached::Remote(remote) => remote.announce_library_saved(origin).await,
        }
    }

    // MARK: Observing

    pub fn status(&self, app_id: Id) -> AppStatus {
        let hub = self.inner.current_hub();
        hub.statuses.get(&app_id).cloned().unwrap_or_else(|| AppStatus::never_run(app_id))
    }

    /// The status of every App that has run on any target, plus a stream
    /// of every change after that snapshot.
    pub fn subscribe(&self) -> (HashMap<Id, AppStatus>, mpsc::UnboundedReceiver<AppEvent>) {
        let mut hub = self.inner.current_hub();
        let (sender, receiver) = mpsc::unbounded_channel();
        hub.subscribers.push(sender);
        (hub.statuses.clone(), receiver)
    }

    /// The Orphans each core finds as it connects.
    pub fn found_orphans(&self) -> mpsc::UnboundedReceiver<FoundOrphans> {
        let (sender, receiver) = mpsc::unbounded_channel();
        self.inner.hub().orphan_subscribers.push(sender);
        receiver
    }

    // MARK: Lifecycle, as `AppManager`

    pub async fn start(&self, app_id: Id, on_port: Option<u16>, origin: Origin) -> Result<AppStatus, AppdError> {
        match self.inner.reach_app(app_id, true).await? {
            Reached::Local(local) => local.manager.start(app_id, on_port, origin).await,
            Reached::Remote(remote) => remote.start(app_id, on_port, origin).await,
        }
    }

    pub async fn stop(&self, app_id: Id, origin: Origin) -> Result<AppStatus, AppdError> {
        match self.inner.reach_app(app_id, false).await? {
            Reached::Local(local) => local.manager.stop(app_id, origin).await,
            Reached::Remote(remote) => remote.stop(app_id, origin).await,
        }
    }

    pub async fn restart(&self, app_id: Id, origin: Origin) -> Result<AppStatus, AppdError> {
        match self.inner.reach_app(app_id, true).await? {
            Reached::Local(local) => local.manager.restart(app_id, origin).await,
            Reached::Remote(remote) => remote.restart(app_id, origin).await,
        }
    }

    pub async fn start_all(&self, origin: Origin) -> Result<(), AppdError> {
        let mut targets: Vec<ExecutionTarget> =
            self.inner.library.apps().into_iter().map(|app| app.execution_target).collect();
        if targets.is_empty() {
            targets.push(ExecutionTarget::ThisMachine);
        }
        targets.sort_by_key(|target| target.is_this_machine());
        targets.dedup();
        for target in targets {
            match self.inner.reach(&target, true).await? {
                Reached::Local(local) => local.manager.start_all(origin).await?,
                Reached::Remote(remote) => remote.start_all(origin).await?,
            }
        }
        Ok(())
    }

    pub async fn stop_all(&self, origin: Origin) -> Result<(), AppdError> {
        let mut targets: Vec<ExecutionTarget> =
            self.inner.library.apps().into_iter().map(|app| app.execution_target).collect();
        if targets.is_empty() {
            targets.push(ExecutionTarget::ThisMachine);
        }
        targets.sort_by_key(|target| target.is_this_machine());
        targets.dedup();
        for target in targets {
            match self.inner.reach(&target, false).await? {
                Reached::Local(local) => local.manager.stop_all(origin).await?,
                Reached::Remote(remote) => remote.stop_all(origin).await?,
            }
        }
        Ok(())
    }

    /// Stops every Run on this machine and on every connected target, e.g.
    /// before quitting. Returns once all of them have ended, or their
    /// connection was lost.
    pub async fn stop_every_run(&self, origin: Origin) {
        let mut stops = JoinSet::new();
        for (_, remote) in self.inner.connected() {
            stops.spawn(async move {
                let _ = remote.stop_every_run(origin).await;
            });
        }
        if let Some(local) = self.inner.local.get() {
            local.manager.stop_every_run(origin).await;
        }
        stops.join_all().await;
    }

    /// Asks this machine's shared core to exit as soon as no client is
    /// connected, instead of after its idle time: the app is about to quit
    /// to install an update, and the version it relaunches should start a
    /// core of its own rather than reach this one. Nothing to do when the
    /// core isn't connected, or runs in this process.
    pub async fn retire_shared_core(&self) {
        let shared = self.inner.connected().into_iter().find(|(target, _)| *target == ExecutionTarget::ThisMachine);
        if let Some((_, remote)) = shared {
            let _ = remote.retire().await;
        }
    }

    // MARK: Listeners

    /// The Listeners of this machine and of every connected target, each
    /// with where it is. A target that can't be reached adds none.
    pub async fn listeners(&self) -> Vec<(ExecutionTarget, Listener)> {
        let mut found = Vec::new();
        let mut targets = vec![ExecutionTarget::ThisMachine];
        let connected = self.inner.connected().into_iter().map(|(target, _)| target);
        targets.extend(connected.filter(|target| !target.is_this_machine()));
        for target in targets {
            let listeners = match self.inner.reach(&target, false).await {
                Ok(Reached::Local(local)) => local.manager.listeners().await,
                Ok(Reached::Remote(remote)) => remote.listeners().await.unwrap_or_default(),
                Err(_) => Vec::new(),
            };
            found.extend(listeners.into_iter().map(|listener| (target.clone(), listener)));
        }
        found
    }

    /// Stops a Listener on `target`, as `AppManager::stop_listener`.
    pub async fn stop_listener(
        &self,
        target: &ExecutionTarget,
        listener: &Listener,
        origin: Origin,
    ) -> Result<(), AppdError> {
        match self.inner.reach(target, false).await? {
            Reached::Local(local) => local.manager.stop_listener(listener, origin).await,
            Reached::Remote(remote) => remote.stop_listener(listener, origin).await,
        }
    }

    pub async fn next_free_port(&self, app_id: Id) -> Result<Option<u16>, AppdError> {
        match self.inner.reach_app(app_id, false).await? {
            Reached::Local(local) => local.manager.next_free_port(app_id).await,
            Reached::Remote(remote) => remote.next_free_port(app_id).await,
        }
    }

    // MARK: Stats

    /// What the App's active Run uses, as `AppManager::run_stats`,
    /// measured where it runs: a WSL distro's processes only its own
    /// The core can see.
    pub async fn run_stats(&self, app_id: Id, previous: Option<RunStats>) -> Result<Option<RunStats>, AppdError> {
        match self.inner.reach_app(app_id, false).await? {
            Reached::Local(local) => local.manager.run_stats(app_id, previous).await,
            Reached::Remote(remote) => remote.run_stats(app_id, previous).await,
        }
    }

    // MARK: Orphans

    /// This machine's Orphans, as `RunRegistry::orphans`, if its Apps
    /// run in this process: call it at launch, before anything starts.
    /// Remote targets, the shared core included, report theirs through
    /// `found_orphans` as they connect.
    pub fn orphans(&self) -> Vec<Orphan> {
        match (self.inner.launcher)(&ExecutionTarget::ThisMachine) {
            Link::InProcess => self.inner.local().runs.orphans(),
            _ => Vec::new(),
        }
    }

    pub async fn stop_orphans(&self, target: &ExecutionTarget, orphans: &[Orphan]) -> Result<(), AppdError> {
        match self.inner.reach(target, false).await? {
            Reached::Local(local) => {
                local.runs.stop_orphans(orphans, Default::default()).await;
                Ok(())
            }
            Reached::Remote(remote) => remote.stop_orphans(orphans).await,
        }
    }

    pub async fn leave_orphans(&self, target: &ExecutionTarget, orphans: &[Orphan]) -> Result<(), AppdError> {
        match self.inner.reach(target, false).await? {
            Reached::Local(local) => {
                local.runs.leave_orphans(orphans);
                Ok(())
            }
            Reached::Remote(remote) => remote.leave_orphans(orphans).await,
        }
    }

    // MARK: Logs, as `LogStore`

    /// Removes the App's logs where it ran. `target` is given since the
    /// App may already be removed from the library.
    pub async fn remove_logs(&self, target: &ExecutionTarget, app_id: Id) -> Result<(), AppdError> {
        match self.inner.reach(target, false).await? {
            Reached::Local(local) => {
                local.logs.remove_logs(app_id);
                Ok(())
            }
            Reached::Remote(remote) => remote.remove_logs(app_id).await,
        }
    }

    pub async fn clear_buffer(&self, app_id: Id) -> Result<(), AppdError> {
        match self.inner.reach_app(app_id, false).await? {
            Reached::Local(local) => {
                local.logs.clear_buffer(app_id);
                Ok(())
            }
            Reached::Remote(remote) => remote.clear_buffer(app_id).await,
        }
    }

    /// A Run's buffered lines plus a stream of every line after them, from
    /// the target its App runs on.
    pub async fn subscribe_to_run(
        &self,
        run_id: Id,
    ) -> Result<(Vec<OutputLine>, mpsc::UnboundedReceiver<OutputLine>), AppdError> {
        let app_id = {
            let hub = self.inner.current_hub();
            hub.statuses
                .values()
                .find(|status| status.run.as_ref().is_some_and(|run| run.id == run_id))
                .map(|s| s.app_id)
        };
        let target = app_id.map_or(ExecutionTarget::ThisMachine, |id| self.inner.target_of_app(id));
        match self.inner.reach(&target, false).await? {
            Reached::Local(local) => Ok(local.logs.subscribe_to_run(run_id)),
            Reached::Remote(remote) => remote.subscribe_to_run(run_id).await,
        }
    }

    /// The combined stream of several Apps, as
    /// `LogStore::subscribe_to_apps`, across the targets they run on.
    pub async fn subscribe_to_apps(
        &self,
        app_ids: HashSet<Id>,
    ) -> Result<(Vec<AppOutputLine>, mpsc::UnboundedReceiver<AppOutputLine>), AppdError> {
        let mut by_target: HashMap<ExecutionTarget, HashSet<Id>> = HashMap::new();
        for id in app_ids {
            by_target.entry(self.inner.target_of_app(id)).or_default().insert(id);
        }
        let mut parts = Vec::new();
        for (target, ids) in by_target {
            parts.push(match self.inner.reach(&target, false).await? {
                Reached::Local(local) => local.logs.subscribe_to_apps(ids),
                Reached::Remote(remote) => remote.subscribe_to_apps(ids).await?,
            });
        }
        if parts.len() <= 1 {
            return Ok(parts.pop().unwrap_or_else(|| (Vec::new(), mpsc::unbounded_channel().1)));
        }
        let (sender, merged) = mpsc::unbounded_channel();
        let mut buffered = Vec::new();
        for (lines, mut receiver) in parts {
            buffered.extend(lines);
            let sender = sender.clone();
            tokio::spawn(async move {
                while let Some(line) = receiver.recv().await {
                    if sender.send(line).is_err() {
                        return;
                    }
                }
            });
        }
        buffered.sort_by_key(|line| line.line.timestamp);
        Ok((buffered, merged))
    }

    // MARK: Detection

    /// Suggestions for a folder on `target`, as `AppScanner::scan_folder`.
    pub async fn scan_folder(&self, target: &ExecutionTarget, path: &str) -> Result<Vec<AppSuggestion>, AppdError> {
        match self.inner.reach(target, false).await? {
            Reached::Local(_) => {
                let path = path.to_string();
                Ok(blocking(move || AppScanner::default().scan_folder(&path)).await)
            }
            Reached::Remote(remote) => remote.scan_folder(path).await,
        }
    }
}

async fn blocking<T: Default + Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(work).await.unwrap_or_default()
}

impl Inner {
    fn local(self: &Arc<Self>) -> &Local {
        self.local.get_or_init(|| {
            let logs = Arc::new(LogStore::new(&self.root));
            let runs = Arc::new(RunRegistry::new(&self.root));
            let manager = AppManager::new(self.library.clone(), logs.clone(), runs.clone(), self.options.clone());
            self.attach(manager.subscribe(), None);
            Local { manager, logs, runs }
        })
    }

    fn hub(&self) -> MutexGuard<'_, Hub> {
        self.hub.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The hub, with every event the targets have delivered so far.
    fn current_hub(&self) -> MutexGuard<'_, Hub> {
        let mut feeds = self.feeds();
        let mut hub = self.hub();
        for feed in feeds.iter_mut() {
            while let Ok(event) = feed.events.try_recv() {
                hub.publish(event, feed.source);
            }
        }
        hub
    }

    fn feeds(&self) -> MutexGuard<'_, Vec<Feed>> {
        self.feeds.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn slot(&self, target: &ExecutionTarget) -> Arc<Slot> {
        let mut slots = self.slots.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        slots.entry(target.clone()).or_default().clone()
    }

    /// Where an App runs; this machine for one the library doesn't have.
    fn target_of_app(&self, app_id: Id) -> ExecutionTarget {
        self.library.app(app_id).map(|app| app.execution_target).unwrap_or_default()
    }

    async fn reach_app(self: &Arc<Self>, app_id: Id, is_start: bool) -> Result<Reached<'_>, AppdError> {
        let app = self.library.app(app_id)?;
        self.reach(&app.execution_target, is_start).await
    }

    /// The way to `target`, connecting to it if needed. With `refresh`, the
    /// core is sent the current Apps first, so it starts what the user just
    /// saved.
    async fn reach(self: &Arc<Self>, target: &ExecutionTarget, refresh: bool) -> Result<Reached<'_>, AppdError> {
        let slot = self.slot(target);
        let one_at_a_time = slot.connecting.lock().await;
        if let Some(remote) = slot.connected() {
            drop(one_at_a_time);
            if refresh {
                self.send_library(target, &remote).await?;
            }
            return Ok(Reached::Remote(remote));
        }
        let connecting = match (self.launcher)(target) {
            Link::InProcess => return Ok(Reached::Local(self.local())),
            Link::Unavailable(reason) => return Err(AppdError::TargetUnavailable(reason)),
            Link::Remote(connecting) => connecting,
        };
        let remote = connecting.await?;
        self.send_library(target, &remote).await?;
        let orphans = remote.orphans().await?;
        self.attach(remote.subscribe(), Some(target.clone()));
        self.follow_saves(&remote);
        *slot.remote.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(remote.clone());
        drop(one_at_a_time);
        if !orphans.is_empty() {
            let found = FoundOrphans { target: target.clone(), orphans };
            self.hub().orphan_subscribers.retain(|subscriber| subscriber.send(found.clone()).is_ok());
        }
        Ok(Reached::Remote(remote))
    }

    /// Reads the configuration again whenever another client of `remote`
    /// saved it. Several saves in a row are read once.
    fn follow_saves(self: &Arc<Self>, remote: &Remote) {
        let mut saves = remote.library_saved();
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            while let Some(mut origin) = saves.recv().await {
                while let Ok(later) = saves.try_recv() {
                    origin = later;
                }
                let Some(inner) = weak.upgrade() else { return };
                let library = inner.library.clone();
                drop(inner);
                let _ = tokio::task::spawn_blocking(move || library.reload(origin)).await;
            }
        });
    }

    fn connected(&self) -> Vec<(ExecutionTarget, Remote)> {
        let slots = self.slots.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        slots.iter().filter_map(|(target, slot)| Some((target.clone(), slot.connected()?))).collect()
    }

    /// Sends `remote` the Apps that run on `target` and the shared environment.
    async fn send_library(&self, target: &ExecutionTarget, remote: &Remote) -> Result<(), AppdError> {
        let slot = self.slot(target);
        let _sending = slot.sending.lock().await;
        let snapshot = self.library.snapshot();
        let apps: Vec<App> = snapshot.apps.into_iter().filter(|app| app.execution_target == *target).collect();
        let snapshot = LibrarySnapshot {
            apps,
            variables: snapshot.variables,
            profiles: snapshot.profiles,
            active_profile_id: snapshot.active_profile_id,
        };
        remote.set_library(snapshot).await
    }

    /// Merges a target's statuses and events into the hub. When a remote's
    /// events end, its connection is lost: its active Runs are reported
    /// Failed, as nothing can be known of them any more.
    fn attach(
        self: &Arc<Self>,
        (statuses, events): (HashMap<Id, AppStatus>, mpsc::UnboundedReceiver<AppEvent>),
        remote: Option<ExecutionTarget>,
    ) {
        let source = self.next_source.fetch_add(1, Ordering::Relaxed);
        {
            let mut feeds = self.feeds();
            let mut hub = self.hub();
            for status in statuses.into_values() {
                hub.publish(AppEvent::AppStateChanged(status), source);
            }
            feeds.push(Feed { source, events });
        }
        let weak: Weak<Inner> = Arc::downgrade(self);
        tokio::spawn(async move {
            let has_ended = std::future::poll_fn(|task| {
                let Some(inner) = weak.upgrade() else { return Poll::Ready(false) };
                let mut feeds = inner.feeds();
                let Some(feed) = feeds.iter_mut().find(|feed| feed.source == source) else { return Poll::Ready(false) };
                let mut hub = inner.hub();
                while let Poll::Ready(event) = feed.events.poll_recv(task) {
                    let Some(event) = event else { return Poll::Ready(true) };
                    hub.publish(event, source);
                }
                Poll::Pending
            })
            .await;
            let Some(inner) = weak.upgrade().filter(|_| has_ended) else { return };
            let mut feeds = inner.feeds();
            feeds.retain(|feed| feed.source != source);
            let Some(target) = remote else { return };
            let mut hub = inner.hub();
            let lost: Vec<AppStatus> = hub
                .statuses
                .values()
                .filter(|status| hub.sources.get(&status.app_id) == Some(&source))
                .filter_map(|status| lost_status(status, &target))
                .collect();
            for status in lost {
                hub.publish(AppEvent::AppStateChanged(status), source);
            }
        });
    }
}

impl Hub {
    fn publish(&mut self, event: AppEvent, source: u64) {
        if let AppEvent::AppStateChanged(status) = &event {
            self.statuses.insert(status.app_id, status.clone());
            self.sources.insert(status.app_id, source);
        }
        self.subscribers.retain(|subscriber| subscriber.send(event.clone()).is_ok());
    }
}

/// An active App's status once its target's connection is lost: Failed
/// with `TargetUnavailable` (`CoreUnavailable` for this machine's shared
/// core) if its Run was alive, else Stopped.
fn lost_status(status: &AppStatus, target: &ExecutionTarget) -> Option<AppStatus> {
    if !status.state.is_active() {
        return None;
    }
    let mut status = status.clone();
    status.awaited_dependencies.clear();
    status.is_restart_needed = false;
    match status.run.as_mut().filter(|run| run.ended_at.is_none()) {
        Some(run) => {
            run.ended_at = Some(SystemTime::now());
            run.failure = Some(match target {
                ExecutionTarget::ThisMachine => AppdError::CoreUnavailable(LOST.into()),
                ExecutionTarget::Wsl { .. } => AppdError::TargetUnavailable(LOST.into()),
            });
            status.state = AppRunState::Failed;
        }
        None => status.state = AppRunState::Stopped,
    }
    Some(status)
}
