//! What only Windows can diagnose: `cmd.exe` doesn't find a command and says
//! so in the system's language, into a log.

#![cfg(windows)]

mod common;

use common::*;
use engine::{AppEvent, AppRunState, AppdError, Id, Origin, Termination};

#[tokio::test(flavor = "multi_thread")]
async fn a_command_cmd_cannot_find_is_failed_with_command_not_found() {
    let s = Apps::new();
    let app = s.app(&format!("definitely-not-a-command-{}", &Id::new().to_string()[..8]));
    let (_, mut events) = s.manager.subscribe();
    s.manager.start(app.id, None, Origin::MainWindow).await.unwrap();

    let seen = events_until(&mut events, app.id, is_run_ended).await;
    let Some(AppEvent::RunEnded(run)) = seen.last() else { panic!() };
    assert_eq!(run.termination, Some(Termination::Exited { code: 1 }));
    assert_eq!(run.failure, Some(AppdError::CommandNotFound));
    assert_eq!(s.manager.status(app.id).state, AppRunState::Failed);
}
