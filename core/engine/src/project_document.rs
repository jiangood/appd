//! Project files: a Project's Configuration as one YAML file, written by
//! Export and read by Import.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::yaml::{YamlEntry, YamlKind, YamlValue, write_scalar};
use crate::{AppdError, ExecutionTarget, Id, Key, Project, Service, Variables, validate};

/// A Project's Configuration as a Project file, so it can move between
/// machines. It has no ids, sort order or favourite. Secrets keep their
/// values, so the file holds them in plain text.
///
/// A document read from YAML is validated with the editors' rules, so
/// [`ProjectLibrary::import_project`](crate::ProjectLibrary::import_project)
/// only fails on what changed since: a name that became taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectDocument {
    name: Key,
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
    pub key: Key,
    /// Absolute path of the directory the command runs in.
    pub working_directory: String,
    pub command_line: String,
    pub port: Option<u16>,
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
            execution_target: project.execution_target.clone(),
            variables: project.variables.clone(),
            services: project
                .services
                .iter()
                .map(|service| DocumentService {
                    key: service.key.clone(),
                    working_directory: service.working_directory.clone(),
                    command_line: service.command_line.clone(),
                    port: service.port,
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
    pub fn name(&self) -> &Key {
        &self.name
    }

    /// Where the Project's Services run; a file read from YAML is on this
    /// machine, and an import's review may point it elsewhere.
    pub fn execution_target(&self) -> &ExecutionTarget {
        &self.execution_target
    }

    /// Runs the import on another Execution Target. Validated on import.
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
        let mut lines = vec![format!("name: {}", write_scalar(self.name.as_str()))];
        lines.extend(variable_lines(&self.variables, ""));
        if !self.services.is_empty() {
            lines.push("services:".into());
            for service in &self.services {
                lines.push(format!("  {}:", write_scalar(service.key.as_str())));
                lines.push(format!("    command: {}", write_scalar(&service.command_line)));
                if let Some(run_before) = &service.run_before {
                    lines.push(format!("    run_before: {}", write_scalar(run_before)));
                }
                if let Some(restart_time) = &service.restart_time {
                    lines.push(format!("    restart_time: {}", write_scalar(restart_time)));
                }
                lines.push(format!("    working_dir: {}", write_scalar(&service.working_directory)));
                if let Some(port) = service.port {
                    lines.push("    ports:".into());
                    lines.push(format!("      - {}", write_scalar(&port.to_string())));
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
        let name = file.required("name", |raw| Ok(Key::new(raw)?))?;
        let execution_target = ExecutionTarget::ThisMachine;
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
        Ok(ProjectDocument { name, execution_target, variables, services, profiles, active_profile })
    }
}

/// A layer's `environment:` and `secrets:` lines, both name → value.
fn variable_lines(variables: &Variables, indent: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let plain: Vec<(&String, &String)> =
        variables.values.iter().filter(|(name, _)| !variables.secret_names.contains(name)).collect();
    if !plain.is_empty() {
        lines.push(format!("{indent}environment:"));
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
    let working_directory = fields.required("working_dir", |raw| Ok(validate::working_directory(raw)?))?;
    let command_line =
        fields.command_line()?.ok_or_else(|| fields.error(ProjectFileProblem::Missing, "command", fields.line))?;
    let port = read_port(&mut fields)?;
    let service = DocumentService {
        key,
        working_directory,
        command_line,
        port,
        is_excluded_from_start_all: !fields.boolean("start_all")?.unwrap_or(true),
        run_before: fields.optional("run_before", |raw| Ok(validate::optional_text(Some(raw))))?.flatten(),
        restart_time: fields.optional("restart_time", |raw| Ok(validate::restart_time(Some(raw))?))?.flatten(),
        dependencies: Vec::new(),
        variables: read_variables(&mut fields)?,
    };
    let dependencies = read_dependencies(&mut fields)?;
    fields.finish()?;
    Ok((service, dependencies))
}

/// A Service's Port, from Compose-style `ports`.
fn read_port(fields: &mut Fields) -> Result<Option<u16>, AppdError> {
    let Some(entry) = fields.entry("ports") else { return Ok(None) };
    let items: Vec<&YamlValue> = match &entry.value.kind {
        YamlKind::Null => Vec::new(),
        YamlKind::Sequence(items) => items.iter().collect(),
        YamlKind::Scalar(_) | YamlKind::Mapping(_) => {
            return Err(fields.error(ProjectFileProblem::Expected(ValueKind::List), "ports", entry.line));
        }
    };
    let mut ports = Vec::new();
    for item in items {
        let YamlKind::Scalar(raw) = &item.kind else {
            return Err(fields.error(ProjectFileProblem::Expected(ValueKind::Text), "ports", item.line));
        };
        let port = compose_port(raw).map_err(|problem| fields.error(problem, "ports", item.line))?;
        ports.push(port);
    }
    if ports.len() > 1 {
        return Err(fields.error(ProjectFileProblem::MultiplePorts, "ports", entry.line));
    }
    Ok(ports.pop())
}

/// One port in Compose's short syntax: `3000`, `3000:3000`,
/// `127.0.0.1:3000:3000`, optionally with `/tcp`. appd runs directly on
/// the host, so a different published and listening port can't be expressed.
fn compose_port(raw: &str) -> Result<u16, ProjectFileProblem> {
    let text = raw.trim();
    let text = match text.strip_suffix("/tcp") {
        Some(port) => port,
        None if text.contains('/') => return Err(ProjectFileProblem::UnsupportedPortMapping(raw.to_string())),
        None => text,
    };
    let parts: Vec<&str> = text.split(':').collect();
    let port_text = match parts.as_slice() {
        [port] => *port,
        [host, container] if host == container => *container,
        [_, host, container] if host == container => *container,
        _ => return Err(ProjectFileProblem::UnsupportedPortMapping(raw.to_string())),
    };
    if port_text.is_empty() || port_text.contains('-') {
        return Err(ProjectFileProblem::UnsupportedPortMapping(raw.to_string()));
    }
    let port = port_text.parse::<i64>().map_err(|_| ProjectFileProblem::Expected(ValueKind::Number))?;
    validate::port(Some(port)).map_err(ProjectFileProblem::from).map(|port| port.unwrap_or_default())
}

/// A `depends_on` list, or Compose's mapping form with a `condition`.
fn read_dependencies(fields: &mut Fields) -> Result<Vec<DependencyItem>, AppdError> {
    let Some(entry) = fields.entry("depends_on") else { return Ok(Vec::new()) };
    match &entry.value.kind {
        YamlKind::Null => Ok(Vec::new()),
        YamlKind::Sequence(items) => items
            .iter()
            .map(|item| match &item.kind {
                YamlKind::Scalar(raw) => Ok((raw.clone(), item.line)),
                _ => Err(fields.error(ProjectFileProblem::Expected(ValueKind::Text), "depends_on", item.line)),
            })
            .collect(),
        YamlKind::Mapping(dependencies) => {
            let mut list = Vec::new();
            for dependency in dependencies {
                match &dependency.value.kind {
                    YamlKind::Null => {}
                    YamlKind::Mapping(options) => {
                        for option in options {
                            let field = [
                                fields.field.clone(),
                                vec!["depends_on".into(), dependency.key.clone(), option.key.clone()],
                            ]
                            .concat();
                            if option.key != "condition" {
                                return Err(AppdError::InvalidProjectFile {
                                    problem: ProjectFileProblem::UnknownField,
                                    field,
                                    line: Some(option.line),
                                });
                            }
                            let YamlKind::Scalar(condition) = &option.value.kind else {
                                return Err(AppdError::InvalidProjectFile {
                                    problem: ProjectFileProblem::Expected(ValueKind::Text),
                                    field,
                                    line: Some(option.line),
                                });
                            };
                            if !matches!(
                                condition.as_str(),
                                "service_started" | "service_healthy" | "service_completed_successfully"
                            ) {
                                return Err(AppdError::InvalidProjectFile {
                                    problem: ProjectFileProblem::UnknownCondition(condition.clone()),
                                    field,
                                    line: Some(option.line),
                                });
                            }
                        }
                    }
                    _ => {
                        return Err(fields.error(
                            ProjectFileProblem::Expected(ValueKind::Mapping),
                            "depends_on",
                            dependency.line,
                        ));
                    }
                }
                list.push((dependency.key.clone(), dependency.line));
            }
            Ok(list)
        }
        YamlKind::Scalar(_) => {
            Err(fields.error(ProjectFileProblem::Expected(ValueKind::List), "depends_on", entry.line))
        }
    }
}

/// Turns the `depends_on` Keys into Dependencies, rejecting unknown Keys and
/// cycles as the Service editor does. Repeated Keys are dropped.
fn resolve_dependencies(lists: &[Vec<DependencyItem>], services: &mut [DocumentService]) -> Result<(), AppdError> {
    // A scratch Project to reuse the editor's cycle check.
    let mut project = Project::new(Key::new("scratch")?, 0);
    project.services = services
        .iter()
        .map(|service| Service {
            id: Id::new(),
            key: service.key.clone(),
            working_directory: service.working_directory.clone(),
            command_line: service.command_line.clone(),
            environment: BTreeMap::new(),
            secret_names: Vec::new(),
            dependencies: Vec::new(),
            is_excluded_from_start_all: false,
            port: None,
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

/// A layer's `environment` and `secrets`.
fn read_variables(fields: &mut Fields) -> Result<Variables, AppdError> {
    let mut values = BTreeMap::new();
    let mut secret_names: Vec<String> = Vec::new();
    let environment = fields.entry("environment");
    let secrets = fields.entry("secrets");
    if let Some(entry) = environment {
        read_environment(fields, entry, &mut values)?;
    }
    if let Some(entry) = secrets {
        read_secrets(fields, entry, &mut values, &mut secret_names)?;
    }
    secret_names.sort();
    Ok(Variables { values, secret_names })
}

/// `environment` as a mapping (`NAME: value`) or Compose's list form
/// (`- NAME=value`).
fn read_environment(
    fields: &Fields,
    entry: &YamlEntry,
    values: &mut BTreeMap<String, String>,
) -> Result<(), AppdError> {
    let entry_field = [fields.field.clone(), vec![entry.key.clone()]].concat();
    match &entry.value.kind {
        YamlKind::Null => Ok(()),
        YamlKind::Mapping(entries) => {
            for variable in entries {
                let field = [entry_field.clone(), vec![variable.key.clone()]].concat();
                let name = variable.key.clone();
                if !validate::is_valid_variable_name(&name) {
                    return Err(AppdError::InvalidProjectFile {
                        problem: AppdError::InvalidEnvironmentVariableName(name).into(),
                        field,
                        line: Some(variable.line),
                    });
                }
                if values.contains_key(&name) {
                    return Err(AppdError::InvalidProjectFile {
                        problem: AppdError::DuplicateVariableName(name).into(),
                        field,
                        line: Some(variable.line),
                    });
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
                values.insert(name, value);
            }
            Ok(())
        }
        YamlKind::Sequence(items) => {
            for item in items {
                let YamlKind::Scalar(raw) = &item.kind else {
                    return Err(AppdError::InvalidProjectFile {
                        problem: ProjectFileProblem::Expected(ValueKind::Text),
                        field: entry_field,
                        line: Some(item.line),
                    });
                };
                let Some((name, value)) = raw.split_once('=') else {
                    return Err(AppdError::InvalidProjectFile {
                        problem: ProjectFileProblem::ExpectedAssignment,
                        field: entry_field,
                        line: Some(item.line),
                    });
                };
                let name = name.trim().to_string();
                let field = [entry_field.clone(), vec![name.clone()]].concat();
                if !validate::is_valid_variable_name(&name) {
                    return Err(AppdError::InvalidProjectFile {
                        problem: AppdError::InvalidEnvironmentVariableName(name).into(),
                        field,
                        line: Some(item.line),
                    });
                }
                if values.contains_key(&name) {
                    return Err(AppdError::InvalidProjectFile {
                        problem: AppdError::DuplicateVariableName(name).into(),
                        field,
                        line: Some(item.line),
                    });
                }
                values.insert(name, value.to_string());
            }
            Ok(())
        }
        YamlKind::Scalar(_) => Err(AppdError::InvalidProjectFile {
            problem: ProjectFileProblem::Expected(ValueKind::Mapping),
            field: entry_field,
            line: Some(entry.line),
        }),
    }
}

/// `secrets` as a mapping of names to values.
fn read_secrets(
    fields: &Fields,
    entry: &YamlEntry,
    values: &mut BTreeMap<String, String>,
    secret_names: &mut Vec<String>,
) -> Result<(), AppdError> {
    let entry_field = [fields.field.clone(), vec![entry.key.clone()]].concat();
    let entries = match &entry.value.kind {
        YamlKind::Null => return Ok(()),
        YamlKind::Mapping(entries) => entries,
        YamlKind::Scalar(_) | YamlKind::Sequence(_) => {
            return Err(AppdError::InvalidProjectFile {
                problem: ProjectFileProblem::Expected(ValueKind::Mapping),
                field: entry_field,
                line: Some(entry.line),
            });
        }
    };
    for variable in entries {
        let field = [entry_field.clone(), vec![variable.key.clone()]].concat();
        let name = variable.key.clone();
        if !validate::is_valid_variable_name(&name) {
            return Err(AppdError::InvalidProjectFile {
                problem: AppdError::InvalidEnvironmentVariableName(name).into(),
                field,
                line: Some(variable.line),
            });
        }
        if values.contains_key(&name) {
            return Err(AppdError::InvalidProjectFile {
                problem: AppdError::DuplicateVariableName(name).into(),
                field,
                line: Some(variable.line),
            });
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
        values.insert(name.clone(), value);
        secret_names.push(name);
    }
    Ok(())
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

    /// `command` as one string or Compose's list form.
    fn command_line(&mut self) -> Result<Option<String>, AppdError> {
        let Some(entry) = self.entry("command") else { return Ok(None) };
        let parts = match &entry.value.kind {
            YamlKind::Scalar(raw) => vec![raw.clone()],
            YamlKind::Sequence(items) => {
                let mut parts = Vec::new();
                for item in items {
                    let YamlKind::Scalar(raw) = &item.kind else {
                        return Err(self.error(ProjectFileProblem::Expected(ValueKind::Text), "command", item.line));
                    };
                    parts.push(raw.clone());
                }
                parts
            }
            YamlKind::Null | YamlKind::Mapping(_) => {
                return Err(self.error(ProjectFileProblem::Expected(ValueKind::Text), "command", entry.line));
            }
        };
        let command = if matches!(&entry.value.kind, YamlKind::Scalar(_)) {
            validate::command_line(&parts[0])
        } else {
            validate::command_line_from_parts(&parts)
        };
        command.map(Some).map_err(|error| self.error(ProjectFileProblem::from(error), "command", entry.line))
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
    /// A Compose-style environment list item that isn't `NAME=value`.
    ExpectedAssignment,
    /// More than one entry under `ports`; appd Services have one Port.
    MultiplePorts,
    /// A `ports` entry that publishes to a different port, or UDP, which
    /// appd can't express for a process running directly on this machine.
    UnsupportedPortMapping(String),
    /// A `depends_on` mapping condition other than Compose's three.
    UnknownCondition(String),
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
            ExpectedAssignment => "Expected NAME=value.".into(),
            MultiplePorts => "A Service has one Port, but this list has more than one.".into(),
            UnsupportedPortMapping(raw) => {
                format!("“{raw}” can't be used: appd runs on this machine and doesn't map ports.")
            }
            UnknownCondition(condition) => format!(
                "appd doesn't know the condition “{condition}”. Use service_started, service_healthy or service_completed_successfully."
            ),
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
        let library = ProjectLibrary::open(root.path()).unwrap();
        let project = library.add_project(Key::new("app").unwrap(), vec![], Origin::Cli).unwrap();
        (root, library, project.id)
    }

    #[test]
    fn restart_time_round_trips_through_yaml_and_is_omitted_when_unset() {
        let (_root, library, project_id) = library_with_project();
        let mut web = NewService::new(Key::new("web").unwrap(), "pnpm dev");
        web.restart_time = Some("03:00".into());
        library.add_service(project_id, web, vec![], vec![], Origin::Cli).unwrap();
        let api = NewService::new(Key::new("api").unwrap(), "uvicorn app:app");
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
    fn reads_compose_style_fields_and_writes_them_back() {
        let work = if cfg!(windows) { r"C:\work\web" } else { "/work/web" };
        let work = write_scalar(work);
        let text = format!(
            "\
name: a
environment:
  - LOG_LEVEL=debug
services:
  web:
    command: [uvicorn, \"app:app\", --port, \"8000\"]
    working_dir: {work}
    ports:
      - \"8000:8000\"
    environment:
      - DEBUG=1
      - EMPTY=
    depends_on:
      api:
        condition: service_healthy
  api:
    command: sleep 1
    working_dir: {work}
    ports: [\"127.0.0.1:9000:9000/tcp\"]
"
        );
        let document = ProjectDocument::from_yaml(&text).unwrap();
        assert_eq!(document.name().as_str(), "a");
        assert_eq!(document.variables().values.get("LOG_LEVEL").map(String::as_str), Some("debug"));
        let web = &document.services()[0];
        assert_eq!(web.command_line, "uvicorn app:app --port 8000");
        assert_eq!(web.working_directory, if cfg!(windows) { r"C:\work\web" } else { "/work/web" });
        assert_eq!(web.port, Some(8000));
        assert_eq!(web.variables.values.get("DEBUG").map(String::as_str), Some("1"));
        assert_eq!(web.variables.values.get("EMPTY").map(String::as_str), Some(""));
        assert_eq!(web.dependencies, [Key::new("api").unwrap()]);
        assert_eq!(document.services()[1].port, Some(9000));

        let yaml = document.to_yaml();
        assert!(yaml.starts_with("name: a\n"), "{yaml}");
        assert!(!yaml.contains("path:"), "{yaml}");
        assert!(yaml.contains("environment:\n"), "{yaml}");
        assert!(yaml.contains(&format!("working_dir: {work}\n")), "{yaml}");
        assert!(yaml.contains("    ports:\n      - \"8000\"\n"), "{yaml}");
        assert_eq!(ProjectDocument::from_yaml(&yaml).unwrap(), document);
    }

    #[test]
    fn old_fields_and_bad_ports_are_rejected() {
        let work = write_scalar(if cfg!(windows) { r"C:\work" } else { "/work" });
        let base = format!("name: a\n{work}\n");
        let yaml = |body: &str| format!("name: a\n{body}");
        for (body, field) in [("key: a\n", "key"), ("path: /a\n", "path"), ("variables:\n  DEBUG: 1\n", "variables")] {
            let error = ProjectDocument::from_yaml(&yaml(body)).unwrap_err();
            assert!(
                matches!(error, AppdError::InvalidProjectFile { problem: ProjectFileProblem::UnknownField, .. }),
                "{body}: {error:?}"
            );
            let AppdError::InvalidProjectFile { field: found, .. } = error else { unreachable!() };
            assert_eq!(found, [field]);
        }
        let _ = base;

        let error = ProjectDocument::from_yaml(&yaml(&format!(
            "services:\n  web:\n    command: x\n    working_dir: {work}\n    ports: [\"9000:8000\"]\n"
        )))
        .unwrap_err();
        match error {
            AppdError::InvalidProjectFile { problem, field, line } => {
                assert_eq!(field, ["services", "web", "ports"]);
                assert_eq!(line, Some(6));
                assert!(matches!(problem, ProjectFileProblem::UnsupportedPortMapping(_)));
            }
            other => panic!("unexpected error: {other:?}"),
        }

        for old in ["    cwd: /work\n", "    port: 8000\n"] {
            let body = format!("name: a\nservices:\n  web:\n    command: x\n    working_dir: {work}\n{old}");
            let error = ProjectDocument::from_yaml(&body).unwrap_err();
            assert!(
                matches!(error, AppdError::InvalidProjectFile { problem: ProjectFileProblem::UnknownField, .. }),
                "{old}: {error:?}"
            );
        }

        let error = ProjectDocument::from_yaml(&format!(
            "name: a\nservices:\n  web:\n    command: x\n    working_dir: {work}\n    environment: [DEBUG]\n"
        ))
        .unwrap_err();
        assert!(matches!(error, AppdError::InvalidProjectFile { problem: ProjectFileProblem::ExpectedAssignment, .. }));
    }

    #[test]
    fn an_invalid_restart_time_names_the_field_and_line() {
        let work = write_scalar(if cfg!(windows) { r"C:\work" } else { "/work" });
        let text = format!(
            "name: a\nservices:\n  web:\n    command: x\n    working_dir: {work}\n    restart_time: \"25:00\"\n"
        );
        let error = ProjectDocument::from_yaml(&text).unwrap_err();
        match error {
            AppdError::InvalidProjectFile { problem, field, line } => {
                assert_eq!(line, Some(6));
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
