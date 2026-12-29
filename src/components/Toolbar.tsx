// Unused legacy React toolbar component.

import { RefObject } from "react";
import { AnimatePresence, motion } from "framer-motion";
import type { ActiveTab } from "../types";
import { CloseIcon, PencilIcon, SearchIcon } from "./AppIcons";

interface ToolbarProps {
  activeTab: ActiveTab;
  search: string;
  onSearchChange: (val: string) => void;
  searchRef: RefObject<HTMLInputElement | null>;
  shortcut: string;
  recordingShortcut: boolean;
  heldMods: string;
  onToggleRecordShortcut: () => void;
  shortcutError: string | null;
}

export function Toolbar({
  activeTab,
  search,
  onSearchChange,
  searchRef,
  shortcut,
  recordingShortcut,
  heldMods,
  onToggleRecordShortcut,
  shortcutError,
}: ToolbarProps) {
  return (
    <section className="dd-top-controls">
      {activeTab !== "prefs" && (
        <label className="dd-search-pill" aria-label="Search applications">
          <span className="dd-search-icon">
            <SearchIcon size={13} />
          </span>
          <input
            ref={searchRef}
            type="text"
            value={search}
            onChange={(e) => onSearchChange(e.target.value)}
            placeholder={activeTab === "watching" ? "Search open windows..." : "Search closed apps..."}
            spellCheck={false}
          />
          <AnimatePresence>
            {search && (
              <motion.button
                type="button"
                className="dd-mini-confirm"
                initial={{ opacity: 0, scale: 0.8 }}
                animate={{ opacity: 1, scale: 1 }}
                exit={{ opacity: 0, scale: 0.8 }}
                transition={{ duration: 0.12 }}
                onClick={() => {
                  onSearchChange("");
                  searchRef.current?.focus();
                }}
                aria-label="Clear search"
                title="Clear search"
              >
                <CloseIcon size={10} />
              </motion.button>
            )}
          </AnimatePresence>
        </label>
      )}

      {/* Inline-animated shortcut row (replicates Harsh Singh Edit Name transition) */}
      <div className={`dd-edit-wrap ${recordingShortcut ? "is-active" : ""}`}>
        <div className="dd-edit-bg" />
        <AnimatePresence initial={false}>
          {recordingShortcut ? (
            <motion.div
              key="recording"
              initial={{ y: -10, opacity: 0 }}
              animate={{ y: 0, opacity: 1 }}
              exit={{ y: 10, opacity: 0 }}
              transition={{ duration: 0.15 }}
              className="dd-edit-inner"
            >
              <span className="dd-shortcut-val is-recording">
                {heldMods ? `${heldMods}+…` : "Press new shortcut…"}
              </span>
              <div className="dd-edit-actions">
                <button
                  type="button"
                  className="dd-mini-confirm"
                  onClick={onToggleRecordShortcut}
                  title="Cancel (Esc)"
                  aria-label="Cancel shortcut recording"
                >
                  <CloseIcon size={11} />
                </button>
              </div>
            </motion.div>
          ) : (
            <motion.button
              key="idle"
              type="button"
              initial={{ y: -10, opacity: 0 }}
              animate={{ y: 0, opacity: 1 }}
              exit={{ y: 10, opacity: 0 }}
              transition={{ duration: 0.15 }}
              className="dd-edit-inner"
              style={{ border: "none", background: "transparent", cursor: "pointer", height: "100%" }}
              onClick={onToggleRecordShortcut}
              title={shortcutError ? `${shortcutError} — click to change` : "Click to change global shortcut"}
            >
              <span>Shortcut</span>
              <span style={{ display: "inline-flex", alignItems: "center" }}>
                <span className={`dd-shortcut-val ${shortcutError ? "has-err" : ""}`}>{shortcut}</span>
                <span className="dd-row-icon">
                  <PencilIcon size={13} />
                </span>
              </span>
            </motion.button>
          )}
        </AnimatePresence>
      </div>
    </section>
  );
}
