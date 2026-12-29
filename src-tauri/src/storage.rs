// Settings and history storage (shared by both native and Tauri builds).
//
// Reads and writes simple JSON files in the standard XDG locations:
//   - Settings: ~/.config/again/settings.json
//   - History:  ~/.local/share/again/history.json
// Writes go to a temp file first and then rename so a crash can't leave a
// half-written or broken JSON file behind.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClosedApp {
    pub id: String,
    pub app_name: String,
    pub window_title: String,
    pub wm_class: String,
    pub desktop_id: Option<String>,
    pub command: Vec<String>,
    pub category: String,
    #[serde(default)]
    pub icon_name: Option<String>,
    #[serde(default)]
    pub icon_data_url: Option<String>,
    pub closed_at: u64,
    pub pinned: bool,
    pub reopen_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub shortcut: String,
    pub max_history: usize,
    pub tracking_enabled: bool,
    pub auto_hide_on_reopen: bool,
    pub sound_fx: bool,
    pub always_on_top: bool,
    pub autostart: bool,
    pub ignore_apps: Vec<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            shortcut: "Ctrl+Shift+Y".to_string(),
            max_history: 50,
            tracking_enabled: true,
            auto_hide_on_reopen: true,
            sound_fx: true,
            always_on_top: true,
            autostart: false,
            ignore_apps: vec![
                "again".to_string(),
                "gnome-shell".to_string(),
                "plasmashell".to_string(),
                "xdg-desktop-portal".to_string(),
                "xfdesktop".to_string(),
                "dunst".to_string(),
            ],
        }
    }
}

pub fn config_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("again");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("again");
        }
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join("again");
    }
    PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/tmp".into()))
        .join(".config")
        .join("again")
}

pub fn data_dir() -> PathBuf {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        return config_dir();
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
            return PathBuf::from(xdg).join("again");
        }
        PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/tmp".into()))
            .join(".local")
            .join("share")
            .join("again")
    }
}

fn autostart_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/tmp".into())).join(".config")
        });
    base.join("autostart").join("again.desktop")
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    let data = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    fs::write(&tmp, data).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| e.to_string())
}

pub fn load_settings() -> AppSettings {
    let path = config_dir().join("settings.json");
    let Ok(raw) = fs::read_to_string(path) else {
        return AppSettings::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_settings(settings: &AppSettings) -> Result<(), String> {
    write_json_atomic(&config_dir().join("settings.json"), settings)
}

pub fn load_history() -> Vec<ClosedApp> {
    let path = data_dir().join("history.json");
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_history(history: &[ClosedApp]) -> Result<(), String> {
    write_json_atomic(&data_dir().join("history.json"), &history)
}

pub fn sync_autostart(enabled: bool) -> Result<(), String> {
    let path = autostart_path();
    if !enabled {
        if path.exists() {
            fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_str = exe.to_string_lossy();
    let content = format!(
        "[Desktop Entry]\nType=Application\nName=Again\nComment=Reopen recently closed applications\nExec=\"{exe_str}\" --hidden\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
    );
    fs::write(path, content).map_err(|e| e.to_string())
}
