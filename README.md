# Again

Lightweight Linux desktop utility that remembers applications you've recently closed so you can reopen them with a global shortcut.

Built as a compiled native Linux client with **Tauri v2 (Rust)** and **React + TypeScript + Vite**, featuring a minimal dark floating popup with a pixel monitor mascot, inline search bar, and real-time closed-app tracking.

## Features
- **Universal Closed-Program Catcher**
  - Live `/proc` watcher tracking all running `.desktop` apps (deb, Snap, Flatpak, local) immediately without logout.
  - Optional GNOME Shell extension (`extras/gnome-extension/again-watcher@pending.again`) for instant 0ms per-window close events on Wayland & Xwayland.
  - X11 / Hyprland / Sway window watcher with deduplication.
- **Minimal Dark Popup** — uniform `#1c1c1e` card, hovering pixel mascot, seamless inline search bar, flat text rows with soft hairline dividers, and plain **`Open`** actions.
- **Real Desktop Icon Resolution** — resolves `.desktop` `Icon=` entries from system icon themes (with a default fallback icon when none is found).
- **Stealth Background Mode** — no dock/taskbar or top-bar tray icon; toggle anytime with **`Ctrl+Shift+Y`** (`--toggle` Unix-socket IPC + GNOME custom keybinding sync) and press **`Esc`** to hide.

## Display Server Support
- **X11** (`xprop` + `/proc`)
- **Hyprland** (`hyprctl`)
- **Sway** (`swaymsg`)

## Development
```bash
npm install
npm run tauri dev
```

## Production Build
```bash
npm run tauri build
```

Release binaries use `opt-level = "s"`, LTO, and symbol stripping for a compact footprint, with `.deb` and AppImage bundling configured.
