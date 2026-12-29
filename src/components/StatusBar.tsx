// Unused legacy React bottom status bar component.

import { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import type { ActiveTab } from "../types";
import { GearIcon, PauseIcon, PlayIcon, ReopenIcon, TrashIcon, ZapIcon } from "./AppIcons";

interface StatusBarProps {
  activeTab: ActiveTab;
  onTabChange: (tab: ActiveTab) => void;
  tracking: boolean;
  historyCount: number;
  watchingCount: number;
  toast: { text: string; kind: "ok" | "err" | "info" } | null;
  onReopenLast: () => void;
  onToggleTracking: () => void;
  onClearHistory: () => void;
}

const HOLD_MAX_MS = 1000;

export function StatusBar({
  activeTab,
  onTabChange,
  tracking,
  historyCount,
  watchingCount,
  toast,
  onReopenLast,
  onToggleTracking,
  onClearHistory,
}: StatusBarProps) {
  const [holding, setHolding] = useState(false);
  const [elapsed, setElapsed] = useState(0);
  const firedRef = useRef(false);

  const handleStart = () => {
    if (historyCount === 0) return;
    firedRef.current = false;
    setHolding(true);
  };

  const handleEnd = () => {
    setHolding(false);
    setElapsed(0);
    firedRef.current = false;
  };

  useEffect(() => {
    if (!holding) return;
    const timer = window.setInterval(() => {
      setElapsed((prev) => {
        const next = Math.min(prev + 50, HOLD_MAX_MS);
        if (next >= HOLD_MAX_MS && !firedRef.current) {
          firedRef.current = true;
          setHolding(false);
          onClearHistory();
          return 0;
        }
        return next;
      });
    }, 50);
    return () => window.clearInterval(timer);
  }, [holding, onClearHistory]);

  const widthPct = (elapsed / HOLD_MAX_MS) * 100;

  return (
    <footer className="dd-footer">
      <AnimatePresence>
        {toast && (
          <motion.div
            key={toast.text}
            initial={{ opacity: 0, y: 4 }}
            animate={{ opacity: 1, y: 0 }}
            exit={{ opacity: 0, y: -4 }}
            transition={{ duration: 0.14 }}
            className={`dd-toast ${toast.kind === "ok" ? "is-ok" : toast.kind === "err" ? "is-err" : ""}`}
            aria-live="polite"
          >
            {toast.text}
          </motion.div>
        )}
      </AnimatePresence>

      <hr className="dd-divider" />

      <button
        type="button"
        className="dd-row"
        onClick={onReopenLast}
        disabled={historyCount === 0}
      >
        <span>Reopen Last</span>
        <span className="dd-row-icon">
          <ReopenIcon size={14} />
        </span>
      </button>

      {/* Vertical slide-swap Pause/Resume toggle matching snippet */}
      <button type="button" className="dd-row-anim" onClick={onToggleTracking}>
        <AnimatePresence initial={false}>
          {tracking ? (
            <motion.span
              key="pause"
              className="dd-row-anim-label"
              initial={{ y: -10, opacity: 0 }}
              animate={{ y: 0, opacity: 1 }}
              exit={{ y: 10, opacity: 0 }}
              transition={{ duration: 0.15 }}
            >
              Pause Tracking
            </motion.span>
          ) : (
            <motion.span
              key="resume"
              className="dd-row-anim-label"
              initial={{ y: -10, opacity: 0 }}
              animate={{ y: 0, opacity: 1 }}
              exit={{ y: 10, opacity: 0 }}
              transition={{ duration: 0.15 }}
            >
              Resume Tracking
            </motion.span>
          )}
        </AnimatePresence>
        <span className="dd-row-icon">{tracking ? <PauseIcon size={14} /> : <PlayIcon size={14} />}</span>
      </button>

      <button
        type="button"
        className={`dd-row ${activeTab === "watching" ? "is-selected" : ""}`}
        onClick={() => onTabChange(activeTab === "watching" ? "history" : "watching")}
      >
        <span>Live Windows</span>
        <span style={{ display: "inline-flex", alignItems: "center" }}>
          <span className="dd-badge">{watchingCount}</span>
          <span className="dd-row-icon">
            <ZapIcon size={14} />
          </span>
        </span>
      </button>

      <button
        type="button"
        className={`dd-row ${activeTab === "prefs" ? "is-selected" : ""}`}
        onClick={() => onTabChange(activeTab === "prefs" ? "history" : "prefs")}
      >
        <span>Preferences</span>
        <span className="dd-row-icon">
          <GearIcon size={14} />
        </span>
      </button>

      <hr className="dd-divider" />

      {/* Exact Harsh Singh hold-to-confirm destructive action with animated fill bar */}
      <button
        type="button"
        className="dd-hold-danger"
        disabled={historyCount === 0}
        onMouseDown={handleStart}
        onMouseUp={handleEnd}
        onMouseLeave={handleEnd}
        onTouchStart={handleStart}
        onTouchEnd={handleEnd}
        title="Hold for 1 second to clear unpinned history"
      >
        <AnimatePresence initial={false}>
          {holding ? (
            <motion.span
              key="hold"
              className="dd-hold-label"
              initial={{ y: -10, opacity: 0 }}
              animate={{ y: 0, opacity: 1 }}
              exit={{ y: 10, opacity: 0 }}
              transition={{ duration: 0.14 }}
            >
              Hold to Confirm
            </motion.span>
          ) : (
            <motion.span
              key="clear"
              className="dd-hold-label"
              initial={{ y: -10, opacity: 0 }}
              animate={{ y: 0, opacity: 1 }}
              exit={{ y: 10, opacity: 0 }}
              transition={{ duration: 0.14 }}
            >
              Clear History
            </motion.span>
          )}
        </AnimatePresence>
        <span className="dd-hold-icon">
          <TrashIcon size={14} />
        </span>
        <div className="dd-hold-bg">
          <motion.div
            className="dd-hold-fill"
            initial={{ width: 0 }}
            animate={{ width: `${widthPct}%` }}
            transition={{ duration: 0.05, ease: "linear" }}
          />
        </div>
      </button>
    </footer>
  );
}
