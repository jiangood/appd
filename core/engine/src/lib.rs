//! engine: the UI-free core of appd.
//!
//! Every client (the desktop app, the CLI) is a client of this crate. It never
//! depends on a UI toolkit. State-changing calls take an [`Origin`], failures
//! are an [`AppdError`], and changes are broadcast as events, so the core
//! can later be hosted behind IPC without a rewrite.

mod ansi;
mod app_manager;
mod dependencies;
mod detection;
pub mod editing;
mod error;
mod fold;
mod fuzzy;
mod id;
mod key;
mod library;
mod listener;
mod local_url;
mod logs;
mod model;
mod origin;
mod output;
mod paths;
mod platform;
mod port_probe;
mod process;
pub mod remote;
mod run_environment;
mod run_registry;
mod run_stats;
mod storage;
mod targets;
mod validate;
mod yaml;

pub use ansi::{Ansi, AnsiColor, Span, StyledLine, TextStyle};
pub use app_manager::{
    AppEvent, AppManager, AppManagerOptions, AppRunState, AppStatus, PortChange, PortChangeReason, Run,
};
pub use detection::{
    AppDetector, AppScanner, AppSuggestion, CargoDetector, CommandSyntax, NodeDetector, PythonDetector,
    ScannedDirectory, merge_suggestions,
};
pub use editing::{DirectoryEntry, DirectoryListing, ProfileInput};
pub use error::AppdError;
pub use fuzzy::FuzzyMatch;
pub use id::Id;
pub use key::Key;
pub use library::{AppChanges, AppLibrary, AppLibraryEvent, LibrarySnapshot, ProfileChanges};
pub use listener::{Listener, ListenerKind, ListenerOwner, PortWarning, port_warnings};
pub use local_url::LocalUrl;
pub use logs::{LogBuffer, LogStore};
pub use model::{
    App, EnvironmentProfile, ExecutionTarget, NewApp, VariableInput, VariableValue, Variables, app_label, free_app_key,
    suggested_app_key,
};
pub use origin::Origin;
pub use output::{AppOutputLine, OutputChannel, OutputLine};
pub use paths::default_storage_root;
pub use platform::ProcessStartTime;
pub use process::{
    LaunchConfiguration, MAX_LINE_LENGTH, ProcessTree, ProcessTreeExit, StopPolicy, Termination, signal_name,
};
pub use run_environment::RunEnvironment;
pub use run_registry::{Orphan, RunRegistry};
pub use run_stats::{RunStats, sample_process_group};
pub use storage::{
    UnreadableConfigFile, config_path, export_config_text, import_config_text, read_settings, write_settings,
};
pub use targets::{Connecting, FoundOrphans, Launcher, Link, Targets};

/// How serde writes a `SystemTime`, for the TypeScript types: specta's own
/// description of it doesn't match.
#[cfg(feature = "specta")]
#[derive(specta::Type)]
#[specta(rename = "SystemTime")]
#[allow(dead_code)]
pub(crate) struct SerdeSystemTime {
    secs_since_epoch: u64,
    nanos_since_epoch: u32,
}

/// Version of the core, surfaced by clients. A release build sets
/// `APPD_VERSION` to the app's version, so the `appd` command it
/// bundles says the same.
pub const VERSION: &str = match option_env!("APPD_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};
