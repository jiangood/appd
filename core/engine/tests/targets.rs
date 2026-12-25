//! `Targets`: Apps on this machine run in this process, and Apps in a WSL
//! distro through a core (here `remote::serve` over an in-memory pipe, on
//! this machine), with real processes.
#![cfg(unix)]

mod common;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::{Fixture, PATIENCE, key, process_group_exists, test_options};
use engine::remote::{self, Remote};
use engine::{
    AppChanges, AppEvent, AppLibrary, AppManager, AppRunState, AppdError, ExecutionTarget, Link, NewApp, Origin,
    RunRegistry, Targets, VariableInput,
};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::JoinHandle;

fn distro(name: &str) -> ExecutionTarget {
    ExecutionTarget::Wsl { distro: name.into() }
}

/// The app's library, its Targets, and the cores they started.
struct Setup {
    fixture: Fixture,
    library: Arc<AppLibrary>,
    targets: Targets,
    here: ExecutionTarget,
    there: ExecutionTarget,
    /// How many times the distro's core was started.
    launches: Arc<AtomicUsize>,
    /// Each connection's pipe, to cut it as a crash of the core would.
    cables: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

/// The storage root of the distro's core.
fn distro_root(fixture: &Fixture) -> PathBuf {
    fixture.path().join("core")
}

fn setup() -> Setup {
    let fixture = Fixture::new();
    let library = Arc::new(AppLibrary::open(fixture.path()).unwrap());
    std::fs::create_dir_all(fixture.path().join("work")).unwrap();
    let here = ExecutionTarget::ThisMachine;
    let there = distro("Test");

    let launches = Arc::new(AtomicUsize::new(0));
    let cables = Arc::new(Mutex::new(Vec::new()));
    let (root, counted, laid) = (distro_root(&fixture), launches.clone(), cables.clone());
    let launcher = Box::new(move |target: &ExecutionTarget| match target {
        ExecutionTarget::ThisMachine => Link::InProcess,
        ExecutionTarget::Wsl { distro } if distro == "Test" => {
            counted.fetch_add(1, Ordering::SeqCst);
            let (client, mut app_end) = tokio::io::duplex(64 * 1024);
            let (mut core_end, server) = tokio::io::duplex(64 * 1024);
            let root = root.clone();
            tokio::spawn(async move {
                let (input, output) = tokio::io::split(server);
                remote::serve(input, output, &root, test_options()).await;
            });
            laid.lock().unwrap().push(tokio::spawn(async move {
                let _ = tokio::io::copy_bidirectional(&mut app_end, &mut core_end).await;
            }));
            let (reader, writer) = tokio::io::split(client);
            Link::Remote(Box::pin(Remote::connect(reader, writer)))
        }
        ExecutionTarget::Wsl { distro } => Link::Unavailable(format!("{distro} isn't installed")),
    });
    let targets = Targets::open(library.clone(), fixture.path(), test_options(), launcher);
    Setup { fixture, library, targets, here, there, launches, cables }
}

impl Setup {
    fn add(&self, target: &ExecutionTarget, name: &str, command: &str, variables: Vec<VariableInput>) -> engine::App {
        let mut app = NewApp::new(key(&name.to_lowercase()), command);
        app.working_directory = self.fixture.path().join("work").to_string_lossy().into_owned();
        self.library.add_app_on(target.clone(), app, variables, vec![], Origin::MainWindow).unwrap()
    }
}

async fn output_of(targets: &Targets, app_id: engine::Id, text: &str) {
    let run_id = targets.status(app_id).run.unwrap().id;
    let (lines, mut more) = targets.subscribe_to_run(run_id).await.unwrap();
    if !lines.iter().any(|line| line.text == text) {
        until(&mut more, |line| line.text == text).await;
    }
}

async fn until<T>(receiver: &mut UnboundedReceiver<T>, condition: impl Fn(&T) -> bool) -> T {
    tokio::time::timeout(PATIENCE, async {
        loop {
            let item = receiver.recv().await.expect("the stream ended");
            if condition(&item) {
                return item;
            }
        }
    })
    .await
    .expect("waited too long")
}

fn reached(app_id: engine::Id, state: AppRunState) -> impl Fn(&AppEvent) -> bool {
    move |event| matches!(event, AppEvent::AppStateChanged(status) if status.app_id == app_id && status.state == state)
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_each_project_where_it_belongs_and_merges_their_statuses() {
    let setup = setup();
    let local = setup.add(&setup.here, "Local", "echo here; sleep 30", vec![]);
    let distant = setup.add(
        &setup.there,
        "Distant",
        "echo \"there $TOKEN\"; sleep 30",
        vec![VariableInput::secret("TOKEN", "s3cret")],
    );
    let (_, mut events) = setup.targets.subscribe();

    setup.targets.start(local.id, None, Origin::MainWindow).await.unwrap();
    until(&mut events, reached(local.id, AppRunState::Running)).await;
    assert_eq!(setup.launches.load(Ordering::SeqCst), 0, "the distro is connected only once it is needed");

    setup.targets.start(distant.id, None, Origin::MainWindow).await.unwrap();
    until(&mut events, reached(distant.id, AppRunState::Running)).await;
    assert_eq!(setup.launches.load(Ordering::SeqCst), 1);
    let (statuses, _) = setup.targets.subscribe();
    assert_eq!(statuses[&local.id].state, AppRunState::Running);
    assert_eq!(statuses[&distant.id].state, AppRunState::Running);

    // Both Apps' logs, in one stream, from where each one runs.
    let (buffered, _) = setup.targets.subscribe_to_apps(HashSet::from([local.id, distant.id])).await.unwrap();
    let texts: HashSet<&str> = buffered.iter().map(|line| line.line.text.as_str()).collect();
    assert!(texts.contains("here") && texts.contains("there s3cret"), "{texts:?}");
    let run_id = setup.targets.status(distant.id).run.unwrap().id;
    let (lines, _) = setup.targets.subscribe_to_run(run_id).await.unwrap();
    assert!(lines.iter().any(|line| line.text == "there s3cret"));
    setup.targets.clear_buffer(distant.id).await.unwrap();
    assert!(setup.targets.subscribe_to_run(run_id).await.unwrap().0.is_empty(), "cleared in the distro");
    // The distro's Runs keep their logs and records there.
    assert!(distro_root(&setup.fixture).join("runs").is_dir());

    let listeners = setup.targets.listeners().await;
    assert!(listeners.iter().all(|(target, _)| *target == ExecutionTarget::ThisMachine || *target == distro("Test")));

    // Stats are measured where each Run is, the previous sample sent along.
    for app_id in [local.id, distant.id] {
        let first = setup.targets.run_stats(app_id, None).await.unwrap().expect("the Run is active");
        assert_eq!(first.run_id, setup.targets.status(app_id).run.unwrap().id);
        assert!(first.process_count >= 1 && first.memory_bytes > 0, "{first:?}");
        let second = setup.targets.run_stats(app_id, Some(first)).await.unwrap().unwrap();
        assert!(second.cpu_percent.is_some(), "{second:?}");
    }

    setup.targets.stop_every_run(Origin::MainWindow).await;
    assert_eq!(setup.targets.status(local.id).state, AppRunState::Stopped);
    assert_eq!(setup.targets.status(distant.id).state, AppRunState::Stopped);
    assert_eq!(setup.targets.run_stats(distant.id, None).await.unwrap(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_right_after_an_edit_runs_what_was_saved() {
    let setup = setup();
    let app = setup.add(&setup.there, "Web", "echo v1; sleep 30", vec![]);
    let (_, mut events) = setup.targets.subscribe();
    setup.targets.start(app.id, None, Origin::MainWindow).await.unwrap();
    until(&mut events, reached(app.id, AppRunState::Running)).await;

    // The change reaches the distro on its own: the Run needs a restart.
    let changes = AppChanges { command_line: Some("echo v2; sleep 30".into()), ..Default::default() };
    setup.library.edit_app(app.id, changes, Origin::MainWindow).unwrap();
    until(&mut events, |event| matches!(event, AppEvent::AppStateChanged(status) if status.is_restart_needed)).await;
    setup.targets.restart(app.id, Origin::MainWindow).await.unwrap();
    until(&mut events, reached(app.id, AppRunState::Running)).await;

    // Edited and started at once: the start waits for the Projects to arrive.
    let changes = AppChanges { command_line: Some("echo v3; sleep 30".into()), ..Default::default() };
    setup.library.edit_app(app.id, changes, Origin::MainWindow).unwrap();
    // The restart's own status: the merged one may still hold the Run it ended
    // until the distro's events arrive.
    let restarted = setup.targets.restart(app.id, Origin::MainWindow).await.unwrap();
    let run_id = restarted.run.unwrap().id;
    let (lines, mut more) = setup.targets.subscribe_to_run(run_id).await.unwrap();
    if !lines.iter().any(|line| line.text == "v3") {
        until(&mut more, |line| line.text == "v3").await;
    }
    setup.targets.stop_every_run(Origin::MainWindow).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_distro_fails_its_runs_and_is_started_again_when_needed() {
    let setup = setup();
    let local = setup.add(&setup.here, "Local", "sleep 30", vec![]);
    let distant = setup.add(&setup.there, "Distant", "sleep 30", vec![]);
    let (_, mut events) = setup.targets.subscribe();
    setup.targets.start(local.id, None, Origin::MainWindow).await.unwrap();
    setup.targets.start(distant.id, None, Origin::MainWindow).await.unwrap();
    until(&mut events, reached(distant.id, AppRunState::Running)).await;

    // The core dies (wsl --shutdown, a crash).
    setup.cables.lock().unwrap()[0].abort();
    let failed = until(&mut events, reached(distant.id, AppRunState::Failed)).await;
    let AppEvent::AppStateChanged(failed) = failed else { unreachable!() };
    assert!(matches!(failed.run.unwrap().failure, Some(AppdError::TargetUnavailable(_))));
    assert_ne!(setup.targets.status(local.id).state, AppRunState::Failed, "this machine's Runs are untouched");

    setup.targets.start(distant.id, None, Origin::MainWindow).await.unwrap();
    until(&mut events, reached(distant.id, AppRunState::Running)).await;
    assert_eq!(setup.launches.load(Ordering::SeqCst), 2);
    setup.targets.stop_every_run(Origin::MainWindow).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_target_that_cannot_be_reached_says_why() {
    let setup = setup();
    let app = setup.add(&distro("Gone"), "Web", "sleep 30", vec![]);
    assert_eq!(
        setup.targets.start(app.id, None, Origin::MainWindow).await,
        Err(AppdError::TargetUnavailable("Gone isn't installed".into()))
    );
    assert_eq!(setup.targets.status(app.id).state, AppRunState::Stopped);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_distro_reports_orphans_of_an_earlier_session_as_it_connects() {
    let setup = setup();
    let app = setup.add(&setup.there, "Web", "sleep 30", vec![]);
    // An earlier core that ended without stopping its Run.
    let earlier_library = Arc::new(AppLibrary::mirror());
    earlier_library.replace_library(setup.library.snapshot(), Origin::MainWindow);
    let root = distro_root(&setup.fixture);
    let earlier = AppManager::new(
        earlier_library.clone(),
        Arc::new(engine::LogStore::new(&root)),
        Arc::new(RunRegistry::new(&root)),
        test_options(),
    );
    earlier.start(app.id, None, Origin::MainWindow).await.unwrap();

    let mut found = setup.targets.found_orphans();
    setup.targets.connect(&setup.there).await.unwrap();
    let found = tokio::time::timeout(PATIENCE, found.recv()).await.unwrap().unwrap();
    assert_eq!(found.target, distro("Test"));
    assert_eq!(found.orphans.len(), 1);
    assert_eq!(found.orphans[0].app_id, app.id);
    let group = found.orphans[0].process_group_id;
    assert!(process_group_exists(group));

    setup.targets.stop_orphans(&found.target, &found.orphans).await.unwrap();
    assert!(!process_group_exists(group));
    assert!(setup.targets.orphans().is_empty(), "this machine has none");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_sends_the_secret_values_of_the_app_and_its_dependencies() {
    let setup = setup();
    let db = setup.add(
        &setup.there,
        "Db",
        "echo \"db $DB_PASSWORD\"; sleep 30",
        vec![VariableInput::secret("DB_PASSWORD", "hunter2")],
    );
    let api = setup.add(
        &setup.there,
        "Api",
        "echo \"api $API_TOKEN\"; sleep 30",
        vec![VariableInput::secret("API_TOKEN", "t0ken")],
    );
    let changes = AppChanges { dependencies: Some(vec![db.id]), ..Default::default() };
    setup.library.edit_app(api.id, changes, Origin::MainWindow).unwrap();
    let (_, mut events) = setup.targets.subscribe();
    setup.targets.connect(&distro("Test")).await.unwrap();

    setup.targets.start(api.id, None, Origin::MainWindow).await.unwrap();
    until(&mut events, reached(api.id, AppRunState::Running)).await;
    output_of(&setup.targets, db.id, "db hunter2").await;
    output_of(&setup.targets, api.id, "api t0ken").await;

    // The next start sends the edited value.
    let changes = AppChanges { variables: Some(vec![VariableInput::secret("API_TOKEN", "n3w")]), ..Default::default() };
    setup.library.edit_app(api.id, changes, Origin::MainWindow).unwrap();
    setup.targets.restart(api.id, Origin::MainWindow).await.unwrap();
    until(&mut events, reached(api.id, AppRunState::Running)).await;
    output_of(&setup.targets, api.id, "api n3w").await;
    assert_eq!(setup.targets.status(db.id).state, AppRunState::Running);

    setup.targets.stop_every_run(Origin::MainWindow).await;
}
