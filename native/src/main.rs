#![cfg_attr(all(not(test), target_os = "windows"), windows_subsystem = "windows")]

// Again (cross-platform native client)
//
// Runs as one tiny native app across Linux (Wayland + X11), Windows (8/8.1/10/11),
// and macOS (12 through latest) with zero browser engine behind it.
//
// On Linux, this entry point:
//   1. Handles `--toggle` immediately so pressing your shortcut feels instant.
//   2. Keeps only one copy running using a lock file (`again.lock`).
//   3. Listens on a small local Unix socket (`again.sock`) for toggles and
//      instant open/close events from `again-procwatch` or the GNOME extension.
//   4. Falls back to a cached `/proc` scan if `again-procwatch` isn't running.
//   5. Uses Wayland when available and falls back automatically to pure-Rust X11
//      (override with `--backend=x11` or `--backend=wayland`).

#[cfg(target_os = "linux")]
#[path = "../../src-tauri/src/desktop.rs"]
mod desktop;
#[cfg(target_os = "linux")]
#[path = "../../src-tauri/src/gnome.rs"]
mod gnome;
#[cfg(target_os = "macos")]
mod macos;
mod render;
#[path = "../../src-tauri/src/storage.rs"]
mod storage;
#[cfg(target_os = "linux")]
#[path = "../../src-tauri/src/tracker.rs"]
mod tracker;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "linux")]
mod x11;
#[cfg(target_os = "linux")]
mod xkb;

#[cfg(target_os = "windows")]
fn main() {
    windows::run();
}

#[cfg(target_os = "macos")]
fn main() {
    macos::run();
}

#[cfg(target_os = "linux")]
mod linux_main {
use std::collections::HashMap;
use std::ffi::c_void;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use crate::desktop::DesktopIndex;
use crate::gnome;
use crate::storage::{ClosedApp, load_history, load_settings, save_history};
use crate::tracker::{
    self, ActiveWindow, DisplayBackend, ProcCache, build_external_closed_window, is_ignored,
    poll_proc_apps, poll_windows, resolve_proc_window,
};
use crate::wayland::{SharedCore, load_theme, run_event_loop};
use crate::x11;

unsafe extern "C" {
    fn pipe2(fds: *mut RawFd, flags: i32) -> i32;
    fn write(fd: RawFd, buf: *const c_void, count: usize) -> isize;
    fn flock(fd: RawFd, operation: i32) -> i32;
}

const O_CLOEXEC: i32 = 0o2000000;
const O_NONBLOCK: i32 = 0o4000;

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn socket_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        return PathBuf::from(dir).join("again.sock");
    }
    PathBuf::from(format!("/tmp/again-{}.sock", tracker::current_uid()))
}

fn lock_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        return PathBuf::from(dir).join("again.lock");
    }
    PathBuf::from(format!("/tmp/again-{}.lock", tracker::current_uid()))
}

fn acquire_instance_lock() -> Option<std::fs::File> {
    const LOCK_EX: i32 = 2;
    const LOCK_NB: i32 = 4;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path())
        .ok()?;
    let rc = unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) };
    if rc == 0 { Some(file) } else { None }
}

fn try_send_toggle() -> bool {
    let path = socket_path();
    for attempt in 0..3 {
        if let Ok(mut stream) = UnixStream::connect(&path) {
            let _ = stream.write_all(b"toggle\n");
            let _ = stream.flush();
            return true;
        }
        if attempt < 2 {
            std::thread::sleep(Duration::from_millis(40));
        }
    }
    false
}

fn notify_ui(wakeup_fd: RawFd) {
    let byte: u8 = 1;
    unsafe {
        let _ = write(wakeup_fd, &byte as *const u8 as *const c_void, 1);
    }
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

fn record_closed_window(
    core: &mut SharedCore,
    win: ActiveWindow,
    now: u64,
    next_id: &mut u64,
) -> bool {
    if win.command.is_empty() && win.desktop_id.is_none() {
        return false;
    }
    if win.pid == Some(std::process::id()) || is_ignored(&win, &core.settings.ignore_apps) {
        return false;
    }
    let duplicate = core.history.iter().take(6).any(|h| {
        let same_app = (h.desktop_id.is_some() && h.desktop_id == win.desktop_id)
            || (!h.wm_class.is_empty() && h.wm_class.eq_ignore_ascii_case(&win.wm_class))
            || h.app_name.eq_ignore_ascii_case(&win.app_name);
        same_app && now.saturating_sub(h.closed_at) <= 3
    });
    if duplicate {
        return false;
    }
    *next_id = next_id.saturating_add(1);
    let entry = ClosedApp {
        id: format!("{now}-{next_id}"),
        app_name: win.app_name,
        window_title: win.window_title,
        wm_class: win.wm_class,
        desktop_id: win.desktop_id,
        command: win.command,
        category: win.category,
        icon_name: win.icon_name,
        icon_data_url: None,
        closed_at: now,
        pinned: false,
        reopen_count: 0,
    };
    core.history.insert(0, entry);
    core.history.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.closed_at.cmp(&a.closed_at))
    });
    let pinned_count = core.history.iter().filter(|h| h.pinned).count();
    let keep = pinned_count.max(core.settings.max_history);
    if core.history.len() > keep {
        core.history.truncate(keep);
    }
    true
}

pub fn main() {
    let start_hidden = std::env::args().any(|a| a == "--hidden");
    let want_toggle = std::env::args().any(|a| a == "--toggle");
    let force_x11 = std::env::args().any(|a| a == "--backend=x11");
    let force_wayland = std::env::args().any(|a| a == "--backend=wayland");
    if want_toggle && try_send_toggle() {
        return;
    }

    let Some(_instance_lock) = acquire_instance_lock() else {
        if want_toggle {
            for _ in 0..10 {
                std::thread::sleep(Duration::from_millis(60));
                if try_send_toggle() {
                    break;
                }
            }
        }
        return;
    };

    let settings = load_settings();
    let mut history = load_history();
    let mut stripped = false;
    for item in &mut history {
        if item.icon_data_url.take().is_some() {
            stripped = true;
        }
    }
    if stripped {
        let _ = save_history(&history);
    }

    if gnome::is_gnome_session() {
        let _ = gnome::sync_gnome_keybinding(&settings.shortcut);
    }

    let backend = DisplayBackend::detect();
    let desktop_index = Arc::new(DesktopIndex::load());
    let mut proc_cache = ProcCache::default();
    let active_map = poll_windows(backend, &HashMap::new(), &desktop_index, &settings.ignore_apps)
        .map(|(m, _)| m)
        .unwrap_or_default();
    let (proc_map, _) = poll_proc_apps(
        &HashMap::new(),
        &mut proc_cache,
        &desktop_index,
        &settings.ignore_apps,
    );

    let mut fds = [0 as RawFd; 2];
    if unsafe { pipe2(fds.as_mut_ptr(), O_CLOEXEC | O_NONBLOCK) } != 0 {
        panic!("pipe2 failed");
    }
    let wakeup_r = unsafe { OwnedFd::from_raw_fd(fds[0]) };
    let wakeup_w = unsafe { OwnedFd::from_raw_fd(fds[1]) };
    let wake_fd_ipc = wakeup_w.as_raw_fd();
    let wake_fd_trk = wakeup_w.as_raw_fd();

    let next_id = Arc::new(Mutex::new(0u64));
    let last_procwatch = Arc::new(AtomicU64::new(0));
    let core = Arc::new(Mutex::new(SharedCore {
        history,
        settings: settings.clone(),
        theme: load_theme(),
        toggle_requested: false,
        data_dirty: false,
        start_visible: !start_hidden,
    }));

    // Unix socket IPC thread (toggle + GNOME extension closed events)
    {
        let core_ipc = Arc::clone(&core);
        let idx_ipc = Arc::clone(&desktop_index);
        let next_ipc = Arc::clone(&next_id);
        let pw_ipc = Arc::clone(&last_procwatch);
        let proc_map_seed = proc_map.clone();
        let path = socket_path();
        let _ = std::fs::remove_file(&path);
        if let Ok(listener) = UnixListener::bind(&path) {
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            std::thread::spawn(move || {
                let mut pid_windows: HashMap<u32, ActiveWindow> = HashMap::new();
                for win in proc_map_seed.values() {
                    if let Some(pid) = win.pid {
                        pid_windows.insert(pid, win.clone());
                    }
                }
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else {
                        continue;
                    };
                    let mut buf = [0u8; 4096];
                    if let Ok(n) = stream.read(&mut buf) {
                        let msg = String::from_utf8_lossy(&buf[..n]).trim().to_string();
                        if msg == "toggle" {
                            if let Ok(mut c) = core_ipc.lock() {
                                c.toggle_requested = true;
                            }
                            notify_ui(wake_fd_ipc);
                        } else if msg.starts_with('{')
                            && let Ok(ev) = serde_json::from_str::<ClosedWindowEvent>(&msg)
                        {
                            let now = now_unix();
                            match ev.event.as_str() {
                                "proc_hello" => {
                                    pw_ipc.store(now, Ordering::Relaxed);
                                }
                                "proc_open" => {
                                    pw_ipc.store(now, Ordering::Relaxed);
                                    if let Some(pid) = ev.pid
                                        && let Some(win) = resolve_proc_window(pid, &idx_ipc)
                                    {
                                        pid_windows.insert(pid, win);
                                    }
                                }
                                "proc_exit" => {
                                    pw_ipc.store(now, Ordering::Relaxed);
                                    if let Some(pid) = ev.pid
                                        && let Some(win) = pid_windows.remove(&pid)
                                    {
                                        let mut dirty = false;
                                        if let (Ok(mut c), Ok(mut nid)) =
                                            (core_ipc.lock(), next_ipc.lock())
                                            && c.settings.tracking_enabled
                                            && record_closed_window(&mut c, win, now, &mut nid)
                                        {
                                            let _ = save_history(&c.history);
                                            c.data_dirty = true;
                                            dirty = true;
                                        }
                                        if dirty {
                                            notify_ui(wake_fd_ipc);
                                        }
                                    }
                                }
                                "closed" => {
                                    let win = build_external_closed_window(
                                        ev.wm_class,
                                        ev.app_id,
                                        ev.title,
                                        ev.pid,
                                        &idx_ipc,
                                    );
                                    let mut dirty = false;
                                    if let (Ok(mut c), Ok(mut nid)) =
                                        (core_ipc.lock(), next_ipc.lock())
                                        && c.settings.tracking_enabled
                                        && record_closed_window(&mut c, win, now, &mut nid)
                                    {
                                        let _ = save_history(&c.history);
                                        c.data_dirty = true;
                                        dirty = true;
                                    }
                                    if dirty {
                                        notify_ui(wake_fd_ipc);
                                    }
                                }
                                // "opened" window events can be consumed here for instant active list
                                _ => {}
                            }
                        }
                    }
                }
            });
        }
    }

    // Background cached /proc + window tracker thread
    {
        let core_trk = Arc::clone(&core);
        let idx_trk = Arc::clone(&desktop_index);
        let next_trk = Arc::clone(&next_id);
        let pw_trk = Arc::clone(&last_procwatch);
        std::thread::spawn(move || {
            let mut prev_map = active_map;
            let mut prev_proc = proc_map;
            let mut tick: u64 = 0;
            loop {
                std::thread::sleep(Duration::from_millis(1500));
                tick = tick.wrapping_add(1);

                // When again-procwatch (Netlink cn_proc) is active, pause /proc polling
                // so idle background syscalls drop to 0/s.
                let last_pw = pw_trk.load(Ordering::Relaxed);
                let pw_alive = last_pw > 0 && now_unix().saturating_sub(last_pw) <= 60;
                if pw_alive {
                    continue;
                }

                let (tracking, ignore_apps) = {
                    let Ok(c) = core_trk.lock() else {
                        continue;
                    };
                    (c.settings.tracking_enabled, c.settings.ignore_apps.clone())
                };
                if !tracking {
                    continue;
                }

                let (next_proc, closed_proc) =
                    poll_proc_apps(&prev_proc, &mut proc_cache, &idx_trk, &ignore_apps);
                prev_proc = next_proc;

                let closed_wins = if tick.is_multiple_of(2) {
                    if let Some((nm, cw)) = poll_windows(backend, &prev_map, &idx_trk, &ignore_apps)
                    {
                        prev_map = nm;
                        cw
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                };

                if closed_proc.is_empty() && closed_wins.is_empty() {
                    continue;
                }
                let mut dirty = false;
                if let (Ok(mut c), Ok(mut nid)) = (core_trk.lock(), next_trk.lock()) {
                    let now = now_unix();
                    for win in closed_proc.into_iter().chain(closed_wins) {
                        if record_closed_window(&mut c, win, now, &mut nid) {
                            dirty = true;
                        }
                    }
                    if dirty {
                        let _ = save_history(&c.history);
                        c.data_dirty = true;
                    }
                }
                if dirty {
                    notify_ui(wake_fd_trk);
                }
            }
        });
    }

    let _keep_wakeup_w = wakeup_w;
    let use_wayland = !force_x11
        && (force_wayland || std::env::var_os("WAYLAND_DISPLAY").is_some());
    if use_wayland {
        run_event_loop(core, wakeup_r);
    } else {
        x11::run_event_loop(core, wakeup_r);
    }
}
}

#[cfg(target_os = "linux")]
fn main() {
    linux_main::main();
}
