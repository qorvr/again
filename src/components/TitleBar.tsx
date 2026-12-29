// Unused legacy React titlebar component.

import { getCurrentWindow } from "@tauri-apps/api/window";
import { AgainMarkIcon, CloseIcon, MinusIcon, PinOnTopIcon } from "./AppIcons";

interface TitleBarProps {
  alwaysOnTop: boolean;
  tracking: boolean;
  onToggleOnTop: () => void;
  onHide: () => void;
}

export function TitleBar({ alwaysOnTop, tracking, onToggleOnTop, onHide }: TitleBarProps) {
  const minimize = () => {
    try {
      void getCurrentWindow().minimize();
    } catch {
      onHide();
    }
  };

  return (
    <header className="dd-header" data-tauri-drag-region>
      <div className="dd-header-left" data-tauri-drag-region>
        <span className="brand-mark" data-tauri-drag-region>
          <AgainMarkIcon size={14} />
        </span>
        <span className="dd-brand" data-tauri-drag-region>
          Again
        </span>
        <span
          className={`dd-dot ${tracking ? "on" : "paused"}`}
          title={tracking ? "Tracking active" : "Tracking paused"}
        />
      </div>

      <div className="dd-header-btns">
        <button
          type="button"
          className={`dd-icon-btn ${alwaysOnTop ? "is-active" : ""}`}
          onClick={onToggleOnTop}
          title={alwaysOnTop ? "Always on top: ON" : "Always on top: OFF"}
          aria-label="Toggle always on top"
        >
          <PinOnTopIcon size={13} />
        </button>
        <button
          type="button"
          className="dd-icon-btn"
          onClick={minimize}
          title="Minimize"
          aria-label="Minimize window"
        >
          <MinusIcon size={13} />
        </button>
        <button
          type="button"
          className="dd-icon-btn"
          onClick={onHide}
          title="Hide to tray (Esc)"
          aria-label="Hide window"
        >
          <CloseIcon size={13} />
        </button>
      </div>
    </header>
  );
}
