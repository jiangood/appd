//! The editors: adding, editing and removing Apps and the shared
//! Environment, Secrets and Suggestions.
//!
//! The UI sends what the user typed; this module parses it into the core's
//! types (Keys, Ports, variables), so a mistake comes back in the core's
//! words. Removing stops what is running first.

use engine::{
    App, AppChanges, AppLibrary, AppSuggestion, AppdError, ExecutionTarget, Id, Key, NewApp, Origin, ProfileInput,
    VariableInput, editing,
};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::AppState;
use crate::bridge::{CommandError, CommandResult};

const ORIGIN: Origin = Origin::MainWindow;

/// One variable row as the user left it.
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct VariableEdit {
    name: String,
    value: VariableEditValue,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum VariableEditValue {
    Plain {
        value: String,
    },
    /// A Secret, masked in the editor.
    Secret {
        value: String,
    },
}

impl From<VariableEdit> for VariableInput {
    fn from(edit: VariableEdit) -> VariableInput {
        match edit.value {
            VariableEditValue::Plain { value } => VariableInput::plain(edit.name, value),
            VariableEditValue::Secret { value } => VariableInput::secret(edit.name, value),
        }
    }
}

pub(crate) fn inputs(variables: Vec<VariableEdit>) -> Vec<VariableInput> {
    variables.into_iter().map(VariableInput::from).collect()
}

/// A reviewed Suggestion to add, as edited.
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SuggestionEdit {
    key: String,
    working_directory: String,
    command_line: String,
    /// As typed; empty for none.
    port: String,
    /// The Keys, as typed, of the Apps it starts after: others added with
    /// it, or ones already in the library.
    dependency_keys: Vec<String>,
}

/// The App editor's fields.
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AppEdit {
    key: String,
    working_directory: String,
    command_line: String,
    /// As typed; empty for none.
    port: String,
    variables: Vec<VariableEdit>,
    dependencies: Vec<Id>,
    is_excluded_from_start_all: bool,
    /// Empty for none.
    run_before: String,
    /// `HH:MM`; empty for none.
    restart_time: String,
}

impl AppEdit {
    /// The App to add, its variables, and its Dependencies.
    pub(crate) fn new_app(self) -> Result<(NewApp, Vec<VariableInput>, Vec<Id>), CommandError> {
        let mut new = NewApp::new(parse_key(&self.key)?, self.command_line);
        new.working_directory = self.working_directory;
        new.port = parse_port(&self.port, None)?;
        new.is_excluded_from_start_all = self.is_excluded_from_start_all;
        new.run_before = Some(self.run_before);
        new.restart_time = Some(self.restart_time);
        Ok((new, inputs(self.variables), self.dependencies))
    }

    /// Every field of the editor, as changes to the App.
    pub(crate) fn changes(self) -> Result<AppChanges, CommandError> {
        Ok(AppChanges {
            key: Some(parse_key(&self.key)?),
            working_directory: Some(self.working_directory),
            command_line: Some(self.command_line),
            variables: Some(inputs(self.variables)),
            dependencies: Some(self.dependencies),
            is_excluded_from_start_all: Some(self.is_excluded_from_start_all),
            port: Some(parse_port(&self.port, None)?),
            run_before: Some(Some(self.run_before)),
            restart_time: Some(Some(self.restart_time)),
        })
    }
}

/// One Environment Profile as edited; `profile_id` is `None` for a new one.
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProfileEdit {
    profile_id: Option<Id>,
    name: String,
    variables: Vec<VariableEdit>,
}

pub(crate) fn profile_inputs(profiles: Vec<ProfileEdit>) -> Vec<ProfileInput> {
    profiles
        .into_iter()
        .map(|edit| ProfileInput { profile_id: edit.profile_id, name: edit.name, variables: inputs(edit.variables) })
        .collect()
}

/// What an App's editor needs to know about the others.
#[derive(Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AppRelations {
    /// The other Apps it can't depend on, with the cycle that would make,
    /// e.g. "api → worker → api would be a dependency cycle."
    cycles: Vec<Cycle>,
    /// The Keys of the Apps that depend on it.
    dependents: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Cycle {
    app_id: Id,
    message: String,
}

// MARK: Names

/// A Key derived from `name` that no other App uses.
#[tauri::command]
#[specta::specta]
pub async fn suggested_app_key(
    state: tauri::State<'_, AppState>,
    name: String,
    excluding: Option<Id>,
) -> CommandResult<Key> {
    if let Some(result) =
        crate::lan::call(&state, "suggested_app_key", serde_json::json!({ "name": name, "excluding": excluding })).await
    {
        return result;
    }
    Ok(engine::suggested_app_key(&state.core()?.library.apps(), &name, excluding))
}

/// A Key derived from a Suggestion's name; empty if it has no usable characters.
#[tauri::command]
#[specta::specta]
pub fn key_from_name(name: String) -> String {
    Key::suggested_from(&name).map(|key| key.to_string()).unwrap_or_default()
}

#[tauri::command]
#[specta::specta]
pub fn app_version(app: tauri::AppHandle) -> String {
    app.package_info().version.to_string()
}

// MARK: Apps

#[tauri::command]
#[specta::specta]
pub async fn add_app(state: tauri::State<'_, AppState>, app: AppEdit) -> CommandResult<App> {
    if let Some(result) = crate::lan::call(&state, "add_app", serde_json::json!({ "app": app })).await {
        return result;
    }
    let (new, variables, dependencies) = app.new_app()?;
    Ok(state.core()?.library.add_app(new, variables, dependencies, ORIGIN)?)
}

#[tauri::command]
#[specta::specta]
pub async fn edit_app(state: tauri::State<'_, AppState>, app_id: Id, app: AppEdit) -> CommandResult {
    if let Some(result) =
        crate::lan::call(&state, "edit_app", serde_json::json!({ "app_id": app_id, "app": app })).await
    {
        return result;
    }
    state.core()?.library.edit_app(app_id, app.changes()?, ORIGIN)?;
    Ok(())
}

/// Adds the reviewed Suggestions in one save.
#[tauri::command]
#[specta::specta]
pub async fn add_apps(state: tauri::State<'_, AppState>, apps: Vec<SuggestionEdit>) -> CommandResult<Vec<App>> {
    if let Some(result) = crate::lan::call(&state, "add_apps", serde_json::json!({ "apps": apps })).await {
        return result;
    }
    let apps = new_apps(apps)?;
    Ok(state.core()?.library.add_apps(apps, ORIGIN)?)
}

/// Stops the App, then removes it and its logs.
#[tauri::command]
#[specta::specta]
pub async fn remove_app(state: tauri::State<'_, AppState>, app_id: Id) -> CommandResult {
    if let Some(result) = crate::lan::call(&state, "remove_app", serde_json::json!({ "app_id": app_id })).await {
        return result;
    }
    let core = state.core()?;
    Ok(editing::remove_app(&core.library, &core.targets, app_id, ORIGIN).await?)
}

/// The Dependencies the App can't have, and who depends on it.
#[tauri::command]
#[specta::specta]
pub async fn app_relations(state: tauri::State<'_, AppState>, app_id: Id) -> CommandResult<AppRelations> {
    if let Some(result) = crate::lan::call(&state, "app_relations", serde_json::json!({ "app_id": app_id })).await {
        return result;
    }
    let library = &state.core()?.library;
    library.app(app_id)?;
    Ok(relations(library, app_id))
}

pub(crate) fn relations(library: &AppLibrary, app_id: Id) -> AppRelations {
    let cycles = library
        .apps()
        .iter()
        .filter(|other| other.id != app_id)
        .filter_map(|other| {
            let keys = library.dependency_cycle(app_id, other.id)?;
            Some(Cycle { app_id: other.id, message: AppdError::DependencyCycle(keys).message() })
        })
        .collect();
    let dependents = library.dependents(app_id).iter().map(|app| app.key.to_string()).collect();
    AppRelations { cycles, dependents }
}

// MARK: Detection

/// Suggestions for a folder, scanned on this machine.
#[tauri::command]
#[specta::specta]
pub async fn scan_folder(state: tauri::State<'_, AppState>, path: String) -> CommandResult<Vec<AppSuggestion>> {
    if let Some(result) = crate::lan::call(&state, "scan_folder", serde_json::json!({ "path": path })).await {
        return result;
    }
    Ok(state.core()?.targets.scan_folder(&ExecutionTarget::ThisMachine, &path).await?)
}

/// Reviewed Suggestions merged into one, for the review's Merge.
#[tauri::command]
#[specta::specta]
pub fn merge_suggestions(suggestions: Vec<AppSuggestion>) -> Option<AppSuggestion> {
    engine::merge_suggestions(&suggestions)
}

// MARK: Environment

/// Saves the Environment editor: the global variables, its Profiles
/// (added, edited, removed), then which one is active (an index into
/// `profiles`, or none).
#[tauri::command]
#[specta::specta]
pub async fn save_environment(
    state: tauri::State<'_, AppState>,
    variables: Vec<VariableEdit>,
    profiles: Vec<ProfileEdit>,
    active: Option<u32>,
) -> CommandResult {
    if let Some(result) = crate::lan::call(
        &state,
        "save_environment",
        serde_json::json!({ "variables": variables, "profiles": profiles, "active": active }),
    )
    .await
    {
        return result;
    }
    let library = &state.core()?.library;
    let (variables, profiles) = (inputs(variables), profile_inputs(profiles));
    Ok(editing::save_environment(library, variables, profiles, active, ORIGIN)?)
}

#[tauri::command]
#[specta::specta]
pub async fn set_active_profile(state: tauri::State<'_, AppState>, profile_id: Option<Id>) -> CommandResult {
    if let Some(result) =
        crate::lan::call(&state, "set_active_profile", serde_json::json!({ "profile_id": profile_id })).await
    {
        return result;
    }
    state.core()?.library.set_active_profile(profile_id, ORIGIN)?;
    Ok(())
}

// MARK: Configuration Backup

/// Writes the whole `config.json` to `file`, for Export Configuration.
#[tauri::command]
#[specta::specta]
pub async fn export_config(state: tauri::State<'_, AppState>, file: String) -> CommandResult {
    if let Some(result) = crate::lan::call::<String>(&state, "export_config", serde_json::json!({})).await {
        let text = result?;
        return write_config_file(&file, &text);
    }
    let text = engine::export_config_text(&state.storage_root)?;
    write_config_file(&file, &text)
}

fn write_config_file(file: &str, text: &str) -> CommandResult {
    std::fs::write(file, text)
        .map_err(|error| AppdError::PersistenceFailed { path: file.to_string(), reason: error.to_string() }.into())
}

/// Replace the configuration from an exported `config.json`.
#[tauri::command]
#[specta::specta]
pub async fn import_config(state: tauri::State<'_, AppState>, file: String) -> CommandResult {
    let text = std::fs::read_to_string(&file)
        .map_err(|error| AppdError::PersistenceFailed { path: file.clone(), reason: error.to_string() })?;
    if let Some(result) =
        crate::lan::call::<()>(&state, "import_config_text", serde_json::json!({ "text": &text })).await
    {
        return result;
    }
    import_config_local(&state, &text).await
}

pub(crate) async fn import_config_local(state: &AppState, text: &str) -> CommandResult {
    let core = state.core()?;
    core.targets.stop_every_run(ORIGIN).await;
    engine::import_config_text(&state.storage_root, text)?;
    core.library.reload(ORIGIN)?;
    state.settings.reload();
    Ok(())
}

// MARK: Parsing

pub(crate) fn parse_key(raw: &str) -> Result<Key, AppdError> {
    Key::new(raw.trim())
}

/// A port as typed; empty is none. `app` names it in the message, for
/// a list of Suggestions.
fn parse_port(raw: &str, app: Option<&str>) -> Result<Option<i64>, CommandError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    trimmed.parse::<i64>().map(Some).map_err(|_| {
        let message = match app {
            Some(name) => format!("The port of “{name}” must be a number, e.g. 3000."),
            None => "The port must be a number, e.g. 3000.".to_string(),
        };
        CommandError::new(AppdError::InvalidPort(0), message)
    })
}

pub(crate) fn new_apps(edits: Vec<SuggestionEdit>) -> Result<Vec<NewApp>, CommandError> {
    edits
        .into_iter()
        .map(|edit| {
            let mut new = NewApp::new(parse_key(&edit.key)?, edit.command_line);
            new.port = parse_port(&edit.port, Some(&edit.key))?;
            new.working_directory = edit.working_directory;
            new.dependency_keys = edit.dependency_keys.iter().map(|key| parse_key(key)).collect::<Result<_, _>>()?;
            Ok(new)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Core;

    fn core() -> (Core, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("appd-editors-{}-{}", std::process::id(), Id::new()));
        std::fs::create_dir_all(&root).unwrap();
        (Core::open_in_process(&root).unwrap(), root)
    }

    fn suggestion(key: &str, port: &str) -> SuggestionEdit {
        SuggestionEdit {
            key: key.into(),
            working_directory: std::env::current_dir().unwrap().to_string_lossy().into_owned(),
            command_line: "sleep 30".into(),
            port: port.into(),
            dependency_keys: Vec::new(),
        }
    }

    #[test]
    fn a_port_that_is_not_a_number_is_named_in_the_message() {
        let error = new_apps(vec![suggestion("web", "30o0")]).unwrap_err();
        assert_eq!(error.message, "The port of “web” must be a number, e.g. 3000.");
        assert_eq!(parse_port(" ", None).unwrap(), None);
        assert_eq!(parse_port("3000", None).unwrap(), Some(3000));
    }

    #[test]
    fn variable_edits_become_the_cores_inputs() {
        let edit = |value| VariableEdit { name: "API_KEY".into(), value };
        assert_eq!(
            VariableInput::from(edit(VariableEditValue::Secret { value: "s3cret".into() })),
            VariableInput::secret("API_KEY", "s3cret")
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn says_which_dependencies_would_be_cycles_and_who_depends_on_a_app() {
        let (core, root) = core();
        let apps = new_apps(vec![suggestion("api", ""), suggestion("worker", "")]).unwrap();
        let apps = core.library.add_apps(apps, ORIGIN).unwrap();
        let (api, worker) = (apps[0].id, apps[1].id);
        let changes = AppChanges { dependencies: Some(vec![api]), ..Default::default() };
        core.library.edit_app(worker, changes, ORIGIN).unwrap();
        let relations = relations(&core.library, api);
        assert_eq!(relations.dependents, ["worker"]);
        assert_eq!(relations.cycles.len(), 1);
        assert_eq!(relations.cycles[0].app_id, worker);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reviewed_suggestions_start_after_others_added_with_them() {
        let (core, root) = core();
        let api = SuggestionEdit { dependency_keys: vec![" infra ".into()], ..suggestion("api", "") };
        let apps = new_apps(vec![api, suggestion("infra", "")]).unwrap();
        let apps = core.library.add_apps(apps, ORIGIN).unwrap();
        assert_eq!(apps[0].dependencies, [apps[1].id]);
        let _ = std::fs::remove_dir_all(root);
    }
}
