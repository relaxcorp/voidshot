//! Reliable global capture key on Windows.
//!
//! Why this exists: on Windows 11 "Use the Print screen key to open Snipping
//! Tool" is on by default, and the OS claims the PrintScreen key before any
//! `RegisterHotKey`-based global shortcut can see it. The result is that a
//! normal global-shortcut registration for PrintScreen either fails (the key is
//! already owned) or never fires — Snipping Tool opens instead of us.
//!
//! A low-level keyboard hook (`WH_KEYBOARD_LL`) sits at the very front of the
//! input chain. It sees PrintScreen before the Snipping Tool binding does, fires
//! our capture, and returns a non-zero value to swallow the key so nothing
//! downstream (Snipping Tool included) ever receives it. This is the same
//! mechanism ShareX and Greenshot use.
//!
//! Everything here is Windows-only; the rest of the app is cross-platform, so
//! non-Windows builds get no-op stubs.

#[cfg(windows)]
mod win {
    use crate::keys::{Chord, Mode};
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
    use std::sync::mpsc::{self, Sender};
    use std::sync::{Mutex, OnceLock, RwLock};
    use std::thread;
    use std::time::{Duration, Instant};

    use windows::core::w;
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Registry::{
        RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, REG_SZ,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
        VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetMessageW, SetTimer, SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION,
        KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
        WM_TIMER,
    };

    type Trigger = Box<dyn Fn(Mode) + Send + Sync>;

    /// Work the hook hands off. Windows silently removes a low-level hook whose
    /// callback is slow even once, so the callback itself never starts threads
    /// or injects input; a worker thread does that.
    enum Job {
        Fire(Mode),
        MaskModifier,
    }
    static JOBS: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();

    fn hand_off(job: Job) {
        if let Some(tx) = JOBS.get() {
            if let Ok(tx) = tx.lock() {
                let _ = tx.send(job);
            }
        }
    }

    /// The shortcuts in force. Swapped whole when settings change.
    static BINDINGS: RwLock<Vec<(Chord, Mode)>> = RwLock::new(Vec::new());
    /// One bit per virtual key that appears in any binding, so the hook can wave
    /// through every other keystroke without touching the lock.
    static BOUND: [AtomicU64; 4] = [
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
    ];

    fn is_bound(vk: u32) -> bool {
        vk < 256 && BOUND[(vk / 64) as usize].load(Ordering::Relaxed) & (1 << (vk % 64)) != 0
    }

    pub fn set_bindings(list: Vec<(Chord, Mode)>) {
        let mut bits = [0u64; 4];
        for (c, _) in &list {
            if c.vk < 256 {
                bits[(c.vk / 64) as usize] |= 1 << (c.vk % 64);
            }
        }
        if let Ok(mut b) = BINDINGS.write() {
            *b = list;
        }
        for (slot, v) in BOUND.iter().zip(bits) {
            slot.store(v, Ordering::Relaxed);
        }
    }

    /// While the settings window waits for a new shortcut, the next key press
    /// goes there instead of starting a capture.
    static RECORDING: AtomicBool = AtomicBool::new(false);
    static RECORDER: Mutex<Option<Sender<Option<Chord>>>> = Mutex::new(None);

    /// Wait for the user to press a combination. Outer `None` = nothing came
    /// in time, inner `None` = Esc.
    pub fn record(timeout: Duration) -> Option<Option<Chord>> {
        let (tx, rx) = mpsc::channel();
        if let Ok(mut r) = RECORDER.lock() {
            *r = Some(tx);
        }
        RECORDING.store(true, Ordering::SeqCst);
        let got = rx.recv_timeout(timeout).ok();
        RECORDING.store(false, Ordering::SeqCst);
        if let Ok(mut r) = RECORDER.lock() {
            *r = None;
        }
        got
    }

    static INSTALLED: AtomicBool = AtomicBool::new(false);
    static KEYDOWNS: AtomicU64 = AtomicU64::new(0);
    static REHOOKS: AtomicU64 = AtomicU64::new(0);
    const REHOOK_MS: u32 = 3000;

    /// One line for "Copy diagnostics": is the hook alive and seeing keys.
    pub fn stats() -> String {
        let bound = BINDINGS
            .read()
            .map(|b| {
                b.iter()
                    .map(|(c, _)| c.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        format!(
            "hook installed={} keydowns={} rehooks={} keys=[{bound}]",
            INSTALLED.load(Ordering::Relaxed),
            KEYDOWNS.load(Ordering::Relaxed),
            REHOOKS.load(Ordering::Relaxed)
        )
    }

    fn down(vk: VIRTUAL_KEY) -> bool {
        // High bit set = key currently down.
        unsafe { (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0 }
    }

    fn held_chord(vk: u32) -> Chord {
        Chord {
            vk,
            ctrl: down(VK_CONTROL),
            shift: down(VK_SHIFT),
            alt: down(VK_MENU),
            win: down(VK_LWIN) || down(VK_RWIN),
        }
    }

    fn is_modifier(vk: u32) -> bool {
        matches!(vk, 0x10..=0x12 | 0xA0..=0xA5 | 0x5B | 0x5C)
    }

    /// We ate the key between Alt/Win going down and up, so on release Windows
    /// thinks Alt or Win was tapped alone and opens the menu bar or Start.
    /// An unassigned key in between tells it a combination happened.
    fn mask_modifier_tap(chord: &Chord) {
        if chord.alt || chord.win {
            hand_off(Job::MaskModifier);
        }
    }

    fn send_mask_key() {
        let key = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0xE8),
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        };
        let inputs = [key(Default::default()), key(KEYEVENTF_KEYUP)];
        unsafe {
            SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        }
    }

    /// Holding a shortcut auto-repeats key-downs; only the first one of a press
    /// may start a capture. Holds the vk we swallowed, 0 when none.
    static HELD: AtomicU32 = AtomicU32::new(0);
    static LAST_DOWN_MS: AtomicU64 = AtomicU64::new(0);
    /// Auto-repeat arrives well under a second apart, so a "held" key older
    /// than this means we missed the key-up (focus change, secure desktop).
    const STALE_MS: u64 = 2000;

    fn now_ms() -> u64 {
        static START: OnceLock<Instant> = OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_millis() as u64
    }

    unsafe extern "system" fn kbd_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32 {
            let msg = wparam.0 as u32;
            let vk = (*(lparam.0 as *const KBDLLHOOKSTRUCT)).vkCode;
            let key_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let key_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
            if key_down {
                KEYDOWNS.fetch_add(1, Ordering::Relaxed);
            }

            if key_up
                && vk != 0
                && HELD
                    .compare_exchange(vk, 0, Ordering::Relaxed, Ordering::Relaxed)
                    .is_ok()
            {
                // Swallow the release too, but only for a press we swallowed.
                return LRESULT(1);
            }

            if key_down && RECORDING.load(Ordering::SeqCst) && !is_modifier(vk) {
                let chord = held_chord(vk);
                let plain = !(chord.ctrl || chord.shift || chord.alt || chord.win);
                let result = if plain && vk == VK_ESCAPE.0 as u32 {
                    None
                } else {
                    Some(chord)
                };
                if let Ok(mut r) = RECORDER.lock() {
                    if let Some(tx) = r.take() {
                        let _ = tx.send(result);
                    }
                }
                RECORDING.store(false, Ordering::SeqCst);
                HELD.store(vk, Ordering::Relaxed);
                LAST_DOWN_MS.store(now_ms(), Ordering::Relaxed);
                mask_modifier_tap(&chord);
                return LRESULT(1);
            }

            if key_down && is_bound(vk) {
                let now = now_ms();
                let last = LAST_DOWN_MS.swap(now, Ordering::Relaxed);
                if HELD.load(Ordering::Relaxed) == vk && now.saturating_sub(last) < STALE_MS {
                    return LRESULT(1); // auto-repeat of a shortcut we already took
                }
                let chord = held_chord(vk);
                let mode = BINDINGS
                    .read()
                    .ok()
                    .and_then(|b| b.iter().find(|(c, _)| *c == chord).map(|(_, m)| *m));
                if let Some(mode) = mode {
                    HELD.store(vk, Ordering::Relaxed);
                    hand_off(Job::Fire(mode));
                    mask_modifier_tap(&chord);
                    // Swallow the key: Snipping Tool and everyone else never
                    // see it, so we are the only thing it triggers.
                    return LRESULT(1);
                }
            }
        }
        CallNextHookEx(None, code, wparam, lparam)
    }

    /// Install the low-level keyboard hook on a dedicated thread with its own
    /// message pump (a LL hook only delivers events while the installing thread
    /// pumps messages).
    pub fn install(trigger: Trigger) {
        let (tx, rx) = mpsc::channel::<Job>();
        if JOBS.set(Mutex::new(tx)).is_err() {
            return; // already installed
        }
        thread::spawn(move || {
            for job in rx {
                match job {
                    Job::Fire(mode) => trigger(mode),
                    Job::MaskModifier => send_mask_key(),
                }
            }
        });
        thread::spawn(|| unsafe {
            let mut hook = match SetWindowsHookExW(WH_KEYBOARD_LL, Some(kbd_proc), None, 0) {
                Ok(h) => h,
                Err(e) => {
                    eprintln!("[voidshot] keyboard hook install failed: {e}");
                    return;
                }
            };
            INSTALLED.store(true, Ordering::Relaxed);

            // Windows removes a low-level hook without a word when one call
            // overruns its time budget: a loaded system, a busy start-up, waking
            // from sleep. Nothing tells us it happened, so hook again every few
            // seconds. The new hook goes in before the old one comes out, so no
            // key slips through; while both exist the newer one swallows first.
            SetTimer(None, 0, REHOOK_MS, None);
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                if msg.message == WM_TIMER {
                    if let Ok(fresh) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(kbd_proc), None, 0) {
                        let _ = UnhookWindowsHookEx(hook);
                        hook = fresh;
                        REHOOKS.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        });
    }

    /// Turn off Windows 11's "PrintScreen opens Snipping Tool" so the key is
    /// free for us even outside the hook (belt and braces). Best-effort: a
    /// failure here just means we rely on the hook alone.
    pub fn free_printscreen_key() {
        let value: u32 = 0;
        unsafe {
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                w!("Control Panel\\Keyboard"),
                w!("PrintScreenKeyForSnippingEnabled"),
                REG_DWORD.0,
                Some(&value as *const u32 as *const c_void),
                std::mem::size_of::<u32>() as u32,
            );
        }
    }

    /// Register the running executable to start with Windows, so PrintScreen
    /// keeps opening Voidshot after a reboot instead of silently reverting to
    /// the default tool. Best-effort.
    pub fn set_autostart(exe_path: &str) {
        // Quote the path so a Program Files space does not split the command.
        let quoted = format!("\"{exe_path}\"");
        let wide: Vec<u16> = quoted.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
                w!("Voidshot"),
                REG_SZ.0,
                Some(wide.as_ptr() as *const c_void),
                (wide.len() * std::mem::size_of::<u16>()) as u32,
            );
        }
    }

    /// Remove the autostart entry.
    pub fn clear_autostart() {
        unsafe {
            let _ = RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
                w!("Voidshot"),
            );
        }
    }
}

#[cfg(windows)]
pub use win::{
    clear_autostart, free_printscreen_key, install, record, set_autostart, set_bindings, stats,
};

// ---------------------------------------------------------------- non-Windows

#[cfg(not(windows))]
#[allow(dead_code)]
pub fn install(_trigger: Box<dyn Fn(crate::keys::Mode) + Send + Sync>) {}

#[cfg(not(windows))]
pub fn set_bindings(_list: Vec<(crate::keys::Chord, crate::keys::Mode)>) {}

#[cfg(not(windows))]
pub fn record(_timeout: std::time::Duration) -> Option<Option<crate::keys::Chord>> {
    None
}

#[cfg(not(windows))]
pub fn stats() -> String {
    "hook: not on this platform".into()
}

#[cfg(not(windows))]
pub fn free_printscreen_key() {}

#[cfg(not(windows))]
pub fn set_autostart(_exe_path: &str) {}

#[cfg(not(windows))]
pub fn clear_autostart() {}
