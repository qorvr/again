// App and window tracking helpers (shared by both native and Tauri builds).
//
// Supports multiple Linux desktop setups:
//   - Universal `/proc` fallback (cached by PID + inode ctime so unchanged apps
//     don't re-read `cmdline` or `exe` on every tick)
//   - Window-level polling for X11 (`xprop`), Hyprland (`hyprctl`), and Sway (`swaymsg`)
//   - External event conversion for the GNOME Shell extension and `again-procwatch`

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::desktop::{DesktopIndex, classify_category};

#[derive(Debug, Clone, Serialize)]
pub struct ActiveWindow {
    pub wid: String,
    pub app_name: String,
    pub window_title: String,
    pub wm_class: String,
    pub desktop_id: Option<String>,
    pub command: Vec<String>,
    pub category: String,
    pub icon_name: Option<String>,
    pub pid: Option<u32>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DisplayBackend {
    X11,
    Hyprland,
    Sway,
    WaylandLimited,
    Unavailable,
}

impl DisplayBackend {
    pub fn detect() -> Self {
        if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() && has_bin("hyprctl") {
            return Self::Hyprland;
        }
        if std::env::var_os("SWAYSOCK").is_some() && has_bin("swaymsg") {
            return Self::Sway;
        }
        if std::env::var_os("DISPLAY").is_some() && has_bin("xprop") {
            return Self::X11;
        }
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return Self::WaylandLimited;
        }
        Self::Unavailable
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::X11 => "X11",
            Self::Hyprland => "HYPR",
            Self::Sway => "SWAY",
            Self::WaylandLimited => "WYLND",
            Self::Unavailable => "OFFLINE",
        }
    }
}

fn has_bin(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| dir.join(name).is_file())
}

pub(crate) fn current_uid() -> u32 {
    unsafe extern "C" {
        fn getuid() -> u32;
    }
    unsafe { getuid() }
}

const HELPER_SUBSTRINGS: &[&str] = &[
    "--type=",
    "--utility-sub-type=",
    "--crashpad",
    "--zygote",
    "crashpad_handler",
    "electron-crash",
    "ptyxis-agent",
    "evolution-alarm-notify",
    "update-notifier",
    "diskutilitynotify",
    "discord-rpc",
    "searchprovider",
    "calendarserver",
    "gnome-shell",
    "xdg-desktop-portal",
    "ibus-",
    "gsd-",
    "at-spi",
];

const IGNORED_EXES: &[&str] = &[
    "again",
    "bash",
    "sh",
    "zsh",
    "fish",
    "dash",
    "python",
    "python3",
    "node",
    "deno",
    "bun",
    "dbus-daemon",
    "dbus-broker",
    "pipewire",
    "wireplumber",
    "pulseaudio",
    "gvfsd",
    "dconf-service",
    "gjs",
    "gjs-console",
    "gnome-keyring-daemon",
    "gnome-session-binary",
    "xwayland",
    "mutter",
    "snapd-desktop-integration",
    "xdg-document-portal",
    "xdg-permission-store",
    "playerctl",
    "notify-send",
    "gsettings",
];

/// Cached `/proc` scan result per PID keyed by exact inode ctime so unchanged processes
/// never re-read `cmdline`/`exe` or re-run `DesktopIndex` lookups.
#[derive(Default)]
pub struct ProcCache {
    entries: HashMap<u32, ((i64, i64), Option<ActiveWindow>)>,
}

/// Universal `/proc` watcher: tracks every running user GUI application that matches
/// an installed `.desktop` entry (deb, Snap, Flatpak, or local). Works instantly on
/// Wayland AND X11 without requiring logout, reboot, or compositor-specific APIs.
pub fn poll_proc_apps(
    prev: &HashMap<String, ActiveWindow>,
    cache: &mut ProcCache,
    index: &DesktopIndex,
    ignore_apps: &[String],
) -> (HashMap<String, ActiveWindow>, Vec<ActiveWindow>) {
    let my_uid = current_uid();
    let own_pid = std::process::id();
    let mut current: HashMap<String, ActiveWindow> = HashMap::new();
    let mut live_pids: HashSet<u32> = HashSet::new();

    let Ok(entries) = fs::read_dir("/proc") else {
        return (prev.clone(), Vec::new());
    };

    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid_str) = name.to_str() else {
            continue;
        };
        if !pid_str.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        if pid == own_pid {
            continue;
        }

        let proc_path = entry.path();
        let Ok(meta) = fs::metadata(&proc_path) else {
            continue;
        };
        if meta.uid() != my_uid {
            continue;
        }
        live_pids.insert(pid);
        let stamp = (meta.ctime(), meta.ctime_nsec());

        let matched_win = if let Some((cached_stamp, cached_win)) = cache.entries.get(&pid)
            && *cached_stamp == stamp
        {
            cached_win.clone()
        } else {
            let resolved = resolve_proc_window(pid, index);
            cache.entries.insert(pid, (stamp, resolved.clone()));
            resolved
        };

        let Some(win) = matched_win else {
            continue;
        };
        if current.contains_key(&win.wid) || is_ignored(&win, ignore_apps) {
            continue;
        }
        current.insert(win.wid.clone(), win);
    }

    cache.entries.retain(|pid, _| live_pids.contains(pid));

    let closed: Vec<ActiveWindow> = prev
        .iter()
        .filter(|(k, _)| !current.contains_key(*k))
        .map(|(_, w)| w.clone())
        .collect();

    (current, closed)
}

pub fn resolve_proc_window(pid: u32, index: &DesktopIndex) -> Option<ActiveWindow> {
    let args = read_proc_command(pid)?;
    let joined = args.join(" ").to_lowercase();
    if HELPER_SUBSTRINGS.iter().any(|s| joined.contains(s)) {
        return None;
    }

    let argv0_base = Path::new(&args[0])
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::to_lowercase)
        .unwrap_or_default();
    let exe_base = read_proc_exe_name(pid).map(|s| s.to_lowercase());

    if IGNORED_EXES.contains(&argv0_base.as_str()) {
        return None;
    }
    if let Some(ref e) = exe_base
        && IGNORED_EXES.contains(&e.as_str())
    {
        return None;
    }

    // Try matching against DesktopIndex using exe name, argv0 basename, or snap/flatpak hint
    let snap_key = extract_snap_or_flatpak_key(&args);
    let desktop = index
        .lookup(snap_key.as_deref().unwrap_or(""), exe_base.as_deref())
        .or_else(|| index.lookup(&argv0_base, None))?;

    let key = format!("proc:{}", desktop.desktop_id.to_lowercase());
    Some(ActiveWindow {
        wid: key,
        app_name: desktop.name.clone(),
        window_title: desktop.name.clone(),
        wm_class: desktop.desktop_id.clone(),
        desktop_id: Some(desktop.desktop_id.clone()),
        command: desktop.exec_args.clone(),
        category: desktop.category.clone(),
        icon_name: desktop.icon_name.clone(),
        pid: Some(pid),
    })
}

fn extract_snap_or_flatpak_key(args: &[String]) -> Option<String> {
    let first = args.first()?;
    if first.starts_with("/snap/") {
        let mut parts = first.split('/');
        // ["", "snap", "<snapname>", ...]
        let snap_name = parts.nth(2)?;
        if !snap_name.is_empty() {
            return Some(snap_name.to_lowercase());
        }
    }
    if first.contains("/flatpak/") {
        return args.iter().skip(1).find(|a| a.contains('.')).cloned();
    }
    None
}

pub fn poll_windows(
    backend: DisplayBackend,
    prev: &HashMap<String, ActiveWindow>,
    index: &DesktopIndex,
    ignore_apps: &[String],
) -> Option<(HashMap<String, ActiveWindow>, Vec<ActiveWindow>)> {
    let current = match backend {
        DisplayBackend::X11 => poll_x11(prev, index)?,
        DisplayBackend::Hyprland => poll_hyprland(index)?,
        DisplayBackend::Sway => poll_sway(index)?,
        DisplayBackend::WaylandLimited | DisplayBackend::Unavailable => {
            return Some((HashMap::new(), Vec::new()));
        }
    };

    let own_pid = std::process::id();
    let filtered: HashMap<String, ActiveWindow> = current
        .into_iter()
        .filter(|(_, w)| {
            if w.pid == Some(own_pid) {
                return false;
            }
            !is_ignored(w, ignore_apps)
        })
        .collect();

    let closed: Vec<ActiveWindow> = prev
        .iter()
        .filter(|(wid, _)| !filtered.contains_key(*wid))
        .map(|(_, w)| w.clone())
        .collect();

    Some((filtered, closed))
}

pub fn is_ignored(window: &ActiveWindow, ignore_apps: &[String]) -> bool {
    let cls = window.wm_class.to_lowercase();
    let name = window.app_name.to_lowercase();
    let did = window.desktop_id.as_deref().unwrap_or("").to_lowercase();
    ignore_apps.iter().any(|raw| {
        let ig = raw.trim().to_lowercase();
        !ig.is_empty() && (cls == ig || name == ig || did == ig)
    })
}

pub fn build_external_closed_window(
    wm_class: String,
    app_id: String,
    window_title: String,
    pid: Option<u32>,
    index: &DesktopIndex,
) -> ActiveWindow {
    let class_hint = if !app_id.trim().is_empty() {
        app_id
    } else {
        wm_class
    };
    build_active_window(
        format!("ext-{}", pid.unwrap_or(0)),
        window_title,
        class_hint,
        pid,
        index,
    )
}

fn poll_x11(
    prev: &HashMap<String, ActiveWindow>,
    index: &DesktopIndex,
) -> Option<HashMap<String, ActiveWindow>> {
    let output = Command::new("xprop")
        .args(["-root", "_NET_CLIENT_LIST"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut ids = Vec::new();
    for token in stdout.split([' ', ',', '\n', '\r']) {
        let t = token.trim();
        if t.starts_with("0x") && t.len() > 2 && t != "0x0" {
            ids.push(t.to_string());
        }
    }

    let mut result = HashMap::with_capacity(ids.len());
    for wid in ids {
        if let Some(cached) = prev.get(&wid) {
            result.insert(wid, cached.clone());
            continue;
        }
        if let Some(win) = inspect_x11_window(&wid, index) {
            result.insert(wid, win);
        }
    }
    Some(result)
}

fn inspect_x11_window(wid: &str, index: &DesktopIndex) -> Option<ActiveWindow> {
    let output = Command::new("xprop")
        .args([
            "-id",
            wid,
            "_NET_WM_NAME",
            "WM_NAME",
            "WM_CLASS",
            "_NET_WM_PID",
            "_NET_WM_WINDOW_TYPE",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);

    let mut title = String::new();
    let mut wm_class = String::new();
    let mut pid: Option<u32> = None;
    let mut win_type = String::new();

    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("_NET_WM_WINDOW_TYPE(ATOM) = ") {
            win_type = rest.to_string();
        } else if let Some(rest) = line.strip_prefix("_NET_WM_PID(CARDINAL) = ") {
            pid = rest.trim().parse::<u32>().ok();
        } else if let Some(rest) = line.strip_prefix("WM_CLASS(STRING) = ") {
            let quoted = extract_quoted(rest);
            if let Some(cls) = quoted.last() {
                wm_class = cls.clone();
            }
        } else if line.starts_with("_NET_WM_NAME(") {
            if let Some((_, val)) = line.split_once(" = ")
                && let Some(first) = extract_quoted(val).into_iter().next()
                && !first.is_empty()
            {
                title = first;
            }
        } else if title.is_empty()
            && line.starts_with("WM_NAME(")
            && let Some((_, val)) = line.split_once(" = ")
            && let Some(first) = extract_quoted(val).into_iter().next()
        {
            title = first;
        }
    }

    for skip in ["DOCK", "DESKTOP", "SPLASH", "TOOLTIP", "NOTIFICATION", "MENU"] {
        if win_type.contains(skip) {
            return None;
        }
    }

    Some(build_active_window(wid.to_string(), title, wm_class, pid, index))
}

fn build_active_window(
    wid: String,
    window_title: String,
    wm_class: String,
    pid: Option<u32>,
    index: &DesktopIndex,
) -> ActiveWindow {
    let proc_cmd = pid.and_then(read_proc_command).unwrap_or_default();
    let exe_name = proc_cmd
        .first()
        .and_then(|p| Path::new(p).file_name().and_then(|s| s.to_str()))
        .map(str::to_string)
        .or_else(|| pid.and_then(read_proc_exe_name));

    let matched = index.lookup(&wm_class, exe_name.as_deref());
    let (app_name, desktop_id, command, category, icon_name) = if let Some(entry) = matched {
        (
            entry.name.clone(),
            Some(entry.desktop_id.clone()),
            entry.exec_args.clone(),
            entry.category.clone(),
            entry.icon_name.clone(),
        )
    } else {
        let fallback_name = if !wm_class.trim().is_empty() {
            prettify_name(&wm_class)
        } else if let Some(ref e) = exe_name {
            prettify_name(e)
        } else {
            "Application".to_string()
        };
        let cmd = if !proc_cmd.is_empty() {
            proc_cmd
        } else if let Some(e) = exe_name {
            vec![e]
        } else {
            Vec::new()
        };
        let bin = cmd.first().map(String::as_str).unwrap_or("");
        let cat = classify_category("", &fallback_name, bin);
        (fallback_name, None, cmd, cat, None)
    };

    let clean_title = if window_title.trim().is_empty() {
        app_name.clone()
    } else {
        window_title
    };

    ActiveWindow {
        wid,
        app_name,
        window_title: clean_title,
        wm_class,
        desktop_id,
        command,
        category,
        icon_name,
        pid,
    }
}

fn read_proc_command(pid: u32) -> Option<Vec<String>> {
    let bytes = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    if bytes.is_empty() {
        return None;
    }
    let parts: Vec<String> = bytes
        .split(|&b| b == 0)
        .filter(|slice| !slice.is_empty())
        .map(|slice| String::from_utf8_lossy(slice).into_owned())
        .collect();
    if parts.is_empty() { None } else { Some(parts) }
}

fn read_proc_exe_name(pid: u32) -> Option<String> {
    let path = fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    path.file_name().and_then(|s| s.to_str()).map(str::to_string)
}

fn extract_quoted(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut escaped = false;
    for ch in input.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && in_quotes {
            escaped = true;
            continue;
        }
        if ch == '"' {
            if in_quotes {
                out.push(std::mem::take(&mut cur));
                in_quotes = false;
            } else {
                in_quotes = true;
            }
            continue;
        }
        if in_quotes {
            cur.push(ch);
        }
    }
    out
}

fn prettify_name(raw: &str) -> String {
    let trimmed = raw.trim().replace(['-', '_'], " ");
    let mut chars = trimmed.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Application".to_string(),
    }
}

#[derive(Deserialize)]
struct HyprClient {
    address: String,
    class: String,
    title: String,
    pid: Option<u32>,
}

fn poll_hyprland(index: &DesktopIndex) -> Option<HashMap<String, ActiveWindow>> {
    let output = Command::new("hyprctl").args(["clients", "-j"]).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let clients: Vec<HyprClient> = serde_json::from_slice(&output.stdout).ok()?;
    let mut map = HashMap::with_capacity(clients.len());
    for c in clients {
        let win = build_active_window(c.address.clone(), c.title, c.class, c.pid, index);
        map.insert(c.address, win);
    }
    Some(map)
}

fn poll_sway(index: &DesktopIndex) -> Option<HashMap<String, ActiveWindow>> {
    let output = Command::new("swaymsg").args(["-t", "get_tree"]).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let root: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let mut map = HashMap::new();
    let mut seen = HashSet::new();
    collect_sway_nodes(&root, index, &mut map, &mut seen);
    Some(map)
}

fn collect_sway_nodes(
    node: &serde_json::Value,
    index: &DesktopIndex,
    out: &mut HashMap<String, ActiveWindow>,
    seen: &mut HashSet<String>,
) {
    if let Some(pid) = node.get("pid").and_then(|v| v.as_u64())
        && let Some(id) = node.get("id").and_then(|v| v.as_u64())
    {
        let wid = format!("sway-{id}");
        if seen.insert(wid.clone()) {
            let title = node
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let app_id = node
                .get("app_id")
                .and_then(|v| v.as_str())
                .or_else(|| {
                    node.get("window_properties")
                        .and_then(|wp| wp.get("class"))
                        .and_then(|v| v.as_str())
                })
                .unwrap_or("")
                .to_string();
            let win = build_active_window(wid.clone(), title, app_id, Some(pid as u32), index);
            out.insert(wid, win);
        }
    }
    for key in ["nodes", "floating_nodes"] {
        if let Some(children) = node.get(key).and_then(|v| v.as_array()) {
            for child in children {
                collect_sway_nodes(child, index, out, seen);
            }
        }
    }
}
