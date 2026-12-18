//! The Project library: Projects, Services, persistence and events.

mod common;

use common::{Fixture, key};
use engine::{
    AppdError, Id, NewService, Origin, ProjectChanges, ProjectLibrary, ProjectLibraryEvent, ServiceChanges,
    VariableInput,
};

fn web(command_line: &str) -> NewService {
    let mut service = NewService::new(key("web"), command_line);
    service.working_directory = if cfg!(windows) { r"C:\work\web".into() } else { "/work/web".into() };
    service
}

fn work() -> String {
    if cfg!(windows) { r"C:\work".into() } else { "/work".into() }
}

#[test]
fn starts_empty() {
    assert!(Fixture::new().library().projects().is_empty());
}

#[test]
fn adds_a_project_named_by_its_key_and_persists_it() {
    let fixture = Fixture::new();
    let project = fixture.library().add_project(key("my-saas"), vec![], Origin::MainWindow).unwrap();

    assert_eq!(project.name, key("my-saas"));
    assert!(project.services.is_empty());
    assert!(!project.is_favorite);

    let json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.project_file(project.id)).unwrap()).unwrap();
    assert_eq!(json["schemaVersion"], 1);
    assert_eq!(json["project"]["name"], "my-saas");
}

#[test]
fn reloads_exactly_what_was_saved() {
    let fixture = Fixture::new();
    let library = fixture.library();
    let project = library.add_project(key("app"), vec![], Origin::MainWindow).unwrap();
    let mut service = NewService::new(key("web"), "pnpm dev");
    service.working_directory = work();
    library
        .add_service(project.id, service, VariableInput::plain_all([("PORT", "3000")]), vec![], Origin::MainWindow)
        .unwrap();
    library
        .edit_project(project.id, ProjectChanges { is_favorite: Some(true), ..Default::default() }, Origin::MenuBar)
        .unwrap();

    assert_eq!(fixture.library().projects(), library.projects());
}

#[test]
fn adds_a_project_together_with_its_reviewed_services_in_one_save() {
    let fixture = Fixture::new();
    let mut web = NewService::new(key("web"), "pnpm run dev --port $PORT");
    web.working_directory = if cfg!(windows) { r"C:\work\apps\web".into() } else { "/work/apps/web".into() };
    web.port = Some(5173);
    let mut postgres = NewService::new(key("postgres"), "docker compose up postgres");
    postgres.working_directory = work();
    postgres.port = Some(5432);

    let project = fixture.library().add_project(key("shop"), vec![web, postgres], Origin::MainWindow).unwrap();

    let keys: Vec<&str> = project.services.iter().map(|service| service.key.as_str()).collect();
    assert_eq!(keys, ["web", "postgres"]);
    assert_eq!(
        project.services[0].working_directory,
        if cfg!(windows) { r"C:\work\apps\web" } else { "/work/apps/web" }
    );
    assert_eq!(project.services[1].port, Some(5432));
    assert_eq!(fixture.library().projects(), [project]);
}

#[test]
fn a_project_whose_services_are_invalid_is_not_added_at_all() {
    let fixture = Fixture::new();
    let library = fixture.library();
    let services = vec![web("pnpm dev"), NewService::new(key("web"), "pnpm start")];
    assert!(library.add_project(key("shop"), services, Origin::MainWindow).is_err());
    assert!(library.projects().is_empty());
    assert!(fixture.library().projects().is_empty());
}

#[test]
fn adds_several_services_at_once_all_or_none() {
    let fixture = Fixture::new();
    let library = fixture.library();
    let project = library.add_project(key("app"), vec![], Origin::MainWindow).unwrap();
    library
        .add_service(project.id, NewService::new(key("api"), "make api"), vec![], vec![], Origin::MainWindow)
        .unwrap();

    assert_eq!(
        library.add_services(
            vec![web("pnpm dev"), NewService::new(key("api"), "uv run api")],
            project.id,
            Origin::MainWindow
        ),
        Err(AppdError::DuplicateServiceKey { key: key("api"), project_id: project.id })
    );
    assert_eq!(library.project(project.id).unwrap().services.len(), 1);

    let added = library.add_services(vec![web("pnpm dev")], project.id, Origin::MainWindow).unwrap();
    assert_eq!(added.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(), ["web"]);
}

#[test]
fn assigns_increasing_sort_orders_and_lists_projects_in_that_order() {
    let library = Fixture::new().library();
    let b = library.add_project(key("b"), vec![], Origin::MainWindow).unwrap();
    let a = library.add_project(key("a"), vec![], Origin::MainWindow).unwrap();
    assert!(b.sort_order < a.sort_order);
    assert_eq!(library.projects().iter().map(|p| p.id).collect::<Vec<_>>(), [b.id, a.id]);
}

#[test]
fn a_mirror_takes_projects_as_given_and_announces_what_changed() {
    let library = Fixture::new().library();
    let one = library.add_project(key("one"), vec![], Origin::MainWindow).unwrap();
    let two = library.add_project(key("two"), vec![], Origin::MainWindow).unwrap();
    let mirror = ProjectLibrary::mirror();
    let mut events = mirror.events();

    mirror.replace_projects(vec![one.clone(), two.clone()], Origin::MainWindow);
    let mut renamed = two.clone();
    renamed.name = key("three");
    mirror.replace_projects(vec![renamed.clone()], Origin::MainWindow);

    let mut announced = Vec::new();
    while let Ok(event) = events.try_recv() {
        announced.push(match event {
            ProjectLibraryEvent::ProjectAdded { project, .. } => format!("added {}", project.name),
            ProjectLibraryEvent::ProjectUpdated { project, .. } => format!("updated {}", project.name),
            ProjectLibraryEvent::ProjectRemoved { id, .. } => {
                format!("removed {}", if id == one.id { "One" } else { "?" })
            }
        });
    }
    assert_eq!(announced, ["added one", "added two", "updated three", "removed One"]);
    assert_eq!(mirror.projects(), [renamed]);
}

#[test]
fn reload_takes_in_what_another_library_saved_and_announces_it() {
    let fixture = Fixture::new();
    let app = fixture.library();
    let other = fixture.library();
    let kept = app.add_project(key("kept"), vec![], Origin::MainWindow).unwrap();
    let gone = app.add_project(key("gone"), vec![], Origin::MainWindow).unwrap();
    other.reload(Origin::Cli).unwrap();
    let mut events = app.events();

    let added = other.add_project(key("new"), vec![], Origin::Cli).unwrap();
    let service = other.add_service(kept.id, web("pnpm dev"), vec![], vec![], Origin::Cli).unwrap();
    other.remove_project(gone.id, Origin::Cli).unwrap();
    assert!(events.try_recv().is_err());

    app.reload(Origin::Cli).unwrap();
    let mut announced = Vec::new();
    while let Ok(event) = events.try_recv() {
        announced.push(match event {
            ProjectLibraryEvent::ProjectAdded { project, origin: Origin::Cli } => format!("added {}", project.name),
            ProjectLibraryEvent::ProjectUpdated { project, origin: Origin::Cli } => {
                format!("updated {} with {}", project.name, project.services.len())
            }
            ProjectLibraryEvent::ProjectRemoved { id, origin: Origin::Cli } if id == gone.id => "removed gone".into(),
            other => panic!("unexpected {other:?}"),
        });
    }
    announced.sort();
    assert_eq!(announced, ["added new", "removed gone", "updated kept with 1"]);
    assert_eq!(app.project(added.id).unwrap(), added);
    assert_eq!(app.service(service.id).unwrap().1, service);
}

#[test]
fn project_names_are_unique_app_wide() {
    let library = Fixture::new().library();
    library.add_project(key("app"), vec![], Origin::MainWindow).unwrap();
    let two = library.add_project(key("two"), vec![], Origin::MainWindow).unwrap();

    assert_eq!(
        library.add_project(key("app"), vec![], Origin::MainWindow),
        Err(AppdError::DuplicateProjectKey(key("app")))
    );
    assert_eq!(
        library.edit_project(
            two.id,
            ProjectChanges { key: Some(key("app")), ..Default::default() },
            Origin::MainWindow
        ),
        Err(AppdError::DuplicateProjectKey(key("app")))
    );
}

#[test]
fn editing_a_project_can_keep_its_own_name_and_free_up_an_old_one() {
    let library = Fixture::new().library();
    let project = library.add_project(key("app"), vec![], Origin::MainWindow).unwrap();
    let edited = library
        .edit_project(
            project.id,
            ProjectChanges { key: Some(key("app")), is_favorite: Some(true), ..Default::default() },
            Origin::MainWindow,
        )
        .unwrap();
    assert_eq!(edited.name, key("app"));
    assert!(edited.is_favorite);
    let renamed = library
        .edit_project(
            project.id,
            ProjectChanges { key: Some(key("renamed")), ..Default::default() },
            Origin::MainWindow,
        )
        .unwrap();
    assert_eq!(renamed.name, key("renamed"));
    assert!(library.add_project(key("app"), vec![], Origin::MainWindow).is_ok());
}

#[test]
fn free_project_names_count_up() {
    let library = Fixture::new().library();
    assert_eq!(library.free_project_key(&key("app")), key("app"));
    library.add_project(key("app"), vec![], Origin::MainWindow).unwrap();
    library.add_project(key("app-2"), vec![], Origin::MainWindow).unwrap();
    assert_eq!(library.free_project_key(&key("app")), key("app-3"));
}

#[test]
fn adds_edits_and_removes_services() {
    let fixture = Fixture::new();
    let library = fixture.library();
    let project = library.add_project(key("app"), vec![], Origin::MainWindow).unwrap();
    let api = library.add_service(project.id, web("  pnpm dev\n"), vec![], vec![], Origin::MainWindow).unwrap();
    assert_eq!(api.command_line, "pnpm dev");
    assert_eq!(api.working_directory, if cfg!(windows) { r"C:\work\web" } else { "/work/web" });

    let edited = library
        .edit_service(
            api.id,
            ServiceChanges {
                key: Some(key("worker")),
                command_line: Some("pnpm start".into()),
                variables: Some(VariableInput::plain_all([("DEBUG", "1")])),
                ..Default::default()
            },
            Origin::MainWindow,
        )
        .unwrap();
    assert_eq!(edited.key, key("worker"));
    assert_eq!(edited.environment.get("DEBUG").map(String::as_str), Some("1"));
    assert_eq!(fixture.library().project(project.id).unwrap().services, [edited]);

    library.remove_service(api.id, Origin::MainWindow).unwrap();
    assert!(fixture.library().project(project.id).unwrap().services.is_empty());
    assert_eq!(library.remove_service(api.id, Origin::MainWindow), Err(AppdError::ServiceNotFound(api.id)));
}

#[test]
fn edits_and_clears_port() {
    let library = Fixture::new().library();
    let project = library.add_project(key("app"), vec![], Origin::MainWindow).unwrap();
    let service = library.add_service(project.id, web("pnpm dev"), vec![], vec![], Origin::MainWindow).unwrap();
    let edited = library
        .edit_service(service.id, ServiceChanges { port: Some(Some(5173)), ..Default::default() }, Origin::MainWindow)
        .unwrap();
    assert_eq!(edited.port, Some(5173));
    let cleared = library
        .edit_service(service.id, ServiceChanges { port: Some(None), ..Default::default() }, Origin::MainWindow)
        .unwrap();
    assert_eq!(cleared.port, None);
    assert_eq!(
        library.edit_service(
            service.id,
            ServiceChanges { port: Some(Some(0)), ..Default::default() },
            Origin::MainWindow
        ),
        Err(AppdError::InvalidPort(0))
    );
}

#[test]
fn rejects_relative_and_empty_working_directories_and_absolute_ones_are_normalized() {
    let library = Fixture::new().library();
    let project = library.add_project(key("app"), vec![], Origin::MainWindow).unwrap();
    for raw in ["", ".", "web", "../shared"] {
        let mut service = web("pnpm dev");
        service.working_directory = raw.into();
        assert_eq!(
            library.add_service(project.id, service, vec![], vec![], Origin::MainWindow),
            Err(AppdError::InvalidWorkingDirectory(raw.into()))
        );
    }
    let mut service = web("pnpm dev");
    service.working_directory = if cfg!(windows) { r"c:\Work\app\..\web\".into() } else { "/work/app/../web/".into() };
    let added = library.add_service(project.id, service, vec![], vec![], Origin::MainWindow).unwrap();
    assert_eq!(added.working_directory, if cfg!(windows) { r"C:\Work\web" } else { "/work/web" });
}

#[test]
fn service_keys_are_unique_per_project_not_app_wide() {
    let library = Fixture::new().library();
    let one = library.add_project(key("one"), vec![], Origin::MainWindow).unwrap();
    let two = library.add_project(key("two"), vec![], Origin::MainWindow).unwrap();
    library.add_service(one.id, web("pnpm dev"), vec![], vec![], Origin::MainWindow).unwrap();
    library.add_service(two.id, web("pnpm dev"), vec![], vec![], Origin::MainWindow).unwrap();
    let api = library
        .add_service(one.id, NewService::new(key("api"), "make api"), vec![], vec![], Origin::MainWindow)
        .unwrap();

    let duplicate = Some(AppdError::DuplicateServiceKey { key: key("web"), project_id: one.id });
    assert_eq!(library.add_service(one.id, web("pnpm dev"), vec![], vec![], Origin::MainWindow).err(), duplicate);
    assert_eq!(
        library
            .edit_service(api.id, ServiceChanges { key: Some(key("web")), ..Default::default() }, Origin::MainWindow)
            .err(),
        duplicate
    );
}

#[test]
fn rejects_an_empty_command_line_and_invalid_variable_names() {
    let library = Fixture::new().library();
    let project = library.add_project(key("app"), vec![], Origin::MainWindow).unwrap();
    assert_eq!(
        library.add_service(project.id, web(" \n"), vec![], vec![], Origin::MainWindow),
        Err(AppdError::EmptyCommandLine)
    );
    for name in ["", "1PORT", "MY-VAR", "MY VAR", "ÉTÉ"] {
        assert_eq!(
            library.add_service(
                project.id,
                web("pnpm dev"),
                VariableInput::plain_all([(name, "x"), ("_OK_1", "y")]),
                vec![],
                Origin::MainWindow
            ),
            Err(AppdError::InvalidEnvironmentVariableName(name.into()))
        );
    }
}

#[test]
fn removes_a_project_and_its_file() {
    let fixture = Fixture::new();
    let library = fixture.library();
    let project = library.add_project(key("app"), vec![], Origin::MainWindow).unwrap();
    library.remove_project(project.id, Origin::MainWindow).unwrap();
    assert!(library.projects().is_empty());
    assert!(!fixture.project_file(project.id).exists());
    assert_eq!(library.remove_project(project.id, Origin::MainWindow), Err(AppdError::ProjectNotFound(project.id)));
    let missing = Id::new();
    assert_eq!(library.remove_service(missing, Origin::MainWindow), Err(AppdError::ServiceNotFound(missing)));
}

#[test]
fn broadcasts_every_change_with_its_origin() {
    let library = Fixture::new().library();
    let mut events = library.events();
    let project = library.add_project(key("app"), vec![], Origin::MainWindow).unwrap();
    let service = library.add_service(project.id, web("pnpm dev"), vec![], vec![], Origin::MenuBar).unwrap();
    library.remove_project(project.id, Origin::MenuBar).unwrap();

    assert_eq!(
        events.try_recv(),
        Ok(ProjectLibraryEvent::ProjectAdded { project: project.clone(), origin: Origin::MainWindow })
    );
    match events.try_recv() {
        Ok(ProjectLibraryEvent::ProjectUpdated { project: updated, origin: Origin::MenuBar }) => {
            assert_eq!(updated.services, [service]);
        }
        other => panic!("expected projectUpdated from the menu bar, got {other:?}"),
    }
    assert_eq!(events.try_recv(), Ok(ProjectLibraryEvent::ProjectRemoved { id: project.id, origin: Origin::MenuBar }));
}

#[test]
fn subscribe_returns_the_current_projects_with_the_stream() {
    let library = Fixture::new().library();
    let existing = library.add_project(key("a"), vec![], Origin::MainWindow).unwrap();
    let (projects, mut events) = library.subscribe();
    let added = library.add_project(key("b"), vec![], Origin::MenuBar).unwrap();
    assert_eq!(projects, [existing]);
    assert_eq!(events.try_recv(), Ok(ProjectLibraryEvent::ProjectAdded { project: added, origin: Origin::MenuBar }));
}

#[test]
fn a_damaged_file_is_moved_aside_and_reported_and_the_other_projects_still_load() {
    let fixture = Fixture::new();
    let good = fixture.library().add_project(key("good"), vec![], Origin::MainWindow).unwrap();
    let damaged = fixture.write_project_file(&format!("{}.json", Id::new()), "not json");
    let path = damaged.to_string_lossy().into_owned();
    let library = fixture.library();
    assert_eq!(library.projects().iter().map(|p| p.id).collect::<Vec<_>>(), [good.id]);
    assert_eq!(
        library.unreadable_files(),
        [engine::UnreadableProjectFile {
            path: path.clone(),
            moved_to: Some(format!("{path}.unreadable")),
            error: AppdError::PersistenceFailed {
                path: path.clone(),
                reason: "It is damaged: it isn’t valid JSON.".into()
            },
        }]
    );
    assert!(!damaged.exists());
}

#[test]
fn a_services_run_before_is_trimmed_and_cleared_when_blank() {
    let fixture = Fixture::new();
    let library = fixture.library();
    let project = library.add_project(key("app"), vec![], Origin::MainWindow).unwrap();
    let mut api = NewService::new(key("api"), "uvicorn app:app");
    api.run_before = Some("   ".into());
    let api = library.add_service(project.id, api, vec![], vec![], Origin::MainWindow).unwrap();
    assert_eq!(api.run_before, None);
    let edit = |changes: ServiceChanges| library.edit_service(api.id, changes, Origin::MainWindow).unwrap();
    let edited = edit(ServiceChanges { run_before: Some(Some(" nvm use \n".into())), ..Default::default() });
    assert_eq!(edited.run_before.as_deref(), Some("nvm use"));
    let edited = edit(ServiceChanges { run_before: Some(Some(String::new())), ..Default::default() });
    assert_eq!(edited.run_before, None);
}
