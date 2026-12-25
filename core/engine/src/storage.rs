//! Reads and writes the one `config.json` in the storage root, which holds
//! every App, the shared environment and the app settings. Earlier versions
//! kept one `<root>/projects/<PROJECT-ID>.json` per Project or a separate
//! schema-2 `config.json`; those are read once and migrated into the current
//! `config.json` by the first launch after updating.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{App, AppdError, Environment, EnvironmentProfile, Id, Key};

pub(crate) const SCHEMA_VERSION: i64 = 3;
const CONFIG_NAME: &str = "config.json";
const LOCK_NAME: &str = "config.lock";

/// A configuration file that couldn't be loaded at launch, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct UnreadableConfigFile {
    pub path: String,
    /// Where the file was moved aside to; `None` if it was left in place
    /// (written by a newer version) or couldn't be moved.
    pub moved_to: Option<String>,
    pub error: AppdError,
}

impl UnreadableConfigFile {
    /// One line for the launch report: the file's name, why, and where it is now.
    pub fn description(&self) -> String {
        let name = |path: &str| {
            Path::new(path).file_name().map_or(path.to_string(), |name| name.to_string_lossy().into_owned())
        };
        let reason = match &self.error {
            AppdError::PersistenceFailed { reason, .. } => reason.clone(),
            AppdError::UnsupportedSchemaVersion { version, .. } => {
                format!("It was saved by a newer version of appd (schema {version}).")
            }
            error => error.message(),
        };
        let outcome = match &self.moved_to {
            Some(moved_to) => format!("Kept as {}.", name(moved_to)),
            None => "Left in place for that version.".into(),
        };
        format!("{}: {reason} {outcome}", name(&self.path))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConfigFile {
    pub schema_version: i64,
    #[serde(default)]
    pub apps: Vec<App>,
    #[serde(default)]
    pub environment: Environment,
    #[serde(default)]
    pub profiles: Vec<EnvironmentProfile>,
    #[serde(rename = "activeProfileID", default, skip_serializing_if = "Option::is_none")]
    pub active_profile_id: Option<Id>,
    /// The desktop app's settings and one-time app state, kept verbatim by
    /// the core. Absent until the desktop app writes it, so its own migration
    /// from `settings.json` can still take place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Value>,
}

impl ConfigFile {
    fn new() -> ConfigFile {
        ConfigFile { schema_version: SCHEMA_VERSION, ..ConfigFile::default() }
    }
}

pub(crate) struct LoadedConfig {
    pub apps: Vec<App>,
    pub environment: Environment,
    pub profiles: Vec<EnvironmentProfile>,
    pub active_profile_id: Option<Id>,
    pub unreadable: Vec<UnreadableConfigFile>,
}

pub(crate) struct ConfigStorage {
    root: PathBuf,
}

impl ConfigStorage {
    pub(crate) fn new(root: &Path) -> ConfigStorage {
        ConfigStorage { root: root.to_path_buf() }
    }

    pub(crate) fn path(&self) -> PathBuf {
        self.root.join(CONFIG_NAME)
    }

    /// Every stored App, from `config.json` or migrated from earlier versions.
    pub(crate) fn load_all(&self) -> Result<LoadedConfig, AppdError> {
        let path = self.path();
        if path.exists() {
            return self.load_config(&path);
        }
        self.migrate_legacy()
    }

    fn load_config(&self, path: &Path) -> Result<LoadedConfig, AppdError> {
        let failure = |reason: String| AppdError::PersistenceFailed { path: display(path), reason };
        let data = fs::read(path).map_err(|error| failure(error.to_string()))?;
        let damaged = |reason: String| LoadedConfig {
            apps: Vec::new(),
            environment: Environment::default(),
            profiles: Vec::new(),
            active_profile_id: None,
            unreadable: vec![UnreadableConfigFile {
                path: display(path),
                moved_to: move_aside(path),
                error: AppdError::PersistenceFailed { path: display(path), reason },
            }],
        };
        let version: Version = match decode(&data) {
            Ok(version) => version,
            Err(reason) => return Ok(damaged(reason)),
        };
        let file = match version.schema_version {
            SCHEMA_VERSION => match decode::<ConfigFile>(&data) {
                Ok(file) => file,
                Err(reason) => return Ok(damaged(reason)),
            },
            2 => {
                let legacy: LegacyConfig = match decode(&data) {
                    Ok(legacy) => legacy,
                    Err(reason) => return Ok(damaged(reason)),
                };
                let file = legacy.into_config();
                // Schema 2 files are rewritten once, in the current shape.
                self.write(&file)?;
                file
            }
            version => {
                return Err(AppdError::UnsupportedSchemaVersion { version, path: display(path) });
            }
        };
        let mut apps = file.apps;
        apps.sort_by(|a, b| (a.sort_order, &a.key).cmp(&(b.sort_order, &b.key)));
        Ok(LoadedConfig {
            apps,
            environment: file.environment,
            profiles: file.profiles,
            active_profile_id: file.active_profile_id,
            unreadable: Vec::new(),
        })
    }

    /// Reads the earlier one-file-per-Project storage, flattens its Projects
    /// into Apps and writes the result to `config.json`. The old files are
    /// left in place untouched.
    fn migrate_legacy(&self) -> Result<LoadedConfig, AppdError> {
        let projects_directory = self.root.join("projects");
        if !projects_directory.is_dir() {
            return Ok(LoadedConfig {
                apps: Vec::new(),
                environment: Environment::default(),
                profiles: Vec::new(),
                active_profile_id: None,
                unreadable: Vec::new(),
            });
        }
        let entries = fs::read_dir(&projects_directory).map_err(|error| AppdError::PersistenceFailed {
            path: display(&projects_directory),
            reason: error.to_string(),
        })?;
        let mut names: Vec<String> = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| AppdError::PersistenceFailed {
                path: display(&projects_directory),
                reason: error.to_string(),
            })?;
            if let Ok(name) = entry.file_name().into_string()
                && name.ends_with(".json")
            {
                names.push(name);
            }
        }
        names.sort();
        let mut projects: Vec<LegacyProject> = Vec::new();
        let mut unreadable: Vec<UnreadableConfigFile> = Vec::new();
        for name in names {
            let path = projects_directory.join(&name);
            match load_legacy(&path) {
                Ok(project) => projects.push(project),
                Err(error @ AppdError::UnsupportedSchemaVersion { .. }) => {
                    unreadable.push(UnreadableConfigFile { path: display(&path), moved_to: None, error });
                }
                Err(error) => {
                    unreadable.push(UnreadableConfigFile { path: display(&path), moved_to: move_aside(&path), error });
                }
            }
        }
        projects.sort_by_cached_key(|project| (project.sort_order, project.display_name()));
        let file = flatten_legacy(projects);
        if !file.apps.is_empty() || !file.profiles.is_empty() || !file.environment.is_empty() {
            self.write(&file)?;
        }
        Ok(LoadedConfig {
            apps: file.apps,
            environment: file.environment,
            profiles: file.profiles,
            active_profile_id: file.active_profile_id,
            unreadable,
        })
    }

    /// Replaces the core-owned fields of `config.json`, keeping the desktop
    /// app's `settings` field as it is on disk now.
    pub(crate) fn save(
        &self,
        apps: &[App],
        environment: &Environment,
        profiles: &[EnvironmentProfile],
        active_profile_id: Option<Id>,
    ) -> Result<(), AppdError> {
        self.with_lock(|| {
            let path = self.path();
            let settings = read_value(&path).and_then(|value| value.get("settings").cloned());
            let file = ConfigFile {
                schema_version: SCHEMA_VERSION,
                apps: apps.to_vec(),
                environment: environment.clone(),
                profiles: profiles.to_vec(),
                active_profile_id,
                settings,
            };
            self.write(&file)
        })
    }

    fn write(&self, file: &ConfigFile) -> Result<(), AppdError> {
        let path = self.path();
        let failure =
            |error: io::Error| AppdError::PersistenceFailed { path: display(&path), reason: error.to_string() };
        fs::create_dir_all(&self.root).map_err(failure)?;
        // `Value` objects keep their keys sorted, so the file is deterministic.
        let value = serde_json::to_value(file).expect("the config always encodes");
        let mut data = serde_json::to_vec_pretty(&value).expect("a Value always encodes");
        data.push(b'\n');
        let temporary = self.root.join(format!(".{CONFIG_NAME}.tmp-{}", Id::new()));
        let result = (|| {
            let mut handle = fs::File::create(&temporary)?;
            handle.write_all(&data)?;
            handle.sync_all()?;
            fs::rename(&temporary, &path)
        })();
        if let Err(error) = result {
            let _ = fs::remove_file(&temporary);
            return Err(failure(error));
        }
        Ok(())
    }

    fn with_lock<T>(&self, body: impl FnOnce() -> Result<T, AppdError>) -> Result<T, AppdError> {
        let path = self.root.join(LOCK_NAME);
        let failure =
            |error: io::Error| AppdError::PersistenceFailed { path: display(&path), reason: error.to_string() };
        fs::create_dir_all(&self.root).map_err(failure)?;
        let file = fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).map_err(failure)?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match file.try_lock() {
                Ok(()) => return body(),
                Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(std::fs::TryLockError::WouldBlock) => {
                    return Err(failure(io::Error::new(io::ErrorKind::TimedOut, "timed out waiting for the lock")));
                }
                Err(std::fs::TryLockError::Error(error)) => return Err(failure(error)),
            }
        }
    }
}

/// Where the storage root's one configuration file lives.
pub fn config_path(root: &Path) -> PathBuf {
    root.join(CONFIG_NAME)
}

/// The whole `config.json` as text, for Export Configuration.
pub fn export_config_text(root: &Path) -> Result<String, AppdError> {
    let path = config_path(root);
    if path.exists() {
        let text = fs::read_to_string(&path)
            .map_err(|error| AppdError::PersistenceFailed { path: display(&path), reason: error.to_string() })?;
        if decode::<Version>(text.as_bytes()).is_ok_and(|version| version.schema_version == 2) {
            let legacy: LegacyConfig = decode(text.as_bytes())
                .map_err(|reason| AppdError::PersistenceFailed { path: display(&path), reason })?;
            return Ok(canonical(&legacy.into_config()));
        }
        return Ok(text);
    }
    Ok(canonical(&ConfigFile::new()))
}

fn canonical(file: &ConfigFile) -> String {
    let value = serde_json::to_value(file).expect("the config always encodes");
    format!("{}\n", serde_json::to_string_pretty(&value).expect("a Value always encodes"))
}

/// Validates a `config.json` and replaces the storage root's configuration
/// with it, for Import Configuration.
pub fn import_config_text(root: &Path, text: &str) -> Result<(), AppdError> {
    let storage = ConfigStorage::new(root);
    let file = parse_config(text, &storage.path())?;
    storage.with_lock(|| storage.write(&file))
}

fn parse_config(text: &str, path: &Path) -> Result<ConfigFile, AppdError> {
    let failure = |reason: String| AppdError::PersistenceFailed { path: display(path), reason };
    let data = text.as_bytes();
    let version: Version = decode(data).map_err(&failure)?;
    let file = match version.schema_version {
        SCHEMA_VERSION => decode::<ConfigFile>(data).map_err(failure)?,
        2 => {
            let legacy: LegacyConfig = decode(data).map_err(failure)?;
            legacy.into_config()
        }
        version => {
            return Err(AppdError::UnsupportedSchemaVersion { version, path: display(path) });
        }
    };
    let mut keys: HashSet<&str> = HashSet::new();
    let mut ids: HashSet<Id> = HashSet::new();
    for app in &file.apps {
        if !keys.insert(app.key.as_str()) {
            return Err(failure(format!("Another app already uses the key “{}”.", app.key)));
        }
        if !ids.insert(app.id) {
            return Err(failure(format!("Two apps share the id “{}”.", app.id)));
        }
        crate::validate::working_directory(&app.working_directory)?;
        crate::validate::command_line(&app.command_line)?;
        if let Some(time) = &app.restart_time {
            crate::validate::restart_time(Some(time))?;
        }
    }
    for app in &file.apps {
        for dependency in &app.dependencies {
            if !ids.contains(dependency) {
                return Err(failure(format!("App “{}” depends on an app that isn't in the file.", app.key)));
            }
            if let Some(cycle) = crate::dependencies::dependency_cycle(&file.apps, app.id, *dependency) {
                let path: Vec<&str> = cycle.iter().map(|key| key.as_str()).collect();
                return Err(failure(format!("{} would be a dependency cycle.", path.join(" → "))));
            }
        }
    }
    let mut profiles: HashSet<&str> = HashSet::new();
    for profile in &file.profiles {
        if !profiles.insert(profile.name.as_str()) {
            return Err(failure(format!("Another profile is already called “{}”.", profile.name)));
        }
    }
    if let Some(active) = file.active_profile_id
        && !file.profiles.iter().any(|profile| profile.id == active)
    {
        return Err(failure("The active profile isn't in the file.".into()));
    }
    Ok(file)
}

/// The settings block of `config.json`, if one has been written yet.
pub fn read_settings(root: &Path) -> Result<Option<Value>, AppdError> {
    let path = config_path(root);
    if !path.exists() {
        return Ok(None);
    }
    let data = fs::read(&path)
        .map_err(|error| AppdError::PersistenceFailed { path: display(&path), reason: error.to_string() })?;
    let Ok(value) = serde_json::from_slice::<Value>(&data) else { return Ok(None) };
    Ok(value.get("settings").cloned())
}

/// Writes the settings block into `config.json`, keeping the Apps and
/// environment written by the core.
pub fn write_settings(root: &Path, settings: Value) -> Result<(), AppdError> {
    let storage = ConfigStorage::new(root);
    storage.with_lock(|| {
        let path = storage.path();
        let mut file = current_file(&path).unwrap_or_default();
        file.schema_version = SCHEMA_VERSION;
        file.settings = Some(settings);
        storage.write(&file)
    })
}

/// Reads a schema-3 or schema-2 `config.json` into the current shape.
fn current_file(path: &Path) -> Option<ConfigFile> {
    let data = fs::read(path).ok()?;
    let version: Version = decode(&data).ok()?;
    match version.schema_version {
        SCHEMA_VERSION => decode::<ConfigFile>(&data).ok(),
        2 => Some(decode::<LegacyConfig>(&data).ok()?.into_config()),
        _ => None,
    }
}

fn read_value(path: &Path) -> Option<Value> {
    let data = fs::read(path).ok()?;
    serde_json::from_slice(&data).ok()
}

fn display(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Version {
    schema_version: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyFile {
    project: LegacyProject,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyProject {
    id: Id,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    key: Option<Key>,
    sort_order: i64,
    #[serde(rename = "services", alias = "apps", default)]
    apps: Vec<LegacyApp>,
    #[serde(default)]
    variables: Environment,
    #[serde(default)]
    profiles: Vec<LegacyProfile>,
    #[serde(rename = "activeProfileID", default)]
    active_profile_id: Option<Id>,
}

impl LegacyProject {
    fn display_name(&self) -> String {
        self.key
            .as_ref()
            .map(|key| key.to_string())
            .or_else(|| self.name.clone())
            .unwrap_or_else(|| self.id.to_string())
    }
}

/// A schema-2 `config.json`, before environment and manual naming.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyConfig {
    #[allow(dead_code)]
    schema_version: i64,
    #[serde(default)]
    apps: Vec<LegacyApp>,
    #[serde(default)]
    variables: Environment,
    #[serde(default)]
    profiles: Vec<LegacyProfile>,
    #[serde(rename = "activeProfileID", default)]
    active_profile_id: Option<Id>,
    #[serde(default)]
    settings: Option<Value>,
}

impl LegacyConfig {
    fn into_config(self) -> ConfigFile {
        ConfigFile {
            schema_version: SCHEMA_VERSION,
            apps: self.apps.into_iter().map(LegacyApp::into_app).collect(),
            environment: self.variables,
            profiles: self.profiles.into_iter().map(LegacyProfile::into_profile).collect(),
            active_profile_id: self.active_profile_id,
            settings: self.settings.map(without_removed_settings),
        }
    }
}

/// Drops the first-run and coding-agent markers that no version uses now.
fn without_removed_settings(settings: Value) -> Value {
    match settings {
        Value::Object(mut fields) => {
            fields.remove("onboarding");
            fields.remove("hasOfferedAgents");
            Value::Object(fields)
        }
        other => other,
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyProfile {
    id: Id,
    name: String,
    #[serde(default)]
    variables: Environment,
}

impl LegacyProfile {
    fn into_profile(self) -> EnvironmentProfile {
        EnvironmentProfile { id: self.id, name: self.name, environment: self.variables }
    }
}

/// An App saved by schema 1 or 2: a flat environment map and separate
/// `secretNames`, before the environment layers shared one shape.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyApp {
    id: Id,
    key: Key,
    #[serde(default)]
    sort_order: i64,
    working_directory: String,
    command_line: String,
    #[serde(default)]
    environment: BTreeMap<String, String>,
    #[serde(default)]
    secret_names: Vec<String>,
    #[serde(default)]
    dependencies: Vec<Id>,
    #[serde(default, alias = "manual")]
    is_excluded_from_start_all: bool,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    run_before: Option<String>,
    #[serde(default)]
    restart_time: Option<String>,
}

impl LegacyApp {
    fn into_app(self) -> App {
        let mut secret_names = self.secret_names;
        secret_names.sort();
        App {
            id: self.id,
            key: self.key,
            sort_order: self.sort_order,
            working_directory: self.working_directory,
            command_line: self.command_line,
            environment: Environment { values: self.environment, secret_names },
            dependencies: self.dependencies,
            manual: self.is_excluded_from_start_all,
            port: self.port,
            run_before: self.run_before,
            restart_time: self.restart_time,
        }
    }
}

fn load_legacy(path: &Path) -> Result<LegacyProject, AppdError> {
    let failure = |reason: String| AppdError::PersistenceFailed { path: display(path), reason };
    let data = fs::read(path).map_err(|error| failure(error.to_string()))?;
    let version: Version = decode(&data).map_err(&failure)?;
    if version.schema_version != 1 {
        return Err(AppdError::UnsupportedSchemaVersion { version: version.schema_version, path: display(path) });
    }
    let file: LegacyFile = decode(&data).map_err(failure)?;
    Ok(file.project)
}

fn flatten_legacy(mut projects: Vec<LegacyProject>) -> ConfigFile {
    let mut file = ConfigFile::new();
    if projects.is_empty() {
        return file;
    }
    let single = projects.len() == 1;
    if single {
        let project = projects.remove(0);
        file.environment = project.variables;
        file.profiles = project.profiles.into_iter().map(LegacyProfile::into_profile).collect();
        file.active_profile_id = project.active_profile_id;
        let mut used = Vec::new();
        for (index, app) in project.apps.into_iter().enumerate() {
            let mut app = app.into_app();
            app.sort_order = index as i64;
            if used.contains(&app.key) {
                app.key = free_key(&used, &app.key);
            }
            used.push(app.key.clone());
            file.apps.push(app);
        }
        return file;
    }
    let with_environment: Vec<usize> = projects
        .iter()
        .enumerate()
        .filter(|(_, project)| {
            !project.variables.is_empty() || !project.profiles.is_empty() || project.active_profile_id.is_some()
        })
        .map(|(index, _)| index)
        .collect();
    let promote_environment = with_environment.len() == 1;
    if promote_environment {
        let project = &projects[with_environment[0]];
        file.environment = project.variables.clone();
        file.profiles = project.profiles.iter().map(|profile| profile.clone().into_profile()).collect();
        file.active_profile_id = project.active_profile_id;
    }
    let mut used: Vec<Key> = Vec::new();
    let mut order = 0i64;
    let mut flattened: Vec<App> = Vec::new();
    for project in projects {
        let active = project.active_profile_id.and_then(|id| project.profiles.iter().find(|profile| profile.id == id));
        for app in project.apps {
            let mut app = app.into_app();
            app.sort_order = order;
            order += 1;
            if !promote_environment {
                let mut values = BTreeMap::new();
                let mut secret_names = Vec::new();
                for layer in [&project.variables, &app.environment] {
                    for (name, value) in &layer.values {
                        values.insert(name.clone(), value.clone());
                    }
                    for name in &layer.secret_names {
                        if !secret_names.contains(name) {
                            secret_names.push(name.clone());
                        }
                    }
                }
                if let Some(profile) = active {
                    let environment = &profile.variables;
                    for (name, value) in &environment.values {
                        values.insert(name.clone(), value.clone());
                    }
                    for name in &environment.secret_names {
                        if !secret_names.contains(name) {
                            secret_names.push(name.clone());
                        }
                    }
                }
                secret_names.sort();
                app.environment = Environment { values, secret_names };
            }
            if used.contains(&app.key) {
                app.key = free_key(&used, &app.key);
            }
            used.push(app.key.clone());
            flattened.push(app);
        }
    }
    file.apps = flattened;
    file
}

/// `key` if it isn't in `used`, else the first free `key-2`, `key-3`, …
fn free_key(used: &[Key], key: &Key) -> Key {
    let base: String = key.as_str().chars().take(Key::MAX_LENGTH - 4).collect();
    let base = base.trim_end_matches('-');
    let mut candidate = key.as_str().to_string();
    let mut suffix = 2;
    while used.iter().any(|taken| taken.as_str() == candidate) {
        candidate = format!("{base}-{suffix}");
        suffix += 1;
    }
    Key::new(candidate).unwrap_or_else(|_| key.clone())
}

/// Decodes JSON, explaining in a sentence why it doesn't decode.
fn decode<T: for<'de> Deserialize<'de>>(data: &[u8]) -> Result<T, String> {
    let mut deserializer = serde_json::Deserializer::from_slice(data);
    serde_path_to_error::deserialize(&mut deserializer).map_err(|error| {
        let inner = error.inner();
        if !inner.is_data() {
            return "It is damaged: it isn’t valid JSON.".to_string();
        }
        let path = error.path().to_string();
        let field = |name: &str| if path == "." { name.to_string() } else { format!("{path}.{name}") };
        let message = inner.to_string();
        let message = message.rsplit_once(" at line ").map_or(message.as_str(), |(message, _)| message);
        if let Some(name) = message.strip_prefix("missing field `").and_then(|rest| rest.strip_suffix('`')) {
            format!("It is damaged: “{}” is missing.", field(name))
        } else if message.starts_with("invalid type:") {
            format!("It is damaged: “{path}” has the wrong type.")
        } else {
            format!("It is damaged: “{path}”: {message}")
        }
    })
}

/// Renames the file to `<name>.unreadable` (or `.unreadable-2`, …), never
/// replacing an earlier one. Returns the new path, or `None` if it couldn't
/// be moved.
fn move_aside(path: &Path) -> Option<String> {
    for suffix in 1.. {
        let destination = PathBuf::from(format!(
            "{}{}",
            display(path),
            if suffix == 1 { ".unreadable".into() } else { format!(".unreadable-{suffix}") }
        ));
        if destination.symlink_metadata().is_ok() {
            continue;
        }
        return fs::rename(path, &destination).ok().map(|_| display(&destination));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_an_unreadable_file_and_where_it_is() {
        let corrupt = UnreadableConfigFile {
            path: "/data/config.json".into(),
            moved_to: Some("/data/config.json.unreadable".into()),
            error: AppdError::PersistenceFailed { path: "/data/config.json".into(), reason: "Bad JSON.".into() },
        };
        assert_eq!(corrupt.description(), "config.json: Bad JSON. Kept as config.json.unreadable.");

        let newer = UnreadableConfigFile {
            path: "/data/projects/b.json".into(),
            moved_to: None,
            error: AppdError::UnsupportedSchemaVersion { version: 9, path: "/data/projects/b.json".into() },
        };
        assert_eq!(
            newer.description(),
            "b.json: It was saved by a newer version of appd (schema 9). Left in place for that version."
        );
    }

    const VALID_CONFIG: &str = r#"{
        "schemaVersion": 3,
        "apps": [
            {
                "id": "7b0e0d0a-6a0e-4a49-9a2f-1f3c1b2a9d01",
                "key": "api",
                "sortOrder": 0,
                "workingDirectory": "/work/api",
                "commandLine": "pnpm dev",
                "environment": {"values": {}, "secretNames": []},
                "port": 3000
            }
        ],
        "environment": {"values": {"LOG_LEVEL": "debug"}, "secretNames": []},
        "profiles": [],
        "settings": {"appearance": "dark"}
    }"#;

    fn valid_config() -> String {
        let working = if cfg!(windows) { r"C:\\work\\api" } else { "/work/api" };
        VALID_CONFIG.replace("/work/api", working)
    }

    #[test]
    fn exported_config_round_trips_through_import_and_keeps_settings() {
        let root = tempfile::tempdir().unwrap();
        import_config_text(root.path(), &valid_config()).unwrap();
        let exported = export_config_text(root.path()).unwrap();
        let value: Value = serde_json::from_str(&exported).unwrap();
        assert_eq!(value["apps"][0]["key"], "api");
        assert_eq!(value["environment"]["values"]["LOG_LEVEL"], "debug");
        assert_eq!(value["settings"]["appearance"], "dark");

        let fresh = tempfile::tempdir().unwrap();
        import_config_text(fresh.path(), &exported).unwrap();
        let loaded = ConfigStorage::new(fresh.path()).load_all().unwrap();
        assert_eq!(loaded.apps.len(), 1);
        assert_eq!(loaded.apps[0].key, Key::new("api").unwrap());
        assert_eq!(read_settings(fresh.path()).unwrap(), Some(serde_json::json!({"appearance": "dark"})));
    }

    #[test]
    fn import_rejects_an_invalid_config_and_leaves_the_existing_file_alone() {
        let root = tempfile::tempdir().unwrap();
        let valid = valid_config();
        import_config_text(root.path(), &valid).unwrap();
        let before = fs::read_to_string(config_path(root.path())).unwrap();

        let mut duplicate: Value = serde_json::from_str(&valid).unwrap();
        let mut second = duplicate["apps"][0].clone();
        second["id"] = serde_json::json!("7b0e0d0a-6a0e-4a49-9a2f-1f3c1b2a9d02");
        duplicate["apps"].as_array_mut().unwrap().push(second);
        assert!(
            import_config_text(root.path(), &duplicate.to_string())
                .unwrap_err()
                .message()
                .contains("already uses the key")
        );

        let missing_dependency = valid.replace(
            r#""environment": {"values": {}, "secretNames": []},"#,
            r#""environment": {"values": {}, "secretNames": []}, "dependencies": ["7b0e0d0a-6a0e-4a49-9a2f-1f3c1b2a9d09"],"#,
        );
        let error = import_config_text(root.path(), &missing_dependency).unwrap_err();
        assert!(error.message().contains("depends on an app"), "{}", error.message());

        assert_eq!(fs::read_to_string(config_path(root.path())).unwrap(), before);
    }

    #[test]
    fn export_without_a_config_writes_an_empty_v3_config() {
        let root = tempfile::tempdir().unwrap();
        let exported = export_config_text(root.path()).unwrap();
        let value: Value = serde_json::from_str(&exported).unwrap();
        assert_eq!(value["schemaVersion"], 3);
        assert_eq!(value["apps"], serde_json::json!([]));
    }

    #[test]
    fn migrates_a_schema_2_config_to_the_environment_shape() {
        let root = tempfile::tempdir().unwrap();
        let old = valid_config()
            .replace(r#""schemaVersion": 3"#, r#""schemaVersion": 2"#)
            .replace(r#""environment": {"values": {}, "secretNames": []}"#, r#""environment": {}, "secretNames": [], "isExcludedFromStartAll": true, "executionTarget": {"kind": "thisMachine"}"#)
            .replace(
                r#""environment": {"values": {"LOG_LEVEL": "debug"}, "secretNames": []}"#,
                r#""variables": {"values": {"LOG_LEVEL": "debug"}, "secretNames": []}"#,
            )
            .replace(
                r#""appearance": "dark""#,
                r#""appearance": "dark", "onboarding": {"hasSeenWelcome": true}, "hasOfferedAgents": true"#,
            );
        fs::write(config_path(root.path()), old).unwrap();
        let loaded = ConfigStorage::new(root.path()).load_all().unwrap();
        assert_eq!(loaded.environment.values.get("LOG_LEVEL").map(String::as_str), Some("debug"));
        assert!(loaded.apps[0].manual);
        assert!(loaded.apps[0].environment.values.is_empty());

        let text = fs::read_to_string(config_path(root.path())).unwrap();
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["schemaVersion"], 3);
        assert!(value.get("variables").is_none());
        assert!(value["apps"][0].get("manual").is_some());
        assert!(value["settings"].get("onboarding").is_none());
        assert!(value["settings"].get("hasOfferedAgents").is_none());
    }
}
