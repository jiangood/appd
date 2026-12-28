//! LAN access between two appd instances.
//!
//! A host serves plain TCP on [`LAN_PORT`], authenticates with a password and
//! then lets a client send the same commands the desktop UI sends. This
//! module holds the wire protocol, the TCP server and the client connection;
//! a host implementation decides what each command does.
//!
//! Traffic is not encrypted: use it only on a trusted local network.

use std::collections::HashMap;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};

use crate::AppdError;

/// The TCP port every appd listens on when LAN access is on.
pub const LAN_PORT: u16 = 47820;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const AUTH_TIMEOUT: Duration = Duration::from_secs(5);

/// A failure crossing the LAN. `error` is the typed core error; `message`
/// is what the user should read.
#[derive(Clone, Debug)]
pub struct LanError {
    pub error: AppdError,
    pub message: String,
}

impl LanError {
    pub fn new(error: AppdError, message: impl Into<String>) -> LanError {
        LanError { error, message: message.into() }
    }
}

impl From<AppdError> for LanError {
    fn from(error: AppdError) -> LanError {
        let message = error.message();
        LanError { error, message }
    }
}

pub type HostFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What a LAN server exposes. The server handles authentication and the
/// connection loop; the host answers commands and streams events and logs.
pub trait Host: Send + Sync + 'static {
    fn call(&self, connection_id: u64, command: String, args: Value) -> HostFuture<'_, Result<Value, LanError>>;

    /// Answers `subscribe` with the snapshot and starts sending `Event`
    /// messages to `output`.
    fn subscribe(
        &self,
        connection_id: u64,
        output: mpsc::UnboundedSender<ServerMessage>,
    ) -> HostFuture<'_, Result<Value, LanError>>;

    /// Answers `open_log` with `Ok(null)` and streams `Log` messages to
    /// `output`.
    fn open_log(
        &self,
        connection_id: u64,
        stream: u64,
        output: mpsc::UnboundedSender<ServerMessage>,
        args: Value,
    ) -> HostFuture<'_, Result<Value, LanError>>;

    fn close_log(&self, connection_id: u64, stream: u64) {
        let _ = (connection_id, stream);
    }

    fn connection_closed(&self, connection_id: u64) -> HostFuture<'_, ()> {
        let _ = connection_id;
        Box::pin(async {})
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ClientMessage {
    Auth { password: String },
    Call { id: u64, command: String, args: Value },
    CloseLog { stream: u64 },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ServerMessage {
    Auth { ok: bool, message: Option<String> },
    Reply { id: u64, result: RemoteResult },
    Event { event: Value },
    Log { stream: u64, batch: Value },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum RemoteResult {
    Ok { data: Value },
    Error { error: AppdError, message: String },
}

impl ServerMessage {
    /// The reply carrying `result` for request `id`.
    fn reply(id: u64, result: Result<Value, LanError>) -> ServerMessage {
        let result = match result {
            Ok(data) => RemoteResult::Ok { data },
            Err(LanError { error, message }) => RemoteResult::Error { error, message },
        };
        ServerMessage::Reply { id, result }
    }
}

pub fn password_matches(expected: &str, given: &str) -> bool {
    let a = expected.as_bytes();
    let b = given.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn send_line<W: AsyncWrite + Unpin>(write: &mut W, message: &ServerMessage) -> Result<(), ()> {
    let mut line = serde_json::to_string(message).map_err(|_| ())?;
    line.push('\n');
    write.write_all(line.as_bytes()).await.map_err(|_| ())?;
    write.flush().await.map_err(|_| ())
}

/// Serves LAN clients on `bind` until `shutdown` completes. An address in use
/// is retried `bind_retries` times, 50 ms apart, so a restarted listener can
/// reclaim its port.
pub async fn serve(
    bind: SocketAddr,
    password: String,
    host: Arc<dyn Host>,
    bind_retries: u32,
    shutdown: impl Future<Output = ()>,
) -> std::io::Result<()> {
    let mut listener = None;
    for attempt in 0..=bind_retries {
        match TcpListener::bind(bind).await {
            Ok(bound) => {
                listener = Some(bound);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse && attempt < bind_retries => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(error) => return Err(error),
        }
    }
    let Some(listener) = listener else {
        return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "address in use"));
    };
    tokio::pin!(shutdown);
    let next_connection = AtomicU64::new(1);
    let mut connections = Connections::new();
    loop {
        tokio::select! {
            _ = &mut shutdown => break,
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _)) => {
                        let host = host.clone();
                        let password = password.clone();
                        let connection_id = next_connection.fetch_add(1, Ordering::Relaxed);
                        connections.push(tokio::spawn(handle_connection(host, stream, password, connection_id)));
                    }
                    Err(error) => {
                        eprintln!("appd: a LAN connection failed: {error}");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            }
        }
    }
    Ok(())
}

/// The accepted connection tasks, aborted when serving stops or its future
/// is dropped (e.g. a host task aborted while restarting).
struct Connections(Vec<tokio::task::JoinHandle<()>>);

impl Connections {
    fn new() -> Connections {
        Connections(Vec::new())
    }

    fn push(&mut self, task: tokio::task::JoinHandle<()>) {
        self.0.push(task);
        self.0.retain(|task| !task.is_finished());
    }
}

impl Drop for Connections {
    fn drop(&mut self) {
        for task in self.0.drain(..) {
            task.abort();
        }
    }
}

async fn handle_connection(host: Arc<dyn Host>, stream: TcpStream, password: String, connection_id: u64) {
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
    let writer = tokio::spawn(async move {
        while let Some(message) = outgoing.recv().await {
            let Ok(mut line) = serde_json::to_string(&message) else { continue };
            line.push('\n');
            if write.write_all(line.as_bytes()).await.is_err() || write.flush().await.is_err() {
                break;
            }
        }
    });

    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(message) = serde_json::from_str::<ClientMessage>(&line) else { continue };
        match message {
            ClientMessage::Auth { .. } => {}
            ClientMessage::CloseLog { stream } => host.close_log(connection_id, stream),
            ClientMessage::Call { id, command, args } => {
                let host = host.clone();
                let output = output.clone();
                tokio::spawn(async move {
                    let result = if command == "subscribe" {
                        host.subscribe(connection_id, output.clone()).await
                    } else if command == "open_log" {
                        let stream = args.get("stream").and_then(Value::as_u64).unwrap_or(0);
                        host.open_log(connection_id, stream, output.clone(), args).await
                    } else {
                        host.call(connection_id, command, args).await
                    };
                    let _ = output.send(ServerMessage::reply(id, result));
                });
            }
        }
    }

    host.connection_closed(connection_id).await;
    drop(output);
    drop(writer);
}

// MARK: Client

struct ClientState {
    pending: HashMap<u64, oneshot::Sender<Result<Value, LanError>>>,
    events: Vec<Box<dyn Fn(Value) -> bool + Send + Sync>>,
    logs: HashMap<u64, Box<dyn Fn(Value) -> bool + Send + Sync>>,
}

/// A connection to a LAN server. Cheap to clone; every clone is the same
/// connection. Methods must be called inside a tokio runtime.
#[derive(Clone)]
pub struct RemoteConn {
    inner: Arc<RemoteConnInner>,
}

struct RemoteConnInner {
    connected: AtomicBool,
    outgoing: mpsc::UnboundedSender<String>,
    next_id: AtomicU64,
    next_stream: AtomicU64,
    state: Mutex<ClientState>,
}

impl RemoteConn {
    pub async fn connect(host: &str, port: u16, password: &str) -> Result<Arc<RemoteConn>, LanError> {
        let address = format!("{}:{}", host.trim(), port);
        let unreachable = |reason: String| {
            LanError::new(
                AppdError::RemoteUnavailable(reason.clone()),
                format!(
                    "Couldn’t reach {address}. Check the address, that appd is running there, and that Allow LAN access is on."
                ),
            )
        };
        let stream = match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&address)).await {
            Ok(Ok(stream)) => stream,
            Ok(Err(error)) => return Err(unreachable(error.to_string())),
            Err(_) => return Err(unreachable("timed out".into())),
        };
        let _ = stream.set_nodelay(true);
        let (read, mut write) = stream.into_split();
        let auth = ClientMessage::Auth { password: password.to_string() };
        let mut line = serde_json::to_string(&auth).expect("auth encodes");
        line.push('\n');
        match tokio::time::timeout(CONNECT_TIMEOUT, async {
            write.write_all(line.as_bytes()).await?;
            write.flush().await
        })
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(error)) => return Err(unreachable(error.to_string())),
            Err(_) => return Err(unreachable("timed out".into())),
        }
        let mut lines = BufReader::new(read).lines();
        let first = match tokio::time::timeout(AUTH_TIMEOUT, lines.next_line()).await {
            Ok(Ok(Some(line))) => line,
            Ok(Err(error)) => return Err(unreachable(error.to_string())),
            Ok(Ok(None)) => return Err(unreachable("it closed the connection".into())),
            Err(_) => return Err(unreachable("timed out".into())),
        };
        let accepted = match serde_json::from_str::<ServerMessage>(&first) {
            Ok(ServerMessage::Auth { ok, message }) => (ok, message),
            _ => {
                return Err(LanError::new(
                    AppdError::RemoteUnavailable("not an appd server".into()),
                    format!("The address {address} answered, but it isn’t another appd."),
                ));
            }
        };
        if !accepted.0 {
            let message = accepted.1.unwrap_or_else(|| "Wrong password.".to_string());
            return Err(LanError::new(
                AppdError::RemoteUnavailable("sign in refused".into()),
                format!("Sign in was refused: {message}"),
            ));
        }
        let (outgoing, mut queue) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(line) = queue.recv().await {
                if write.write_all(line.as_bytes()).await.is_err() || write.flush().await.is_err() {
                    return;
                }
            }
        });
        let inner = Arc::new(RemoteConnInner {
            connected: AtomicBool::new(true),
            outgoing,
            next_id: AtomicU64::new(1),
            next_stream: AtomicU64::new(1),
            state: Mutex::new(ClientState { pending: HashMap::new(), events: Vec::new(), logs: HashMap::new() }),
        });
        let conn = RemoteConn { inner: inner.clone() };
        let reader = conn.clone();
        tokio::spawn(async move {
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(message) = serde_json::from_str::<ServerMessage>(&line) else { continue };
                reader.receive(message);
            }
            reader.disconnected();
        });
        Ok(Arc::new(conn))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, ClientState> {
        self.inner.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn receive(&self, message: ServerMessage) {
        match message {
            ServerMessage::Auth { .. } => {}
            ServerMessage::Reply { id, result } => {
                let result = match result {
                    RemoteResult::Ok { data } => Ok(data),
                    RemoteResult::Error { error, message } => Err(LanError { error, message }),
                };
                if let Some(pending) = self.state().pending.remove(&id) {
                    let _ = pending.send(result);
                }
            }
            ServerMessage::Event { event } => {
                self.state().events.retain(|listener| listener(event.clone()));
            }
            ServerMessage::Log { stream, batch } => {
                let mut state = self.state();
                let failed = state.logs.get(&stream).is_some_and(|listener| !listener(batch));
                if failed {
                    state.logs.remove(&stream);
                }
            }
        }
    }

    fn disconnected(&self) {
        self.inner.connected.store(false, Ordering::SeqCst);
        let mut state = self.state();
        let error = LanError::new(
            AppdError::RemoteUnavailable("connection lost".into()),
            "The connection to the server was lost. Check that it is still running and that LAN access is on there.",
        );
        for (_, pending) in state.pending.drain() {
            let _ = pending.send(Err(error.clone()));
        }
        state.events.clear();
        state.logs.clear();
    }

    pub fn is_connected(&self) -> bool {
        self.inner.connected.load(Ordering::SeqCst)
    }

    fn send(&self, message: &ClientMessage) -> Result<(), ()> {
        let mut line = serde_json::to_string(message).map_err(|_| ())?;
        line.push('\n');
        self.inner.outgoing.send(line).map_err(|_| ())
    }

    fn lost() -> LanError {
        LanError::new(
            AppdError::RemoteUnavailable("connection lost".into()),
            "The connection to the server was lost. Check that it is still running and that LAN access is on there.",
        )
    }

    pub async fn call<T: DeserializeOwned>(&self, command: &str, args: Value) -> Result<T, LanError> {
        if !self.is_connected() {
            return Err(RemoteConn::lost());
        }
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = oneshot::channel();
        self.state().pending.insert(id, sender);
        let message = ClientMessage::Call { id, command: command.to_string(), args };
        if self.send(&message).is_err() {
            self.state().pending.remove(&id);
            return Err(RemoteConn::lost());
        }
        let value = match receiver.await {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => return Err(error),
            Err(_) => return Err(RemoteConn::lost()),
        };
        serde_json::from_value(value).map_err(|error| {
            LanError::new(
                AppdError::RemoteUnavailable(error.to_string()),
                "The server sent an answer this version of appd can’t read.",
            )
        })
    }

    pub fn add_event_listener<E: DeserializeOwned + Send + 'static>(&self, sender: mpsc::UnboundedSender<E>) {
        self.state().events.push(Box::new(move |value| {
            serde_json::from_value::<E>(value).map(|event| sender.send(event).is_ok()).unwrap_or(true)
        }));
    }

    pub async fn open_log<S: Serialize, B: DeserializeOwned + Send + 'static>(
        &self,
        source: S,
    ) -> Result<(u64, mpsc::UnboundedReceiver<B>), LanError> {
        let stream = self.inner.next_stream.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = mpsc::unbounded_channel();
        self.state().logs.insert(
            stream,
            Box::new(move |batch| {
                serde_json::from_value::<B>(batch).map(|batch| sender.send(batch).is_ok()).unwrap_or(true)
            }),
        );
        let result: Result<(), LanError> =
            self.call("open_log", serde_json::json!({ "stream": stream, "source": source })).await;
        match result {
            Ok(()) => Ok((stream, receiver)),
            Err(error) => {
                self.state().logs.remove(&stream);
                Err(error)
            }
        }
    }

    pub fn close_log_stream(&self, stream: u64) {
        self.state().logs.remove(&stream);
        let _ = self.send(&ClientMessage::CloseLog { stream });
    }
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
