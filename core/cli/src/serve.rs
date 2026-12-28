//! `appd serve`: a headless LAN host for existing desktop clients.
//!
//! It connects to this machine's shared core as the persistent desktop
//! client would (so Runs stay up while it serves), keeps the configuration
//! in sync with the core, and answers desktop LAN commands from the core.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use engine::lan::{self, Host, HostFuture, LanError, ServerMessage};
use engine::remote::{Client, Remote};
use engine::{
    Ansi, AppChanges, AppEvent, AppLibrary, AppRunState, AppScanner, AppStatus, AppdError, Id, Key, LocalUrl, NewApp,
    Origin, OutputChannel, OutputLine, RunStats, Span, VariableInput,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::arguments::ServeArgs;
use crate::context::Context;

const ORIGIN: Origin = Origin::MainWindow;
const LOG_BATCH_INTERVAL: Duration = Duration::from_millis(16);
const MAX_BATCH_LINES: usize = 10_000;

pub fn run(context: &Context, args: ServeArgs) -> Result<(), String> {
    let password = std::fs::read_to_string(&args.password_file)
        .map_err(|error| format!("Couldn't read the password file {}: {error}", args.password_file))?;
    let password = password.trim_end_matches(['\r', '\n']).to_string();
    if password.is_empty() {
        return Err(format!("The password file {} is empty.", args.password_file));
    }
    let bind = format!("{}:{}", args.bind, args.port)
        .parse::<SocketAddr>()
        .map_err(|error| format!("Couldn't use {} as the bind address: {error}", args.bind))?;
    let library = context.library()?.clone();
    let remote = context.connect_as(Client::App)?;
    let runtime = context.runtime()?;
    let storage_root = context.storage_root().to_path_buf();

    runtime.block_on(async move {
        remote.set_library(library.snapshot()).await.map_err(|error| error.message())?;
        let host = Arc::new(HeadlessHost::new(library.clone(), remote.clone(), storage_root));
        // Another client (e.g. the CLI) saved the configuration: read it again.
        let saves = remote.library_saved();
        let save_library = library.clone();
        tokio::spawn(async move {
            let mut saves = saves;
            while let Some(origin) = saves.recv().await {
                let library = save_library.clone();
                let _ = tokio::task::spawn_blocking(move || library.reload(origin)).await;
            }
        });
        let mut signals =
            crate::signals::Signals::new().map_err(|error| format!("Couldn't watch for Ctrl-C: {error}"))?;
        let shutdown = async {
            signals.next().await;
        };
        eprintln!("appd: serving LAN clients on {bind}");
        lan::serve(bind, password, host, 0, shutdown)
            .await
            .map_err(|error| format!("Couldn't listen for LAN access on {bind}: {error}"))
    })
}

struct HeadlessHost {
    library: Arc<AppLibrary>,
    remote: Remote,
    storage_root: PathBuf,
    subscribed: Mutex<HashSet<u64>>,
    unreadable_reported: AtomicBool,
    background: Mutex<HashMap<u64, Vec<JoinHandle<()>>>>,
    log_streams: Mutex<HashMap<u64, HashMap<u64, JoinHandle<()>>>>,
}

impl HeadlessHost {
    fn new(library: Arc<AppLibrary>, remote: Remote, storage_root: PathBuf) -> HeadlessHost {
        HeadlessHost {
            library,
            remote,
            storage_root,
            subscribed: Mutex::new(HashSet::new()),
            unreadable_reported: AtomicBool::new(false),
            background: Mutex::new(HashMap::new()),
            log_streams: Mutex::new(HashMap::new()),
        }
    }

    async fn sync_library(&self) -> Result<(), LanError> {
        self.remote.set_library(self.library.snapshot()).await?;
        self.remote.announce_library_saved(ORIGIN).await?;
        Ok(())
    }

    /// What the desktop host sends when a start is blocked by a taken Port:
    /// who holds it, where else the App could start, and who depends on it.
    async fn blocked_start(&self, app_id: Id, status: &AppStatus) -> Result<Value, LanError> {
        let failure = status.run.as_ref().and_then(|run| run.failure.clone());
        let (AppRunState::Failed, Some(AppdError::PortConflict { port, owner })) = (status.state, failure) else {
            return Ok(Value::Null);
        };
        let next_free_port = self.remote.next_free_port(app_id).await?;
        let apps = self.library.apps();
        let holder = owner.map(|owner| {
            let listener = *owner;
            let owner = listener.owner_description(&apps);
            let reason_not_stoppable = listener.reason_not_stoppable().map(|reason| reason.message());
            json!({
                "listener": listener,
                "owner": owner,
                "reasonNotStoppable": reason_not_stoppable,
            })
        });
        let dependents: Vec<String> = self.library.dependents(app_id).iter().map(|app| app.key.to_string()).collect();
        Ok(json!({
            "appId": app_id,
            "port": port,
            "holder": holder,
            "nextFreePort": next_free_port,
            "dependents": dependents,
        }))
    }
}

async fn batch_logs<T: Send + 'static>(
    initial: Vec<Value>,
    mut receiver: mpsc::UnboundedReceiver<T>,
    convert: impl Fn(T) -> Value + Send + 'static,
    stream: u64,
    output: mpsc::UnboundedSender<ServerMessage>,
) {
    let mut pending: VecDeque<Value> = initial.into_iter().collect();
    let mut skipped = 0u32;
    while pending.len() > MAX_BATCH_LINES {
        pending.pop_front();
        skipped += 1;
    }
    let mut ticker = tokio::time::interval(LOG_BATCH_INTERVAL);
    loop {
        tokio::select! {
            line = receiver.recv() => match line {
                Some(line) => {
                    if pending.len() == MAX_BATCH_LINES {
                        pending.pop_front();
                        skipped += 1;
                    }
                    pending.push_back(convert(line));
                }
                None => {
                    let batch = json!({
                        "lines": pending.drain(..).collect::<Vec<_>>(),
                        "skipped": skipped,
                        "isFinished": true,
                    });
                    let _ = output.send(ServerMessage::Log { stream, batch });
                    return;
                }
            },
            _ = ticker.tick() => {
                if !pending.is_empty() {
                    let batch = json!({
                        "lines": pending.drain(..).collect::<Vec<_>>(),
                        "skipped": skipped,
                        "isFinished": false,
                    });
                    skipped = 0;
                    if output.send(ServerMessage::Log { stream, batch }).is_err() {
                        return;
                    }
                }
            }
        }
    }
}

impl Host for HeadlessHost {
    fn call(&self, _connection_id: u64, command: String, args: Value) -> HostFuture<'_, Result<Value, LanError>> {
        Box::pin(async move { self.handle_call(&command, args).await })
    }

    fn subscribe(
        &self,
        connection_id: u64,
        output: mpsc::UnboundedSender<ServerMessage>,
    ) -> HostFuture<'_, Result<Value, LanError>> {
        Box::pin(async move {
            let mut subscribed = self.subscribed.lock().unwrap_or_else(|p| p.into_inner());
            if !subscribed.insert(connection_id) {
                drop(subscribed);
                return Ok(snapshot_value(self.library.snapshot(), self.remote.statuses()));
            }
            let (library_snapshot, mut library_events) = self.library.subscribe();
            let (statuses, mut app_events) = self.remote.subscribe();
            let snapshot = snapshot_value(library_snapshot, statuses);
            let task = tokio::spawn(async move {
                loop {
                    let event = tokio::select! {
                        Some(event) = library_events.recv() => json!({ "kind": "library", "event": event }),
                        Some(event) = app_events.recv() => match event {
                            AppEvent::AppStateChanged(status) => json!({ "kind": "status", "event": status_view(&status) }),
                            _ => continue,
                        },
                        else => return,
                    };
                    if output.send(ServerMessage::Event { event }).is_err() {
                        return;
                    }
                }
            });
            self.background.lock().unwrap_or_else(|p| p.into_inner()).entry(connection_id).or_default().push(task);
            drop(subscribed);
            Ok(snapshot)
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
            let source: LogSource = parse(args.get("source").cloned().unwrap_or(Value::Null))?;
            let task = match source {
                LogSource::Run { run_id } => {
                    let (lines, receiver) = self.remote.subscribe_to_run(run_id).await?;
                    let initial: Vec<Value> = lines.iter().map(|line| log_line(line, None)).collect();
                    tokio::spawn(batch_logs(initial, receiver, move |line| log_line(&line, None), stream, output))
                }
                LogSource::Apps { app_ids } => {
                    let ids: HashSet<Id> = app_ids.into_iter().collect();
                    let (lines, receiver) = self.remote.subscribe_to_apps(ids).await?;
                    let initial: Vec<Value> =
                        lines.iter().map(|line| log_line(&line.line, Some(line.app_id))).collect();
                    tokio::spawn(batch_logs(
                        initial,
                        receiver,
                        move |line| log_line(&line.line, Some(line.app_id)),
                        stream,
                        output,
                    ))
                }
            };
            let mut streams = self.log_streams.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(previous) = streams.entry(connection_id).or_default().insert(stream, task) {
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
        })
    }
}

impl HeadlessHost {
    async fn handle_call(&self, command: &str, args: Value) -> Result<Value, LanError> {
        match command {
            "start_app" => {
                let a: AppStartArgs = parse(args)?;
                let status = self.remote.start(a.app_id, a.port, ORIGIN).await?;
                self.blocked_start(a.app_id, &status).await
            }
            "stop_app" => {
                let a: AppIdArgs = parse(args)?;
                self.remote.stop(a.app_id, ORIGIN).await?;
                Ok(Value::Null)
            }
            "restart_app" => {
                let a: AppIdArgs = parse(args)?;
                let status = self.remote.restart(a.app_id, ORIGIN).await?;
                self.blocked_start(a.app_id, &status).await
            }
            "stop_holder_and_start" => {
                let a: StopHolderArgs = parse(args)?;
                self.remote.stop_listener(&a.holder, ORIGIN).await?;
                let status = self.remote.start(a.app_id, None, ORIGIN).await?;
                self.blocked_start(a.app_id, &status).await
            }
            "start_all" => {
                self.remote.start_all(ORIGIN).await?;
                Ok(Value::Null)
            }
            "stop_all" => {
                self.remote.stop_all(ORIGIN).await?;
                Ok(Value::Null)
            }
            "run_stats" => {
                let a: RunStatsArgs = parse(args)?;
                ok(self.remote.run_stats(a.app_id, a.previous).await?)
            }
            "listeners" => {
                let apps = self.library.apps();
                let listeners = self.remote.listeners().await?;
                let details: Vec<Value> = listeners
                    .into_iter()
                    .map(|listener| {
                        json!({
                            "listener": listener,
                            "owner": listener.owner_description(&apps),
                            "reasonNotStoppable": listener.reason_not_stoppable().map(|reason| reason.message()),
                        })
                    })
                    .collect();
                Ok(Value::Array(details))
            }
            "stop_listener" => {
                let a: StopListenerArgs = parse(args)?;
                self.remote.stop_listener(&a.listener, ORIGIN).await?;
                Ok(Value::Null)
            }
            "suggested_app_key" => {
                let a: SuggestedAppArgs = parse(args)?;
                ok(engine::suggested_app_key(&self.library.apps(), &a.name, a.excluding))
            }
            "add_app" => {
                let a: AddAppArgs = parse(args)?;
                let (new, variables, dependencies) = a.app.into_new_app()?;
                let app = self.library.add_app(new, variables, dependencies, ORIGIN)?;
                self.sync_library().await?;
                ok(app)
            }
            "edit_app" => {
                let a: EditAppArgs = parse(args)?;
                let changes = a.app.into_changes()?;
                self.library.edit_app(a.app_id, changes, ORIGIN)?;
                self.sync_library().await?;
                Ok(Value::Null)
            }
            "add_apps" => {
                let a: AddAppsArgs = parse(args)?;
                let apps = a.apps.into_iter().map(SuggestionEdit::into_new_app).collect::<Result<Vec<_>, _>>()?;
                let apps = self.library.add_apps(apps, ORIGIN)?;
                self.sync_library().await?;
                ok(apps)
            }
            "remove_app" => {
                let a: AppIdArgs = parse(args)?;
                self.library.app(a.app_id)?;
                self.remote.set_library(self.library.snapshot()).await?;
                self.remote.stop(a.app_id, ORIGIN).await?;
                self.library.remove_app(a.app_id, ORIGIN)?;
                self.remote.remove_logs(a.app_id).await?;
                self.sync_library().await?;
                Ok(Value::Null)
            }
            "app_relations" => {
                let a: AppIdArgs = parse(args)?;
                self.library.app(a.app_id)?;
                let cycles: Vec<Value> = self
                    .library
                    .apps()
                    .iter()
                    .filter(|other| other.id != a.app_id)
                    .filter_map(|other| {
                        let keys = self.library.dependency_cycle(a.app_id, other.id)?;
                        Some(json!({ "appId": other.id, "message": AppdError::DependencyCycle(keys).message() }))
                    })
                    .collect();
                let dependents: Vec<String> =
                    self.library.dependents(a.app_id).iter().map(|app| app.key.to_string()).collect();
                ok(json!({ "cycles": cycles, "dependents": dependents }))
            }
            "scan_folder" => {
                let a: ScanFolderArgs = parse(args)?;
                ok(AppScanner::default().scan_folder(&a.path))
            }
            "export_config" => ok(engine::export_config_text(&self.storage_root)?),
            "import_config_text" => {
                let a: ImportConfigArgs = parse(args)?;
                self.remote.stop_every_run(ORIGIN).await?;
                engine::import_config_text(&self.storage_root, &a.text)?;
                self.library.reload(ORIGIN)?;
                self.sync_library().await?;
                Ok(Value::Null)
            }
            "clear_logs" => {
                let a: ClearLogsArgs = parse(args)?;
                for app_id in a.app_ids {
                    self.remote.clear_buffer(app_id).await?;
                }
                Ok(Value::Null)
            }
            "launch_checks" => {
                let unreadable_files: Vec<String> = if self.unreadable_reported.load(Ordering::Relaxed) {
                    Vec::new()
                } else {
                    self.library.unreadable_files().iter().map(|file| file.description()).collect()
                };
                let apps = self.library.apps();
                let orphans: Vec<String> =
                    self.remote.orphans().await?.iter().map(|orphan| orphan.description(&apps)).collect();
                ok(json!({ "unreadableFiles": unreadable_files, "orphans": orphans }))
            }
            "dismiss_unreadable_files" => {
                let a: RevealArgs = parse(args)?;
                if a.reveal {
                    return Err(unsupported(command));
                }
                self.unreadable_reported.store(true, Ordering::Relaxed);
                Ok(Value::Null)
            }
            "stop_orphans" => {
                let orphans = self.remote.orphans().await?;
                self.remote.stop_orphans(&orphans).await?;
                Ok(Value::Null)
            }
            "leave_orphans" => {
                let orphans = self.remote.orphans().await?;
                self.remote.leave_orphans(&orphans).await?;
                Ok(Value::Null)
            }
            "open_log" => Err(unsupported(command)),
            _ => Err(unsupported(command)),
        }
    }
}

fn unsupported(command: &str) -> LanError {
    LanError::new(
        AppdError::RemoteUnavailable("not supported by a headless server".into()),
        format!("This headless appd server doesn’t support “{command}”."),
    )
}

fn ok<T: serde::Serialize>(value: T) -> Result<Value, LanError> {
    serde_json::to_value(value).map_err(|error| {
        LanError::new(
            AppdError::RemoteUnavailable(error.to_string()),
            format!("The server couldn’t send its answer: {error}."),
        )
    })
}

fn parse<T: serde::de::DeserializeOwned>(args: Value) -> Result<T, LanError> {
    serde_json::from_value(args).map_err(|error| {
        LanError::new(
            AppdError::RemoteUnavailable("malformed request".into()),
            format!("The request couldn’t be read: {error}."),
        )
    })
}

fn status_view(status: &AppStatus) -> Value {
    let mut value = serde_json::to_value(status).expect("status serializes");
    let failure_message = status.run.as_ref().and_then(|run| run.failure.as_ref()).map(AppdError::message);
    if let Some(object) = value.as_object_mut() {
        object.insert("failureMessage".into(), json!(failure_message));
    }
    value
}

fn snapshot_value(snapshot: engine::LibrarySnapshot, statuses: HashMap<Id, AppStatus>) -> Value {
    let mut object = serde_json::Map::new();
    object.insert("apps".into(), serde_json::to_value(snapshot.apps).unwrap_or(Value::Null));
    let statuses: Vec<Value> = statuses.values().map(status_view).collect();
    object.insert("statuses".into(), Value::Array(statuses));
    Value::Object(object)
}

// MARK: Logs

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum LogSource {
    #[serde(rename_all = "camelCase")]
    Run { run_id: Id },
    #[serde(rename_all = "camelCase")]
    Apps { app_ids: Vec<Id> },
}

fn log_line(line: &OutputLine, app_id: Option<Id>) -> Value {
    let styled = Ansi::parse(&line.text);
    let links = if line.channel == OutputChannel::Appd { Vec::new() } else { log_links(&styled.spans) };
    json!({
        "appId": app_id,
        "channel": line.channel,
        "spans": styled.spans,
        "links": links,
    })
}

fn log_links(spans: &[Span]) -> Vec<Value> {
    let text: String = spans.iter().map(|span| span.text.as_str()).collect();
    if !text.contains("http") {
        return Vec::new();
    }
    let utf16 = |byte: usize| text[..byte].encode_utf16().count() as u32;
    LocalUrl::matches(&text)
        .into_iter()
        .map(|(range, url)| json!({ "start": utf16(range.start), "end": utf16(range.end), "url": url }))
        .collect()
}

// MARK: Request shapes (the desktop LAN client's JSON)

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
    holder: engine::Listener,
}

#[derive(Deserialize)]
struct StopListenerArgs {
    listener: engine::Listener,
}

#[derive(Deserialize)]
struct RunStatsArgs {
    app_id: Id,
    previous: Option<RunStats>,
}

#[derive(Deserialize)]
struct SuggestedAppArgs {
    name: String,
    excluding: Option<Id>,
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
struct VariableEdit {
    name: String,
    value: String,
}

fn variable_input(edit: VariableEdit) -> VariableInput {
    VariableInput::plain(edit.name, edit.value)
}

fn variable_inputs(edits: Vec<VariableEdit>) -> Vec<VariableInput> {
    edits.into_iter().map(variable_input).collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AppEdit {
    key: String,
    working_directory: String,
    command_line: String,
    port: String,
    variables: Vec<VariableEdit>,
    dependencies: Vec<Id>,
    manual: bool,
    run_before: String,
    restart_time: String,
}

fn parse_key(raw: &str) -> Result<Key, LanError> {
    Key::new(raw.trim()).map_err(LanError::from)
}

fn parse_port(raw: &str) -> Result<Option<i64>, LanError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    trimmed
        .parse::<i64>()
        .map(Some)
        .map_err(|_| LanError::new(AppdError::InvalidPort(0), "The port must be a number, e.g. 3000."))
}

impl AppEdit {
    fn into_new_app(self) -> Result<(NewApp, Vec<VariableInput>, Vec<Id>), LanError> {
        let mut new = NewApp::new(parse_key(&self.key)?, self.command_line);
        new.working_directory = self.working_directory;
        new.port = parse_port(&self.port)?;
        new.manual = self.manual;
        new.run_before = Some(self.run_before);
        new.restart_time = Some(self.restart_time);
        Ok((new, variable_inputs(self.variables), self.dependencies))
    }

    fn into_changes(self) -> Result<AppChanges, LanError> {
        Ok(AppChanges {
            key: Some(parse_key(&self.key)?),
            working_directory: Some(self.working_directory),
            command_line: Some(self.command_line),
            variables: Some(variable_inputs(self.variables)),
            dependencies: Some(self.dependencies),
            manual: Some(self.manual),
            port: Some(parse_port(&self.port)?),
            run_before: Some(Some(self.run_before)),
            restart_time: Some(Some(self.restart_time)),
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SuggestionEdit {
    key: String,
    working_directory: String,
    command_line: String,
    port: String,
    dependency_keys: Vec<String>,
}

impl SuggestionEdit {
    fn into_new_app(self) -> Result<NewApp, LanError> {
        let mut new = NewApp::new(parse_key(&self.key)?, self.command_line);
        new.working_directory = self.working_directory;
        new.port = parse_port(&self.port)?;
        new.dependency_keys = self.dependency_keys.iter().map(|key| parse_key(key)).collect::<Result<Vec<_>, _>>()?;
        Ok(new)
    }
}
