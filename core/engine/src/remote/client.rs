//! The app's side: the core somewhere else, with the App
//! manager's API.

use std::collections::{HashMap, HashSet};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::de::DeserializeOwned;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};

use super::{Call, Client, Hello, Message, PROTOCOL_VERSION, Request};
use crate::{
    AppEvent, AppOutputLine, AppStatus, AppSuggestion, AppdError, Id, LibrarySnapshot, Listener, Origin, Orphan,
    OutputLine, RunStats,
};

/// A connection to the core. Cheap to clone; every clone is the same
/// connection. Once it is lost, every call fails with `TargetUnavailable`,
/// event and log streams end, and `closed` returns.
///
/// Must be used inside a tokio runtime.
#[derive(Clone)]
pub struct Remote {
    inner: Arc<Inner>,
}

struct Inner {
    hello: Hello,
    /// Builds the error for a lost connection: `TargetUnavailable`, or
    /// `CoreUnavailable` for the shared core on this machine.
    unavailable: fn(String) -> AppdError,
    outgoing: mpsc::UnboundedSender<String>,
    next_id: AtomicU64,
    state: Mutex<State>,
    closed: tokio::sync::watch::Receiver<bool>,
    /// The process at the other end, if `spawn` started it. Not killed: when
    /// the last clone is dropped its input closes, and it stops its Runs
    /// and exits on its own.
    _child: Option<tokio::process::Child>,
}

#[derive(Default)]
struct State {
    is_connected: bool,
    pending: HashMap<u64, oneshot::Sender<Result<serde_json::Value, AppdError>>>,
    /// Every App's status as the core last reported it.
    statuses: HashMap<Id, AppStatus>,
    subscribers: Vec<mpsc::UnboundedSender<AppEvent>>,
    run_logs: HashMap<u64, mpsc::UnboundedSender<OutputLine>>,
    apps_logs: HashMap<u64, mpsc::UnboundedSender<AppOutputLine>>,
    library_saved: Vec<mpsc::UnboundedSender<Origin>>,
}

const LOST: &str = "the connection to the core closed";

impl Remote {
    /// Starts `command`, the core it connects to, e.g. through `wsl.exe`.
    /// and connects to it over its standard input and output.
    pub async fn spawn(mut command: tokio::process::Command) -> Result<Remote, AppdError> {
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = command.spawn().map_err(|error| AppdError::TargetUnavailable(error.to_string()))?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(AppdError::TargetUnavailable("its input and output aren't available".into()));
        };
        Remote::connect_owning(output, input, Some(child), AppdError::TargetUnavailable).await
    }

    /// Connects over `reader` and `writer`: reads the `Hello`, then the
    /// statuses. Fails if the other end speaks another protocol version.
    pub async fn connect<R, W>(reader: R, writer: W) -> Result<Remote, AppdError>
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        Remote::connect_owning(reader, writer, None, AppdError::TargetUnavailable).await
    }

    pub(crate) async fn connect_owning<R, W>(
        reader: R,
        mut writer: W,
        child: Option<tokio::process::Child>,
        unavailable: fn(String) -> AppdError,
    ) -> Result<Remote, AppdError>
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let mut lines = BufReader::new(reader).lines();
        let first = lines.next_line().await.map_err(|error| unavailable(error.to_string()))?;
        let hello = match first.as_deref().map(serde_json::from_str::<Message>) {
            Some(Ok(Message::Hello(hello))) => hello,
            None => return Err(unavailable("it ended before saying hello".into())),
            Some(_) => return Err(unavailable("it didn't say hello".into())),
        };
        if hello.protocol != PROTOCOL_VERSION {
            // This machine's shared core says what to do about it; a WSL
            // distro's core is the app's to replace.
            return Err(match unavailable(String::new()) {
                AppdError::CoreUnavailable(_) => AppdError::IncompatibleCore { version: hello.version },
                _ => unavailable(format!(
                    "the core at {} speaks protocol {}, this app {PROTOCOL_VERSION}",
                    hello.version, hello.protocol
                )),
            });
        }

        let (outgoing, mut queue) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(line) = queue.recv().await {
                if writer.write_all(line.as_bytes()).await.is_err() || writer.flush().await.is_err() {
                    return;
                }
            }
            // Every clone is gone: closing the input tells the core to stop.
            let _ = writer.shutdown().await;
        });
        let (closed_sender, closed) = tokio::sync::watch::channel(false);
        let remote = Remote {
            inner: Arc::new(Inner {
                hello,
                unavailable,
                outgoing,
                next_id: AtomicU64::new(1),
                state: Mutex::new(State { is_connected: true, ..State::default() }),
                closed,
                _child: child,
            }),
        };
        let weak = Arc::downgrade(&remote.inner);
        tokio::spawn(async move {
            while let Ok(Some(line)) = lines.next_line().await {
                let Some(inner) = weak.upgrade() else { return };
                match serde_json::from_str::<Message>(&line) {
                    Ok(message) => Remote { inner }.receive(message),
                    Err(error) => eprintln!("appd: ignoring a message from the core it can't read: {error}"),
                }
            }
            if let Some(inner) = weak.upgrade() {
                Remote { inner }.disconnect();
            }
            closed_sender.send_replace(true);
        });

        let statuses: HashMap<Id, AppStatus> = remote.call(Request::Subscribe).await?;
        remote.state().statuses.extend(statuses);
        Ok(remote)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn receive(&self, message: Message) {
        let mut state = self.state();
        match message {
            Message::Hello(_) => {}
            Message::Reply { id, result } => {
                if let Some(reply) = state.pending.remove(&id) {
                    let _ = reply.send(result);
                }
            }
            Message::Event { event } => {
                if let AppEvent::AppStateChanged(status) = &event {
                    state.statuses.insert(status.app_id, status.clone());
                }
                state.subscribers.retain(|subscriber| subscriber.send(event.clone()).is_ok());
            }
            Message::RunLog { stream, lines, is_finished } => {
                let Some(sender) = state.run_logs.get(&stream) else { return };
                let is_read = lines.into_iter().all(|line| sender.send(line).is_ok());
                if !is_read || is_finished {
                    state.run_logs.remove(&stream);
                    drop(state);
                    self.close_stream(stream, is_read && is_finished);
                }
            }
            Message::AppsLog { stream, lines } => {
                let Some(sender) = state.apps_logs.get(&stream) else { return };
                if !lines.into_iter().all(|line| sender.send(line).is_ok()) {
                    state.apps_logs.remove(&stream);
                    drop(state);
                    self.close_stream(stream, false);
                }
            }
            Message::LibrarySaved { origin } => {
                state.library_saved.retain(|subscriber| subscriber.send(origin).is_ok());
            }
        }
    }

    /// Stops the core sending a stream nobody reads (unless it ended there).
    fn close_stream(&self, stream: u64, has_ended: bool) {
        if !has_ended {
            let remote = self.clone();
            tokio::spawn(async move {
                let _ = remote.call::<()>(Request::CloseLog { stream }).await;
            });
        }
    }

    fn disconnect(&self) {
        let mut state = self.state();
        state.is_connected = false;
        for (_, reply) in state.pending.drain() {
            let _ = reply.send(Err((self.inner.unavailable)(LOST.into())));
        }
        state.subscribers.clear();
        state.run_logs.clear();
        state.apps_logs.clear();
        state.library_saved.clear();
    }

    async fn call<T: DeserializeOwned>(&self, request: Request) -> Result<T, AppdError> {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = oneshot::channel();
        {
            let mut state = self.state();
            if !state.is_connected {
                return Err((self.inner.unavailable)(LOST.into()));
            }
            state.pending.insert(id, sender);
        }
        let mut line = serde_json::to_string(&Call { id, request }).expect("a request always encodes");
        line.push('\n');
        if self.inner.outgoing.send(line).is_err() {
            self.state().pending.remove(&id);
            return Err((self.inner.unavailable)(LOST.into()));
        }
        let value = receiver.await.map_err(|_| (self.inner.unavailable)(LOST.into()))??;
        serde_json::from_value(value)
            .map_err(|error| (self.inner.unavailable)(format!("the core replied unexpectedly: {error}")))
    }

    // MARK: Connection

    pub fn hello(&self) -> &Hello {
        &self.inner.hello
    }

    pub fn is_connected(&self) -> bool {
        self.state().is_connected
    }

    /// Returns once the connection is lost.
    pub async fn closed(&self) {
        let mut closed = self.inner.closed.clone();
        let _ = closed.wait_for(|closed| *closed).await;
    }

    /// Tells the core what this connection is, which decides what its
    /// disconnecting stops (`Client`).
    pub async fn identify(&self, client: Client) -> Result<(), AppdError> {
        self.call(Request::Identify { client }).await
    }

    // MARK: Library

    /// Makes `snapshot` the Apps and environment the core runs. It keeps
    /// them in memory only.
    pub async fn set_library(&self, snapshot: LibrarySnapshot) -> Result<(), AppdError> {
        self.call(Request::SetLibrary { snapshot }).await
    }

    /// Tells the core's other clients that this one saved the configuration,
    /// so they read it again.
    pub async fn announce_library_saved(&self, origin: Origin) -> Result<(), AppdError> {
        self.call(Request::LibrarySaved { origin }).await
    }

    /// Who saved the configuration, each time another client of the core
    /// says it did. The stream ends if the connection is lost.
    pub fn library_saved(&self) -> mpsc::UnboundedReceiver<Origin> {
        let mut state = self.state();
        let (sender, receiver) = mpsc::unbounded_channel();
        if state.is_connected {
            state.library_saved.push(sender);
        }
        receiver
    }

    // MARK: Apps, as `AppManager`

    pub fn status(&self, app_id: Id) -> AppStatus {
        self.state().statuses.get(&app_id).cloned().unwrap_or_else(|| AppStatus::never_run(app_id))
    }

    /// The status of every App that has run, plus a stream of every
    /// change after that snapshot. The stream ends if the connection is lost.
    pub fn subscribe(&self) -> (HashMap<Id, AppStatus>, mpsc::UnboundedReceiver<AppEvent>) {
        let mut state = self.state();
        let (sender, receiver) = mpsc::unbounded_channel();
        if state.is_connected {
            state.subscribers.push(sender);
        }
        (state.statuses.clone(), receiver)
    }

    pub async fn start(&self, app_id: Id, on_port: Option<u16>, origin: Origin) -> Result<AppStatus, AppdError> {
        self.call(Request::Start { app_id, on_port, origin }).await
    }

    pub async fn stop(&self, app_id: Id, origin: Origin) -> Result<AppStatus, AppdError> {
        self.call(Request::Stop { app_id, origin }).await
    }

    pub async fn restart(&self, app_id: Id, origin: Origin) -> Result<AppStatus, AppdError> {
        self.call(Request::Restart { app_id, origin }).await
    }

    pub async fn start_all(&self, origin: Origin) -> Result<(), AppdError> {
        self.call(Request::StartAll { origin }).await
    }

    pub async fn stop_all(&self, origin: Origin) -> Result<(), AppdError> {
        self.call(Request::StopAll { origin }).await
    }

    pub async fn stop_every_run(&self, origin: Origin) -> Result<(), AppdError> {
        self.call(Request::StopEveryRun { origin }).await
    }

    /// Asks the shared core to exit as soon as no client is connected, e.g.
    /// before the app quits to install an update.
    pub async fn retire(&self) -> Result<(), AppdError> {
        self.call(Request::Retire).await
    }

    pub async fn set_automatic_port_move(&self, is_enabled: bool) -> Result<(), AppdError> {
        self.call(Request::SetAutomaticPortMove { is_enabled }).await
    }

    /// Every Listener where the core runs.
    pub async fn listeners(&self) -> Result<Vec<Listener>, AppdError> {
        self.call(Request::Listeners).await
    }

    pub async fn stop_listener(&self, listener: &Listener, origin: Origin) -> Result<(), AppdError> {
        self.call(Request::StopListener { listener: listener.clone(), origin }).await
    }

    pub async fn next_free_port(&self, app_id: Id) -> Result<Option<u16>, AppdError> {
        self.call(Request::NextFreePort { app_id }).await
    }

    pub async fn run_stats(&self, app_id: Id, previous: Option<RunStats>) -> Result<Option<RunStats>, AppdError> {
        self.call(Request::RunStats { app_id, previous }).await
    }

    // MARK: Orphans, as `RunRegistry`

    pub async fn orphans(&self) -> Result<Vec<Orphan>, AppdError> {
        self.call(Request::Orphans).await
    }

    pub async fn stop_orphans(&self, orphans: &[Orphan]) -> Result<(), AppdError> {
        self.call(Request::StopOrphans { orphans: orphans.to_vec() }).await
    }

    pub async fn leave_orphans(&self, orphans: &[Orphan]) -> Result<(), AppdError> {
        self.call(Request::LeaveOrphans { orphans: orphans.to_vec() }).await
    }

    // MARK: Logs, as `LogStore`

    pub async fn remove_logs(&self, app_id: Id) -> Result<(), AppdError> {
        self.call(Request::RemoveLogs { app_id }).await
    }

    /// As `LogStore::clear_buffer`: the log files are kept.
    pub async fn clear_buffer(&self, app_id: Id) -> Result<(), AppdError> {
        self.call(Request::ClearBuffer { app_id }).await
    }

    /// The buffered lines of a Run plus a stream of every line after them.
    /// The stream ends when the Run's output ends; dropping it stops it.
    pub async fn subscribe_to_run(
        &self,
        run_id: Id,
    ) -> Result<(Vec<OutputLine>, mpsc::UnboundedReceiver<OutputLine>), AppdError> {
        let stream = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = mpsc::unbounded_channel();
        // Registered first, so no batch arrives before there's a place for it.
        self.state().run_logs.insert(stream, sender);
        match self.call(Request::OpenRunLog { stream, run_id }).await {
            Ok(lines) => Ok((lines, receiver)),
            Err(error) => {
                self.state().run_logs.remove(&stream);
                Err(error)
            }
        }
    }

    /// The combined stream of several Apps, as `LogStore::subscribe_to_apps`.
    pub async fn subscribe_to_apps(
        &self,
        app_ids: HashSet<Id>,
    ) -> Result<(Vec<AppOutputLine>, mpsc::UnboundedReceiver<AppOutputLine>), AppdError> {
        let stream = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = mpsc::unbounded_channel();
        self.state().apps_logs.insert(stream, sender);
        match self.call(Request::OpenAppsLog { stream, app_ids }).await {
            Ok(lines) => Ok((lines, receiver)),
            Err(error) => {
                self.state().apps_logs.remove(&stream);
                Err(error)
            }
        }
    }

    // MARK: Detection

    /// Suggestions for a folder where the core runs, as `AppScanner::scan_folder`.
    pub async fn scan_folder(&self, path: &str) -> Result<Vec<AppSuggestion>, AppdError> {
        self.call(Request::ScanFolder { path: path.to_string() }).await
    }
}
