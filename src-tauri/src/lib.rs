mod desktop;
mod storage;
mod tracker;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter, Manager, State, WindowEvent,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use desktop::{DesktopIndex, relaunch_app};
use storage::{
    AppSettings, ClosedApp, load_history, load_settings, save_history, save_settings,
    sync_autostart,
};
use tracker::{ActiveWindow, DisplayBackend, poll_windows};

#[derive(Debug, Clone, Serialize)]
pub struct AppSnapshot {
    pub history: Vec<ClosedApp>,
    pub active_windows: Vec<ActiveWindow>,
    pub settings: AppSettings,
    pub backend_label: &'static str,
    pub shortcut_error: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SettingsPatch {
    pub shortcut: Option<String>,
    pub max_history: Option<usize>,
    pub tracking_enabled: Option<bool>,
    pub auto_hide_on_reopen: Option<bool>,
    pub sound_fx: Option<bool>,
    pub always_on_top: Option<bool>,
    pub autostart: Option<bool>,
    pub ignore_apps: Option<Vec<String>>,
}

struct InnerState {
    history: Vec<ClosedApp>,
    active_map: HashMap<String, ActiveWindow>,
    settings: AppSettings,
    backend: DisplayBackend,
    desktop_index: DesktopIndex,
    shortcut_error: Option<String>,
    next_id: u64,
}

impl InnerState {
    fn snapshot(&self) -> AppSnapshot {
        let mut active_windows: Vec<ActiveWindow> = self.active_map.values().cloned().collect();
        active_windows.sort_by(|a, b| a.app_name.to_lowercase().cmp(&b.app_name.to_lowercase()));
        AppSnapshot {
            history: self.history.clone(),
            active_windows,
            settings: self.settings.clone(),
            backend_label: self.backend.label(),
            shortcut_error: self.shortcut_error.clone(),
        }
    }
}

#[derive(Clone)]
struct SharedState(Arc<Mutex<InnerState>>);

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn toggle_popup(app: &AppHandle) {
    let Some(win) = app.get_webview_window("main") else {
        return;
    };
    let visible = win.is_visible().unwrap_or(false);
    if visible {
        let _ = win.hide();
    } else {
        let _ = win.center();
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
        let _ = app.emit("popup-shown", ());
    }
}

fn show_popup(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
        let _ = app.emit("popup-shown", ());
    }
}

fn register_shortcut(app: &AppHandle, shortcut: &str) -> Result<(), String> {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    let app_handle = app.clone();
    gs.on_shortcut(shortcut, move |_app, _shortcut, event| {
        if event.state() == ShortcutState::Pressed {
            toggle_popup(&app_handle);
        }
    })
    .map_err(|err| format!("Could not register '{shortcut}': {err}"))
}

fn emit_snapshot(app: &AppHandle, state: &SharedState) {
    if let Ok(guard) = state.0.lock() {
        let _ = app.emit("state-updated", guard.snapshot());
    }
}

#[tauri::command]
fn get_snapshot(state: State<'_, SharedState>) -> Result<AppSnapshot, String> {
    state
        .0
        .lock()
        .map(|s| s.snapshot())
        .map_err(|_| "State lock error".to_string())
}

#[tauri::command]
fn reopen_app(
    id: String,
    app: AppHandle,
    state: State<'_, SharedState>,
) -> Result<AppSnapshot, String> {
    let (desktop_id, command, auto_hide) = {
        let guard = state.0.lock().map_err(|_| "State lock error".to_string())?;
        let item = guard
            .history
            .iter()
            .find(|h| h.id == id)
            .ok_or_else(|| "Application entry not found.".to_string())?;
        (
            item.desktop_id.clone(),
            item.command.clone(),
            guard.settings.auto_hide_on_reopen,
        )
    };

    relaunch_app(desktop_id.as_deref(), &command)?;

    let snapshot = {
        let mut guard = state.0.lock().map_err(|_| "State lock error".to_string())?;
        if let Some(item) = guard.history.iter_mut().find(|h| h.id == id) {
            item.reopen_count = item.reopen_count.saturating_add(1);
        }
        let _ = save_history(&guard.history);
        guard.snapshot()
    };

    let _ = app.emit("state-updated", &snapshot);
    if auto_hide
        && let Some(win) = app.get_webview_window("main")
    {
        let _ = win.hide();
    }
    Ok(snapshot)
}

#[tauri::command]
fn reopen_last(app: AppHandle, state: State<'_, SharedState>) -> Result<AppSnapshot, String> {
    let id = {
        let guard = state.0.lock().map_err(|_| "State lock error".to_string())?;
        guard
            .history
            .first()
            .map(|h| h.id.clone())
            .ok_or_else(|| "No recently closed applications yet.".to_string())?
    };
    reopen_app(id, app, state)
}

#[tauri::command]
fn toggle_pin(
    id: String,
    app: AppHandle,
    state: State<'_, SharedState>,
) -> Result<AppSnapshot, String> {
    let snapshot = {
        let mut guard = state.0.lock().map_err(|_| "State lock error".to_string())?;
        if let Some(item) = guard.history.iter_mut().find(|h| h.id == id) {
            item.pinned = !item.pinned;
        }
        guard.history.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.closed_at.cmp(&a.closed_at))
        });
        let _ = save_history(&guard.history);
        guard.snapshot()
    };
    let _ = app.emit("state-updated", &snapshot);
    Ok(snapshot)
}

#[tauri::command]
fn remove_history_item(
    id: String,
    app: AppHandle,
    state: State<'_, SharedState>,
) -> Result<AppSnapshot, String> {
    let snapshot = {
        let mut guard = state.0.lock().map_err(|_| "State lock error".to_string())?;
        guard.history.retain(|h| h.id != id);
        let _ = save_history(&guard.history);
        guard.snapshot()
    };
    let _ = app.emit("state-updated", &snapshot);
    Ok(snapshot)
}

#[tauri::command]
fn clear_history(
    include_pinned: bool,
    app: AppHandle,
    state: State<'_, SharedState>,
) -> Result<AppSnapshot, String> {
    let snapshot = {
        let mut guard = state.0.lock().map_err(|_| "State lock error".to_string())?;
        if include_pinned {
            guard.history.clear();
        } else {
            guard.history.retain(|h| h.pinned);
        }
        let _ = save_history(&guard.history);
        guard.snapshot()
    };
    let _ = app.emit("state-updated", &snapshot);
    Ok(snapshot)
}

#[tauri::command]
fn ignore_app(
    name: String,
    app: AppHandle,
    state: State<'_, SharedState>,
) -> Result<AppSnapshot, String> {
    let normalized = name.trim().to_lowercase();
    if normalized.is_empty() {
        return get_snapshot(state);
    }
    let snapshot = {
        let mut guard = state.0.lock().map_err(|_| "State lock error".to_string())?;
        if !guard
            .settings
            .ignore_apps
            .iter()
            .any(|i| i.eq_ignore_ascii_case(&normalized))
        {
            guard.settings.ignore_apps.push(normalized);
            let _ = save_settings(&guard.settings);
        }
        guard.snapshot()
    };
    let _ = app.emit("state-updated", &snapshot);
    Ok(snapshot)
}

#[tauri::command]
fn update_settings(
    patch: SettingsPatch,
    app: AppHandle,
    state: State<'_, SharedState>,
) -> Result<AppSnapshot, String> {
    let (prev_shortcut, new_shortcut, autostart_changed, new_autostart, aot_changed, new_aot) = {
        let mut guard = state.0.lock().map_err(|_| "State lock error".to_string())?;
        let prev_shortcut = guard.settings.shortcut.clone();
        let mut new_shortcut = None;

        if let Some(sc) = patch.shortcut {
            let trimmed = sc.trim().to_string();
            if !trimmed.is_empty() && trimmed != prev_shortcut {
                new_shortcut = Some(trimmed);
            }
        }
        if let Some(max_h) = patch.max_history {
            let clamped = max_h.clamp(10, 200);
            guard.settings.max_history = clamped;
            enforce_max_history(&mut guard.history, clamped);
            let _ = save_history(&guard.history);
        }
        if let Some(tracking) = patch.tracking_enabled {
            guard.settings.tracking_enabled = tracking;
        }
        if let Some(auto_hide) = patch.auto_hide_on_reopen {
            guard.settings.auto_hide_on_reopen = auto_hide;
        }
        if let Some(sound) = patch.sound_fx {
            guard.settings.sound_fx = sound;
        }
        let mut aot_changed = false;
        let mut new_aot = guard.settings.always_on_top;
        if let Some(aot) = patch.always_on_top {
            guard.settings.always_on_top = aot;
            aot_changed = true;
            new_aot = aot;
        }
        let mut autostart_changed = false;
        let mut new_autostart = guard.settings.autostart;
        if let Some(auto) = patch.autostart {
            guard.settings.autostart = auto;
            autostart_changed = true;
            new_autostart = auto;
        }
        if let Some(ignores) = patch.ignore_apps {
            let mut clean: Vec<String> = ignores
                .into_iter()
                .map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty())
                .collect();
            clean.sort();
            clean.dedup();
            guard.settings.ignore_apps = clean;
        }
        let _ = save_settings(&guard.settings);
        (
            prev_shortcut,
            new_shortcut,
            autostart_changed,
            new_autostart,
            aot_changed,
            new_aot,
        )
    };

    if let Some(sc) = new_shortcut {
        match register_shortcut(&app, &sc) {
            Ok(()) => {
                if let Ok(mut guard) = state.0.lock() {
                    guard.settings.shortcut = sc;
                    guard.shortcut_error = None;
                    let _ = save_settings(&guard.settings);
                }
            }
            Err(err) => {
                // Re-register previous shortcut so user is never left without one
                let _ = register_shortcut(&app, &prev_shortcut);
                if let Ok(mut guard) = state.0.lock() {
                    guard.shortcut_error = Some(err.clone());
                }
                emit_snapshot(&app, &state);
                return Err(err);
            }
        }
    }

    if autostart_changed {
        let _ = sync_autostart(new_autostart);
    }
    if aot_changed
        && let Some(win) = app.get_webview_window("main")
    {
        let _ = win.set_always_on_top(new_aot);
    }

    let snapshot = state
        .0
        .lock()
        .map(|g| g.snapshot())
        .map_err(|_| "State lock error".to_string())?;
    let _ = app.emit("state-updated", &snapshot);
    Ok(snapshot)
}

#[tauri::command]
fn hide_window(app: AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.hide();
    }
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

fn enforce_max_history(history: &mut Vec<ClosedApp>, max: usize) {
    history.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.closed_at.cmp(&a.closed_at))
    });
    let pinned_count = history.iter().filter(|h| h.pinned).count();
    let keep = pinned_count.max(max);
    if history.len() > keep {
        history.truncate(keep);
    }
}

fn spawn_tracker(app: AppHandle, state: SharedState) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(750));

            let (backend, tracking, ignore_apps, prev_map) = {
                let Ok(guard) = state.0.lock() else {
                    continue;
                };
                if !guard.settings.tracking_enabled {
                    continue;
                }
                (
                    guard.backend,
                    guard.settings.tracking_enabled,
                    guard.settings.ignore_apps.clone(),
                    guard.active_map.clone(),
                )
            };
            if !tracking {
                continue;
            }

            let poll_res = {
                let Ok(guard) = state.0.lock() else {
                    continue;
                };
                poll_windows(backend, &prev_map, &guard.desktop_index, &ignore_apps)
            };

            let Some((next_map, closed)) = poll_res else {
                continue;
            };

            let mut changed = next_map.len() != prev_map.len()
                || next_map.keys().any(|k| !prev_map.contains_key(k));
            let mut history_dirty = false;

            if let Ok(mut guard) = state.0.lock() {
                guard.active_map = next_map;
                let now = now_unix();
                for win in closed {
                    if win.command.is_empty() && win.desktop_id.is_none() {
                        continue;
                    }
                    let duplicate = guard.history.iter().take(5).any(|h| {
                        h.wm_class == win.wm_class
                            && h.window_title == win.window_title
                            && now.saturating_sub(h.closed_at) <= 2
                    });
                    if duplicate {
                        continue;
                    }
                    guard.next_id = guard.next_id.saturating_add(1);
                    let entry = ClosedApp {
                        id: format!("{now}-{}", guard.next_id),
                        app_name: win.app_name,
                        window_title: win.window_title,
                        wm_class: win.wm_class,
                        desktop_id: win.desktop_id,
                        command: win.command,
                        category: win.category,
                        closed_at: now,
                        pinned: false,
                        reopen_count: 0,
                    };
                    guard.history.insert(0, entry);
                    let max_history = guard.settings.max_history;
                    enforce_max_history(&mut guard.history, max_history);
                    changed = true;
                    history_dirty = true;
                }
                if history_dirty {
                    let _ = save_history(&guard.history);
                }
                if changed {
                    let _ = app.emit("state-updated", guard.snapshot());
                }
            }
        }
    });
}

fn setup_tray(app: &AppHandle, state: SharedState) -> tauri::Result<()> {
    let open_item = MenuItem::with_id(app, "open", "Open Again", true, None::<&str>)?;
    let reopen_item = MenuItem::with_id(app, "reopen", "Reopen Last Closed", true, None::<&str>)?;
    let toggle_item =
        MenuItem::with_id(app, "toggle_track", "Pause / Resume Tracking", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit Again", true, None::<&str>)?;

    let menu = Menu::with_items(app, &[&open_item, &reopen_item, &toggle_item, &sep, &quit_item])?;

    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/32x32.png"))?;

    TrayIconBuilder::with_id("again-tray")
        .icon(icon)
        .tooltip("Again — Recently Closed Apps")
        .menu(&menu)
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "open" => show_popup(app),
            "reopen" => {
                let target = {
                    state.0.lock().ok().and_then(|g| {
                        g.history
                            .first()
                            .map(|h| (h.id.clone(), h.desktop_id.clone(), h.command.clone()))
                    })
                };
                if let Some((id, did, cmd)) = target
                    && relaunch_app(did.as_deref(), &cmd).is_ok()
                    && let Ok(mut g) = state.0.lock()
                {
                    if let Some(item) = g.history.iter_mut().find(|h| h.id == id) {
                        item.reopen_count = item.reopen_count.saturating_add(1);
                    }
                    let _ = save_history(&g.history);
                    let _ = app.emit("state-updated", g.snapshot());
                }
            }
            "toggle_track" => {
                if let Ok(mut g) = state.0.lock() {
                    g.settings.tracking_enabled = !g.settings.tracking_enabled;
                    let _ = save_settings(&g.settings);
                    let _ = app.emit("state-updated", g.snapshot());
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_popup(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let settings = load_settings();
    let history = load_history();
    let backend = DisplayBackend::detect();
    let desktop_index = DesktopIndex::load();

    // Perform an initial baseline scan so already-open apps are tracked immediately
    let active_map = poll_windows(
        backend,
        &HashMap::new(),
        &desktop_index,
        &settings.ignore_apps,
    )
    .map(|(m, _)| m)
    .unwrap_or_default();

    let start_hidden = std::env::args().any(|a| a == "--hidden");
    let shared = SharedState(Arc::new(Mutex::new(InnerState {
        history,
        active_map,
        settings: settings.clone(),
        backend,
        desktop_index,
        shortcut_error: None,
        next_id: 0,
    })));

    let setup_state = shared.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(shared)
        .setup(move |app| {
            let handle = app.handle().clone();

            if let Some(win) = app.get_webview_window("main") {
                let _ = win.set_skip_taskbar(false);
                let _ = win.set_always_on_top(settings.always_on_top);
                if let Ok(icon) = tauri::image::Image::from_bytes(include_bytes!("../icons/128x128.png")) {
                    let _ = win.set_icon(icon);
                }
                if start_hidden {
                    let _ = win.hide();
                } else {
                    let _ = win.show();
                    let _ = win.set_focus();
                }
            }

            if let Err(err) = register_shortcut(&handle, &settings.shortcut)
                && let Ok(mut guard) = setup_state.0.lock()
            {
                guard.shortcut_error = Some(err);
            }

            if let Err(err) = setup_tray(&handle, setup_state.clone()) {
                eprintln!("Again tray setup failed: {err}");
            }
            spawn_tracker(handle, setup_state);
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            reopen_app,
            reopen_last,
            toggle_pin,
            remove_history_item,
            clear_history,
            ignore_app,
            update_settings,
            hide_window,
            quit_app,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Again");
}
