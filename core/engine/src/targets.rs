//! This machine's core behind one interface: an App manager in this
//! process, or the shared core on this machine driven through a [`Remote`].
//! A remote one is connected the first time something needs it, or by
//! `connect`. A client reaches both the same way.
//!
//! The client keeps the one `AppLibrary`. The connected core is sent the
//! Apps and environment whenever they change and before every start, Secret
//! values included. The statuses and events are merged, so a client
//! observes them as it would one `AppManager`.
//!
//! When another client of the shared core says it saved the configuration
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

use crate::remote::Remote;
use crate::{
    AppEvent, AppLibrary, AppManager, AppManagerOptions, AppOutputLine, AppRunState, AppScanner, AppStatus,
    AppSuggestion, AppdError, Id, Listener, LogStore, Origin, Orphan, OutputLine, RunRegistry, RunStats,
};

/// A connection being made to the core, e.g. `Remote::spawn(…)`.
pub type Connecting = Pin<Box<dyn Future<Output = Result<Remote, AppdError>> + Send>>;

/// How this client reaches this machine's core.
pub enum Link {
    /// Through the App manager in this process.
    InProcess,
    /// Through the shared core, once this connects.
    Remote(Connecting),
}

/// Says how to reach this machine's core. Asked again whenever it isn't
/// connected, so a core that was lost is started anew.
pub type Launcher = Box<dyn Fn() -> Link + Send + Sync>;

/// Orphans that the shared core found as it connected: Runs of an earlier
/// session that ended unexpectedly.
#[derive(Clone, Debug)]
pub struct FoundOrphans {
    pub orphans: Vec<Orphan>,
}

/// This machine's Apps, as one App manager. Cheap to clone. Must be used
/// inside a tokio runtime.
#[derive(Clone)]
pub struct Targets {
    inner: Arc<Inner>,
}

struct Inner {
    library: Arc<AppLibrary>,
    launcher: Launcher,
    /// This process's App manager, made the first time the launcher says
    /// the core is reached in-process.
    local: OnceLock<Local>,
    root: PathBuf,
    options: AppManagerOptions,
    slot: Slot,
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

/// The shared core's connection.
#[derive(Default)]
struct Slot {
    remote: Mutex<Option<Remote>>,
    /// Held while connecting, so the core is connected once at a time.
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

/// The core's events on their way to the hub. A task moves them as they
/// come, and every read of the hub takes those already delivered, so it
/// reflects what the core had sent by the time a call to it returned.
struct Feed {
    source: u64,
    events: mpsc::UnboundedReceiver<AppEvent>,
}

/// The merged statuses, and who hears about them.
#[derive(Default)]
struct Hub {
    statuses: HashMap<Id, AppStatus>,
    /// The connection each status came from, so losing it fails only its Runs.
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
    /// Asks `launcher` how to reach this machine's core. Runs in this
    /// process keep their logs and records in `root`.
    pub fn open(library: Arc<AppLibrary>, root: &Path, options: AppManagerOptions, launcher: Launcher) -> Targets {
        let mut library_events = library.events();
        let inner = Arc::new(Inner {
            library,
            launcher,
            local: OnceLock::new(),
            root: root.to_path_buf(),
            options,
            slot: Slot::default(),
            feeds: Mutex::new(Vec::new()),
            hub: Mutex::new(Hub::default()),
            next_source: AtomicU64::new(0),
        });

        // Sends changed Apps to the connected core, so a Run there shows
        // "Restart to apply" as one here does.
        let weak = Arc::downgrade(&inner);
        tokio::spawn(async move {
            while library_events.recv().await.is_some() {
                while library_events.try_recv().is_ok() {}
                let Some(inner) = weak.upgrade() else { return };
                if let Some(remote) = inner.slot.connected() {
                    let _ = inner.send_library(&remote).await;
                }
            }
        });
        Targets { inner }
    }

    pub fn library(&self) -> &Arc<AppLibrary> {
        &self.inner.library
    }

    /// Connects to the shared core now rather than when something first
    /// needs it, e.g. at launch, so the Runs it already has show at once.
    pub async fn connect(&self) -> Result<(), AppdError> {
        self.inner.reach(false).await.map(|_| ())
    }

    /// Tells the other clients of the shared core, an open app among them,
    /// that this one saved the configuration, so they read it again.
    /// Nothing to tell when Apps run in this process.
    pub async fn announce_library_saved(&self, origin: Origin) -> Result<(), AppdError> {
        match self.inner.reach(false).await? {
            Reached::Local(_) => Ok(()),
            Reached::Remote(remote) => remote.announce_library_saved(origin).await,
        }
    }

    // MARK: Observing

    pub fn status(&self, app_id: Id) -> AppStatus {
        let hub = self.inner.current_hub();
        hub.statuses.get(&app_id).cloned().unwrap_or_else(|| AppStatus::never_run(app_id))
    }

    /// The status of every App that has run, plus a stream of every change
    /// after that snapshot.
    pub fn subscribe(&self) -> (HashMap<Id, AppStatus>, mpsc::UnboundedReceiver<AppEvent>) {
        let mut hub = self.inner.current_hub();
        let (sender, receiver) = mpsc::unbounded_channel();
        hub.subscribers.push(sender);
        (hub.statuses.clone(), receiver)
    }

    /// The Orphans the shared core finds as it connects.
    pub fn found_orphans(&self) -> mpsc::UnboundedReceiver<FoundOrphans> {
        let (sender, receiver) = mpsc::unbounded_channel();
        self.inner.hub().orphan_subscribers.push(sender);
        receiver
    }

    // MARK: Lifecycle, as `AppManager`

    pub async fn start(&self, app_id: Id, on_port: Option<u16>, origin: Origin) -> Result<AppStatus, AppdError> {
        match self.inner.reach(true).await? {
            Reached::Local(local) => local.manager.start(app_id, on_port, origin).await,
            Reached::Remote(remote) => remote.start(app_id, on_port, origin).await,
        }
    }

    pub async fn stop(&self, app_id: Id, origin: Origin) -> Result<AppStatus, AppdError> {
        match self.inner.reach(false).await? {
            Reached::Local(local) => local.manager.stop(app_id, origin).await,
            Reached::Remote(remote) => remote.stop(app_id, origin).await,
        }
    }

    pub async fn restart(&self, app_id: Id, origin: Origin) -> Result<AppStatus, AppdError> {
        match self.inner.reach(true).await? {
            Reached::Local(local) => local.manager.restart(app_id, origin).await,
            Reached::Remote(remote) => remote.restart(app_id, origin).await,
        }
    }

    pub async fn start_all(&self, origin: Origin) -> Result<(), AppdError> {
        match self.inner.reach(true).await? {
            Reached::Local(local) => local.manager.start_all(origin).await,
            Reached::Remote(remote) => remote.start_all(origin).await,
        }
    }

    pub async fn stop_all(&self, origin: Origin) -> Result<(), AppdError> {
        match self.inner.reach(false).await? {
            Reached::Local(local) => local.manager.stop_all(origin).await,
            Reached::Remote(remote) => remote.stop_all(origin).await,
        }
    }

    /// Stops every Run and returns once all of them have ended, or the
    /// shared core's connection was lost, e.g. before quitting.
    pub async fn stop_every_run(&self, origin: Origin) {
        if let Some(remote) = self.inner.slot.connected() {
            let _ = remote.stop_every_run(origin).await;
        }
        if let Some(local) = self.inner.local.get() {
            local.manager.stop_every_run(origin).await;
        }
    }

    /// Asks the shared core to exit as soon as no client is connected,
    /// instead of after its idle time: the app is about to quit to install
    /// an update, and the version it relaunches should start a core of its
    /// own rather than reach this one. Nothing to do when the core isn't
    /// connected, or runs in this process.
    pub async fn retire_shared_core(&self) {
        if let Some(remote) = self.inner.slot.connected() {
            let _ = remote.retire().await;
        }
    }

    // MARK: Listeners

    /// Every Listener on this machine. A core that can't be reached adds none.
    pub async fn listeners(&self) -> Vec<Listener> {
        match self.inner.reach(false).await {
            Ok(Reached::Local(local)) => local.manager.listeners().await,
            Ok(Reached::Remote(remote)) => remote.listeners().await.unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    }

    /// Stops a Listener, as `AppManager::stop_listener`.
    pub async fn stop_listener(&self, listener: &Listener, origin: Origin) -> Result<(), AppdError> {
        match self.inner.reach(false).await? {
            Reached::Local(local) => local.manager.stop_listener(listener, origin).await,
            Reached::Remote(remote) => remote.stop_listener(listener, origin).await,
        }
    }

    pub async fn next_free_port(&self, app_id: Id) -> Result<Option<u16>, AppdError> {
        match self.inner.reach(false).await? {
            Reached::Local(local) => local.manager.next_free_port(app_id).await,
            Reached::Remote(remote) => remote.next_free_port(app_id).await,
        }
    }

    // MARK: Stats

    /// What the App's active Run uses, as `AppManager::run_stats`.
    pub async fn run_stats(&self, app_id: Id, previous: Option<RunStats>) -> Result<Option<RunStats>, AppdError> {
        match self.inner.reach(false).await? {
            Reached::Local(local) => local.manager.run_stats(app_id, previous).await,
            Reached::Remote(remote) => remote.run_stats(app_id, previous).await,
        }
    }

    // MARK: Orphans

    /// This machine's Orphans, as `RunRegistry::orphans`, if its Apps run in
    /// this process: call it at launch, before anything starts. The shared
    /// core reports its own through `found_orphans` as it connects.
    pub fn orphans(&self) -> Vec<Orphan> {
        match (self.inner.launcher)() {
            Link::InProcess => self.inner.local().runs.orphans(),
            Link::Remote(_) => Vec::new(),
        }
    }

    pub async fn stop_orphans(&self, orphans: &[Orphan]) -> Result<(), AppdError> {
        match self.inner.reach(false).await? {
            Reached::Local(local) => {
                local.runs.stop_orphans(orphans, Default::default()).await;
                Ok(())
            }
            Reached::Remote(remote) => remote.stop_orphans(orphans).await,
        }
    }

    pub async fn leave_orphans(&self, orphans: &[Orphan]) -> Result<(), AppdError> {
        match self.inner.reach(false).await? {
            Reached::Local(local) => {
                local.runs.leave_orphans(orphans);
                Ok(())
            }
            Reached::Remote(remote) => remote.leave_orphans(orphans).await,
        }
    }

    // MARK: Logs, as `LogStore`

    /// Removes the App's logs.
    pub async fn remove_logs(&self, app_id: Id) -> Result<(), AppdError> {
        match self.inner.reach(false).await? {
            Reached::Local(local) => {
                local.logs.remove_logs(app_id);
                Ok(())
            }
            Reached::Remote(remote) => remote.remove_logs(app_id).await,
        }
    }

    pub async fn clear_buffer(&self, app_id: Id) -> Result<(), AppdError> {
        match self.inner.reach(false).await? {
            Reached::Local(local) => {
                local.logs.clear_buffer(app_id);
                Ok(())
            }
            Reached::Remote(remote) => remote.clear_buffer(app_id).await,
        }
    }

    /// A Run's buffered lines plus a stream of every line after them.
    pub async fn subscribe_to_run(
        &self,
        run_id: Id,
    ) -> Result<(Vec<OutputLine>, mpsc::UnboundedReceiver<OutputLine>), AppdError> {
        match self.inner.reach(false).await? {
            Reached::Local(local) => Ok(local.logs.subscribe_to_run(run_id)),
            Reached::Remote(remote) => remote.subscribe_to_run(run_id).await,
        }
    }

    /// The combined stream of several Apps, as `LogStore::subscribe_to_apps`.
    pub async fn subscribe_to_apps(
        &self,
        app_ids: HashSet<Id>,
    ) -> Result<(Vec<AppOutputLine>, mpsc::UnboundedReceiver<AppOutputLine>), AppdError> {
        match self.inner.reach(false).await? {
            Reached::Local(local) => Ok(local.logs.subscribe_to_apps(app_ids)),
            Reached::Remote(remote) => remote.subscribe_to_apps(app_ids).await,
        }
    }

    // MARK: Detection

    /// Suggestions for a folder, as `AppScanner::scan_folder`.
    pub async fn scan_folder(&self, path: &str) -> Result<Vec<AppSuggestion>, AppdError> {
        match self.inner.reach(false).await? {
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
            self.attach(manager.subscribe());
            Local { manager, logs, runs }
        })
    }

    fn hub(&self) -> MutexGuard<'_, Hub> {
        self.hub.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The hub, with every event the core has delivered so far.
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

    /// The way to this machine's core, connecting if needed. With `refresh`,
    /// the core is sent the current Apps first, so it starts what the user
    /// just saved.
    async fn reach(self: &Arc<Self>, refresh: bool) -> Result<Reached<'_>, AppdError> {
        let connecting_guard = self.slot.connecting.lock().await;
        if let Some(remote) = self.slot.connected() {
            drop(connecting_guard);
            if refresh {
                self.send_library(&remote).await?;
            }
            return Ok(Reached::Remote(remote));
        }
        let remote = match (self.launcher)() {
            Link::InProcess => return Ok(Reached::Local(self.local())),
            Link::Remote(connecting) => connecting.await?,
        };
        self.send_library(&remote).await?;
        let orphans = remote.orphans().await?;
        self.attach(remote.subscribe());
        self.follow_saves(&remote);
        *self.slot.remote.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(remote.clone());
        drop(connecting_guard);
        if !orphans.is_empty() {
            let found = FoundOrphans { orphans };
            self.hub().orphan_subscribers.retain(|subscriber| subscriber.send(found.clone()).is_ok());
        }
        Ok(Reached::Remote(remote))
    }

    /// Reads the configuration again whenever another client of the shared
    /// core saved it. Several saves in a row are read once.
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

    /// Sends the core the Apps and the shared environment.
    async fn send_library(&self, remote: &Remote) -> Result<(), AppdError> {
        let _sending = self.slot.sending.lock().await;
        let snapshot = self.library.snapshot();
        remote.set_library(snapshot).await
    }

    /// Merges the core's statuses and events into the hub. When its events
    /// end, its connection is lost: its active Runs are reported Failed, as
    /// nothing can be known of them any more.
    fn attach(self: &Arc<Self>, (statuses, events): (HashMap<Id, AppStatus>, mpsc::UnboundedReceiver<AppEvent>)) {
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
            let mut hub = inner.hub();
            let lost: Vec<AppStatus> = hub
                .statuses
                .values()
                .filter(|status| hub.sources.get(&status.app_id) == Some(&source))
                .filter_map(lost_status)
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

/// An active App's status once the shared core's connection is lost: Failed
/// with `CoreUnavailable` if its Run was alive, else Stopped.
fn lost_status(status: &AppStatus) -> Option<AppStatus> {
    if !status.state.is_active() {
        return None;
    }
    let mut status = status.clone();
    status.awaited_dependencies.clear();
    status.is_restart_needed = false;
    match status.run.as_mut().filter(|run| run.ended_at.is_none()) {
        Some(run) => {
            run.ended_at = Some(SystemTime::now());
            run.failure = Some(AppdError::CoreUnavailable(LOST.into()));
            status.state = AppRunState::Failed;
        }
        None => status.state = AppRunState::Stopped,
    }
    Some(status)
}
