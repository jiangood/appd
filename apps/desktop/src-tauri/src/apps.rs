//! Starting and stopping Apps. A failure to start (a port conflict, a
//! missing command) is part of the App's status, not an error here. A start
//! blocked by a taken port also returns what the UI asks the user.

use engine::{AppRunState, AppStatus, AppdError, Id, Listener, Origin, RunStats};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::bridge::CommandResult;
use crate::listeners::ListenerDetails;
use crate::{AppState, Core};

/// A start that Failed because its port is taken, waiting for the user to
/// stop the holder, start on another port, or cancel.
#[derive(Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BlockedStart {
    app_id: Id,
    port: u16,
    /// Who holds the port; `None` if appd can't see it.
    holder: Option<ListenerDetails>,
    /// The port a start could use instead; `None` if none within 100 above is free.
    next_free_port: Option<u16>,
    /// The names of the Apps that depend on it, which may still expect its Port.
    dependents: Vec<String>,
}

/// Starts the App, on `port` instead of its Port if given (for this Run
/// only). Returns the question to ask if its port is taken.
#[tauri::command]
#[specta::specta]
pub async fn start_app(
    state: tauri::State<'_, AppState>,
    app_id: Id,
    port: Option<u16>,
) -> CommandResult<Option<BlockedStart>> {
    if let Some(result) =
        crate::lan::call(&state, "start_app", serde_json::json!({ "app_id": app_id, "port": port })).await
    {
        return result;
    }
    let core = state.core()?;
    let status = core.targets.start(app_id, port, Origin::MainWindow).await?;
    blocked_start(core, &status).await
}

#[tauri::command]
#[specta::specta]
pub async fn stop_app(state: tauri::State<'_, AppState>, app_id: Id) -> CommandResult {
    if let Some(result) = crate::lan::call(&state, "stop_app", serde_json::json!({ "app_id": app_id })).await {
        return result;
    }
    state.core()?.targets.stop(app_id, Origin::MainWindow).await?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn restart_app(state: tauri::State<'_, AppState>, app_id: Id) -> CommandResult<Option<BlockedStart>> {
    if let Some(result) = crate::lan::call(&state, "restart_app", serde_json::json!({ "app_id": app_id })).await {
        return result;
    }
    let core = state.core()?;
    let status = core.targets.restart(app_id, Origin::MainWindow).await?;
    blocked_start(core, &status).await
}

/// What the App's active Run uses now, measured where it runs; `None`
/// without one. Given the previous sample of the same Run, it says the CPU
/// use since then.
#[tauri::command]
#[specta::specta]
pub async fn run_stats(
    state: tauri::State<'_, AppState>,
    app_id: Id,
    previous: Option<RunStats>,
) -> CommandResult<Option<RunStats>> {
    if let Some(result) =
        crate::lan::call(&state, "run_stats", serde_json::json!({ "app_id": app_id, "previous": previous })).await
    {
        return result;
    }
    Ok(state.core()?.targets.run_stats(app_id, previous).await?)
}

/// "Stop it and start": stops whatever holds the port, then starts the App.
#[tauri::command]
#[specta::specta]
pub async fn stop_holder_and_start(
    state: tauri::State<'_, AppState>,
    app_id: Id,
    holder: Listener,
) -> CommandResult<Option<BlockedStart>> {
    if let Some(result) =
        crate::lan::call(&state, "stop_holder_and_start", serde_json::json!({ "app_id": app_id, "holder": holder }))
            .await
    {
        return result;
    }
    let core = state.core()?;
    let app = core.library.app(app_id)?;
    core.targets.stop_listener(&app.execution_target, &holder, Origin::MainWindow).await?;
    let status = core.targets.start(app_id, None, Origin::MainWindow).await?;
    blocked_start(core, &status).await
}

/// Starts every included App, Dependencies first. A blocked App Fails with
/// its port conflict; nothing is asked.
#[tauri::command]
#[specta::specta]
pub async fn start_all(state: tauri::State<'_, AppState>) -> CommandResult {
    if let Some(result) = crate::lan::call(&state, "start_all", serde_json::json!({})).await {
        return result;
    }
    Ok(state.core()?.targets.start_all(Origin::MainWindow).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn stop_all(state: tauri::State<'_, AppState>) -> CommandResult {
    if let Some(result) = crate::lan::call(&state, "stop_all", serde_json::json!({})).await {
        return result;
    }
    Ok(state.core()?.targets.stop_all(Origin::MainWindow).await?)
}

async fn blocked_start(core: &Core, status: &AppStatus) -> CommandResult<Option<BlockedStart>> {
    let failure = status.run.as_ref().and_then(|run| run.failure.clone());
    let (AppRunState::Failed, Some(AppdError::PortConflict { port, owner })) = (status.state, failure) else {
        return Ok(None);
    };
    let app_id = status.app_id;
    let next_free_port = core.targets.next_free_port(app_id).await?;
    let app = core.library.app(app_id)?;
    let apps = core.library.apps();
    Ok(Some(BlockedStart {
        app_id,
        port,
        holder: owner.map(|owner| ListenerDetails::new(app.execution_target.clone(), *owner, &apps)),
        next_free_port,
        dependents: core.library.dependents(app_id).iter().map(|app| app.key.to_string()).collect(),
    }))
}

#[cfg(test)]
mod tests {
    use engine::{AppChanges, Key, NewApp};

    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn a_start_blocked_by_a_taken_port_says_who_holds_it_and_where_else_to_start() {
        let root = std::env::temp_dir().join(format!("appd-blocked-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let core = Core::open_in_process(&root).unwrap();
        // This test process holds the port, so it is a holder appd won't stop.
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        let web = NewApp { port: Some(port.into()), ..NewApp::new(Key::new("web").unwrap(), "sleep 30") };
        let worker = NewApp::new(Key::new("worker").unwrap(), "sleep 30");
        let apps = core.library.add_apps(vec![web, worker], Origin::Cli).unwrap();
        let (web, worker) = (&apps[0], &apps[1]);
        let changes = AppChanges { dependencies: Some(vec![web.id]), ..Default::default() };
        core.library.edit_app(worker.id, changes, Origin::Cli).unwrap();

        let status = core.targets.start(web.id, None, Origin::MainWindow).await.unwrap();
        let blocked = blocked_start(&core, &status).await.unwrap().expect("the start is blocked");

        assert_eq!(blocked.port, port);
        let next = blocked.next_free_port.expect("a free port above it");
        assert!(next > port && next <= port + 100);
        assert_eq!(blocked.dependents, ["worker"]);
        let holder = blocked.holder.expect("this process holds it");
        assert_eq!(holder.listener.pid, std::process::id() as i32);
        assert_eq!(holder.reason_not_stoppable, Some(AppdError::ListenerIsAppd.message()));

        let started = core.targets.start(web.id, Some(next), Origin::MainWindow).await.unwrap();
        assert!(blocked_start(&core, &started).await.unwrap().is_none());
        core.targets.stop_every_run(Origin::MainWindow).await;
        let _ = std::fs::remove_dir_all(root);
    }
}
