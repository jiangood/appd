//! Earlier storage layouts are refused with a clear error and left untouched.

mod common;

use engine::{AppLibrary, AppdError};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/swift-schema-1");

#[test]
fn refuses_earlier_project_storage_and_leaves_it_untouched() {
    let root = tempfile::tempdir().unwrap();
    let projects = root.path().join("projects");
    std::fs::create_dir(&projects).unwrap();
    for entry in std::fs::read_dir(std::path::Path::new(FIXTURE).join("projects")).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), projects.join(entry.file_name())).unwrap();
    }

    let error = match AppLibrary::open(root.path()) {
        Ok(_) => panic!("older storage must be refused"),
        Err(error) => error,
    };
    assert!(matches!(error, AppdError::LegacySchemaVersion { version: 1, .. }), "{error:?}");
    assert!(!root.path().join("config.json").exists());
    assert!(projects.join("CB62D167-59CC-426A-9C05-BAC3C869DBCA.json").exists());
    assert!(projects.join("9F3CFC25-646B-4CD8-B1DA-F06DD3CE2C28.json").exists());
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
