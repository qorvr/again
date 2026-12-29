// Unused legacy React component from an earlier multi-panel UI design.

import { useState } from "react";
import { motion } from "framer-motion";
import type { ClosedApp } from "../types";
import { commandPreview, formatRelativeTime } from "../utils/format";
import { AgainMarkIcon, ReopenIcon, TrashIcon } from "./AppIcons";

interface HistoryListProps {
  items: ClosedApp[];
  selectedId: string | null;
  onSelect: (id: string) => void;
  onReopen: (item: ClosedApp) => void;
  onTogglePin: (id: string) => void;
  onRemove: (id: string) => void;
  searchQuery: string;
  nowMs: number;
  shortcut: string;
}

export function HistoryList({
  items,
  selectedId,
  onSelect,
  onReopen,
  onTogglePin,
  onRemove,
  searchQuery,
  nowMs,
  shortcut,
}: HistoryListProps) {
  const [animId, setAnimId] = useState<string | null>(null);

  if (items.length === 0) {
    return (
      <div className="dd-empty">
        <div className="dd-empty-icon">
          <AgainMarkIcon size={24} />
        </div>
        <div className="dd-empty-title">
          {searchQuery ? `No matches for "${searchQuery}"` : "No closed apps yet"}
        </div>
        <p className="dd-empty-desc">
          {searchQuery
            ? "Try a different search or press Esc to clear."
            : `Close any desktop window and it shows up here. Press ${shortcut} anytime to toggle Again.`}
        </p>
      </div>
    );
  }

  return (
    <div className="dd-scroll" role="listbox" aria-label="Recently closed applications">
      {items.map((item) => {
        const selected = item.id === selectedId;
        const isAnimating = animId === item.id;
        return (
          <motion.div
            key={item.id}
            layout
            initial={{ opacity: 0, y: -4 }}
            animate={{ opacity: 1, y: 0 }}
            exit={{ opacity: 0, y: 6 }}
            transition={{ duration: 0.14 }}
            role="option"
            aria-selected={selected}
            className={`dd-history-row ${selected ? "is-selected" : ""}`}
            onClick={() => onSelect(item.id)}
            onDoubleClick={() => onReopen(item)}
            title={commandPreview(item.command, item.desktop_id)}
          >
            <div className="dd-history-main">
              <div className="dd-history-top">
                <span className="dd-app-name">{item.app_name}</span>
                {item.reopen_count > 0 && (
                  <span className="dd-count-tag">×{item.reopen_count}</span>
                )}
              </div>
              <span className="dd-app-sub">{item.window_title}</span>
            </div>

            <div className="dd-history-right" onClick={(e) => e.stopPropagation()}>
              <span className="dd-time">{formatRelativeTime(item.closed_at, nowMs)}</span>

              {/* Signature scaling/filling star SVG from the Harsh Singh snippet */}
              <button
                type="button"
                className={`dd-row-micro ${item.pinned ? "is-always" : ""}`}
                onClick={() => {
                  setAnimId(item.id);
                  window.setTimeout(() => setAnimId(null), 110);
                  onTogglePin(item.id);
                }}
                title={item.pinned ? "Remove Favorite" : "Add Favorite"}
                aria-label={item.pinned ? "Unpin" : "Pin"}
              >
                <motion.svg
                  width="12"
                  height="12"
                  viewBox="0 0 12 12"
                  fill="none"
                  animate={{ scale: isAnimating ? 0.85 : item.pinned ? 1.1 : 1 }}
                  transition={{ duration: 0.12 }}
                >
                  <motion.path
                    d="M4.12212 3.66898L0.932115 4.13148L0.875615 4.14298C0.790085 4.16569 0.712113 4.21069 0.649661 4.27339C0.58721 4.33608 0.542517 4.41423 0.520146 4.49985C0.497776 4.58547 0.498529 4.67549 0.522329 4.76072C0.546129 4.84595 0.592124 4.92334 0.655615 4.98498L2.96662 7.23448L2.42162 10.412L2.41512 10.467C2.40988 10.5554 2.42825 10.6437 2.46834 10.7227C2.50843 10.8018 2.56881 10.8687 2.64328 10.9167C2.71776 10.9648 2.80366 10.9921 2.89219 10.996C2.98072 10.9999 3.0687 10.9803 3.14712 10.939L6.00012 9.43898L8.84661 10.939L8.89662 10.962C8.97915 10.9945 9.06884 11.0045 9.15649 10.9909C9.24415 10.9773 9.32661 10.9406 9.39541 10.8846C9.46422 10.8286 9.51689 10.7554 9.54803 10.6723C9.57917 10.5892 9.58766 10.4994 9.57261 10.412L9.02711 7.23448L11.3391 4.98448L11.3781 4.94198C11.4338 4.87337 11.4704 4.79121 11.484 4.70388C11.4976 4.61655 11.4878 4.52717 11.4557 4.44485C11.4235 4.36253 11.3701 4.2902 11.3009 4.23524C11.2316 4.18028 11.1491 4.14465 11.0616 4.13198L7.87162 3.66898L6.44562 0.778985C6.40435 0.695252 6.34047 0.624742 6.26121 0.575437C6.18195 0.526132 6.09046 0.5 5.99712 0.5C5.90377 0.5 5.81228 0.526132 5.73302 0.575437C5.65376 0.624742 5.58988 0.695252 5.54862 0.778985L4.12212 3.66898Z"
                    stroke="currentColor"
                    fill={item.pinned ? "currentColor" : "transparent"}
                    transition={{ duration: 0.14 }}
                  />
                </motion.svg>
              </button>

              <button
                type="button"
                className="dd-row-micro is-danger"
                onClick={() => onRemove(item.id)}
                title="Remove entry"
                aria-label="Remove"
              >
                <TrashIcon size={12} />
              </button>

              <button
                type="button"
                className="dd-row-micro is-always"
                onClick={() => onReopen(item)}
                title="Reopen app"
                aria-label={`Reopen ${item.app_name}`}
              >
                <ReopenIcon size={13} />
              </button>
            </div>
          </motion.div>
        );
      })}
    </div>
  );
}
