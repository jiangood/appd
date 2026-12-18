//! The core reads and writes the storage of earlier (Swift) versions of
//! appd: updating must not lose a Project.

mod common;

use std::path::Path;

use common::key;
use engine::{Id, Origin, ProjectChanges, ProjectLibrary, ServiceChanges, VariableInput};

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
fn loads_every_field_the_swift_core_wrote() {
    let root = copy_fixture();
    let library = ProjectLibrary::open(root.path()).unwrap();

    assert!(library.unreadable_files().is_empty());
    let projects = library.projects();
    assert_eq!(projects.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["acme-shop", "empty"]);

    let shop = &projects[0];
    assert_eq!(shop.id, id("CB62D167-59CC-426A-9C05-BAC3C869DBCA"));
    assert_eq!(shop.name.as_str(), "acme-shop");
    assert!(shop.is_favorite);
    assert_eq!(shop.variables.values.get("NODE_ENV").map(String::as_str), Some("development"));
    assert_eq!(shop.variables.secret_names, ["DB_PASSWORD"]);
    assert_eq!(shop.active_profile().unwrap().name, "Testing");
    assert_eq!(shop.profiles.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Testing", "Development"]);
    assert_eq!(shop.profiles[0].variables.secret_names, ["TOKEN"]);

    let [postgres, api, storybook] = &shop.services[..] else { panic!("three services") };
    assert_eq!(postgres.port, Some(5432));
    assert_eq!(api.key.as_str(), "api");
    assert_eq!(api.working_directory, "api");
    assert_eq!(api.command_line, "uv run fastapi dev --port $PORT");
    assert_eq!(api.dependencies, [postgres.id]);
    assert_eq!(api.secret_names, ["STRIPE_KEY"]);
    assert_eq!(api.environment.get("DEBUG").map(String::as_str), Some("1"));
    assert_eq!(storybook.port, None);
    assert!(storybook.is_excluded_from_start_all);
    assert_eq!(storybook.dependencies, [api.id]);
}

#[test]
fn rewriting_a_swift_file_keeps_every_field_the_format_still_has() {
    let root = copy_fixture();
    let library = ProjectLibrary::open(root.path()).unwrap();
    let shop_id = id("CB62D167-59CC-426A-9C05-BAC3C869DBCA");
    let file = root.path().join("projects/CB62D167-59CC-426A-9C05-BAC3C869DBCA.json");
    let original: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let mut expected = original;
    // Fields that are gone: the Project's display name becomes its Key's
    // `name`, and the path, URL, service display names and `portCanChange`
    // are dropped on rewriting.
    let project = expected["project"].as_object_mut().unwrap();
    let key_value = project.remove("key").unwrap();
    project.insert("name".into(), key_value);
    project.remove("path");
    for service in project["services"].as_array_mut().unwrap() {
        let service = service.as_object_mut().unwrap();
        service.remove("name");
        service.remove("url");
        service.remove("portCanChange");
    }

    // A change and its undo rewrite the file.
    library
        .edit_project(shop_id, ProjectChanges { is_favorite: Some(false), ..Default::default() }, Origin::MainWindow)
        .unwrap();
    library
        .edit_project(shop_id, ProjectChanges { is_favorite: Some(true), ..Default::default() }, Origin::MainWindow)
        .unwrap();

    let rewritten: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(rewritten, expected, "same fields, same uppercase ids, omitted optionals still omitted");
    let text = std::fs::read_to_string(&file).unwrap();
    let keys: Vec<&str> = text.lines().filter_map(|line| line.trim().strip_prefix('"')?.split('"').next()).collect();
    assert_eq!(&keys[..2], ["project", "activeProfileID"], "keys are sorted, like the Swift files");
}

#[test]
fn new_ids_are_written_uppercase_in_file_names() {
    let root = tempfile::tempdir().unwrap();
    let library = ProjectLibrary::open(root.path()).unwrap();
    let project = library.add_project(key("app"), vec![], Origin::MainWindow).unwrap();
    let service = library
        .add_service(project.id, engine::NewService::new(key("web"), "true"), vec![], vec![], Origin::MainWindow)
        .unwrap();
    library
        .edit_service(
            service.id,
            ServiceChanges { variables: Some(vec![VariableInput::secret("TOKEN", "x")]), ..Default::default() },
            Origin::MainWindow,
        )
        .unwrap();

    let name = std::fs::read_dir(root.path().join("projects")).unwrap().next().unwrap().unwrap().file_name();
    let name = name.to_string_lossy();
    assert_eq!(name, name.to_uppercase().replace(".JSON", ".json"));
}
