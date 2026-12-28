//! The protocol between the app and the core (`engine::remote`),
//! end to end over an in-memory pipe, with real processes.
#![cfg(unix)]

mod common;

use std::collections::HashSet;
use std::sync::Arc;

use common::{Fixture, PATIENCE, key, process_group_exists, test_options};
use engine::remote::{self, Hello, PROTOCOL_VERSION, Remote};
use engine::{AppChanges, AppEvent, AppLibrary, AppRunState, AppdError, NewApp, Origin, VariableInput};
use tokio::io::{AsyncWriteExt, DuplexStream};
use tokio::task::JoinHandle;

/// The app's library on disk, and a core serving over a pipe.
struct Setup {
    fixture: Fixture,
    library: AppLibrary,
    folder: std::path::PathBuf,
    server: JoinHandle<()>,
    remote: Remote,
}

async fn setup() -> Setup {
    let fixture = Fixture::new();
    let library = fixture.library();
    let folder = fixture.path().join("work");
    std::fs::create_dir_all(&folder).unwrap();

    let (client, server) = tokio::io::duplex(64 * 1024);
    let root = fixture.path().join("core");
    let server = tokio::spawn(async move {
        let (input, output) = tokio::io::split(server);
        remote::serve(input, output, &root, test_options()).await;
    });
    let (reader, writer) = tokio::io::split(client);
    let remote = Remote::connect(reader, writer).await.unwrap();
    Setup { fixture, library, folder, server, remote }
}

impl Setup {
    /// Sends the library, as the app does before starting Apps.
    async fn sync(&self) {
        self.remote.set_library(self.library.snapshot()).await.unwrap();
    }
}

async fn until<T>(receiver: &mut tokio::sync::mpsc::UnboundedReceiver<T>, condition: impl Fn(&T) -> bool) -> T {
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

fn reached(state: AppRunState) -> impl Fn(&AppEvent) -> bool {
    move |event| matches!(event, AppEvent::AppStateChanged(status) if status.state == state)
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_a_app_with_its_environment_and_streams_its_output() {
    let setup = setup().await;
    let app = setup
        .library
        .add_app(
            NewApp::new(key("web"), "echo \"token=$TOKEN\"; sleep 30"),
            vec![VariableInput::plain("TOKEN", "s3cret")],
            vec![],
            Origin::MainWindow,
        )
        .unwrap();
    setup.sync().await;
    assert_eq!(setup.remote.hello(), &Hello::current());

    let (_, mut events) = setup.remote.subscribe();
    let (_, mut lines) = setup.remote.subscribe_to_apps(HashSet::from([app.id])).await.unwrap();
    setup.remote.start(app.id, None, Origin::MainWindow).await.unwrap();
    until(&mut events, reached(AppRunState::Running)).await;
    let line = until(&mut lines, |line| line.line.text.starts_with("token=")).await;
    assert_eq!(line.line.text, "token=s3cret");
    assert_eq!(setup.remote.status(app.id).state, AppRunState::Running);

    let run_id = setup.remote.status(app.id).run.unwrap().id;
    let (buffered, _) = setup.remote.subscribe_to_run(run_id).await.unwrap();
    assert!(buffered.iter().any(|line| line.text == "token=s3cret"));

    let stopped = setup.remote.stop(app.id, Origin::MainWindow).await.unwrap();
    assert_eq!(stopped.state, AppRunState::Stopped);
    assert_eq!(stopped.run.unwrap().stop_origin, Some(Origin::MainWindow));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_configuration_marks_the_run_as_needing_a_restart() {
    let setup = setup().await;
    let app = setup.library.add_app(NewApp::new(key("web"), "sleep 30"), vec![], vec![], Origin::MainWindow).unwrap();
    setup.sync().await;
    let (_, mut events) = setup.remote.subscribe();
    setup.remote.start(app.id, None, Origin::MainWindow).await.unwrap();
    until(&mut events, reached(AppRunState::Running)).await;

    let changes = AppChanges { command_line: Some("sleep 31".into()), ..Default::default() };
    setup.library.edit_app(app.id, changes, Origin::MainWindow).unwrap();
    setup.sync().await;
    until(&mut events, |event| matches!(event, AppEvent::AppStateChanged(status) if status.is_restart_needed)).await;
    setup.remote.stop_every_run(Origin::MainWindow).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_the_connection_stops_every_run() {
    let setup = setup().await;
    let pid_file = setup.fixture.path().join("pid");
    let command = format!("echo $$ > '{}'; sleep 30", pid_file.display());
    let app = setup.library.add_app(NewApp::new(key("web"), command), vec![], vec![], Origin::MainWindow).unwrap();
    setup.sync().await;
    let (_, mut events) = setup.remote.subscribe();
    setup.remote.start(app.id, None, Origin::MainWindow).await.unwrap();
    until(&mut events, reached(AppRunState::Running)).await;
    let group: i32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
    assert!(process_group_exists(group));

    // The app quits or crashes: its end of the pipe closes.
    drop(events);
    drop(setup.remote);
    tokio::time::timeout(PATIENCE, setup.server).await.expect("the core ended").unwrap();
    assert!(!process_group_exists(group));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_connection_fails_calls_and_ends_streams() {
    let setup = setup().await;
    setup.sync().await;
    let (_, mut events) = setup.remote.subscribe();
    setup.server.abort();

    tokio::time::timeout(PATIENCE, setup.remote.closed()).await.expect("noticed the loss");
    assert!(!setup.remote.is_connected());
    assert!(events.recv().await.is_none());
    assert!(matches!(setup.remote.start_all(Origin::MainWindow).await, Err(AppdError::RemoteUnavailable(_))));
}

#[tokio::test(flavor = "multi_thread")]
async fn reports_errors_in_the_cores_words_and_scans_folders_there() {
    let setup = setup().await;
    setup.sync().await;
    let unknown = engine::Id::new();
    assert_eq!(setup.remote.start(unknown, None, Origin::MainWindow).await, Err(AppdError::AppNotFound(unknown)));

    std::fs::write(setup.folder.join("package.json"), r#"{"scripts": {"dev": "vite"}}"#).unwrap();
    let suggestions = setup.remote.scan_folder(setup.folder.to_str().unwrap()).await.unwrap();
    assert!(suggestions.iter().any(|suggestion| suggestion.command_line.contains("dev")), "{suggestions:?}");
    assert!(setup.remote.orphans().await.unwrap().is_empty());
    assert!(setup.remote.listeners().await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn refuses_a_core_that_speaks_another_protocol() {
    let (client, mut server): (DuplexStream, DuplexStream) = tokio::io::duplex(1024);
    let hello = format!("{{\"kind\":\"hello\",\"protocol\":{},\"version\":\"9.9.9\"}}\n", PROTOCOL_VERSION + 1);
    server.write_all(hello.as_bytes()).await.unwrap();
    let (reader, writer) = tokio::io::split(client);
    let error = Remote::connect(reader, writer).await.err().unwrap();
    assert!(matches!(&error, AppdError::RemoteUnavailable(reason) if reason.contains("9.9.9")), "{error:?}");
    let _ = Arc::new(server);
}
