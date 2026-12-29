//! Reads and writes the one `config.json` in the storage root, which holds
//! every App and the app settings. Storage from appd 0.9 and 0.10, one
//! schema-1 Project file per Project, is converted into it on first launch.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{App, AppdError, Environment, Id, Key};

pub(crate) const SCHEMA_VERSION: i64 = 4;
const CONFIG_NAME: &str = "config.json";
const LOCK_NAME: &str = "config.lock";
const LEGACY_PROJECTS: &str = "projects";
const LEGACY_MARKER_NAME: &str = ".projects.migrated";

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
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ConfigFile {
    pub schema_version: i64,
    #[serde(default)]
    pub apps: Vec<App>,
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

    /// Every stored App, from `config.json` or converted from the earlier
    /// one-file-per-Project storage.
    pub(crate) fn load_all(&self) -> Result<LoadedConfig, AppdError> {
        let path = self.path();
        if path.exists() {
            let loaded = self.load_config(&path)?;
            if !loaded.apps.is_empty() || !loaded.unreadable.is_empty() || self.legacy_migrated() {
                return Ok(loaded);
            }
            // A failed launch before this version could have written an empty
            // config.json from the desktop settings while Projects remained.
            if let Some(migrated) = self.migrate_legacy()? {
                return Ok(migrated);
            }
            return Ok(loaded);
        }
        Ok(self.migrate_legacy()?.unwrap_or_else(|| empty(Vec::new())))
    }

    fn legacy_migrated(&self) -> bool {
        self.root.join(LEGACY_MARKER_NAME).exists()
    }

    /// Converts the earlier one-file-per-Project storage into `config.json`.
    /// The old files are left in place untouched. Returns `None` when there is
    /// nothing to migrate.
    fn migrate_legacy(&self) -> Result<Option<LoadedConfig>, AppdError> {
        if self.legacy_migrated() {
            return Ok(None);
        }
        let projects_directory = self.root.join(LEGACY_PROJECTS);
        if !projects_directory.is_dir() {
            return Ok(None);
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
        if names.is_empty() {
            return Ok(None);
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
        let apps = flatten_legacy(projects);
        let settings = read_value(&self.path()).and_then(|value| value.get("settings").cloned());
        let file = ConfigFile { schema_version: SCHEMA_VERSION, apps: apps.clone(), settings };
        self.with_lock(|| self.write(&file))?;
        let _ = fs::write(self.root.join(LEGACY_MARKER_NAME), "schema 4\n");
        Ok(Some(LoadedConfig { apps, unreadable }))
    }

    fn load_config(&self, path: &Path) -> Result<LoadedConfig, AppdError> {
        let failure = |reason: String| AppdError::PersistenceFailed { path: display(path), reason };
        let data = fs::read(path).map_err(|error| failure(error.to_string()))?;
        let damaged = |reason: String| LoadedConfig {
            apps: Vec::new(),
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
            version if version < SCHEMA_VERSION => {
                return Err(AppdError::LegacySchemaVersion { version, path: display(path) });
            }
            version => {
                return Err(AppdError::UnsupportedSchemaVersion { version, path: display(path) });
            }
        };
        let mut apps = file.apps;
        apps.sort_by(|a, b| (a.sort_order, &a.key).cmp(&(b.sort_order, &b.key)));
        Ok(LoadedConfig { apps, unreadable: Vec::new() })
    }

    /// Replaces the core-owned fields of `config.json`, keeping the desktop
    /// app's `settings` field as it is on disk now.
    pub(crate) fn save(&self, apps: &[App]) -> Result<(), AppdError> {
        self.with_lock(|| {
            let path = self.path();
            let settings = read_value(&path).and_then(|value| value.get("settings").cloned());
            let file = ConfigFile { schema_version: SCHEMA_VERSION, apps: apps.to_vec(), settings };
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
        let version: Version =
            decode(text.as_bytes()).map_err(|reason| AppdError::PersistenceFailed { path: display(&path), reason })?;
        check_supported_version(version.schema_version, &path)?;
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
    check_supported_version(version.schema_version, path)?;
    let file = decode::<ConfigFile>(data).map_err(failure)?;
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
        check_environment(&app.environment)?;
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
    Ok(file)
}

fn check_supported_version(version: i64, path: &Path) -> Result<(), AppdError> {
    if version == SCHEMA_VERSION {
        Ok(())
    } else if version < SCHEMA_VERSION {
        Err(AppdError::LegacySchemaVersion { version, path: display(path) })
    } else {
        Err(AppdError::UnsupportedSchemaVersion { version, path: display(path) })
    }
}

fn check_environment(environment: &Environment) -> Result<(), AppdError> {
    for name in environment.keys() {
        if !crate::validate::is_valid_variable_name(name) {
            return Err(AppdError::InvalidEnvironmentVariableName(name.clone()));
        }
    }
    Ok(())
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

/// Writes the settings block into `config.json`, keeping the Apps written by
/// the core.
pub fn write_settings(root: &Path, settings: Value) -> Result<(), AppdError> {
    let storage = ConfigStorage::new(root);
    storage.with_lock(|| {
        let path = storage.path();
        let mut file = current_file(&path)?.unwrap_or_default();
        file.schema_version = SCHEMA_VERSION;
        file.settings = Some(settings);
        storage.write(&file)
    })
}

/// Reads a current `config.json` into the current shape.
fn current_file(path: &Path) -> Result<Option<ConfigFile>, AppdError> {
    if !path.exists() {
        return Ok(None);
    }
    let data = fs::read(path)
        .map_err(|error| AppdError::PersistenceFailed { path: display(path), reason: error.to_string() })?;
    let version: Version =
        decode(&data).map_err(|reason| AppdError::PersistenceFailed { path: display(path), reason })?;
    check_supported_version(version.schema_version, path)?;
    let file =
        decode::<ConfigFile>(&data).map_err(|reason| AppdError::PersistenceFailed { path: display(path), reason })?;
    Ok(Some(file))
}

fn read_value(path: &Path) -> Option<Value> {
    let data = fs::read(path).ok()?;
    serde_json::from_slice(&data).ok()
}

fn display(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn empty(unreadable: Vec<UnreadableConfigFile>) -> LoadedConfig {
    LoadedConfig { apps: Vec::new(), unreadable }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Version {
    schema_version: i64,
}

/// A schema-1 Project file from appd 0.9 and 0.10.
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
    #[serde(default)]
    sort_order: i64,
    #[serde(rename = "services", alias = "apps", default)]
    services: Vec<LegacyService>,
    #[serde(default)]
    variables: LegacyVariables,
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

#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyVariables {
    #[serde(default)]
    values: BTreeMap<String, String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyProfile {
    id: Id,
    #[serde(default)]
    variables: LegacyVariables,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyService {
    id: Id,
    key: Key,
    working_directory: String,
    command_line: String,
    #[serde(default)]
    environment: BTreeMap<String, String>,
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

/// Flattens Projects and their Services into Apps, merging each Project's
/// variables and active Profile into every Service's environment.
fn flatten_legacy(projects: Vec<LegacyProject>) -> Vec<App> {
    let mut apps = Vec::new();
    let mut used: Vec<Key> = Vec::new();
    let mut order = 0i64;
    for project in projects {
        let active = project.active_profile_id.and_then(|id| project.profiles.iter().find(|profile| profile.id == id));
        for service in project.services {
            let mut environment = project.variables.values.clone();
            environment.extend(service.environment);
            if let Some(profile) = active {
                environment.extend(profile.variables.values.clone());
            }
            let mut key = service.key;
            if used.contains(&key) {
                key = free_key(&used, &key);
            }
            used.push(key.clone());
            apps.push(App {
                id: service.id,
                key,
                sort_order: order,
                working_directory: service.working_directory,
                command_line: service.command_line,
                environment,
                dependencies: service.dependencies,
                manual: service.is_excluded_from_start_all,
                port: service.port,
                run_before: service.run_before,
                restart_time: service.restart_time,
            });
            order += 1;
        }
    }
    apps
}

/// `key` if it isn't in `used`, else the first free `key-2`, `key-3`, ….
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
    use crate::Key;

    #[test]
    fn describes_an_unreadable_file_and_where_it_is() {
        let corrupt = UnreadableConfigFile {
            path: "/data/config.json".into(),
            moved_to: Some("/data/config.json.unreadable".into()),
            error: AppdError::PersistenceFailed { path: "/data/config.json".into(), reason: "Bad JSON.".into() },
        };
        assert_eq!(corrupt.description(), "config.json: Bad JSON. Kept as config.json.unreadable.");

        let newer = UnreadableConfigFile {
            path: "/data/config.json".into(),
            moved_to: None,
            error: AppdError::UnsupportedSchemaVersion { version: 9, path: "/data/config.json".into() },
        };
        assert_eq!(
            newer.description(),
            "config.json: It was saved by a newer version of appd (schema 9). Left in place for that version."
        );
    }

    const VALID_CONFIG: &str = r#"{
        "schemaVersion": 4,
        "apps": [
            {
                "id": "7b0e0d0a-6a0e-4a49-9a2f-1f3c1b2a9d01",
                "key": "api",
                "sortOrder": 0,
                "workingDirectory": "/work/api",
                "commandLine": "pnpm dev",
                "environment": {},
                "port": 3000
            }
        ],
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
            r#""environment": {},"#,
            r#""environment": {}, "dependencies": ["7b0e0d0a-6a0e-4a49-9a2f-1f3c1b2a9d09"],"#,
        );
        let error = import_config_text(root.path(), &missing_dependency).unwrap_err();
        assert!(error.message().contains("depends on an app"), "{}", error.message());

        assert_eq!(fs::read_to_string(config_path(root.path())).unwrap(), before);
    }

    #[test]
    fn export_without_a_config_writes_an_empty_v4_config() {
        let root = tempfile::tempdir().unwrap();
        let exported = export_config_text(root.path()).unwrap();
        let value: Value = serde_json::from_str(&exported).unwrap();
        assert_eq!(value["schemaVersion"], 4);
        assert_eq!(value["apps"], serde_json::json!([]));
        assert!(value.get("environment").is_none());
    }

    #[test]
    fn refuses_configs_from_older_schemas_and_leaves_them_in_place() {
        let root = tempfile::tempdir().unwrap();
        let path = config_path(root.path());
        let old = r#"{
            "schemaVersion": 3,
            "apps": [],
            "environment": {"values": {}, "secretNames": []},
            "profiles": [],
            "activeProfileID": null
        }"#;
        fs::write(&path, old).unwrap();
        assert!(matches!(
            ConfigStorage::new(root.path()).load_all(),
            Err(AppdError::LegacySchemaVersion { version: 3, .. })
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), old);
        assert!(matches!(export_config_text(root.path()), Err(AppdError::LegacySchemaVersion { version: 3, .. })));
        assert!(matches!(import_config_text(root.path(), old), Err(AppdError::LegacySchemaVersion { version: 3, .. })));
        assert_eq!(fs::read_to_string(&path).unwrap(), old);
    }

    #[test]
    fn rejects_profiles_secrets_and_shared_environment_even_at_the_current_schema_version() {
        let root = tempfile::tempdir().unwrap();
        let with_profiles = r#"{"schemaVersion":4,"apps":[],"profiles":[]}"#;
        assert!(matches!(import_config_text(root.path(), with_profiles), Err(AppdError::PersistenceFailed { .. })));
        let with_shared_environment = r#"{"schemaVersion":4,"apps":[],"environment":{"MODE":"dev"}}"#;
        assert!(matches!(
            import_config_text(root.path(), with_shared_environment),
            Err(AppdError::PersistenceFailed { .. })
        ));
        let with_secret_names = r#"{
            "schemaVersion": 4,
            "apps": [{
                "id": "7b0e0d0a-6a0e-4a49-9a2f-1f3c1b2a9d01",
                "key": "api",
                "workingDirectory": "/work/api",
                "commandLine": "pnpm dev",
                "environment": {"values": {}, "secretNames": []}
            }]
        }"#;
        assert!(import_config_text(root.path(), with_secret_names).is_err());
    }
}
