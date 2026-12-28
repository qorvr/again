# Again

Lightweight Linux desktop utility that remembers applications you've recently closed so you can reopen them with a global shortcut.

Built as a compiled native Linux client with **Tauri v2 (Rust)** and **React + TypeScript + Vite**, featuring a sleek dark floating menu UI with `framer-motion` micro-interactions.

## Features
- **Recently Closed History** — detects closed windows automatically, resolves friendly names and commands from `.desktop` files / `/proc`, and reopens them on click or `Enter`.
- **Search Pill** — instant filtering across app names, window titles, `WM_CLASS`, and launch commands.
- **Inline Shortcut Changer** — click the Shortcut row to slide into recording mode and re-register a custom global shortcut (default: `Super+Shift+T`).
- **Live Window Monitor** — inspect currently open windows being tracked and ignore noisy apps in one click.
- **System Tray, Taskbar & Preferences** — visible in the OS nav bar and tray, favorite/pin star animation, hold-to-confirm clear history, pause/resume tracking, configurable max history, ignore list, autostart toggle, always-on-top pin, and optional subtle UI sounds.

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
