//! LAN access between two appd apps.
//!
//! The host turns on Settings › Remote › Allow LAN access and sets a
//! password. This module serves plain TCP on [`LAN_PORT`]. A client stores a
//! server's address and password locally and sends every command the UI
//! makes over that connection, so the remote app behaves like a window of
//! the host's app. Traffic is not encrypted yet; use it only on a trusted
//! local network.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use engine::{AppdError, ExecutionTarget, Id, Listener, RunStats};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Manager};
use tokio::io::{AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};

use crate::AppState;
use crate::bridge::{CommandError, CommandResult, CoreEvent};
use crate::desktop::{Folder, FolderApp};
use crate::editors::{ImportChoice, ProfileEdit, ServiceEdit, SuggestionEdit, VariableEdit};
use crate::logs::{LogBatch, LogSource};
use crate::settings::{ServerConfig, Settings};

/// The TCP port every appd listens on when LAN access is on.
pub const LAN_PORT: u16 = 47820;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const AUTH_TIMEOUT: Duration = Duration::from_secs(5);
const LOST_MESSAGE: &str =
    "The connection to the server was lost. Check that it is still running and that LAN access is on there.";

// MARK: Host side

#[derive(Default)]
pub struct LanRuntime {
    password: Option<String>,
    shutdown: Option<oneshot::Sender<()>>,
    task: Option<tauri::async_runtime::JoinHandle<()>>,
    connections: Arc<Mutex<Vec<tauri::async_runtime::JoinHandle<()>>>>,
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
    for connection in runtime.connections.lock().unwrap_or_else(|p| p.into_inner()).drain(..) {
        connection.abort();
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
    let connections = Arc::new(Mutex::new(Vec::new()));
    runtime.connections = connections.clone();
    let task = tauri::async_runtime::spawn(async move {
        serve(app, password, receiver, connections).await;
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

fn password_matches(expected: &str, given: &str) -> bool {
    let a = expected.as_bytes();
    let b = given.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn serve(
    app: AppHandle,
    password: String,
    mut shutdown: oneshot::Receiver<()>,
    connections: Arc<Mutex<Vec<tauri::async_runtime::JoinHandle<()>>>>,
) {
    // A restarted listener may be releasing the port for a moment.
    let mut listener = None;
    for _ in 0..20 {
        match TcpListener::bind(("0.0.0.0", LAN_PORT)).await {
            Ok(bound) => {
                listener = Some(bound);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(error) => {
                eprintln!("appd: couldn't listen for LAN access on port {LAN_PORT}: {error}");
                return;
            }
        }
    }
    let Some(listener) = listener else {
        eprintln!("appd: couldn't listen for LAN access on port {LAN_PORT}");
        return;
    };
    let next_connection = AtomicU64::new(1);
    loop {
        tokio::select! {
            _ = &mut shutdown => break,
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _)) => {
                        let app = app.clone();
                        let password = password.clone();
                        let connection_id = next_connection.fetch_add(1, Ordering::Relaxed);
                        let task = tauri::async_runtime::spawn(async move {
                            handle_connection(app, stream, password, connection_id).await;
                        });
                        connections.lock().unwrap_or_else(|p| p.into_inner()).push(task);
                    }
                    Err(error) => {
                        eprintln!("appd: a LAN connection failed: {error}");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            }
        }
    }
    for connection in connections.lock().unwrap_or_else(|p| p.into_inner()).drain(..) {
        connection.abort();
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum ClientMessage {
    Auth { password: String },
    Call { id: u64, command: String, args: Value },
    CloseLog { stream: u64 },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum ServerMessage {
    Auth { ok: bool, message: Option<String> },
    Reply { id: u64, result: RemoteResult },
    Event { event: CoreEvent },
    Log { stream: u64, batch: LogBatch },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
enum RemoteResult {
    Ok { data: Value },
    Error { error: AppdError, message: String },
}

async fn send_line<W: AsyncWrite + Unpin>(write: &mut W, message: &ServerMessage) -> Result<(), ()> {
    let mut line = serde_json::to_string(message).map_err(|_| ())?;
    line.push('\n');
    write.write_all(line.as_bytes()).await.map_err(|_| ())?;
    write.flush().await.map_err(|_| ())
}

async fn handle_connection(app: AppHandle, stream: TcpStream, password: String, connection_id: u64) {
    let _ = stream.set_nodelay(true);
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    let first = match tokio::time::timeout(AUTH_TIMEOUT, lines.next_line()).await {
        Ok(Ok(Some(line))) => line,
        _ => return,
    };
    let message: ClientMessage = match serde_json::from_str(&first) {
        Ok(message) => message,
        Err(_) => {
            let _ =
                send_line(&mut write, &ServerMessage::Auth { ok: false, message: Some("Malformed greeting.".into()) })
                    .await;
            return;
        }
    };
    let ClientMessage::Auth { password: given } = message else {
        let _ = send_line(&mut write, &ServerMessage::Auth { ok: false, message: Some("Sign in first.".into()) }).await;
        return;
    };
    if !password_matches(&password, &given) {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let _ =
            send_line(&mut write, &ServerMessage::Auth { ok: false, message: Some("Wrong password.".into()) }).await;
        return;
    }
    if send_line(&mut write, &ServerMessage::Auth { ok: true, message: None }).await.is_err() {
        return;
    }

    let (output, mut outgoing) = mpsc::unbounded_channel::<ServerMessage>();
    let writer = tauri::async_runtime::spawn(async move {
        while let Some(message) = outgoing.recv().await {
            let Ok(mut line) = serde_json::to_string(&message) else { continue };
            line.push('\n');
            if write.write_all(line.as_bytes()).await.is_err() || write.flush().await.is_err() {
                break;
            }
        }
    });

    let background: Arc<Mutex<Vec<tauri::async_runtime::JoinHandle<()>>>> = Arc::new(Mutex::new(Vec::new()));
    let log_streams: Arc<Mutex<HashMap<u64, tauri::async_runtime::JoinHandle<()>>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let mut subscribed = false;

    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(message) = serde_json::from_str::<ClientMessage>(&line) else { continue };
        match message {
            ClientMessage::Auth { .. } => {}
            ClientMessage::CloseLog { stream } => {
                if let Some(task) = log_streams.lock().unwrap_or_else(|p| p.into_inner()).remove(&stream) {
                    task.abort();
                }
            }
            ClientMessage::Call { id, command, args } => {
                if command == "subscribe" {
                    let state = app.state::<AppState>();
                    let snapshot = match state.core() {
                        Ok(core) => {
                            if subscribed {
                                crate::bridge::snapshot(core)
                            } else {
                                subscribed = true;
                                let send = output.clone();
                                let (snapshot, task) = crate::bridge::subscribe_task(core, move |event| {
                                    send.send(ServerMessage::Event { event }).is_ok()
                                });
                                background.lock().unwrap_or_else(|p| p.into_inner()).push(task);
                                snapshot
                            }
                        }
                        Err(error) => {
                            let _ = output.send(ServerMessage::Reply {
                                id,
                                result: RemoteResult::Error { error: error.clone(), message: error.message() },
                            });
                            continue;
                        }
                    };
                    let _ = output.send(ServerMessage::Reply { id, result: to_remote(Ok(snapshot)) });
                    continue;
                }
                if command == "open_log" {
                    let result = open_log_stream(&app, &output, &log_streams, args).await;
                    let _ = output.send(ServerMessage::Reply { id, result });
                    continue;
                }
                let app = app.clone();
                let output = output.clone();
                tauri::async_runtime::spawn(async move {
                    let result = handle_call(&app, connection_id, &command, args).await;
                    let _ = output.send(ServerMessage::Reply { id, result });
                });
            }
        }
    }

    for task in background.lock().unwrap_or_else(|p| p.into_inner()).drain(..) {
        task.abort();
    }
    for (_, task) in log_streams.lock().unwrap_or_else(|p| p.into_inner()).drain() {
        task.abort();
    }
    let state = app.state::<AppState>();
    crate::files::drop_connection(&state.files, connection_id).await;
    drop(output);
    drop(writer);
}

async fn open_log_stream(
    app: &AppHandle,
    output: &mpsc::UnboundedSender<ServerMessage>,
    log_streams: &Arc<Mutex<HashMap<u64, tauri::async_runtime::JoinHandle<()>>>>,
    args: Value,
) -> RemoteResult {
    let args: OpenLogArgs = match parse(args) {
        Ok(args) => args,
        Err(error) => return error,
    };
    let state = app.state::<AppState>();
    let core = match state.core() {
        Ok(core) => core,
        Err(error) => return error_result(CommandError::from(error)),
    };
    match crate::logs::remote_lines(core, args.source).await {
        Ok((buffered, receiver)) => {
            let stream = args.stream;
            let output = (*output).clone();
            let task = tauri::async_runtime::spawn(async move {
                crate::logs::remote_batches(buffered, receiver, move |batch| {
                    output.send(ServerMessage::Log { stream, batch }).is_ok()
                })
                .await;
            });
            if let Some(previous) = log_streams.lock().unwrap_or_else(|p| p.into_inner()).insert(stream, task) {
                previous.abort();
            }
            to_remote(Ok(()))
        }
        Err(error) => error_result(error),
    }
}

#[derive(Deserialize)]
struct OpenLogArgs {
    stream: u64,
    source: LogSource,
}

// MARK: Host commands

fn parse<T: DeserializeOwned>(args: Value) -> Result<T, RemoteResult> {
    serde_json::from_value(args).map_err(|error| RemoteResult::Error {
        error: AppdError::TargetUnavailable("malformed request".into()),
        message: format!("The request couldn’t be read: {error}."),
    })
}

fn error_result(error: CommandError) -> RemoteResult {
    RemoteResult::Error { error: error.error, message: error.message }
}

fn to_remote<T: Serialize>(result: CommandResult<T>) -> RemoteResult {
    match result {
        Ok(data) => match serde_json::to_value(data) {
            Ok(data) => RemoteResult::Ok { data },
            Err(error) => RemoteResult::Error {
                error: AppdError::TargetUnavailable(error.to_string()),
                message: format!("The server couldn’t send its answer: {error}."),
            },
        },
        Err(error) => error_result(error),
    }
}

async fn handle_call(app: &AppHandle, connection_id: u64, command: &str, args: Value) -> RemoteResult {
    let state = app.state::<AppState>();
    match command {
        "start_service" => {
            let a: ServiceStartArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::services::start_service(state, a.service_id, a.port).await)
        }
        "stop_service" => {
            let a: ServiceIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            let result = crate::services::stop_service(state, a.service_id).await;
            to_remote(result)
        }
        "restart_service" => {
            let a: ServiceIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::services::restart_service(state, a.service_id).await)
        }
        "stop_holder_and_start" => {
            let a: StopHolderArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::services::stop_holder_and_start(state, a.service_id, a.holder).await)
        }
        "start_all" => {
            let a: ProjectIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::services::start_all(state, a.project_id).await)
        }
        "stop_all" => {
            let a: ProjectIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::services::stop_all(state, a.project_id).await)
        }
        "run_stats" => {
            let a: RunStatsArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::services::run_stats(state, a.service_id, a.previous).await)
        }
        "listeners" => to_remote(crate::listeners::listeners(state).await),
        "stop_listener" => {
            let a: StopListenerArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::listeners::stop_listener(state, a.target, a.listener).await)
        }
        "open_folder" => {
            let a: OpenFolderArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::desktop::open_folder(state, a.folder, a.app).await)
        }
        "suggested_project_key" => {
            let a: SuggestedProjectArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::editors::suggested_project_key(state, a.name, a.excluding).await)
        }
        "suggested_service_key" => {
            let a: SuggestedServiceArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::editors::suggested_service_key(state, a.project_id, a.name, a.excluding).await)
        }
        "add_project" => {
            let a: AddProjectArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::editors::add_project(state, a.name, a.services).await)
        }
        "edit_project" => {
            let a: EditProjectArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::editors::edit_project(state, a.project_id, a.name).await)
        }
        "remove_project" => {
            let a: ProjectIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::editors::remove_project(state, a.project_id).await)
        }
        "add_service" => {
            let a: AddServiceArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::editors::add_service(state, a.project_id, a.service).await)
        }
        "edit_service" => {
            let a: EditServiceArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::editors::edit_service(state, a.service_id, a.service).await)
        }
        "add_services" => {
            let a: AddServicesArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::editors::add_services(state, a.project_id, a.services).await)
        }
        "remove_service" => {
            let a: ServiceIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::editors::remove_service(state, a.service_id).await)
        }
        "service_relations" => {
            let a: ServiceIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::editors::service_relations(state, a.service_id).await)
        }
        "scan_folder" => {
            let a: ScanFolderArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::editors::scan_folder(state, a.path).await)
        }
        "scan_project" => {
            let a: ProjectIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::editors::scan_project(state, a.project_id).await)
        }
        "save_environment" => {
            let a: SaveEnvironmentArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::editors::save_environment(state, a.project_id, a.variables, a.profiles, a.active).await)
        }
        "set_active_profile" => {
            let a: SetActiveProfileArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::editors::set_active_profile(state, a.project_id, a.profile_id).await)
        }
        "read_project_file_text" => {
            let a: ReadProjectFileTextArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            let result = match state.core() {
                Ok(core) => crate::editors::preview_text(core, &a.text, a.file_name),
                Err(error) => Err(CommandError::from(error)),
            };
            to_remote(result)
        }
        "import_project_text" => {
            let a: ImportProjectTextArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            let result = match state.core() {
                Ok(core) => crate::editors::import_text(core, &a.text, a.file_name, a.choice).await,
                Err(error) => Err(CommandError::from(error)),
            };
            to_remote(result)
        }
        "export_project" => {
            let a: ProjectIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            let result = match state.core() {
                Ok(core) => crate::editors::export_text(core, a.project_id),
                Err(error) => Err(CommandError::from(error)),
            };
            to_remote(result)
        }
        "project_name" => {
            let a: ProjectIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            let result = state
                .core()
                .and_then(|core| core.library.project(a.project_id))
                .map(|project| project.name.to_string())
                .map_err(CommandError::from);
            to_remote(result)
        }
        "launch_checks" => to_remote(crate::launch::launch_checks(state).await),
        "dismiss_unreadable_files" => {
            let a: RevealArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::launch::dismiss_unreadable_files(state, a.reveal).await)
        }
        "stop_orphans" => to_remote(crate::launch::stop_orphans(state).await),
        "leave_orphans" => to_remote(crate::launch::leave_orphans(state).await),
        "clear_logs" => {
            let a: ClearLogsArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::logs::clear_logs(state, a.service_ids).await)
        }
        "fs_places" => to_remote::<Vec<crate::files::FilePlace>>(Ok(crate::files::places(&state))),
        "fs_list" => {
            let a: FsPathArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::files::list_dir(&a.path))
        }
        "fs_mkdir" => {
            let a: FsPathArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::files::make_dir(&a.path))
        }
        "fs_remove" => {
            let a: FsPathArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::files::remove_path(&a.path))
        }
        "fs_extract_start" => {
            let a: FsPathArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::files::extract_start(&state.files, connection_id, a.path).await)
        }
        "fs_extract_poll" => {
            let a: JobIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::files::extract_poll(&state.files, a.job_id).await)
        }
        "fs_upload_begin" => {
            let a: UploadBeginArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::files::upload_begin(&state.files, connection_id, &a.directory, &a.relative).await)
        }
        "fs_upload_chunk" => {
            let a: UploadChunkArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::files::upload_chunk(&state.files, a.upload_id, &a.data).await)
        }
        "fs_upload_finish" => {
            let a: UploadIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::files::upload_finish(&state.files, a.upload_id).await)
        }
        "fs_upload_abort" => {
            let a: UploadIdArgs = match parse(args) {
                Ok(a) => a,
                Err(e) => return e,
            };
            to_remote(crate::files::upload_abort(&state.files, a.upload_id).await)
        }
        _ => RemoteResult::Error {
            error: AppdError::TargetUnavailable("unknown command".into()),
            message: format!("This server doesn’t know the command “{command}”."),
        },
    }
}

#[derive(Deserialize)]
struct ServiceStartArgs {
    service_id: Id,
    port: Option<u16>,
}
#[derive(Deserialize)]
struct ServiceIdArgs {
    service_id: Id,
}
#[derive(Deserialize)]
struct ProjectIdArgs {
    project_id: Id,
}
#[derive(Deserialize)]
struct StopHolderArgs {
    service_id: Id,
    holder: Listener,
}
#[derive(Deserialize)]
struct RunStatsArgs {
    service_id: Id,
    previous: Option<RunStats>,
}
#[derive(Deserialize)]
struct StopListenerArgs {
    target: ExecutionTarget,
    listener: Listener,
}
#[derive(Deserialize)]
struct OpenFolderArgs {
    folder: Folder,
    app: FolderApp,
}
#[derive(Deserialize)]
struct SuggestedProjectArgs {
    name: String,
    excluding: Option<Id>,
}
#[derive(Deserialize)]
struct SuggestedServiceArgs {
    project_id: Id,
    name: String,
    excluding: Option<Id>,
}
#[derive(Deserialize)]
struct AddProjectArgs {
    name: String,
    services: Vec<SuggestionEdit>,
}
#[derive(Deserialize)]
struct EditProjectArgs {
    project_id: Id,
    name: String,
}
#[derive(Deserialize)]
struct AddServiceArgs {
    project_id: Id,
    service: ServiceEdit,
}
#[derive(Deserialize)]
struct EditServiceArgs {
    service_id: Id,
    service: ServiceEdit,
}
#[derive(Deserialize)]
struct AddServicesArgs {
    project_id: Id,
    services: Vec<SuggestionEdit>,
}
#[derive(Deserialize)]
struct ScanFolderArgs {
    path: String,
}
#[derive(Deserialize)]
struct SaveEnvironmentArgs {
    project_id: Id,
    variables: Vec<VariableEdit>,
    profiles: Vec<ProfileEdit>,
    active: Option<u32>,
}
#[derive(Deserialize)]
struct SetActiveProfileArgs {
    project_id: Id,
    profile_id: Option<Id>,
}
#[derive(Deserialize)]
struct ReadProjectFileTextArgs {
    file_name: String,
    text: String,
}
#[derive(Deserialize)]
struct ImportProjectTextArgs {
    file_name: String,
    text: String,
    choice: Option<ImportChoice>,
}
#[derive(Deserialize)]
struct RevealArgs {
    reveal: bool,
}
#[derive(Deserialize)]
struct ClearLogsArgs {
    service_ids: Vec<Id>,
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

pub struct RemoteConn {
    connected: AtomicBool,
    outgoing: mpsc::UnboundedSender<String>,
    next_id: AtomicU64,
    next_stream: AtomicU64,
    pending: Mutex<HashMap<u64, oneshot::Sender<Result<Value, CommandError>>>>,
    events: Mutex<Vec<mpsc::UnboundedSender<CoreEvent>>>,
    logs: Mutex<HashMap<u64, mpsc::UnboundedSender<LogBatch>>>,
}

fn lost_error() -> CommandError {
    CommandError::new(AppdError::TargetUnavailable("connection lost".into()), LOST_MESSAGE)
}

fn unreachable_error(server: &ServerConfig, reason: impl std::fmt::Display) -> CommandError {
    let place =
        if server.name.trim().is_empty() { format!("{}:{}", server.host, server.port) } else { server.name.clone() };
    CommandError::new(
        AppdError::TargetUnavailable(reason.to_string()),
        format!(
            "Couldn’t reach {place}. Check the address, that appd is running there, and that Allow LAN access is on."
        ),
    )
}

impl RemoteConn {
    pub async fn connect(server: &ServerConfig) -> CommandResult<Arc<RemoteConn>> {
        let address = format!("{}:{}", server.host.trim(), server.port);
        let stream = match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&address)).await {
            Ok(Ok(stream)) => stream,
            Ok(Err(error)) => return Err(unreachable_error(server, error)),
            Err(_) => return Err(unreachable_error(server, "timed out")),
        };
        let _ = stream.set_nodelay(true);
        let (read, mut write) = stream.into_split();
        let auth = ClientMessage::Auth { password: server.password.clone() };
        let mut line = serde_json::to_string(&auth).expect("auth encodes");
        line.push('\n');
        match tokio::time::timeout(CONNECT_TIMEOUT, async {
            write.write_all(line.as_bytes()).await?;
            write.flush().await
        })
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(error)) => return Err(unreachable_error(server, error)),
            Err(_) => return Err(unreachable_error(server, "timed out")),
        }
        let mut lines = BufReader::new(read).lines();
        let first = match tokio::time::timeout(AUTH_TIMEOUT, lines.next_line()).await {
            Ok(Ok(Some(line))) => line,
            Ok(Err(error)) => return Err(unreachable_error(server, error)),
            Ok(Ok(None)) => return Err(unreachable_error(server, "it closed the connection")),
            Err(_) => return Err(unreachable_error(server, "timed out")),
        };
        let accepted = match serde_json::from_str::<ServerMessage>(&first) {
            Ok(ServerMessage::Auth { ok, message }) => (ok, message),
            _ => {
                return Err(CommandError::new(
                    AppdError::TargetUnavailable("not an appd server".into()),
                    format!("The address {} answered, but it isn’t another appd.", address),
                ));
            }
        };
        if !accepted.0 {
            let message = accepted.1.unwrap_or_else(|| "Wrong password.".to_string());
            return Err(CommandError::new(
                AppdError::TargetUnavailable("sign in refused".into()),
                format!("{} Sign in was refused: {message}", server.name.trim()),
            ));
        }
        let (outgoing, mut queue) = mpsc::unbounded_channel::<String>();
        tauri::async_runtime::spawn(async move {
            while let Some(line) = queue.recv().await {
                if write.write_all(line.as_bytes()).await.is_err() || write.flush().await.is_err() {
                    return;
                }
            }
        });
        let conn = Arc::new(RemoteConn {
            connected: AtomicBool::new(true),
            outgoing,
            next_id: AtomicU64::new(1),
            next_stream: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
            events: Mutex::new(Vec::new()),
            logs: Mutex::new(HashMap::new()),
        });
        let weak = Arc::downgrade(&conn);
        tauri::async_runtime::spawn(async move {
            while let Ok(Some(line)) = lines.next_line().await {
                let Some(conn) = weak.upgrade() else { return };
                let Ok(message) = serde_json::from_str::<ServerMessage>(&line) else { continue };
                conn.receive(message);
            }
            if let Some(conn) = weak.upgrade() {
                conn.disconnected();
            }
        });
        Ok(conn)
    }

    fn receive(&self, message: ServerMessage) {
        match message {
            ServerMessage::Auth { .. } => {}
            ServerMessage::Reply { id, result } => {
                let result = match result {
                    RemoteResult::Ok { data } => Ok(data),
                    RemoteResult::Error { error, message } => Err(CommandError { error, message }),
                };
                if let Some(pending) = self.pending.lock().unwrap_or_else(|p| p.into_inner()).remove(&id) {
                    let _ = pending.send(result);
                }
            }
            ServerMessage::Event { event } => {
                self.events
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .retain(|sender| sender.send(event.clone()).is_ok());
            }
            ServerMessage::Log { stream, batch } => {
                let mut logs = self.logs.lock().unwrap_or_else(|p| p.into_inner());
                let failed = logs.get(&stream).is_some_and(|sender| sender.send(batch).is_err());
                if failed {
                    logs.remove(&stream);
                }
            }
        }
    }

    fn disconnected(&self) {
        self.connected.store(false, Ordering::SeqCst);
        for (_, pending) in self.pending.lock().unwrap_or_else(|p| p.into_inner()).drain() {
            let _ = pending.send(Err(lost_error()));
        }
        self.events.lock().unwrap_or_else(|p| p.into_inner()).clear();
        self.logs.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }

    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::SeqCst)
    }

    fn send(&self, message: &ClientMessage) -> Result<(), ()> {
        let mut line = serde_json::to_string(message).map_err(|_| ())?;
        line.push('\n');
        self.outgoing.send(line).map_err(|_| ())
    }

    pub async fn call<T: DeserializeOwned>(&self, command: &str, args: Value) -> CommandResult<T> {
        if !self.is_connected() {
            return Err(lost_error());
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = oneshot::channel();
        self.pending.lock().unwrap_or_else(|p| p.into_inner()).insert(id, sender);
        let message = ClientMessage::Call { id, command: command.to_string(), args };
        if self.send(&message).is_err() {
            self.pending.lock().unwrap_or_else(|p| p.into_inner()).remove(&id);
            return Err(lost_error());
        }
        let value = match receiver.await {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => return Err(error),
            Err(_) => return Err(lost_error()),
        };
        serde_json::from_value(value).map_err(|error| {
            CommandError::new(
                AppdError::TargetUnavailable(error.to_string()),
                "The server sent an answer this version of appd can’t read.",
            )
        })
    }

    pub fn add_event_listener(&self, sender: mpsc::UnboundedSender<CoreEvent>) {
        self.events.lock().unwrap_or_else(|p| p.into_inner()).push(sender);
    }

    pub async fn open_log(&self, source: LogSource) -> CommandResult<(u64, mpsc::UnboundedReceiver<LogBatch>)> {
        let stream = self.next_stream.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = mpsc::unbounded_channel();
        self.logs.lock().unwrap_or_else(|p| p.into_inner()).insert(stream, sender);
        let result: CommandResult<()> =
            self.call("open_log", serde_json::json!({ "stream": stream, "source": source })).await;
        match result {
            Ok(()) => Ok((stream, receiver)),
            Err(error) => {
                self.logs.lock().unwrap_or_else(|p| p.into_inner()).remove(&stream);
                Err(error)
            }
        }
    }

    pub fn close_log_stream(&self, stream: u64) {
        self.logs.lock().unwrap_or_else(|p| p.into_inner()).remove(&stream);
        let _ = self.send(&ClientMessage::CloseLog { stream });
    }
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
    match RemoteConn::connect(&server).await {
        Ok(conn) => {
            slot.connection = Some(conn.clone());
            Some(Ok(conn))
        }
        Err(error) => {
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
        Ok(conn) => conn.call(command, args).await,
        Err(error) => Err(error),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_must_match_exactly() {
        assert!(password_matches("secret", "secret"));
        assert!(!password_matches("secret", "Secret"));
        assert!(!password_matches("secret", "sec"));
        assert!(!password_matches("", "something"));
    }
}
