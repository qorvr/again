mod desktop;
mod gnome;
mod storage;
mod tracker;

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use desktop::{DesktopIndex, relaunch_app};
use storage::{
    AppSettings, ClosedApp, load_history, load_settings, save_history, save_settings,
    sync_autostart,
};
use tracker::{
    ActiveWindow, DisplayBackend, build_external_closed_window, is_ignored, poll_proc_apps,
    poll_windows,
};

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
    proc_map: HashMap<String, ActiveWindow>,
    settings: AppSettings,
    backend: DisplayBackend,
    desktop_index: DesktopIndex,
    shortcut_error: Option<String>,
    next_id: u64,
}

impl InnerState {
    fn snapshot(&self) -> AppSnapshot {
        let mut combined: HashMap<String, ActiveWindow> = self.active_map.clone();
        for (k, v) in &self.proc_map {
            let already_listed = combined.values().any(|w| {
                w.desktop_id.is_some() && w.desktop_id == v.desktop_id
                    || w.app_name.eq_ignore_ascii_case(&v.app_name)
            });
            if !already_listed {
                combined.insert(k.clone(), v.clone());
            }
        }
        let mut active_windows: Vec<ActiveWindow> = combined.into_values().collect();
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
        let _ = win.set_skip_taskbar(true);
        let _ = win.center();
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
        let _ = app.emit("popup-shown", ());
    }
}

fn socket_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        return PathBuf::from(dir).join("again.sock");
    }
    let uid = std::env::var("UID").unwrap_or_else(|_| "0".to_string());
    PathBuf::from(format!("/tmp/again-{uid}.sock"))
}

fn try_send_toggle() -> bool {
    let path = socket_path();
    if let Ok(mut stream) = UnixStream::connect(&path) {
        let _ = stream.write_all(b"toggle\n");
        let _ = stream.flush();
        return true;
    }
    false
}

#[derive(Deserialize)]
struct ClosedWindowEvent {
    event: String,
    #[serde(default)]
    wm_class: String,
    #[serde(default)]
    app_id: String,
    #[serde(default)]
    title: String,
    pid: Option<u32>,
}

fn record_closed_window(guard: &mut InnerState, win: ActiveWindow, now: u64) -> bool {
    if win.command.is_empty() && win.desktop_id.is_none() {
        return false;
    }
    if win.pid == Some(std::process::id()) || is_ignored(&win, &guard.settings.ignore_apps) {
        return false;
    }
    let duplicate = guard.history.iter().take(6).any(|h| {
        let same_app = (h.desktop_id.is_some() && h.desktop_id == win.desktop_id)
            || (!h.wm_class.is_empty() && h.wm_class.eq_ignore_ascii_case(&win.wm_class))
            || h.app_name.eq_ignore_ascii_case(&win.app_name);
        same_app && now.saturating_sub(h.closed_at) <= 3
    });
    if duplicate {
        return false;
    }
    guard.next_id = guard.next_id.saturating_add(1);
    let icon_data_url = guard
        .desktop_index
        .resolve_icon_data_url(win.icon_name.as_deref(), &win.wm_class);
    let entry = ClosedApp {
        id: format!("{now}-{}", guard.next_id),
        app_name: win.app_name,
        window_title: win.window_title,
        wm_class: win.wm_class,
        desktop_id: win.desktop_id,
        command: win.command,
        category: win.category,
        icon_name: win.icon_name,
        icon_data_url,
        closed_at: now,
        pinned: false,
        reopen_count: 0,
    };
    guard.history.insert(0, entry);
    let max_history = guard.settings.max_history;
    enforce_max_history(&mut guard.history, max_history);
    true
}

fn spawn_ipc_listener(app: AppHandle, state: SharedState) {
    let path = socket_path();
    let _ = std::fs::remove_file(&path);
    let Ok(listener) = UnixListener::bind(&path) else {
        return;
    };
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));

    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                continue;
            };
            let mut buf = [0u8; 4096];
            if let Ok(n) = stream.read(&mut buf) {
                let msg = String::from_utf8_lossy(&buf[..n]).trim().to_string();
                if msg == "toggle" {
                    toggle_popup(&app);
                } else if msg.starts_with('{')
                    && let Ok(ev) = serde_json::from_str::<ClosedWindowEvent>(&msg)
                    && ev.event == "closed"
                    && let Ok(mut guard) = state.0.lock()
                    && guard.settings.tracking_enabled
                {
                    let win = build_external_closed_window(
                        ev.wm_class,
                        ev.app_id,
                        ev.title,
                        ev.pid,
                        &guard.desktop_index,
                    );
                    if record_closed_window(&mut guard, win, now_unix()) {
                        let _ = save_history(&guard.history);
                        let _ = app.emit("state-updated", guard.snapshot());
                    }
                }
            }
        }
    });
}

fn register_shortcut(app: &AppHandle, shortcut: &str) -> Result<(), String> {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();

    // On GNOME (especially Wayland), custom keybindings work globally across all apps
    // without double-firing against X11 XGrabKey.
    if gnome::is_gnome_session() && gnome::sync_gnome_keybinding(shortcut).is_ok() {
        return Ok(());
    }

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

            let (backend, tracking, ignore_apps, prev_map, prev_proc) = {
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
                    guard.proc_map.clone(),
                )
            };
            if !tracking {
                continue;
            }

            let (win_res, proc_res) = {
                let Ok(guard) = state.0.lock() else {
                    continue;
                };
                (
                    poll_windows(backend, &prev_map, &guard.desktop_index, &ignore_apps),
                    poll_proc_apps(&prev_proc, &guard.desktop_index, &ignore_apps),
                )
            };

            let (next_proc, closed_proc) = proc_res;
            let mut changed = next_proc.len() != prev_proc.len()
                || next_proc.keys().any(|k| !prev_proc.contains_key(k));
            let mut history_dirty = false;

            if let Ok(mut guard) = state.0.lock() {
                let now = now_unix();
                guard.proc_map = next_proc;
                for win in closed_proc {
                    if record_closed_window(&mut guard, win, now) {
                        changed = true;
                        history_dirty = true;
                    }
                }

                if let Some((next_map, closed_wins)) = win_res {
                    if next_map.len() != prev_map.len()
                        || next_map.keys().any(|k| !prev_map.contains_key(k))
                    {
                        changed = true;
                    }
                    guard.active_map = next_map;
                    for win in closed_wins {
                        if record_closed_window(&mut guard, win, now) {
                            changed = true;
                            history_dirty = true;
                        }
                    }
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let settings = load_settings();
    let mut history = load_history();
    let backend = DisplayBackend::detect();
    let mut desktop_index = DesktopIndex::load();

    // Hydrate real PC icons for any persisted history entries missing icon_data_url
    for item in &mut history {
        if item.icon_data_url.is_none() {
            let icon_hint = item.icon_name.clone().or_else(|| {
                desktop_index
                    .lookup(&item.wm_class, item.desktop_id.as_deref())
                    .and_then(|e| e.icon_name.clone())
            });
            item.icon_data_url =
                desktop_index.resolve_icon_data_url(icon_hint.as_deref(), &item.wm_class);
        }
    }

    // Perform initial baseline scans so ALL currently open apps (Wayland + X11) are tracked immediately
    let active_map = poll_windows(
        backend,
        &HashMap::new(),
        &desktop_index,
        &settings.ignore_apps,
    )
    .map(|(m, _)| m)
    .unwrap_or_default();
    let (proc_map, _) = poll_proc_apps(&HashMap::new(), &desktop_index, &settings.ignore_apps);

    let start_hidden = std::env::args().any(|a| a == "--hidden");
    let want_toggle = std::env::args().any(|a| a == "--toggle");
    if want_toggle && try_send_toggle() {
        return;
    }

    let shared = SharedState(Arc::new(Mutex::new(InnerState {
        history,
        active_map,
        proc_map,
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
                let _ = win.set_skip_taskbar(true);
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

            spawn_ipc_listener(handle.clone(), setup_state.clone());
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
