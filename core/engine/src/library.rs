use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::model::VariableValue;
use crate::storage::{ProjectStorage, UnreadableProjectFile};
use crate::{
    AppdError, EnvironmentProfile, ExecutionTarget, Id, Key, NewService, Origin, Project, ProjectDocument, Service,
    VariableInput, Variables, validate,
};

/// A change to the Project Configuration, tagged with the Origin that caused it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub enum ProjectLibraryEvent {
    ProjectAdded {
        project: Project,
        origin: Origin,
    },
    /// The Project itself or one of its Services or Profiles was added, edited or removed.
    ProjectUpdated {
        project: Project,
        origin: Origin,
    },
    ProjectRemoved {
        id: Id,
        origin: Origin,
    },
}

/// What to do when an imported Project's Key is already used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyClash {
    /// Swap the imported Configuration into the Project with that Key,
    /// keeping its identity (and so its logs), sort order and favourite.
    Replace,
    /// Add the import under a free Key (`free_project_key`).
    KeepBoth,
}

/// The fields of a Project to change; `None` leaves a field as it is.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectChanges {
    pub key: Option<Key>,
    pub is_favorite: Option<bool>,
    pub variables: Option<Vec<VariableInput>>,
}

/// The fields of a Service to change; `None` leaves a field as it is. For
/// `port` and `run_before`, `Some(None)` removes the value.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ServiceChanges {
    pub key: Option<Key>,
    pub working_directory: Option<String>,
    pub command_line: Option<String>,
    pub variables: Option<Vec<VariableInput>>,
    pub dependencies: Option<Vec<Id>>,
    pub is_excluded_from_start_all: Option<bool>,
    #[serde(with = "double_option", skip_serializing_if = "Option::is_none")]
    pub port: Option<Option<i64>>,
    #[serde(with = "double_option", skip_serializing_if = "Option::is_none")]
    pub run_before: Option<Option<String>>,
    #[serde(with = "double_option", skip_serializing_if = "Option::is_none")]
    pub restart_time: Option<Option<String>>,
}

/// `Option<Option<T>>` as a field that is absent (`None`), `null`
/// (`Some(None)`), or a value, so "leave it" and "remove it" stay apart.
mod double_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<T: Serialize, S: Serializer>(value: &Option<Option<T>>, serializer: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(inner) => inner.serialize(serializer),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Option<T>>, D::Error> {
        Option::<T>::deserialize(deserializer).map(Some)
    }
}

/// The fields of an Environment Profile to change; `None` leaves a field as it is.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProfileChanges {
    pub name: Option<String>,
    pub variables: Option<Vec<VariableInput>>,
}

/// Owns every Project and its Services: validates changes, persists them, and
/// broadcasts them as [`ProjectLibraryEvent`]s.
///
/// A change is persisted before it becomes visible; if writing fails, the
/// library is left unchanged and the error is returned. Changes are applied
/// one at a time, in call order.
///
/// Secret values are kept with the other variables, in the Project
/// Configuration; only their names tell the app to mask them.
pub struct ProjectLibrary {
    /// `None` for a mirror: its Projects are kept elsewhere.
    storage: Option<ProjectStorage>,
    state: Mutex<State>,
    unreadable_files: Vec<UnreadableProjectFile>,
}

struct State {
    projects: HashMap<Id, Project>,
    subscribers: Vec<mpsc::UnboundedSender<ProjectLibraryEvent>>,
}

impl ProjectLibrary {
    /// Loads every stored Project from `storage_root`. Files that can't be
    /// loaded are listed in `unreadable_files` rather than failing the rest;
    /// only an unreadable folder fails.
    pub fn open(storage_root: &Path) -> Result<ProjectLibrary, AppdError> {
        let storage = ProjectStorage::new(storage_root);
        let (projects, unreadable_files) = storage.load_all()?;
        Ok(ProjectLibrary {
            storage: Some(storage),
            state: Mutex::new(State {
                projects: projects.into_iter().map(|project| (project.id, project)).collect(),
                subscribers: Vec::new(),
            }),
            unreadable_files,
        })
    }

    /// A library that stores nothing and holds the Projects another
    /// appd gives it with `mirror`: the core's, inside a WSL distro,
    /// where the Project Configuration isn't kept.
    pub fn mirror() -> ProjectLibrary {
        ProjectLibrary {
            storage: None,
            state: Mutex::new(State { projects: HashMap::new(), subscribers: Vec::new() }),
            unreadable_files: Vec::new(),
        }
    }

    /// Makes `projects` the library's Projects, as they are: they were
    /// validated where they are kept. Announces each one added, changed or
    /// removed, so a Service manager notices changed Configurations.
    pub fn replace_projects(&self, projects: Vec<Project>, origin: Origin) {
        replace(&mut self.state(), projects, origin);
    }

    /// Takes in the Project Configuration as stored now, after another
    /// appd changed it (the `appd` command), and
    /// announces each Project added, changed or removed, as
    /// `replace_projects` does. Files that can't be loaded are left out, as
    /// at launch. A mirror has nothing to reload.
    pub fn reload(&self, origin: Origin) -> Result<(), AppdError> {
        let Some(storage) = &self.storage else { return Ok(()) };
        // Locked while reading, so no change made here falls between.
        let mut state = self.state();
        let (projects, _) = storage.load_all()?;
        replace(&mut state, projects, origin);
        Ok(())
    }

    /// The Project files that couldn't be loaded, to tell the user once.
    pub fn unreadable_files(&self) -> &[UnreadableProjectFile] {
        &self.unreadable_files
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    // MARK: Reading

    /// All Projects, in sort order.
    pub fn projects(&self) -> Vec<Project> {
        sorted(&self.state().projects)
    }

    pub fn project(&self, id: Id) -> Result<Project, AppdError> {
        self.state().projects.get(&id).cloned().ok_or(AppdError::ProjectNotFound(id))
    }

    /// A Service together with the Project it belongs to.
    pub fn service(&self, id: Id) -> Result<(Project, Service), AppdError> {
        let state = self.state();
        let (project, index) = locate_service(&state, id)?;
        Ok((project.clone(), project.services[index].clone()))
    }

    /// The variables of a Run of the Service: the Project's, then the
    /// Service's, then the active Environment Profile's, each overriding the
    /// one before.
    pub(crate) fn resolved_variables(&self, service_id: Id) -> Result<BTreeMap<String, String>, AppdError> {
        let (project, service) = self.service(service_id)?;
        let mut resolved = BTreeMap::new();
        for variables in run_layers(&project, &service) {
            for name in variables.secret_names {
                if !variables.values.contains_key(&name) {
                    return Err(AppdError::SecretMissing(name));
                }
            }
            resolved.extend(variables.values);
        }
        Ok(resolved)
    }

    /// All Projects plus a stream of every change after that snapshot. Taking
    /// both at once means no change falls between them.
    pub fn subscribe(&self) -> (Vec<Project>, mpsc::UnboundedReceiver<ProjectLibraryEvent>) {
        let mut state = self.state();
        let (sender, receiver) = mpsc::unbounded_channel();
        state.subscribers.push(sender);
        (sorted(&state.projects), receiver)
    }

    pub fn events(&self) -> mpsc::UnboundedReceiver<ProjectLibraryEvent> {
        self.subscribe().1
    }

    // MARK: Projects

    /// Adds a Project on this machine, with `services` (e.g. reviewed
    /// Suggestions) in the same save: either all of it is added or none of it.
    pub fn add_project(&self, name: Key, services: Vec<NewService>, origin: Origin) -> Result<Project, AppdError> {
        self.add_project_on(ExecutionTarget::ThisMachine, name, services, origin)
    }

    /// Adds a Project whose Services run on `target`, like `add_project`.
    pub fn add_project_on(
        &self,
        target: ExecutionTarget,
        name: Key,
        services: Vec<NewService>,
        origin: Origin,
    ) -> Result<Project, AppdError> {
        let mut state = self.state();
        ensure_project_key_is_free(&state, &name)?;
        let target = validate::execution_target(target)?;
        let mut project = Project::new(name, next_sort_order(&state));
        project.execution_target = target;
        append(services, &mut project)?;
        self.commit(&mut state, &project)?;
        broadcast(&mut state, ProjectLibraryEvent::ProjectAdded { project: project.clone(), origin });
        Ok(project)
    }

    pub fn edit_project(&self, id: Id, changes: ProjectChanges, origin: Origin) -> Result<Project, AppdError> {
        let mut state = self.state();
        let mut project = state.projects.get(&id).cloned().ok_or(AppdError::ProjectNotFound(id))?;
        if let Some(name) = changes.key
            && name != project.name
        {
            ensure_project_key_is_free(&state, &name)?;
            project.name = name;
        }
        if let Some(is_favorite) = changes.is_favorite {
            project.is_favorite = is_favorite;
        }
        if let Some(variables) = changes.variables {
            project.variables = self.apply(&variables)?;
        }
        self.commit(&mut state, &project)?;
        broadcast(&mut state, ProjectLibraryEvent::ProjectUpdated { project: project.clone(), origin });
        Ok(project)
    }

    pub fn remove_project(&self, id: Id, origin: Origin) -> Result<(), AppdError> {
        let mut state = self.state();
        if !state.projects.contains_key(&id) {
            return Err(AppdError::ProjectNotFound(id));
        }
        if let Some(storage) = &self.storage {
            storage.delete(id)?;
        }
        state.projects.remove(&id);
        broadcast(&mut state, ProjectLibraryEvent::ProjectRemoved { id, origin });
        Ok(())
    }

    /// Adds the Project a Project file describes, in one save.
    ///
    /// If another Project has the document's Key, nothing is changed unless
    /// `on_key_clash` says what to do. On [`KeyClash::Replace`], Services and
    /// Profiles matching the old ones by Key and name keep their identity,
    /// and with it their logs.
    pub fn import_project(
        &self,
        document: &ProjectDocument,
        on_key_clash: Option<KeyClash>,
        origin: Origin,
    ) -> Result<Project, AppdError> {
        let mut state = self.state();
        let existing = state.projects.values().find(|project| project.name == *document.name()).cloned();
        let mut project = match (&existing, on_key_clash) {
            (None, _) => Project::new(document.name().clone(), next_sort_order(&state)),
            (Some(_), None) => return Err(AppdError::DuplicateProjectKey(document.name().clone())),
            (Some(_), Some(KeyClash::KeepBoth)) => {
                let name = free_project_key(&state, document.name());
                Project::new(name, next_sort_order(&state))
            }
            (Some(existing), Some(KeyClash::Replace)) => {
                let mut project = Project::new(existing.name.clone(), existing.sort_order);
                project.id = existing.id;
                project.is_favorite = existing.is_favorite;
                project
            }
        };
        let replaced = existing.filter(|_| on_key_clash == Some(KeyClash::Replace));
        project.execution_target = validate::execution_target(document.execution_target().clone())?;
        project.variables = document.variables().clone();
        project.services = document
            .services()
            .iter()
            .map(|imported| Service {
                id: replaced
                    .as_ref()
                    .and_then(|replaced| replaced.services.iter().find(|service| service.key == imported.key))
                    .map_or_else(Id::new, |service| service.id),
                key: imported.key.clone(),
                working_directory: imported.working_directory.clone(),
                command_line: imported.command_line.clone(),
                environment: imported.variables.values.clone(),
                secret_names: imported.variables.secret_names.clone(),
                dependencies: Vec::new(),
                is_excluded_from_start_all: imported.is_excluded_from_start_all,
                port: imported.port,
                run_before: imported.run_before.clone(),
                restart_time: imported.restart_time.clone(),
            })
            .collect();
        let ids_by_key: HashMap<Key, Id> =
            project.services.iter().map(|service| (service.key.clone(), service.id)).collect();
        for (service, imported) in project.services.iter_mut().zip(document.services()) {
            service.dependencies =
                imported.dependencies.iter().filter_map(|key| ids_by_key.get(key).copied()).collect();
        }
        project.profiles = document
            .profiles()
            .iter()
            .map(|imported| {
                let id = replaced
                    .as_ref()
                    .and_then(|replaced| replaced.profiles.iter().find(|profile| profile.name == imported.name))
                    .map_or_else(Id::new, |profile| profile.id);
                EnvironmentProfile::new(id, imported.name.clone(), imported.variables.clone())
            })
            .collect();
        project.active_profile_id = project
            .profiles
            .iter()
            .find(|profile| Some(profile.name.as_str()) == document.active_profile())
            .map(|profile| profile.id);
        self.commit(&mut state, &project)?;
        let event = match replaced {
            Some(_) => ProjectLibraryEvent::ProjectUpdated { project: project.clone(), origin },
            None => ProjectLibraryEvent::ProjectAdded { project: project.clone(), origin },
        };
        broadcast(&mut state, event);
        Ok(project)
    }

    /// `key` if no Project uses it, else the first free `key-2`, `key-3`, ….
    pub fn free_project_key(&self, key: &Key) -> Key {
        free_project_key(&self.state(), key)
    }

    // MARK: Services

    pub fn add_service(
        &self,
        project_id: Id,
        service: NewService,
        variables: Vec<VariableInput>,
        dependencies: Vec<Id>,
        origin: Origin,
    ) -> Result<Service, AppdError> {
        let mut state = self.state();
        let mut project = state.projects.get(&project_id).cloned().ok_or(AppdError::ProjectNotFound(project_id))?;
        ensure_service_key_is_free(&project, &service.key)?;
        let dependency_keys = service.dependency_keys.clone();
        let mut service = make_service(service)?;
        service.set_variables(self.apply(&variables)?);
        let service_id = service.id;
        project.services.push(service);
        let mut dependencies = dependencies;
        dependencies.extend(dependency_ids(&dependency_keys, &project)?);
        set_dependencies(&dependencies, service_id, &mut project)?;
        self.commit(&mut state, &project)?;
        broadcast(&mut state, ProjectLibraryEvent::ProjectUpdated { project: project.clone(), origin });
        Ok(project.services.last().cloned().expect("just added"))
    }

    /// Adds several Services to a Project in one save (e.g. reviewed
    /// Suggestions): either all of them are added or none.
    pub fn add_services(
        &self,
        services: Vec<NewService>,
        project_id: Id,
        origin: Origin,
    ) -> Result<Vec<Service>, AppdError> {
        let mut state = self.state();
        let mut project = state.projects.get(&project_id).cloned().ok_or(AppdError::ProjectNotFound(project_id))?;
        let existing = project.services.len();
        append(services, &mut project)?;
        self.commit(&mut state, &project)?;
        broadcast(&mut state, ProjectLibraryEvent::ProjectUpdated { project: project.clone(), origin });
        Ok(project.services[existing..].to_vec())
    }

    pub fn edit_service(&self, id: Id, changes: ServiceChanges, origin: Origin) -> Result<Service, AppdError> {
        let mut state = self.state();
        let (project, index) = locate_service(&state, id)?;
        let mut project = project.clone();
        let mut service = project.services[index].clone();
        if let Some(key) = changes.key
            && key != service.key
        {
            ensure_service_key_is_free(&project, &key)?;
            service.key = key;
        }
        if let Some(working_directory) = changes.working_directory {
            service.working_directory = validate::working_directory(&working_directory)?;
        }
        if let Some(command_line) = changes.command_line {
            service.command_line = validate::command_line(&command_line)?;
        }
        if let Some(variables) = changes.variables {
            service.set_variables(self.apply(&variables)?);
        }
        if let Some(is_excluded) = changes.is_excluded_from_start_all {
            service.is_excluded_from_start_all = is_excluded;
        }
        if let Some(port) = changes.port {
            service.port = validate::port(port)?;
        }
        if let Some(run_before) = changes.run_before {
            service.run_before = validate::optional_text(run_before.as_deref());
        }
        if let Some(restart_time) = changes.restart_time {
            service.restart_time = validate::restart_time(restart_time.as_deref())?;
        }
        project.services[index] = service;
        if let Some(dependencies) = changes.dependencies {
            set_dependencies(&dependencies, id, &mut project)?;
        }
        self.commit(&mut state, &project)?;
        broadcast(&mut state, ProjectLibraryEvent::ProjectUpdated { project: project.clone(), origin });
        Ok(project.services[index].clone())
    }

    /// Removes the Service, and removes it from every other Service's Dependencies.
    pub fn remove_service(&self, id: Id, origin: Origin) -> Result<(), AppdError> {
        let mut state = self.state();
        let (project, index) = locate_service(&state, id)?;
        let mut project = project.clone();
        project.services.remove(index);
        for service in &mut project.services {
            service.dependencies.retain(|dependency| *dependency != id);
        }
        self.commit(&mut state, &project)?;
        broadcast(&mut state, ProjectLibraryEvent::ProjectUpdated { project, origin });
        Ok(())
    }

    // MARK: Environment Profiles

    pub fn add_profile(
        &self,
        project_id: Id,
        name: &str,
        variables: Vec<VariableInput>,
        origin: Origin,
    ) -> Result<EnvironmentProfile, AppdError> {
        let mut state = self.state();
        let mut project = state.projects.get(&project_id).cloned().ok_or(AppdError::ProjectNotFound(project_id))?;
        let name = validate::name(name)?;
        ensure_profile_name_is_free(&project, &name)?;
        let id = Id::new();
        let profile = EnvironmentProfile::new(id, name, self.apply(&variables)?);
        project.profiles.push(profile.clone());
        self.commit(&mut state, &project)?;
        broadcast(&mut state, ProjectLibraryEvent::ProjectUpdated { project, origin });
        Ok(profile)
    }

    pub fn edit_profile(
        &self,
        id: Id,
        changes: ProfileChanges,
        origin: Origin,
    ) -> Result<EnvironmentProfile, AppdError> {
        let mut state = self.state();
        let (project, index) = locate_profile(&state, id)?;
        let mut project = project.clone();
        let mut profile = project.profiles[index].clone();
        if let Some(name) = changes.name {
            let name = validate::name(&name)?;
            if name != profile.name {
                ensure_profile_name_is_free(&project, &name)?;
            }
            profile.name = name;
        }
        if let Some(variables) = changes.variables {
            profile.variables = self.apply(&variables)?;
        }
        project.profiles[index] = profile.clone();
        self.commit(&mut state, &project)?;
        broadcast(&mut state, ProjectLibraryEvent::ProjectUpdated { project, origin });
        Ok(profile)
    }

    /// Removes the Profile; if it was active, the Project has none active.
    pub fn remove_profile(&self, id: Id, origin: Origin) -> Result<(), AppdError> {
        let mut state = self.state();
        let (project, index) = locate_profile(&state, id)?;
        let mut project = project.clone();
        project.profiles.remove(index);
        if project.active_profile_id == Some(id) {
            project.active_profile_id = None;
        }
        self.commit(&mut state, &project)?;
        broadcast(&mut state, ProjectLibraryEvent::ProjectUpdated { project, origin });
        Ok(())
    }

    /// Makes `profile_id` the Project's active Profile, or none with `None`.
    pub fn set_active_profile(&self, profile_id: Option<Id>, project_id: Id, origin: Origin) -> Result<(), AppdError> {
        let mut state = self.state();
        let mut project = state.projects.get(&project_id).cloned().ok_or(AppdError::ProjectNotFound(project_id))?;
        if let Some(profile_id) = profile_id
            && project.profile(profile_id).is_none()
        {
            return Err(AppdError::ProfileNotFound(profile_id));
        }
        if project.active_profile_id == profile_id {
            return Ok(());
        }
        project.active_profile_id = profile_id;
        self.commit(&mut state, &project)?;
        broadcast(&mut state, ProjectLibraryEvent::ProjectUpdated { project, origin });
        Ok(())
    }

    // MARK: Private

    /// The layer's new variables from `inputs`: every value, plus the names of
    /// the Secrets among them.
    fn apply(&self, inputs: &[VariableInput]) -> Result<Variables, AppdError> {
        let mut values = BTreeMap::new();
        let mut secret_names = Vec::new();
        for input in inputs {
            if !validate::is_valid_variable_name(&input.name) {
                return Err(AppdError::InvalidEnvironmentVariableName(input.name.clone()));
            }
            if values.contains_key(&input.name) {
                return Err(AppdError::DuplicateVariableName(input.name.clone()));
            }
            let value = match &input.value {
                VariableValue::Plain(value) | VariableValue::Secret(value) => value.clone(),
            };
            if matches!(&input.value, VariableValue::Secret(_)) {
                secret_names.push(input.name.clone());
            }
            values.insert(input.name.clone(), value);
        }
        secret_names.sort();
        Ok(Variables { values, secret_names })
    }

    fn commit(&self, state: &mut State, project: &Project) -> Result<(), AppdError> {
        if let Some(storage) = &self.storage {
            storage.save(project)?;
        }
        state.projects.insert(project.id, project.clone());
        Ok(())
    }
}

fn sorted(projects: &HashMap<Id, Project>) -> Vec<Project> {
    let mut projects: Vec<Project> = projects.values().cloned().collect();
    projects.sort_by(|a, b| (a.sort_order, &a.name).cmp(&(b.sort_order, &b.name)));
    projects
}

fn replace(state: &mut State, projects: Vec<Project>, origin: Origin) {
    let mut removed: HashMap<Id, Project> = std::mem::take(&mut state.projects);
    for project in projects {
        let event = match removed.remove(&project.id) {
            Some(old) if old == project => None,
            Some(_) => Some(ProjectLibraryEvent::ProjectUpdated { project: project.clone(), origin }),
            None => Some(ProjectLibraryEvent::ProjectAdded { project: project.clone(), origin }),
        };
        state.projects.insert(project.id, project);
        if let Some(event) = event {
            broadcast(state, event);
        }
    }
    for id in removed.into_keys() {
        broadcast(state, ProjectLibraryEvent::ProjectRemoved { id, origin });
    }
}

fn broadcast(state: &mut State, event: ProjectLibraryEvent) {
    state.subscribers.retain(|subscriber| subscriber.send(event.clone()).is_ok());
}

fn free_project_key(state: &State, key: &Key) -> Key {
    free_key_among(state.projects.values(), key)
}

/// `key` if none of `projects` uses it, else the first free `key-2`, `key-3`, ….
pub(crate) fn free_key_among<'a>(projects: impl IntoIterator<Item = &'a Project>, key: &Key) -> Key {
    let taken: HashSet<&str> = projects.into_iter().map(|project| project.name.as_str()).collect();
    let base: String = key.as_str().chars().take(Key::MAX_LENGTH - 4).collect();
    let mut candidate = key.as_str().to_string();
    let mut suffix = 2;
    while taken.contains(candidate.as_str()) {
        candidate = format!("{base}-{suffix}");
        suffix += 1;
    }
    // Valid: a valid Key, cut short of the limit, plus `-<digits>`.
    Key::new(candidate).unwrap_or_else(|_| key.clone())
}

fn next_sort_order(state: &State) -> i64 {
    state.projects.values().map(|project| project.sort_order).max().map_or(0, |max| max + 1)
}

fn make_service(new: NewService) -> Result<Service, AppdError> {
    Ok(Service {
        id: Id::new(),
        key: new.key,
        working_directory: validate::working_directory(&new.working_directory)?,
        command_line: validate::command_line(&new.command_line)?,
        environment: BTreeMap::new(),
        secret_names: Vec::new(),
        dependencies: Vec::new(),
        is_excluded_from_start_all: new.is_excluded_from_start_all,
        port: validate::port(new.port)?,
        run_before: validate::optional_text(new.run_before.as_deref()),
        restart_time: validate::restart_time(new.restart_time.as_deref())?,
    })
}

/// Adds `services`, then their Dependencies, so a Service may start after
/// another added with it, whatever their order.
fn append(services: Vec<NewService>, project: &mut Project) -> Result<(), AppdError> {
    let mut dependencies: Vec<(Id, Vec<Key>)> = Vec::new();
    for new in services {
        ensure_service_key_is_free(project, &new.key)?;
        let keys = new.dependency_keys.clone();
        let service = make_service(new)?;
        if !keys.is_empty() {
            dependencies.push((service.id, keys));
        }
        project.services.push(service);
    }
    for (service_id, keys) in dependencies {
        let ids = dependency_ids(&keys, project)?;
        set_dependencies(&ids, service_id, project)?;
    }
    Ok(())
}

fn dependency_ids(keys: &[Key], project: &Project) -> Result<Vec<Id>, AppdError> {
    keys.iter()
        .map(|key| {
            project
                .services
                .iter()
                .find(|service| &service.key == key)
                .map(|service| service.id)
                .ok_or_else(|| AppdError::DependencyNotFound(key.clone()))
        })
        .collect()
}

/// Replaces the Dependencies of `service_id`, rejecting Services of other
/// Projects and cycles. Duplicates are dropped; the order is kept.
fn set_dependencies(dependencies: &[Id], service_id: Id, project: &mut Project) -> Result<(), AppdError> {
    let index = project
        .services
        .iter()
        .position(|service| service.id == service_id)
        .ok_or(AppdError::ServiceNotFound(service_id))?;
    project.services[index].dependencies = Vec::new();
    let mut accepted: Vec<Id> = Vec::new();
    for &dependency in dependencies {
        if accepted.contains(&dependency) {
            continue;
        }
        if project.service(dependency).is_none() {
            return Err(AppdError::ServiceNotFound(dependency));
        }
        if let Some(cycle) = project.dependency_cycle(service_id, dependency) {
            return Err(AppdError::DependencyCycle(cycle));
        }
        accepted.push(dependency);
        project.services[index].dependencies = accepted.clone();
    }
    Ok(())
}

/// The variable layers a Run of the Service reads, later ones winning: the
/// Project's, the Service's, the active Environment Profile's.
fn run_layers(project: &Project, service: &Service) -> Vec<Variables> {
    let mut layers = vec![project.variables.clone(), service.variables()];
    if let Some(profile) = project.active_profile() {
        layers.push(profile.variables.clone());
    }
    layers
}

fn locate_service(state: &State, id: Id) -> Result<(&Project, usize), AppdError> {
    state
        .projects
        .values()
        .find_map(|project| project.services.iter().position(|service| service.id == id).map(|index| (project, index)))
        .ok_or(AppdError::ServiceNotFound(id))
}

fn locate_profile(state: &State, id: Id) -> Result<(&Project, usize), AppdError> {
    state
        .projects
        .values()
        .find_map(|project| project.profiles.iter().position(|profile| profile.id == id).map(|index| (project, index)))
        .ok_or(AppdError::ProfileNotFound(id))
}

fn ensure_project_key_is_free(state: &State, name: &Key) -> Result<(), AppdError> {
    if state.projects.values().any(|project| project.name == *name) {
        return Err(AppdError::DuplicateProjectKey(name.clone()));
    }
    Ok(())
}

fn ensure_service_key_is_free(project: &Project, key: &Key) -> Result<(), AppdError> {
    if project.services.iter().any(|service| service.key == *key) {
        return Err(AppdError::DuplicateServiceKey { key: key.clone(), project_id: project.id });
    }
    Ok(())
}

fn ensure_profile_name_is_free(project: &Project, name: &str) -> Result<(), AppdError> {
    if project.profiles.iter().any(|profile| profile.name == name) {
        return Err(AppdError::DuplicateProfileName(name.to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(pairs: &[(&str, &str)]) -> Vec<VariableInput> {
        pairs.iter().map(|(name, value)| VariableInput::plain(*name, *value)).collect()
    }

    fn temp_folder() -> (tempfile::TempDir, String) {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("work");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.to_string_lossy().into_owned();
        (root, path)
    }

    #[test]
    fn a_run_gets_project_then_service_then_active_profile_variables_with_secrets_resolved() {
        let root = tempfile::tempdir().unwrap();
        let library = ProjectLibrary::open(root.path()).unwrap();
        let project = library.add_project(Key::new("app").unwrap(), vec![], Origin::MainWindow).unwrap();
        let mut project_variables = plain(&[("A", "project"), ("B", "project"), ("C", "project")]);
        project_variables.push(VariableInput::secret("TOKEN", "project-secret"));
        library
            .edit_project(
                project.id,
                ProjectChanges { variables: Some(project_variables), ..Default::default() },
                Origin::MainWindow,
            )
            .unwrap();
        let profile =
            library.add_profile(project.id, "Testing", plain(&[("C", "profile")]), Origin::MainWindow).unwrap();
        let service = library
            .add_service(
                project.id,
                NewService::new(Key::new("web").unwrap(), "true"),
                plain(&[("B", "service"), ("C", "service")]),
                vec![],
                Origin::MainWindow,
            )
            .unwrap();
        let expected = |c: &str| -> BTreeMap<String, String> {
            [("A", "project"), ("B", "service"), ("C", c), ("TOKEN", "project-secret")]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        assert_eq!(library.resolved_variables(service.id), Ok(expected("service")));
        library.set_active_profile(Some(profile.id), project.id, Origin::MainWindow).unwrap();
        assert_eq!(library.resolved_variables(service.id), Ok(expected("profile")));

        let mut bare = library.project(project.id).unwrap();
        bare.variables = Variables { values: BTreeMap::new(), secret_names: vec!["TOKEN".into()] };
        library.replace_projects(vec![bare], Origin::MainWindow);
        assert_eq!(library.resolved_variables(service.id), Err(AppdError::SecretMissing("TOKEN".into())));
    }

    #[test]
    fn adds_a_project_named_by_its_key_and_persists_it() {
        let root = tempfile::tempdir().unwrap();
        let library = ProjectLibrary::open(root.path()).unwrap();
        let project = library.add_project(Key::new("my-saas").unwrap(), vec![], Origin::MainWindow).unwrap();
        assert_eq!(project.name.as_str(), "my-saas");
        assert!(project.services.is_empty());
        let file = root.path().join(format!("projects/{}.json", project.id));
        let json: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        assert_eq!(json["schemaVersion"], 1);
        assert_eq!(json["project"]["name"], "my-saas");
        assert!(json["project"].get("path").is_none());
        assert!(json["project"].get("key").is_none());
    }

    #[test]
    fn adds_edits_and_removes_services() {
        let (root, folder) = temp_folder();
        let library = ProjectLibrary::open(root.path()).unwrap();
        let project = library.add_project(Key::new("app").unwrap(), vec![], Origin::MainWindow).unwrap();
        let mut api = NewService::new(Key::new("api").unwrap(), "  uv run fastapi dev\n");
        api.working_directory = folder.clone();
        let api = library.add_service(project.id, api, vec![], vec![], Origin::MainWindow).unwrap();
        assert_eq!(api.working_directory, folder);
        assert_eq!(api.command_line, "uv run fastapi dev");

        let edited = library
            .edit_service(
                api.id,
                ServiceChanges {
                    key: Some(Key::new("backend").unwrap()),
                    command_line: Some("uv run fastapi dev --port 8001".into()),
                    variables: Some(VariableInput::plain_all([("DEBUG", "1")])),
                    ..Default::default()
                },
                Origin::MainWindow,
            )
            .unwrap();
        assert_eq!(edited.key.as_str(), "backend");
        assert_eq!(edited.environment.get("DEBUG").map(String::as_str), Some("1"));
        assert_eq!(library.project(project.id).unwrap().services, [edited]);

        library.remove_service(api.id, Origin::MainWindow).unwrap();
        assert!(library.project(project.id).unwrap().services.is_empty());
        assert_eq!(library.remove_service(api.id, Origin::MainWindow), Err(AppdError::ServiceNotFound(api.id)));
    }

    #[test]
    fn rejects_relative_working_directories() {
        let root = tempfile::tempdir().unwrap();
        let library = ProjectLibrary::open(root.path()).unwrap();
        let project = library.add_project(Key::new("app").unwrap(), vec![], Origin::MainWindow).unwrap();
        for raw in ["", ".", "web", "../shared"] {
            let mut service = NewService::new(Key::new("web").unwrap(), "pnpm dev");
            service.working_directory = raw.into();
            assert_eq!(
                library.add_service(project.id, service, vec![], vec![], Origin::MainWindow),
                Err(AppdError::InvalidWorkingDirectory(raw.into()))
            );
        }
    }

    #[test]
    fn project_names_are_unique_and_can_be_renamed() {
        let root = tempfile::tempdir().unwrap();
        let library = ProjectLibrary::open(root.path()).unwrap();
        let one = library.add_project(Key::new("one").unwrap(), vec![], Origin::MainWindow).unwrap();
        let two = library.add_project(Key::new("two").unwrap(), vec![], Origin::MainWindow).unwrap();
        assert_eq!(
            library.add_project(Key::new("one").unwrap(), vec![], Origin::MainWindow),
            Err(AppdError::DuplicateProjectKey(Key::new("one").unwrap()))
        );
        let renamed = library
            .edit_project(
                two.id,
                ProjectChanges { key: Some(Key::new("three").unwrap()), ..Default::default() },
                Origin::MainWindow,
            )
            .unwrap();
        assert_eq!(renamed.name.as_str(), "three");
        assert_eq!(library.project(one.id).unwrap().name.as_str(), "one");
    }

    #[test]
    fn service_keys_are_unique_per_project() {
        let root = tempfile::tempdir().unwrap();
        let library = ProjectLibrary::open(root.path()).unwrap();
        let one = library.add_project(Key::new("one").unwrap(), vec![], Origin::MainWindow).unwrap();
        let two = library.add_project(Key::new("two").unwrap(), vec![], Origin::MainWindow).unwrap();
        library
            .add_service(
                one.id,
                NewService::new(Key::new("web").unwrap(), "pnpm dev"),
                vec![],
                vec![],
                Origin::MainWindow,
            )
            .unwrap();
        library
            .add_service(
                two.id,
                NewService::new(Key::new("web").unwrap(), "pnpm dev"),
                vec![],
                vec![],
                Origin::MainWindow,
            )
            .unwrap();
        let api = library
            .add_service(
                one.id,
                NewService::new(Key::new("api").unwrap(), "make api"),
                vec![],
                vec![],
                Origin::MainWindow,
            )
            .unwrap();
        let duplicate = Err(AppdError::DuplicateServiceKey { key: Key::new("web").unwrap(), project_id: one.id });
        assert_eq!(
            library.add_service(
                one.id,
                NewService::new(Key::new("web").unwrap(), "x"),
                vec![],
                vec![],
                Origin::MainWindow
            ),
            duplicate
        );
        let duplicate = Err(AppdError::DuplicateServiceKey { key: Key::new("web").unwrap(), project_id: one.id });
        assert_eq!(
            library.edit_service(
                api.id,
                ServiceChanges { key: Some(Key::new("web").unwrap()), ..Default::default() },
                Origin::MainWindow
            ),
            duplicate
        );
    }

    #[test]
    fn free_project_names_count_up() {
        let root = tempfile::tempdir().unwrap();
        let library = ProjectLibrary::open(root.path()).unwrap();
        library.add_project(Key::new("app").unwrap(), vec![], Origin::MainWindow).unwrap();
        library.add_project(Key::new("app-2").unwrap(), vec![], Origin::MainWindow).unwrap();
        assert_eq!(library.free_project_key(&Key::new("app").unwrap()).as_str(), "app-3");
    }

    #[test]
    fn saves_and_reloads_projects_with_services_and_profiles() {
        let (root, folder) = temp_folder();
        let library = ProjectLibrary::open(root.path()).unwrap();
        let project = library.add_project(Key::new("app").unwrap(), vec![], Origin::MainWindow).unwrap();
        let mut service = NewService::new(Key::new("web").unwrap(), "pnpm dev");
        service.working_directory = folder.clone();
        service.port = Some(3000);
        library.add_service(project.id, service, plain(&[("MODE", "dev")]), vec![], Origin::MainWindow).unwrap();
        library.add_profile(project.id, "Testing", plain(&[("TZ", "UTC")]), Origin::MainWindow).unwrap();
        let reloaded = ProjectLibrary::open(root.path()).unwrap();
        assert_eq!(reloaded.projects(), library.projects());
    }
}
