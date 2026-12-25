//! What crosses to the UI: a snapshot of the Apps, environment and App
//! statuses, then the core's own events as diffs over a channel. Statuses
//! carry their failure in the core's words, so the UI never words errors
//! itself.

use std::sync::Mutex;

use engine::{App, AppEvent, AppLibraryEvent, AppStatus, AppdError, Environment, EnvironmentProfile, Id};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::async_runtime::JoinHandle;
use tauri::ipc::Channel;

use crate::{AppState, Core};

/// Everything the UI shows, at the moment it subscribed.
#[derive(Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    apps: Vec<App>,
    environment: Environment,
    profiles: Vec<EnvironmentProfile>,
    #[serde(rename = "activeProfileID", skip_serializing_if = "Option::is_none")]
    active_profile_id: Option<Id>,
    /// Apps that never ran have no status: they are Stopped.
    statuses: Vec<StatusView>,
}

/// An App's status with the message of its Run's failure, if any.
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StatusView {
    #[serde(flatten)]
    pub(crate) status: AppStatus,
    failure_message: Option<String>,
}

impl StatusView {
    fn new(status: AppStatus) -> StatusView {
        let failure_message = status.run.as_ref().and_then(|run| run.failure.as_ref()).map(AppdError::message);
        StatusView { status, failure_message }
    }
}

/// A command's failure: the core's typed error, and its message for the user.
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
pub struct CommandError {
    pub error: AppdError,
    pub message: String,
}

pub type CommandResult<T = ()> = Result<T, CommandError>;

impl CommandError {
    /// A failure the app itself words, e.g. a folder it couldn't open.
    pub fn new(error: AppdError, message: impl Into<String>) -> CommandError {
        CommandError { error, message: message.into() }
    }
}

impl From<AppdError> for CommandError {
    fn from(error: AppdError) -> CommandError {
        CommandError { message: error.message(), error }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(tag = "kind", content = "event", rename_all = "camelCase")]
pub enum CoreEvent {
    Library(AppLibraryEvent),
    /// An App's state changed (Runs starting and ending show up here too).
    Status(StatusView),
}

/// The windows' subscriptions, stopped once the window is gone: a send to
/// a closed window doesn't always fail.
#[derive(Default)]
pub struct Subscriptions(Mutex<Vec<JoinHandle<()>>>);

impl Subscriptions {
    pub fn push(&self, task: JoinHandle<()>) {
        self.0.lock().unwrap().push(task);
    }

    pub fn close_all(&self) {
        for task in self.0.lock().unwrap().drain(..) {
            task.abort();
        }
    }
}

/// The snapshot, then every change over `events` until the window goes away.
#[tauri::command]
#[specta::specta]
pub async fn subscribe(
    state: tauri::State<'_, AppState>,
    events: Channel<CoreEvent>,
) -> Result<Snapshot, CommandError> {
    if let Some(result) = crate::lan::connection(&state).await {
        let remote = result?;
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        remote.add_event_listener(sender);
        let snapshot: Snapshot = remote.call("subscribe", serde_json::json!({})).await?;
        let task = tauri::async_runtime::spawn(async move {
            while let Some(event) = receiver.recv().await {
                if events.send(event).is_err() {
                    return;
                }
            }
        });
        state.subscriptions.push(task);
        return Ok(snapshot);
    }
    let core = state.core()?;
    let (snapshot, task) = subscribe_task(core, move |event| events.send(event).is_ok());
    state.subscriptions.push(task);
    Ok(snapshot)
}

/// The snapshot now, and every change after it delivered to `send`.
pub(crate) fn subscribe_task(
    core: &Core,
    mut send: impl FnMut(CoreEvent) -> bool + Send + 'static,
) -> (Snapshot, JoinHandle<()>) {
    let (library, mut library_events) = core.library.subscribe();
    let (statuses, mut app_events) = core.targets.subscribe();
    let snapshot = Snapshot {
        apps: library.apps,
        environment: library.environment,
        profiles: library.profiles,
        active_profile_id: library.active_profile_id,
        statuses: statuses.values().map(|status| StatusView::new(status.clone())).collect(),
    };

    let task = tauri::async_runtime::spawn(async move {
        loop {
            let event = tokio::select! {
                Some(event) = library_events.recv() => CoreEvent::Library(event),
                Some(event) = app_events.recv() => {
                    let AppEvent::AppStateChanged(status) = event else { continue };
                    CoreEvent::Status(StatusView::new(status))
                }
                else => return,
            };
            if !send(event) {
                return;
            }
        }
    });
    (snapshot, task)
}

/// The current snapshot, without subscribing to changes.
pub(crate) fn snapshot(core: &Core) -> Snapshot {
    let (snapshot, task) = subscribe_task(core, |_| false);
    task.abort();
    snapshot
}
