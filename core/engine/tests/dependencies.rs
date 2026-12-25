//! The Dependency graph and how the library validates and maintains it.

mod common;

use common::{Fixture, key};
use engine::{App, AppChanges, AppLibrary, AppdError, Id, NewApp, Origin};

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

    fn app(&self, raw: &str, dependencies: &[&App]) -> App {
        self.library
            .add_app(
                NewApp::new(key(raw), "true"),
                vec![],
                dependencies.iter().map(|s| s.id).collect(),
                Origin::MainWindow,
            )
            .unwrap()
    }

    fn set_dependencies(&self, app: &App, dependencies: &[&App]) -> Result<App, AppdError> {
        let changes =
            AppChanges { dependencies: Some(dependencies.iter().map(|s| s.id).collect()), ..Default::default() };
        self.library.edit_app(app.id, changes, Origin::MainWindow)
    }
}

fn starting_after(raw: &str, dependencies: &[&str]) -> NewApp {
    NewApp { dependency_keys: dependencies.iter().map(|raw| key(raw)).collect(), ..NewApp::new(key(raw), "true") }
}

#[test]
fn apps_added_together_can_start_after_each_other_whatever_their_order() {
    let setup = Setup::new();
    let database = setup.app("database", &[]);
    let added = setup
        .library
        .add_apps(vec![starting_after("api", &["infra", "database"]), starting_after("infra", &[])], Origin::MainWindow)
        .unwrap();
    assert_eq!(added[0].dependencies, [added[1].id, database.id]);
    let reloaded = setup.fixture.library().apps();
    let api = reloaded.iter().find(|app| app.key == key("api")).unwrap();
    assert_eq!(api.dependencies, [added[1].id, database.id]);
}

#[test]
fn adding_rejects_unknown_dependency_keys_and_cycles_and_saves_nothing() {
    let setup = Setup::new();
    let unknown = setup.library.add_apps(vec![starting_after("api", &["infra"])], Origin::MainWindow);
    assert_eq!(unknown, Err(AppdError::DependencyNotFound(key("infra"))));
    let cycle = setup
        .library
        .add_apps(vec![starting_after("api", &["worker"]), starting_after("worker", &["api"])], Origin::MainWindow);
    assert!(matches!(cycle, Err(AppdError::DependencyCycle(_))));
    assert!(setup.library.apps().is_empty());

    let single = setup.library.add_app(starting_after("web", &["nope"]), vec![], vec![], Origin::MainWindow);
    assert_eq!(single, Err(AppdError::DependencyNotFound(key("nope"))));
}

#[test]
fn stores_dependencies_in_order_without_duplicates_and_reloads_them() {
    let setup = Setup::new();
    let database = setup.app("database", &[]);
    let cache = setup.app("cache", &[]);
    let mut api = NewApp::new(key("api"), "true");
    api.is_excluded_from_start_all = true;
    let api = setup.library.add_app(api, vec![], vec![database.id, cache.id, database.id], Origin::MainWindow).unwrap();
    assert_eq!(api.dependencies, [database.id, cache.id]);
    assert!(api.is_excluded_from_start_all);
    assert_eq!(setup.fixture.library().app(api.id).unwrap(), api);
}

#[test]
fn rejects_a_dependency_on_itself() {
    let setup = Setup::new();
    let api = setup.app("api", &[]);
    assert_eq!(setup.set_dependencies(&api, &[&api]), Err(AppdError::DependencyCycle(vec![key("api"), key("api")])));
}

#[test]
fn rejects_a_dependency_that_closes_a_cycle_naming_it() {
    let setup = Setup::new();
    let database = setup.app("database", &[]);
    let worker = setup.app("worker", &[&database]);
    let api = setup.app("api", &[&worker]);
    assert_eq!(
        setup.set_dependencies(&database, &[&api]),
        Err(AppdError::DependencyCycle(vec![key("database"), key("api"), key("worker"), key("database")]))
    );
    assert_eq!(setup.library.app(database.id).unwrap().dependencies, Vec::<Id>::new());
}

#[test]
fn removes_a_removed_app_from_every_dependency_list() {
    let setup = Setup::new();
    let database = setup.app("database", &[]);
    let cache = setup.app("cache", &[]);
    let api = setup.app("api", &[&database, &cache]);
    setup.library.remove_app(database.id, Origin::MainWindow).unwrap();
    assert_eq!(setup.library.app(api.id).unwrap().dependencies, [cache.id]);
}

#[test]
fn orders_apps_after_their_dependencies_otherwise_in_library_order() {
    let setup = Setup::new();
    let web = setup.app("web", &[]);
    let api = setup.app("api", &[]);
    let database = setup.app("database", &[]);
    let docs = setup.app("docs", &[]);
    setup.set_dependencies(&web, &[&api]).unwrap();
    setup.set_dependencies(&api, &[&database]).unwrap();
    assert_eq!(
        setup.library.dependency_order(&[web.id, api.id, database.id, docs.id]),
        [database.id, api.id, web.id, docs.id]
    );
    assert_eq!(setup.library.dependency_order(&[web.id, docs.id]), [web.id, docs.id]);
    assert_eq!(setup.library.dependents(database.id).iter().map(|a| a.id).collect::<Vec<_>>(), [api.id]);
}
