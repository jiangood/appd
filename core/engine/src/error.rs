use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{Id, Key, Listener};

/// Every failure the core reports. Clients match on these cases; they are
/// never flattened into strings inside the core.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "camelCase")]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub enum AppdError {
    // Validation
    InvalidKey(String),
    InvalidPath(String),
    /// No folder exists at the path on this machine.
    FolderMissing(String),
    InvalidWorkingDirectory(String),
    EmptyCommandLine,
    InvalidEnvironmentVariableName(String),
    DuplicateVariableName(String),
    InvalidPort(i64),
    InvalidUrl(String),
    InvalidRestartTime(String),
    DuplicateAppKey {
        key: Key,
    },
    /// The Dependency would make an App depend on itself, e.g. `[api, worker, api]`.
    DependencyCycle(Vec<Key>),

    // Lookup
    AppNotFound(Id),
    /// An App being added starts after a Key that no App has.
    DependencyNotFound(Key),

    // Launching a Run
    WorkingDirectoryMissing(String),
    ShellNotFound(String),
    LaunchFailed {
        errno: i32,
    },
    /// The shell exited with 127: the command was not found.
    CommandNotFound,
    /// The shell exited with 126: the command was found but could not be executed.
    CommandNotExecutable,
    /// A Dependency Failed, so the App was not started.
    DependencyFailed(Key),
    /// Another appd server can't be reached, or the connection to it was lost.
    RemoteUnavailable(String),
    /// The shared core on this machine (`remote::shared`) can't be started
    /// or reached, or the connection to it was lost.
    CoreUnavailable(String),
    /// This machine's shared core is another version's, which this one
    /// can't drive: kept alive by an older app.
    IncompatibleCore {
        version: String,
    },

    // Ports and Listeners
    /// Something already listens on the port; `owner` is that Listener, if
    /// appd can see it (processes of other users can't be inspected).
    PortConflict {
        port: u16,
        owner: Option<Box<Listener>>,
    },
    /// appd does not stop itself.
    ListenerIsAppd,
    /// launchd would restart it (a Homebrew app, an app): stop it there instead.
    ListenerIsLaunchdJob {
        label: String,
    },

    // Persistence
    UnsupportedSchemaVersion {
        version: i64,
        path: String,
    },
    /// A file from an older version whose format this version no longer reads.
    LegacySchemaVersion {
        version: i64,
        path: String,
    },
    PersistenceFailed {
        path: String,
        reason: String,
    },

    /// A folder exists but can't be listed: the system's reason.
    FolderUnreadable {
        path: String,
        reason: String,
    },

    // Updates
    /// Downloading or preparing a direct upgrade failed.
    UpdateFailed(String),
}

impl AppdError {
    /// A short, user-facing explanation.
    pub fn message(&self) -> String {
        use AppdError::*;
        match self {
            InvalidKey(raw) => {
                format!("“{raw}” is not a valid key. Use lowercase letters, digits and single hyphens, e.g. my-app.")
            }
            InvalidPath(_) => "The folder path must be absolute.".into(),
            FolderMissing(path) => format!("There is no folder at {path}. Use an existing folder."),
            InvalidWorkingDirectory(_) => "The working directory must be an absolute path.".into(),
            EmptyCommandLine => "Enter a command line.".into(),
            InvalidEnvironmentVariableName(name) => format!("“{name}” is not a valid environment variable name."),
            DuplicateVariableName(name) => format!("“{name}” is defined more than once."),
            InvalidPort(port) => format!("{port} is not a valid port. Use a number from 1 to 65535."),
            InvalidUrl(raw) => format!("“{raw}” is not a valid URL. Use a full http:// or https:// address."),
            InvalidRestartTime(raw) => {
                format!("“{raw}” is not a valid time. Use 24-hour HH:MM, e.g. 03:00.")
            }
            DuplicateAppKey { key } => format!("Another app already uses the key “{key}”."),
            DependencyCycle(keys) => {
                let path: Vec<&str> = keys.iter().map(Key::as_str).collect();
                format!("{} would be a dependency cycle.", path.join(" → "))
            }
            AppNotFound(_) => "The app no longer exists.".into(),
            DependencyNotFound(key) => {
                format!("It starts after “{key}”, but no app has that key.")
            }
            WorkingDirectoryMissing(path) => format!("The working directory {path} does not exist."),
            ShellNotFound(path) => format!("The shell {path} was not found."),
            LaunchFailed { errno } => format!("The command could not be launched: {}.", describe_errno(*errno)),
            CommandNotFound => "Command not found.".into(),
            CommandNotExecutable => "The command is not executable.".into(),
            DependencyFailed(key) => format!("Not started: its dependency “{key}” failed."),
            RemoteUnavailable(reason) => format!("appd can’t reach the server: {reason}."),
            CoreUnavailable(reason) => {
                format!("appd’s background core isn’t running: {reason}. Quit appd and open it again.")
            }
            IncompatibleCore { version } => format!(
                "appd {version} is still running in the background and can’t work with this version. Quit it, then try again."
            ),
            PortConflict { port, owner: Some(owner) } => {
                format!("Port {port} is in use by {} (PID {}).", owner.name, owner.pid)
            }
            PortConflict { port, owner: None } => format!("Port {port} is in use by another process."),
            ListenerIsAppd => "appd can't stop itself.".into(),
            ListenerIsLaunchdJob { label } if cfg!(windows) => format!(
                "It is managed by Windows ({label}), which would start it again. Stop it in Apps or with the tool that started it."
            ),
            ListenerIsLaunchdJob { label } => format!(
                "It is managed by launchd ({label}), which would start it again. Stop it with the tool that started it."
            ),
            UnsupportedSchemaVersion { version, path } => {
                format!("{path} was saved by a newer version of appd (schema {version}).")
            }
            LegacySchemaVersion { version, path } => format!(
                "{path} uses schema {version}, which this version of appd no longer reads. Environment Profiles, Secrets and shared environment variables were removed; migrate it to schema 4 (see docs/configuration.md) and try again."
            ),
            PersistenceFailed { path, reason } => format!("Could not read or write {path}: {reason}"),
            FolderUnreadable { path, reason } => format!("{path} can’t be opened: {reason}."),
            UpdateFailed(reason) => format!("Couldn’t install the update: {reason}"),
        }
    }
}

/// The system's description of an errno value, e.g. "Cannot allocate memory".
#[cfg(unix)]
fn describe_errno(errno: i32) -> String {
    let description = std::io::Error::from_raw_os_error(errno).to_string();
    // std appends " (os error N)".
    match description.rfind(" (os error ") {
        Some(index) => description[..index].to_string(),
        None => description,
    }
}

/// The description of a Linux errno value, e.g. one a shell reports for a
/// failed launch on an unsupported platform path.
#[cfg(not(unix))]
fn describe_errno(errno: i32) -> String {
    match errno {
        1 => "Operation not permitted".into(),
        2 => "No such file or directory".into(),
        7 => "Argument list too long".into(),
        8 => "Exec format error".into(),
        11 => "Resource temporarily unavailable".into(),
        12 => "Cannot allocate memory".into(),
        13 => "Permission denied".into(),
        20 => "Not a directory".into(),
        22 => "Invalid argument".into(),
        24 => "Too many open files".into(),
        other => format!("error {other}"),
    }
}

impl fmt::Display for AppdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for AppdError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_name_what_went_wrong() {
        assert_eq!(
            AppdError::DuplicateAppKey { key: Key::new("api").unwrap() }.message(),
            "Another app already uses the key “api”."
        );
        assert_eq!(
            AppdError::WorkingDirectoryMissing("/tmp/x".into()).message(),
            "The working directory /tmp/x does not exist."
        );
        assert_eq!(AppdError::CommandNotFound.message(), "Command not found.");
        assert_eq!(
            AppdError::UpdateFailed("the download failed.".into()).message(),
            "Couldn’t install the update: the download failed."
        );
        // ENOMEM is 12 on macOS and Linux.
        assert!(AppdError::LaunchFailed { errno: 12 }.message().contains("Cannot allocate memory"));
        assert!(!AppdError::LaunchFailed { errno: 12 }.message().contains("os error"));
    }
}
