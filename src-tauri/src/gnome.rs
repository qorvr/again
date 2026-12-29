// GNOME global keyboard shortcut sync (shared by both native and Tauri builds).
//
// On GNOME Wayland, normal X11 global hotkey grabs don't work across native
// Wayland apps. Instead, we register or reuse a custom GNOME shortcut via
// `gsettings` that runs `again-native --toggle` whenever you press your key combo.
// `find_or_allocate_path` reuses Again's existing slot or picks the first free
// `custom{N}/` entry so we never overwrite another shortcut of yours.

use std::process::Command;

const KEYBINDING_PREFIX: &str = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/";
const KEYBINDING_NAME: &str = "Again (Toggle Popup)";
const MEDIA_KEYS_SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys";
const CUSTOM_SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys.custom-keybinding";

/// Convert a Tauri-style shortcut (e.g. "Super+Shift+T", "Ctrl+Alt+Space")
/// into a GNOME/GTK accelerator string (e.g. "<Super><Shift>t", "<Control><Alt>space").
pub fn to_gnome_binding(shortcut: &str) -> Option<String> {
    let mut mods = String::new();
    let mut key: Option<String> = None;

    for raw in shortcut.split('+') {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        match token.to_uppercase().as_str() {
            "SUPER" | "META" | "CMD" | "COMMAND" => mods.push_str("<Super>"),
            "CTRL" | "CONTROL" | "COMMANDORCONTROL" | "CMDORCTRL" => mods.push_str("<Control>"),
            "ALT" | "OPTION" => mods.push_str("<Alt>"),
            "SHIFT" => mods.push_str("<Shift>"),
            upper => {
                let mapped = match upper {
                    "SPACE" => "space".to_string(),
                    "RETURN" | "ENTER" => "Return".to_string(),
                    "ESCAPE" | "ESC" => "Escape".to_string(),
                    "TAB" => "Tab".to_string(),
                    "BACKSPACE" => "BackSpace".to_string(),
                    "DELETE" => "Delete".to_string(),
                    "UP" => "Up".to_string(),
                    "DOWN" => "Down".to_string(),
                    "LEFT" => "Left".to_string(),
                    "RIGHT" => "Right".to_string(),
                    "BACKQUOTE" => "grave".to_string(),
                    "MINUS" => "minus".to_string(),
                    "EQUAL" => "equal".to_string(),
                    "COMMA" => "comma".to_string(),
                    "PERIOD" => "period".to_string(),
                    "SLASH" => "slash".to_string(),
                    "SEMICOLON" => "semicolon".to_string(),
                    "QUOTE" => "apostrophe".to_string(),
                    "BRACKETLEFT" => "bracketleft".to_string(),
                    "BRACKETRIGHT" => "bracketright".to_string(),
                    "BACKSLASH" => "backslash".to_string(),
                    s if s.starts_with("KEY") && s.len() == 4 => s[3..].to_lowercase(),
                    s if s.starts_with("DIGIT") && s.len() == 6 => s[5..].to_string(),
                    s if s.starts_with('F') && s[1..].parse::<u8>().is_ok() => s.to_string(),
                    s if s.len() == 1 => s.to_lowercase(),
                    other => other.to_string(),
                };
                key = Some(mapped);
            }
        }
    }

    let k = key?;
    Some(format!("{mods}{k}"))
}

pub fn is_gnome_session() -> bool {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    desktop.to_uppercase().contains("GNOME") && has_gsettings()
}

fn has_gsettings() -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| dir.join("gsettings").is_file())
}

fn find_or_allocate_path(paths: &[String], cmd: &str) -> String {
    for path in paths {
        let target = format!("{CUSTOM_SCHEMA}:{path}");
        let existing_cmd = get_gsettings(&target, "command").unwrap_or_default();
        let existing_name = get_gsettings(&target, "name").unwrap_or_default();
        if existing_cmd == cmd
            || existing_cmd.contains("again --toggle")
            || existing_name == KEYBINDING_NAME
        {
            return path.clone();
        }
    }
    let mut idx = 0usize;
    loop {
        let candidate = format!("{KEYBINDING_PREFIX}custom{idx}/");
        if !paths.iter().any(|p| p == &candidate) {
            return candidate;
        }
        idx += 1;
    }
}

/// Register or update Again's custom global keybinding in GNOME Settings Daemon.
/// This makes global shortcuts work over Wayland-native apps where X11 XGrabKey cannot.
pub fn sync_gnome_keybinding(shortcut: &str) -> Result<(), String> {
    if !is_gnome_session() {
        return Err("Not a GNOME session".to_string());
    }
    let binding = to_gnome_binding(shortcut)
        .ok_or_else(|| format!("Unsupported shortcut format: '{shortcut}'"))?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let cmd = format!("{} --toggle", exe.to_string_lossy());

    let current_out = Command::new("gsettings")
        .args(["get", MEDIA_KEYS_SCHEMA, "custom-keybindings"])
        .output()
        .map_err(|e| e.to_string())?;
    if !current_out.status.success() {
        return Err("Unable to access GNOME gsettings session bus".to_string());
    }
    let current_raw = String::from_utf8_lossy(&current_out.stdout);
    let mut paths = parse_gvariant_list(&current_raw);
    let keybinding_path = find_or_allocate_path(&paths, &cmd);

    let target = format!("{CUSTOM_SCHEMA}:{keybinding_path}");
    run_gsettings(&["set", &target, "name", KEYBINDING_NAME])?;
    run_gsettings(&["set", &target, "command", &cmd])?;
    run_gsettings(&["set", &target, "binding", &binding])?;

    if !paths.iter().any(|p| p == &keybinding_path) {
        paths.push(keybinding_path);
        let formatted = format!(
            "[{}]",
            paths
                .iter()
                .map(|p| format!("'{p}'"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        run_gsettings(&["set", MEDIA_KEYS_SCHEMA, "custom-keybindings", &formatted])?;
    }
    Ok(())
}

fn get_gsettings(schema: &str, key: &str) -> Option<String> {
    let out = Command::new("gsettings")
        .args(["get", schema, key])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Some(raw.trim_matches('\'').to_string())
}

fn run_gsettings(args: &[&str]) -> Result<(), String> {
    let out = Command::new("gsettings")
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn parse_gvariant_list(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    for ch in raw.chars() {
        if ch == '\'' {
            if in_quote {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                in_quote = false;
            } else {
                in_quote = true;
            }
        } else if in_quote {
            cur.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_shortcuts_to_gnome_format() {
        assert_eq!(to_gnome_binding("Ctrl+Shift+Y").as_deref(), Some("<Control><Shift>y"));
        assert_eq!(to_gnome_binding("Super+Shift+T").as_deref(), Some("<Super><Shift>t"));
        assert_eq!(to_gnome_binding("Ctrl+Alt+Space").as_deref(), Some("<Control><Alt>space"));
        assert_eq!(to_gnome_binding("Ctrl+Shift+F2").as_deref(), Some("<Control><Shift>F2"));
    }
}
