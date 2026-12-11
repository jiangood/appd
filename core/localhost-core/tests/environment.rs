//! Project variables, Environment Profiles and Secrets in the library. What
//! a started Service sees, and "Restart to apply", are in `runs.rs`.

mod common;

use common::{Fixture, key};
use localhost_core::{
    LocalhostError, NewService, Origin, ProfileChanges, Project, ProjectChanges, ProjectLibrary, Service,
    ServiceChanges, VariableInput, Variables,
};

struct Setup {
    fixture: Fixture,
    library: ProjectLibrary,
    project: Project,
}

impl Setup {
    fn new() -> Setup {
        let fixture = Fixture::new();
        let library = fixture.library();
        let project = library.add_project("App", key("app"), "/tmp/app", vec![], Origin::MainWindow).unwrap();
        Setup { fixture, library, project }
    }

    fn service(&self, variables: Vec<VariableInput>) -> Service {
        self.library
            .add_service(
                self.project.id,
                NewService::new("Web", key("web"), "true"),
                variables,
                vec![],
                Origin::MainWindow,
            )
            .unwrap()
    }

    fn edit_variables(&self, service: &Service, variables: Vec<VariableInput>) -> Result<Service, LocalhostError> {
        self.library.edit_service(
            service.id,
            ServiceChanges { variables: Some(variables), ..Default::default() },
            Origin::MainWindow,
        )
    }
}

// MARK: Profiles

#[test]
fn profiles_have_unique_names_and_removing_the_active_one_leaves_none_active() {
    let setup = Setup::new();
    let library = &setup.library;
    let development = library.add_profile(setup.project.id, "Development", vec![], Origin::MainWindow).unwrap();
    let testing = library.add_profile(setup.project.id, "Testing", vec![], Origin::MainWindow).unwrap();
    assert_eq!(
        library.edit_profile(
            testing.id,
            ProfileChanges { name: Some("Development".into()), ..Default::default() },
            Origin::MainWindow
        ),
        Err(LocalhostError::DuplicateProfileName("Development".into()))
    );
    assert_eq!(
        library.set_active_profile(Some(setup.project.id), setup.project.id, Origin::MainWindow),
        Err(LocalhostError::ProfileNotFound(setup.project.id))
    );

    library.set_active_profile(Some(development.id), setup.project.id, Origin::MainWindow).unwrap();
    assert_eq!(library.project(setup.project.id).unwrap().active_profile().unwrap().name, "Development");
    library.remove_profile(development.id, Origin::MainWindow).unwrap();

    let reloaded = setup.fixture.library().project(setup.project.id).unwrap();
    assert_eq!(reloaded.active_profile_id, None);
    assert_eq!(reloaded.profiles.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Testing"]);
}

#[test]
fn a_project_saved_before_profiles_existed_loads_with_none() {
    let fixture = Fixture::new();
    fixture.write_project_file(
        "6F9A2C1E-0000-4000-8000-000000000009.json",
        r#"{"schemaVersion":1,"project":{"id":"6F9A2C1E-0000-4000-8000-000000000009","name":"Old","key":"old","path":"/tmp/old","sortOrder":0,"isFavorite":false,"services":[{"id":"6F9A2C1E-0000-4000-8000-00000000000A","name":"Web","key":"web","workingDirectory":".","commandLine":"pnpm dev","environment":{"A":"1"}}]}}"#,
    );

    let project = fixture.library().projects().pop().unwrap();
    assert_eq!(project.variables, Variables::default());
    assert!(project.profiles.is_empty());
    assert_eq!(project.active_profile_id, None);
    let variables = project.services[0].variables();
    assert_eq!(variables.values.get("A").map(String::as_str), Some("1"));
    assert!(variables.secret_names.is_empty());
}

// MARK: Secrets

#[test]
fn a_secrets_value_is_kept_with_the_other_variables_of_its_layer() {
    let setup = Setup::new();
    let service =
        setup.service(vec![VariableInput::secret("TOKEN", "s3cr3t-value"), VariableInput::plain("DEBUG", "1")]);

    let json = std::fs::read_to_string(setup.fixture.project_file(setup.project.id)).unwrap();
    assert!(json.contains("s3cr3t-value"));
    assert_eq!(service.environment.get("TOKEN").map(String::as_str), Some("s3cr3t-value"));
    assert_eq!(service.secret_names, ["TOKEN"]);

    let plain = setup
        .edit_variables(&service, vec![VariableInput::plain("TOKEN", "visible"), VariableInput::plain("DEBUG", "1")])
        .unwrap();
    assert!(plain.secret_names.is_empty());
    assert_eq!(plain.environment.get("TOKEN").map(String::as_str), Some("visible"));
}

#[test]
fn a_secret_can_be_renamed_or_take_the_name_another_had() {
    let setup = Setup::new();
    let service = setup.service(vec![VariableInput::secret("TOKEN", "old")]);

    let renamed = setup
        .edit_variables(
            &service,
            vec![VariableInput::secret("OLD_TOKEN", "old"), VariableInput::secret("TOKEN", "new")],
        )
        .unwrap();
    assert_eq!(renamed.environment.get("OLD_TOKEN").map(String::as_str), Some("old"));
    assert_eq!(renamed.environment.get("TOKEN").map(String::as_str), Some("new"));
    assert_eq!(renamed.secret_names, ["OLD_TOKEN", "TOKEN"]);
}

#[test]
fn variable_names_are_validated_on_every_layer() {
    let setup = Setup::new();
    assert_eq!(
        setup.library.edit_project(
            setup.project.id,
            ProjectChanges { variables: Some(vec![VariableInput::secret("MY-VAR", "x")]), ..Default::default() },
            Origin::MainWindow,
        ),
        Err(LocalhostError::InvalidEnvironmentVariableName("MY-VAR".into()))
    );
    assert_eq!(
        setup.library.add_profile(
            setup.project.id,
            "P",
            vec![VariableInput::plain("A", "1"), VariableInput::secret("A", "2")],
            Origin::MainWindow
        ),
        Err(LocalhostError::DuplicateVariableName("A".into()))
    );
}
