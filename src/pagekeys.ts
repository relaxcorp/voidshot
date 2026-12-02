import { invoke } from "@tauri-apps/api/core";
import type { ModeKeys } from "./types";

// Windows does not pass keys to the global keyboard hook while one of our own
// WebView2 windows has focus, so these windows catch capture shortcuts
// themselves. Shortcut text uses the backend's spelling: "Win+Ctrl+Shift+Alt+Key".

const CODE_NAMES: Record<string, string> = {
  PrintScreen: "PrintScreen",
  Pause: "Pause",
  ScrollLock: "ScrollLock",
  Insert: "Insert",
  Delete: "Delete",
  Home: "Home",
  End: "End",
  PageUp: "PageUp",
  PageDown: "PageDown",
  Space: "Space",
  Backquote: "Backquote",
  ArrowUp: "Up",
  ArrowDown: "Down",
  ArrowLeft: "Left",
  ArrowRight: "Right",
};

const KEYCODE_NAMES: Record<number, string> = {
  44: "PrintScreen",
  19: "Pause",
  145: "ScrollLock",
  45: "Insert",
  46: "Delete",
  36: "Home",
  35: "End",
  33: "PageUp",
  34: "PageDown",
  32: "Space",
  192: "Backquote",
  38: "Up",
  40: "Down",
  37: "Left",
  39: "Right",
  27: "Escape",
  8: "Backspace",
};

/**
 * Key name from the physical key, so the keyboard layout does not matter.
 * Input without a scan code (on-screen keyboards, remote desktop, macro
 * tools) arrives with an empty `code`; the Windows virtual-key code still
 * names the key then, and for letters it is layout-independent too.
 */
export function keyName(e: KeyboardEvent): string | null {
  const code = e.code;
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit\d$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1\d|2[0-4])$/.test(code)) return code;
  if (code === "Escape" || code === "Backspace") return code;
  if (CODE_NAMES[code]) return CODE_NAMES[code];
  if (code && code !== "Unidentified") return null;
  const k = e.keyCode;
  if (k >= 65 && k <= 90) return String.fromCharCode(k);
  if (k >= 48 && k <= 57) return String.fromCharCode(k);
  if (k >= 112 && k <= 135) return `F${k - 111}`;
  return KEYCODE_NAMES[k] ?? null;
}

const MODIFIER_CODES = /^(Control|Shift|Alt|Meta|OS)(Left|Right)?$/;

export function isModifier(e: KeyboardEvent): boolean {
  return (
    MODIFIER_CODES.test(e.code) ||
    ["Control", "Shift", "Alt", "Meta"].includes(e.key) ||
    [16, 17, 18, 91, 92].includes(e.keyCode)
  );
}

export function chordOf(e: KeyboardEvent, key: string): string {
  const parts: string[] = [];
  if (e.metaKey) parts.push("Win");
  if (e.ctrlKey) parts.push("Ctrl");
  if (e.shiftKey) parts.push("Shift");
  if (e.altKey) parts.push("Alt");
  parts.push(key);
  return parts.join("+");
}

/**
 * Windows hands PrintScreen to pages as a key-up only (the press goes to the
 * system), so that one key is read on release and every other on press.
 */
export function readsOn(e: KeyboardEvent): boolean {
  return keyName(e) === "PrintScreen" ? e.type === "keyup" : e.type === "keydown";
}

/** Fire the capture mode bound to this key press, if any. */
export function listenForModeKeys(getKeys: () => ModeKeys | null, paused: () => boolean = () => false): void {
  const onKey = (e: KeyboardEvent) => {
    if (paused() || e.repeat || !readsOn(e) || isModifier(e)) return;
    const keys = getKeys();
    const name = keyName(e);
    if (!keys || !name) return;
    const chord = chordOf(e, name);
    const mode = (Object.keys(keys) as (keyof ModeKeys)[]).find((m) => keys[m] === chord);
    if (!mode) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    void invoke("trigger_mode", { mode });
  };
  window.addEventListener("keydown", onKey, true);
  window.addEventListener("keyup", onKey, true);
}
