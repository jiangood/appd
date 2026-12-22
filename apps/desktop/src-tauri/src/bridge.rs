//! What crosses to the UI: a snapshot of the Projects and Service statuses,
//! then the core's own events as diffs over a channel. Statuses carry their
//! failure in the core's words, so the UI never words errors itself.

use std::collections::HashMap;
use std::sync::Mutex;

use engine::{AppdError, Id, Project, ProjectLibraryEvent, ServiceEvent, ServiceState, ServiceStatus};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::async_runtime::JoinHandle;
use tauri::ipc::Channel;

use crate::{AppState, Core};

/// Everything the UI shows, at the moment it subscribed.
#[derive(Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    projects: Vec<Project>,
    /// Services that never ran have no status: they are Stopped.
    statuses: Vec<StatusView>,
    project_states: Vec<ProjectState>,
}

/// A Service's status with the message of its Run's failure, if any.
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StatusView {
    #[serde(flatten)]
    pub(crate) status: ServiceStatus,
    failure_message: Option<String>,
}

impl StatusView {
    fn new(status: ServiceStatus) -> StatusView {
        let failure_message = status.run.as_ref().and_then(|run| run.failure.as_ref()).map(AppdError::message);
        StatusView { status, failure_message }
    }
}

/// A Project's most significant Service state (the sidebar glyph); `None`
/// for a Project without Services.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProjectState {
    project_id: Id,
    pub(crate) state: Option<ServiceState>,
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
    Library(ProjectLibraryEvent),
    /// A Service's state changed (Runs starting and ending show up here too).
    Status(StatusView),
    /// Sent after the event that changed it.
    ProjectState(ProjectState),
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
    let (projects, mut library_events) = core.library.subscribe();
    let (statuses, mut service_events) = core.targets.subscribe();
    let mut view = View::new(projects, statuses);
    let snapshot = Snapshot {
        projects: view.projects.clone(),
        statuses: view.status_views(),
        project_states: view.project_states(),
    };

    let task = tauri::async_runtime::spawn(async move {
        loop {
            let (mut sent, project_id) = tokio::select! {
                Some(event) = library_events.recv() => {
                    let project_id = view.apply_library(&event);
                    let mut sent = vec![CoreEvent::Library(event)];
                    // Its Services' statuses may have changed with them.
                    sent.extend(project_id.into_iter().flat_map(|id| view.project_statuses(id)).map(CoreEvent::Status));
                    (sent, project_id)
                }
                Some(event) = service_events.recv() => {
                    let ServiceEvent::ServiceStateChanged(status) = event else { continue };
                    let project_id = view.apply_status(&status);
                    (vec![CoreEvent::Status(view.status_view(&status))], project_id)
                }
                else => return,
            };
            sent.extend(project_id.and_then(|id| view.refresh_state(id)).map(CoreEvent::ProjectState));
            for event in sent {
                if !send(event) {
                    return;
                }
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

/// One subscriber's copy of the state, for the derived Project states: of
/// The window's view of this computer's Projects.
pub(crate) struct View {
    pub(crate) projects: Vec<Project>,
    statuses: HashMap<Id, ServiceStatus>,
    states: HashMap<Id, Option<ServiceState>>,
}

impl View {
    pub(crate) fn new(projects: Vec<Project>, statuses: HashMap<Id, ServiceStatus>) -> View {
        let mut view = View { projects, statuses, states: HashMap::new() };
        view.states = view.project_states().into_iter().map(|state| (state.project_id, state.state)).collect();
        view
    }

    pub(crate) fn status_views(&self) -> Vec<StatusView> {
        self.statuses.values().map(|status| self.status_view(status)).collect()
    }

    pub(crate) fn project_states(&self) -> Vec<ProjectState> {
        self.projects.iter().map(|project| self.project_state(project)).collect()
    }

    /// Applies the event; returns the Project whose state may have changed.
    fn apply_library(&mut self, event: &ProjectLibraryEvent) -> Option<Id> {
        match event {
            ProjectLibraryEvent::ProjectAdded { project, .. } => {
                self.projects.push(project.clone());
                Some(project.id)
            }
            ProjectLibraryEvent::ProjectUpdated { project, .. } => {
                if let Some(existing) = self.projects.iter_mut().find(|existing| existing.id == project.id) {
                    *existing = project.clone();
                }
                Some(project.id)
            }
            ProjectLibraryEvent::ProjectRemoved { id, .. } => {
                self.projects.retain(|project| project.id != *id);
                self.states.remove(id);
                None
            }
        }
    }

    pub(crate) fn status_view(&self, status: &ServiceStatus) -> StatusView {
        StatusView::new(status.clone())
    }

    /// The statuses of the Project's Services that have one.
    fn project_statuses(&self, project_id: Id) -> Vec<StatusView> {
        let Some(project) = self.projects.iter().find(|project| project.id == project_id) else { return Vec::new() };
        project
            .services
            .iter()
            .filter_map(|service| self.statuses.get(&service.id))
            .map(|s| self.status_view(s))
            .collect()
    }

    pub(crate) fn apply_status(&mut self, status: &ServiceStatus) -> Option<Id> {
        self.statuses.insert(status.service_id, status.clone());
        self.projects.iter().find(|project| project.service(status.service_id).is_some()).map(|project| project.id)
    }

    /// The Project's state if it differs from the last one sent.
    pub(crate) fn refresh_state(&mut self, project_id: Id) -> Option<ProjectState> {
        let project = self.projects.iter().find(|project| project.id == project_id)?;
        let state = self.project_state(project);
        (self.states.insert(project_id, state.state) != Some(state.state)).then_some(state)
    }

    fn project_state(&self, project: &Project) -> ProjectState {
        let states = project
            .services
            .iter()
            .map(|service| self.statuses.get(&service.id).map_or(ServiceState::Stopped, |status| status.state));
        ProjectState { project_id: project.id, state: ServiceState::most_significant(states) }
    }
}
