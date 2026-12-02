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

/** Key name from the physical key, so the keyboard layout does not matter. */
export function keyName(code: string): string | null {
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit\d$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1\d|2[0-4])$/.test(code)) return code;
  return CODE_NAMES[code] ?? null;
}

const MODIFIER_CODES = /^(Control|Shift|Alt|Meta|OS)(Left|Right)?$/;

export function isModifier(e: KeyboardEvent): boolean {
  return MODIFIER_CODES.test(e.code) || ["Control", "Shift", "Alt", "Meta"].includes(e.key);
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
  return e.code === "PrintScreen" ? e.type === "keyup" : e.type === "keydown";
}

/** Fire the capture mode bound to this key press, if any. */
export function listenForModeKeys(getKeys: () => ModeKeys | null, paused: () => boolean = () => false): void {
  const onKey = (e: KeyboardEvent) => {
    if (paused() || e.repeat || !readsOn(e) || isModifier(e)) return;
    const keys = getKeys();
    const name = keyName(e.code);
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
