// Again Window Watcher — optional GNOME Shell extension
//
// On GNOME Wayland, normal apps aren't allowed to see other apps' windows, and
// some apps (like Files, Clocks, and Calculator) keep a background process alive
// for ~20s after you close their window.
//
// This small extension runs inside GNOME Shell, watches normal desktop windows
// open (`window-created`) and close (`unmanaged`), and sends a one-line JSON
// message to Again's local socket so those closes show up instantly.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import { Extension } from 'resource:///org/gnome/shell/extensions/extension.js';

export default class AgainWatcherExtension extends Extension {
    enable() {
        this._signals = new Map();
        this._createdId = global.display.connect('window-created', (_display, win) => {
            this._trackWindow(win, true);
        });
        for (const actor of global.get_window_actors()) {
            const win = actor.get_meta_window();
            if (win) this._trackWindow(win, false);
        }
    }

    _trackWindow(win, emitOpen) {
        if (!win || this._signals.has(win)) return;
        if (win.get_window_type() !== Meta.WindowType.NORMAL) return;

        let lastClass = win.get_wm_class() || '';
        let lastAppId = win.get_gtk_application_id() || '';
        let lastTitle = win.get_title() || '';
        let lastPid = win.get_pid() || 0;

        if (emitOpen) {
            this._send({
                event: 'opened',
                wm_class: lastClass,
                app_id: lastAppId,
                title: lastTitle,
                pid: lastPid || null,
            });
        }

        const titleId = win.connect('notify::title', () => {
            lastTitle = win.get_title() || lastTitle;
        });
        const unmanagedId = win.connect('unmanaged', () => {
            this._send({
                event: 'closed',
                wm_class: win.get_wm_class() || lastClass,
                app_id: win.get_gtk_application_id() || lastAppId,
                title: lastTitle,
                pid: win.get_pid() || lastPid || null,
            });
            this._untrackWindow(win);
        });

        this._signals.set(win, [titleId, unmanagedId]);
    }

    _untrackWindow(win) {
        const ids = this._signals.get(win);
        if (!ids) return;
        for (const id of ids) {
            try { win.disconnect(id); } catch (_) {}
        }
        this._signals.delete(win);
    }

    _send(payload) {
        try {
            const runtimeDir = GLib.getenv('XDG_RUNTIME_DIR');
            if (!runtimeDir) return;
            const sockPath = `${runtimeDir}/again.sock`;
            if (!GLib.file_test(sockPath, GLib.FileTest.EXISTS)) return;

            const client = new Gio.SocketClient();
            const addr = new Gio.UnixSocketAddress({ path: sockPath });
            const conn = client.connect(addr, null);
            const bytes = new TextEncoder().encode(JSON.stringify(payload));
            conn.get_output_stream().write_all(bytes, null);
            conn.close(null);
        } catch (_) {
            // Again isn't running — ignore silently
        }
    }

    disable() {
        if (this._createdId) {
            global.display.disconnect(this._createdId);
            this._createdId = null;
        }
        for (const win of Array.from(this._signals.keys())) {
            this._untrackWindow(win);
        }
        this._signals.clear();
    }
}
