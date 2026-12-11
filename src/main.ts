import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { listen } from "@tauri-apps/api/event";
import { Editor, type EditorAction } from "./editor";
import { DEFAULT_KEYS, type CaptureMode, type DesktopGeometry, type RedactStyle, type Settings, type ToolId } from "./types";
import { buildToolbar, type ToolbarHandle } from "./toolbar";
import { loadLanguage, t } from "./i18n";

const COLORS = ["#ff3b30", "#ff9f0a", "#ffe14d", "#32d74b", "#4da3ff", "#bf5af2", "#ffffff", "#101418"];

let editor: Editor | null = null;
let toolbar: ToolbarHandle | null = null;
let openedAt = 0;
// Bumped on every capture start and close, so async work from an older capture
// (a slow frame load, the post-show size checks) knows it is stale.
let captureSeq = 0;

function closeOverlay(): Promise<unknown> {
  captureSeq++;
  return invoke("cancel_capture");
}

const statusEl = document.getElementById("status") as HTMLDivElement;
const canvas = document.getElementById("stage") as HTMLCanvasElement;

/** Off in settings = no prompts or notices; errors still show. */
let hintsOn = true;

function setStatus(message: string, kind: "info" | "error" = "info"): void {
  if (!hintsOn && kind !== "error") {
    statusEl.classList.remove("visible");
    return;
  }
  statusEl.textContent = message;
  statusEl.dataset.kind = kind;
  statusEl.classList.add("visible");
  window.clearTimeout((setStatus as any)._t);
  (setStatus as any)._t = window.setTimeout(() => {
    statusEl.classList.remove("visible");
  }, kind === "error" ? 4000 : 2200);
}

/** Canvas -> bare base64 PNG (the data-URL prefix is stripped in Rust anyway). */
function canvasToBase64(c: HTMLCanvasElement): string {
  return c.toDataURL("image/png").split(",")[1] ?? "";
}

async function handleAction(action: EditorAction, result: HTMLCanvasElement | null): Promise<void> {
  if (action === "cancel") {
    await closeOverlay();
    return;
  }
  if (!result) return;

  const image = canvasToBase64(result);

  if (action === "ocr") {
    setStatus(t("Reading text…"));
    try {
      const text = await invoke<string>("ocr_region", { image });
      await invoke("copy_text", { text });
      setStatus(t("Text copied ({n} chars)", { n: text.length }));
      window.setTimeout(() => void closeOverlay(), 900);
    } catch (e) {
      setStatus(t("Could not read text: {e}", { e: String(e) }), "error");
    }
    return;
  }

  try {
    const res = await invoke<{ saved_path: string | null; copied: boolean; message: string }>(
      "finish_capture",
      { args: { image, action } },
    );
    captureSeq++;
    setStatus(res.message);
  } catch (e) {
    setStatus(t("Failed: {e}", { e: String(e) }), "error");
  }
}

function bindHotkeys(): void {
  window.addEventListener("keydown", (e) => {
    if (!editor) return;
    const mod = e.ctrlKey || e.metaKey;

    if (e.key === "Escape") {
      e.preventDefault();
      editor.run("cancel");
      return;
    }
    // Match on the physical key (e.code), not the character: with a Russian or
    // any other non-Latin layout active, e.key for Ctrl+Z is "я" and none of
    // these would ever fire.
    if (mod && e.code === "KeyZ") {
      e.preventDefault();
      if (e.shiftKey) editor.redo();
      else editor.undo();
      toolbar?.sync();
      return;
    }
    if (mod && e.code === "KeyY") {
      e.preventDefault();
      editor.redo();
      toolbar?.sync();
      return;
    }
    if (mod && e.code === "KeyS") {
      e.preventDefault();
      editor.run(e.shiftKey ? "save_as" : "save");
      return;
    }
    if (mod && e.code === "KeyC") {
      e.preventDefault();
      editor.run(e.shiftKey ? "ocr" : "copy");
      return;
    }
    if (e.key === "Enter") {
      e.preventDefault();
      editor.run("copy");
      return;
    }

    // Single-key tool switches, only when no modifier is held.
    if (mod || e.altKey) return;
    const byCode: Record<string, ToolId> = {
      KeyV: "select",
      KeyB: "redact",
      KeyR: "rect",
      KeyE: "ellipse",
      KeyA: "arrow",
      KeyL: "line",
      KeyP: "pen",
      KeyH: "highlight",
      KeyT: "text",
      KeyN: "counter",
    };
    const tool = byCode[e.code];
    if (tool) {
      e.preventDefault();
      editor.tool = tool;
      toolbar?.sync();
    }
  });
}

const FALLBACK_SETTINGS: Settings = {
  hotkey: "",
  save_dir: "",
  format: "png",
  jpeg_quality: 92,
  copy_on_save: true,
  quick_save: true,
  redact_style: "blur" as RedactStyle,
  redact_padding: 2,
  show_magnifier: true,
  autostart: true,
  run_as_admin: false,
  draw_outside: false,
  hints: true,
  compact_toolbar: false,
  language: "auto",
  schema: 1,
  keys: { ...DEFAULT_KEYS },
};

interface LoadedFrame {
  bytes: ArrayBuffer;
  path: "protocol" | "ipc";
  ms: number;
}

/**
 * Load the frozen frame. Prefer the custom protocol (native, fast); if it does
 * not answer within a short budget, fall back to the invoke IPC command so a
 * capture never silently fails — it just loads slower.
 */
async function loadFrame(): Promise<LoadedFrame> {
  const t0 = performance.now();
  const url =
    (navigator.userAgent.includes("Windows") ? "http://frame.localhost" : "frame://localhost") +
    "/f?t=" +
    Date.now();
  try {
    const ctrl = new AbortController();
    const timer = window.setTimeout(() => ctrl.abort(), 600);
    try {
      const resp = await fetch(url, { signal: ctrl.signal });
      const bytes = await resp.arrayBuffer();
      if (bytes.byteLength === 0) throw new Error("empty frame from protocol");
      return { bytes, path: "protocol", ms: Math.round(performance.now() - t0) };
    } finally {
      window.clearTimeout(timer);
    }
  } catch {
    const bytes = await invoke<ArrayBuffer>("frame_pixels");
    return { bytes, path: "ipc", ms: Math.round(performance.now() - t0) };
  }
}

function viewportPx(): { w: number; h: number } {
  return {
    w: Math.round(window.innerWidth * window.devicePixelRatio),
    h: Math.round(window.innerHeight * window.devicePixelRatio),
  };
}

/** The canvas is stretched over the viewport, so anything else squeezes the shot. */
function fitsFrame(g: DesktopGeometry): boolean {
  const v = viewportPx();
  return Math.abs(v.w - g.pixel_width) <= 2 && Math.abs(v.h - g.pixel_height) <= 2;
}

function report(stage: string, g: DesktopGeometry, frame: LoadedFrame, refits: number): void {
  const v = viewportPx();
  void invoke("overlay_report", {
    report: {
      stage,
      viewport_w: v.w,
      viewport_h: v.h,
      dpr: window.devicePixelRatio,
      frame_w: g.pixel_width,
      frame_h: g.pixel_height,
      load_ms: frame.ms,
      path: frame.path,
      refits,
    },
  }).catch(() => {});
}

const MAX_REFITS = 3;

/**
 * Re-check the size a few times once the overlay is visible: a resize that
 * WebView2 missed while hidden usually lands right after the window is shown.
 */
function watchFit(seq: number, g: DesktopGeometry, frame: LoadedFrame, refits: number): void {
  const at = [60, 200, 500];
  let i = 0;
  const check = async () => {
    if (seq !== captureSeq) return;
    if (!fitsFrame(g) && refits < MAX_REFITS) {
      refits++;
      await invoke("refit_overlay").catch(() => {});
      if (seq !== captureSeq) return;
      editor?.requestRender();
    }
    i++;
    if (i < at.length) window.setTimeout(check, at[i] - at[i - 1]);
    else report("post-show", g, frame, refits);
  };
  window.setTimeout(check, at[0]);
}

/**
 * Run one capture: pull the staged frame, (re)build the editor and toolbar,
 * paint, then reveal the window. The overlay window itself is created once at
 * startup and reused, so this path never pays the WebView2 cold-start cost.
 */
const PROMPTS: Record<CaptureMode, string> = {
  edit: "Drag to select a region · Esc to cancel",
  quick: "Drag to copy a region · Esc to cancel",
  text: "Drag over text to copy it · Esc to cancel",
};

async function startCapture(mode: CaptureMode = "edit"): Promise<void> {
  const seq = ++captureSeq;

  // Tear down the previous capture's editor/toolbar so we never stack rAF loops
  // or leak the old frame bitmap.
  toolbar?.destroy();
  toolbar = null;
  editor?.destroy();
  editor = null;

  // Fire all three in parallel — settings, geometry and the frame bytes are
  // independent, so there is no reason to wait for them one after another.
  const [settings, geometry, frame] = await Promise.all([
    invoke<Settings>("get_settings").catch(() => FALLBACK_SETTINGS),
    invoke<DesktopGeometry>("frame_info"),
    loadFrame(),
    loadLanguage(),
  ]);
  // A newer PrintScreen arrived while this one was loading; let it win, or two
  // editors would end up bound to the same canvas.
  if (seq !== captureSeq) return;

  const pixels = new Uint8ClampedArray(frame.bytes);
  const expected = geometry.pixel_width * geometry.pixel_height * 4;
  if (pixels.byteLength < expected) {
    setStatus(t("Capture failed — frame is incomplete"), "error");
    await closeOverlay();
    return;
  }

  // Still hidden here, and Chromium throttles timers on hidden pages (down to
  // once a minute after a long idle), so only awaited invokes in this part.
  let refits = 0;
  if (!fitsFrame(geometry)) {
    refits++;
    await invoke("refit_overlay").catch(() => {});
    if (seq !== captureSeq) return;
  }
  report("pre-show", geometry, frame, refits);

  const imageData = new ImageData(pixels, geometry.pixel_width, geometry.pixel_height);
  const bitmap = await createImageBitmap(imageData);
  if (seq !== captureSeq) {
    bitmap.close();
    return;
  }

  hintsOn = settings.hints !== false;
  editor = new Editor(canvas, bitmap, geometry, settings, {
    onAction: (action, result) => void handleAction(action, result),
    onStatus: setStatus,
    // Drawing on the canvas never goes through the toolbar, so without this
    // the undo/redo buttons kept the state from the last toolbar click.
    onChange: () => toolbar?.sync(),
  });
  editor.mode = mode;

  // The one-shot modes finish on mouse-up, so a toolbar would only flash.
  if (mode === "edit") {
    toolbar = buildToolbar(
      document.getElementById("toolbar") as HTMLDivElement,
      editor,
      COLORS,
      () => editor?.requestRender(),
      settings.compact_toolbar === true,
    );
  }

  // Paint the frozen frame + dim into the canvas now, then reveal the window so
  // it appears fully rendered instead of flashing an empty overlay.
  editor.renderNow();
  void invoke("overlay_ready");
  openedAt = performance.now();
  setStatus(t(PROMPTS[mode]));
  watchFit(seq, geometry, frame, refits);
}

// ---- one-time page setup (the overlay window is long-lived and reused) -------

bindHotkeys();

// A screenshot overlay has no business showing the OS "save image / print"
// context menu, so suppress right-click everywhere on it.
window.addEventListener("contextmenu", (e) => e.preventDefault());

// A late resize (see watchFit) must not leave a stale picture behind.
window.addEventListener("resize", () => {
  editor?.requestRender();
  toolbar?.sync();
});

const appWindow = getCurrentWindow();
// If something steals the foreground the frozen screenshot underneath is stale,
// so close rather than show a lie. The grace period avoids a false close from
// the focus flicker right after the overlay appears.
void appWindow.onFocusChanged(({ payload: focused }) => {
  if (focused || !editor) return;
  if (performance.now() - openedAt < 1500) return;
  if (editor.hasSelection) return;
  void closeOverlay();
});

// Each PrintScreen stages a new frame in the backend and fires this event.
void listen<string>("voidshot:capture", (e) => {
  const mode: CaptureMode = e.payload === "quick" || e.payload === "text" ? e.payload : "edit";
  void startCapture(mode).catch((e) => {
    setStatus(t("Startup failed: {e}", { e: String(e) }), "error");
    window.setTimeout(() => void closeOverlay(), 2500);
  });
});

// Fallback: if a frame is already staged when this page loads (e.g. the window
// was created on-demand rather than preheated), start immediately.
void invoke<DesktopGeometry>("frame_info")
  .then(() => startCapture())
  .catch(() => {
    /* no frame yet — wait for the voidshot:capture event */
  });
