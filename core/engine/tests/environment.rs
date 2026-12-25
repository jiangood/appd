//! Global variables, Environment Profiles and Secrets in the library.

mod common;

use common::{Fixture, key};
use engine::{App, AppChanges, AppLibrary, AppdError, Environment, Id, NewApp, Origin, ProfileChanges, VariableInput};

struct Setup {
    fixture: Fixture,
    library: AppLibrary,
}

impl Setup {
    fn new() -> Setup {
        let fixture = Fixture::new();
        let library = fixture.library();
        Setup { fixture, library }
    }

    fn app(&self, variables: Vec<VariableInput>) -> App {
        self.library.add_app(NewApp::new(key("web"), "true"), variables, vec![], Origin::MainWindow).unwrap()
    }

    fn edit_variables(&self, app: &App, variables: Vec<VariableInput>) -> Result<App, AppdError> {
        self.library.edit_app(
            app.id,
            AppChanges { variables: Some(variables), ..Default::default() },
            Origin::MainWindow,
        )
    }
}

#[test]
fn profiles_have_unique_names_and_removing_the_active_one_leaves_none_active() {
    let setup = Setup::new();
    let library = &setup.library;
    let development = library.add_profile("Development", vec![], Origin::MainWindow).unwrap();
    let testing = library.add_profile("Testing", vec![], Origin::MainWindow).unwrap();
    assert_eq!(
        library.edit_profile(
            testing.id,
            ProfileChanges { name: Some("Development".into()), ..Default::default() },
            Origin::MainWindow
        ),
        Err(AppdError::DuplicateProfileName("Development".into()))
    );
    let missing = Id::new();
    assert_eq!(library.set_active_profile(Some(missing), Origin::MainWindow), Err(AppdError::ProfileNotFound(missing)));
    library.set_active_profile(Some(development.id), Origin::MainWindow).unwrap();
    assert_eq!(library.active_profile().unwrap().name, "Development");
    library.remove_profile(development.id, Origin::MainWindow).unwrap();
    let reloaded = setup.fixture.library();
    assert_eq!(reloaded.active_profile(), None);
    assert_eq!(reloaded.profiles().iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Testing"]);
}

#[test]
fn an_older_config_without_profiles_loads_with_none() {
    let fixture = Fixture::new();
    std::fs::write(fixture.path().join("config.json"), r#"{"schemaVersion":2,"apps":[]}"#).unwrap();
    let library = fixture.library();
    assert_eq!(library.environment(), Environment::default());
    assert!(library.profiles().is_empty());
    assert!(library.active_profile().is_none());
}

#[test]
fn a_secrets_value_is_kept_with_the_other_variables_of_its_layer() {
    let setup = Setup::new();
    let app = setup.app(vec![VariableInput::secret("TOKEN", "s3cr3t-value"), VariableInput::plain("DEBUG", "1")]);
    let json = std::fs::read_to_string(setup.fixture.path().join("config.json")).unwrap();
    assert!(json.contains("s3cr3t-value"));
    assert_eq!(app.environment.values.get("TOKEN").map(String::as_str), Some("s3cr3t-value"));
    assert_eq!(app.environment.secret_names, ["TOKEN"]);

    let plain = setup
        .edit_variables(&app, vec![VariableInput::plain("TOKEN", "visible"), VariableInput::plain("DEBUG", "1")])
        .unwrap();
    assert!(plain.environment.secret_names.is_empty());
    assert_eq!(plain.environment.values.get("TOKEN").map(String::as_str), Some("visible"));
}

#[test]
fn a_secret_can_be_renamed_or_take_the_name_another_had() {
    let setup = Setup::new();
    let app = setup.app(vec![VariableInput::secret("TOKEN", "old")]);
    let renamed = setup
        .edit_variables(&app, vec![VariableInput::secret("OLD_TOKEN", "old"), VariableInput::secret("TOKEN", "new")])
        .unwrap();
    assert_eq!(renamed.environment.values.get("OLD_TOKEN").map(String::as_str), Some("old"));
    assert_eq!(renamed.environment.values.get("TOKEN").map(String::as_str), Some("new"));
    assert_eq!(renamed.environment.secret_names, ["OLD_TOKEN", "TOKEN"]);
}

#[test]
fn variable_names_are_validated_on_every_layer() {
    let setup = Setup::new();
    assert_eq!(
        setup.library.edit_environment(vec![VariableInput::secret("MY-VAR", "x")], Origin::MainWindow),
        Err(AppdError::InvalidEnvironmentVariableName("MY-VAR".into()))
    );
    assert_eq!(
        setup.library.add_profile(
            "P",
            vec![VariableInput::plain("A", "1"), VariableInput::secret("A", "2")],
            Origin::MainWindow
        ),
        Err(AppdError::DuplicateVariableName("A".into()))
    );
}
