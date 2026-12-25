//! The core migrates the storage of earlier (Swift) versions of appd into the
//! one `config.json`, without losing a Project's Apps.

mod common;

use std::path::Path;

use engine::{AppChanges, AppLibrary, Id, Origin};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/swift-schema-1");

fn copy_fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("projects")).unwrap();
    for entry in std::fs::read_dir(Path::new(FIXTURE).join("projects")).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), root.path().join("projects").join(entry.file_name())).unwrap();
    }
    root
}

fn id(raw: &str) -> Id {
    raw.parse().unwrap()
}

#[test]
fn migrates_legacy_projects_into_one_config_json() {
    let root = copy_fixture();
    let library = AppLibrary::open(root.path()).unwrap();
    assert!(library.unreadable_files().is_empty());

    let apps = library.apps();
    assert_eq!(apps.iter().map(|app| app.key.as_str()).collect::<Vec<_>>(), ["postgres", "api", "storybook"]);
    let postgres = &apps[0];
    assert_eq!(postgres.id, id("8FFA5F47-7751-48CA-8D79-9C351DD48018"));
    assert_eq!(postgres.port, Some(5432));
    let api = &apps[1];
    assert_eq!(api.key.as_str(), "api");
    assert_eq!(api.working_directory, "api");
    assert_eq!(api.command_line, "uv run fastapi dev --port $PORT");
    assert_eq!(api.dependencies, [postgres.id]);
    assert_eq!(api.environment.secret_names, ["STRIPE_KEY"]);
    assert_eq!(api.environment.values.get("DEBUG").map(String::as_str), Some("1"));
    assert_eq!(apps[2].port, None);
    assert!(apps[2].manual);
    assert_eq!(apps[2].dependencies, [api.id]);

    assert_eq!(library.environment().secret_names, ["DB_PASSWORD"]);
    assert_eq!(
        library.profiles().iter().map(|profile| profile.name.as_str()).collect::<Vec<_>>(),
        ["Testing", "Development"]
    );
    assert_eq!(library.active_profile().unwrap().name, "Testing");

    let text = std::fs::read_to_string(root.path().join("config.json")).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["schemaVersion"], 3);
    assert_eq!(json["apps"].as_array().unwrap().len(), 3);
}

#[test]
fn a_change_writes_config_json_and_keeps_legacy_files_untouched() {
    let root = copy_fixture();
    let library = AppLibrary::open(root.path()).unwrap();
    let api = library.apps().into_iter().find(|app| app.key.as_str() == "api").unwrap();
    library
        .edit_app(
            api.id,
            AppChanges { command_line: Some("uv run fastapi dev".into()), ..Default::default() },
            Origin::MainWindow,
        )
        .unwrap();
    let reloaded = AppLibrary::open(root.path()).unwrap();
    assert_eq!(reloaded.app(api.id).unwrap().command_line, "uv run fastapi dev");
    // The old files remain for a downgrade, but config.json is the source now.
    assert!(root.path().join("projects/CB62D167-59CC-426A-9C05-BAC3C869DBCA.json").exists());
}

#[test]
fn keeps_duplicate_app_keys_distinct_when_flattening_projects() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("projects");
    std::fs::create_dir(&folder).unwrap();
    for (name, sort_order) in [("a", 0), ("b", 1)] {
        let text = format!(
            r#"{{"schemaVersion":1,"project":{{"id":"{}","key":"{}","sortOrder":{},"name":"{}","services":[{{"id":"{}","key":"web","workingDirectory":"/tmp","commandLine":"true","environment":{{}}}}]}}}}"#,
            Id::new(),
            name,
            sort_order,
            name,
            Id::new(),
        );
        std::fs::write(folder.join(format!("{name}.json")), text).unwrap();
    }
    let library = AppLibrary::open(root.path()).unwrap();
    assert_eq!(library.apps().iter().map(|app| app.key.as_str()).collect::<Vec<_>>(), ["web", "web-2"]);
}
