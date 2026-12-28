//! LAN access between two appd apps.
//!
//! The host turns on Settings › Remote › Allow LAN access and sets a
//! password. The engine's LAN module serves plain TCP on [`LAN_PORT`]; this
//! module answers the desktop window's commands and keeps the GUI-specific
//! ones. A client stores a server's address and password locally and sends
//! every command the UI makes over that connection, so the remote app behaves
//! like a window of the host's app. Traffic is not encrypted yet; use it only
//! on a trusted local network.

use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex};

use engine::lan::{self, Host, HostFuture, LanError, RemoteConn, ServerMessage};
use engine::{AppdError, Id, Listener, RunStats};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Manager};
use tokio::sync::{mpsc, oneshot};

use crate::AppState;
use crate::bridge::{CommandError, CommandResult};
use crate::desktop::{Folder, FolderApp};
use crate::editors::{AppEdit, SuggestionEdit};
use crate::logs::LogSource;
use crate::settings::Settings;

pub use engine::lan::LAN_PORT;

// MARK: Host side

#[derive(Default)]
pub struct LanRuntime {
    password: Option<String>,
    shutdown: Option<oneshot::Sender<()>>,
    task: Option<tauri::async_runtime::JoinHandle<()>>,
}

/// Starts or stops serving LAN access to match `settings`.
pub fn apply(app: &AppHandle, settings: &Settings) {
    let state = app.state::<AppState>();
    let mut runtime = state.lan.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let should_run = settings.lan_access && !settings.lan_password.is_empty();
    if should_run && runtime.password.as_deref() == Some(settings.lan_password.as_str()) && runtime.task.is_some() {
        return;
    }
    if let Some(shutdown) = runtime.shutdown.take() {
        let _ = shutdown.send(());
    }
    if let Some(task) = runtime.task.take() {
        task.abort();
    }
    runtime.password = None;
    if !should_run {
        return;
    }
    let password = settings.lan_password.clone();
    let (shutdown, receiver) = oneshot::channel();
    let app = app.clone();
    let task = tauri::async_runtime::spawn(async move {
        let host: Arc<dyn Host> = Arc::new(DesktopHost::new(app));
        let bind = SocketAddr::from(([0, 0, 0, 0], LAN_PORT));
        let result = lan::serve(bind, password, host, 20, async move {
            let _ = receiver.await;
        })
        .await;
        if let Err(error) = result {
            eprintln!("appd: couldn't listen for LAN access on port {LAN_PORT}: {error}");
        }
    });
    runtime.password = Some(settings.lan_password.clone());
    runtime.shutdown = Some(shutdown);
    runtime.task = Some(task);
}

/// This computer's address on the local network, with the port appd serves.
pub fn address() -> Option<String> {
    local_ipv4().map(|ip| format!("{ip}:{LAN_PORT}"))
}

fn local_ipv4() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    for target in ["8.8.8.8:80", "10.255.255.255:1"] {
        if socket.connect(target).is_ok()
            && let Ok(SocketAddr::V4(address)) = socket.local_addr()
            && !address.ip().is_loopback()
            && !address.ip().is_unspecified()
        {
            return Some(*address.ip());
        }
    }
    None
}

fn lan_error(error: CommandError) -> LanError {
    LanError { error: error.error, message: error.message }
}

impl From<LanError> for CommandError {
    fn from(error: LanError) -> CommandError {
        CommandError { error: error.error, message: error.message }
    }
}

fn command_error(error: LanError) -> CommandError {
    CommandError { error: error.error, message: error.message }
}

struct DesktopHost {
    app: AppHandle,
    subscribed: Mutex<HashSet<u64>>,
    background: Mutex<HashMap<u64, Vec<tauri::async_runtime::JoinHandle<()>>>>,
    log_streams: Mutex<HashMap<u64, HashMap<u64, tauri::async_runtime::JoinHandle<()>>>>,
}

impl DesktopHost {
    fn new(app: AppHandle) -> DesktopHost {
        DesktopHost {
            app,
            subscribed: Mutex::new(HashSet::new()),
            background: Mutex::new(HashMap::new()),
            log_streams: Mutex::new(HashMap::new()),
        }
    }
}

impl Host for DesktopHost {
    fn call(&self, connection_id: u64, command: String, args: Value) -> HostFuture<'_, Result<Value, LanError>> {
        Box::pin(async move { handle_call(&self.app, connection_id, &command, args).await })
    }

    fn subscribe(
        &self,
        connection_id: u64,
        output: mpsc::UnboundedSender<ServerMessage>,
    ) -> HostFuture<'_, Result<Value, LanError>> {
        Box::pin(async move {
            let state = self.app.state::<AppState>();
            let core = state.core().map_err(LanError::from)?;
            let mut subscribed = self.subscribed.lock().unwrap_or_else(|p| p.into_inner());
            let snapshot = if subscribed.insert(connection_id) {
                let (snapshot, task) = crate::bridge::subscribe_task(core, move |event| {
                    let event = serde_json::to_value(&event).unwrap_or(Value::Null);
                    output.send(ServerMessage::Event { event }).is_ok()
                });
                self.background.lock().unwrap_or_else(|p| p.into_inner()).entry(connection_id).or_default().push(task);
                snapshot
            } else {
                crate::bridge::snapshot(core)
            };
            drop(subscribed);
            serde_json::to_value(snapshot).map_err(|error| {
                LanError::new(
                    AppdError::RemoteUnavailable(error.to_string()),
                    format!("The server couldn’t send its answer: {error}."),
                )
            })
        })
    }

    fn open_log(
        &self,
        connection_id: u64,
        stream: u64,
        output: mpsc::UnboundedSender<ServerMessage>,
        args: Value,
    ) -> HostFuture<'_, Result<Value, LanError>> {
        Box::pin(async move {
            let args: OpenLogArgs = parse(args)?;
            let state = self.app.state::<AppState>();
            let core = state.core().map_err(LanError::from)?;
            let (buffered, receiver) = crate::logs::remote_lines(core, args.source).await.map_err(lan_error)?;
            let task = tauri::async_runtime::spawn(async move {
                crate::logs::remote_batches(buffered, receiver, move |batch| {
                    let batch = serde_json::to_value(&batch).unwrap_or(Value::Null);
                    output.send(ServerMessage::Log { stream, batch }).is_ok()
                })
                .await;
            });
            if let Some(previous) = self
                .log_streams
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .entry(connection_id)
                .or_default()
                .insert(stream, task)
            {
                previous.abort();
            }
            Ok(Value::Null)
        })
    }

    fn close_log(&self, connection_id: u64, stream: u64) {
        if let Some(task) = self
            .log_streams
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_mut(&connection_id)
            .and_then(|streams| streams.remove(&stream))
        {
            task.abort();
        }
    }

    fn connection_closed(&self, connection_id: u64) -> HostFuture<'_, ()> {
        Box::pin(async move {
            self.subscribed.lock().unwrap_or_else(|p| p.into_inner()).remove(&connection_id);
            for task in
                self.background.lock().unwrap_or_else(|p| p.into_inner()).remove(&connection_id).unwrap_or_default()
            {
                task.abort();
            }
            for (_, task) in
                self.log_streams.lock().unwrap_or_else(|p| p.into_inner()).remove(&connection_id).unwrap_or_default()
            {
                task.abort();
            }
            let state = self.app.state::<AppState>();
            crate::files::drop_connection(&state.files, connection_id).await;
        })
    }
}

#[derive(Deserialize)]
struct OpenLogArgs {
    source: LogSource,
}

// MARK: Host commands

fn parse<T: DeserializeOwned>(args: Value) -> Result<T, LanError> {
    serde_json::from_value(args).map_err(|error| {
        LanError::new(
            AppdError::RemoteUnavailable("malformed request".into()),
            format!("The request couldn’t be read: {error}."),
        )
    })
}

fn to_remote<T: Serialize>(result: CommandResult<T>) -> Result<Value, LanError> {
    match result {
        Ok(data) => serde_json::to_value(data).map_err(|error| {
            LanError::new(
                AppdError::RemoteUnavailable(error.to_string()),
                format!("The server couldn’t send its answer: {error}."),
            )
        }),
        Err(error) => Err(lan_error(error)),
    }
}

async fn handle_call(app: &AppHandle, connection_id: u64, command: &str, args: Value) -> Result<Value, LanError> {
    let state = app.state::<AppState>();
    match command {
        "start_app" => {
            let a: AppStartArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::apps::start_app(state, a.app_id, a.port).await)
        }
        "stop_app" => {
            let a: AppIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            let result = crate::apps::stop_app(state, a.app_id).await;
            to_remote(result)
        }
        "restart_app" => {
            let a: AppIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::apps::restart_app(state, a.app_id).await)
        }
        "stop_holder_and_start" => {
            let a: StopHolderArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::apps::stop_holder_and_start(state, a.app_id, a.holder).await)
        }
        "start_all" => to_remote(crate::apps::start_all(state).await),
        "stop_all" => to_remote(crate::apps::stop_all(state).await),
        "run_stats" => {
            let a: RunStatsArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::apps::run_stats(state, a.app_id, a.previous).await)
        }
        "listeners" => to_remote(crate::listeners::listeners(state).await),
        "stop_listener" => {
            let a: StopListenerArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::listeners::stop_listener(state, a.listener).await)
        }
        "open_folder" => {
            let a: OpenFolderArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::desktop::open_folder(state, a.folder, a.app).await)
        }
        "suggested_app_key" => {
            let a: SuggestedAppArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::editors::suggested_app_key(state, a.name, a.excluding).await)
        }
        "add_app" => {
            let a: AddAppArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::editors::add_app(state, a.app).await)
        }
        "edit_app" => {
            let a: EditAppArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::editors::edit_app(state, a.app_id, a.app).await)
        }
        "add_apps" => {
            let a: AddAppsArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::editors::add_apps(state, a.apps).await)
        }
        "remove_app" => {
            let a: AppIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::editors::remove_app(state, a.app_id).await)
        }
        "app_relations" => {
            let a: AppIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::editors::app_relations(state, a.app_id).await)
        }
        "scan_folder" => {
            let a: ScanFolderArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::editors::scan_folder(state, a.path).await)
        }
        "export_config" => {
            let result = engine::export_config_text(&state.storage_root).map_err(CommandError::from);
            to_remote(result)
        }
        "import_config_text" => {
            let a: ImportConfigArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::editors::import_config_local(&state, &a.text).await)
        }
        "launch_checks" => to_remote(crate::launch::launch_checks(state).await),
        "dismiss_unreadable_files" => {
            let a: RevealArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::launch::dismiss_unreadable_files(state, a.reveal).await)
        }
        "stop_orphans" => to_remote(crate::launch::stop_orphans(state).await),
        "leave_orphans" => to_remote(crate::launch::leave_orphans(state).await),
        "clear_logs" => {
            let a: ClearLogsArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::logs::clear_logs(state, a.app_ids).await)
        }
        "fs_places" => to_remote::<Vec<crate::files::FilePlace>>(Ok(crate::files::places(&state))),
        "fs_list" => {
            let a: FsPathArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::files::list_dir(&a.path))
        }
        "fs_mkdir" => {
            let a: FsPathArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::files::make_dir(&a.path))
        }
        "fs_remove" => {
            let a: FsPathArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::files::remove_path(&a.path))
        }
        "fs_extract_start" => {
            let a: FsPathArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::files::extract_start(&state.files, connection_id, a.path).await)
        }
        "fs_extract_poll" => {
            let a: JobIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::files::extract_poll(&state.files, a.job_id).await)
        }
        "fs_upload_begin" => {
            let a: UploadBeginArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::files::upload_begin(&state.files, connection_id, &a.directory, &a.relative).await)
        }
        "fs_upload_chunk" => {
            let a: UploadChunkArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::files::upload_chunk(&state.files, a.upload_id, &a.data).await)
        }
        "fs_upload_finish" => {
            let a: UploadIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::files::upload_finish(&state.files, a.upload_id).await)
        }
        "fs_upload_abort" => {
            let a: UploadIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return Err(e),
            };
            to_remote(crate::files::upload_abort(&state.files, a.upload_id).await)
        }
        _ => Err(LanError::new(
            AppdError::RemoteUnavailable("unknown command".into()),
            format!("This server doesn’t know the command “{command}”."),
        )),
    }
}

#[derive(Deserialize)]
struct AppStartArgs {
    app_id: Id,
    port: Option<u16>,
}
#[derive(Deserialize)]
struct AppIdArgs {
    app_id: Id,
}
#[derive(Deserialize)]
struct StopHolderArgs {
    app_id: Id,
    holder: Listener,
}
#[derive(Deserialize)]
struct RunStatsArgs {
    app_id: Id,
    previous: Option<RunStats>,
}
#[derive(Deserialize)]
struct StopListenerArgs {
    listener: Listener,
}
#[derive(Deserialize)]
struct OpenFolderArgs {
    folder: Folder,
    app: FolderApp,
}
#[derive(Deserialize)]
struct SuggestedAppArgs {
    name: String,
    excluding: Option<Id>,
}
#[derive(Deserialize)]
struct AddAppArgs {
    app: AppEdit,
}
#[derive(Deserialize)]
struct EditAppArgs {
    app_id: Id,
    app: AppEdit,
}
#[derive(Deserialize)]
struct AddAppsArgs {
    apps: Vec<SuggestionEdit>,
}
#[derive(Deserialize)]
struct ScanFolderArgs {
    path: String,
}
#[derive(Deserialize)]
struct ImportConfigArgs {
    text: String,
}
#[derive(Deserialize)]
struct RevealArgs {
    reveal: bool,
}
#[derive(Deserialize)]
struct ClearLogsArgs {
    app_ids: Vec<Id>,
}
#[derive(Deserialize)]
struct FsPathArgs {
    path: String,
}
#[derive(Deserialize)]
struct UploadBeginArgs {
    directory: String,
    relative: String,
}
#[derive(Deserialize)]
struct UploadChunkArgs {
    upload_id: u64,
    data: String,
}
#[derive(Deserialize)]
struct UploadIdArgs {
    upload_id: u64,
}
#[derive(Deserialize)]
struct JobIdArgs {
    job_id: u64,
}

// MARK: Client side

#[derive(Default)]
pub struct RemoteSlot {
    key: String,
    connection: Option<Arc<RemoteConn>>,
    error: Option<CommandError>,
}

/// Closes a log stream on the server when the UI stops reading it.
pub struct RemoteLogGuard {
    conn: Arc<RemoteConn>,
    stream: u64,
}

impl RemoteLogGuard {
    pub fn new(conn: Arc<RemoteConn>, stream: u64) -> RemoteLogGuard {
        RemoteLogGuard { conn, stream }
    }
}

impl Drop for RemoteLogGuard {
    fn drop(&mut self) {
        self.conn.close_log_stream(self.stream);
    }
}

/// The active server's connection, if Settings names one. The first call
/// connects; a failed connection is kept until settings change, so every
/// command doesn't retry the same unreachable address.
pub async fn connection(state: &AppState) -> Option<CommandResult<Arc<RemoteConn>>> {
    let settings = state.settings.get();
    let id = settings.active_server?;
    let server = settings.servers.into_iter().find(|server| server.id == id)?;
    let key = format!("{}:{}:{}", server.host, server.port, server.password);
    let mut slot = state.remote.lock().await;
    if slot.key != key {
        slot.key = key;
        slot.connection = None;
        slot.error = None;
    }
    if let Some(conn) = &slot.connection {
        if conn.is_connected() {
            return Some(Ok(conn.clone()));
        }
        slot.connection = None;
    }
    if let Some(error) = &slot.error {
        return Some(Err(error.clone()));
    }
    match RemoteConn::connect(&server.host, server.port, &server.password).await {
        Ok(conn) => {
            slot.connection = Some(conn.clone());
            Some(Ok(conn))
        }
        Err(error) => {
            let error = command_error(error);
            slot.error = Some(error.clone());
            Some(Err(error))
        }
    }
}

/// Forwards a UI command to the active server; `None` when this computer is
/// the active one.
pub async fn call<T: DeserializeOwned>(state: &AppState, command: &str, args: Value) -> Option<CommandResult<T>> {
    let result = connection(state).await?;
    Some(match result {
        Ok(conn) => conn.call(command, args).await.map_err(command_error),
        Err(error) => Err(error),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_password_must_match_exactly() {
        assert!(engine::lan::password_matches("secret", "secret"));
        assert!(!engine::lan::password_matches("secret", "Secret"));
        assert!(!engine::lan::password_matches("secret", "sec"));
        assert!(!engine::lan::password_matches("", "something"));
    }
}
