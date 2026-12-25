use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::process::Termination;
use crate::{AppdError, Id, Listener, Origin};

/// The single, unambiguous status of an App.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub enum AppRunState {
    /// Never started, or deliberately stopped, whatever exit code the stop produced.
    Stopped,
    /// A Run has been launched but the App is not yet considered up.
    Starting,
    /// A Run is alive and has passed Starting.
    Running,
    /// A stop was requested and the Run's process tree has not yet fully ended.
    Stopping,
    /// The Run ended on its own with exit code 0, without anyone asking it to stop.
    Exited,
    /// The Run ended on its own unsuccessfully, or could not be launched at all.
    Failed,
}

impl AppRunState {
    /// Whether a Run is active (its process tree may be alive).
    pub fn is_active(&self) -> bool {
        matches!(self, AppRunState::Starting | AppRunState::Running | AppRunState::Stopping)
    }

    /// The state that says most about a set of Apps, e.g. the sidebar's
    /// summary: Failed, then Stopping, Starting, Running, Exited,
    /// Stopped. `None` for no states.
    pub fn most_significant(states: impl IntoIterator<Item = AppRunState>) -> Option<AppRunState> {
        use AppRunState::*;
        let rank = |state: &AppRunState| {
            [Failed, Stopping, Starting, Running, Exited, Stopped].iter().position(|s| s == state)
        };
        states.into_iter().min_by_key(rank)
    }
}

/// One execution of an App, from launch until its process tree has fully ended.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct Run {
    pub id: Id,
    pub app_id: Id,
    pub origin: Origin,
    #[cfg_attr(feature = "specta", specta(type = crate::SerdeSystemTime))]
    pub started_at: SystemTime,
    /// When the process tree fully ended; `None` while it is still alive.
    #[cfg_attr(feature = "specta", specta(type = Option<crate::SerdeSystemTime>))]
    pub ended_at: Option<SystemTime>,
    /// How the command's shell ended; `None` until it has, or if it never launched.
    pub termination: Option<Termination>,
    /// Why the Run could not launch or run its command (e.g. `CommandNotFound`).
    pub failure: Option<AppdError>,
    pub stop_origin: Option<Origin>,
    /// Whether the process group had to be killed with SIGKILL.
    pub was_force_killed: bool,
    /// The TCP port the Run was given as `PORT`, if its App has a Port.
    pub port: Option<u16>,
    /// Why `port` is not the App's Port, if it isn't.
    pub port_change: Option<PortChange>,
    /// Whether the Run became Running because its Port did not accept
    /// connections in time; cleared once it does.
    pub is_port_unresponsive: bool,
}

impl Run {
    pub(crate) fn new(app_id: Id, origin: Origin) -> Run {
        Run {
            id: Id::new(),
            app_id,
            origin,
            started_at: SystemTime::now(),
            ended_at: None,
            termination: None,
            failure: None,
            stop_origin: None,
            was_force_killed: false,
            port: None,
            port_change: None,
            is_port_unresponsive: false,
        }
    }
}

/// A Run started on another port than its App's Port. The
/// configuration keeps the Port; the change lasts for that Run.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct PortChange {
    pub configured_port: u16,
    pub reason: PortChangeReason,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub enum PortChangeReason {
    /// Moved automatically because the Port was taken, by `holder` if
    /// appd could see who.
    PortInUse { holder: Option<Box<Listener>> },
    /// Someone asked to start on this port.
    Requested,
}

/// An App's state together with its active Run, or its most recent one.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct AppStatus {
    pub app_id: Id,
    pub state: AppRunState,
    pub run: Option<Run>,
    /// While Starting: the Dependencies the App is still waiting for
    /// before its Run is launched. `run` is then the previous Run, if any.
    pub awaited_dependencies: Vec<Id>,
    /// While the Run is Starting or Running: its launch configuration
    /// (command line, working directory, variables, Port) differs from what
    /// a start would use now. Nothing restarts on its own.
    pub is_restart_needed: bool,
}

impl AppStatus {
    pub fn never_run(app_id: Id) -> AppStatus {
        AppStatus {
            app_id,
            state: AppRunState::Stopped,
            run: None,
            awaited_dependencies: Vec::new(),
            is_restart_needed: false,
        }
    }
}

/// A change in an App's lifecycle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub enum AppEvent {
    AppStateChanged(AppStatus),
    RunStarted(Run),
    RunEnded(Run),
}

impl AppEvent {
    pub fn app_id(&self) -> Id {
        match self {
            AppEvent::AppStateChanged(status) => status.app_id,
            AppEvent::RunStarted(run) | AppEvent::RunEnded(run) => run.app_id,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_significant_state_puts_failures_first() {
        use AppRunState::*;
        assert_eq!(AppRunState::most_significant([Running, Failed, Stopped]), Some(Failed));
        assert_eq!(AppRunState::most_significant([Stopped, Running, Starting]), Some(Starting));
        assert_eq!(AppRunState::most_significant([Exited, Stopped]), Some(Exited));
        assert_eq!(AppRunState::most_significant([]), None);
    }
}
