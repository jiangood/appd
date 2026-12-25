//! Listeners for the Ports view and the port-conflict question. Who owns a
//! Listener and whether it may be stopped are decided by the core; the UI
//! only shows the result.

use engine::{App, Listener, Origin};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::AppState;
use crate::bridge::CommandResult;

/// A Listener with what the UI says about it.
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ListenerDetails {
    pub(crate) listener: Listener,
    /// Who it belongs to, e.g. the App's key, or "Unmanaged".
    owner: String,
    /// Why appd won't stop it; `None` if it can.
    pub(crate) reason_not_stoppable: Option<String>,
}

impl ListenerDetails {
    pub fn new(listener: Listener, apps: &[App]) -> ListenerDetails {
        ListenerDetails {
            owner: listener.owner_description(apps),
            reason_not_stoppable: listener.reason_not_stoppable().map(|reason| reason.message()),
            listener,
        }
    }
}

/// Every Listener on this machine, scanned now. The Ports view polls this
/// while it is visible.
#[tauri::command]
#[specta::specta]
pub async fn listeners(state: tauri::State<'_, AppState>) -> CommandResult<Vec<ListenerDetails>> {
    if let Some(result) = crate::lan::call(&state, "listeners", serde_json::json!({})).await {
        return result;
    }
    let core = state.core()?;
    let apps = core.library.apps();
    let listeners = core.targets.listeners().await;
    Ok(listeners.into_iter().map(|listener| ListenerDetails::new(listener, &apps)).collect())
}

/// Stops a Listener: its App for a Run's, otherwise its processes (the UI
/// confirms first). Returns once it has ended.
#[tauri::command]
#[specta::specta]
pub async fn stop_listener(state: tauri::State<'_, AppState>, listener: Listener) -> CommandResult {
    if let Some(result) = crate::lan::call(&state, "stop_listener", serde_json::json!({ "listener": listener })).await {
        return result;
    }
    Ok(state.core()?.targets.stop_listener(&listener, Origin::MainWindow).await?)
}
