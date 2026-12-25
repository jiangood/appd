//! What a Run does beyond its lifecycle, against real processes: what a
//! started App sees, "Restart to apply", its logs, and Orphans across
//! sessions.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use engine::{
    App, AppChanges, AppEvent, AppManager, AppManagerOptions, AppRunState, AppStatus, AppdError, NewApp, Origin,
    OutputChannel, OutputLine, ProfileChanges, RunRegistry, StopPolicy, Termination, VariableInput,
};

// MARK: Environment of a Run

/// An App that writes the given variables to `env.txt`, then keeps running.
fn printing_app(s: &Apps, names: &[&str], variables: Vec<VariableInput>, port: Option<u16>) -> App {
    let echoes: Vec<String> = names.iter().map(|name| format!("{name}=${name}")).collect();
    let mut web = NewApp::new(key("web"), format!("echo \"{}\" > env.txt; exec sleep 1000", echoes.join(" ")));
    web.port = port.map(i64::from);
    s.add(web, variables, vec![])
}

/// Starts the App and returns what it wrote to `env.txt`.
async fn run_output(s: &Apps, app: &App) -> String {
    let file = s.folder().join("env.txt");
    let _ = std::fs::remove_file(&file);
    s.manager.start(app.id, None, Origin::MainWindow).await.unwrap();
    wait_until(|| std::fs::read_to_string(&file).is_ok_and(|text| text.ends_with('\n'))).await;
    std::fs::read_to_string(&file).unwrap().trim_end().to_string()
}

async fn next_status(
    events: &mut tokio::sync::mpsc::UnboundedReceiver<AppEvent>,
    app: &App,
    matches: impl Fn(&AppStatus) -> bool,
) -> AppStatus {
    statuses_until(events, app.id, matches).await.pop().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_gets_project_then_app_then_active_profile_variables_and_port_over_all() {
    let s = Apps::new();
    let project_variables = ["A", "B", "C"].map(|name| VariableInput::plain(name, "project")).to_vec();
    let mut project_variables = project_variables;
    project_variables.push(VariableInput::plain("PORT", "1"));
    s.library.edit_environment(project_variables, Origin::MainWindow).unwrap();
    let profile =
        s.library.add_profile("Testing", vec![VariableInput::plain("C", "profile")], Origin::MainWindow).unwrap();
    s.library.set_active_profile(Some(profile.id), Origin::MainWindow).unwrap();
    let port = free_port();
    let app = printing_app(
        &s,
        &["A", "B", "C", "PORT"],
        vec![VariableInput::plain("B", "app"), VariableInput::plain("C", "app")],
        Some(port),
    );

    assert_eq!(run_output(&s, &app).await, format!("A=project B=app C=profile PORT={port}"));
    s.manager.stop(app.id, Origin::MainWindow).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_inactive_profile_adds_nothing() {
    let s = Apps::new();
    s.library.add_profile("Testing", vec![VariableInput::plain("C", "profile")], Origin::MainWindow).unwrap();
    let app = printing_app(&s, &["C"], vec![], None);

    assert_eq!(run_output(&s, &app).await, "C=");
    s.manager.stop(app.id, Origin::MainWindow).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_secrets_value_reaches_the_run() {
    let s = Apps::new();
    let app = printing_app(
        &s,
        &["TOKEN", "DEBUG"],
        vec![VariableInput::secret("TOKEN", "s3cr3t-value"), VariableInput::plain("DEBUG", "1")],
        None,
    );
    assert_eq!(run_output(&s, &app).await, "TOKEN=s3cr3t-value DEBUG=1");
    s.manager.stop(app.id, Origin::MainWindow).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_secret_named_without_a_value_fails_the_start_with_secret_missing() {
    let s = Apps::new();
    let app = printing_app(&s, &[], vec![VariableInput::secret("TOKEN", "x")], None);
    // A configuration whose Secret has no value any more.
    let mut snapshot = s.library.snapshot();
    snapshot.apps[0].environment.values.remove("TOKEN");
    s.library.replace_library(snapshot, Origin::MainWindow);

    let status = s.manager.start(app.id, None, Origin::MainWindow).await.unwrap();

    assert_eq!(status.state, AppRunState::Failed);
    assert_eq!(status.run.unwrap().failure, Some(AppdError::SecretMissing("TOKEN".into())));
}

// MARK: Restart to apply

#[tokio::test(flavor = "multi_thread")]
async fn switching_profiles_marks_the_running_app_and_a_restart_applies_it() {
    let s = Apps::new();
    let profile =
        s.library.add_profile("Testing", vec![VariableInput::plain("MODE", "test")], Origin::MainWindow).unwrap();
    let app = printing_app(&s, &["MODE"], vec![], None);
    let (_, mut events) = s.manager.subscribe();
    assert_eq!(run_output(&s, &app).await, "MODE=");

    s.library.set_active_profile(Some(profile.id), Origin::MainWindow).unwrap();
    next_status(&mut events, &app, |status| status.is_restart_needed).await;

    s.manager.restart(app.id, Origin::MainWindow).await.unwrap();
    assert!(!s.manager.status(app.id).is_restart_needed);
    s.manager.stop(app.id, Origin::MainWindow).await.unwrap();
    assert_eq!(run_output(&s, &app).await, "MODE=test");
    s.manager.stop(app.id, Origin::MainWindow).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn changing_a_secrets_value_marks_it_changing_it_back_clears_it_renaming_the_app_doesnt() {
    let s = Apps::new();
    let app = printing_app(&s, &["TOKEN"], vec![VariableInput::secret("TOKEN", "a")], None);
    let (_, mut events) = s.manager.subscribe();
    run_output(&s, &app).await;

    let edit = |changes: AppChanges| s.library.edit_app(app.id, changes, Origin::MainWindow).unwrap();
    edit(AppChanges { key: Some(engine::Key::new("renamed").unwrap()), ..Default::default() });
    edit(AppChanges { variables: Some(vec![VariableInput::secret("TOKEN", "b")]), ..Default::default() });
    let marked = next_status(&mut events, &app, |status| status.is_restart_needed).await;
    assert!(marked.state.is_active());

    edit(AppChanges { variables: Some(vec![VariableInput::secret("TOKEN", "a")]), ..Default::default() });
    next_status(&mut events, &app, |status| !status.is_restart_needed).await;

    s.manager.stop(app.id, Origin::MainWindow).await.unwrap();
    assert!(!s.manager.status(app.id).is_restart_needed);
}

#[tokio::test(flavor = "multi_thread")]
async fn editing_the_command_line_marks_a_running_app() {
    let s = Apps::new();
    let app = printing_app(&s, &[], vec![], None);
    let (_, mut events) = s.manager.subscribe();
    run_output(&s, &app).await;

    let changes = AppChanges { command_line: Some("exec sleep 999".into()), ..Default::default() };
    s.library.edit_app(app.id, changes, Origin::MainWindow).unwrap();

    next_status(&mut events, &app, |status| status.is_restart_needed).await;
    s.manager.stop(app.id, Origin::MainWindow).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn renaming_a_profile_does_not_mark_anything() {
    let s = Apps::new();
    let profile = s.library.add_profile("Testing", vec![], Origin::MainWindow).unwrap();
    s.library.set_active_profile(Some(profile.id), Origin::MainWindow).unwrap();
    let app = printing_app(&s, &[], vec![], None);
    run_output(&s, &app).await;

    let changes = ProfileChanges { name: Some("Renamed".into()), ..Default::default() };
    s.library.edit_profile(profile.id, changes, Origin::MainWindow).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;

    assert!(!s.manager.status(app.id).is_restart_needed);
    s.manager.stop(app.id, Origin::MainWindow).await.unwrap();
}

// MARK: Logs of a Run

/// Starts an App and returns its Run's lines once the Run has ended
/// (stopping it after `stop_after`, if given).
async fn run_lines(s: &Apps, command_line: &str, stop_after: Option<Duration>) -> Vec<OutputLine> {
    let app = s.app(command_line);
    let status = s.manager.start(app.id, None, Origin::MainWindow).await.unwrap();
    let run_id = status.run.unwrap().id;
    let (_, mut updates) = s.logs.subscribe_to_run(run_id);
    if let Some(delay) = stop_after {
        tokio::time::sleep(delay).await;
        s.manager.stop(app.id, Origin::MainWindow).await.unwrap();
    }
    tokio::time::timeout(PATIENCE, async { while updates.recv().await.is_some() {} }).await.unwrap();
    s.logs.lines(run_id)
}

fn on(lines: &[OutputLine], channel: OutputChannel) -> Vec<&str> {
    lines.iter().filter(|line| line.channel == channel).map(|line| line.text.as_str()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_runs_output_and_exit_are_logged() {
    let s = Apps::new();
    let lines = run_lines(&s, "echo out; echo err >&2; sleep 0.3; exit 2", None).await;

    assert_eq!(on(&lines, OutputChannel::Stdout), ["out"]);
    assert_eq!(on(&lines, OutputChannel::Stderr), ["err"]);
    let last = lines.last().unwrap();
    assert_eq!((last.channel, last.text.as_str()), (OutputChannel::Appd, "Exited with code 2"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_force_kill_is_logged() {
    let options = AppManagerOptions {
        stop_policy: StopPolicy {
            interrupt_timeout: Duration::from_millis(300),
            terminate_timeout: Duration::from_millis(300),
        },
        ..test_options()
    };
    let s = Apps::with_options(options);
    let lines =
        run_lines(&s, "trap '' INT TERM; echo ready; sleep 1000 & wait", Some(Duration::from_millis(300))).await;

    assert_eq!(
        on(&lines, OutputChannel::Appd),
        ["Force-killed: the process group did not stop in time", "Terminated by signal SIGKILL"]
    );
}

/// The App's status once its Run has fully ended.
async fn ended_status(s: &Apps) -> AppStatus {
    let app_id = s.library.apps()[0].id;
    wait_until(|| s.manager.status(app_id).run.is_some_and(|run| run.ended_at.is_some())).await;
    s.manager.status(app_id)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_runs_file_is_written() {
    let s = Apps::new();
    let lines = run_lines(&s, "echo persisted", None).await;
    assert_eq!(lines[0].text, "persisted");
    let run_id = ended_status(&s).await.run.unwrap().id;
    let contents = std::fs::read_to_string(s.logs.log_file_path(run_id).unwrap()).unwrap();
    assert!(contents.contains(" stdout persisted\n"));
}

// MARK: Orphans across sessions

fn records(s: &Apps) -> Vec<String> {
    std::fs::read_dir(s.fixture.path().join("runs"))
        .map(|entries| {
            entries.filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| n.ends_with(".json")).collect()
        })
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn records_each_active_run_and_clears_the_record_when_it_ends() {
    let s = Apps::new();
    let app = s.app("sleep 1000");
    let run = s.manager.start(app.id, None, Origin::MainWindow).await.unwrap().run.unwrap();
    assert_eq!(records(&s), [format!("{}.json", run.id)]);

    s.manager.stop(app.id, Origin::MainWindow).await.unwrap();
    assert!(records(&s).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn clears_the_record_when_a_run_ends_on_its_own() {
    let s = Apps::new();
    let (_, mut events) = s.manager.subscribe();
    let app = s.app("exit 0");
    s.manager.start(app.id, None, Origin::MainWindow).await.unwrap();
    if s.manager.status(app.id).run.unwrap().ended_at.is_none() {
        events_until(&mut events, app.id, is_run_ended).await;
    }
    assert!(records(&s).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_session_finds_the_previous_sessions_surviving_runs_and_never_readopts_them() {
    let s = Apps::new();
    let app = s.app("sleep 1000");
    let run = s.manager.start(app.id, None, Origin::MainWindow).await.unwrap().run.unwrap();

    let registry = Arc::new(RunRegistry::new(s.fixture.path()));
    let orphans = registry.orphans();
    assert_eq!(orphans.iter().map(|o| o.run_id).collect::<Vec<_>>(), [run.id]);
    assert_eq!(orphans[0].app_id, app.id);
    // Recorded as seconds in an f64: equal to well within a millisecond.
    let difference =
        orphans[0].started_at.duration_since(run.started_at).or_else(|e| Ok::<_, ()>(e.duration())).unwrap();
    assert!(difference < Duration::from_millis(1), "{difference:?}");

    let new_session = AppManager::new(s.library.clone(), s.logs.clone(), registry, test_options());
    assert_eq!(new_session.status(app.id).state, AppRunState::Stopped);
    s.manager.stop(app.id, Origin::MainWindow).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_current_sessions_own_runs_are_not_orphans() {
    let s = Apps::new();
    let registry = Arc::new(RunRegistry::new(s.fixture.path()));
    let manager = AppManager::new(s.library.clone(), s.logs.clone(), registry.clone(), test_options());
    let app = s.app("sleep 1000");
    manager.start(app.id, None, Origin::MainWindow).await.unwrap();

    assert!(registry.orphans().is_empty());
    manager.stop(app.id, Origin::MainWindow).await.unwrap();
}

// MARK: Run before

/// Adds the App, starts it and returns its Run's lines once it has ended.
async fn lines_of_run(s: &Apps, app: NewApp) -> Vec<OutputLine> {
    let app = s.add(app, vec![], vec![]);
    let status = s.manager.start(app.id, None, Origin::MainWindow).await.unwrap();
    let run_id = status.run.unwrap().id;
    let (_, mut updates) = s.logs.subscribe_to_run(run_id);
    tokio::time::timeout(PATIENCE, async { while updates.recv().await.is_some() {} }).await.unwrap();
    s.logs.lines(run_id)
}

#[tokio::test(flavor = "multi_thread")]
async fn run_before_runs_first_in_the_same_shell() {
    let s = Apps::new();
    let mut web = NewApp::new(key("web"), "echo \"$GREETING from $(basename \"$PWD\")\"");
    std::fs::create_dir_all(s.folder().join("sub")).unwrap();
    web.run_before = Some("GREETING=hello\ncd sub # a comment".into());
    let lines = lines_of_run(&s, web).await;

    assert_eq!(on(&lines, OutputChannel::Stdout), ["hello from sub"]);
    assert_eq!(
        on(&lines, OutputChannel::Appd),
        ["Run before: GREETING=hello\ncd sub # a comment", "Exited with code 0"]
    );
    assert_eq!(ended_status(&s).await.state, AppRunState::Exited);
}

#[tokio::test(flavor = "multi_thread")]
async fn when_run_before_fails_the_command_doesnt_run_and_the_log_says_so() {
    let s = Apps::new();
    let mut web = NewApp::new(key("web"), "echo should-not-run; exec sleep 1000");
    web.run_before = Some("echo 'nvm: version not installed' >&2; exit 3".into());
    let lines = lines_of_run(&s, web).await;
    let status = ended_status(&s).await;

    assert_eq!(status.state, AppRunState::Failed);
    assert_eq!(status.run.unwrap().termination, Some(Termination::Exited { code: 3 }));
    assert!(on(&lines, OutputChannel::Stdout).is_empty());
    assert_eq!(on(&lines, OutputChannel::Stderr), ["nvm: version not installed"]);
    assert_eq!(
        on(&lines, OutputChannel::Appd)[1..],
        ["Run before failed with exit code 3, so the command didn’t run", "Exited with code 3"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn changing_run_before_marks_a_running_app() {
    let s = Apps::new();
    let app = printing_app(&s, &[], vec![], None);
    let (_, mut events) = s.manager.subscribe();
    run_output(&s, &app).await;
    let edit = |changes: AppChanges| s.library.edit_app(app.id, changes, Origin::MainWindow).unwrap();

    edit(AppChanges { run_before: Some(Some("nvm use".into())), ..Default::default() });
    next_status(&mut events, &app, |status| status.is_restart_needed).await;
    edit(AppChanges { run_before: Some(None), ..Default::default() });
    next_status(&mut events, &app, |status| !status.is_restart_needed).await;

    s.manager.stop(app.id, Origin::MainWindow).await.unwrap();
}
