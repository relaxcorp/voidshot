mod capture;
mod diag;
mod elevation;
mod hook;
mod imageio;
mod keys;
mod ocr;
mod settings;
mod textmerge;

use anyhow::{anyhow, Context, Result};
use base64::Engine;
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use settings::Settings;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, PhysicalSize, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

const OVERLAY_LABEL: &str = "overlay";
const TRAY_ID: &str = "voidshot-tray";

/// Pick the English or Russian text for anything the backend shows itself.
fn tr(app: &AppHandle, en: &str, ru: &str) -> String {
    if settings::russian(&app.state::<AppState>().settings()) {
        ru.into()
    } else {
        en.into()
    }
}

/// Live capture frame plus everything the pin windows are holding.
#[derive(Default)]
struct AppState {
    frame: Mutex<Option<capture::Frame>>,
    pins: Mutex<HashMap<String, Vec<u8>>>,
    pin_counter: AtomicU32,
    settings: Mutex<Settings>,
    /// Held for the whole grab, so a held or double-pressed key cannot start a
    /// second capture while the first is still running.
    capture_lock: Mutex<()>,
    capture_seq: AtomicU32,
    journal: diag::Journal,
}

impl AppState {
    /// A poisoned lock here just means some other command panicked; the data
    /// itself is still usable and losing the overlay would be worse.
    fn frame(&self) -> std::sync::MutexGuard<'_, Option<capture::Frame>> {
        self.frame.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn pins(&self) -> std::sync::MutexGuard<'_, HashMap<String, Vec<u8>>> {
        self.pins.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn settings(&self) -> std::sync::MutexGuard<'_, Settings> {
        self.settings.lock().unwrap_or_else(|e| e.into_inner())
    }
}

// ---------------------------------------------------------------------------
// capture flow
// ---------------------------------------------------------------------------

/// Virtual-desktop rect in the coordinate space Tauri uses to place windows.
///
/// We take geometry from Tauri (not from the capture backend) so the overlay
/// window lands exactly where we think it does, then conform the captured
/// bitmap to it. That keeps the editor canvas 1:1 with the screen even when the
/// two backends disagree about DPI.
fn tauri_virtual_rect(app: &AppHandle) -> Result<(i32, i32, u32, u32)> {
    let monitors = app.available_monitors().context("list monitors")?;
    if monitors.is_empty() {
        return Err(anyhow!("no monitors reported"));
    }
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;
    for m in &monitors {
        let p = m.position();
        let s = m.size();
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_x = max_x.max(p.x + s.width as i32);
        max_y = max_y.max(p.y + s.height as i32);
    }
    Ok((
        min_x,
        min_y,
        (max_x - min_x).max(1) as u32,
        (max_y - min_y).max(1) as u32,
    ))
}

/// End-to-end tests (tests/e2e) drive the pages over CDP. All webviews share
/// one browser process, so every window gets the same arguments; the defaults
/// are the ones Tauri would pass on its own.
trait TestPort {
    fn test_port(self) -> Self;
}

impl<R: tauri::Runtime, M: Manager<R>> TestPort for WebviewWindowBuilder<'_, R, M> {
    fn test_port(self) -> Self {
        match std::env::var("VOIDSHOT_CDP_PORT") {
            Ok(port) if port.parse::<u16>().is_ok() => self.additional_browser_args(&format!(
                "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
                 --remote-debugging-port={port}"
            )),
            _ => self,
        }
    }
}

/// Build the overlay window (hidden). Created once at startup and reused for
/// every capture, so the hotkey never pays the WebView2 cold-start cost — that
/// was the bulk of the old press-to-overlay delay.
fn build_overlay_window(app: &AppHandle) -> Result<WebviewWindow> {
    WebviewWindowBuilder::new(app, OVERLAY_LABEL, WebviewUrl::App("index.html".into()))
        .title("Voidshot")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .visible(false)
        .focused(false)
        .test_port()
        .build()
        .context("build overlay window")
}

/// Grab the screen and hand the frozen frame to the reused overlay editor.
/// `mode` is passed through to the overlay page: "edit" opens the editor,
/// "quick" copies the region as soon as it is selected, "text" copies the text
/// in it.
fn begin_capture(app: &AppHandle, source: &str, mode: &'static str) -> Result<()> {
    let state = app.state::<AppState>();
    let journal = &state.journal;
    let Ok(_busy) = state.capture_lock.try_lock() else {
        journal.push(format!(
            "capture via {source} ignored, one is already running"
        ));
        return Ok(());
    };
    let seq = state.capture_seq.fetch_add(1, Ordering::Relaxed) + 1;
    journal.push(format!("#{seq} {mode} capture via {source}"));

    // The overlay is reused between captures. Make sure it is hidden before we
    // grab, or we would screenshot our own UI.
    if let Some(w) = app.get_webview_window(OVERLAY_LABEL) {
        if w.is_visible().unwrap_or(false) {
            let _ = w.hide();
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
    }

    let (vx, vy, vw, vh) = tauri_virtual_rect(app)?;
    let tauri_monitors = app.available_monitors().unwrap_or_default();
    for m in &tauri_monitors {
        let (p, sz) = (m.position(), m.size());
        journal.push(format!(
            "#{seq} monitor at {},{} {}x{} scale {}",
            p.x,
            p.y,
            sz.width,
            sz.height,
            m.scale_factor()
        ));
    }
    let monitors: Vec<capture::MonitorRect> = tauri_monitors
        .iter()
        .map(|m| {
            let p = m.position();
            let s = m.size();
            capture::MonitorRect {
                x: p.x - vx,
                y: p.y - vy,
                w: s.width,
                h: s.height,
            }
        })
        .collect();

    let started = std::time::Instant::now();
    let mut frame = capture::capture_desktop()?;
    let grab_ms = started.elapsed().as_millis();
    for note in &frame.notes {
        journal.push(format!("#{seq} grabbed {note}"));
    }
    let stitched = (frame.pixels.width(), frame.pixels.height());

    // Conform the bitmap to the window rect so screen pixels and canvas pixels
    // map 1:1 with no offset.
    if frame.pixels.width() != vw || frame.pixels.height() != vh {
        // Triangle, not Lanczos3: on a multi-monitor desktop the frame is huge
        // and Lanczos is several times slower for a difference nobody sees on a
        // screenshot. Speed here is the gap between pressing the key and the
        // overlay appearing.
        frame.pixels =
            image::imageops::resize(&frame.pixels, vw, vh, image::imageops::FilterType::Triangle);
        frame.geometry.pixel_width = vw;
        frame.geometry.pixel_height = vh;
    }
    journal.push(format!(
        "#{seq} stitched {}x{}, desktop {vx},{vy} {vw}x{vh}{}, grab {grab_ms} ms",
        stitched.0,
        stitched.1,
        if stitched != (vw, vh) {
            ", resized"
        } else {
            ""
        }
    ));
    frame.geometry.x = vx;
    frame.geometry.y = vy;
    frame.geometry.monitors = monitors;

    *state.frame() = Some(frame);

    // Reuse the preheated window; build one only if it is somehow gone.
    let window = match app.get_webview_window(OVERLAY_LABEL) {
        Some(w) => w,
        None => build_overlay_window(app)?,
    };
    window
        .set_position(PhysicalPosition::new(vx, vy))
        .context("position overlay")?;
    window
        .set_size(PhysicalSize::new(vw, vh))
        .context("size overlay")?;
    fit_overlay(
        &window,
        (vx, vy, vw, vh),
        journal,
        &format!("#{seq}"),
        false,
    );

    // Tell the already-loaded frontend to load the new frame and repaint. When
    // it has painted it calls `overlay_ready`, which shows the window — so it
    // appears fully rendered, never as an empty flash.
    let _ = window.emit("voidshot:capture", mode);
    Ok(())
}

/// Make sure the overlay really covers the desktop, and log what it ended up
/// as. Windows may resize the hidden overlay on its own (displays waking up,
/// topology changes), and WebView2 does not always follow a resize made while
/// the window is hidden. A same-size SetWindowPos sends no WM_SIZE, so a real
/// resize is forced by going one pixel short and back.
fn fit_overlay(
    window: &WebviewWindow,
    (x, y, w, h): (i32, i32, u32, u32),
    journal: &diag::Journal,
    tag: &str,
    force: bool,
) -> (u32, u32) {
    let read = |win: &WebviewWindow| {
        win.inner_size()
            .map(|s| (s.width, s.height))
            .unwrap_or((0, 0))
    };
    let mut got = read(window);
    let pos = window
        .outer_position()
        .map(|p| (p.x, p.y))
        .unwrap_or((0, 0));
    journal.push(format!(
        "{tag} overlay at {},{} {}x{} scale {}{}",
        pos.0,
        pos.1,
        got.0,
        got.1,
        window.scale_factor().unwrap_or(0.0),
        if got != (w, h) || pos != (x, y) {
            " MISMATCH"
        } else {
            ""
        }
    ));

    for attempt in 1..=2 {
        if !(force && attempt == 1) && got == (w, h) && pos == (x, y) {
            break;
        }
        let _ = window.set_position(PhysicalPosition::new(x, y));
        let _ = window.set_size(PhysicalSize::new(w, h.saturating_sub(1).max(1)));
        let _ = window.set_size(PhysicalSize::new(w, h));
        got = read(window);
        journal.push(format!("{tag} refit {attempt}: {}x{}", got.0, got.1));
        if got == (w, h) {
            break;
        }
    }
    got
}

/// Capture the whole desktop with no overlay: straight to clipboard and the save
/// folder. Bound to Ctrl+PrintScreen for a one-key "grab everything" shot.
fn instant_capture(app: &AppHandle, source: &str) -> Result<()> {
    let state = app.state::<AppState>();
    let Ok(_busy) = state.capture_lock.try_lock() else {
        state.journal.push(format!(
            "full-screen via {source} ignored, a capture is running"
        ));
        return Ok(());
    };
    state.journal.push(format!("full-screen via {source}"));
    let frame = capture::capture_desktop()?;
    let img = frame.pixels;

    let settings = state.settings().clone();
    let _ = imageio::copy_image_to_clipboard(&img);

    let ext = if settings.format.eq_ignore_ascii_case("jpg")
        || settings.format.eq_ignore_ascii_case("jpeg")
    {
        "jpg"
    } else {
        "png"
    };
    let dir = settings::resolve_save_dir(app, &settings);
    let path = dir.join(imageio::default_filename(ext));
    let bytes = imageio::encode_for_path(&img, &path, settings.jpeg_quality)?;
    imageio::write_atomic(&path, &bytes)?;

    // Nothing listens for a toast while the overlay is hidden; the journal is
    // where a missing full-screen shot gets looked into.
    state.journal.push(format!("full-screen saved, {}x{}", img.width(), img.height()));
    Ok(())
}

/// Screen rect of the window the user is looking at, as drawn (without the
/// invisible resize borders Windows 10/11 counts as part of the window).
#[cfg(windows)]
fn foreground_rect() -> Option<(i32, i32, i32, i32)> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect};

    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return None;
        }
        let mut r = RECT::default();
        let dwm = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        );
        if dwm.is_err() {
            GetWindowRect(hwnd, &mut r).ok()?;
        }
        Some((r.left, r.top, r.right, r.bottom))
    }
}

#[cfg(not(windows))]
fn foreground_rect() -> Option<(i32, i32, i32, i32)> {
    None
}

/// Active window straight to the clipboard, no overlay (Alt+PrintScreen).
fn window_capture(app: &AppHandle, source: &str) -> Result<()> {
    let state = app.state::<AppState>();
    let Ok(_busy) = state.capture_lock.try_lock() else {
        state
            .journal
            .push(format!("window via {source} ignored, a capture is running"));
        return Ok(());
    };
    // Read the window before grabbing; the grab takes a moment.
    let (left, top, right, bottom) =
        foreground_rect().ok_or_else(|| anyhow!("no active window"))?;
    let (vx, vy, vw, vh) = tauri_virtual_rect(app)?;

    let mut img = capture::capture_desktop()?.pixels;
    if img.width() != vw || img.height() != vh {
        img = image::imageops::resize(&img, vw, vh, image::imageops::FilterType::Triangle);
    }

    // A maximised window hangs a few pixels off its monitor; keep it on canvas.
    let x0 = (left - vx).clamp(0, vw as i32);
    let y0 = (top - vy).clamp(0, vh as i32);
    let x1 = (right - vx).clamp(0, vw as i32);
    let y1 = (bottom - vy).clamp(0, vh as i32);
    if x1 - x0 < 1 || y1 - y0 < 1 {
        return Err(anyhow!("active window is off screen"));
    }
    let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
    let shot = image::imageops::crop_imm(&img, x0 as u32, y0 as u32, w, h).to_image();
    imageio::copy_image_to_clipboard(&shot)?;
    state
        .journal
        .push(format!("window via {source}: {w}x{h} at {left},{top}"));
    Ok(())
}

fn spawn_window(app: AppHandle, source: &'static str) {
    std::thread::spawn(move || {
        if let Err(e) = window_capture(&app, source) {
            eprintln!("[voidshot] window capture failed: {e:#}");
            app.state::<AppState>()
                .journal
                .push(format!("window capture failed: {e:#}"));
        }
    });
}

fn spawn_instant(app: AppHandle, source: &'static str) {
    std::thread::spawn(move || {
        if let Err(e) = instant_capture(&app, source) {
            eprintln!("[voidshot] instant capture failed: {e:#}");
            app.state::<AppState>()
                .journal
                .push(format!("full-screen failed: {e:#}"));
            let _ = app.emit("voidshot:error", format!("Capture failed: {e}"));
        }
    });
}

fn close_overlay(app: &AppHandle) {
    // Hide, not close: the window is reused across captures. Hiding keeps the
    // warm WebView2 alive for an instant next capture.
    if let Some(w) = app.get_webview_window(OVERLAY_LABEL) {
        let _ = w.hide();
    }
    let state = app.state::<AppState>();
    // Drop the captured pixels as soon as the overlay goes away -- no reason to
    // keep a picture of the user's screen sitting in memory.
    *state.frame() = None;
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

#[tauri::command]
fn frame_info(state: tauri::State<'_, AppState>) -> Result<capture::DesktopGeometry, String> {
    state
        .frame()
        .as_ref()
        .map(|f| f.geometry.clone())
        .ok_or_else(|| "no active capture".to_string())
}

/// Raw RGBA bytes over the binary IPC channel. Deliberately not base64/JSON:
/// a 4K frame is ~33 MB and the overlay has to appear instantly.
#[tauri::command]
fn frame_pixels(state: tauri::State<'_, AppState>) -> tauri::ipc::Response {
    let bytes = state
        .frame()
        .as_ref()
        .map(|f| f.pixels.as_raw().clone())
        .unwrap_or_default();
    tauri::ipc::Response::new(bytes)
}

fn decode_b64_png(data: &str) -> Result<RgbaImage> {
    // Accept both a bare base64 payload and a full `data:image/png;base64,...` URL.
    let payload = data.split(",").last().unwrap_or(data);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload.trim())
        .context("decode base64 image")?;
    imageio::decode_to_pixels(&bytes)
}

#[derive(Serialize)]
struct FinishResult {
    saved_path: Option<String>,
    copied: bool,
    message: String,
}

#[derive(Deserialize)]
struct FinishArgs {
    /// base64 PNG of the flattened editor canvas
    image: String,
    /// "copy" | "save" | "save_as" | "pin"
    action: String,
}

#[tauri::command]
async fn finish_capture(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    args: FinishArgs,
) -> Result<FinishResult, String> {
    let img = decode_b64_png(&args.image).map_err(|e| e.to_string())?;
    let settings = state.settings().clone();

    match args.action.as_str() {
        "copy" => {
            imageio::copy_image_to_clipboard(&img).map_err(|e| e.to_string())?;
            close_overlay(&app);
            Ok(FinishResult {
                saved_path: None,
                copied: true,
                message: tr(&app, "Copied to clipboard", "Скопировано в буфер"),
            })
        }
        "pin" => {
            let png = imageio::encode_png(&img).map_err(|e| e.to_string())?;
            spawn_pin(&app, &state, png, img.width(), img.height()).map_err(|e| e.to_string())?;
            close_overlay(&app);
            Ok(FinishResult {
                saved_path: None,
                copied: false,
                message: tr(&app, "Pinned", "Закреплено"),
            })
        }
        "save" | "save_as" => {
            // Close the overlay FIRST. It is always-on-top, so a native save
            // dialog opened while it is up appears behind it and looks like
            // nothing happened. The flattened image is already in `args.image`,
            // so dropping the overlay here loses nothing.
            close_overlay(&app);

            let ext = if settings.format.eq_ignore_ascii_case("jpg")
                || settings.format.eq_ignore_ascii_case("jpeg")
            {
                "jpg"
            } else {
                "png"
            };
            let dir = settings::resolve_save_dir(&app, &settings);
            let name = imageio::default_filename(ext);

            let path = if args.action == "save" && settings.quick_save {
                dir.join(name)
            } else {
                use tauri_plugin_dialog::DialogExt;
                let picked = app
                    .dialog()
                    .file()
                    .set_file_name(&name)
                    .set_directory(&dir)
                    .add_filter(tr(&app, "PNG image", "Изображение PNG"), &["png"])
                    .add_filter(tr(&app, "JPEG image", "Изображение JPEG"), &["jpg", "jpeg"])
                    .blocking_save_file();
                match picked.and_then(|p| p.into_path().ok()) {
                    Some(p) => p,
                    None => {
                        return Ok(FinishResult {
                            saved_path: None,
                            copied: false,
                            message: tr(&app, "Save cancelled", "Сохранение отменено"),
                        })
                    }
                }
            };

            let bytes = imageio::encode_for_path(&img, &path, settings.jpeg_quality)
                .map_err(|e| e.to_string())?;
            imageio::write_atomic(&path, &bytes).map_err(|e| e.to_string())?;

            let copied = if settings.copy_on_save {
                imageio::copy_image_to_clipboard(&img).is_ok()
            } else {
                false
            };

            Ok(FinishResult {
                saved_path: Some(path.to_string_lossy().to_string()),
                copied,
                message: format!(
                    "{} {}",
                    tr(&app, "Saved to", "Сохранено в"),
                    path.display()
                ),
            })
        }
        other => Err(format!("unknown action: {other}")),
    }
}

#[tauri::command]
fn cancel_capture(app: AppHandle) {
    close_overlay(&app);
}

/// The overlay is built hidden; the frontend calls this once it has painted the
/// first frame, so the window only appears fully rendered (frozen screen + dim).
#[tauri::command]
fn overlay_ready(app: AppHandle) {
    if let Some(w) = app.get_webview_window(OVERLAY_LABEL) {
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// The overlay page measured itself; one journal line per check.
#[derive(Deserialize)]
struct OverlayReport {
    stage: String,
    viewport_w: u32,
    viewport_h: u32,
    dpr: f64,
    frame_w: u32,
    frame_h: u32,
    load_ms: u32,
    path: String,
    refits: u32,
}

#[tauri::command]
fn overlay_report(state: tauri::State<'_, AppState>, report: OverlayReport) {
    let off = report.viewport_w.abs_diff(report.frame_w) > 2
        || report.viewport_h.abs_diff(report.frame_h) > 2;
    state.journal.push(format!(
        "page {}: viewport {}x{} dpr {} frame {}x{} via {} in {} ms, refits {}{}",
        report.stage,
        report.viewport_w,
        report.viewport_h,
        report.dpr,
        report.frame_w,
        report.frame_h,
        report.path,
        report.load_ms,
        report.refits,
        if off { " MISMATCH" } else { "" }
    ));
}

/// Called by the overlay page when its viewport does not match the frame.
#[tauri::command]
fn refit_overlay(app: AppHandle, state: tauri::State<'_, AppState>) -> Result<(u32, u32), String> {
    let rect = state
        .frame()
        .as_ref()
        .map(|f| {
            (
                f.geometry.x,
                f.geometry.y,
                f.geometry.pixel_width,
                f.geometry.pixel_height,
            )
        })
        .ok_or_else(|| "no active capture".to_string())?;
    let window = app
        .get_webview_window(OVERLAY_LABEL)
        .ok_or_else(|| "overlay window is gone".to_string())?;
    Ok(fit_overlay(&window, rect, &state.journal, "page", true))
}

#[tauri::command]
fn copy_diagnostics(app: AppHandle) -> Result<String, String> {
    let state = app.state::<AppState>();
    let mut settings = state.settings().clone();
    // The folder path usually contains the Windows user name.
    settings.save_dir = if settings.save_dir.trim().is_empty() {
        "<default>".into()
    } else {
        "<set>".into()
    };

    let mut text = format!("Voidshot {}\n", env!("CARGO_PKG_VERSION"));
    for m in app.available_monitors().unwrap_or_default() {
        let (p, s) = (m.position(), m.size());
        text += &format!(
            "monitor at {},{} {}x{} scale {}\n",
            p.x,
            p.y,
            s.width,
            s.height,
            m.scale_factor()
        );
    }
    text += &format!(
        "settings {}\n{}\n\n",
        serde_json::to_string(&settings).unwrap_or_default(),
        hook::stats()
    );
    text += &state.journal.dump();

    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    cb.set_text(text.clone()).map_err(|e| e.to_string())?;
    Ok(text)
}

#[tauri::command]
async fn ocr_region(app: AppHandle, image: String) -> Result<String, String> {
    let img = decode_b64_png(&image).map_err(|e| e.to_string())?;
    let text = ocr::recognize(&img).map_err(|e| e.to_string())?;
    if text.trim().is_empty() {
        return Err(tr(&app, "no text found", "текст не найден"));
    }
    Ok(text)
}

#[tauri::command]
fn copy_text(text: String) -> Result<(), String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    cb.set_text(text).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// pin windows
// ---------------------------------------------------------------------------

fn spawn_pin(
    app: &AppHandle,
    state: &tauri::State<'_, AppState>,
    png: Vec<u8>,
    width: u32,
    height: u32,
) -> Result<()> {
    let n = state.pin_counter.fetch_add(1, Ordering::Relaxed);
    let label = format!("pin-{n}");

    state.pins().insert(label.clone(), png);

    // Size in logical units so the pin shows at the same apparent size as the
    // region the user selected, whatever the monitor scale is.
    let scale = app
        .get_webview_window(OVERLAY_LABEL)
        .and_then(|w| w.scale_factor().ok())
        .unwrap_or(1.0);
    let logical_w = (width as f64 / scale).max(60.0);
    let logical_h = (height as f64 / scale).max(40.0);

    let window = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("pin.html".into()))
        .title("Voidshot pin")
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(true)
        .inner_size(logical_w, logical_h)
        .visible(true)
        .test_port()
        .build()
        .context("build pin window")?;

    let _ = window.set_min_size(Some(LogicalSize::new(60.0, 40.0)));
    Ok(())
}

#[tauri::command]
fn pin_bytes(window: WebviewWindow, state: tauri::State<'_, AppState>) -> tauri::ipc::Response {
    let bytes = state
        .pins()
        .get(window.label())
        .cloned()
        .unwrap_or_default();
    tauri::ipc::Response::new(bytes)
}

#[tauri::command]
fn close_pin(window: WebviewWindow, state: tauri::State<'_, AppState>) {
    state.pins().remove(window.label());
    let _ = window.close();
}

#[tauri::command]
fn copy_pin(window: WebviewWindow, state: tauri::State<'_, AppState>) -> Result<(), String> {
    let bytes = state
        .pins()
        .get(window.label())
        .cloned()
        .ok_or_else(|| "pin not found".to_string())?;
    let img = imageio::decode_to_pixels(&bytes).map_err(|e| e.to_string())?;
    imageio::copy_image_to_clipboard(&img).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// settings commands
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_settings(state: tauri::State<'_, AppState>) -> Settings {
    state.settings().clone()
}

/// "en" or "ru", with "auto" already resolved against Windows.
#[tauri::command]
fn ui_language(state: tauri::State<'_, AppState>) -> &'static str {
    if settings::russian(&state.settings()) {
        "ru"
    } else {
        "en"
    }
}

#[tauri::command]
fn set_settings(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    new: Settings,
) -> Result<(), String> {
    let chords = new
        .keys
        .chords()
        .map_err(|e| e.message(settings::russian(&new)))?;

    // Windows: the keyboard hook owns every capture shortcut. Elsewhere the
    // single global hotkey is all there is.
    let old_hotkey = state.settings().hotkey.clone();
    if !cfg!(windows) && new.hotkey != old_hotkey {
        rebind_hotkey(&app, &old_hotkey, &new.hotkey).map_err(|e| e.to_string())?;
    }

    let wants_elevation =
        new.run_as_admin && !state.settings().run_as_admin && !elevation::is_elevated();
    if wants_elevation {
        // Ask Windows first: if the user says no there is nothing to restart
        // into, so the option must not stay on and prompt again next start.
        if !elevation::relaunch_elevated() {
            return Err(tr(
                &app,
                "Administrator rights were not granted",
                "Права администратора не выданы",
            ));
        }
    }

    #[cfg(windows)]
    {
        let old_auto = state.settings().autostart;
        if new.autostart != old_auto {
            if new.autostart {
                if let Ok(exe) = std::env::current_exe() {
                    hook::set_autostart(&exe.to_string_lossy());
                }
            } else {
                hook::clear_autostart();
            }
        }
    }

    let language_changed = state.settings().language != new.language;
    hook::set_bindings(chords);
    *state.settings() = new.clone();
    settings::save(&app, &new).map_err(|e| e.to_string())?;

    if language_changed {
        if let (Some(tray), Ok(menu)) = (app.tray_by_id(TRAY_ID), tray_menu(&app)) {
            let _ = tray.set_menu(Some(menu));
        }
    }

    if wants_elevation {
        // The elevated copy is already starting; give the settings page a
        // moment to show "Saved", then make room for it.
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(400));
            std::process::exit(0);
        });
    }
    Ok(())
}

/// Settings window: wait for the next key combination and return it as text.
/// `None` means the user pressed Esc or walked away.
#[tauri::command]
async fn record_keys(app: AppHandle) -> Result<Option<String>, String> {
    if !cfg!(windows) {
        return Err(tr(
            &app,
            "Capture modes are Windows-only",
            "Режимы захвата есть только в Windows",
        ));
    }
    let chord =
        tauri::async_runtime::spawn_blocking(|| hook::record(std::time::Duration::from_secs(15)))
            .await
            .map_err(|e| e.to_string())?;
    let journal = &app.state::<AppState>().journal;
    let chord = match chord {
        None => {
            journal.push(format!(
                "shortcut: nothing pressed in 15 s; {}",
                hook::stats()
            ));
            return Ok(None);
        }
        Some(None) => {
            journal.push("shortcut: Esc");
            return Ok(None);
        }
        Some(Some(c)) => c,
    };
    journal.push(format!("shortcut: got {chord}"));
    let bare = !(chord.ctrl || chord.shift || chord.alt || chord.win);
    if bare && chord.vk == 0x08 {
        return Ok(Some(String::new())); // Backspace: mode off
    }
    let russian = settings::russian(&app.state::<AppState>().settings());
    chord.check().map_err(|e| e.message(russian))?;
    Ok(Some(chord.to_string()))
}

fn rebind_hotkey(app: &AppHandle, old: &str, new: &str) -> Result<()> {
    let gs = app.global_shortcut();
    if let Ok(sc) = old.parse::<Shortcut>() {
        let _ = gs.unregister(sc);
    }
    let sc = new
        .parse::<Shortcut>()
        .map_err(|e| anyhow!("invalid hotkey {new}: {e}"))?;
    gs.register(sc)
        .map_err(|e| anyhow!("register hotkey {new}: {e}"))?;
    Ok(())
}

/// Register the user's hotkey, falling back through alternatives if it is taken.
///
/// This matters more than it looks on Windows 11: "Use the Print screen key to
/// open Snipping Tool" is ON by default, which means the OS swallows
/// PrintScreen before we ever see it. Silently failing would leave the app
/// looking dead, so walk a chain and report which one stuck.
#[cfg_attr(windows, allow(dead_code))]
fn register_hotkey_with_fallbacks(app: &AppHandle, preferred: &str) -> Option<String> {
    let fallbacks = [
        preferred,
        settings::default_hotkey(),
        "CmdOrControl+Shift+S",
        "CmdOrControl+Shift+X",
        "CmdOrControl+Alt+S",
    ];

    let mut tried = Vec::new();
    for candidate in fallbacks {
        if candidate.is_empty() || tried.contains(&candidate) {
            continue;
        }
        tried.push(candidate);
        match rebind_hotkey(app, "", candidate) {
            Ok(()) => return Some(candidate.to_string()),
            Err(e) => eprintln!("[voidshot] hotkey {candidate} unavailable: {e}"),
        }
    }
    None
}

/// Async on purpose: a synchronous command that builds a window deadlocks on
/// Windows (the handler holds the event loop the new webview needs).
#[tauri::command]
async fn open_settings(app: AppHandle) -> Result<(), String> {
    show_settings(&app)
}

fn show_settings(app: &AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("settings") {
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }
    WebviewWindowBuilder::new(app, "settings", WebviewUrl::App("settings.html".into()))
        .title(tr(app, "Voidshot — Settings", "Voidshot — Настройки"))
        .inner_size(560.0, 960.0)
        .min_inner_size(520.0, 560.0)
        .resizable(true)
        .test_port()
        .build()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn reveal_path(app: AppHandle, path: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .reveal_item_in_dir(&path)
        .map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// tray + app setup
// ---------------------------------------------------------------------------

fn tray_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let item = |id: &str, en: &str, ru: &str| {
        MenuItem::with_id(app, id, tr(app, en, ru), true, None::<&str>)
    };
    let capture_item = item("capture", "New capture", "Новый скрин")?;
    let settings_item = item("settings", "Settings", "Настройки")?;
    let diag_item = item("diagnostics", "Copy diagnostics", "Скопировать диагностику")?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_item = item("quit", "Quit", "Выход")?;
    Menu::with_items(
        app,
        &[&capture_item, &settings_item, &diag_item, &sep, &quit_item],
    )
}

fn build_tray(app: &AppHandle) -> Result<()> {
    let menu = tray_menu(app)?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Voidshot")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "capture" => spawn_capture(app.clone(), "menu", "edit"),
            "settings" => {
                let _ = show_settings(app);
            }
            "diagnostics" => {
                if let Err(e) = copy_diagnostics(app.clone()) {
                    eprintln!("[voidshot] copy diagnostics failed: {e}");
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                spawn_capture(tray.app_handle().clone(), "tray", "edit");
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    Ok(())
}

/// Capture involves blocking screen grabs, so keep it off the UI thread.
fn spawn_capture(app: AppHandle, source: &'static str, mode: &'static str) {
    std::thread::spawn(move || {
        if let Err(e) = begin_capture(&app, source, mode) {
            eprintln!("[voidshot] capture failed: {e:#}");
            app.state::<AppState>()
                .journal
                .push(format!("capture failed: {e:#}"));
            let _ = app.emit("voidshot:error", format!("Capture failed: {e}"));
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    // Fire on press only; the release event would double-trigger.
                    if event.state() == ShortcutState::Pressed {
                        spawn_capture(app.clone(), "hotkey", "edit");
                    }
                })
                .build(),
        )
        .manage(AppState::default())
        // Serve the frozen frame's raw RGBA over a custom protocol instead of the
        // invoke IPC. The IPC bridge copies a ~40 MB frame through a slow encoded
        // path (measured at ~5 s on a 3-monitor desktop); the protocol handler
        // streams the bytes natively in tens of milliseconds.
        .register_uri_scheme_protocol("frame", |ctx, _request| {
            let bytes = ctx
                .app_handle()
                .state::<AppState>()
                .frame()
                .as_ref()
                .map(|f| f.pixels.as_raw().clone())
                .unwrap_or_default();
            tauri::http::Response::builder()
                .header("Content-Type", "application/octet-stream")
                .header("Cache-Control", "no-store")
                // The app origin differs from this scheme's origin, so without
                // CORS the fetch is blocked and the frame never arrives.
                .header("Access-Control-Allow-Origin", "*")
                .body(bytes)
                .unwrap()
        })
        .invoke_handler(tauri::generate_handler![
            frame_info,
            frame_pixels,
            finish_capture,
            cancel_capture,
            overlay_ready,
            overlay_report,
            refit_overlay,
            copy_diagnostics,
            ocr_region,
            copy_text,
            pin_bytes,
            close_pin,
            copy_pin,
            get_settings,
            ui_language,
            set_settings,
            record_keys,
            open_settings,
            reveal_path,
        ])
        .setup(|app| {
            let handle = app.handle().clone();

            #[cfg_attr(windows, allow(unused_mut))]
            let mut loaded = settings::load(&handle);

            // Hand over to an elevated copy before registering any hotkey, so
            // the two instances never fight over PrintScreen. If the user
            // declines, carry on with normal rights.
            if loaded.run_as_admin
                && !elevation::was_relaunched()
                && !elevation::is_elevated()
                && elevation::relaunch_elevated()
            {
                std::process::exit(0);
            }

            #[cfg(not(windows))]
            match register_hotkey_with_fallbacks(&handle, &loaded.hotkey) {
                Some(active) if active != loaded.hotkey => {
                    // Persist what actually works, so the settings window shows
                    // the truth rather than a hotkey that never fires.
                    eprintln!(
                        "[voidshot] '{}' was unavailable, using '{active}' instead",
                        loaded.hotkey
                    );
                    loaded.hotkey = active;
                    let _ = settings::save(&handle, &loaded);
                }
                Some(_) => {}
                None => eprintln!(
                    "[voidshot] no hotkey could be registered; use the tray icon to capture"
                ),
            }

            *app.state::<AppState>().settings() = loaded;

            // Windows: own PrintScreen for real. RegisterHotKey (above) loses the
            // key to Snipping Tool on Win11, so a low-level keyboard hook grabs it
            // ahead of the OS. Also free the key in the registry and start with
            // Windows, so "PrintScreen opens Voidshot" holds across reboots.
            #[cfg(windows)]
            {
                hook::free_printscreen_key();
                // Keep the autostart entry in sync with the setting (and with the
                // current exe path) on every launch.
                if app.state::<AppState>().settings().autostart {
                    if let Ok(exe) = std::env::current_exe() {
                        hook::set_autostart(&exe.to_string_lossy());
                    }
                } else {
                    hook::clear_autostart();
                }
                // A hand-edited settings file with a broken shortcut must not
                // leave the app deaf: fall back to the stock keys.
                let state = app.state::<AppState>();
                let chords = {
                    let mut s = state.settings();
                    match s.keys.chords() {
                        Ok(c) => c,
                        Err(e) => {
                            eprintln!("[voidshot] {}, using default keys", e.message(false));
                            s.keys = keys::Keys::default();
                            s.keys.chords().unwrap_or_default()
                        }
                    }
                };
                hook::set_bindings(chords);
                let h = handle.clone();
                hook::install(Box::new(move |mode| {
                    let app = h.clone();
                    match mode {
                        keys::Mode::Edit => spawn_capture(app, "hook", "edit"),
                        keys::Mode::Quick => spawn_capture(app, "hook", "quick"),
                        keys::Mode::Text => spawn_capture(app, "hook", "text"),
                        keys::Mode::Instant => spawn_instant(app, "hook"),
                        keys::Mode::Window => spawn_window(app, "hook"),
                    }
                }));
            }

            build_tray(&handle)?;

            // Preheat the overlay window (hidden) so the very first capture is
            // as instant as every one after it.
            let _ = build_overlay_window(&handle);

            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the overlay must always release the captured frame.
            if matches!(event, tauri::WindowEvent::Destroyed) && window.label() == OVERLAY_LABEL {
                let state = window.app_handle().state::<AppState>();
                *state.frame() = None;
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building Voidshot")
        .run(|_app, event| {
            // Tray app: closing every window must not quit the process.
            if let tauri::RunEvent::ExitRequested { api, .. } = event {
                api.prevent_exit();
            }
        });
}
