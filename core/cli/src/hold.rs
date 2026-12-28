//! `appd hold [app…]`: the session behind `appd start`. It connects to the
//! shared core, starts the Apps there and keeps the connection open for as
//! long as any of them is active, so the core keeps them running after
//! `appd start` exits.

use std::time::Duration;

use engine::{AppRunState, Id, Origin};

use crate::context::Context;
use crate::resolve;

pub fn run(context: &Context, queries: &[String]) -> Result<(), String> {
    let library = context.library()?;
    let apps = library.apps();
    let mut requested: Vec<Id> = Vec::new();
    for query in queries {
        let app = resolve::app(&apps, query)?;
        if !requested.contains(&app.id) {
            requested.push(app.id);
        }
    }
    let tracked: Vec<Id> = if requested.is_empty() {
        apps.iter().filter(|app| !app.manual).map(|app| app.id).collect()
    } else {
        requested.clone()
    };
    if tracked.is_empty() {
        return Err(if apps.is_empty() {
            "No Apps yet. Add one with `appd add`.".into()
        } else {
            "No Apps to start.".into()
        });
    }

    let remote = context.connect()?;
    let runtime = context.runtime()?;
    runtime.block_on(async {
        remote.set_library(library.snapshot()).await.map_err(|error| error.message())?;
        let (_, mut events) = remote.subscribe();
        if requested.is_empty() {
            remote.start_all(Origin::Cli).await.map_err(|error| error.message())?;
        } else {
            for app_id in &requested {
                remote.start(*app_id, None, Origin::Cli).await.map_err(|error| error.message())?;
            }
        }
        for app_id in &tracked {
            let status = remote.status(*app_id);
            if status.state == AppRunState::Failed {
                let key = library.app(*app_id).map(|app| app.key.to_string()).unwrap_or_default();
                let reason = Context::failure_reason(&status).unwrap_or_else(|| "it failed.".into());
                return Err(format!("{key} failed: {reason}"));
            }
        }
        let expected: Vec<(Id, Option<Id>)> =
            tracked.iter().map(|app_id| (*app_id, remote.status(*app_id).run.map(|run| run.id))).collect();
        loop {
            let still_active = expected.iter().any(|(app_id, run_id)| {
                let status = remote.status(*app_id);
                status.state.is_active()
                    && run_id.is_none_or(|run_id| status.run.as_ref().is_some_and(|run| run.id == run_id))
            });
            if !still_active {
                break;
            }
            tokio::select! {
                event = events.recv() => {
                    if event.is_none() {
                        break;
                    }
                }
                _ = tokio::time::sleep(Duration::from_secs(1)) => {}
            }
        }
        Ok(())
    })
}
