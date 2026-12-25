use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::model::VariableValue;
use crate::storage::{ConfigStorage, UnreadableConfigFile};
use crate::{
    App, AppdError, EnvironmentProfile, ExecutionTarget, Id, Key, NewApp, Origin, VariableInput, Variables, validate,
};

/// A change to the configuration, tagged with the Origin that caused it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub enum AppLibraryEvent {
    AppAdded {
        app: App,
        origin: Origin,
    },
    /// The App itself or one of its fields was edited.
    AppUpdated {
        app: App,
        origin: Origin,
    },
    AppRemoved {
        id: Id,
        origin: Origin,
    },
    /// The environment, Profiles or active Profile changed.
    EnvironmentUpdated {
        variables: Variables,
        profiles: Vec<EnvironmentProfile>,
        #[serde(rename = "activeProfileID", skip_serializing_if = "Option::is_none")]
        active_profile_id: Option<Id>,
        origin: Origin,
    },
}

/// Everything the library holds at one moment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct LibrarySnapshot {
    pub apps: Vec<App>,
    #[serde(default)]
    pub variables: Variables,
    #[serde(default)]
    pub profiles: Vec<EnvironmentProfile>,
    #[serde(rename = "activeProfileID", default, skip_serializing_if = "Option::is_none")]
    pub active_profile_id: Option<Id>,
}

/// The fields of an App to change; `None` leaves a field as it is. For
/// `port`, `run_before` and `restart_time`, `Some(None)` removes the value.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppChanges {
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

/// Owns every App and the shared environment: validates changes, persists
/// them, and broadcasts them as [`AppLibraryEvent`]s.
///
/// A change is persisted before it becomes visible; if writing fails, the
/// library is left unchanged and the error is returned. Changes are applied
/// one at a time, in call order.
///
/// Secret values are kept with the other variables; only their names tell
/// the app to mask them.
pub struct AppLibrary {
    /// `None` for a mirror: its Apps are kept elsewhere.
    storage: Option<ConfigStorage>,
    state: Mutex<State>,
    unreadable_files: Vec<UnreadableConfigFile>,
}

struct State {
    apps: HashMap<Id, App>,
    variables: Variables,
    profiles: Vec<EnvironmentProfile>,
    active_profile_id: Option<Id>,
    subscribers: Vec<mpsc::UnboundedSender<AppLibraryEvent>>,
}

impl AppLibrary {
    /// Loads the configuration from `storage_root/config.json`, migrating
    /// earlier storage on first launch.
    pub fn open(storage_root: &Path) -> Result<AppLibrary, AppdError> {
        let storage = ConfigStorage::new(storage_root);
        let loaded = storage.load_all()?;
        Ok(AppLibrary {
            storage: Some(storage),
            state: Mutex::new(State {
                apps: loaded.apps.into_iter().map(|app| (app.id, app)).collect(),
                variables: loaded.variables,
                profiles: loaded.profiles,
                active_profile_id: loaded.active_profile_id,
                subscribers: Vec::new(),
            }),
            unreadable_files: loaded.unreadable,
        })
    }

    /// A library that stores nothing and holds the Apps another appd gives it
    /// with `replace_library`.
    pub fn mirror() -> AppLibrary {
        AppLibrary {
            storage: None,
            state: Mutex::new(State {
                apps: HashMap::new(),
                variables: Variables::default(),
                profiles: Vec::new(),
                active_profile_id: None,
                subscribers: Vec::new(),
            }),
            unreadable_files: Vec::new(),
        }
    }

    /// Replaces the library with another client's snapshot, announcing each
    /// App and environment change.
    pub fn replace_library(&self, snapshot: LibrarySnapshot, origin: Origin) {
        let mut state = self.state();
        replace(&mut state, snapshot, origin);
    }

    /// Reads `config.json` again after another client changed it.
    pub fn reload(&self, origin: Origin) -> Result<(), AppdError> {
        let Some(storage) = &self.storage else { return Ok(()) };
        let mut state = self.state();
        let loaded = storage.load_all()?;
        let snapshot = LibrarySnapshot {
            apps: sorted(&loaded.apps),
            variables: loaded.variables,
            profiles: loaded.profiles,
            active_profile_id: loaded.active_profile_id,
        };
        replace(&mut state, snapshot, origin);
        Ok(())
    }

    pub fn unreadable_files(&self) -> &[UnreadableConfigFile] {
        &self.unreadable_files
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    // MARK: Reading

    /// All Apps, in order.
    pub fn apps(&self) -> Vec<App> {
        sorted(&self.state().apps.values().cloned().collect::<Vec<_>>())
    }

    pub fn app(&self, id: Id) -> Result<App, AppdError> {
        self.state().apps.get(&id).cloned().ok_or(AppdError::AppNotFound(id))
    }

    pub fn variables(&self) -> Variables {
        self.state().variables.clone()
    }

    pub fn profiles(&self) -> Vec<EnvironmentProfile> {
        self.state().profiles.clone()
    }

    pub fn active_profile(&self) -> Option<EnvironmentProfile> {
        let state = self.state();
        state.active_profile_id.and_then(|id| state.profiles.iter().find(|profile| profile.id == id).cloned())
    }

    /// The snapshot every client starts from.
    pub fn snapshot(&self) -> LibrarySnapshot {
        let state = self.state();
        LibrarySnapshot {
            apps: sorted(&state.apps.values().cloned().collect::<Vec<_>>()),
            variables: state.variables.clone(),
            profiles: state.profiles.clone(),
            active_profile_id: state.active_profile_id,
        }
    }

    /// The variables of a Run of the App: the global environment, the App's,
    /// then the active Environment Profile's, each overriding the one before.
    pub(crate) fn resolved_variables(&self, app_id: Id) -> Result<BTreeMap<String, String>, AppdError> {
        let state = self.state();
        let app = state.apps.get(&app_id).ok_or(AppdError::AppNotFound(app_id))?;
        let mut layers = vec![state.variables.clone(), app.variables()];
        if let Some(profile) = state.active_profile_id.and_then(|id| state.profiles.iter().find(|p| p.id == id)) {
            layers.push(profile.variables.clone());
        }
        let mut resolved = BTreeMap::new();
        for variables in layers {
            for name in variables.secret_names {
                if !variables.values.contains_key(&name) {
                    return Err(AppdError::SecretMissing(name));
                }
            }
            resolved.extend(variables.values);
        }
        Ok(resolved)
    }

    /// The snapshot plus a stream of every change after it.
    pub fn subscribe(&self) -> (LibrarySnapshot, mpsc::UnboundedReceiver<AppLibraryEvent>) {
        let mut state = self.state();
        let (sender, receiver) = mpsc::unbounded_channel();
        state.subscribers.push(sender);
        let snapshot = LibrarySnapshot {
            apps: sorted(&state.apps.values().cloned().collect::<Vec<_>>()),
            variables: state.variables.clone(),
            profiles: state.profiles.clone(),
            active_profile_id: state.active_profile_id,
        };
        (snapshot, receiver)
    }

    pub fn events(&self) -> mpsc::UnboundedReceiver<AppLibraryEvent> {
        self.subscribe().1
    }

    /// Apps that depend on `app_id`, and the dependency graph helpers.
    pub fn dependents(&self, app_id: Id) -> Vec<App> {
        let state = self.state();
        let apps: Vec<App> = state.apps.values().cloned().collect();
        crate::dependencies::dependents(&apps, app_id).into_iter().cloned().collect()
    }

    /// The cycle making `app_id` depend on `dependency_id` would close, if any.
    pub fn dependency_cycle(&self, app_id: Id, dependency_id: Id) -> Option<Vec<Key>> {
        let state = self.state();
        let apps: Vec<App> = state.apps.values().cloned().collect();
        crate::dependencies::dependency_cycle(&apps, app_id, dependency_id)
    }

    pub fn dependency_order(&self, app_ids: &[Id]) -> Vec<Id> {
        let state = self.state();
        let apps: Vec<App> = state.apps.values().cloned().collect();
        crate::dependencies::dependency_order(&apps, app_ids)
    }

    pub fn with_dependencies(&self, app_ids: &[Id]) -> HashSet<Id> {
        let state = self.state();
        let apps: Vec<App> = state.apps.values().cloned().collect();
        crate::dependencies::with_dependencies(&apps, app_ids)
    }

    pub fn free_app_key(&self, key: &Key) -> Key {
        let state = self.state();
        free_key_among(state.apps.values(), key)
    }

    // MARK: Apps

    /// Adds one App on this machine with its variables and Dependencies in one save.
    pub fn add_app(
        &self,
        new: NewApp,
        variables: Vec<VariableInput>,
        dependencies: Vec<Id>,
        origin: Origin,
    ) -> Result<App, AppdError> {
        self.add_app_on(ExecutionTarget::ThisMachine, new, variables, dependencies, origin)
    }

    /// Adds one App on `target` with its variables and Dependencies in one save.
    pub fn add_app_on(
        &self,
        target: ExecutionTarget,
        new: NewApp,
        variables: Vec<VariableInput>,
        dependencies: Vec<Id>,
        origin: Origin,
    ) -> Result<App, AppdError> {
        let mut state = self.state();
        ensure_app_key_is_free(&state, &new.key)?;
        let target = validate::execution_target(target)?;
        let dependency_keys = new.dependency_keys.clone();
        let mut app = make_app(new, next_sort_order(&state))?;
        app.execution_target = target;
        app.set_variables(self.apply(&variables)?);
        let mut candidate: Vec<App> = state.apps.values().cloned().collect();
        candidate.push(app.clone());
        let app_id = app.id;
        let mut dependencies = dependencies;
        dependencies.extend(dependency_ids(&dependency_keys, &candidate)?);
        set_dependencies(&mut candidate, app_id, &dependencies)?;
        let app = candidate.iter().find(|app| app.id == app_id).cloned().expect("just added");
        self.save_apps(&state, &candidate)?;
        state.apps.insert(app.id, app.clone());
        broadcast(&mut state, AppLibraryEvent::AppAdded { app: app.clone(), origin });
        Ok(app)
    }

    /// Adds several Apps in one save (e.g. reviewed Suggestions): either all
    /// of them are added or none.
    pub fn add_apps(&self, new_apps: Vec<NewApp>, origin: Origin) -> Result<Vec<App>, AppdError> {
        let mut state = self.state();
        let mut candidate: Vec<App> = state.apps.values().cloned().collect();
        let mut dependencies: Vec<(Id, Vec<Key>)> = Vec::new();
        let mut added_ids: Vec<Id> = Vec::new();
        let first_order = next_sort_order(&state);
        for (index, new) in new_apps.into_iter().enumerate() {
            if candidate.iter().any(|app| app.key == new.key) {
                return Err(AppdError::DuplicateAppKey { key: new.key });
            }
            let dependency_keys = new.dependency_keys.clone();
            let app = make_app(new, first_order + index as i64)?;
            added_ids.push(app.id);
            candidate.push(app);
            dependencies.push((added_ids[added_ids.len() - 1], dependency_keys));
        }
        for (id, keys) in dependencies {
            let deps = dependency_ids(&keys, &candidate)?;
            set_dependencies(&mut candidate, id, &deps)?;
        }
        if added_ids.is_empty() {
            return Ok(Vec::new());
        }
        let added_with_deps: Vec<App> = added_ids
            .iter()
            .map(|id| candidate.iter().find(|candidate| candidate.id == *id).cloned().expect("present"))
            .collect();
        self.save_apps(&state, &candidate)?;
        for app in &added_with_deps {
            state.apps.insert(app.id, app.clone());
        }
        for app in &added_with_deps {
            broadcast(&mut state, AppLibraryEvent::AppAdded { app: app.clone(), origin });
        }
        Ok(added_with_deps)
    }

    pub fn edit_app(&self, id: Id, changes: AppChanges, origin: Origin) -> Result<App, AppdError> {
        let mut state = self.state();
        let mut app = state.apps.get(&id).cloned().ok_or(AppdError::AppNotFound(id))?;
        if let Some(key) = changes.key
            && key != app.key
        {
            ensure_app_key_is_free(&state, &key)?;
            app.key = key;
        }
        if let Some(working_directory) = changes.working_directory {
            app.working_directory = validate::working_directory(&working_directory)?;
        }
        if let Some(command_line) = changes.command_line {
            app.command_line = validate::command_line(&command_line)?;
        }
        if let Some(variables) = changes.variables {
            app.set_variables(self.apply(&variables)?);
        }
        if let Some(is_excluded) = changes.is_excluded_from_start_all {
            app.is_excluded_from_start_all = is_excluded;
        }
        if let Some(port) = changes.port {
            app.port = validate::port(port)?;
        }
        if let Some(run_before) = changes.run_before {
            app.run_before = validate::optional_text(run_before.as_deref());
        }
        if let Some(restart_time) = changes.restart_time {
            app.restart_time = validate::restart_time(restart_time.as_deref())?;
        }
        let mut candidate: Vec<App> = state.apps.values().filter(|candidate| candidate.id != id).cloned().collect();
        candidate.push(app.clone());
        if let Some(dependencies) = changes.dependencies {
            set_dependencies(&mut candidate, id, &dependencies)?;
        }
        let app = candidate.iter().find(|candidate| candidate.id == id).cloned().expect("present");
        self.save_apps(&state, &candidate)?;
        state.apps.insert(app.id, app.clone());
        broadcast(&mut state, AppLibraryEvent::AppUpdated { app: app.clone(), origin });
        Ok(app)
    }

    /// Removes the App and removes it from every other App's Dependencies.
    pub fn remove_app(&self, id: Id, origin: Origin) -> Result<(), AppdError> {
        let mut state = self.state();
        if !state.apps.contains_key(&id) {
            return Err(AppdError::AppNotFound(id));
        }
        let mut candidate: Vec<App> = state.apps.values().filter(|app| app.id != id).cloned().collect();
        let mut updated = Vec::new();
        for app in &mut candidate {
            let before = app.dependencies.len();
            app.dependencies.retain(|dependency| *dependency != id);
            if app.dependencies.len() != before {
                updated.push(app.clone());
            }
        }
        self.save_apps(&state, &candidate)?;
        state.apps.remove(&id);
        broadcast(&mut state, AppLibraryEvent::AppRemoved { id, origin });
        for app in updated {
            state.apps.insert(app.id, app.clone());
            broadcast(&mut state, AppLibraryEvent::AppUpdated { app, origin });
        }
        Ok(())
    }

    // MARK: Environment Profiles and variables

    /// Replaces the global environment variables.
    pub fn edit_variables(&self, variables: Vec<VariableInput>, origin: Origin) -> Result<Variables, AppdError> {
        let mut state = self.state();
        let next = self.apply(&variables)?;
        let apps: Vec<App> = state.apps.values().cloned().collect();
        self.save_environment(&state, &apps, &next, &state.profiles, state.active_profile_id)?;
        state.variables = next.clone();
        broadcast_environment(&mut state, origin);
        Ok(next)
    }

    pub fn add_profile(
        &self,
        name: &str,
        variables: Vec<VariableInput>,
        origin: Origin,
    ) -> Result<EnvironmentProfile, AppdError> {
        let mut state = self.state();
        let name = validate::name(name)?;
        ensure_profile_name_is_free(&state, &name)?;
        let id = Id::new();
        let profile = EnvironmentProfile::new(id, name, self.apply(&variables)?);
        let mut profiles = state.profiles.clone();
        profiles.push(profile.clone());
        let apps: Vec<App> = state.apps.values().cloned().collect();
        self.save_environment(&state, &apps, &state.variables, &profiles, state.active_profile_id)?;
        state.profiles = profiles;
        broadcast_environment(&mut state, origin);
        Ok(profile)
    }

    pub fn edit_profile(
        &self,
        id: Id,
        changes: ProfileChanges,
        origin: Origin,
    ) -> Result<EnvironmentProfile, AppdError> {
        let mut state = self.state();
        let index = state.profiles.iter().position(|profile| profile.id == id).ok_or(AppdError::ProfileNotFound(id))?;
        let mut profile = state.profiles[index].clone();
        if let Some(name) = changes.name {
            let name = validate::name(&name)?;
            if name != profile.name && state.profiles.iter().any(|other| other.name == name) {
                return Err(AppdError::DuplicateProfileName(name));
            }
            profile.name = name;
        }
        if let Some(variables) = changes.variables {
            profile.variables = self.apply(&variables)?;
        }
        let mut profiles = state.profiles.clone();
        profiles[index] = profile.clone();
        let apps: Vec<App> = state.apps.values().cloned().collect();
        self.save_environment(&state, &apps, &state.variables, &profiles, state.active_profile_id)?;
        state.profiles = profiles;
        broadcast_environment(&mut state, origin);
        Ok(profile)
    }

    /// Removes the Profile; if it was active, none is active.
    pub fn remove_profile(&self, id: Id, origin: Origin) -> Result<(), AppdError> {
        let mut state = self.state();
        if !state.profiles.iter().any(|profile| profile.id == id) {
            return Err(AppdError::ProfileNotFound(id));
        }
        let profiles: Vec<EnvironmentProfile> =
            state.profiles.iter().filter(|profile| profile.id != id).cloned().collect();
        let active = state.active_profile_id.filter(|active| *active != id);
        let apps: Vec<App> = state.apps.values().cloned().collect();
        self.save_environment(&state, &apps, &state.variables, &profiles, active)?;
        state.profiles = profiles;
        state.active_profile_id = active;
        broadcast_environment(&mut state, origin);
        Ok(())
    }

    /// Makes `profile_id` the active Profile, or none with `None`.
    pub fn set_active_profile(&self, profile_id: Option<Id>, origin: Origin) -> Result<(), AppdError> {
        let mut state = self.state();
        if let Some(profile_id) = profile_id
            && !state.profiles.iter().any(|profile| profile.id == profile_id)
        {
            return Err(AppdError::ProfileNotFound(profile_id));
        }
        if state.active_profile_id == profile_id {
            return Ok(());
        }
        let apps: Vec<App> = state.apps.values().cloned().collect();
        self.save_environment(&state, &apps, &state.variables, &state.profiles, profile_id)?;
        state.active_profile_id = profile_id;
        broadcast_environment(&mut state, origin);
        Ok(())
    }

    // MARK: Private

    /// The layer's new variables from `inputs`: every value, plus the names of
    /// the Secrets among them.
    fn apply(&self, inputs: &[VariableInput]) -> Result<Variables, AppdError> {
        validate_variables(inputs)
    }

    fn save_apps(&self, state: &State, apps: &[App]) -> Result<(), AppdError> {
        let Some(storage) = &self.storage else { return Ok(()) };
        let apps = sorted(apps);
        storage.save(&apps, &state.variables, &state.profiles, state.active_profile_id)
    }

    fn save_environment(
        &self,
        _state: &State,
        apps: &[App],
        variables: &Variables,
        profiles: &[EnvironmentProfile],
        active_profile_id: Option<Id>,
    ) -> Result<(), AppdError> {
        let Some(storage) = &self.storage else { return Ok(()) };
        let mut apps = apps.to_vec();
        apps.sort_by(|a, b| (a.sort_order, &a.key).cmp(&(b.sort_order, &b.key)));
        storage.save(&apps, variables, profiles, active_profile_id)
    }
}

fn validate_variables(inputs: &[VariableInput]) -> Result<Variables, AppdError> {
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

fn sorted(apps: &[App]) -> Vec<App> {
    let mut apps = apps.to_vec();
    apps.sort_by(|a, b| (a.sort_order, &a.key).cmp(&(b.sort_order, &b.key)));
    apps
}

fn replace(state: &mut State, snapshot: LibrarySnapshot, origin: Origin) {
    let mut removed: HashMap<Id, App> = std::mem::take(&mut state.apps);
    for app in snapshot.apps {
        let event = match removed.remove(&app.id) {
            Some(old) if old == app => None,
            Some(_) => Some(AppLibraryEvent::AppUpdated { app: app.clone(), origin }),
            None => Some(AppLibraryEvent::AppAdded { app: app.clone(), origin }),
        };
        state.apps.insert(app.id, app);
        if let Some(event) = event {
            broadcast(state, event);
        }
    }
    for id in removed.into_keys() {
        broadcast(state, AppLibraryEvent::AppRemoved { id, origin });
    }
    let environment_changed = state.variables != snapshot.variables
        || state.profiles != snapshot.profiles
        || state.active_profile_id != snapshot.active_profile_id;
    state.variables = snapshot.variables;
    state.profiles = snapshot.profiles;
    state.active_profile_id = snapshot.active_profile_id;
    if environment_changed {
        broadcast_environment(state, origin);
    }
}

fn broadcast_environment(state: &mut State, origin: Origin) {
    broadcast(
        state,
        AppLibraryEvent::EnvironmentUpdated {
            variables: state.variables.clone(),
            profiles: state.profiles.clone(),
            active_profile_id: state.active_profile_id,
            origin,
        },
    );
}

fn broadcast(state: &mut State, event: AppLibraryEvent) {
    state.subscribers.retain(|subscriber| subscriber.send(event.clone()).is_ok());
}

/// `key` if none of `apps` uses it, else the first free `key-2`, `key-3`, ….
pub(crate) fn free_key_among<'a>(apps: impl IntoIterator<Item = &'a App>, key: &Key) -> Key {
    let taken: HashSet<&str> = apps.into_iter().map(|app| app.key.as_str()).collect();
    let base: String = key.as_str().chars().take(Key::MAX_LENGTH - 4).collect();
    let base = base.trim_end_matches('-');
    let mut candidate = key.as_str().to_string();
    let mut suffix = 2;
    while taken.contains(candidate.as_str()) {
        candidate = format!("{base}-{suffix}");
        suffix += 1;
    }
    Key::new(candidate).unwrap_or_else(|_| key.clone())
}

fn next_sort_order(state: &State) -> i64 {
    state.apps.values().map(|app| app.sort_order).max().map_or(0, |max| max + 1)
}

fn make_app(new: NewApp, sort_order: i64) -> Result<App, AppdError> {
    Ok(App {
        id: Id::new(),
        key: new.key,
        execution_target: Default::default(),
        sort_order,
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

fn dependency_ids(keys: &[Key], apps: &[App]) -> Result<Vec<Id>, AppdError> {
    keys.iter()
        .map(|key| {
            apps.iter()
                .find(|app| &app.key == key)
                .map(|app| app.id)
                .ok_or_else(|| AppdError::DependencyNotFound(key.clone()))
        })
        .collect()
}

/// Replaces the Dependencies of `app_id`, rejecting Apps that don't exist,
/// Apps of another target or cycles. Duplicates are dropped; order is kept.
fn set_dependencies(apps: &mut [App], app_id: Id, dependencies: &[Id]) -> Result<(), AppdError> {
    let index = apps.iter().position(|app| app.id == app_id).ok_or(AppdError::AppNotFound(app_id))?;
    apps[index].dependencies = Vec::new();
    let mut accepted: Vec<Id> = Vec::new();
    for &dependency in dependencies {
        if accepted.contains(&dependency) {
            continue;
        }
        if !apps.iter().any(|app| app.id == dependency) {
            return Err(AppdError::AppNotFound(dependency));
        }
        if let Some(cycle) = crate::dependencies::dependency_cycle(apps, app_id, dependency) {
            return Err(AppdError::DependencyCycle(cycle));
        }
        accepted.push(dependency);
        apps[index].dependencies = accepted.clone();
    }
    Ok(())
}

fn ensure_app_key_is_free(state: &State, key: &Key) -> Result<(), AppdError> {
    if state.apps.values().any(|app| app.key == *key) {
        return Err(AppdError::DuplicateAppKey { key: key.clone() });
    }
    Ok(())
}

fn ensure_profile_name_is_free(state: &State, name: &str) -> Result<(), AppdError> {
    if state.profiles.iter().any(|profile| profile.name == name) {
        return Err(AppdError::DuplicateProfileName(name.to_string()));
    }
    Ok(())
}
