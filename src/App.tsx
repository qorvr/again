// Main React popup component (legacy Tauri/WebKitGTK UI — the active ultra-light UI lives in `native/`).
// Renders the draggable titlebar, inline search bar, closed-app list, and the `Key · Light/Dark` footer.

import { useEffect, useMemo, useRef, useState } from "react";
import { motion } from "framer-motion";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import againLogo from "./assets/again-logo.png";
import { useAgain } from "./hooks/useAgain";
import type { ClosedApp } from "./types";

function formatShortcutFromEvent(e: KeyboardEvent): string | null {
  const key = e.key;
  if (
    [
      "Control",
      "Shift",
      "Alt",
      "Meta",
      "Super",
      "OS",
      "CapsLock",
      "NumLock",
      "ScrollLock",
      "Fn",
      "FnLock",
      "Dead",
      "Unidentified",
    ].includes(key)
  ) {
    return null;
  }
  const mods: string[] = [];
  if (e.metaKey) mods.push("Super");
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");
  if (mods.length === 0) return null;

  let normalized = key;
  if (key === " ") normalized = "Space";
  else if (key.length === 1) normalized = key.toUpperCase();
  return [...mods, normalized].join("+");
}

export function App() {
  const { snapshot, reopenApp, updateSettings, hideWindow } = useAgain();
  const [search, setSearch] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [theme, setTheme] = useState<"dark" | "light">(() => {
    try {
      return localStorage.getItem("again-theme") === "light" ? "light" : "dark";
    } catch {
      return "dark";
    }
  });
  const [recordingKey, setRecordingKey] = useState(false);
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    try {
      localStorage.setItem("again-theme", theme);
    } catch {
      // ignore storage errors
    }
  }, [theme]);

  const rows = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return snapshot.history;
    return snapshot.history.filter(
      (h) =>
        h.app_name.toLowerCase().includes(q) ||
        h.window_title.toLowerCase().includes(q) ||
        h.wm_class.toLowerCase().includes(q),
    );
  }, [snapshot.history, search]);

  useEffect(() => {
    if (rows.length === 0) {
      setSelectedId(null);
    } else if (!selectedId || !rows.some((r) => r.id === selectedId)) {
      setSelectedId(rows[0].id);
    }
  }, [rows, selectedId]);

  useEffect(() => {
    if (!recordingKey) return;
    const onCapture = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") {
        setRecordingKey(false);
        return;
      }
      const combo = formatShortcutFromEvent(e);
      if (combo) {
        setRecordingKey(false);
        void updateSettings({ shortcut: combo });
      }
    };
    window.addEventListener("keydown", onCapture, true);
    return () => window.removeEventListener("keydown", onCapture, true);
  }, [recordingKey, updateSettings]);

  useEffect(() => {
    if (recordingKey) return;
    const onKeyDown = (e: KeyboardEvent) => {
      const inInput = document.activeElement === inputRef.current;
      if (e.key === "Escape") {
        if (search) {
          setSearch("");
        } else {
          hideWindow();
        }
        return;
      }
      if (e.key === "/" && !inInput) {
        e.preventDefault();
        inputRef.current?.focus();
        return;
      }
      if (rows.length === 0) return;
      if (e.key === "ArrowDown") {
        e.preventDefault();
        const i = rows.findIndex((r) => r.id === selectedId);
        setSelectedId(rows[(i + 1) % rows.length].id);
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        const i = rows.findIndex((r) => r.id === selectedId);
        setSelectedId(rows[(i - 1 + rows.length) % rows.length].id);
      } else if (e.key === "Enter" && !inInput) {
        const target = rows.find((r) => r.id === selectedId) ?? rows[0];
        if (target) void reopenApp(target.id, target.app_name);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [recordingKey, search, rows, selectedId, reopenApp, hideWindow]);

  const handleMinimize = () => {
    void getCurrentWindow().minimize().catch(() => {
      void invoke("hide_window").catch(() => {});
    });
  };

  const handleOpen = (item: ClosedApp) => {
    void reopenApp(item.id, item.app_name);
  };

  return (
    <div className={`notif-stage ${theme === "light" ? "theme-light" : "theme-dark"}`}>
      <motion.div
        className="notif-card"
        initial={{ opacity: 0, y: -6, scale: 0.98 }}
        animate={{ opacity: 1, y: 0, scale: 1 }}
        transition={{ duration: 0.16, ease: "easeOut" }}
      >
        <div className="notif-titlebar" data-tauri-drag-region>
          <span className="notif-titlebar-spacer" data-tauri-drag-region />
          <span className="notif-titlebar-text" data-tauri-drag-region>
            Again
          </span>
          <div className="notif-win-btns">
            <button
              type="button"
              className="notif-win-btn"
              onClick={handleMinimize}
              aria-label="Minimize"
            >
              <svg width="10" height="10" viewBox="0 0 10 10" fill="none" aria-hidden="true">
                <path d="M1.5 7.5h7" stroke="currentColor" strokeWidth="1.4" strokeLinecap="square" />
              </svg>
            </button>
            <button
              type="button"
              className="notif-win-btn"
              onClick={hideWindow}
              aria-label="Close"
            >
              <svg width="10" height="10" viewBox="0 0 10 10" fill="none" aria-hidden="true">
                <path d="M2 2l6 6M8 2l-6 6" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
              </svg>
            </button>
          </div>
        </div>

        <header className="notif-header" data-tauri-drag-region>
          <div className="notif-icon" data-tauri-drag-region>
            <img src={againLogo} className="notif-logo-img" alt="Again" draggable={false} />
          </div>

          <input
            ref={inputRef}
            type="text"
            className="notif-search-input"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="Search…"
            spellCheck={false}
          />
        </header>

        {rows.length === 0 ? (
          <div className="log-empty">
            {search.trim() ? `No matches for "${search.trim()}"` : "No recent activity"}
          </div>
        ) : (
          <div className="log-list" role="listbox" aria-label="Recently closed applications">
            {rows.map((item, idx) => {
              const selected = item.id === selectedId;
              const taskNumber = idx + 1;
              return (
                <div
                  key={item.id}
                  role="option"
                  aria-selected={selected}
                  className={`log-row ${selected ? "is-selected" : ""}`}
                  onClick={() => setSelectedId(item.id)}
                  onDoubleClick={() => handleOpen(item)}
                >
                  <div className="log-left">
                    <span className="log-app-num">{taskNumber})</span>
                    <span className="log-app-name">{item.app_name}</span>
                  </div>

                  <button
                    type="button"
                    className="log-open-btn"
                    onClick={(e) => {
                      e.stopPropagation();
                      handleOpen(item);
                    }}
                  >
                    Open
                  </button>
                </div>
              );
            })}
          </div>
        )}

        <footer className={`notif-footer ${recordingKey ? "is-recording" : ""}`}>
          {recordingKey ? (
            <>
              <span className="footer-current">
                Current shortcut: <strong>{snapshot.settings.shortcut}</strong>
              </span>
              <button
                type="button"
                className="footer-action is-recording"
                onClick={() => setRecordingKey(false)}
              >
                Press key to change
              </button>
            </>
          ) : (
            <>
              <button
                type="button"
                className="footer-action"
                onClick={() => setRecordingKey(true)}
              >
                Key
              </button>
              <span className="footer-dot" aria-hidden="true">·</span>
              <button
                type="button"
                className="footer-action"
                onClick={() => setTheme((t) => (t === "dark" ? "light" : "dark"))}
              >
                {theme === "dark" ? "Light" : "Dark"}
              </button>
            </>
          )}
        </footer>
      </motion.div>
    </div>
  );
}

export default App;
