use std::collections::HashMap;
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone)]
pub struct DesktopEntry {
    pub desktop_id: String,
    pub name: String,
    pub exec_args: Vec<String>,
    pub category: String,
}

#[derive(Debug, Default)]
pub struct DesktopIndex {
    by_key: HashMap<String, DesktopEntry>,
}

impl DesktopIndex {
    pub fn load() -> Self {
        let mut index = Self::default();
        let mut dirs: Vec<PathBuf> = vec![
            PathBuf::from("/usr/share/applications"),
            PathBuf::from("/usr/local/share/applications"),
            PathBuf::from("/var/lib/flatpak/exports/share/applications"),
        ];

        if let Some(home) = std::env::var_os("HOME") {
            let h = PathBuf::from(home);
            dirs.push(h.join(".local/share/flatpak/exports/share/applications"));
            dirs.push(h.join(".local/share/applications"));
        }

        for dir in dirs {
            index.scan_dir(&dir);
        }

        index
    }

    fn scan_dir(&mut self, dir: &Path) {
        let Ok(read_dir) = fs::read_dir(dir) else {
            return;
        };

        for entry in read_dir.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                continue;
            }
            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if let Some((desktop_entry, keys)) = parse_desktop_file(stem, &content) {
                for key in keys {
                    self.by_key.insert(key, desktop_entry.clone());
                }
            }
        }
    }

    pub fn lookup(&self, wm_class: &str, exe_name: Option<&str>) -> Option<&DesktopEntry> {
        let norm_class = wm_class.trim().to_lowercase();
        if !norm_class.is_empty() {
            if let Some(entry) = self.by_key.get(&norm_class) {
                return Some(entry);
            }
            if let Some(last) = norm_class.rsplit('.').next()
                && let Some(entry) = self.by_key.get(last)
            {
                return Some(entry);
            }
        }
        if let Some(exe) = exe_name {
            let norm_exe = exe.trim().to_lowercase();
            if !norm_exe.is_empty()
                && let Some(entry) = self.by_key.get(&norm_exe)
            {
                return Some(entry);
            }
        }
        None
    }
}

pub fn parse_desktop_file(desktop_id: &str, content: &str) -> Option<(DesktopEntry, Vec<String>)> {
    let mut in_entry = false;
    let mut name: Option<String> = None;
    let mut exec_raw: Option<String> = None;
    let mut wm_class: Option<String> = None;
    let mut categories = String::new();
    let mut no_display = false;
    let mut hidden = false;
    let mut entry_type = String::new();

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_entry = trimmed == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((key, val)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "Type" => entry_type = val.to_string(),
            "Name" if name.is_none() => name = Some(val.to_string()),
            "Exec" => exec_raw = Some(val.to_string()),
            "StartupWMClass" => wm_class = Some(val.to_string()),
            "Categories" => categories = val.to_string(),
            "NoDisplay" => no_display = val.eq_ignore_ascii_case("true"),
            "Hidden" => hidden = val.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }

    if (!entry_type.is_empty() && entry_type != "Application") || hidden {
        return None;
    }
    // Skip NoDisplay entries unless they specify a StartupWMClass
    if no_display && wm_class.is_none() {
        return None;
    }

    let name = name?;
    let exec_args = parse_exec_args(&exec_raw?);
    if exec_args.is_empty() {
        return None;
    }

    let category = classify_category(&categories, &name, &exec_args[0]);
    let mut keys = Vec::new();
    keys.push(desktop_id.to_lowercase());
    if let Some(cls) = wm_class {
        let k = cls.trim().to_lowercase();
        if !k.is_empty() {
            keys.push(k);
        }
    }
    if let Some(bin) = Path::new(&exec_args[0]).file_name().and_then(|s| s.to_str()) {
        let b = bin.to_lowercase();
        if !b.is_empty() && b != "env" && b != "flatpak" {
            keys.push(b);
        }
    }

    Some((
        DesktopEntry {
            desktop_id: desktop_id.to_string(),
            name,
            exec_args,
            category,
        },
        keys,
    ))
}

pub fn parse_exec_args(exec: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;

    for ch in exec.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && !in_single {
            escaped = true;
            continue;
        }
        if ch == '\'' && !in_double {
            in_single = !in_single;
            continue;
        }
        if ch == '"' && !in_single {
            in_double = !in_double;
            continue;
        }
        if ch.is_whitespace() && !in_single && !in_double {
            if !current.is_empty() {
                args.push(std::mem::take(&mut current));
            }
            continue;
        }
        current.push(ch);
    }
    if !current.is_empty() {
        args.push(current);
    }

    // Strip desktop field codes (%u, %U, %f, %F, %i, %c, %k, etc.)
    let mut cleaned = Vec::with_capacity(args.len());
    let mut skip_next = false;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg == "%i" {
            skip_next = true;
            continue;
        }
        if arg.len() == 2 && arg.starts_with('%') {
            continue;
        }
        cleaned.push(arg.replace("%%", "%"));
    }
    cleaned
}

pub fn classify_category(categories: &str, name: &str, bin: &str) -> String {
    let hay = format!("{categories} {name} {bin}").to_lowercase();
    if ["browser", "firefox", "chrome", "chromium", "brave", "vivaldi", "edge", "zen", "epiphany", "webbrowser"]
        .iter()
        .any(|k| hay.contains(k))
    {
        return "browser".to_string();
    }
    if ["terminal", "console", "alacritty", "kitty", "wezterm", "konsole", "foot", "xterm", "ghostty", "tilix"]
        .iter()
        .any(|k| hay.contains(k))
    {
        return "terminal".to_string();
    }
    if ["ide", "code", "vscode", "zed", "neovim", "nvim", "vim", "emacs", "sublime", "editor", "texteditor", "kate", "gedit"]
        .iter()
        .any(|k| hay.contains(k))
    {
        return "editor".to_string();
    }
    if ["audio", "video", "music", "media", "vlc", "spotify", "mpv", "audacity", "rhythmbox", "winamp", "player", "obs", "gimp", "blender"]
        .iter()
        .any(|k| hay.contains(k))
    {
        return "media".to_string();
    }
    if ["filemanager", "nautilus", "dolphin", "thunar", "nemo", "pcmanfm", "files"]
        .iter()
        .any(|k| hay.contains(k))
    {
        return "files".to_string();
    }
    if ["chat", "discord", "slack", "telegram", "signal", "thunderbird", "mail", "element", "teams", "whatsapp"]
        .iter()
        .any(|k| hay.contains(k))
    {
        return "chat".to_string();
    }
    if ["settings", "system", "monitor", "btop", "htop", "control", "preferences"]
        .iter()
        .any(|k| hay.contains(k))
    {
        return "system".to_string();
    }
    "app".to_string()
}

pub fn relaunch_app(desktop_id: Option<&str>, command: &[String]) -> Result<(), String> {
    if let Some(id) = desktop_id
        && !id.trim().is_empty()
        && command_exists("gtk-launch")
    {
        let mut cmd = Command::new("gtk-launch");
        cmd.arg(id)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        unsafe {
            cmd.pre_exec(|| {
                libc_setsid();
                Ok(())
            });
        }
        if cmd.spawn().is_ok() {
            return Ok(());
        }
    }

    let Some((program, args)) = command.split_first() else {
        return Err("No launch command was captured for this application.".to_string());
    };
    if program.trim().is_empty() {
        return Err("Launch command is empty.".to_string());
    }

    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        cmd.pre_exec(|| {
            libc_setsid();
            Ok(())
        });
    }

    cmd.spawn()
        .map(|_| ())
        .map_err(|err| format!("Failed to launch '{program}': {err}"))
}

fn command_exists(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| dir.join(name).is_file())
}

fn libc_setsid() {
    unsafe extern "C" {
        fn setsid() -> i32;
    }
    unsafe {
        let _ = setsid();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_exec_and_strips_field_codes() {
        let args = parse_exec_args("\"/usr/bin/my app\" --flag %U -n %f %%raw");
        assert_eq!(args, vec!["/usr/bin/my app", "--flag", "-n", "%raw"]);
    }

    #[test]
    fn parses_desktop_entry() {
        let sample = r#"
[Desktop Entry]
Type=Application
Name=Mozilla Firefox
Exec=firefox %u
StartupWMClass=firefox
Categories=Network;WebBrowser;
"#;
        let (entry, keys) = parse_desktop_file("firefox", sample).expect("entry");
        assert_eq!(entry.name, "Mozilla Firefox");
        assert_eq!(entry.exec_args, vec!["firefox"]);
        assert_eq!(entry.category, "browser");
        assert!(keys.contains(&"firefox".to_string()));
    }
}
