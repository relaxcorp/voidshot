//! Capture-mode shortcuts: "Ctrl+Shift+PrintScreen" and friends.
//!
//! The strings live in settings.json and in the settings window; the keyboard
//! hook works with virtual-key codes. This module converts between the two and
//! decides which combinations are allowed at all.

use serde::{Deserialize, Serialize};

/// One shortcut per capture mode. An empty string turns that mode off.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Keys {
    pub edit: String,
    pub quick: String,
    pub text: String,
    pub instant: String,
    pub window: String,
}

impl Default for Keys {
    fn default() -> Self {
        Self {
            edit: "PrintScreen".into(),
            quick: "Shift+PrintScreen".into(),
            text: "Ctrl+Shift+PrintScreen".into(),
            instant: "Ctrl+PrintScreen".into(),
            window: "Alt+PrintScreen".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Edit,
    Quick,
    Text,
    Instant,
    Window,
}

impl Keys {
    pub fn pairs(&self) -> [(Mode, &str); 5] {
        [
            (Mode::Edit, &self.edit),
            (Mode::Quick, &self.quick),
            (Mode::Text, &self.text),
            (Mode::Instant, &self.instant),
            (Mode::Window, &self.window),
        ]
    }

    /// Every non-empty shortcut, parsed. Fails on the first bad or repeated one.
    pub fn chords(&self) -> Result<Vec<(Chord, Mode)>, KeyError> {
        let mut out: Vec<(Chord, Mode)> = Vec::new();
        for (mode, s) in self.pairs() {
            if s.trim().is_empty() {
                continue;
            }
            let chord = Chord::parse(s)?;
            if out.iter().any(|(c, _)| *c == chord) {
                return Err(KeyError::Taken(chord.to_string()));
            }
            out.push((chord, mode));
        }
        Ok(out)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    pub vk: u32,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
}

#[derive(Debug, PartialEq)]
pub enum KeyError {
    Unknown(String),
    NeedsModifier(String),
    Taken(String),
}

impl KeyError {
    pub fn message(&self, russian: bool) -> String {
        match (self, russian) {
            (Self::Unknown(k), false) => format!("{k} can't be used as a shortcut"),
            (Self::Unknown(k), true) => format!("{k} нельзя назначить"),
            (Self::NeedsModifier(k), false) => format!("{k} needs Ctrl, Alt or Win with it"),
            (Self::NeedsModifier(k), true) => format!("К {k} нужен Ctrl, Alt или Win"),
            (Self::Taken(k), false) => format!("{k} is already used by another mode"),
            (Self::Taken(k), true) => format!("{k} уже занято другим режимом"),
        }
    }
}

const NAMED: &[(&str, u32)] = &[
    ("PrintScreen", 0x2C),
    ("Pause", 0x13),
    ("ScrollLock", 0x91),
    ("Insert", 0x2D),
    ("Delete", 0x2E),
    ("Home", 0x24),
    ("End", 0x23),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("Space", 0x20),
    ("Backquote", 0xC0),
    ("Up", 0x26),
    ("Down", 0x28),
    ("Left", 0x25),
    ("Right", 0x27),
];

/// Keys that may be bound without a modifier. Anything else held alone would
/// stop working for typing everywhere, since the hook eats it system-wide.
fn standalone(vk: u32) -> bool {
    matches!(vk, 0x2C | 0x13 | 0x91 | 0x2D) || (0x70..=0x87).contains(&vk)
}

pub fn key_name(vk: u32) -> Option<String> {
    match vk {
        0x41..=0x5A | 0x30..=0x39 => Some(char::from_u32(vk)?.to_string()),
        0x70..=0x87 => Some(format!("F{}", vk - 0x6F)),
        _ => NAMED
            .iter()
            .find(|(_, v)| *v == vk)
            .map(|(n, _)| n.to_string()),
    }
}

fn key_code(name: &str) -> Option<u32> {
    let up = name.to_ascii_uppercase();
    if up.len() == 1 {
        let c = up.as_bytes()[0];
        if c.is_ascii_uppercase() || c.is_ascii_digit() {
            return Some(c as u32);
        }
    }
    if let Some(n) = up.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
        if (1..=24).contains(&n) {
            return Some(0x6F + n);
        }
    }
    NAMED
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| *v)
}

impl Chord {
    pub fn parse(s: &str) -> Result<Self, KeyError> {
        let mut chord = Chord {
            vk: 0,
            ctrl: false,
            shift: false,
            alt: false,
            win: false,
        };
        for part in s.split('+').map(str::trim) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => chord.ctrl = true,
                "shift" => chord.shift = true,
                "alt" => chord.alt = true,
                "win" | "super" | "meta" => chord.win = true,
                _ if chord.vk == 0 => {
                    chord.vk = key_code(part).ok_or_else(|| KeyError::Unknown(part.into()))?
                }
                _ => return Err(KeyError::Unknown(s.into())),
            }
        }
        if chord.vk == 0 {
            return Err(KeyError::Unknown(s.into()));
        }
        chord.check()?;
        Ok(chord)
    }

    /// Shift alone does not count: Shift+A is just a capital A.
    pub fn check(&self) -> Result<(), KeyError> {
        let name = || key_name(self.vk).unwrap_or_else(|| format!("0x{:02X}", self.vk));
        if key_name(self.vk).is_none() {
            return Err(KeyError::Unknown(name()));
        }
        if !standalone(self.vk) && !(self.ctrl || self.alt || self.win) {
            return Err(KeyError::NeedsModifier(name()));
        }
        Ok(())
    }
}

impl std::fmt::Display for Chord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (on, name) in [
            (self.win, "Win+"),
            (self.ctrl, "Ctrl+"),
            (self.shift, "Shift+"),
            (self.alt, "Alt+"),
        ] {
            if on {
                f.write_str(name)?;
            }
        }
        f.write_str(&key_name(self.vk).unwrap_or_else(|| format!("0x{:02X}", self.vk)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_parse_and_differ() {
        let chords = Keys::default().chords().unwrap();
        assert_eq!(chords.len(), 5);
        assert_eq!(chords[0].0.vk, 0x2C);
    }

    #[test]
    fn round_trip() {
        for s in [
            "Ctrl+Shift+PrintScreen",
            "Alt+F",
            "Win+Shift+S",
            "F9",
            "Ctrl+Alt+7",
        ] {
            assert_eq!(Chord::parse(s).unwrap().to_string(), s);
        }
        assert_eq!(
            Chord::parse("control+shift+printscreen")
                .unwrap()
                .to_string(),
            "Ctrl+Shift+PrintScreen"
        );
    }

    #[test]
    fn letters_need_a_real_modifier() {
        assert_eq!(Chord::parse("A"), Err(KeyError::NeedsModifier("A".into())));
        assert_eq!(
            Chord::parse("Shift+A"),
            Err(KeyError::NeedsModifier("A".into()))
        );
        assert!(Chord::parse("Ctrl+A").is_ok());
        assert!(Chord::parse("Pause").is_ok());
    }

    #[test]
    fn rejects_garbage_and_repeats() {
        assert!(Chord::parse("Ctrl+").is_err());
        assert!(Chord::parse("Ctrl+A+B").is_err());
        assert!(Chord::parse("Hyper+A").is_err());
        let keys = Keys {
            quick: "PrintScreen".into(),
            ..Keys::default()
        };
        assert_eq!(keys.chords(), Err(KeyError::Taken("PrintScreen".into())));
    }

    #[test]
    fn empty_turns_a_mode_off() {
        let keys = Keys {
            window: String::new(),
            ..Keys::default()
        };
        let chords = keys.chords().unwrap();
        assert_eq!(chords.len(), 4);
        assert!(chords.iter().all(|(_, m)| *m != Mode::Window));
    }
}
