import { useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import type { ActiveTab, ClosedApp } from "./types";
import { useAgain } from "./hooks/useAgain";
import { formatShortcutFromEvent } from "./utils/format";
import { playUiSound } from "./utils/sound";
import { TitleBar } from "./components/TitleBar";
import { Toolbar } from "./components/Toolbar";
import { HistoryList } from "./components/HistoryList";
import { WatchingList } from "./components/WatchingList";
import { PrefsPanel } from "./components/PrefsPanel";
import { StatusBar } from "./components/StatusBar";

export function App() {
  const {
    snapshot,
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
  } = useAgain();

  const [activeTab, setActiveTab] = useState<ActiveTab>("history");
  const [search, setSearch] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [recordingShortcut, setRecordingShortcut] = useState(false);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const searchRef = useRef<HTMLInputElement | null>(null);

  const sfx = snapshot.settings.sound_fx;

  useEffect(() => {
    const id = window.setInterval(() => setNowMs(Date.now()), 5000);
    return () => window.clearInterval(id);
  }, []);

  useEffect(() => {
    if (popupPulse > 0) {
      setActiveTab("history");
      playUiSound("pop", sfx);
      window.setTimeout(() => searchRef.current?.focus(), 40);
    }
  }, [popupPulse, sfx]);

  const filteredHistory = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return snapshot.history;
    return snapshot.history.filter(
      (item) =>
        item.app_name.toLowerCase().includes(q) ||
        item.window_title.toLowerCase().includes(q) ||
        item.wm_class.toLowerCase().includes(q) ||
        item.command.join(" ").toLowerCase().includes(q),
    );
  }, [snapshot.history, search]);

  const filteredWatching = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return snapshot.active_windows;
    return snapshot.active_windows.filter(
      (win) =>
        win.app_name.toLowerCase().includes(q) ||
        win.window_title.toLowerCase().includes(q) ||
        win.wm_class.toLowerCase().includes(q),
    );
  }, [snapshot.active_windows, search]);

  useEffect(() => {
    if (filteredHistory.length === 0) {
      setSelectedId(null);
      return;
    }
    if (!selectedId || !filteredHistory.some((h) => h.id === selectedId)) {
      setSelectedId(filteredHistory[0].id);
    }
  }, [filteredHistory, selectedId]);

  useEffect(() => {
    if (!recordingShortcut) return;
    const onKeyDown = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") {
        setRecordingShortcut(false);
        playUiSound("click", sfx);
        return;
      }
      const combo = formatShortcutFromEvent(e);
      if (!combo) return;
      setRecordingShortcut(false);
      void updateSettings({ shortcut: combo }, `Shortcut: ${combo}`).then((ok) => {
        playUiSound(ok ? "reopen" : "error", sfx);
      });
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [recordingShortcut, sfx, updateSettings]);

  useEffect(() => {
    if (recordingShortcut) return;
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const inInput = target?.tagName === "INPUT" || target?.tagName === "TEXTAREA";

      if (e.key === "Escape") {
        if (search) {
          setSearch("");
          playUiSound("click", sfx);
        } else if (activeTab !== "history") {
          setActiveTab("history");
        } else {
          hideWindow();
        }
        return;
      }

      if (e.key === "/" && !inInput) {
        e.preventDefault();
        searchRef.current?.focus();
        return;
      }

      if (activeTab !== "history" || filteredHistory.length === 0) return;

      if (e.key === "ArrowDown") {
        e.preventDefault();
        const idx = filteredHistory.findIndex((i) => i.id === selectedId);
        setSelectedId(filteredHistory[(idx + 1) % filteredHistory.length].id);
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        const idx = filteredHistory.findIndex((i) => i.id === selectedId);
        setSelectedId(filteredHistory[(idx - 1 + filteredHistory.length) % filteredHistory.length].id);
      } else if (e.key === "Enter" && !inInput) {
        const chosen = filteredHistory.find((i) => i.id === selectedId) ?? filteredHistory[0];
        if (chosen) void handleReopen(chosen);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  });

  const handleReopen = async (item: ClosedApp) => {
    const ok = await reopenApp(item.id, item.app_name);
    playUiSound(ok ? "reopen" : "error", sfx);
  };

  const handleReopenLast = async () => {
    const ok = await reopenLast();
    playUiSound(ok ? "reopen" : "error", sfx);
  };

  return (
    <motion.div
      className="dropdown-shell"
      initial={{ opacity: 0, scale: 0.985, y: -4 }}
      animate={{ opacity: 1, scale: 1, y: 0 }}
      transition={{ duration: 0.14 }}
    >
      <TitleBar
        alwaysOnTop={snapshot.settings.always_on_top}
        tracking={snapshot.settings.tracking_enabled}
        onToggleOnTop={() => {
          playUiSound("click", sfx);
          void updateSettings({ always_on_top: !snapshot.settings.always_on_top });
        }}
        onHide={() => {
          playUiSound("click", sfx);
          hideWindow();
        }}
      />

      <Toolbar
        activeTab={activeTab}
        search={search}
        onSearchChange={setSearch}
        searchRef={searchRef}
        shortcut={snapshot.settings.shortcut}
        recordingShortcut={recordingShortcut}
        onToggleRecordShortcut={() => {
          playUiSound("click", sfx);
          setRecordingShortcut((prev) => {
            if (!prev) showToast("Press new shortcut (Esc cancels)", "info");
            return !prev;
          });
        }}
        shortcutError={snapshot.shortcut_error}
      />

      <hr className="dd-divider" />

      <AnimatePresence mode="wait" initial={false}>
        {activeTab === "history" && (
          <motion.div
            key="history"
            style={{ flex: 1, minHeight: 0, display: "flex", flexDirection: "column" }}
            initial={{ opacity: 0, y: -6 }}
            animate={{ opacity: 1, y: 0 }}
            exit={{ opacity: 0, y: 6 }}
            transition={{ duration: 0.13 }}
          >
            <HistoryList
              items={filteredHistory}
              selectedId={selectedId}
              onSelect={(id) => {
                setSelectedId(id);
                playUiSound("click", sfx);
              }}
              onReopen={(item) => void handleReopen(item)}
              onTogglePin={(id) => {
                playUiSound("click", sfx);
                void togglePin(id);
              }}
              onRemove={(id) => {
                playUiSound("click", sfx);
                void removeItem(id);
              }}
              searchQuery={search.trim()}
              nowMs={nowMs}
              shortcut={snapshot.settings.shortcut}
            />
          </motion.div>
        )}

        {activeTab === "watching" && (
          <motion.div
            key="watching"
            style={{ flex: 1, minHeight: 0, display: "flex", flexDirection: "column" }}
            initial={{ opacity: 0, y: -6 }}
            animate={{ opacity: 1, y: 0 }}
            exit={{ opacity: 0, y: 6 }}
            transition={{ duration: 0.13 }}
          >
            <WatchingList
              windows={filteredWatching}
              backendLabel={snapshot.backend_label}
              onIgnore={(name) => {
                playUiSound("click", sfx);
                void ignoreApp(name);
              }}
              onBack={() => {
                playUiSound("click", sfx);
                setActiveTab("history");
              }}
            />
          </motion.div>
        )}

        {activeTab === "prefs" && (
          <motion.div
            key="prefs"
            style={{ flex: 1, minHeight: 0, display: "flex", flexDirection: "column" }}
            initial={{ opacity: 0, y: -6 }}
            animate={{ opacity: 1, y: 0 }}
            exit={{ opacity: 0, y: 6 }}
            transition={{ duration: 0.13 }}
          >
            <PrefsPanel
              settings={snapshot.settings}
              shortcutError={snapshot.shortcut_error}
              onUpdate={updateSettings}
              onQuit={() => {
                playUiSound("click", sfx);
                quitApp();
              }}
              onBack={() => {
                playUiSound("click", sfx);
                setActiveTab("history");
              }}
            />
          </motion.div>
        )}
      </AnimatePresence>

      <StatusBar
        activeTab={activeTab}
        onTabChange={(tab) => {
          playUiSound("click", sfx);
          setActiveTab(tab);
        }}
        tracking={snapshot.settings.tracking_enabled}
        historyCount={snapshot.history.length}
        watchingCount={snapshot.active_windows.length}
        toast={toast}
        onReopenLast={() => void handleReopenLast()}
        onToggleTracking={() => {
          playUiSound("click", sfx);
          const next = !snapshot.settings.tracking_enabled;
          void updateSettings(
            { tracking_enabled: next },
            next ? "Tracking resumed" : "Tracking paused",
          );
        }}
        onClearHistory={() => {
          playUiSound("click", sfx);
          void clearHistory(false);
        }}
      />
    </motion.div>
  );
}

export default App;
