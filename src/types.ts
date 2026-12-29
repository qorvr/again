// Shared TypeScript interfaces matching the Rust structs serialized from `src-tauri/src/`.

export interface ClosedApp {
  id: string;
  app_name: string;
  window_title: string;
  wm_class: string;
  desktop_id: string | null;
  command: string[];
  category: string;
  icon_name?: string | null;
  icon_data_url?: string | null;
  closed_at: number;
  pinned: boolean;
  reopen_count: number;
}

export interface ActiveWindow {
  wid: string;
  app_name: string;
  window_title: string;
  wm_class: string;
  desktop_id: string | null;
  command: string[];
  category: string;
  pid: number | null;
}

export interface AppSettings {
  shortcut: string;
  max_history: number;
  tracking_enabled: boolean;
  auto_hide_on_reopen: boolean;
  sound_fx: boolean;
  always_on_top: boolean;
  autostart: boolean;
  ignore_apps: string[];
}

export interface AppSnapshot {
  history: ClosedApp[];
  active_windows: ActiveWindow[];
  settings: AppSettings;
  backend_label: string;
  shortcut_error: string | null;
}

export interface SettingsPatch {
  shortcut?: string;
  max_history?: number;
  tracking_enabled?: boolean;
  auto_hide_on_reopen?: boolean;
  sound_fx?: boolean;
  always_on_top?: boolean;
  autostart?: boolean;
  ignore_apps?: string[];
}

export type ActiveTab = "history" | "watching" | "prefs";
