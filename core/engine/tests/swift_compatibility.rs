//! Storage from appd 0.9 and 0.10 (one schema-1 file per Project) is converted
//! into the current `config.json` on first launch, leaving the old files alone.

mod common;

use engine::{AppLibrary, AppdError, Id, Origin};
use serde_json::Value;

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/swift-schema-1");

fn copy_fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let projects = root.path().join("projects");
    std::fs::create_dir(&projects).unwrap();
    for entry in std::fs::read_dir(std::path::Path::new(FIXTURE).join("projects")).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), projects.join(entry.file_name())).unwrap();
    }
    root
}

fn id(raw: &str) -> Id {
    raw.parse().unwrap()
}

#[test]
fn converts_earlier_project_storage_into_config_json_and_leaves_the_files_untouched() {
    let root = copy_fixture();
    let library = AppLibrary::open(root.path()).unwrap();

    assert!(library.unreadable_files().is_empty());
    let apps = library.apps();
    assert_eq!(apps.iter().map(|app| app.key.as_str()).collect::<Vec<_>>(), ["postgres", "api", "storybook"]);

    let [postgres, api, storybook] = &apps[..] else { panic!("three apps") };
    assert_eq!(postgres.port, Some(5432));
    assert_eq!(postgres.environment.get("NODE_ENV").map(String::as_str), Some("test"));
    assert_eq!(api.working_directory, "api");
    assert_eq!(api.command_line, "uv run fastapi dev --port $PORT");
    assert_eq!(api.dependencies, [id("8FFA5F47-7751-48CA-8D79-9C351DD48018")]);
    assert_eq!(api.environment.get("DEBUG").map(String::as_str), Some("1"));
    assert_eq!(api.environment.get("NODE_ENV").map(String::as_str), Some("test"));
    assert_eq!(storybook.port, None);
    assert_eq!(storybook.dependencies, [id("E852EF9F-3371-4B3F-8BA3-61DC7ADF142C")]);

    let config: Value = serde_json::from_slice(&std::fs::read(root.path().join("config.json")).unwrap()).unwrap();
    assert_eq!(config["schemaVersion"], 4);
    assert_eq!(config["apps"].as_array().unwrap().len(), 3);
    assert!(config["apps"].as_array().unwrap().iter().all(|app| app.get("manual").is_none()));
    assert!(config.get("profiles").is_none());
    assert!(config.get("environment").is_none());

    assert!(root.path().join("projects/9F3CFC25-646B-4CD8-B1DA-F06DD3CE2C28.json").exists());
    assert!(root.path().join("projects/CB62D167-59CC-426A-9C05-BAC3C869DBCA.json").exists());
}

#[test]
fn converts_into_an_empty_config_json_written_by_an_earlier_failed_launch() {
    let root = copy_fixture();
    std::fs::write(
        root.path().join("config.json"),
        r#"{"schemaVersion":4,"apps":[],"settings":{"appearance":"dark"}}"#,
    )
    .unwrap();
    let library = AppLibrary::open(root.path()).unwrap();
    assert_eq!(library.apps().len(), 3);
    assert_eq!(engine::read_settings(root.path()).unwrap(), Some(serde_json::json!({"appearance": "dark"})));
}

#[test]
fn does_not_import_the_projects_again_after_the_apps_are_removed() {
    let root = copy_fixture();
    let library = AppLibrary::open(root.path()).unwrap();
    for app in library.apps() {
        library.remove_app(app.id, Origin::MainWindow).unwrap();
    }
    let reopened = AppLibrary::open(root.path()).unwrap();
    assert!(reopened.apps().is_empty());
}

#[test]
fn refuses_schema_2_and_schema_3_config_json() {
    for version in [2, 3] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.json");
        let old = format!(r#"{{"schemaVersion":{version},"apps":[],"profiles":[]}}"#);
        std::fs::write(&path, &old).unwrap();
        let result = AppLibrary::open(root.path());
        assert!(
            matches!(
                result,
                Err(AppdError::LegacySchemaVersion { version: v, .. }) if v == version
            ),
            "schema {version}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), old);
    }
}

#[test]
fn accepts_a_current_schema_4_config() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("config.json");
    std::fs::write(&path, r#"{"schemaVersion":4,"apps":[]}"#).unwrap();
    let library = AppLibrary::open(root.path()).unwrap();
    assert!(library.apps().is_empty());
}
