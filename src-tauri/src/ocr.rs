//! Text recognition.
//!
//! Windows: uses `Windows.Media.Ocr`, which ships with Windows 10/11. It is
//! fully offline and adds nothing to the bundle size -- unlike Tesseract, which
//! would drag in ~30 MB of language data per language.
//!
//! Elsewhere: shells out to the `tesseract` binary if the user has one.

use anyhow::Result;
use image::RgbaImage;

/// OCR accuracy falls off a cliff on small text, so upscale anything tiny.
/// Nearest-neighbour on purpose: it keeps glyph edges crisp instead of smearing
/// them, which the recognizer prefers.
fn prepare(img: &RgbaImage, min_factor: u32) -> RgbaImage {
    let (w, h) = (img.width(), img.height());
    let auto = if w < 200 || h < 60 {
        4
    } else if w < 600 || h < 200 {
        2
    } else {
        1
    };
    let mut factor = auto.max(min_factor);
    // The engine's hard limit is 10000 px per side.
    while factor > 1 && (w * factor > 10000 || h * factor > 10000) {
        factor -= 1;
    }
    if factor == 1 {
        return img.clone();
    }
    image::imageops::resize(
        img,
        w * factor,
        h * factor,
        image::imageops::FilterType::Nearest,
    )
}

/// Upscale applied to every selection before recognition.
#[cfg_attr(not(windows), allow(dead_code))]
const MIN_FACTOR: u32 = 1;

#[cfg(windows)]
pub fn recognize(img: &RgbaImage) -> Result<String> {
    recognize_with(img, MIN_FACTOR, None, true)
}

/// `primary` is a BCP-47 tag; `None` means the user's Windows languages.
/// With `latin_pass`, a non-English primary pass gets English words fixed up
/// from a second, English pass (see textmerge).
#[cfg(windows)]
pub fn recognize_with(
    img: &RgbaImage,
    min_factor: u32,
    primary: Option<&str>,
    latin_pass: bool,
) -> Result<String> {
    use anyhow::anyhow;
    use windows::core::HSTRING;
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;

    let img = prepare(img, min_factor);
    let (w, h) = (img.width(), img.height());

    // Windows.Media.Ocr refuses images outside this range.
    if w < 40 || h < 40 {
        return Err(anyhow!("selection too small for OCR (min 40x40 px)"));
    }
    if w > 10000 || h > 10000 {
        return Err(anyhow!("selection too large for OCR (max 10000 px per side)"));
    }

    // SoftwareBitmap wants BGRA8; `image` gives us RGBA8.
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for px in img.pixels() {
        let [r, g, b, a] = px.0;
        bgra.extend_from_slice(&[b, g, r, a]);
    }

    // DataWriter -> DetachBuffer is the clean way to get an IBuffer without
    // dropping down to the IBufferByteAccess COM interface.
    let writer = DataWriter::new().map_err(|e| anyhow!("DataWriter: {e}"))?;
    writer
        .WriteBytes(&bgra)
        .map_err(|e| anyhow!("write pixels: {e}"))?;
    let buffer = writer
        .DetachBuffer()
        .map_err(|e| anyhow!("detach buffer: {e}"))?;

    let bitmap =
        SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, w as i32, h as i32)
            .map_err(|e| anyhow!("SoftwareBitmap: {e}"))?;

    let engine = match primary {
        Some(tag) => {
            let lang = Language::CreateLanguage(&HSTRING::from(tag))
                .map_err(|e| anyhow!("language {tag}: {e}"))?;
            OcrEngine::TryCreateFromLanguage(&lang)
                .map_err(|e| anyhow!("no OCR pack for {tag}: {e}"))?
        }
        None => OcrEngine::TryCreateFromUserProfileLanguages()
            .map_err(|e| anyhow!("no OCR language installed: {e}"))?,
    };
    let first = read_lines(&engine, &bitmap)?;

    let primary_tag = engine
        .RecognizerLanguage()
        .and_then(|l| l.LanguageTag())
        .map(|t| t.to_string())
        .unwrap_or_default();
    let mut second = None;
    if latin_pass && !primary_tag.starts_with("en") {
        // Missing English pack: just use the single pass.
        if let Ok(en) = Language::CreateLanguage(&HSTRING::from("en-US")) {
            if OcrEngine::IsLanguageSupported(&en).unwrap_or(false) {
                if let Ok(eng) = OcrEngine::TryCreateFromLanguage(&en) {
                    second = read_lines(&eng, &bitmap).ok();
                }
            }
        }
    }

    Ok(crate::textmerge::merge(&first, second.as_ref()))
}

#[cfg(windows)]
fn read_lines(
    engine: &windows::Media::Ocr::OcrEngine,
    bitmap: &windows::Graphics::Imaging::SoftwareBitmap,
) -> Result<crate::textmerge::Lines> {
    use anyhow::anyhow;
    use crate::textmerge::Word;

    // `join()` blocks until the async operation completes (this used to be
    // `get()` in windows-rs before 0.6x).
    let result = engine
        .RecognizeAsync(bitmap)
        .map_err(|e| anyhow!("recognize: {e}"))?
        .join()
        .map_err(|e| anyhow!("recognize await: {e}"))?;

    let lines = result.Lines().map_err(|e| anyhow!("read lines: {e}"))?;
    let mut out = Vec::new();
    for i in 0..lines.Size().map_err(|e| anyhow!("read lines: {e}"))? {
        let words = lines
            .GetAt(i)
            .and_then(|l| l.Words())
            .map_err(|e| anyhow!("read line: {e}"))?;
        let mut line = Vec::new();
        for k in 0..words.Size().map_err(|e| anyhow!("read words: {e}"))? {
            let word = words.GetAt(k).map_err(|e| anyhow!("read word: {e}"))?;
            let r = word.BoundingRect().map_err(|e| anyhow!("word box: {e}"))?;
            line.push(Word {
                text: word.Text().map_err(|e| anyhow!("word text: {e}"))?.to_string(),
                x: r.X,
                y: r.Y,
                w: r.Width,
                h: r.Height,
            });
        }
        out.push(line);
    }
    Ok(out)
}

#[cfg(not(windows))]
pub fn recognize(img: &RgbaImage) -> Result<String> {
    use anyhow::{anyhow, Context};
    use std::process::Command;

    let img = prepare(img, 1);
    let png = crate::imageio::encode_png(&img)?;

    let dir = std::env::temp_dir();
    let input = dir.join(format!("voidshot-ocr-{}.png", std::process::id()));
    crate::imageio::write_atomic(&input, &png)?;

    let run = Command::new("tesseract")
        .arg(&input)
        .arg("stdout")
        .output()
        .context("tesseract not found -- install it or use the Windows build");

    // The OCR input is a copy of possibly sensitive pixels; remove it whatever
    // happened above.
    let _ = std::fs::remove_file(&input);

    let out = run?;
    if !out.status.success() {
        return Err(anyhow!(
            "tesseract failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}
