//! The editors: adding, editing and removing Projects, Services and
//! Environment Profiles, Secrets, Detect Services, and Import / Export.
//!
//! The UI sends what the user typed; this module parses it into the core's
//! types (Keys, Ports, variables), so a mistake comes back in the core's
//! words. Removing stops what is running first.

use engine::editing::{self, clashing, removed_by};
use engine::{
    AppdError, ExecutionTarget, Id, Key, KeyClash, NewService, Origin, ProfileInput, Project, ProjectChanges,
    ProjectDocument, Service, ServiceChanges, ServiceSuggestion, VariableInput,
};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::AppState;
use crate::Core;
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
    /// The Keys, as typed, of the Services it starts after: others added
    /// with it, or the Project's.
    dependency_keys: Vec<String>,
}

/// The Service editor's fields.
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ServiceEdit {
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

impl ServiceEdit {
    /// The Service to add, its variables, and its Dependencies.
    pub(crate) fn new_service(self) -> Result<(NewService, Vec<VariableInput>, Vec<Id>), CommandError> {
        let mut new = NewService::new(parse_key(&self.key)?, self.command_line);
        new.working_directory = self.working_directory;
        new.port = parse_port(&self.port, None)?;
        new.is_excluded_from_start_all = self.is_excluded_from_start_all;
        new.run_before = Some(self.run_before);
        new.restart_time = Some(self.restart_time);
        Ok((new, inputs(self.variables), self.dependencies))
    }

    /// Every field of the editor, as changes to the Service.
    pub(crate) fn changes(self) -> Result<ServiceChanges, CommandError> {
        Ok(ServiceChanges {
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

/// What a Service's editor needs to know about the others of its Project.
#[derive(Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ServiceRelations {
    /// The other Services it can't depend on, with the cycle that would make,
    /// e.g. "api → worker → api would be a dependency cycle."
    cycles: Vec<Cycle>,
    /// The Keys of the Services that depend on it.
    dependents: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Cycle {
    service_id: Id,
    message: String,
}

/// The review step of an import: what the file brings, read again on Import.
#[derive(Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    file_name: String,
    name: Key,
    services: Vec<ImportedService>,
    /// e.g. "2 project variables · profiles Development (active), Testing".
    environment: Option<String>,
    /// Every Secret the file names, which the import brings with its value.
    secrets: Vec<ImportedSecret>,
    /// The Project already using the file's Name, if any.
    clash: Option<ImportClash>,
}

#[derive(Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportedService {
    key: Key,
    working_directory: String,
    command_line: String,
    port: Option<u16>,
    is_excluded_from_start_all: bool,
    dependencies: Vec<Key>,
}

#[derive(Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportedSecret {
    /// The Secret's name; the review doesn't show its value.
    name: String,
    /// "project", the Service's Key, or "profile Testing".
    owner: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportClash {
    project_name: Key,
    /// The Name "Keep both" imports it under.
    free_key: Key,
    /// What Replace removes, e.g. "web (running, stopped first)"; empty if nothing.
    removed: Vec<String>,
}

/// What to do when the imported Name is taken.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ImportChoice {
    KeepBoth,
    Replace,
}

impl From<ImportChoice> for KeyClash {
    fn from(choice: ImportChoice) -> KeyClash {
        match choice {
            ImportChoice::KeepBoth => KeyClash::KeepBoth,
            ImportChoice::Replace => KeyClash::Replace,
        }
    }
}

// MARK: Names

/// A Name derived from `name` that no other Project uses.
#[tauri::command]
#[specta::specta]
pub async fn suggested_project_key(
    state: tauri::State<'_, AppState>,
    name: String,
    excluding: Option<Id>,
) -> CommandResult<Key> {
    if let Some(result) =
        crate::lan::call(&state, "suggested_project_key", serde_json::json!({ "name": name, "excluding": excluding }))
            .await
    {
        return result;
    }
    Ok(engine::suggested_project_key(&state.core()?.library.projects(), &name, excluding))
}

/// A Key derived from `name` that no other Service of the Project uses.
#[tauri::command]
#[specta::specta]
pub async fn suggested_service_key(
    state: tauri::State<'_, AppState>,
    project_id: Id,
    name: String,
    excluding: Option<Id>,
) -> CommandResult<Key> {
    if let Some(result) = crate::lan::call(
        &state,
        "suggested_service_key",
        serde_json::json!({ "project_id": project_id, "name": name, "excluding": excluding }),
    )
    .await
    {
        return result;
    }
    Ok(state.core()?.library.project(project_id)?.suggested_service_key(&name, excluding))
}

/// A Key derived from a Suggestion's name; empty if it has no usable characters.
#[tauri::command]
#[specta::specta]
pub fn key_from_name(name: String) -> String {
    Key::suggested_from(&name).map(|key| key.to_string()).unwrap_or_default()
}

// MARK: Projects

/// Adds a Project with the reviewed Suggestions as its first Services.
#[tauri::command]
#[specta::specta]
pub async fn add_project(
    state: tauri::State<'_, AppState>,
    name: String,
    services: Vec<SuggestionEdit>,
) -> CommandResult<Project> {
    if let Some(result) =
        crate::lan::call(&state, "add_project", serde_json::json!({ "name": name, "services": services })).await
    {
        return result;
    }
    let services = new_services(services)?;
    Ok(state.core()?.library.add_project(parse_key(&name)?, services, ORIGIN)?)
}

/// Saves the Project's editor.
#[tauri::command]
#[specta::specta]
pub async fn edit_project(state: tauri::State<'_, AppState>, project_id: Id, name: String) -> CommandResult {
    if let Some(result) =
        crate::lan::call(&state, "edit_project", serde_json::json!({ "project_id": project_id, "name": name })).await
    {
        return result;
    }
    let core = state.core()?;
    let changes = ProjectChanges { key: Some(parse_key(&name)?), ..Default::default() };
    editing::edit_project(&core.library, &core.targets, project_id, changes, ORIGIN).await?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn app_version(app: tauri::AppHandle) -> String {
    app.package_info().version.to_string()
}

/// Stops the Project's Services, then removes it and their logs.
#[tauri::command]
#[specta::specta]
pub async fn remove_project(state: tauri::State<'_, AppState>, project_id: Id) -> CommandResult {
    if let Some(result) =
        crate::lan::call(&state, "remove_project", serde_json::json!({ "project_id": project_id })).await
    {
        return result;
    }
    let core = state.core()?;
    Ok(editing::remove_project(&core.library, &core.targets, project_id, ORIGIN).await?)
}

// MARK: Services

#[tauri::command]
#[specta::specta]
pub async fn add_service(
    state: tauri::State<'_, AppState>,
    project_id: Id,
    service: ServiceEdit,
) -> CommandResult<Service> {
    if let Some(result) =
        crate::lan::call(&state, "add_service", serde_json::json!({ "project_id": project_id, "service": service }))
            .await
    {
        return result;
    }
    let (new, variables, dependencies) = service.new_service()?;
    Ok(state.core()?.library.add_service(project_id, new, variables, dependencies, ORIGIN)?)
}

#[tauri::command]
#[specta::specta]
pub async fn edit_service(state: tauri::State<'_, AppState>, service_id: Id, service: ServiceEdit) -> CommandResult {
    if let Some(result) =
        crate::lan::call(&state, "edit_service", serde_json::json!({ "service_id": service_id, "service": service }))
            .await
    {
        return result;
    }
    state.core()?.library.edit_service(service_id, service.changes()?, ORIGIN)?;
    Ok(())
}

/// Adds the reviewed Suggestions of Detect Services in one save.
#[tauri::command]
#[specta::specta]
pub async fn add_services(
    state: tauri::State<'_, AppState>,
    project_id: Id,
    services: Vec<SuggestionEdit>,
) -> CommandResult<Vec<Service>> {
    if let Some(result) =
        crate::lan::call(&state, "add_services", serde_json::json!({ "project_id": project_id, "services": services }))
            .await
    {
        return result;
    }
    let services = new_services(services)?;
    Ok(state.core()?.library.add_services(services, project_id, ORIGIN)?)
}

/// Stops the Service, then removes it and its logs.
#[tauri::command]
#[specta::specta]
pub async fn remove_service(state: tauri::State<'_, AppState>, service_id: Id) -> CommandResult {
    if let Some(result) =
        crate::lan::call(&state, "remove_service", serde_json::json!({ "service_id": service_id })).await
    {
        return result;
    }
    let core = state.core()?;
    Ok(editing::remove_service(&core.library, &core.targets, service_id, ORIGIN).await?)
}

/// The Dependencies the Service can't have, and who depends on it.
#[tauri::command]
#[specta::specta]
pub async fn service_relations(state: tauri::State<'_, AppState>, service_id: Id) -> CommandResult<ServiceRelations> {
    if let Some(result) =
        crate::lan::call(&state, "service_relations", serde_json::json!({ "service_id": service_id })).await
    {
        return result;
    }
    let (project, _) = state.core()?.library.service(service_id)?;
    Ok(relations(&project, service_id))
}

pub(crate) fn relations(project: &Project, service_id: Id) -> ServiceRelations {
    let cycles = project
        .services
        .iter()
        .filter(|other| other.id != service_id)
        .filter_map(|other| {
            let keys = project.dependency_cycle(service_id, other.id)?;
            Some(Cycle { service_id: other.id, message: AppdError::DependencyCycle(keys).message() })
        })
        .collect();
    let dependents = project.dependents(service_id).iter().map(|service| service.key.to_string()).collect();
    ServiceRelations { cycles, dependents }
}

// MARK: Detection

/// Suggestions for a folder, scanned on this machine.
#[tauri::command]
#[specta::specta]
pub async fn scan_folder(state: tauri::State<'_, AppState>, path: String) -> CommandResult<Vec<ServiceSuggestion>> {
    if let Some(result) = crate::lan::call(&state, "scan_folder", serde_json::json!({ "path": path })).await {
        return result;
    }
    Ok(state.core()?.targets.scan_folder(&ExecutionTarget::ThisMachine, &path).await?)
}

/// Suggestions for an existing Project, without what its Services cover.
#[tauri::command]
#[specta::specta]
pub async fn scan_project(state: tauri::State<'_, AppState>, project_id: Id) -> CommandResult<Vec<ServiceSuggestion>> {
    if let Some(result) =
        crate::lan::call(&state, "scan_project", serde_json::json!({ "project_id": project_id })).await
    {
        return result;
    }
    let core = state.core()?;
    let project = core.library.project(project_id)?;
    Ok(core.targets.scan_project(&project).await?)
}

/// Reviewed Suggestions merged into one, for the review's Merge.
#[tauri::command]
#[specta::specta]
pub fn merge_suggestions(suggestions: Vec<ServiceSuggestion>) -> Option<ServiceSuggestion> {
    engine::merge_suggestions(&suggestions)
}

// MARK: Environment

/// Saves the Environment editor: the Project's variables, its Profiles
/// (added, edited, removed), then which one is active (an index into
/// `profiles`, or none).
#[tauri::command]
#[specta::specta]
pub async fn save_environment(
    state: tauri::State<'_, AppState>,
    project_id: Id,
    variables: Vec<VariableEdit>,
    profiles: Vec<ProfileEdit>,
    active: Option<u32>,
) -> CommandResult {
    if let Some(result) = crate::lan::call(
        &state,
        "save_environment",
        serde_json::json!({ "project_id": project_id, "variables": variables, "profiles": profiles, "active": active }),
    )
    .await
    {
        return result;
    }
    let library = &state.core()?.library;
    let (variables, profiles) = (inputs(variables), profile_inputs(profiles));
    Ok(editing::save_environment(library, project_id, variables, profiles, active, ORIGIN)?)
}

#[tauri::command]
#[specta::specta]
pub async fn set_active_profile(
    state: tauri::State<'_, AppState>,
    project_id: Id,
    profile_id: Option<Id>,
) -> CommandResult {
    if let Some(result) = crate::lan::call(
        &state,
        "set_active_profile",
        serde_json::json!({ "project_id": project_id, "profile_id": profile_id }),
    )
    .await
    {
        return result;
    }
    state.core()?.library.set_active_profile(profile_id, project_id, ORIGIN)?;
    Ok(())
}

// MARK: Import and Export

/// Reads a Project file for the import's review step.
#[tauri::command]
#[specta::specta]
pub async fn read_project_file(state: tauri::State<'_, AppState>, file: String) -> CommandResult<ImportPreview> {
    let text = read_text(&file)?;
    if let Some(result) = crate::lan::call(
        &state,
        "read_project_file_text",
        serde_json::json!({ "file_name": file_name(&file), "text": &text }),
    )
    .await
    {
        return result;
    }
    let core = state.core()?;
    let document = ProjectDocument::from_yaml(&text)?;
    let is_active = |id: Id| core.targets.status(id).state.is_active();
    Ok(preview(&core.library.projects(), is_active, &document, file_name(&file)))
}

/// Imports the Project file. On Replace, Services the file no longer has are
/// stopped first, and their logs removed after.
#[tauri::command]
#[specta::specta]
pub async fn import_project(
    state: tauri::State<'_, AppState>,
    file: String,
    choice: Option<ImportChoice>,
) -> CommandResult<Project> {
    let text = read_text(&file)?;
    if let Some(result) = crate::lan::call(
        &state,
        "import_project_text",
        serde_json::json!({ "file_name": file_name(&file), "text": &text, "choice": choice }),
    )
    .await
    {
        return result;
    }
    let core = state.core()?;
    let document = ProjectDocument::from_yaml(&text)?;
    let on_key_clash = choice.map(KeyClash::from);
    Ok(editing::import_project(&core.library, &core.targets, &document, on_key_clash, ORIGIN).await?)
}

/// Writes the Project's file to `file`.
#[tauri::command]
#[specta::specta]
pub async fn export_project(state: tauri::State<'_, AppState>, project_id: Id, file: String) -> CommandResult {
    if let Some(result) =
        crate::lan::call::<String>(&state, "export_project", serde_json::json!({ "project_id": project_id })).await
    {
        let yaml = result?;
        std::fs::write(&file, yaml)
            .map_err(|error| AppdError::PersistenceFailed { path: file, reason: error.to_string() })?;
        return Ok(());
    }
    let yaml = export_text(state.core()?, project_id)?;
    std::fs::write(&file, yaml)
        .map_err(|error| AppdError::PersistenceFailed { path: file, reason: error.to_string() })?;
    Ok(())
}

pub(crate) fn preview_text(core: &Core, text: &str, file_name: String) -> CommandResult<ImportPreview> {
    let document = ProjectDocument::from_yaml(text).map_err(CommandError::from)?;
    let is_active = |id: Id| core.targets.status(id).state.is_active();
    Ok(preview(&core.library.projects(), is_active, &document, file_name))
}

pub(crate) async fn import_text(
    core: &Core,
    text: &str,
    _file_name: String,
    choice: Option<ImportChoice>,
) -> CommandResult<Project> {
    let document = ProjectDocument::from_yaml(text).map_err(CommandError::from)?;
    let on_key_clash = choice.map(KeyClash::from);
    Ok(editing::import_project(&core.library, &core.targets, &document, on_key_clash, ORIGIN).await?)
}

pub(crate) fn export_text(core: &Core, project_id: Id) -> CommandResult<String> {
    let project = core.library.project(project_id)?;
    Ok(ProjectDocument::from(&project).to_yaml())
}

fn read_text(file: &str) -> Result<String, AppdError> {
    std::fs::read_to_string(file)
        .map_err(|error| AppdError::PersistenceFailed { path: file.to_string(), reason: error.to_string() })
}

pub(crate) fn file_name(file: &str) -> String {
    std::path::Path::new(file).file_name().map_or_else(|| file.to_string(), |name| name.to_string_lossy().into_owned())
}

/// The review of an import among `projects`, whose active Services
/// `is_active` says.
pub(crate) fn preview(
    projects: &[Project],
    is_active: impl Fn(Id) -> bool,
    document: &ProjectDocument,
    file_name: String,
) -> ImportPreview {
    let clash = clashing(projects, document).map(|existing| ImportClash {
        project_name: existing.name.clone(),
        free_key: engine::free_project_key(projects, document.name()),
        removed: removed_by(&existing, document)
            .map(|service| {
                if is_active(service.id) {
                    format!("{} (running, stopped first)", service.key)
                } else {
                    service.key.to_string()
                }
            })
            .collect(),
    });
    let services = document
        .services()
        .iter()
        .map(|service| ImportedService {
            key: service.key.clone(),
            working_directory: service.working_directory.clone(),
            command_line: service.command_line.clone(),
            port: service.port,
            is_excluded_from_start_all: service.is_excluded_from_start_all,
            dependencies: service.dependencies.clone(),
        })
        .collect();
    let secret = |name: &String, owner: String| ImportedSecret { name: name.clone(), owner };
    let secrets = document
        .variables()
        .secret_names
        .iter()
        .map(|name| secret(name, "project".into()))
        .chain(document.services().iter().flat_map(|service| {
            service.variables.secret_names.iter().map(|name| secret(name, service.key.to_string()))
        }))
        .chain(document.profiles().iter().flat_map(|profile| {
            profile.variables.secret_names.iter().map(|name| secret(name, format!("profile {}", profile.name)))
        }))
        .collect();
    ImportPreview {
        file_name,
        name: document.name().clone(),
        services,
        environment: environment_summary(document),
        secrets,
        clash,
    }
}

/// e.g. "2 project variables · profiles Development (active), Testing".
fn environment_summary(document: &ProjectDocument) -> Option<String> {
    let mut parts = Vec::new();
    let plain = document.variables().values.len() - document.variables().secret_names.len();
    match plain {
        0 => {}
        1 => parts.push("1 project variable".to_string()),
        count => parts.push(format!("{count} project variables")),
    }
    let profiles = document.profiles();
    if !profiles.is_empty() {
        let names: Vec<String> = profiles
            .iter()
            .map(|profile| {
                if Some(profile.name.as_str()) == document.active_profile() {
                    format!("{} (active)", profile.name)
                } else {
                    profile.name.clone()
                }
            })
            .collect();
        let label = if profiles.len() == 1 { "profile" } else { "profiles" };
        parts.push(format!("{label} {}", names.join(", ")));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

// MARK: Parsing

pub(crate) fn parse_key(raw: &str) -> Result<Key, AppdError> {
    Key::new(raw.trim())
}

/// A port as typed; empty is none. `service` names it in the message, for
/// a list of Suggestions.
fn parse_port(raw: &str, service: Option<&str>) -> Result<Option<i64>, CommandError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    trimmed.parse::<i64>().map(Some).map_err(|_| {
        let message = match service {
            Some(name) => format!("The port of “{name}” must be a number, e.g. 3000."),
            None => "The port must be a number, e.g. 3000.".to_string(),
        };
        CommandError::new(AppdError::InvalidPort(0), message)
    })
}

pub(crate) fn new_services(edits: Vec<SuggestionEdit>) -> Result<Vec<NewService>, CommandError> {
    edits
        .into_iter()
        .map(|edit| {
            let mut new = NewService::new(parse_key(&edit.key)?, edit.command_line);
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
        let error = new_services(vec![suggestion("web", "30o0")]).unwrap_err();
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
    async fn says_which_dependencies_would_be_cycles_and_who_depends_on_a_service() {
        let (core, root) = core();
        let services = new_services(vec![suggestion("api", ""), suggestion("worker", "")]).unwrap();
        let project = core.library.add_project(Key::new("shop").unwrap(), services, ORIGIN).unwrap();
        let (api, worker) = (project.services[0].id, project.services[1].id);
        let changes = ServiceChanges { dependencies: Some(vec![api]), ..Default::default() };
        core.library.edit_service(worker, changes, ORIGIN).unwrap();

        let project = core.library.project(project.id).unwrap();
        let relations = relations(&project, api);
        assert_eq!(relations.dependents, ["worker"]);
        assert_eq!(relations.cycles.len(), 1);
        assert_eq!(relations.cycles[0].service_id, worker);
        assert_eq!(relations.cycles[0].message, "api → worker → api would be a dependency cycle.");
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reviewed_suggestions_start_after_others_added_with_them() {
        let (core, root) = core();
        let api = SuggestionEdit { dependency_keys: vec![" infra ".into()], ..suggestion("api", "") };
        let services = new_services(vec![api, suggestion("infra", "")]).unwrap();
        let project = core.library.add_project(Key::new("shop").unwrap(), services, ORIGIN).unwrap();
        assert_eq!(project.services[0].dependencies, [project.services[1].id]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn previews_an_import_that_clashes_with_an_existing_project() {
        let (core, root) = core();
        let services = new_services(vec![suggestion("web", "3000")]).unwrap();
        let project = core.library.add_project(Key::new("shop").unwrap(), services, ORIGIN).unwrap();
        let changes = ProjectChanges {
            variables: Some(vec![VariableInput::plain("MODE", "dev"), VariableInput::secret("TOKEN", "t")]),
            ..Default::default()
        };
        core.library.edit_project(project.id, changes, ORIGIN).unwrap();
        core.library.add_profile(project.id, "Testing", Vec::new(), ORIGIN).unwrap();
        let document = ProjectDocument::from(&core.library.project(project.id).unwrap());
        // Added after the export, so Replace would remove it.
        core.library.add_services(new_services(vec![suggestion("docs", "")]).unwrap(), project.id, ORIGIN).unwrap();

        let is_active = |id| core.targets.status(id).state.is_active();
        let preview = preview(&core.library.projects(), is_active, &document, "shop.yaml".into());
        assert_eq!(preview.services.len(), 1);
        assert_eq!(preview.environment.as_deref(), Some("1 project variable · profile Testing"));
        assert_eq!(preview.secrets.len(), 1);
        assert_eq!((preview.secrets[0].name.as_str(), preview.secrets[0].owner.as_str()), ("TOKEN", "project"));
        let clash = preview.clash.expect("shop is taken");
        assert_eq!(clash.project_name.as_str(), "shop");
        assert_eq!(clash.free_key.as_str(), "shop-2");
        assert_eq!(clash.removed, ["docs"]);
        let _ = std::fs::remove_dir_all(root);
    }
}
