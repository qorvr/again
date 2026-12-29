# Again

Ever accidentally closed an app and wished you could press a shortcut to bring it right back?

**Again** is a tiny Linux desktop app that works like `Ctrl + Shift + T` in your browser — except for your entire desktop. It quietly remembers the apps you recently closed and pops up a clean little window whenever you need to reopen one.

## What It Does

- **Reopen closed apps in one click** — press **`Ctrl + Shift + Y`** from anywhere, pick the app you want, and hit **Open** (or press **Enter**).
- **Super lightweight** — runs as a small native Linux app using only about **2 MB of memory** in the background, with zero browser engine behind it.
- **Simple, clean popup** — numbered list of your recently closed apps with how long ago each one closed (`12s`, `3m`, `1h`), an inline search bar, and a **Light / Dark** toggle at the bottom.
- **Change your shortcut anytime** — click **Key** at the bottom right, press your new key combo, and you're done.
- **Stays out of your way** — starts silently in the background with no window popping up on login. It only shows up when you press your shortcut.

## Shortcuts & Controls

| Action | Shortcut / Click |
| --- | --- |
| Show or hide Again | `Ctrl + Shift + Y` |
| Search closed apps | Click **Search…** or press `/` |
| Reopen the top result | `Enter` (or click **Open** / double-click a row) |
| Close search or hide popup | `Esc` |
| Change shortcut | Click **Key** in the bottom corner |
| Switch theme | Click **Light** or **Dark** in the bottom corner |
| Move or resize | Drag the top title bar or any edge/corner |

## Instant Tracking on GNOME Wayland

Most apps show up the instant you close them. A few GNOME apps (like **Files**, **Clocks**, and **Calculator**) keep running quietly for ~20 seconds after their window closes.

If you want those to appear instantly too, copy the optional GNOME extension from `extras/gnome-extension/again-watcher@pending.again` into your GNOME extensions folder, log out and back in once, and turn it on:

```bash
gnome-extensions enable again-watcher@pending.again
```

## Build & Run

```bash
cd native
cargo build --release
./target/release/again-native
```

You can also pass `--hidden` to start it silently in the background, or `--toggle` to show/hide an already running window.

## License

Made by **pending**.
