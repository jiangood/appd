//! App environment variables in the library.

mod common;

use common::{Fixture, key};
use engine::{App, AppChanges, AppLibrary, AppdError, NewApp, Origin, VariableInput};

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
fn variables_are_saved_in_config_json_as_plain_name_value_maps() {
    let setup = Setup::new();
    let app = setup.app(vec![VariableInput::plain("TOKEN", "s3cr3t-value"), VariableInput::plain("DEBUG", "1")]);
    let json = std::fs::read_to_string(setup.fixture.path().join("config.json")).unwrap();
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["schemaVersion"], 4);
    assert_eq!(value["apps"][0]["environment"]["TOKEN"], "s3cr3t-value");
    assert_eq!(value["apps"][0]["environment"]["DEBUG"], "1");
    assert!(value["apps"][0]["environment"].get("values").is_none());
    assert!(value["apps"][0]["environment"].get("secretNames").is_none());
    assert!(value.get("environment").is_none());
    assert_eq!(app.environment.get("TOKEN").map(String::as_str), Some("s3cr3t-value"));
}

#[test]
fn a_variable_can_be_renamed_or_take_the_name_another_had() {
    let setup = Setup::new();
    let app = setup.app(vec![VariableInput::plain("TOKEN", "old")]);
    let renamed = setup
        .edit_variables(&app, vec![VariableInput::plain("OLD_TOKEN", "old"), VariableInput::plain("TOKEN", "new")])
        .unwrap();
    assert_eq!(renamed.environment.get("OLD_TOKEN").map(String::as_str), Some("old"));
    assert_eq!(renamed.environment.get("TOKEN").map(String::as_str), Some("new"));
    assert_eq!(renamed.environment.len(), 2);
}

#[test]
fn variable_names_are_validated() {
    let setup = Setup::new();
    let app = setup.app(vec![]);
    assert_eq!(
        setup.edit_variables(&app, vec![VariableInput::plain("MY-VAR", "x")]),
        Err(AppdError::InvalidEnvironmentVariableName("MY-VAR".into()))
    );
    assert_eq!(
        setup.edit_variables(&app, vec![VariableInput::plain("A", "1"), VariableInput::plain("A", "2")]),
        Err(AppdError::DuplicateVariableName("A".into()))
    );
}
