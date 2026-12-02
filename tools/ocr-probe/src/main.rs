#[allow(dead_code)]
#[path = "../../../src-tauri/src/textmerge.rs"]
mod textmerge;

#[cfg(windows)]
#[allow(dead_code)]
#[path = "../../../src-tauri/src/ocr.rs"]
mod ocr;

/// Character error rate: edit distance over the expected length, whitespace
/// collapsed so line wrapping does not count.
#[cfg_attr(not(windows), allow(dead_code))]
fn cer(got: &str, want: &str) -> f64 {
    let norm = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let a: Vec<char> = norm(got).chars().collect();
    let b: Vec<char> = norm(want).chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let sub = prev[j - 1] + usize::from(a[i - 1] != b[j - 1]);
            cur[j] = sub.min(prev[j] + 1).min(cur[j - 1] + 1);
        }
        prev = cur;
    }
    prev[b.len()] as f64 / b.len().max(1) as f64
}

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    let dir = std::env::args().nth(1).unwrap_or_else(|| "tests/ocr".into());
    let variants: [(&str, u32, &str, bool); 5] = [
        ("ru 1x", 1, "ru-RU", false),
        ("ru 1x +en", 1, "ru-RU", true),
        ("ru 2x", 2, "ru-RU", false),
        ("ru 2x +en", 2, "ru-RU", true),
        ("en 1x", 1, "en-US", false),
    ];
    let mut paths: Vec<_> = std::fs::read_dir(&dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "png"))
        .collect();
    paths.sort();

    let mut table = Vec::new();
    for png in &paths {
        let want = std::fs::read_to_string(png.with_extension("txt"))?;
        let img = image::open(png)?.to_rgba8();
        let name = png.file_stem().unwrap().to_string_lossy().to_string();
        let mut row = vec![name.clone()];
        for (label, factor, lang, latin) in variants {
            let t0 = std::time::Instant::now();
            match ocr::recognize_with(&img, factor, Some(lang), latin) {
                Ok(text) => {
                    let ms = t0.elapsed().as_millis();
                    let score = cer(&text, &want);
                    println!("===== {name} / {label}: CER {:.1}% in {ms} ms\n{text}\n", score * 100.0);
                    row.push(format!("{:.1}% {ms}ms", score * 100.0));
                }
                Err(e) => {
                    println!("===== {name} / {label}: ERROR {e:#}\n");
                    row.push("error".into());
                }
            }
        }
        table.push(row);
    }

    let mut md = String::from("| image |");
    for (label, ..) in variants {
        md += &format!(" {label} |");
    }
    md += "\n|---|";
    md += &"---|".repeat(variants.len());
    md += "\n";
    for row in table {
        md += &format!("| {} |\n", row.join(" | "));
    }
    println!("{md}");
    if let Ok(path) = std::env::var("GITHUB_STEP_SUMMARY") {
        std::fs::write(path, md)?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Windows only; `cargo test` here runs the merge tests.");
}
