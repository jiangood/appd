//! The Dependency graph and how the
//! library validates and maintains it.

mod common;

use common::{Fixture, key, some_project_path};
use engine::{AppdError, Id, NewService, Origin, Project, ProjectLibrary, Service, ServiceChanges};

struct Setup {
    fixture: Fixture,
    library: ProjectLibrary,
    project: Project,
}

impl Setup {
    fn new() -> Setup {
        let fixture = Fixture::new();
        let library = fixture.library();
        let project =
            library.add_project("App", key("app"), &some_project_path("app"), vec![], Origin::MainWindow).unwrap();
        Setup { fixture, library, project }
    }

    fn service(&self, raw: &str, dependencies: &[&Service]) -> Service {
        self.library
            .add_service(
                self.project.id,
                NewService::new(raw, key(raw), "true"),
                vec![],
                dependencies.iter().map(|s| s.id).collect(),
                Origin::MainWindow,
            )
            .unwrap()
    }

    fn current(&self) -> Project {
        self.library.project(self.project.id).unwrap()
    }

    fn set_dependencies(&self, service: &Service, dependencies: &[&Service]) -> Result<Service, AppdError> {
        let changes =
            ServiceChanges { dependencies: Some(dependencies.iter().map(|s| s.id).collect()), ..Default::default() };
        self.library.edit_service(service.id, changes, Origin::MainWindow)
    }
}

// MARK: Adding

fn starting_after(raw: &str, dependencies: &[&str]) -> NewService {
    NewService {
        dependency_keys: dependencies.iter().map(|raw| key(raw)).collect(),
        ..NewService::new(raw, key(raw), "true")
    }
}

#[test]
fn services_added_together_can_start_after_each_other_whatever_their_order() {
    let setup = Setup::new();
    let database = setup.service("database", &[]);
    let added = setup
        .library
        .add_services(
            vec![starting_after("api", &["infra", "database"]), starting_after("infra", &[])],
            setup.project.id,
            Origin::MainWindow,
        )
        .unwrap();
    assert_eq!(added[0].dependencies, [added[1].id, database.id]);

    let project = setup
        .library
        .add_project(
            "Shop",
            key("shop"),
            &some_project_path("shop"),
            vec![starting_after("web", &["api"]), starting_after("api", &[])],
            Origin::MainWindow,
        )
        .unwrap();
    assert_eq!(project.services[0].dependencies, [project.services[1].id]);
    let reloaded = setup.fixture.library().project(project.id).unwrap();
    assert_eq!(reloaded.services[0].dependencies, [project.services[1].id]);
}

#[test]
fn adding_rejects_unknown_dependency_keys_and_cycles_and_saves_nothing() {
    let setup = Setup::new();
    let unknown =
        setup.library.add_services(vec![starting_after("api", &["infra"])], setup.project.id, Origin::MainWindow);
    assert_eq!(unknown, Err(AppdError::DependencyNotFound(key("infra"))));
    let cycle = setup.library.add_services(
        vec![starting_after("api", &["worker"]), starting_after("worker", &["api"])],
        setup.project.id,
        Origin::MainWindow,
    );
    assert!(matches!(cycle, Err(AppdError::DependencyCycle(_))));
    assert!(setup.current().services.is_empty());

    let single = setup.library.add_service(
        setup.project.id,
        starting_after("web", &["nope"]),
        vec![],
        vec![],
        Origin::MainWindow,
    );
    assert_eq!(single, Err(AppdError::DependencyNotFound(key("nope"))));
}

// MARK: Editing

#[test]
fn stores_dependencies_in_order_without_duplicates_and_reloads_them() {
    let setup = Setup::new();
    let database = setup.service("database", &[]);
    let cache = setup.service("cache", &[]);
    let mut api = NewService::new("API", key("api"), "true");
    api.is_excluded_from_start_all = true;
    let api = setup
        .library
        .add_service(setup.project.id, api, vec![], vec![database.id, cache.id, database.id], Origin::MainWindow)
        .unwrap();

    assert_eq!(api.dependencies, [database.id, cache.id]);
    assert!(api.is_excluded_from_start_all);
    assert_eq!(setup.fixture.library().service(api.id).unwrap().1, api);
}

#[test]
fn rejects_a_dependency_on_itself() {
    let setup = Setup::new();
    let api = setup.service("api", &[]);
    assert_eq!(setup.set_dependencies(&api, &[&api]), Err(AppdError::DependencyCycle(vec![key("api"), key("api")])));
}

#[test]
fn rejects_a_dependency_that_closes_a_cycle_naming_it() {
    let setup = Setup::new();
    let database = setup.service("database", &[]);
    let worker = setup.service("worker", &[&database]);
    let api = setup.service("api", &[&worker]);

    assert_eq!(
        setup.set_dependencies(&database, &[&api]),
        Err(AppdError::DependencyCycle(vec![key("database"), key("api"), key("worker"), key("database")]))
    );
    assert_eq!(setup.current().service(database.id).unwrap().dependencies, Vec::<Id>::new());
}

#[test]
fn rejects_a_dependency_on_a_service_of_another_project() {
    let setup = Setup::new();
    let api = setup.service("api", &[]);
    let other = setup
        .library
        .add_project("Other", key("other"), &some_project_path("other"), vec![], Origin::MainWindow)
        .unwrap();
    let foreign = setup
        .library
        .add_service(other.id, NewService::new("DB", key("db"), "true"), vec![], vec![], Origin::MainWindow)
        .unwrap();
    assert_eq!(setup.set_dependencies(&api, &[&foreign]), Err(AppdError::ServiceNotFound(foreign.id)));
}

#[test]
fn removing_a_service_removes_it_from_every_dependency_list() {
    let setup = Setup::new();
    let database = setup.service("database", &[]);
    let cache = setup.service("cache", &[]);
    let api = setup.service("api", &[&database, &cache]);

    setup.library.remove_service(database.id, Origin::MainWindow).unwrap();

    assert_eq!(setup.current().service(api.id).unwrap().dependencies, [cache.id]);
}

// MARK: Graph

#[test]
fn allows_a_dependency_that_closes_no_cycle() {
    let setup = Setup::new();
    let database = setup.service("database", &[]);
    let api = setup.service("api", &[&database]);
    let web = setup.service("web", &[&api]);
    let project = setup.current();

    assert_eq!(project.dependency_cycle(web.id, database.id), None);
    assert_eq!(
        project.dependency_cycle(database.id, web.id),
        Some(vec![key("database"), key("web"), key("api"), key("database")])
    );
}

#[test]
fn orders_services_after_their_dependencies_otherwise_in_project_order() {
    let setup = Setup::new();
    let web = setup.service("web", &[]);
    let api = setup.service("api", &[]);
    let database = setup.service("database", &[]);
    let docs = setup.service("docs", &[]);
    setup.set_dependencies(&web, &[&api]).unwrap();
    setup.set_dependencies(&api, &[&database]).unwrap();
    let project = setup.current();

    assert_eq!(
        project.dependency_order(&[web.id, api.id, database.id, docs.id]),
        [database.id, api.id, web.id, docs.id]
    );
    assert_eq!(project.dependency_order(&[web.id, docs.id]), [web.id, docs.id]);
    assert_eq!(project.dependents(database.id).iter().map(|s| s.id).collect::<Vec<_>>(), [api.id]);
}
