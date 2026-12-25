//! `appd hold [app…]`: the session behind `appd start`. It connects to the
//! shared core, starts the Apps there and keeps the connection open for as
//! long as any of them is active, so the core keeps them running after
//! `appd start` exits.

use std::process::ExitCode;
use std::time::Duration;

use engine::remote::{Client, shared};
use engine::{AppLibrary, AppRunState, Id, Origin, default_storage_root};
use tokio::task::JoinSet;

use crate::resolve;

pub fn run(library: AppLibrary, queries: &[String]) -> Result<ExitCode, String> {
    let apps = library.apps();
    let mut requested: Vec<Id> = Vec::new();
    for query in queries {
        let app = resolve::app(&apps, query)?;
        if !requested.contains(&app.id) {
            requested.push(app.id);
        }
    }
    let tracked: Vec<Id> = if requested.is_empty() {
        apps.iter().filter(|app| !app.is_excluded_from_start_all).map(|app| app.id).collect()
    } else {
        requested.clone()
    };
    if tracked.is_empty() {
        return Err(if apps.is_empty() { "No Apps yet. Add one in appd.".into() } else { "No Apps to start.".into() });
    }

    let storage_root = default_storage_root();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("Couldn't start: {error}"))?;
    runtime.block_on(async move {
        let mut daemon = std::process::Command::new(
            std::env::current_exe().map_err(|error| format!("Couldn't find appd: {error}"))?,
        );
        daemon.arg("daemon").arg(&storage_root);
        let remote =
            shared::connect(&storage_root, Client::Cli, Some(daemon)).await.map_err(|error| error.message())?;
        remote.set_library(library.snapshot()).await.map_err(|error| error.message())?;
        let (_, mut events) = remote.subscribe();

        if requested.is_empty() {
            remote.start_all(Origin::Cli).await.map_err(|error| error.message())?;
        } else {
            let mut starts = JoinSet::new();
            for app_id in &requested {
                let remote = remote.clone();
                let app_id = *app_id;
                starts.spawn(async move { remote.start(app_id, None, Origin::Cli).await });
            }
            while let Some(result) = starts.join_next().await {
                match result {
                    Ok(Ok(_)) => {}
                    Ok(Err(error)) => return Err(error.message()),
                    Err(error) => return Err(format!("Starting an App failed: {error}")),
                }
            }
        }

        for app_id in &tracked {
            let status = remote.status(*app_id);
            if status.state == AppRunState::Failed {
                let key = library.app(*app_id).map(|app| app.key.to_string()).unwrap_or_default();
                let reason = status
                    .run
                    .and_then(|run| run.failure.map(|failure| failure.message()))
                    .unwrap_or_else(|| "it failed.".into());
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
        Ok(ExitCode::SUCCESS)
    })
}
