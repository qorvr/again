// React hook wrapping Tauri IPC commands and live `state-updated` events.
// Falls back to safe defaults when previewing the UI in a regular browser.

import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { AppSnapshot, SettingsPatch } from "../types";

const DEFAULT_SNAPSHOT: AppSnapshot = {
  history: [],
  active_windows: [],
  settings: {
    shortcut: "Ctrl+Shift+Y",
    max_history: 50,
    tracking_enabled: true,
    auto_hide_on_reopen: true,
    sound_fx: true,
    always_on_top: true,
    autostart: false,
    ignore_apps: ["again", "gnome-shell", "plasmashell", "xdg-desktop-portal"],
  },
  backend_label: "WEB",
  shortcut_error: null,
};

function isTauriEnv(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function useAgain() {
  const [snapshot, setSnapshot] = useState<AppSnapshot>(DEFAULT_SNAPSHOT);
  const [connected, setConnected] = useState<boolean>(isTauriEnv());
  const [toast, setToast] = useState<{ text: string; kind: "ok" | "err" | "info" } | null>(null);
  const [popupPulse, setPopupPulse] = useState(0);

  const showToast = useCallback((text: string, kind: "ok" | "err" | "info" = "info") => {
    setToast({ text, kind });
  }, []);

  useEffect(() => {
    if (!toast) return;
    const t = window.setTimeout(() => setToast(null), 2800);
    return () => window.clearTimeout(t);
  }, [toast]);

  useEffect(() => {
    if (!isTauriEnv()) {
      setConnected(false);
      return;
    }

    let unlistenState: (() => void) | undefined;
    let unlistenShown: (() => void) | undefined;

    void invoke<AppSnapshot>("get_snapshot")
      .then((snap) => {
        setSnapshot(snap);
        setConnected(true);
      })
      .catch((err) => {
        setConnected(false);
        showToast(String(err), "err");
      });

    void listen<AppSnapshot>("state-updated", (event) => {
      setSnapshot(event.payload);
    }).then((fn) => {
      unlistenState = fn;
    });

    void listen("popup-shown", () => {
      setPopupPulse((n) => n + 1);
    }).then((fn) => {
      unlistenShown = fn;
    });

    return () => {
      unlistenState?.();
      unlistenShown?.();
    };
  }, [showToast]);

  const call = useCallback(
    async <T,>(cmd: string, args?: Record<string, unknown>, okMsg?: string): Promise<T | null> => {
      if (!isTauriEnv()) {
        showToast("Run inside the compiled Again desktop app", "err");
        return null;
      }
      try {
        const res = await invoke<T>(cmd, args);
        if (okMsg) showToast(okMsg, "ok");
        return res;
      } catch (err) {
        showToast(String(err), "err");
        return null;
      }
    },
    [showToast],
  );

  const reopenApp = useCallback(
    async (id: string, name?: string) => {
      const snap = await call<AppSnapshot>("reopen_app", { id }, name ? `Reopened ${name}` : "Reopened");
      if (snap) setSnapshot(snap);
      return snap !== null;
    },
    [call],
  );

  const reopenLast = useCallback(async () => {
    const snap = await call<AppSnapshot>("reopen_last", undefined, "Reopened last closed app");
    if (snap) setSnapshot(snap);
    return snap !== null;
  }, [call]);

  const togglePin = useCallback(
    async (id: string) => {
      const snap = await call<AppSnapshot>("toggle_pin", { id });
      if (snap) setSnapshot(snap);
    },
    [call],
  );

  const removeItem = useCallback(
    async (id: string) => {
      const snap = await call<AppSnapshot>("remove_history_item", { id }, "Removed from history");
      if (snap) setSnapshot(snap);
    },
    [call],
  );

  const clearHistory = useCallback(
    async (includePinned = false) => {
      const snap = await call<AppSnapshot>(
        "clear_history",
        { includePinned },
        includePinned ? "Cleared all history" : "Cleared unpinned history",
      );
      if (snap) setSnapshot(snap);
    },
    [call],
  );

  const ignoreApp = useCallback(
    async (name: string) => {
      const snap = await call<AppSnapshot>("ignore_app", { name }, `Ignoring ${name}`);
      if (snap) setSnapshot(snap);
    },
    [call],
  );

  const updateSettings = useCallback(
    async (patch: SettingsPatch, okMsg?: string) => {
      const snap = await call<AppSnapshot>("update_settings", { patch }, okMsg);
      if (snap) setSnapshot(snap);
      return snap !== null;
    },
    [call],
  );

  const hideWindow = useCallback(() => {
    if (!isTauriEnv()) return;
    void invoke("hide_window");
  }, []);

  const quitApp = useCallback(() => {
    if (!isTauriEnv()) return;
    void invoke("quit_app");
  }, []);

  return {
    snapshot,
    connected,
    toast,
    popupPulse,
    showToast,
    reopenApp,
    reopenLast,
    togglePin,
    removeItem,
    clearHistory,
    ignoreApp,
    updateSettings,
    hideWindow,
    quitApp,
  };
}
