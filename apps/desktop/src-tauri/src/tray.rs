//! The tray icon and its menu: Apps with any active or Failed state;
//! Start / Stop / Restart per App, Start All / Stop All; warnings about
//! Unmanaged Listeners holding a configured Port; a red dot on the icon
//! while any App is Failed.
//!
//! It reads the core directly, not the window, so it stays current while the
//! window is closed. Its actions carry `Origin::MenuBar`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use engine::{App, AppRunState, AppStatus, AppdError, Id, Origin, PortWarning, app_label, port_warnings};
use tauri::image::Image;
use tauri::menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{App as TauriApp, AppHandle, Manager, Wry};

use crate::lifecycle::{self, Reveal};
use crate::{AppState, Core};

/// How often Listeners are scanned for the Port warnings. A native menu
/// can't say when it opens, unlike the macOS panel, which scans while open.
const LISTENER_SCAN: Duration = Duration::from_secs(5);
/// Changes this close together rebuild the menu once.
const SETTLE: Duration = Duration::from_millis(100);
/// Longer failure messages are cut, so the menu stays narrow.
const MAX_SUMMARY: usize = 60;

/// What a menu item does.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Show(Reveal),
    Start(Id),
    Stop(Id),
    Restart(Id),
    StartAll,
    StopAll,
    OpenWindow,
    Quit,
}

/// The menu's content, compared to the last one so an unchanged menu isn't
/// rebuilt (rebuilding closes it while open on some desktops).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrayMenu {
    warnings: Vec<String>,
    actions: Vec<(&'static str, Action)>,
    apps: Vec<AppRow>,
    has_failure: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct AppRow {
    /// e.g. "● web · Running · :3000".
    label: String,
    actions: Vec<(&'static str, Action)>,
}

impl TrayMenu {
    pub fn new(apps: &[App], statuses: &HashMap<Id, AppStatus>, warnings: &[PortWarning]) -> TrayMenu {
        let state = |id: Id| statuses.get(&id).map_or(AppRunState::Stopped, |status| status.state);
        let is_any_stoppable = apps.iter().any(|app| {
            statuses.get(&app.id).is_some_and(|status| status.state.is_active() || status.state == AppRunState::Failed)
        });
        let mut actions = Vec::new();
        if apps.iter().any(|app| !app.manual) {
            actions.push(("Start All", Action::StartAll));
        }
        if is_any_stoppable {
            actions.push(("Stop All", Action::StopAll));
        }
        let rows = apps
            .iter()
            .filter(|app| {
                let state = state(app.id);
                state.is_active() || state == AppRunState::Failed
            })
            .map(|app| {
                let status = statuses.get(&app.id);
                let state = status.map_or(AppRunState::Stopped, |status| status.state);
                let is_live = matches!(state, AppRunState::Starting | AppRunState::Running);
                let mut actions = vec![("Show in appd", Action::Show(Reveal::App { app_id: app.id }))];
                if is_live {
                    actions.push(("Restart", Action::Restart(app.id)));
                    actions.push(("Stop", Action::Stop(app.id)));
                } else if state != AppRunState::Stopping {
                    actions.push(("Start", Action::Start(app.id)));
                }
                AppRow { label: format!("{} {} · {}", glyph(state), app.key, summary(status)), actions }
            })
            .collect();
        TrayMenu {
            warnings: warnings.iter().map(|warning| warning_text(warning, apps)).collect(),
            actions,
            apps: rows,
            has_failure: apps.iter().any(|app| state(app.id) == AppRunState::Failed),
        }
    }
}

/// The state glyphs' shapes in text: a dot (Running), a dotted ring
/// (Starting, Stopping), a diamond (Failed), a ring (Stopped, Exited).
fn glyph(state: AppRunState) -> &'static str {
    match state {
        AppRunState::Running => "●",
        AppRunState::Starting | AppRunState::Stopping => "◌",
        AppRunState::Failed => "◆",
        AppRunState::Stopped | AppRunState::Exited => "○",
    }
}

/// A short status, e.g. "Running · :3000" or "Failed · Command not found."
fn summary(status: Option<&AppStatus>) -> String {
    let Some(status) = status else { return "Stopped".into() };
    let run = status.run.as_ref();
    let text = match status.state {
        AppRunState::Stopped => "Stopped".into(),
        AppRunState::Starting => "Starting…".into(),
        AppRunState::Running => match run.and_then(|run| run.port) {
            Some(port) => format!("Running · :{port}"),
            None => "Running".into(),
        },
        AppRunState::Stopping => "Stopping…".into(),
        AppRunState::Exited => "Exited".into(),
        AppRunState::Failed => match run.and_then(|run| run.failure.as_ref()) {
            Some(failure) => format!("Failed · {}", AppdError::message(failure)),
            None => "Failed".into(),
        },
    };
    if text.chars().count() <= MAX_SUMMARY {
        return text;
    }
    let cut: String = text.chars().take(MAX_SUMMARY - 1).collect();
    format!("{}…", cut.trim_end())
}

/// e.g. "Port 3000 (web) is held by python3 (PID 123)."
fn warning_text(warning: &PortWarning, apps: &[App]) -> String {
    let owner = app_label(apps, warning.app_id).unwrap_or_else(|| "a removed app".into());
    let holder = &warning.holder;
    format!("Port {} ({owner}) is held by {} (PID {}).", warning.port, holder.name, holder.pid)
}

/// The menu items' actions by item id, for the menu's event handler.
type Actions = Arc<Mutex<HashMap<String, Action>>>;

/// Adds the tray icon, then keeps its menu current.
pub fn install(app: &TauriApp) -> tauri::Result<()> {
    let actions = Actions::default();
    let handler_actions = actions.clone();
    let mut look = Look { has_failure: false, is_taskbar_light: is_taskbar_light() };
    let tray = TrayIconBuilder::with_id("main")
        .icon(icon(look))
        .icon_as_template(true)
        .tooltip("appd")
        .show_menu_on_left_click(!cfg!(windows))
        .on_menu_event(move |app, event| {
            let action = handler_actions.lock().unwrap().get(event.id().as_ref()).cloned();
            if let Some(action) = action {
                perform(app, action);
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                lifecycle::show_window(tray.app_handle(), None);
            }
        })
        .build(app)?;
    let handle = app.handle().clone();
    let menu = TrayMenu::default();
    render(&handle, &tray, &actions, &menu)?;

    tauri::async_runtime::spawn(async move {
        let state = handle.state::<AppState>();
        let Ok(core) = state.core() else { return };
        let (_, mut library_events) = core.library.subscribe();
        let (_, mut app_events) = core.targets.subscribe();
        let mut scan = tokio::time::interval(LISTENER_SCAN);
        let mut warnings = Vec::new();
        let mut shown = menu;
        let mut shown_look = look;
        loop {
            tokio::select! {
                Some(_) = library_events.recv() => {}
                Some(_) = app_events.recv() => {}
                _ = scan.tick() => {
                    look.is_taskbar_light = is_taskbar_light();
                    let listeners: Vec<_> = core.targets.listeners().await;
                    let (apps, statuses) = current(core);
                    let statuses: Vec<AppStatus> = statuses.into_values().collect();
                    warnings = port_warnings(&apps, &statuses, &listeners);
                }
                else => return,
            }
            tokio::time::sleep(SETTLE).await;
            while library_events.try_recv().is_ok() || app_events.try_recv().is_ok() {}
            let (apps, statuses) = current(core);
            let menu = TrayMenu::new(&apps, &statuses, &warnings);
            let new_look = Look { has_failure: menu.has_failure, ..look };
            if new_look != shown_look {
                let _ = tray.set_icon(Some(icon(new_look)));
                let _ = tray.set_icon_as_template(!new_look.has_failure);
                shown_look = new_look;
            }
            if menu != shown {
                let _ = render(&handle, &tray, &actions, &menu);
                shown = menu;
            }
        }
    });
    Ok(())
}

/// The Apps and their statuses, now.
fn current(core: &Core) -> (Vec<App>, HashMap<Id, AppStatus>) {
    let apps = core.library.apps();
    let statuses = apps.iter().map(|app| (app.id, core.targets.status(app.id))).collect();
    (apps, statuses)
}

/// Builds the native menu for `menu`, replacing the items' actions.
fn render(app: &AppHandle, tray: &TrayIcon, actions: &Actions, menu: &TrayMenu) -> tauri::Result<()> {
    let mut by_id = HashMap::new();
    let mut item = |label: &str, action: Action| -> tauri::Result<MenuItem<Wry>> {
        let id = by_id.len().to_string();
        by_id.insert(id.clone(), action);
        MenuItem::with_id(app, id, escaped(label), true, None::<&str>)
    };
    let mut items: Vec<Box<dyn IsMenuItem<Wry>>> = Vec::new();
    for warning in &menu.warnings {
        items.push(Box::new(item(&format!("⚠ {warning}"), Action::Show(Reveal::Ports))?));
    }
    if !menu.warnings.is_empty() {
        items.push(Box::new(PredefinedMenuItem::separator(app)?));
    }
    for (label, action) in &menu.actions {
        items.push(Box::new(item(label, action.clone())?));
    }
    if !menu.actions.is_empty() {
        items.push(Box::new(PredefinedMenuItem::separator(app)?));
    }
    if menu.apps.is_empty() {
        items.push(Box::new(MenuItem::new(app, "No apps running", false, None::<&str>)?));
    }
    for row in &menu.apps {
        let submenu = Submenu::new(app, escaped(&row.label), true)?;
        for (label, action) in &row.actions {
            submenu.append(&item(label, action.clone())?)?;
        }
        items.push(Box::new(submenu));
    }
    items.push(Box::new(PredefinedMenuItem::separator(app)?));
    items.push(Box::new(item("Open appd", Action::OpenWindow)?));
    items.push(Box::new(item("Quit appd", Action::Quit)?));

    let references: Vec<&dyn IsMenuItem<Wry>> = items.iter().map(|item| item.as_ref()).collect();
    let native = Menu::with_items(app, &references)?;
    *actions.lock().unwrap() = by_id;
    tray.set_menu(Some(native))
}

/// `&` marks a mnemonic in menu labels; an App named "R&D" keeps its `&`.
fn escaped(label: &str) -> String {
    label.replace('&', "&&")
}

fn perform(app: &AppHandle, action: Action) {
    let origin = Origin::MenuBar;
    match action {
        Action::Show(reveal) => lifecycle::show_window(app, Some(reveal)),
        Action::OpenWindow => lifecycle::show_window(app, None),
        Action::Quit => lifecycle::quit(app, origin),
        action => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                let state = app.state::<AppState>();
                let Ok(core) = state.core() else { return };
                let _ = match action {
                    Action::Start(id) => core.targets.start(id, None, origin).await.map(drop),
                    Action::Stop(id) => core.targets.stop(id, origin).await.map(drop),
                    Action::Restart(id) => core.targets.restart(id, origin).await.map(drop),
                    Action::StartAll => core.targets.start_all(origin).await,
                    Action::StopAll => core.targets.stop_all(origin).await,
                    Action::Show(_) | Action::OpenWindow | Action::Quit => Ok(()),
                };
            });
        }
    }
}

/// How the tray icon looks.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    /// A red dot, while any App is Failed.
    has_failure: bool,
    /// Dark on a light Windows taskbar, white elsewhere.
    is_taskbar_light: bool,
}

#[cfg(windows)]
fn is_taskbar_light() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::w;
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&raw mut size),
        )
    };
    result.is_ok() && value == 1
}

#[cfg(not(windows))]
fn is_taskbar_light() -> bool {
    false
}

fn icon(Look { has_failure, is_taskbar_light }: Look) -> Image<'static> {
    let ink: u32 = if is_taskbar_light { 0x1C } else { 255 };
    const SIZE: usize = 32;
    const SAMPLES: usize = 4;
    // The lowercase a from icon.svg, mapped onto the 32 px tray canvas.
    let scale = 24.0 / 520.0;
    let left = (SIZE as f64 - 500.0 * scale) / 2.0;
    let top = 4.0;
    let (bowl_x, bowl_y) = (left + 220.0 * scale, top + 300.0 * scale);
    let (bowl_outer, bowl_inner) = (220.0 * scale, 100.0 * scale);
    let (stem_left, stem_top) = (left + 380.0 * scale, top);
    let (stem_width, stem_height, stem_radius) = (120.0 * scale, 520.0 * scale, 60.0 * scale);
    let in_stem = |x: f64, y: f64| {
        if x < stem_left || x > stem_left + stem_width || y < stem_top || y > stem_top + stem_height {
            return false;
        }
        let cx = x.clamp(stem_left + stem_radius, stem_left + stem_width - stem_radius);
        let cy = y.clamp(stem_top + stem_radius, stem_top + stem_height - stem_radius);
        (x - cx).powi(2) + (y - cy).powi(2) <= stem_radius * stem_radius
    };
    let in_glyph = |x: f64, y: f64| {
        let distance_squared = (x - bowl_x).powi(2) + (y - bowl_y).powi(2);
        let in_bowl = bowl_inner.powi(2) <= distance_squared && distance_squared <= bowl_outer.powi(2);
        in_bowl || in_stem(x, y)
    };
    let dot = (27.5, 5.0, 4.0);
    let dot_clearance = 0.5;
    let distance_to_dot = |x: f64, y: f64| ((x - dot.0).powi(2) + (y - dot.1).powi(2)).sqrt();
    let mut rgba = vec![0u8; SIZE * SIZE * 4];
    for py in 0..SIZE {
        for px in 0..SIZE {
            let (mut white, mut red) = (0, 0);
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let x = px as f64 + (sx as f64 + 0.5) / SAMPLES as f64;
                    let y = py as f64 + (sy as f64 + 0.5) / SAMPLES as f64;
                    if has_failure && distance_to_dot(x, y) <= dot.2 {
                        red += 1;
                    } else if in_glyph(x, y) && !(has_failure && distance_to_dot(x, y) <= dot.2 + dot_clearance) {
                        white += 1;
                    }
                }
            }
            let total = (SAMPLES * SAMPLES) as u32;
            let (white, red) = (white as u32, red as u32);
            let pixel = &mut rgba[(py * SIZE + px) * 4..][..4];
            if white + red > 0 {
                let alpha = (white + red) * 255 / total;
                let channel =
                    |white_value: u32, red_value: u32| ((white * white_value + red * red_value) / (white + red)) as u8;
                pixel.copy_from_slice(&[channel(ink, 0xE5), channel(ink, 0x48), channel(ink, 0x4D), alpha as u8]);
            }
        }
    }
    Image::new_owned(rgba, SIZE as u32, SIZE as u32)
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use engine::{AppLibrary, Key, NewApp, Run};

    use super::*;

    struct Library {
        library: AppLibrary,
        root: std::path::PathBuf,
    }

    impl Library {
        fn new() -> Library {
            let root = std::env::temp_dir().join(format!("appd-tray-{}-{}", std::process::id(), Id::new()));
            std::fs::create_dir_all(&root).unwrap();
            let library = AppLibrary::open(&root).unwrap();
            Library { library, root }
        }

        fn add(&self, keys: &[&str]) -> Vec<App> {
            let working_directory = self.root.to_string_lossy().into_owned();
            let apps = keys
                .iter()
                .map(|key| {
                    let mut app = NewApp::new(Key::new(key.to_lowercase()).unwrap(), "sleep 1");
                    app.working_directory = working_directory.clone();
                    app
                })
                .collect();
            self.library.add_apps(apps, Origin::Cli).unwrap()
        }
    }

    impl Drop for Library {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn status(app_id: Id, state: AppRunState, failure: Option<AppdError>) -> (Id, AppStatus) {
        let run = Run {
            id: Id::new(),
            app_id,
            origin: Origin::MainWindow,
            started_at: SystemTime::now(),
            ended_at: None,
            termination: None,
            failure,
            stop_origin: None,
            was_force_killed: false,
            port: None,
            port_change: None,
            is_port_unresponsive: false,
        };
        let status =
            AppStatus { app_id, state, run: Some(run), awaited_dependencies: Vec::new(), is_restart_needed: false };
        (app_id, status)
    }

    fn titles(actions: &[(&'static str, Action)]) -> Vec<&'static str> {
        actions.iter().map(|(title, _)| *title).collect()
    }

    #[test]
    fn shows_apps_with_an_active_or_failed_state() {
        let library = Library::new();
        let apps = library.add(&["web", "api", "site"]);
        let statuses = HashMap::from([status(apps[0].id, AppRunState::Running, None)]);
        let menu = TrayMenu::new(&apps, &statuses, &[]);
        assert_eq!(menu.apps.len(), 1);
        assert!(!menu.has_failure);
        assert_eq!(titles(&menu.actions), ["Start All", "Stop All"]);
        let web = &menu.apps[0];
        assert_eq!(web.label, "● web · Running");
        assert_eq!(titles(&web.actions), ["Show in appd", "Restart", "Stop"]);
    }

    #[test]
    fn a_failed_app_says_why_and_marks_the_icon() {
        let library = Library::new();
        let apps = library.add(&["web"]);
        let statuses = HashMap::from([status(apps[0].id, AppRunState::Failed, Some(AppdError::CommandNotFound))]);
        let menu = TrayMenu::new(&apps, &statuses, &[]);
        assert!(menu.has_failure);
        assert_eq!(menu.apps[0].label, format!("◆ web · Failed · {}", AppdError::CommandNotFound.message()));
    }

    #[test]
    fn long_summaries_are_cut() {
        let failure = AppdError::ShellNotFound("x".repeat(200));
        let (_, failed) = status(Id::new(), AppRunState::Failed, Some(failure));
        let text = summary(Some(&failed));
        assert_eq!(text.chars().count(), MAX_SUMMARY);
        assert!(text.ends_with('…'));
    }

    #[test]
    fn labels_keep_their_ampersands() {
        assert_eq!(escaped("R&D"), "R&&D");
    }

    const PLAIN: Look = Look { has_failure: false, is_taskbar_light: false };

    #[test]
    fn the_failure_icon_has_a_red_dot() {
        let (plain, failed) = (icon(PLAIN), icon(Look { has_failure: true, ..PLAIN }));
        let pixel = |image: &Image, x: usize, y: usize| image.rgba()[(y * 32 + x) * 4..][..4].to_vec();
        assert_eq!(pixel(&plain, 16, 8), [255, 255, 255, 255], "the top of the a");
        assert_eq!(pixel(&plain, 30, 6)[3], 0, "no dot");
        assert_eq!(pixel(&failed, 30, 6), [0xE5, 0x48, 0x4D, 255]);
        assert_eq!(pixel(&failed, 16, 24), pixel(&plain, 16, 24), "the bottom of the a is untouched");
    }

    #[test]
    fn the_icon_is_dark_on_a_light_taskbar() {
        let light = Look { is_taskbar_light: true, ..PLAIN };
        let pixel = |image: &Image, x: usize, y: usize| image.rgba()[(y * 32 + x) * 4..][..4].to_vec();
        assert_eq!(pixel(&icon(light), 16, 8), [0x1C, 0x1C, 0x1C, 255]);
        let failed = icon(Look { has_failure: true, ..light });
        assert_eq!(pixel(&failed, 30, 6), [0xE5, 0x48, 0x4D, 255], "the same red dot");
    }
}
