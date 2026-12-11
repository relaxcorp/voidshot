import { invoke } from "@tauri-apps/api/core";
import { loadLanguage, t, translateDom } from "./i18n";
import { chordOf, isModifier, keyName, listenForModeKeys, readsOn } from "./pagekeys";
import { DEFAULT_KEYS, type ModeKeys, type RedactStyle, type Settings } from "./types";

const $ = <T extends HTMLElement>(id: string): T => document.getElementById(id) as T;

const hotkey = $<HTMLInputElement>("hotkey");
const saveDir = $<HTMLInputElement>("save_dir");
const format = $<HTMLSelectElement>("format");
const quality = $<HTMLInputElement>("jpeg_quality");
const qualityVal = $<HTMLOutputElement>("quality_val");
const qualityField = $<HTMLDivElement>("quality_field");
const redactStyle = $<HTMLSelectElement>("redact_style");
const redactPadding = $<HTMLInputElement>("redact_padding");
const copyOnSave = $<HTMLInputElement>("copy_on_save");
const quickSave = $<HTMLInputElement>("quick_save");
const showMagnifier = $<HTMLInputElement>("show_magnifier");
const autostart = $<HTMLInputElement>("autostart");
const runAsAdmin = $<HTMLInputElement>("run_as_admin");
const drawOutside = $<HTMLInputElement>("draw_outside");
const hints = $<HTMLInputElement>("hints");
const compactToolbar = $<HTMLInputElement>("compact_toolbar");
const language = $<HTMLSelectElement>("language");
const savedFlag = $<HTMLSpanElement>("saved");
const keysHint = $<HTMLParagraphElement>("keys_hint");

// The keyboard hook that owns the mode keys exists only on Windows; anywhere
// else the single extra shortcut is the way in.
if (/Windows/.test(navigator.userAgent)) $<HTMLDivElement>("hotkey_row").hidden = true;

/** Translate a KeyboardEvent into Tauri's accelerator syntax. */
function toAccelerator(e: KeyboardEvent): string | null {
  const parts: string[] = [];
  if (e.ctrlKey) parts.push("Control");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  if (e.metaKey) parts.push("Super");

  const code = e.code;
  let key: string | null = null;

  if (/^Key[A-Z]$/.test(code)) key = code.slice(3);
  else if (/^Digit\d$/.test(code)) key = code.slice(5);
  else if (/^F\d{1,2}$/.test(code)) key = code;
  else if (code === "PrintScreen") key = "PrintScreen";
  else if (code === "Insert") key = "Insert";
  else if (code === "Home") key = "Home";
  else if (code === "End") key = "End";
  else if (code === "PageUp") key = "PageUp";
  else if (code === "PageDown") key = "PageDown";
  else if (code === "Space") key = "Space";
  else if (code === "Backquote") key = "`";

  if (!key) return null;
  // A bare letter would swallow that key system-wide, so require a modifier
  // unless it is a standalone key like PrintScreen or a function key.
  const standalone = /^(PrintScreen|F\d{1,2}|Insert|Home|End|PageUp|PageDown)$/.test(key);
  if (parts.length === 0 && !standalone) return null;

  parts.push(key);
  return parts.join("+");
}

// Fields this window has no control for ride along untouched on save.
let loaded: Settings | null = null;
let flashTimer = 0;

function flash(text: string, error = false): void {
  savedFlag.textContent = text;
  savedFlag.classList.toggle("err", error);
  savedFlag.classList.add("visible");
  window.clearTimeout(flashTimer);
  flashTimer = window.setTimeout(() => savedFlag.classList.remove("visible"), error ? 4000 : 1200);
}

async function save(): Promise<void> {
  if (!loaded) return;
  const next: Settings = {
    ...loaded,
    keys: { ...keys },
    hotkey: hotkey.value.trim(),
    save_dir: saveDir.value.trim(),
    format: format.value,
    jpeg_quality: Number(quality.value) || 92,
    copy_on_save: copyOnSave.checked,
    quick_save: quickSave.checked,
    redact_style: redactStyle.value as RedactStyle,
    redact_padding: Number(redactPadding.value) || 0,
    show_magnifier: showMagnifier.checked,
    autostart: autostart.checked,
    run_as_admin: runAsAdmin.checked,
    draw_outside: drawOutside.checked,
    hints: hints.checked,
    compact_toolbar: compactToolbar.checked,
    language: language.value,
  };
  try {
    await invoke("set_settings", { new: next });
    const relabel = next.language !== loaded.language;
    loaded = next;
    if (relabel) {
      await applyLanguage();
      renderKeys();
    }
    flash(t("Saved"));
  } catch (e) {
    // Put back whatever did not take (a refused UAC prompt, a taken hotkey).
    runAsAdmin.checked = loaded.run_as_admin;
    hotkey.value = loaded.hotkey;
    keys = { ...loaded.keys };
    renderKeys();
    flash(String(e), true);
  }
}

/** Segmented buttons drive a hidden <select>, so the rest of the code sees one value. */
function bindSegment(segId: string, select: HTMLSelectElement): () => void {
  const seg = $<HTMLDivElement>(segId);
  const sync = () => {
    seg.querySelectorAll<HTMLButtonElement>("button").forEach((b) => {
      b.classList.toggle("on", b.dataset.v === select.value);
    });
  };
  seg.addEventListener("click", (e) => {
    const b = (e.target as HTMLElement).closest<HTMLButtonElement>("button");
    if (!b?.dataset.v || b.dataset.v === select.value) return;
    select.value = b.dataset.v;
    select.dispatchEvent(new Event("change"));
  });
  select.addEventListener("change", sync);
  return sync;
}

const syncFormat = bindSegment("format_seg", format);
const syncRedact = bindSegment("redact_seg", redactStyle);
const syncLanguage = bindSegment("language_seg", language);

async function applyLanguage(): Promise<void> {
  await loadLanguage();
  translateDom();
  document.title = t("Voidshot — Settings");
}

hotkey.addEventListener("keydown", (e) => {
  e.preventDefault();
  const accel = toAccelerator(e);
  if (!accel) return;
  hotkey.value = accel;
  void save();
});

format.addEventListener("change", () => {
  qualityField.hidden = format.value !== "jpg";
  void save();
});

quality.addEventListener("input", () => {
  qualityVal.textContent = quality.value;
});

for (const el of [quality, redactStyle, redactPadding, saveDir, language]) {
  el.addEventListener("change", () => void save());
}
for (const el of [copyOnSave, quickSave, showMagnifier, autostart, runAsAdmin, drawOutside, hints, compactToolbar]) {
  el.addEventListener("change", () => void save());
}

// ---- capture-mode shortcuts

type Mode = keyof ModeKeys;
let keys: ModeKeys = { ...DEFAULT_KEYS };
let recording = false;

const modeRows = [...document.querySelectorAll<HTMLLIElement>(".s-modes li")];
const bindButton = (li: HTMLLIElement) => li.querySelector<HTMLButtonElement>(".s-bind")!;

/** "Ctrl+Shift+PrintScreen" -> "Ctrl + Shift + PrtSc". */
function keyLabel(accel: string): string {
  if (!accel) return t("Off");
  return accel.split("+").map((k) => (k === "PrintScreen" ? "PrtSc" : k)).join(" + ");
}

function renderKeys(): void {
  for (const li of modeRows) {
    const accel = keys[li.dataset.mode as Mode] ?? "";
    const b = bindButton(li);
    b.textContent = keyLabel(accel);
    b.classList.toggle("off", !accel);
  }
}

// Hovering a mode presses its keys on the little keyboard above it. A key the
// board does not have takes over the PrtSc cap for the moment.
const caps = document.querySelectorAll<HTMLElement>(".s-cap");
const mainCap = document.querySelector<HTMLElement>('.s-cap[data-k="prt"]')!;
const mainCapHtml = mainCap.innerHTML;
function press(accel: string): void {
  const parts = accel ? accel.split("+") : [];
  const main = parts[parts.length - 1] ?? "";
  const down = new Set(parts.slice(0, -1).map((p) => p.toLowerCase()));
  if (main) down.add("prt");
  caps.forEach((c) => c.classList.toggle("on", down.has(c.dataset.k ?? "")));
  if (main && main !== "PrintScreen") mainCap.textContent = main;
  else mainCap.innerHTML = mainCapHtml;
}
for (const li of modeRows) {
  li.addEventListener("mouseenter", () => !recording && press(keys[li.dataset.mode as Mode] ?? ""));
  li.addEventListener("mouseleave", () => !recording && press(""));
  bindButton(li).addEventListener("click", () => void rebind(li));
}

/**
 * The next key combination pressed in this window. null = cancelled (Esc, a
 * click, the window losing focus), "" = Backspace, i.e. turn the mode off.
 */
function nextChord(): Promise<string | null> {
  return new Promise((resolve) => {
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopImmediatePropagation();
      if (e.repeat || isModifier(e) || !readsOn(e)) return;
      const bare = !(e.ctrlKey || e.shiftKey || e.altKey || e.metaKey);
      const name = keyName(e);
      if (bare && name === "Escape") return done(null);
      if (bare && name === "Backspace") return done("");
      done(chordOf(e, name ?? (e.code || e.key || "?")));
    };
    const cancel = () => done(null);
    const done = (result: string | null) => {
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("keyup", onKey, true);
      window.removeEventListener("pointerdown", cancel, true);
      window.removeEventListener("blur", cancel);
      resolve(result);
    };
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("keyup", onKey, true);
    window.addEventListener("pointerdown", cancel, true);
    window.addEventListener("blur", cancel);
  });
}

async function rebind(li: HTMLLIElement): Promise<void> {
  if (recording || !loaded) return;
  const mode = li.dataset.mode as Mode;
  const b = bindButton(li);
  recording = true;
  li.classList.add("on");
  b.classList.add("rec");
  b.textContent = t("Press keys…");
  keysHint.textContent = t("Esc cancels · Backspace turns the mode off");
  // The global hook would otherwise eat a shortcut that is already bound.
  await invoke("pause_hotkeys", { paused: true }).catch(() => {});
  try {
    const raw = await nextChord();
    if (raw === null) return;
    const got = raw === "" ? "" : await invoke<string>("normalize_keys", { keys: raw });
    const clash = (Object.keys(keys) as Mode[]).find((m) => m !== mode && got && keys[m] === got);
    if (clash) {
      flash(t("{k} is already used by another mode", { k: keyLabel(got) }), true);
      return;
    }
    if (got === keys[mode]) return;
    keys = { ...keys, [mode]: got };
    await save();
  } catch (e) {
    flash(String(e), true);
  } finally {
    void invoke("pause_hotkeys", { paused: false }).catch(() => {});
    recording = false;
    li.classList.remove("on");
    b.classList.remove("rec");
    keysHint.textContent = t("Click a shortcut to change it");
    renderKeys();
    press(li.matches(":hover") ? keys[mode] : "");
  }
}

// Capture shortcuts pressed while this window is in front never reach the
// global hook; answer them here.
listenForModeKeys(() => (loaded ? keys : null), () => recording);

async function load(): Promise<void> {
  const s = await invoke<Settings>("get_settings");
  loaded = s;
  hotkey.value = s.hotkey;
  saveDir.value = s.save_dir;
  format.value = s.format === "jpg" || s.format === "jpeg" ? "jpg" : "png";
  quality.value = String(s.jpeg_quality);
  qualityVal.textContent = String(s.jpeg_quality);
  redactStyle.value = s.redact_style;
  redactPadding.value = String(s.redact_padding);
  copyOnSave.checked = s.copy_on_save;
  quickSave.checked = s.quick_save;
  showMagnifier.checked = s.show_magnifier;
  autostart.checked = s.autostart;
  runAsAdmin.checked = s.run_as_admin;
  drawOutside.checked = s.draw_outside ?? false;
  hints.checked = s.hints ?? true;
  compactToolbar.checked = s.compact_toolbar ?? false;
  language.value = ["en", "ru"].includes(s.language) ? s.language : "auto";
  keys = { ...DEFAULT_KEYS, ...s.keys };
  renderKeys();
  qualityField.hidden = format.value !== "jpg";
  syncFormat();
  syncRedact();
  syncLanguage();
}

void applyLanguage().then(load);
