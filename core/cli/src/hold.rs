//! `appd hold <project> [service…]`: the session behind `appd start`. It
//! connects to the shared core, starts the Services there and keeps the
//! connection open for as long as any of them is active, so the core keeps
//! them running after `appd start` exits.

use std::process::ExitCode;
use std::time::Duration;

use engine::remote::{Client, shared};
use engine::{Id, Origin, ProjectLibrary, ServiceState, default_storage_root};
use tokio::task::JoinSet;

use crate::resolve;

pub fn run(library: ProjectLibrary, query: &str, queries: &[String]) -> Result<ExitCode, String> {
    let project = resolve::project(&library.projects(), query)?;
    let mut requested: Vec<Id> = Vec::new();
    for query in queries {
        let service = resolve::service(&project, query)?;
        if !requested.contains(&service.id) {
            requested.push(service.id);
        }
    }
    let tracked: Vec<Id> = if requested.is_empty() {
        project
            .services
            .iter()
            .filter(|service| !service.is_excluded_from_start_all)
            .map(|service| service.id)
            .collect()
    } else {
        requested.clone()
    };
    if tracked.is_empty() {
        return Err(format!("{} has no Services to start.", project.name));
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
        remote.set_projects(library.projects()).await.map_err(|error| error.message())?;
        let (_, mut events) = remote.subscribe();

        if requested.is_empty() {
            remote.start_all(project.id, Origin::Cli).await.map_err(|error| error.message())?;
        } else {
            let mut starts = JoinSet::new();
            for service_id in &requested {
                let remote = remote.clone();
                let service_id = *service_id;
                starts.spawn(async move { remote.start(service_id, None, Origin::Cli).await });
            }
            while let Some(result) = starts.join_next().await {
                match result {
                    Ok(Ok(_)) => {}
                    Ok(Err(error)) => return Err(error.message()),
                    Err(error) => return Err(format!("Starting a Service failed: {error}")),
                }
            }
        }

        let project_now = library.project(project.id).map_err(|error| error.message())?;
        for service_id in &tracked {
            let status = remote.status(*service_id);
            if status.state == ServiceState::Failed {
                let key = project_now.service(*service_id).map(|service| service.key.to_string()).unwrap_or_default();
                let reason = status
                    .run
                    .and_then(|run| run.failure.map(|failure| failure.message()))
                    .unwrap_or_else(|| "it failed.".into());
                return Err(format!("{key} failed: {reason}"));
            }
        }

        let expected: Vec<(Id, Option<Id>)> =
            tracked.iter().map(|service_id| (*service_id, remote.status(*service_id).run.map(|run| run.id))).collect();
        loop {
            let still_active = expected.iter().any(|(service_id, run_id)| {
                let status = remote.status(*service_id);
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
