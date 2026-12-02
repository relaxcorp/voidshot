//! Combine two OCR passes over the same image.
//!
//! Windows OCR runs one language per engine. A Russian engine reads English
//! words as look-alike Cyrillic ("Copy" -> "сору") and mangles code-ish tokens
//! ("Ctrl+S" -> "ctr1*S"); an English engine turns Russian into Latin noise.
//! Both report a box per word, so we keep the primary (profile language) pass
//! and swap in the Latin pass word by word wherever the primary clearly read
//! Latin text.

#[derive(Clone, Debug)]
pub struct Word {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub type Lines = Vec<Vec<Word>>;

fn overlap(a: &Word, b: &Word) -> f32 {
    let ix = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
    let iy = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    if ix <= 0.0 || iy <= 0.0 {
        return 0.0;
    }
    let smaller = (a.w * a.h).min(b.w * b.h).max(1.0);
    ix * iy / smaller
}

fn is_cyrillic(c: char) -> bool {
    matches!(c, '\u{0400}'..='\u{04FF}')
}

/// Cyrillic letters an English word gets misread as.
fn latin_twin(c: char) -> Option<char> {
    Some(match c {
        'а' => 'a',
        'в' => 'b',
        'г' => 'r',
        'е' => 'e',
        'и' => 'u',
        'к' => 'k',
        'м' => 'm',
        'н' => 'h',
        'о' => 'o',
        'п' => 'n',
        'р' => 'p',
        'с' => 'c',
        'т' => 't',
        'у' => 'y',
        'х' => 'x',
        'і' => 'i',
        'ј' => 'j',
        'ѕ' => 's',
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Verdict {
    Keep,
    /// Clearly Latin text: take the Latin pass.
    Swap,
    /// "З." where the Latin pass saw "3."; only trusted at the start of a line,
    /// where list numbers live.
    Number,
    /// Cyrillic look-alikes that spell the Latin word. Real Russian words can
    /// do that too ("Текст" vs "TeKCT"), so these only swap next to Latin text.
    Twin,
}

/// "copy", "Copy", "COPY" — not "TeKCT", which is Russian read as Latin.
fn natural_case(word: &str) -> bool {
    let letters: Vec<char> = word.chars().filter(|c| c.is_ascii_alphabetic()).collect();
    let rest = letters.iter().skip(1);
    letters.len() <= 1
        || rest.clone().all(|c| c.is_ascii_lowercase())
        || letters.iter().all(|c| c.is_ascii_uppercase())
}

/// Real Russian words made only of look-alike letters. Next to an English
/// word they would otherwise be "fixed" into Latin ("на" -> "Ha").
const RUSSIAN_TWINS: &[&str] = &[
    "а", "в", "к", "о", "с", "у", "и", "на", "не", "но", "он", "ну", "во", "ко", "со", "то",
    "от", "по", "ох", "ах", "её", "ее", "как", "кто", "нет", "мне", "вот", "тот", "уже", "или",
    "при", "про", "под", "над", "раз", "еще", "ещё", "где", "его", "нас", "вас", "них",
];

fn verdict(primary: &str, latin: &str) -> Verdict {
    // Quotes and dashes around a word are often non-ASCII; the letters are
    // what has to be Latin.
    let latin_ok = !latin.is_empty()
        && latin.chars().all(|c| !c.is_alphabetic() || c.is_ascii_alphabetic())
        && latin.chars().any(|c| c.is_ascii_alphanumeric());
    if !latin_ok {
        return Verdict::Keep;
    }
    // "З." for "3.", "б" for "6": digits read as Cyrillic letters.
    let latin_numeric = latin.chars().any(|c| c.is_ascii_digit())
        && !latin.chars().any(|c| c.is_ascii_alphabetic());
    // Only list numbers: a bare "в" or "Б" reads as "3" or "6" in the Latin
    // pass too, and those are real Russian words.
    if latin_numeric
        && is_numbering(latin)
        && (primary.ends_with('.') || primary.ends_with(')'))
        && !primary.chars().any(|c| c.is_ascii_digit())
        && primary.chars().count() == latin.chars().count()
    {
        return Verdict::Number;
    }
    if latin_numeric {
        return Verdict::Keep;
    }
    let has_cyr = primary.chars().any(is_cyrillic);
    // Any Latin letter in the primary pass means this was Latin text, and the
    // Latin engine reads it (and its digits and symbols) better.
    if primary.chars().any(|c| c.is_ascii_alphabetic()) {
        return Verdict::Swap;
    }
    if !has_cyr {
        // Numbers and punctuation: keep the primary unless the Latin pass
        // found letters there.
        return if latin.chars().any(|c| c.is_ascii_alphabetic()) {
            Verdict::Swap
        } else {
            Verdict::Keep
        };
    }
    if !latin.split(' ').all(natural_case) {
        return Verdict::Keep;
    }
    let bare: String = primary
        .chars()
        .filter(|c| c.is_alphabetic())
        .flat_map(|c| c.to_lowercase())
        .collect();
    if RUSSIAN_TWINS.contains(&bare.as_str()) {
        return Verdict::Keep;
    }
    let twin: Option<String> = primary
        .chars()
        .filter(|c| c.is_alphabetic())
        .map(|c| c.to_lowercase().next().and_then(latin_twin))
        .collect();
    let letters: String = latin
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match twin {
        Some(t) if !t.is_empty() && t == letters => Verdict::Twin,
        _ => Verdict::Keep,
    }
}

/// "3." or "12)" at the start of a list item.
fn is_numbering(s: &str) -> bool {
    let core = s.strip_suffix('.').or_else(|| s.strip_suffix(')'));
    matches!(core, Some(c) if !c.is_empty() && c.len() <= 3 && c.chars().all(|ch| ch.is_ascii_digit()))
}

pub fn merge(primary: &Lines, latin: Option<&Lines>) -> String {
    let Some(latin) = latin else {
        return join(primary);
    };
    let flat: Vec<&Word> = latin.iter().flatten().collect();
    let mut used = vec![false; flat.len()];
    let mut out: Lines = Vec::with_capacity(primary.len());

    for line in primary {
        let mut plan: Vec<(Vec<usize>, String, Verdict)> = line
            .iter()
            .map(|w| {
                let mut hits: Vec<usize> = (0..flat.len())
                    .filter(|&i| !used[i] && overlap(w, flat[i]) >= 0.5)
                    .collect();
                hits.sort_by(|&a, &b| flat[a].x.total_cmp(&flat[b].x));
                let mut joined = String::new();
                for (n, &i) in hits.iter().enumerate() {
                    if n > 0 {
                        let prev = flat[hits[n - 1]];
                        // "package." + "json" read as two words with no gap.
                        if flat[i].x - (prev.x + prev.w) > prev.h * 0.25 {
                            joined.push(' ');
                        }
                    }
                    joined.push_str(&flat[i].text);
                }
                let v = verdict(&w.text, &joined);
                (hits, joined, v)
            })
            .collect();
        for (k, p) in plan.iter_mut().enumerate() {
            if p.2 == Verdict::Number {
                p.2 = if k == 0 { Verdict::Swap } else { Verdict::Keep };
            }
        }

        // Look-alike words join a neighbouring Latin run ("сору diagnostics").
        loop {
            let mut changed = false;
            for k in 0..plan.len() {
                if plan[k].2 != Verdict::Twin {
                    continue;
                }
                let latin_next_door = [k.wrapping_sub(1), k + 1]
                    .iter()
                    .any(|&n| plan.get(n).is_some_and(|p| p.2 == Verdict::Swap));
                if latin_next_door {
                    plan[k].2 = Verdict::Swap;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        let mut words: Vec<Word> = Vec::with_capacity(line.len());
        for (w, (hits, joined, v)) in line.iter().zip(plan) {
            if v == Verdict::Swap && hits.iter().all(|&i| !used[i]) {
                for &i in &hits {
                    used[i] = true;
                }
                words.push(Word {
                    text: joined,
                    ..w.clone()
                });
            } else {
                words.push(w.clone());
            }
        }
        out.push(words);
    }

    // List numbers ("3.") are often dropped by one engine only; put back the
    // ones the Latin pass saw where the primary pass has nothing.
    for (i, lw) in flat.iter().enumerate() {
        if used[i] || !is_numbering(&lw.text) {
            continue;
        }
        let covered = primary.iter().flatten().any(|p| overlap(p, lw) > 0.2);
        if covered {
            continue;
        }
        let cy = lw.y + lw.h / 2.0;
        let target = out.iter_mut().find(|l| {
            l.first()
                .map(|f| cy >= f.y && cy <= f.y + f.h)
                .unwrap_or(false)
        });
        if let Some(line) = target {
            let at = line.iter().position(|p| p.x > lw.x).unwrap_or(line.len());
            line.insert(at, (*lw).clone());
        }
    }

    join(&out)
}

fn join(lines: &Lines) -> String {
    lines
        .iter()
        .map(|l| {
            l.iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(text: &str, x: f32, y: f32, width: f32) -> Word {
        Word {
            text: text.into(),
            x,
            y,
            w: width,
            h: 14.0,
        }
    }

    #[test]
    fn latin_words_come_from_the_latin_pass() {
        let ru = vec![vec![
            w("Нажми", 0.0, 0.0, 50.0),
            w("ctr1*S", 56.0, 0.0, 44.0),
            w("и", 104.0, 0.0, 8.0),
            w("сору", 116.0, 0.0, 34.0),
        ]];
        let en = vec![vec![
            w("Ha>KMV1", 0.0, 0.0, 50.0),
            w("Ctrl+S", 56.0, 0.0, 44.0),
            w("u", 104.0, 0.0, 8.0),
            w("Copy", 116.0, 0.0, 34.0),
        ]];
        assert_eq!(merge(&ru, Some(&en)), "Нажми Ctrl+S и сору");
    }

    #[test]
    fn look_alike_word_next_to_latin_is_swapped() {
        let ru = vec![vec![w("сору", 0.0, 0.0, 34.0), w("diagnostics", 40.0, 0.0, 80.0)]];
        let en = vec![vec![w("copy", 0.0, 0.0, 34.0), w("diagnostics", 40.0, 0.0, 80.0)]];
        assert_eq!(merge(&ru, Some(&en)), "copy diagnostics");
    }

    #[test]
    fn short_russian_words_next_to_latin_stay_russian() {
        let ru = vec![vec![
            w("Alt+PrintScreen", 0.0, 0.0, 100.0),
            w("на", 104.0, 0.0, 16.0),
            w("любом", 124.0, 0.0, 40.0),
        ]];
        let en = vec![vec![
            w("Alt+PrintScreen", 0.0, 0.0, 100.0),
            w("Ha", 104.0, 0.0, 16.0),
            w("Ju060M", 124.0, 0.0, 40.0),
        ]];
        assert_eq!(merge(&ru, Some(&en)), "Alt+PrintScreen на любом");
    }

    #[test]
    fn quoted_and_numeric_fixes() {
        let ru = vec![vec![
            w("З.", 0.0, 0.0, 12.0),
            w("«Сору", 20.0, 0.0, 40.0),
            w("diagnostics»", 64.0, 0.0, 80.0),
        ]];
        let en = vec![vec![
            w("3.", 0.0, 0.0, 12.0),
            w("«Copy", 20.0, 0.0, 40.0),
            w("diagnostics»", 64.0, 0.0, 80.0),
        ]];
        assert_eq!(merge(&ru, Some(&en)), "3. «Copy diagnostics»");
    }

    #[test]
    fn touching_latin_pieces_are_glued() {
        let ru = vec![vec![w("package.json", 0.0, 0.0, 90.0)]];
        let en = vec![vec![w("package.", 0.0, 0.0, 60.0), w("json", 61.0, 0.0, 29.0)]];
        assert_eq!(merge(&ru, Some(&en)), "package.json");
    }

    #[test]
    fn single_letters_are_not_digits() {
        let ru = vec![vec![w("лежит", 0.0, 0.0, 40.0), w("в", 44.0, 0.0, 8.0), w("план", 56.0, 0.0, 30.0), w("Б.", 90.0, 0.0, 12.0)]];
        let en = vec![vec![w("nem•1T", 0.0, 0.0, 40.0), w("3", 44.0, 0.0, 8.0), w("nnaH", 56.0, 0.0, 30.0), w("6.", 90.0, 0.0, 12.0)]];
        assert_eq!(merge(&ru, Some(&en)), "лежит в план Б.");
    }

    #[test]
    fn russian_words_stay_russian() {
        let ru = vec![vec![w("план", 0.0, 0.0, 30.0), w("Б", 34.0, 0.0, 10.0)]];
        let en = vec![vec![w("nnaH", 0.0, 0.0, 30.0), w("b", 34.0, 0.0, 10.0)]];
        assert_eq!(merge(&ru, Some(&en)), "план Б");
    }

    #[test]
    fn dropped_list_number_is_put_back() {
        let ru = vec![vec![w("Текст:", 20.0, 0.0, 40.0)]];
        let en = vec![vec![w("4.", 0.0, 0.0, 12.0), w("TeKCT:", 20.0, 0.0, 40.0)]];
        assert_eq!(merge(&ru, Some(&en)), "4. Текст:");
    }

    #[test]
    fn without_a_latin_pass_lines_are_joined() {
        let ru = vec![vec![w("a", 0.0, 0.0, 5.0)], vec![w("b", 0.0, 20.0, 5.0)]];
        assert_eq!(merge(&ru, None), "a\nb");
    }
}
