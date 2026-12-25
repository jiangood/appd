//! The app's own settings, kept in the `settings` block of the storage root's
//! one `config.json`. Earlier versions kept them in
//! `~/.config/io.github.jiangood.appd/settings.json` (Windows:
//! `%APPDATA%\io.github.jiangood.appd\settings.json`); that file is read once
//! and migrated into `config.json`.

use std::path::PathBuf;
use std::sync::Mutex;

use engine::AppdError;
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::AppState;
use crate::bridge::CommandResult;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub appearance: Appearance,
    /// Points, for the log and the commands in App rows.
    pub log_font_size: u8,
    /// Whether appd starts by itself when the user signs in.
    pub launch_at_login: bool,
    /// Whether a start at login also runs Start All for every App.
    pub start_all_on_login: bool,
    /// Whether other computers on the local network may drive this appd.
    pub lan_access: bool,
    /// The password those computers sign in with.
    pub lan_password: String,
    /// Other appd instances this one can connect to, kept on this computer.
    pub servers: Vec<ServerConfig>,
    /// The server this app is showing; `None` for this computer.
    pub active_server: Option<String>,
}

/// Another computer's appd that this one can connect to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfig {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub password: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum Appearance {
    /// Follows the desktop's light or dark style.
    #[default]
    System,
    Light,
    Dark,
}

/// The log font sizes Settings offers, as on macOS.
pub const LOG_FONT_SIZES: [u8; 6] = [10, 11, 12, 13, 14, 16];

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            appearance: Appearance::System,
            log_font_size: 12,
            launch_at_login: false,
            start_all_on_login: false,
            lan_access: false,
            lan_password: String::new(),
            servers: Vec::new(),
            active_server: None,
        }
    }
}

/// What the settings block holds: the settings, and what the app has told the
/// user once, which isn't a setting.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    #[serde(flatten)]
    settings: Settings,
    /// Whether closing the window has said that appd keeps running (`lifecycle`).
    #[serde(default)]
    has_explained_close: bool,
    /// Whether Connect your agents opened by itself at a launch, as versions
    /// before the welcome did: also a sign the app was opened before.
    #[serde(default)]
    has_offered_agents: bool,
    /// The first-run welcome and checklist; `None` until the first launch
    /// that has them decides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    onboarding: Option<Onboarding>,
}

/// Where the user is in the first run: whether the welcome was finished
/// or skipped, whether the Get started checklist is over (dismissed,
/// complete, or never shown to someone who used appd before), and
/// whether an App has been Running, which the checklist keeps ticked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", default)]
pub struct Onboarding {
    pub has_seen_welcome: bool,
    pub is_checklist_done: bool,
    pub has_started_app: bool,
}

/// What the first run starts from: the saved record, if any, and whether
/// this app was opened before the welcome existed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OnboardingLaunch {
    pub onboarding: Option<Onboarding>,
    pub has_opened_before: bool,
}

pub struct SettingsStore {
    /// The storage root whose `config.json` holds the settings; `None` when
    /// there is no folder, so settings last for the session.
    root: Option<PathBuf>,
    stored: Mutex<Stored>,
}

impl SettingsStore {
    /// The settings in `root/config.json`, migrating the earlier `settings.json`
    /// in `legacy_path` when `config.json` has no settings block yet.
    pub fn open(root: Option<PathBuf>, legacy_path: Option<PathBuf>) -> SettingsStore {
        let stored = root
            .as_ref()
            .and_then(|root| engine::read_settings(root).ok().flatten())
            .and_then(|value| serde_json::from_value::<Stored>(value).ok());
        let store = SettingsStore { root, stored: Mutex::new(stored.clone().unwrap_or_default()) };
        if stored.is_none() {
            let legacy = legacy_path
                .and_then(|path| std::fs::read(path).ok())
                .and_then(|data| serde_json::from_slice::<Stored>(&data).ok());
            if let Some(legacy) = legacy {
                *store.stored.lock().unwrap() = legacy.clone();
                let _ = store.write(legacy);
            }
        }
        store
    }

    pub fn get(&self) -> Settings {
        self.stored.lock().unwrap().settings.clone()
    }

    /// Reads the settings block again after Import Configuration replaced it;
    /// a file without `settings` resets them to their defaults.
    pub fn reload(&self) {
        let stored = self
            .root
            .as_ref()
            .and_then(|root| engine::read_settings(root).ok().flatten())
            .and_then(|value| serde_json::from_value::<Stored>(value).ok())
            .unwrap_or_default();
        *self.stored.lock().unwrap() = stored;
    }

    fn save(&self, settings: Settings) -> Result<(), AppdError> {
        let stored = Stored { settings, ..self.stored.lock().unwrap().clone() };
        self.write(stored)
    }

    pub fn has_explained_close(&self) -> bool {
        self.stored.lock().unwrap().has_explained_close
    }

    /// Remembers that closing the window has said so; for this session
    /// only if the file can't be written.
    pub fn set_explained_close(&self) {
        let stored = Stored { has_explained_close: true, ..self.stored.lock().unwrap().clone() };
        if self.write(stored).is_err() {
            self.stored.lock().unwrap().has_explained_close = true;
        }
    }

    pub fn onboarding_launch(&self) -> OnboardingLaunch {
        let stored = self.stored.lock().unwrap();
        OnboardingLaunch {
            onboarding: stored.onboarding,
            has_opened_before: stored.has_offered_agents || stored.has_explained_close,
        }
    }

    /// Remembers the first run's progress; for this session only if the
    /// file can't be written, so the welcome never shows twice in one.
    pub fn set_onboarding(&self, onboarding: Onboarding) {
        let stored = Stored { onboarding: Some(onboarding), ..self.stored.lock().unwrap().clone() };
        if self.write(stored).is_err() {
            self.stored.lock().unwrap().onboarding = Some(onboarding);
        }
    }

    fn write(&self, stored: Stored) -> Result<(), AppdError> {
        if let Some(root) = &self.root {
            let value = serde_json::to_value(&stored).expect("settings serialize");
            engine::write_settings(root, value)?;
        }
        *self.stored.lock().unwrap() = stored;
        Ok(())
    }
}

#[tauri::command]
#[specta::specta]
pub fn settings(state: tauri::State<'_, AppState>) -> Settings {
    state.settings.get()
}

/// Saves the settings and applies them.
#[tauri::command]
#[specta::specta]
pub async fn save_settings(
    state: tauri::State<'_, AppState>,
    app: tauri::AppHandle,
    settings: Settings,
) -> CommandResult {
    let log_font_size = if LOG_FONT_SIZES.contains(&settings.log_font_size) {
        settings.log_font_size
    } else {
        Settings::default().log_font_size
    };
    let settings = Settings { log_font_size, ..settings };
    state.settings.save(settings.clone())?;
    // A changed server list or active server reconnects on the next call.
    {
        let mut remote = state.remote.lock().await;
        *remote = Default::default();
    }
    crate::lan::apply(&app, &settings);
    Ok(())
}

/// Where this computer answers once LAN access is on, e.g. `192.168.1.5:47820`.
#[tauri::command]
#[specta::specta]
pub fn lan_address() -> Option<String> {
    crate::lan::address()
}

/// Where the first run stands, and whether appd was used before it existed.
#[tauri::command]
#[specta::specta]
pub fn onboarding(state: tauri::State<'_, AppState>) -> OnboardingLaunch {
    state.settings.onboarding_launch()
}

#[tauri::command]
#[specta::specta]
pub fn save_onboarding(state: tauri::State<'_, AppState>, onboarding: Onboarding) {
    state.settings.set_onboarding(onboarding);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root() -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("appd-settings-{}", Id::new()));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    use engine::Id;

    #[test]
    fn saves_and_reopens_settings_in_config_json() {
        let root = temp_root();
        let store = SettingsStore::open(Some(root.clone()), None);
        assert_eq!(store.get(), Settings::default());

        let changed = Settings { appearance: Appearance::Dark, log_font_size: 14, ..Settings::default() };
        store.save(changed.clone()).unwrap();
        assert_eq!(SettingsStore::open(Some(root.clone()), None).get(), changed);
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join("config.json")).unwrap()).unwrap();
        assert_eq!(json["settings"]["appearance"], "dark");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn migrates_the_earlier_settings_json() {
        let root = temp_root();
        let legacy = root.join("settings.json");
        std::fs::write(&legacy, r#"{"logFontSize":14,"hasOfferedAgents":true}"#).unwrap();
        let store = SettingsStore::open(Some(root.join("data")), Some(legacy));
        assert_eq!(store.get().log_font_size, 14);
        assert_eq!(store.onboarding_launch(), OnboardingLaunch { onboarding: None, has_opened_before: true });
        assert!(root.join("data/config.json").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn remembers_explaining_the_close_apart_from_the_settings() {
        let root = temp_root();
        let store = SettingsStore::open(Some(root.clone()), None);
        assert!(!store.has_explained_close());
        store.set_explained_close();
        let changed = Settings { log_font_size: 14, ..Settings::default() };
        store.save(changed.clone()).unwrap();
        let reopened = SettingsStore::open(Some(root.clone()), None);
        assert!(reopened.has_explained_close());
        assert_eq!(reopened.get(), changed);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn remembers_the_first_run_and_who_opened_the_app_before_it() {
        let root = temp_root();
        let store = SettingsStore::open(Some(root.clone()), None);
        assert_eq!(store.onboarding_launch(), OnboardingLaunch { onboarding: None, has_opened_before: false });
        let onboarding = Onboarding { has_seen_welcome: true, ..Onboarding::default() };
        store.set_onboarding(onboarding);
        store.save(Settings { log_font_size: 14, ..Settings::default() }).unwrap();
        let reopened = SettingsStore::open(Some(root.clone()), None);
        assert_eq!(reopened.onboarding_launch().onboarding, Some(onboarding));
        assert_eq!(reopened.get().log_font_size, 14);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn reload_reads_imported_settings_and_resets_when_omitted() {
        let root = temp_root();
        let store = SettingsStore::open(Some(root.clone()), None);
        store.save(Settings { log_font_size: 14, ..Settings::default() }).unwrap();
        engine::write_settings(&root, serde_json::json!({"logFontSize": 16})).unwrap();
        store.reload();
        assert_eq!(store.get().log_font_size, 16);
        std::fs::write(root.join("config.json"), r#"{"schemaVersion":2,"apps":[]}"#).unwrap();
        store.reload();
        assert_eq!(store.get(), Settings::default());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn missing_fields_take_their_defaults() {
        let settings: Settings = serde_json::from_str(r#"{"editorCommand":"zed","automaticPortMove":false}"#).unwrap();
        assert_eq!(settings, Settings::default());
    }
}
