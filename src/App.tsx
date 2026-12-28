import { useEffect, useMemo, useRef, useState } from "react";
import { motion } from "framer-motion";
import { PixelMascot } from "./components/PixelMascot";
import { useAgain } from "./hooks/useAgain";
import type { ClosedApp } from "./types";

export function App() {
  const { snapshot, reopenApp, hideWindow } = useAgain();
  const [search, setSearch] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);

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
  }, [search, rows, selectedId, reopenApp, hideWindow]);

  const handleOpen = (item: ClosedApp) => {
    void reopenApp(item.id, item.app_name);
  };

  return (
    <div className="notif-stage">
      <motion.div
        className="notif-card"
        initial={{ opacity: 0, y: -6, scale: 0.98 }}
        animate={{ opacity: 1, y: 0, scale: 1 }}
        transition={{ duration: 0.16, ease: "easeOut" }}
      >
        <header className="notif-header" data-tauri-drag-region>
          <div className="notif-icon" data-tauri-drag-region>
            <PixelMascot size={28} />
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
              return (
                <div
                  key={item.id}
                  role="option"
                  aria-selected={selected}
                  className={`log-row ${idx % 2 === 0 ? "is-zebra" : ""} ${selected ? "is-selected" : ""}`}
                  onClick={() => setSelectedId(item.id)}
                  onDoubleClick={() => handleOpen(item)}
                  title={`${item.app_name} — ${item.window_title}`}
                >
                  <span className="log-app-name">{item.app_name}</span>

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
      </motion.div>
    </div>
  );
}

export default App;
