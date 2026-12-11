//! User settings, persisted as JSON in the platform config directory.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    /// Global hotkey that opens the capture overlay.
    pub hotkey: String,
    /// Where "Save" writes to. Empty means the OS pictures directory.
    pub save_dir: String,
    /// "png" or "jpg".
    pub format: String,
    pub jpeg_quality: u8,
    /// Copy the result to the clipboard on save as well.
    pub copy_on_save: bool,
    /// Skip the file dialog and write straight to `save_dir`.
    pub quick_save: bool,
    /// Default redaction style: "blur", "mosaic" or "solid".
    pub redact_style: String,
    /// Grow every redaction rect by this many pixels, so the shape of the box
    /// does not leak the length of what was hidden.
    pub redact_padding: u32,
    pub show_magnifier: bool,
    /// Launch with Windows (writes an HKCU Run entry).
    #[serde(default = "default_true")]
    pub autostart: bool,
    /// Run elevated so PrintScreen also works over admin windows. Windows asks
    /// for permission on every start, hence off by default.
    #[serde(default)]
    pub run_as_admin: bool,
    /// Annotations may go outside the selection; only the selection is exported.
    pub draw_outside: bool,
    /// Prompts and notices at the bottom of the overlay.
    pub hints: bool,
    /// Toolbar starts collapsed to the finishing buttons.
    pub compact_toolbar: bool,
    /// "auto" (follow Windows), "en" or "ru".
    #[serde(default = "default_language")]
    pub language: String,
    /// Settings format revision. Files written before this field existed load
    /// as 0 and get migrated once in `load`.
    #[serde(default)]
    pub schema: u32,
    /// Shortcut for each capture mode (Windows keyboard hook).
    pub keys: crate::keys::Keys,
}

const SCHEMA: u32 = 1;

fn default_true() -> bool {
    true
}

fn default_language() -> String {
    "auto".into()
}

/// Russian UI either by choice or because Windows itself is in Russian (or
/// Belarusian/Kazakh, where Russian is the usual second language).
pub fn russian(settings: &Settings) -> bool {
    match settings.language.as_str() {
        "ru" => true,
        "en" => false,
        _ => system_russian(),
    }
}

#[cfg(windows)]
fn system_russian() -> bool {
    use windows::Win32::Globalization::GetUserDefaultUILanguage;
    let primary = unsafe { GetUserDefaultUILanguage() } & 0x3ff;
    matches!(primary, 0x19 | 0x23 | 0x3f)
}

#[cfg(not(windows))]
fn system_russian() -> bool {
    std::env::var("LANG").is_ok_and(|l| l.starts_with("ru"))
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: default_hotkey().to_string(),
            save_dir: String::new(),
            format: "png".into(),
            jpeg_quality: 92,
            copy_on_save: true,
            quick_save: true,
            redact_style: "blur".into(),
            redact_padding: 2,
            show_magnifier: true,
            autostart: true,
            run_as_admin: false,
            draw_outside: false,
            hints: true,
            compact_toolbar: false,
            language: default_language(),
            schema: SCHEMA,
            keys: crate::keys::Keys::default(),
        }
    }
}

/// PrintScreen is the natural key on Windows. On Linux it is usually already
/// bound by the desktop environment, so default to something free there.
pub fn default_hotkey() -> &'static str {
    if cfg!(windows) {
        "PrintScreen"
    } else {
        "CmdOrControl+Shift+S"
    }
}

fn config_path(app: &AppHandle) -> Result<PathBuf> {
    let dir = app
        .path()
        .app_config_dir()
        .context("resolve app config dir")?;
    std::fs::create_dir_all(&dir).context("create app config dir")?;
    Ok(dir.join("settings.json"))
}

pub fn load(app: &AppHandle) -> Settings {
    let Ok(path) = config_path(app) else {
        return Settings::default();
    };
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Settings::default();
    };
    // A corrupt or half-written settings file must never block startup.
    let mut s: Settings = serde_json::from_str(&raw).unwrap_or_default();
    if s.schema < 1 {
        // Save used to open a dialog by default. It now writes straight to the
        // folder (Save as still asks), so flip existing installs over once.
        s.quick_save = true;
        s.schema = SCHEMA;
        let _ = save(app, &s);
    }
    s
}

pub fn save(app: &AppHandle, settings: &Settings) -> Result<()> {
    let path = config_path(app)?;
    let raw = serde_json::to_vec_pretty(settings).context("serialize settings")?;
    crate::imageio::write_atomic(&path, &raw)
}

/// Resolve the directory saves land in, falling back to Pictures/Voidshot.
pub fn resolve_save_dir(app: &AppHandle, settings: &Settings) -> PathBuf {
    if !settings.save_dir.trim().is_empty() {
        return PathBuf::from(&settings.save_dir);
    }
    app.path()
        .picture_dir()
        .map(|p| p.join("Voidshot"))
        .unwrap_or_else(|_| std::env::temp_dir().join("Voidshot"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_files_get_the_new_editor_options_at_their_defaults() {
        // A 0.2.2 settings file: none of the editor options existed yet.
        let old = r#"{"hotkey":"PrintScreen","save_dir":"","format":"png","jpeg_quality":92,
            "copy_on_save":true,"quick_save":true,"redact_style":"blur","redact_padding":2,
            "show_magnifier":true,"autostart":true,"run_as_admin":false,"language":"auto","schema":1}"#;
        let s: Settings = serde_json::from_str(old).unwrap();
        assert!(!s.draw_outside);
        assert!(s.hints);
        assert!(!s.compact_toolbar);
        assert!(s.show_magnifier);
    }
}
