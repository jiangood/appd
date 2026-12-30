//! The App library: Apps, persistence in config.json and events.

mod common;

use common::{Fixture, key, some_project_path};
use engine::{AppChanges, AppLibrary, AppLibraryEvent, AppdError, LibrarySnapshot, NewApp, Origin, VariableInput};

fn web(command_line: &str) -> NewApp {
    NewApp::new(key("web"), command_line)
}

#[test]
fn opens_empty_with_no_config_and_persists_apps_in_config_json() {
    let fixture = Fixture::new();
    assert!(fixture.library().apps().is_empty());
    let library = fixture.library();
    let app = library.add_app(web("pnpm dev"), vec![], vec![], Origin::MainWindow).unwrap();
    assert_eq!(app.key, key("web"));

    let json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.path().join("config.json")).unwrap()).unwrap();
    assert_eq!(json["schemaVersion"], 4);
    assert_eq!(json["apps"][0]["key"], "web");
    assert!(json.get("projects").is_none());
}

#[test]
fn saves_and_reloads_apps_with_environment() {
    let fixture = Fixture::new();
    let library = fixture.library();
    let app = library
        .add_app(web("  pnpm dev\n"), VariableInput::plain_all([("PORT", "3000")]), vec![], Origin::MainWindow)
        .unwrap();
    assert_eq!(app.command_line, "pnpm dev");
    assert_eq!(app.environment.get("PORT").map(String::as_str), Some("3000"));
    assert_eq!(fixture.library().apps(), library.apps());
}

#[test]
fn app_keys_are_unique_and_can_be_renamed() {
    let library = Fixture::new().library();
    let one = library.add_app(web("one"), vec![], vec![], Origin::MainWindow).unwrap();
    assert_eq!(
        library.add_app(web("two"), vec![], vec![], Origin::MainWindow),
        Err(AppdError::DuplicateAppKey { key: key("web") })
    );
    let renamed = library
        .edit_app(one.id, AppChanges { key: Some(key("renamed")), ..Default::default() }, Origin::MainWindow)
        .unwrap();
    assert_eq!(renamed.key, key("renamed"));
    assert!(library.add_app(web("three"), vec![], vec![], Origin::MainWindow).is_ok());
}

#[test]
fn edits_and_removes_apps() {
    let library = Fixture::new().library();
    let app = library.add_app(web("pnpm dev"), vec![], vec![], Origin::MainWindow).unwrap();
    let edited = library
        .edit_app(
            app.id,
            AppChanges {
                command_line: Some("pnpm dev --host".into()),
                variables: Some(vec![VariableInput::plain("MODE", "dev")]),
                port: Some(Some(3000)),
                ..Default::default()
            },
            Origin::MainWindow,
        )
        .unwrap();
    assert_eq!(edited.command_line, "pnpm dev --host");
    assert_eq!(edited.environment.get("MODE").map(String::as_str), Some("dev"));
    assert_eq!(edited.port, Some(3000));

    library.remove_app(app.id, Origin::MainWindow).unwrap();
    assert!(library.apps().is_empty());
    assert_eq!(library.remove_app(app.id, Origin::MainWindow), Err(AppdError::AppNotFound(app.id)));
}

#[test]
fn rejects_relative_working_directories() {
    let library = Fixture::new().library();
    for raw in ["", ".", "web", "../shared"] {
        let mut app = NewApp::new(key("web"), "pnpm dev");
        app.working_directory = raw.into();
        assert_eq!(
            library.add_app(app, vec![], vec![], Origin::MainWindow),
            Err(AppdError::InvalidWorkingDirectory(raw.into()))
        );
    }
}

#[test]
fn adds_reviewed_apps_in_one_save_and_rejects_bad_batches() {
    let fixture = Fixture::new();
    let library = fixture.library();
    let mut api = NewApp::new(key("api"), "uvicorn app:app");
    api.working_directory = std::env::current_dir().unwrap().to_string_lossy().into_owned();
    let mut db = NewApp::new(key("db"), "postgres -D .data");
    db.working_directory = api.working_directory.clone();
    db.port = Some(5432);
    let added = library.add_apps(vec![api, db], Origin::MainWindow).unwrap();
    assert_eq!(added.iter().map(|app| app.key.as_str()).collect::<Vec<_>>(), ["api", "db"]);
    assert_eq!(fixture.library().apps(), library.apps());

    let mut bad = NewApp::new(key("bad"), "true");
    bad.working_directory = "relative".into();
    assert!(library.add_apps(vec![bad], Origin::MainWindow).is_err());
    assert_eq!(library.apps().len(), 2);
}

#[test]
fn mirror_takes_snapshots_and_announces_changes() {
    let fixture = Fixture::new();
    let library = fixture.library();
    let one = library.add_app(web("one"), vec![], vec![], Origin::MainWindow).unwrap();
    let mirror = AppLibrary::mirror();
    mirror.replace_library(library.snapshot(), Origin::MainWindow);
    assert_eq!(mirror.apps().as_slice(), std::slice::from_ref(&one));
    let mut renamed = one.clone();
    renamed.key = key("renamed");
    let snapshot = LibrarySnapshot { apps: vec![renamed] };
    mirror.replace_library(snapshot, Origin::MainWindow);
    assert_eq!(mirror.apps()[0].key, key("renamed"));
}

#[test]
fn broadcasts_app_changes_and_subscribes_to_snapshots() {
    let library = Fixture::new().library();
    let app = library.add_app(web("pnpm dev"), vec![], vec![], Origin::MainWindow).unwrap();
    let (snapshot, mut events) = library.subscribe();
    assert_eq!(snapshot.apps.as_slice(), std::slice::from_ref(&app));
    let updated = library
        .edit_app(
            app.id,
            AppChanges { command_line: Some("pnpm dev --host".into()), ..Default::default() },
            Origin::MenuBar,
        )
        .unwrap();
    assert_eq!(events.try_recv(), Ok(AppLibraryEvent::AppUpdated { app: updated, origin: Origin::MenuBar }));
    library.remove_app(app.id, Origin::Cli).unwrap();
    assert_eq!(events.try_recv(), Ok(AppLibraryEvent::AppRemoved { id: app.id, origin: Origin::Cli }));
}

#[test]
fn damaged_config_is_moved_aside_and_reported() {
    let fixture = Fixture::new();
    let path = fixture.path().join("config.json");
    std::fs::write(&path, "not json").unwrap();
    let library = fixture.library();
    assert!(library.apps().is_empty());
    assert_eq!(library.unreadable_files().len(), 1);
    assert!(!path.exists());
    assert!(fixture.path().join("config.json.unreadable").exists());
}

#[test]
fn reads_manual_from_an_earlier_config_and_drops_it_on_save() {
    let fixture = Fixture::new();
    let path = fixture.path().join("config.json");
    let folder = some_project_path("web");
    let config = serde_json::json!({
        "schemaVersion": 4,
        "apps": [{
            "id": "6F9A2C1E-0000-4000-8000-000000000001",
            "key": "web",
            "workingDirectory": folder,
            "commandLine": "pnpm dev",
            "environment": {},
            "manual": true
        }]
    });
    std::fs::write(&path, config.to_string()).unwrap();
    let library = AppLibrary::open(fixture.path()).unwrap();
    let app = library.apps().into_iter().next().unwrap();
    assert_eq!(app.key, key("web"));
    library
        .edit_app(
            app.id,
            AppChanges { command_line: Some("pnpm dev --host".into()), ..Default::default() },
            Origin::MainWindow,
        )
        .unwrap();
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(saved["apps"][0].get("manual").is_none());
    assert_eq!(fixture.library().apps()[0].command_line, "pnpm dev --host");
}

#[test]
fn settings_in_config_json_are_kept_when_apps_change() {
    let fixture = Fixture::new();
    let root = fixture.path().to_path_buf();
    engine::write_settings(&root, serde_json::json!({ "appearance": "dark" })).unwrap();
    let library = AppLibrary::open(&root).unwrap();
    library.add_app(web("pnpm dev"), vec![], vec![], Origin::MainWindow).unwrap();
    assert_eq!(engine::read_settings(&root).unwrap(), Some(serde_json::json!({ "appearance": "dark" })));
}

#[test]
fn saving_an_apps_environment_reloads_it() {
    let fixture = Fixture::new();
    let library = fixture.library();
    let app = library.add_app(web("pnpm dev"), vec![], vec![], Origin::MainWindow).unwrap();
    library
        .edit_app(
            app.id,
            AppChanges { variables: Some(vec![VariableInput::plain("MODE", "dev")]), ..Default::default() },
            Origin::MainWindow,
        )
        .unwrap();
    let reloaded = fixture.library();
    assert_eq!(reloaded.app(app.id).unwrap().environment.get("MODE").map(String::as_str), Some("dev"));
}

#[test]
fn refuses_configs_from_older_schema_versions() {
    let fixture = Fixture::new();
    let path = fixture.path().join("config.json");
    std::fs::write(&path, r#"{"schemaVersion":3,"apps":[],"environment":{},"profiles":[]}"#).unwrap();
    assert!(matches!(AppLibrary::open(fixture.path()), Err(AppdError::LegacySchemaVersion { version: 3, .. })));
    assert!(path.exists());
}
