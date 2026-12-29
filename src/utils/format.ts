// Helper for turning a Unix timestamp into a short relative string (e.g. "Just now", "2m ago").

export function formatRelativeTime(unixSeconds: number, nowMs: number): string {
  const diff = Math.max(0, Math.floor(nowMs / 1000) - unixSeconds);
  if (diff < 8) return "Just now";
  if (diff < 60) return `${diff}s ago`;
  const mins = Math.floor(diff / 60);
  if (mins < 60) return `${mins}m ago`;
  const hrs = Math.floor(mins / 60);
  if (hrs < 24) return `${hrs}h ago`;
  const days = Math.floor(hrs / 24);
  if (days < 7) return `${days}d ago`;
  const d = new Date(unixSeconds * 1000);
  return `${d.getMonth() + 1}/${d.getDate()}`;
}

export function formatHeldModifiers(e: KeyboardEvent): string {
  const mods: string[] = [];
  if (e.metaKey || e.getModifierState?.("Super") || e.getModifierState?.("Meta")) {
    mods.push("Super");
  }
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");
  return mods.join("+");
}

export function formatShortcutFromEvent(e: KeyboardEvent): string | null {
  const rawKey = e.key;
  if (["Control", "Shift", "Alt", "Meta", "Super", "OS"].includes(rawKey)) {
    return null;
  }

  const mods: string[] = [];
  if (e.metaKey || e.getModifierState?.("Super") || e.getModifierState?.("Meta")) {
    mods.push("Super");
  }
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");

  if (mods.length === 0 && !/^F([1-9]|1[0-2])$/.test(rawKey)) {
    return null;
  }

  const key = normalizeKeyName(rawKey, e.code);
  if (!key) return null;

  return [...mods, key].join("+");
}

function normalizeKeyName(key: string, code: string): string | null {
  if (/^Key([A-Z])$/.test(code)) {
    return code.slice(3);
  }
  if (/^Digit([0-9])$/.test(code)) {
    return code.slice(5);
  }
  if (/^F([1-9]|1[0-2])$/.test(key)) {
    return key;
  }
  const map: Record<string, string> = {
    " ": "Space",
    Spacebar: "Space",
    ArrowUp: "Up",
    ArrowDown: "Down",
    ArrowLeft: "Left",
    ArrowRight: "Right",
    Escape: "Escape",
    Enter: "Enter",
    Tab: "Tab",
    Backspace: "Backspace",
    Delete: "Delete",
    "`": "Backquote",
    "-": "Minus",
    "=": "Equal",
    "[": "BracketLeft",
    "]": "BracketRight",
    "\\": "Backslash",
    ";": "Semicolon",
    "'": "Quote",
    ",": "Comma",
    ".": "Period",
    "/": "Slash",
  };
  if (map[key]) return map[key];
  if (key.length === 1) return key.toUpperCase();
  return null;
}

export function commandPreview(command: string[], desktopId: string | null): string {
  if (command.length > 0) {
    return command.join(" ");
  }
  if (desktopId) {
    return `${desktopId}.desktop`;
  }
  return "Unknown command";
}
