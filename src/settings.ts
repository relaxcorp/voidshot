import { invoke } from "@tauri-apps/api/core";
import { loadLanguage, t, translateDom } from "./i18n";
import type { RedactStyle, Settings } from "./types";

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
const language = $<HTMLSelectElement>("language");
const savedFlag = $<HTMLSpanElement>("saved");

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
    language: language.value,
  };
  try {
    await invoke("set_settings", { new: next });
    const relabel = next.language !== loaded.language;
    loaded = next;
    if (relabel) await applyLanguage();
    flash(t("Saved"));
  } catch (e) {
    // Put back whatever did not take (a refused UAC prompt, a taken hotkey).
    runAsAdmin.checked = loaded.run_as_admin;
    hotkey.value = loaded.hotkey;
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
for (const el of [copyOnSave, quickSave, showMagnifier, autostart, runAsAdmin]) {
  el.addEventListener("change", () => void save());
}

// Hovering a mode presses its keys on the little keyboard above it.
const caps = document.querySelectorAll<HTMLElement>(".s-cap");
const press = (keys: string[]) => {
  caps.forEach((c) => c.classList.toggle("on", keys.includes(c.dataset.k ?? "")));
};
document.querySelectorAll<HTMLLIElement>(".s-modes li").forEach((li) => {
  li.addEventListener("mouseenter", () => press((li.dataset.keys ?? "").split(" ")));
  li.addEventListener("mouseleave", () => press([]));
});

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
  language.value = ["en", "ru"].includes(s.language) ? s.language : "auto";
  qualityField.hidden = format.value !== "jpg";
  syncFormat();
  syncRedact();
  syncLanguage();
}

void applyLanguage().then(load);
