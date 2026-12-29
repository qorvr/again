// Unused legacy React list showing currently tracked open apps.

import type { ActiveWindow } from "../types";
import { ArrowLeftIcon, BanIcon, ZapIcon } from "./AppIcons";

interface WatchingListProps {
  windows: ActiveWindow[];
  backendLabel: string;
  onIgnore: (name: string) => void;
  onBack: () => void;
}

export function WatchingList({ windows, backendLabel, onIgnore, onBack }: WatchingListProps) {
  return (
    <>
      <div className="dd-sub-header">
        <button type="button" className="dd-back-btn" onClick={onBack}>
          <ArrowLeftIcon size={13} />
          <span>Back</span>
        </button>
        <span className="dd-backend-tag">{backendLabel}</span>
      </div>

      {windows.length === 0 ? (
        <div className="dd-empty">
          <div className="dd-empty-icon">
            <ZapIcon size={22} />
          </div>
          <div className="dd-empty-title">No live windows ({backendLabel})</div>
          <p className="dd-empty-desc">
            {backendLabel === "WYLND"
              ? "This Wayland compositor does not expose open windows to xprop/hyprctl/swaymsg."
              : "Open any desktop app and Again will track it here automatically."}
          </p>
        </div>
      ) : (
        <div className="dd-scroll">
          {windows.map((win) => {
            const target = win.wm_class || win.app_name;
            return (
              <div key={win.wid} className="dd-history-row">
                <div className="dd-history-main">
                  <div className="dd-history-top">
                    <span className="dd-app-name">{win.app_name}</span>
                    {win.wm_class && <span className="dd-count-tag">{win.wm_class}</span>}
                  </div>
                  <span className="dd-app-sub">{win.window_title}</span>
                </div>
                <div className="dd-history-right">
                  <button
                    type="button"
                    className="dd-row-micro is-always"
                    onClick={() => onIgnore(target)}
                    title={`Ignore "${target}"`}
                    aria-label={`Ignore ${target}`}
                  >
                    <BanIcon size={13} />
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </>
  );
}
