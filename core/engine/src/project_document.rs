//! Project files: a Project's Configuration as one YAML file, written by
//! Export and read by Import.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::paths::abbreviate_tilde;
use crate::yaml::{YamlEntry, YamlKind, YamlValue, write_scalar};
use crate::{AppdError, ExecutionTarget, Id, Key, Project, Service, Variables, validate};

/// A Project's Configuration as a Project file, so it can move between
/// machines. It has no ids, sort order or favourite. Secrets keep their
/// values, so the file holds them in plain text.
///
/// A document read from YAML is validated with the editors' rules, so
/// [`ProjectLibrary::import_project`](crate::ProjectLibrary::import_project)
/// only fails on what changed since: the path the user picked, or a Key that
/// became taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectDocument {
    name: String,
    key: Key,
    path: String,
    execution_target: ExecutionTarget,
    variables: Variables,
    services: Vec<DocumentService>,
    profiles: Vec<DocumentProfile>,
    active_profile: Option<String>,
}

/// A Service of a [`ProjectDocument`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DocumentService {
    pub name: String,
    pub key: Key,
    /// Relative to the Project's path; `.` is the Project root.
    pub working_directory: String,
    pub command_line: String,
    pub port: Option<u16>,
    pub url: Option<String>,
    pub is_excluded_from_start_all: bool,
    pub run_before: Option<String>,
    pub restart_time: Option<String>,
    /// The Keys of the Services of the same file it needs, in order.
    pub dependencies: Vec<Key>,
    pub variables: Variables,
}

/// An Environment Profile of a [`ProjectDocument`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DocumentProfile {
    pub name: String,
    pub variables: Variables,
}

impl From<&Project> for ProjectDocument {
    fn from(project: &Project) -> ProjectDocument {
        ProjectDocument {
            name: project.name.clone(),
            key: project.key.clone(),
            path: project.path.clone(),
            execution_target: project.execution_target.clone(),
            variables: project.variables.clone(),
            services: project
                .services
                .iter()
                .map(|service| DocumentService {
                    name: service.name.clone(),
                    key: service.key.clone(),
                    working_directory: service.working_directory.clone(),
                    command_line: service.command_line.clone(),
                    port: service.port,
                    url: service.url.clone(),
                    is_excluded_from_start_all: service.is_excluded_from_start_all,
                    run_before: service.run_before.clone(),
                    restart_time: service.restart_time.clone(),
                    dependencies: service
                        .dependencies
                        .iter()
                        .filter_map(|id| project.service(*id).map(|dependency| dependency.key.clone()))
                        .collect(),
                    variables: service.variables(),
                })
                .collect(),
            profiles: project
                .profiles
                .iter()
                .map(|profile| DocumentProfile { name: profile.name.clone(), variables: profile.variables.clone() })
                .collect(),
            active_profile: project.active_profile().map(|profile| profile.name.clone()),
        }
    }
}

impl ProjectDocument {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn key(&self) -> &Key {
        &self.key
    }

    /// The absolute path of the Project's folder.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Points the import elsewhere, e.g. where the folder is on this
    /// machine. Validated on import.
    pub fn set_path(&mut self, path: impl Into<String>) {
        self.path = path.into();
    }

    /// Where the Project's Services run; a file read from YAML is on this
    /// machine, and an import's review may point it elsewhere.
    pub fn execution_target(&self) -> &ExecutionTarget {
        &self.execution_target
    }

    /// Runs the import on another Execution Target. Validated on import,
    /// with the path.
    pub fn set_execution_target(&mut self, target: ExecutionTarget) {
        self.execution_target = target;
    }

    pub fn variables(&self) -> &Variables {
        &self.variables
    }

    pub fn services(&self) -> &[DocumentService] {
        &self.services
    }

    pub fn profiles(&self) -> &[DocumentProfile] {
        &self.profiles
    }

    /// The name of the active Environment Profile, if any.
    pub fn active_profile(&self) -> Option<&str> {
        self.active_profile.as_deref()
    }

    // MARK: Writing

    /// The Project file. Fields with their default value are left out, and
    /// variables are sorted, so the same Configuration always gives the same text.
    pub fn to_yaml(&self) -> String {
        let mut lines =
            vec![format!("name: {}", write_scalar(&self.name)), format!("key: {}", write_scalar(self.key.as_str()))];
        match &self.execution_target {
            ExecutionTarget::ThisMachine => {
                lines.push(format!("path: {}", write_scalar(&abbreviate_tilde(&self.path))));
            }
            // `~` would stand for this machine's home folder, not the distro's.
            ExecutionTarget::Wsl { .. } => {
                lines.push(format!("path: {}", write_scalar(&self.path)));
            }
        }
        lines.extend(variable_lines(&self.variables, ""));
        if !self.services.is_empty() {
            lines.push("services:".into());
            for service in &self.services {
                lines.push(format!("  {}:", write_scalar(service.key.as_str())));
                lines.push(format!("    name: {}", write_scalar(&service.name)));
                lines.push(format!("    command: {}", write_scalar(&service.command_line)));
                if let Some(run_before) = &service.run_before {
                    lines.push(format!("    run_before: {}", write_scalar(run_before)));
                }
                if let Some(restart_time) = &service.restart_time {
                    lines.push(format!("    restart_time: {}", write_scalar(restart_time)));
                }
                lines.push(format!("    cwd: {}", write_scalar(&service.working_directory)));
                if let Some(port) = service.port {
                    lines.push(format!("    port: {port}"));
                }
                if let Some(url) = &service.url {
                    lines.push(format!("    url: {}", write_scalar(url)));
                }
                if service.is_excluded_from_start_all {
                    lines.push("    start_all: false".into());
                }
                if !service.dependencies.is_empty() {
                    lines.push("    depends_on:".into());
                    lines.extend(
                        service.dependencies.iter().map(|key| format!("      - {}", write_scalar(key.as_str()))),
                    );
                }
                lines.extend(variable_lines(&service.variables, "    "));
            }
        }
        if !self.profiles.is_empty() {
            lines.push("profiles:".into());
            for profile in &self.profiles {
                let variables = variable_lines(&profile.variables, "    ");
                let empty = if variables.is_empty() { " {}" } else { "" };
                lines.push(format!("  {}:{empty}", write_scalar(&profile.name)));
                lines.extend(variables);
            }
        }
        if let Some(active_profile) = &self.active_profile {
            lines.push(format!("active_profile: {}", write_scalar(active_profile)));
        }
        lines.join("\n") + "\n"
    }

    // MARK: Reading

    /// Reads and validates a Project file. Errors are
    /// [`AppdError::InvalidProjectFile`], naming the field and line.
    pub fn from_yaml(text: &str) -> Result<ProjectDocument, AppdError> {
        let root = YamlValue::parse(text)?;
        let mut file = Fields::new(&root, Vec::new(), None)?;
        let name = file.required("name", |raw| Ok(validate::name(raw)?))?;
        let key = file.required("key", |raw| Ok(Key::new(raw)?))?;
        let execution_target = ExecutionTarget::ThisMachine;
        let path = file.required("path", |raw| Ok(validate::project_path(raw, &execution_target)?))?;
        let variables = read_variables(&mut file)?;

        let mut services = Vec::new();
        let mut dependency_lists = Vec::new();
        if let Some(entry) = file.entry("services") {
            for service_entry in Fields::new(&entry.value, vec!["services".into()], Some(entry.line))?.entries {
                let (service, dependencies) = read_service(service_entry)?;
                services.push(service);
                dependency_lists.push(dependencies);
            }
        }
        resolve_dependencies(&dependency_lists, &mut services)?;

        let mut profiles: Vec<DocumentProfile> = Vec::new();
        if let Some(entry) = file.entry("profiles") {
            for profile_entry in Fields::new(&entry.value, vec!["profiles".into()], Some(entry.line))?.entries {
                let field = vec!["profiles".to_string(), profile_entry.key.clone()];
                let name = validate::name(&profile_entry.key)
                    .and_then(|name| match profiles.iter().any(|profile| profile.name == name) {
                        true => Err(AppdError::DuplicateProfileName(name)),
                        false => Ok(name),
                    })
                    .map_err(|error| invalid(error, field.clone(), profile_entry.line))?;
                let mut fields = Fields::new(&profile_entry.value, field, Some(profile_entry.line))?;
                let variables = read_variables(&mut fields)?;
                fields.finish()?;
                profiles.push(DocumentProfile { name, variables });
            }
        }

        let active_profile = file.optional("active_profile", |raw| {
            let name = raw.trim();
            match profiles.iter().any(|profile| profile.name == name) {
                true => Ok(name.to_string()),
                false => Err(ProjectFileProblem::UnknownProfile(name.to_string())),
            }
        })?;
        file.finish()?;
        Ok(ProjectDocument { name, key, path, execution_target, variables, services, profiles, active_profile })
    }
}

/// A layer's `variables:` and `secrets:` lines, both name → value.
fn variable_lines(variables: &Variables, indent: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let plain: Vec<(&String, &String)> =
        variables.values.iter().filter(|(name, _)| !variables.secret_names.contains(name)).collect();
    if !plain.is_empty() {
        lines.push(format!("{indent}variables:"));
        lines.extend(
            plain.into_iter().map(|(name, value)| format!("{indent}  {}: {}", write_scalar(name), write_scalar(value))),
        );
    }
    if !variables.secret_names.is_empty() {
        lines.push(format!("{indent}secrets:"));
        lines.extend(variables.secret_names.iter().map(|name| {
            let value = variables.values.get(name).map_or("", String::as_str);
            format!("{indent}  {}: {}", write_scalar(name), write_scalar(value))
        }));
    }
    lines
}

/// A `depends_on` item: the raw Key and its line.
type DependencyItem = (String, usize);

fn read_service(entry: &YamlEntry) -> Result<(DocumentService, Vec<DependencyItem>), AppdError> {
    let field = vec!["services".to_string(), entry.key.clone()];
    let key = Key::new(entry.key.as_str()).map_err(|error| invalid(error, field.clone(), entry.line))?;
    let mut fields = Fields::new(&entry.value, field, Some(entry.line))?;
    let service = DocumentService {
        name: fields.optional("name", |raw| Ok(validate::name(raw)?))?.unwrap_or_else(|| entry.key.clone()),
        key,
        working_directory: fields.optional("cwd", |raw| Ok(validate::working_directory(raw)?))?.unwrap_or(".".into()),
        command_line: fields.required("command", |raw| Ok(validate::command_line(raw)?))?,
        port: fields
            .optional("port", |raw| {
                let port = raw.parse::<i64>().map_err(|_| ProjectFileProblem::Expected(ValueKind::Number))?;
                Ok(validate::port(Some(port))?)
            })?
            .flatten(),
        url: fields.optional("url", |raw| Ok(validate::url(Some(raw))?))?.flatten(),
        is_excluded_from_start_all: !fields.boolean("start_all")?.unwrap_or(true),
        run_before: fields.optional("run_before", |raw| Ok(validate::optional_text(Some(raw))))?.flatten(),
        restart_time: fields.optional("restart_time", |raw| Ok(validate::restart_time(Some(raw))?))?.flatten(),
        dependencies: Vec::new(),
        variables: read_variables(&mut fields)?,
    };
    let dependencies = fields.list("depends_on")?;
    fields.finish()?;
    Ok((service, dependencies))
}

/// Turns the `depends_on` Keys into Dependencies, rejecting unknown Keys and
/// cycles as the Service editor does. Repeated Keys are dropped.
fn resolve_dependencies(lists: &[Vec<DependencyItem>], services: &mut [DocumentService]) -> Result<(), AppdError> {
    // A scratch Project to reuse the editor's cycle check.
    let mut project = Project::new(String::new(), Key::new("scratch")?, "/".into(), 0);
    project.services = services
        .iter()
        .map(|service| Service {
            id: Id::new(),
            name: service.name.clone(),
            key: service.key.clone(),
            working_directory: service.working_directory.clone(),
            command_line: service.command_line.clone(),
            environment: BTreeMap::new(),
            secret_names: Vec::new(),
            dependencies: Vec::new(),
            is_excluded_from_start_all: false,
            port: None,
            url: None,
            run_before: None,
            restart_time: None,
        })
        .collect();
    for (index, list) in lists.iter().enumerate() {
        let field = vec!["services".to_string(), services[index].key.to_string(), "depends_on".into()];
        for (raw, line) in list {
            let Some(dependency) = project.services.iter().find(|service| service.key.as_str() == raw) else {
                return Err(AppdError::InvalidProjectFile {
                    problem: ProjectFileProblem::UnknownDependency(raw.clone()),
                    field,
                    line: Some(*line),
                });
            };
            let (dependency_id, dependency_key) = (dependency.id, dependency.key.clone());
            if project.services[index].dependencies.contains(&dependency_id) {
                continue;
            }
            if let Some(cycle) = project.dependency_cycle(project.services[index].id, dependency_id) {
                return Err(invalid(AppdError::DependencyCycle(cycle), field, *line));
            }
            project.services[index].dependencies.push(dependency_id);
            services[index].dependencies.push(dependency_key);
        }
    }
    Ok(())
}

/// A layer's `variables` and `secrets`, both name → value.
fn read_variables(fields: &mut Fields) -> Result<Variables, AppdError> {
    let mut values = BTreeMap::new();
    let mut secret_names: Vec<String> = Vec::new();
    for (key, is_secret) in [("variables", false), ("secrets", true)] {
        let Some(entry) = fields.entry(key) else { continue };
        let entry_field = [fields.field.clone(), vec![key.into()]].concat();
        let entries = Fields::new(&entry.value, entry_field, Some(entry.line))?;
        for variable in entries.entries {
            let field = [entries.field.clone(), vec![variable.key.clone()]].concat();
            let name = variable.key.clone();
            if !validate::is_valid_variable_name(&name) {
                return Err(invalid(AppdError::InvalidEnvironmentVariableName(name), field, variable.line));
            }
            if values.contains_key(&name) {
                return Err(invalid(AppdError::DuplicateVariableName(name), field, variable.line));
            }
            let value = match &variable.value.kind {
                YamlKind::Scalar(value) => value.clone(),
                YamlKind::Null => String::new(),
                YamlKind::Sequence(_) | YamlKind::Mapping(_) => {
                    return Err(AppdError::InvalidProjectFile {
                        problem: ProjectFileProblem::Expected(ValueKind::Text),
                        field,
                        line: Some(variable.line),
                    });
                }
            };
            if is_secret {
                secret_names.push(name.clone());
            }
            values.insert(name, value);
        }
    }
    secret_names.sort();
    Ok(Variables { values, secret_names })
}

/// `error`, which breaks an editor's rule, reported at `field` and `line`.
fn invalid(error: AppdError, field: Vec<String>, line: usize) -> AppdError {
    AppdError::InvalidProjectFile { problem: ProjectFileProblem::Invalid(Box::new(error)), field, line: Some(line) }
}

/// The fields of one mapping of a Project file, read once each; whatever is
/// left when it is finished is an unknown field.
struct Fields<'a> {
    field: Vec<String>,
    line: usize,
    entries: &'a [YamlEntry],
    used: HashSet<&'a str>,
}

impl<'a> Fields<'a> {
    /// `Null` (e.g. `Testing:` with nothing under it) reads as no fields.
    fn new(value: &'a YamlValue, field: Vec<String>, line: Option<usize>) -> Result<Fields<'a>, AppdError> {
        let line = line.unwrap_or(value.line);
        let entries: &[YamlEntry] = match &value.kind {
            YamlKind::Mapping(entries) => entries,
            YamlKind::Null => &[],
            YamlKind::Scalar(_) | YamlKind::Sequence(_) => {
                return Err(AppdError::InvalidProjectFile {
                    problem: ProjectFileProblem::Expected(ValueKind::Mapping),
                    field,
                    line: Some(line),
                });
            }
        };
        Ok(Fields { field, line, entries, used: HashSet::new() })
    }

    fn entry(&mut self, key: &str) -> Option<&'a YamlEntry> {
        let entry = self.entries.iter().find(|entry| entry.key == key)?;
        self.used.insert(&entry.key);
        Some(entry)
    }

    fn error(&self, problem: ProjectFileProblem, key: &str, line: usize) -> AppdError {
        AppdError::InvalidProjectFile {
            problem,
            field: [self.field.clone(), vec![key.into()]].concat(),
            line: Some(line),
        }
    }

    /// A text field's value, transformed (and validated) by `transform`.
    fn optional<T>(
        &mut self,
        key: &str,
        transform: impl FnOnce(&str) -> Result<T, ProjectFileProblem>,
    ) -> Result<Option<T>, AppdError> {
        let Some(entry) = self.entry(key) else { return Ok(None) };
        let YamlKind::Scalar(raw) = &entry.value.kind else {
            return Err(self.error(ProjectFileProblem::Expected(ValueKind::Text), key, entry.line));
        };
        transform(raw).map(Some).map_err(|problem| self.error(problem, key, entry.line))
    }

    fn required<T>(
        &mut self,
        key: &str,
        transform: impl FnOnce(&str) -> Result<T, ProjectFileProblem>,
    ) -> Result<T, AppdError> {
        self.optional(key, transform)?.ok_or_else(|| self.error(ProjectFileProblem::Missing, key, self.line))
    }

    fn boolean(&mut self, key: &str) -> Result<Option<bool>, AppdError> {
        self.optional(key, |raw| match raw {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(ProjectFileProblem::Expected(ValueKind::Boolean)),
        })
    }

    /// A list of text items with their lines; empty when absent.
    fn list(&mut self, key: &str) -> Result<Vec<(String, usize)>, AppdError> {
        let Some(entry) = self.entry(key) else { return Ok(Vec::new()) };
        match &entry.value.kind {
            YamlKind::Null => Ok(Vec::new()),
            YamlKind::Sequence(items) => items
                .iter()
                .map(|item| match &item.kind {
                    YamlKind::Scalar(raw) => Ok((raw.clone(), item.line)),
                    _ => Err(self.error(ProjectFileProblem::Expected(ValueKind::Text), key, item.line)),
                })
                .collect(),
            YamlKind::Scalar(_) | YamlKind::Mapping(_) => {
                Err(self.error(ProjectFileProblem::Expected(ValueKind::List), key, entry.line))
            }
        }
    }

    fn finish(&self) -> Result<(), AppdError> {
        match self.entries.iter().find(|entry| !self.used.contains(entry.key.as_str())) {
            Some(unknown) => Err(self.error(ProjectFileProblem::UnknownField, &unknown.key, unknown.line)),
            None => Ok(()),
        }
    }
}

/// What is wrong in a Project file; see [`AppdError::InvalidProjectFile`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "camelCase")]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub enum ProjectFileProblem {
    ExpectedKeyValue,
    UnexpectedIndentation,
    UnterminatedQuote,
    InvalidEscape,
    /// YAML this reader doesn't take, e.g. "anchors and aliases".
    UnsupportedYaml(String),
    Duplicate,
    Missing,
    UnknownField,
    Expected(ValueKind),
    /// A `depends_on` Key that no Service of the file has.
    UnknownDependency(String),
    /// An `active_profile` that names no Profile of the file.
    UnknownProfile(String),
    /// The value breaks an editor's rule (Key, port, URL, cycle, …).
    Invalid(Box<AppdError>),
}

/// The kind of value a Project file field takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub enum ValueKind {
    Text,
    Number,
    Boolean,
    List,
    Mapping,
}

impl From<AppdError> for ProjectFileProblem {
    fn from(error: AppdError) -> ProjectFileProblem {
        ProjectFileProblem::Invalid(Box::new(error))
    }
}

impl ProjectFileProblem {
    pub fn message(&self) -> String {
        use ProjectFileProblem::*;
        match self {
            ExpectedKeyValue => "Expected “key: value” or “- item”.".into(),
            UnexpectedIndentation => "The indentation doesn’t match the lines around it.".into(),
            UnterminatedQuote => "A quoted value isn’t closed.".into(),
            InvalidEscape => "A double-quoted value has an unknown escape sequence.".into(),
            UnsupportedYaml(feature) => format!("appd project files don’t support {feature}."),
            Duplicate => "Defined more than once.".into(),
            Missing => "This field is required.".into(),
            UnknownField => "appd doesn’t know this field.".into(),
            Expected(ValueKind::Text) => "Expected text.".into(),
            Expected(ValueKind::Number) => "Expected a whole number.".into(),
            Expected(ValueKind::Boolean) => "Expected true or false.".into(),
            Expected(ValueKind::List) => "Expected a list.".into(),
            Expected(ValueKind::Mapping) => "Expected “key: value” lines.".into(),
            UnknownDependency(key) => format!("No service in this file has the key “{key}”."),
            UnknownProfile(name) => format!("No profile in this file is called “{name}”."),
            Invalid(error) => error.message(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Key, NewService, Origin, ProjectLibrary};

    fn library_with_project() -> (tempfile::TempDir, ProjectLibrary, Id) {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("project");
        std::fs::create_dir_all(&folder).unwrap();
        let library = ProjectLibrary::open(root.path()).unwrap();
        let project = library
            .add_project("App", Key::new("app").unwrap(), folder.to_str().unwrap(), vec![], Origin::Cli)
            .unwrap();
        (root, library, project.id)
    }

    #[test]
    fn restart_time_round_trips_through_yaml_and_is_omitted_when_unset() {
        let (_root, library, project_id) = library_with_project();
        let mut web = NewService::new("Web", Key::new("web").unwrap(), "pnpm dev");
        web.restart_time = Some("03:00".into());
        library.add_service(project_id, web, vec![], vec![], Origin::Cli).unwrap();
        let api = NewService::new("API", Key::new("api").unwrap(), "uvicorn app:app");
        library.add_service(project_id, api, vec![], vec![], Origin::Cli).unwrap();

        let project = library.project(project_id).unwrap();
        let yaml = ProjectDocument::from(&project).to_yaml();
        assert!(yaml.contains("    restart_time: \"03:00\"\n"), "{yaml}");
        assert_eq!(yaml.matches("restart_time").count(), 1, "{yaml}");
        let parsed = ProjectDocument::from_yaml(&yaml).unwrap();
        assert_eq!(parsed.services()[0].restart_time.as_deref(), Some("03:00"));
        assert_eq!(parsed.services()[1].restart_time, None);
        assert_eq!(parsed.to_yaml(), yaml);
    }

    #[test]
    fn an_invalid_restart_time_names_the_field_and_line() {
        let (_root, _library, _project_id) = library_with_project();
        let path = if cfg!(windows) { r"C:\a" } else { "/a" };
        let text = format!(
            "name: A\nkey: a\npath: {}\nservices:\n  web:\n    command: x\n    restart_time: \"25:00\"\n",
            write_scalar(path)
        );
        let error = ProjectDocument::from_yaml(&text).unwrap_err();
        match error {
            AppdError::InvalidProjectFile { problem, field, line } => {
                assert_eq!(line, Some(7));
                assert_eq!(field, ["services", "web", "restart_time"]);
                assert_eq!(
                    problem,
                    ProjectFileProblem::Invalid(Box::new(AppdError::InvalidRestartTime("25:00".into())))
                );
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }
}
