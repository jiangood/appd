//! Project files: writing, reading with errors that name the line and field,
//! and importing into the library (Replace / Keep both).

mod common;

use common::{Fixture, key};
use engine::{
    AppdError, ExecutionTarget, KeyClash, NewService, Origin, Project, ProjectChanges, ProjectDocument,
    ProjectFileProblem, ProjectLibrary, ServiceChanges, ValueKind, VariableInput,
};

/// A platform-absolute path under a test home folder.
fn home_path(rest: &str) -> String {
    if cfg!(windows) { format!(r"C:\Users\test\{}", rest.replace('/', r"\")) } else { format!("/home/test/{rest}") }
}

/// A Project using every field the file has: Services with Dependencies,
/// variables and Secrets on every layer, two Profiles, one active.
fn make_full_project(library: &ProjectLibrary) -> Project {
    let root = home_path("Code/my-saas");
    let api_dir = home_path("Code/my-saas/api");
    let web_dir = home_path("Code/my-saas/web");
    let project = library.add_project(key("my-saas"), vec![], Origin::MainWindow).unwrap();
    let changes = ProjectChanges {
        is_favorite: Some(true),
        variables: Some(vec![
            VariableInput::plain("LOG_LEVEL", "debug"),
            VariableInput::secret("SENTRY_DSN", "https://sentry.example/1"),
        ]),
        ..Default::default()
    };
    library.edit_project(project.id, changes, Origin::MainWindow).unwrap();
    let mut database = NewService::new(key("database"), "docker compose up postgres");
    database.working_directory = root.clone();
    database.port = Some(5432);
    let database = library.add_service(project.id, database, vec![], vec![], Origin::MainWindow).unwrap();
    let mut api = NewService::new(key("api"), "uv run fastapi dev --port $PORT");
    api.working_directory = api_dir.clone();
    api.port = Some(8000);
    let api = library
        .add_service(
            project.id,
            api,
            vec![
                VariableInput::plain("DATABASE_URL", "postgres://localhost:5432/app"),
                VariableInput::secret("STRIPE_KEY", "sk_test_123"),
            ],
            vec![database.id],
            Origin::MainWindow,
        )
        .unwrap();
    let mut worker = NewService::new(key("jobs"), "celery -A app worker");
    worker.working_directory = api_dir;
    worker.run_before = Some("source ./env.sh\nexport QUEUE=default".into());
    worker.is_excluded_from_start_all = true;
    library.add_service(project.id, worker, vec![], vec![], Origin::MainWindow).unwrap();
    let mut web = NewService::new(key("web"), "pnpm dev");
    web.working_directory = web_dir;
    web.is_excluded_from_start_all = true;
    web.port = Some(3000);
    web.restart_time = Some("03:00".into());
    library.add_service(project.id, web, vec![], vec![api.id], Origin::MainWindow).unwrap();
    let development = library
        .add_profile(
            project.id,
            "Development",
            vec![VariableInput::plain("NODE_ENV", "development")],
            Origin::MainWindow,
        )
        .unwrap();
    library.add_profile(project.id, "Testing", vec![], Origin::MainWindow).unwrap();
    library.set_active_profile(Some(development.id), project.id, Origin::MainWindow).unwrap();
    library.project(project.id).unwrap()
}

#[test]
fn writes_every_field_with_compose_names_and_secrets_with_their_values() {
    let fixture = Fixture::new();
    let project = make_full_project(&fixture.library());
    let root = home_path("Code/my-saas");
    let api_dir = home_path("Code/my-saas/api");
    let web_dir = home_path("Code/my-saas/web");

    let yaml = ProjectDocument::from(&project).to_yaml();

    assert_eq!(
        yaml,
        format!(
            "\
name: my-saas
environment:
  LOG_LEVEL: debug
secrets:
  SENTRY_DSN: https://sentry.example/1
services:
  database:
    command: docker compose up postgres
    working_dir: {root}
    ports:
      - \"5432\"
  api:
    command: uv run fastapi dev --port $PORT
    working_dir: {api_dir}
    ports:
      - \"8000\"
    depends_on:
      - database
    environment:
      DATABASE_URL: postgres://localhost:5432/app
    secrets:
      STRIPE_KEY: sk_test_123
  jobs:
    command: celery -A app worker
    run_before: \"source ./env.sh\\nexport QUEUE=default\"
    working_dir: {api_dir}
    start_all: false
  web:
    command: pnpm dev
    restart_time: \"03:00\"
    working_dir: {web_dir}
    ports:
      - \"3000\"
    start_all: false
    depends_on:
      - api
profiles:
  Development:
    environment:
      NODE_ENV: development
  Testing: {{}}
active_profile: Development
"
        )
    );
}

#[test]
fn export_import_export_gives_the_same_file_and_the_same_project_but_for_identity() {
    let fixture = Fixture::new();
    let original = make_full_project(&fixture.library());
    let exported = ProjectDocument::from(&original).to_yaml();

    let other_root = tempfile::tempdir().unwrap();
    let other = ProjectLibrary::open(other_root.path()).unwrap();
    let imported =
        other.import_project(&ProjectDocument::from_yaml(&exported).unwrap(), None, Origin::MainWindow).unwrap();

    assert_eq!(ProjectDocument::from(&imported).to_yaml(), exported);
    assert_ne!(imported.id, original.id);
    assert!(!imported.is_favorite);
    assert_eq!(ProjectDocument::from(&imported), ProjectDocument::from(&original));
    let api = imported.services.iter().find(|service| service.key.as_str() == "api").unwrap();
    assert_eq!(api.secret_names, ["STRIPE_KEY"]);
    assert_eq!(api.environment.get("STRIPE_KEY").map(String::as_str), Some("sk_test_123"));
    assert_eq!(imported.active_profile().map(|profile| profile.name.as_str()), Some("Development"));
    let dependency_keys: Vec<Vec<&str>> = imported
        .services
        .iter()
        .map(|service| {
            service.dependencies.iter().filter_map(|id| imported.service(*id)).map(|s| s.key.as_str()).collect()
        })
        .collect();
    assert_eq!(dependency_keys, [vec![], vec!["database"], vec![], vec!["api"]]);
}

#[test]
fn reads_a_hand_written_file_like_the_specs_example() {
    let work = home_path("Code/my-saas");
    let api_dir = home_path("Code/my-saas/api");
    let web_dir = home_path("Code/my-saas/web");
    let yaml = format!(
        r#"# Written by hand.
name: my-saas

services:
  web:
    command: pnpm dev   # the Vite app
    run_before: nvm use
    restart_time: "23:45"
    working_dir: {web_dir}
    ports: ["3000"]
  api:
    command: 'uvicorn app:app'
    working_dir: {api_dir}
    ports: [8000]
    depends_on: [database, database]
    environment:
      DEBUG: true
      EMPTY:
  database:
    command: docker compose up postgres
    working_dir: {work}
"#
    );
    let document = ProjectDocument::from_yaml(&yaml).unwrap();

    assert_eq!(document.name().as_str(), "my-saas");
    let services = document.services();
    assert_eq!(services.iter().map(|service| service.key.as_str()).collect::<Vec<_>>(), ["web", "api", "database"]);
    assert_eq!(services[0].working_directory, web_dir);
    assert_eq!(services[0].port, Some(3000));
    assert_eq!(services[0].run_before.as_deref(), Some("nvm use"));
    assert_eq!(services[0].restart_time.as_deref(), Some("23:45"));
    assert_eq!(services[1].restart_time, None);
    assert_eq!(services[1].dependencies, [key("database")]);
    assert_eq!(
        services[1].variables.values,
        [("DEBUG".to_string(), "true".to_string()), ("EMPTY".to_string(), String::new())].into()
    );
    assert!(document.profiles().is_empty());
}

#[test]
fn rejects_an_invalid_file_naming_the_line_and_field() {
    use AppdError as E;
    use ProjectFileProblem as P;
    let invalid = |error: AppdError| P::Invalid(Box::new(error));
    let work = home_path("work");
    let cases: Vec<(String, P, &[&str], Option<usize>)> = vec![
        ("name: a\nkey: b\n".into(), P::UnknownField, &["key"], Some(2)),
        ("name: a\npath: /a\n".into(), P::UnknownField, &["path"], Some(2)),
        (
            "name: a\nenvironment:\n  9LIVES: x\n".into(),
            invalid(E::InvalidEnvironmentVariableName("9LIVES".into())),
            &["environment", "9LIVES"],
            Some(3),
        ),
        ("name: a\nsecrets:\n  - TOKEN\n".into(), P::Expected(ValueKind::Mapping), &["secrets"], Some(2)),
        (
            "name: a\nprofiles:\n  Dev: {}\nactive_profile: Prod\n".into(),
            P::UnknownProfile("Prod".into()),
            &["active_profile"],
            Some(4),
        ),
        (
            format!("name: a\nservices:\n  web:\n    command: x\n    working_dir: {work}\n    ports: [\"70000\"]\n"),
            invalid(E::InvalidPort(70000)),
            &["services", "web", "ports"],
            Some(6),
        ),
        (
            format!("name: a\nservices:\n  web:\n    command: x\n    working_dir: {work}\n    ports: [auto]\n"),
            P::Expected(ValueKind::Number),
            &["services", "web", "ports"],
            Some(6),
        ),
        (
            "name: a\nservices:\n  web:\n    command: x\n    working_dir: relative\n".to_string(),
            invalid(E::InvalidWorkingDirectory("relative".into())),
            &["services", "web", "working_dir"],
            Some(5),
        ),
        (
            format!("name: a\nservices:\n  web:\n    command: x\n    working_dir: {work}\n    start_all: no\n"),
            P::Expected(ValueKind::Boolean),
            &["services", "web", "start_all"],
            Some(6),
        ),
        (
            format!(
                "name: a\nservices:\n  web:\n    command: x\n    working_dir: {work}\n    depends_on:\n      - db\n"
            ),
            P::UnknownDependency("db".into()),
            &["services", "web", "depends_on"],
            Some(7),
        ),
        (
            format!("name: a\nservices:\n  web:\n    command: x\n    working_dir: {work}\n    cwd: web\n"),
            P::UnknownField,
            &["services", "web", "cwd"],
            Some(6),
        ),
        (
            format!("name: a\nservices:\n  web:\n    command: x\n    working_dir: {work}\n    name: Web\n"),
            P::UnknownField,
            &["services", "web", "name"],
            Some(6),
        ),
        (
            format!(
                "name: a\nservices:\n  web:\n    command: x\n    working_dir: {work}\n    url: http://localhost:3000\n"
            ),
            P::UnknownField,
            &["services", "web", "url"],
            Some(6),
        ),
        ("name: A\nname: B\n".into(), P::Duplicate, &["name"], Some(2)),
    ];
    for (yaml, problem, field, line) in cases {
        let expected =
            AppdError::InvalidProjectFile { problem, field: field.iter().map(|f| f.to_string()).collect(), line };
        assert_eq!(ProjectDocument::from_yaml(&yaml), Err(expected), "{yaml}");
    }
    // Missing working_dir is reported at the Service.
    let missing = ProjectDocument::from_yaml("name: a\nservices:\n  web:\n    command: x\n").unwrap_err();
    assert!(matches!(
        missing,
        AppdError::InvalidProjectFile { problem: ProjectFileProblem::Missing, field, line: Some(3) }
            if field == ["services", "web", "working_dir"]
    ));
    // A cycle between dependencies.
    let cycle = ProjectDocument::from_yaml(&format!(
        "name: a\nservices:\n  web:\n    command: x\n    working_dir: {work}\n    depends_on: [api]\n  api:\n    command: y\n    working_dir: {work}\n    depends_on: [web]\n"
    ))
    .unwrap_err();
    assert!(matches!(
        cycle,
        AppdError::InvalidProjectFile { problem: ProjectFileProblem::Invalid(error), field, line: Some(10) }
            if *error == E::DependencyCycle(vec![key("api"), key("web"), key("api")])
                && field == ["services", "api", "depends_on"]
    ));
}

#[test]
fn says_where_the_problem_is_in_its_message() {
    let error = AppdError::InvalidProjectFile {
        problem: ProjectFileProblem::Invalid(Box::new(AppdError::InvalidPort(70000))),
        field: vec!["services".into(), "web".into(), "ports".into()],
        line: Some(8),
    };
    assert_eq!(
        error.message(),
        "Line 8, services › web › ports: 70000 is not a valid port. Use a number from 1 to 65535."
    );
}

// MARK: Importing

#[test]
fn importing_a_name_that_is_taken_changes_nothing_unless_told_what_to_do() {
    let fixture = Fixture::new();
    let library = fixture.library();
    let existing = make_full_project(&library);
    let document = ProjectDocument::from_yaml(&ProjectDocument::from(&existing).to_yaml()).unwrap();

    assert_eq!(
        library.import_project(&document, None, Origin::MainWindow),
        Err(AppdError::DuplicateProjectKey(key("my-saas")))
    );
    assert_eq!(library.projects(), [existing]);
}

#[test]
fn keep_both_adds_the_import_under_the_next_free_name() {
    let fixture = Fixture::new();
    let library = fixture.library();
    let existing = make_full_project(&library);
    library.add_project(key("my-saas-2"), vec![], Origin::MainWindow).unwrap();

    let imported = library
        .import_project(&ProjectDocument::from(&existing), Some(KeyClash::KeepBoth), Origin::MainWindow)
        .unwrap();

    assert_eq!(imported.name, key("my-saas-3"));
    assert_ne!(imported.id, existing.id);
    assert_eq!(library.project(existing.id), Ok(existing));
    assert_eq!(library.projects().len(), 3);
}

#[test]
fn replace_keeps_the_projects_identity_and_matching_services_and_profiles() {
    let fixture = Fixture::new();
    let library = fixture.library();
    let existing = make_full_project(&library);
    let api = existing.services.iter().find(|service| service.key.as_str() == "api").unwrap().clone();
    let web = existing.services.iter().find(|service| service.key.as_str() == "web").unwrap().clone();
    let changes = ServiceChanges {
        variables: Some(vec![VariableInput::secret("SESSION_SECRET", "s3cret")]),
        ..Default::default()
    };
    library.edit_service(web.id, changes, Origin::MainWindow).unwrap();

    let work = home_path("Code/my-saas");
    let web_dir = home_path("Code/my-saas/web");
    // The file drops `web` and the Project's Secret and adds a Service.
    let yaml = ProjectDocument::from(&existing)
        .to_yaml()
        .replace("secrets:\n  SENTRY_DSN: https://sentry.example/1\n", "")
        .replace(
            &format!(
                "  web:\n    command: pnpm dev\n    restart_time: \"03:00\"\n    working_dir: {web_dir}\n    ports:\n      - \"3000\"\n    start_all: false\n    depends_on:\n      - api\n"
            ),
            &format!("  worker:\n    command: uv run worker\n    working_dir: {work}\n"),
        );
    let replaced = library
        .import_project(&ProjectDocument::from_yaml(&yaml).unwrap(), Some(KeyClash::Replace), Origin::MainWindow)
        .unwrap();

    assert_eq!(replaced.id, existing.id);
    assert_eq!(replaced.sort_order, existing.sort_order);
    assert!(replaced.is_favorite);
    assert_eq!(replaced.name, key("my-saas"));
    let keys: Vec<&str> = replaced.services.iter().map(|service| service.key.as_str()).collect();
    assert_eq!(keys, ["database", "api", "jobs", "worker"]);
    assert_eq!(replaced.services[1].id, api.id);
    let profile_ids = |project: &Project| project.profiles.iter().map(|profile| profile.id).collect::<Vec<_>>();
    assert_eq!(profile_ids(&replaced), profile_ids(&existing));
    assert_eq!(replaced.active_profile_id, existing.active_profile_id);
    assert_eq!(replaced.services[1].environment.get("STRIPE_KEY").map(String::as_str), Some("sk_test_123"));
    assert_eq!(library.projects(), std::slice::from_ref(&replaced));
    assert_eq!(fixture.library().projects(), [replaced]);
}

#[test]
fn a_project_on_a_wsl_target_exports_without_a_path() {
    let fixture = Fixture::new();
    let wsl = ExecutionTarget::Wsl { distro: "Ubuntu-24.04".into() };
    let project = fixture.library().add_project_on(wsl, key("shop"), vec![], Origin::MainWindow).unwrap();

    let text = ProjectDocument::from(&project).to_yaml();

    assert_eq!(text, "name: shop\n");
}
