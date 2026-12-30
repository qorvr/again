# Again

Ever accidentally closed an app and wished you could press a shortcut to bring it right back?

**Again** is a tiny native desktop app for **Linux**, **Windows**, and **macOS** that works like `Ctrl + Shift + T` in your browser — except for your entire desktop. It quietly remembers the apps you recently closed and pops up a clean little window whenever you need to reopen one.

**Website:** [again.pending.one](https://again.pending.one) · **Get Started:** [again.pending.one/docs/getting-started](https://again.pending.one/docs/getting-started) · **Changelogs:** [again.pending.one/changelog](https://again.pending.one/changelog) · **Releases:** [GitHub Releases](https://github.com/qorvr/again/releases)

## Quick Install

**Linux** (Wayland & X11 — Ubuntu, Debian, Fedora, Arch, Mint, openSUSE & 50+ distros):

```sh
curl -fsSL https://again.pending.one/download/linux/ubuntu-24.04 | sh
```

**Windows** (8, 8.1, 10 & 11 — PowerShell):

```powershell
irm https://again.pending.one/download/windows/win11 | iex
```

**macOS** (12 Monterey through latest — Apple Silicon & Intel):

```sh
curl -fsSL https://again.pending.one/download/macos/macos-15 | sh
```

Follow the full setup guide at [again.pending.one/docs/getting-started](https://again.pending.one/docs/getting-started).

## What It Does

- **Reopen closed apps in one click** — press **`Ctrl + Shift + Y`** from anywhere, pick the app you want, and hit **Open** (or press **Enter**).
- **Super lightweight** — pure native binary (~990 KB) using only about **2 MB of memory** in the background, with zero browser engine behind it.
- **Cross-platform** — native backends for Linux (Wayland & X11), Windows (pure Win32), and macOS (AppKit + Carbon).
- **Simple, clean popup** — numbered list of your recently closed apps with compact timestamps (`12s`, `3m`, `1h`), an inline search bar, and a **Light / Dark** toggle at the bottom.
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
git clone https://github.com/qorvr/again.git
cd again/native
cargo build --release
./target/release/again-native
```

You can also pass `--hidden` to start it silently in the background, or `--toggle` to show/hide an already running window.

## Links

- **Homepage & Downloads:** https://again.pending.one
- **Get Started Guide:** https://again.pending.one/docs/getting-started
- **Changelogs:** https://again.pending.one/changelog
- **Releases:** https://github.com/qorvr/again/releases
- **Issues:** https://github.com/qorvr/again/issues

## Code signing policy

Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

### What is signed

- Only official Windows release binaries built automatically by our public GitHub Actions workflow are signed (`again-windows-x86_64.exe` and `again-windows-aarch64.exe`).
- Unrelated third-party tools and local development builds are not covered by this certificate.

### Build and release process

1. All releases are built transparently on GitHub Actions directly from tagged commits in this repository.
2. Every signing request is submitted automatically from the workflow and requires approval by a project approver in SignPath before the signature is applied.

### Team roles

- **Committers, Reviewers, and Approvers:** [@qorvr](https://github.com/qorvr)
- Accounts with commit or signing-approval access are protected with two-factor authentication (2FA).

### Privacy policy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it. All recently closed app history is stored locally on your machine.

## License

Released under the [MIT License](LICENSE). Made by **pending**.
