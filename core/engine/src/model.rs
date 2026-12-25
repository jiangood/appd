//! The appd Configuration: Apps, variables and Environment Profiles.
//!
//! Fields are public to read. Values are created and changed only through
//! [`AppLibrary`](crate::AppLibrary), which validates them, so every App a
//! client gets from the library is valid.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths::standardize;
use crate::{Id, Key};

/// An absolute working directory for a new App: the current folder when
/// a test or a caller doesn't pick one.
pub(crate) fn default_working_directory() -> String {
    std::env::current_dir().map(|path| path.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Where an App runs: this machine, or a WSL distro, where the core runs it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub enum ExecutionTarget {
    #[default]
    ThisMachine,
    /// A WSL distro, by the name `wsl.exe --list` gives it.
    Wsl { distro: String },
}

impl ExecutionTarget {
    pub fn is_this_machine(&self) -> bool {
        *self == ExecutionTarget::ThisMachine
    }
}

/// One independently manageable long-running command: a working directory, a
/// command line, an environment and a Port. Its `key` is its Name, unique
/// app-wide: lowercase letters, digits and single hyphens.
///
/// The command line is run through the user's login shell, so there is no
/// separate arguments field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct App {
    pub id: Id,
    pub key: Key,
    /// Where it runs. Left out of the file for this machine.
    #[serde(skip_serializing_if = "ExecutionTarget::is_this_machine", default)]
    pub execution_target: ExecutionTarget,
    #[serde(default)]
    pub sort_order: i64,
    /// Absolute path of the directory the command runs in.
    pub working_directory: String,
    pub command_line: String,
    /// Every variable, plain and Secret.
    pub environment: BTreeMap<String, String>,
    /// The App's Secrets, sorted: variables whose values are kept here but
    /// masked in the app.
    #[serde(default)]
    pub secret_names: Vec<String>,
    /// The Apps this one needs before it can start.
    #[serde(default)]
    pub dependencies: Vec<Id>,
    /// Start All skips this App, unless an App it starts depends on it.
    #[serde(default)]
    pub is_excluded_from_start_all: bool,
    /// The TCP port the App listens on: it is Running once the Port
    /// accepts connections, and its command gets it as `PORT`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// A command line run first, in the same shell, so what it sets (`nvm
    /// use`, `source env.sh`) applies to the command. If it fails, the
    /// command doesn't run and the Run is Failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_before: Option<String>,
    /// A local time of day (`HH:MM`) to restart the App daily while it is
    /// Running. None means no scheduled restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_time: Option<String>,
}

impl App {
    /// The App's layer of a Run's environment.
    pub fn variables(&self) -> Variables {
        Variables { values: self.environment.clone(), secret_names: self.secret_names.clone() }
    }

    pub(crate) fn set_variables(&mut self, variables: Variables) {
        self.environment = variables.values;
        self.secret_names = variables.secret_names;
    }

    /// The absolute working directory the App runs in.
    pub fn working_directory(&self) -> PathBuf {
        standardize(Path::new(&self.working_directory))
    }

    /// Whether a command line mentions `$PORT` (or cmd's `%PORT%`, in any
    /// case), so a moved port reaches it.
    pub fn command_line_uses_port(command_line: &str) -> bool {
        command_line.contains("$PORT")
            || command_line.contains("${PORT")
            || command_line.to_ascii_uppercase().contains("%PORT%")
    }
}

/// An App to add, e.g. a reviewed Suggestion. It has no variables yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewApp {
    pub key: Key,
    /// Absolute working directory.
    pub working_directory: String,
    pub command_line: String,
    pub port: Option<i64>,
    pub is_excluded_from_start_all: bool,
    /// The Keys of the Apps it starts after: others added in the same save, or
    /// ones the library already has. Keys, since Apps added together have no
    /// ids yet; they are saved as ids like any Dependency.
    #[serde(default)]
    pub dependency_keys: Vec<Key>,
    #[serde(default)]
    pub run_before: Option<String>,
    /// A daily local restart time (`HH:MM`), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_time: Option<String>,
}

impl NewApp {
    /// An App in the current directory, with no Port.
    pub fn new(key: Key, command_line: impl Into<String>) -> NewApp {
        NewApp {
            key,
            working_directory: default_working_directory(),
            command_line: command_line.into(),
            port: None,
            is_excluded_from_start_all: false,
            dependency_keys: Vec::new(),
            run_before: None,
            restart_time: None,
        }
    }
}

/// The variables of one layer of a Run's environment (the global environment,
/// an App, or an Environment Profile): every value, and the names of the
/// Secrets among them, which are masked in the app.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct Variables {
    pub values: BTreeMap<String, String>,
    /// Sorted.
    pub secret_names: Vec<String>,
}

impl Variables {
    pub fn is_empty(&self) -> bool {
        self.values.is_empty() && self.secret_names.is_empty()
    }

    /// Every variable name, plain and Secret, sorted.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.values.keys().cloned().chain(self.secret_names.iter().cloned()).collect();
        names.sort();
        names
    }
}

/// One variable as set from an editor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VariableInput {
    pub name: String,
    pub value: VariableValue,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum VariableValue {
    Plain(String),
    Secret(String),
}

impl VariableInput {
    pub fn plain(name: impl Into<String>, value: impl Into<String>) -> VariableInput {
        VariableInput { name: name.into(), value: VariableValue::Plain(value.into()) }
    }

    pub fn secret(name: impl Into<String>, value: impl Into<String>) -> VariableInput {
        VariableInput { name: name.into(), value: VariableValue::Secret(value.into()) }
    }

    /// Plain variables, sorted by name.
    pub fn plain_all<K: Into<String>, V: Into<String>>(values: impl IntoIterator<Item = (K, V)>) -> Vec<VariableInput> {
        let mut inputs: Vec<VariableInput> = values.into_iter().map(|(k, v)| VariableInput::plain(k, v)).collect();
        inputs.sort_by(|a, b| a.name.cmp(&b.name));
        inputs
    }
}

/// A named set of environment variables (e.g. Development, Testing) applying
/// to every App; at most one is active at a time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct EnvironmentProfile {
    pub id: Id,
    pub name: String,
    pub variables: Variables,
}

impl EnvironmentProfile {
    pub(crate) fn new(id: Id, name: String, variables: Variables) -> EnvironmentProfile {
        EnvironmentProfile { id, name, variables }
    }
}

/// `key` if no App uses it, else the first free `key-2`, `key-3`, ….
pub fn free_app_key(apps: &[App], key: &Key) -> Key {
    crate::library::free_key_among(apps, key)
}

/// How an App is named outside itself, e.g. its Key. `None` if no App has it.
pub fn app_label(apps: &[App], app_id: Id) -> Option<String> {
    apps.iter().find(|app| app.id == app_id).map(|app| app.key.to_string())
}

/// A Key for an App named `name` that no other App uses (`excluding` is the
/// App being edited, if any).
pub fn suggested_app_key(apps: &[App], name: &str, excluding: Option<Id>) -> Key {
    Key::suggested_unique(name, "app", |key| {
        apps.iter().any(|app| Some(app.id) != excluding && app.key.as_str() == key)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_apps_saved_before_dependencies_existed() {
        let json = r#"{"id":"6F9A2C1E-0000-4000-8000-000000000001","name":"Web","key":"web","workingDirectory":"/tmp","commandLine":"pnpm dev","environment":{}}"#;
        let app: Result<App, _> = serde_json::from_str(json);
        // An older Service record used `key`; the App struct reads it too.
        let app = app.unwrap();
        assert!(app.dependencies.is_empty());
        assert!(!app.is_excluded_from_start_all);
        assert_eq!(app.port, None);
        assert_eq!(app.run_before, None);
        assert_eq!(app.restart_time, None);
    }

    #[test]
    fn knows_whether_a_command_line_uses_port() {
        assert!(App::command_line_uses_port("next dev -p $PORT"));
        assert!(App::command_line_uses_port("vite --port ${PORT:-5173}"));
        assert!(App::command_line_uses_port("npm run dev -- --port %PORT%"));
        assert!(App::command_line_uses_port("py manage.py runserver %port%"));
        assert!(!App::command_line_uses_port("cargo run"));
    }

    #[test]
    fn suggests_app_keys_no_other_app_uses() {
        let apps = [
            App {
                id: Id::new(),
                key: Key::new("api").unwrap(),
                execution_target: Default::default(),
                sort_order: 0,
                working_directory: String::new(),
                command_line: String::new(),
                environment: BTreeMap::new(),
                secret_names: Vec::new(),
                dependencies: Vec::new(),
                is_excluded_from_start_all: false,
                port: None,
                run_before: None,
                restart_time: None,
            },
            App {
                id: Id::new(),
                key: Key::new("web").unwrap(),
                execution_target: Default::default(),
                sort_order: 1,
                working_directory: String::new(),
                command_line: String::new(),
                environment: BTreeMap::new(),
                secret_names: Vec::new(),
                dependencies: Vec::new(),
                is_excluded_from_start_all: false,
                port: None,
                run_before: None,
                restart_time: None,
            },
        ];
        assert_eq!(suggested_app_key(&apps, "API", None).as_str(), "api-2");
        assert_eq!(suggested_app_key(&apps, "API", Some(apps[0].id)).as_str(), "api");
        assert_eq!(suggested_app_key(&apps, "Worker", None).as_str(), "worker");
    }

    #[test]
    fn labels_an_app() {
        let mut app = NewApp::new(Key::new("api").unwrap(), "true");
        app.working_directory = default_working_directory();
        let apps = [App {
            id: Id::new(),
            key: app.key.clone(),
            execution_target: Default::default(),
            sort_order: 0,
            working_directory: app.working_directory,
            command_line: app.command_line,
            environment: BTreeMap::new(),
            secret_names: Vec::new(),
            dependencies: Vec::new(),
            is_excluded_from_start_all: false,
            port: None,
            run_before: None,
            restart_time: None,
        }];
        assert_eq!(app_label(&apps, apps[0].id).as_deref(), Some("api"));
        assert_eq!(app_label(&apps, Id::new()), None);
    }
}
