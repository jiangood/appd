//! What only Windows can diagnose: `cmd.exe` doesn't find a command and says
//! so in the system's language, into a log.

#![cfg(windows)]

mod common;

use common::*;
use localhost_core::{Id, LocalhostError, Origin, ServiceEvent, ServiceState, Termination};

#[tokio::test(flavor = "multi_thread")]
async fn a_command_cmd_cannot_find_is_failed_with_command_not_found() {
    let s = Services::new();
    let service = s.service(&format!("definitely-not-a-command-{}", &Id::new().to_string()[..8]));
    let (_, mut events) = s.manager.subscribe();
    s.manager.start(service.id, None, Origin::MainWindow).await.unwrap();

    let seen = events_until(&mut events, service.id, is_run_ended).await;
    let Some(ServiceEvent::RunEnded(run)) = seen.last() else { panic!() };
    assert_eq!(run.termination, Some(Termination::Exited { code: 1 }));
    assert_eq!(run.failure, Some(LocalhostError::CommandNotFound));
    assert_eq!(s.manager.status(service.id).state, ServiceState::Failed);
}
