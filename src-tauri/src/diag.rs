//! In-memory capture journal, copied to the clipboard from the tray when a
//! capture misbehaves. Never written to disk.

use std::collections::VecDeque;
use std::sync::Mutex;

const KEEP: usize = 200;

#[derive(Default)]
pub struct Journal {
    lines: Mutex<VecDeque<String>>,
}

impl Journal {
    pub fn push(&self, line: impl AsRef<str>) {
        let stamp = chrono::Local::now().format("%H:%M:%S%.3f");
        let mut lines = self.lines.lock().unwrap_or_else(|e| e.into_inner());
        if lines.len() >= KEEP {
            lines.pop_front();
        }
        lines.push_back(format!("{stamp} {}", line.as_ref()));
    }

    pub fn dump(&self) -> String {
        let lines = self.lines.lock().unwrap_or_else(|e| e.into_inner());
        lines.iter().cloned().collect::<Vec<_>>().join("\n")
    }
}
