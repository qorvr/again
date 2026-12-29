// Unused legacy React preferences panel (shortcut presets, ignore list, toggles).

import { useState } from "react";
import type { AppSettings, SettingsPatch } from "../types";
import { ArrowLeftIcon, CheckIcon, CloseIcon, PowerIcon } from "./AppIcons";

interface PrefsPanelProps {
  settings: AppSettings;
  shortcutError: string | null;
  onUpdate: (patch: SettingsPatch, okMsg?: string) => Promise<boolean>;
  onQuit: () => void;
  onBack: () => void;
}

const PRESET_SHORTCUTS = ["Ctrl+Shift+Y", "Super+Shift+T", "Ctrl+Alt+R", "Alt+Shift+T"];

export function PrefsPanel({ settings, shortcutError, onUpdate, onQuit, onBack }: PrefsPanelProps) {
  const [newIgnore, setNewIgnore] = useState("");

  const addIgnore = () => {
    const val = newIgnore.trim().toLowerCase();
    if (!val) return;
    if (!settings.ignore_apps.includes(val)) {
      void onUpdate({ ignore_apps: [...settings.ignore_apps, val] }, `Ignoring ${val}`);
    }
    setNewIgnore("");
  };

  const removeIgnore = (target: string) => {
    void onUpdate(
      { ignore_apps: settings.ignore_apps.filter((i) => i !== target) },
      `Removed ${target}`,
    );
  };

  return (
    <>
      <div className="dd-sub-header">
        <button type="button" className="dd-back-btn" onClick={onBack}>
          <ArrowLeftIcon size={13} />
          <span>Back</span>
        </button>
        <span className="dd-backend-tag">Preferences</span>
      </div>

      <div className="dd-scroll">
        <div className="dd-prefs">
          <div className="dd-pref-group">
            <div className="dd-pref-title">Shortcut Presets</div>
            <div className="dd-preset-grid">
              {PRESET_SHORTCUTS.map((sc) => (
                <button
                  key={sc}
                  type="button"
                  className={`dd-chip-btn ${settings.shortcut === sc ? "is-active" : ""}`}
                  onClick={() => void onUpdate({ shortcut: sc }, `Shortcut: ${sc}`)}
                >
                  {sc}
                </button>
              ))}
            </div>
            {shortcutError && <div className="dd-err-text">{shortcutError}</div>}
          </div>

          <hr className="dd-divider" />

          <div className="dd-pref-group">
            <div className="dd-pref-title">Behavior</div>
            <label className="dd-pref-toggle">
              <span>Track closed windows</span>
              <input
                type="checkbox"
                checked={settings.tracking_enabled}
                onChange={(e) => void onUpdate({ tracking_enabled: e.target.checked })}
              />
            </label>
            <label className="dd-pref-toggle">
              <span>Hide after reopening</span>
              <input
                type="checkbox"
                checked={settings.auto_hide_on_reopen}
                onChange={(e) => void onUpdate({ auto_hide_on_reopen: e.target.checked })}
              />
            </label>
            <label className="dd-pref-toggle">
              <span>Always on top</span>
              <input
                type="checkbox"
                checked={settings.always_on_top}
                onChange={(e) => void onUpdate({ always_on_top: e.target.checked })}
              />
            </label>
            <label className="dd-pref-toggle">
              <span>Subtle UI sounds</span>
              <input
                type="checkbox"
                checked={settings.sound_fx}
                onChange={(e) => void onUpdate({ sound_fx: e.target.checked })}
              />
            </label>
            <label className="dd-pref-toggle">
              <span>Start hidden at login</span>
              <input
                type="checkbox"
                checked={settings.autostart}
                onChange={(e) =>
                  void onUpdate(
                    { autostart: e.target.checked },
                    e.target.checked ? "Autostart enabled" : "Autostart disabled",
                  )
                }
              />
            </label>
            <div className="dd-range-row">
              <span>Max history</span>
              <input
                type="range"
                min={10}
                max={200}
                step={5}
                value={settings.max_history}
                onChange={(e) => void onUpdate({ max_history: Number(e.target.value) })}
              />
              <span className="dd-range-val">{settings.max_history}</span>
            </div>
          </div>

          <hr className="dd-divider" />

          <div className="dd-pref-group">
            <div className="dd-pref-title">Ignored Apps</div>
            <div className="dd-ignore-form">
              <input
                type="text"
                className="dd-text-input"
                value={newIgnore}
                onChange={(e) => setNewIgnore(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") addIgnore();
                }}
                placeholder="WM_CLASS or name"
              />
              <button
                type="button"
                className="dd-mini-confirm"
                onClick={addIgnore}
                style={{ width: 26, height: 26 }}
                title="Add to ignore list"
                aria-label="Add ignore"
              >
                <CheckIcon size={12} />
              </button>
            </div>
            <div className="dd-ignore-tags">
              {settings.ignore_apps.map((app) => (
                <span key={app} className="dd-ignore-tag">
                  <span>{app}</span>
                  <button type="button" onClick={() => removeIgnore(app)} aria-label={`Remove ${app}`}>
                    <CloseIcon size={9} />
                  </button>
                </span>
              ))}
            </div>
          </div>

          <hr className="dd-divider" />

          <button type="button" className="dd-row" style={{ color: "var(--red-text)" }} onClick={onQuit}>
            <span>Quit Again</span>
            <span className="dd-row-icon" style={{ color: "var(--red-text)" }}>
              <PowerIcon size={14} />
            </span>
          </button>
        </div>
      </div>
    </>
  );
}
