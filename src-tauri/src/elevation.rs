//! Optional "run as administrator" mode.
//!
//! Windows does not deliver keys pressed in an elevated window (Task Manager,
//! installers, admin consoles) to a keyboard hook owned by a normal process, so
//! PrintScreen does nothing over those windows. The only fix is running
//! Voidshot itself elevated. Opt-in, and Windows asks every time.

/// Passed to the elevated copy so a refused or broken elevation can never
/// turn into a relaunch loop.
pub const RELAUNCHED_ARG: &str = "--elevated";

#[cfg(windows)]
pub fn is_elevated() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

/// Start an elevated copy of this exe through the normal UAC prompt. Returns
/// false if the user said no or it could not be started.
#[cfg(windows)]
pub fn relaunch_elevated() -> bool {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let exe = HSTRING::from(exe.as_os_str());
    let args = HSTRING::from(RELAUNCHED_ARG);
    let verb = HSTRING::from("runas");
    let result = unsafe { ShellExecuteW(None, &verb, &exe, &args, PCWSTR::null(), SW_SHOWNORMAL) };
    // ShellExecute reports success as a value above 32.
    result.0 as isize > 32
}

#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    false
}

#[cfg(not(windows))]
pub fn relaunch_elevated() -> bool {
    false
}

pub fn was_relaunched() -> bool {
    std::env::args().any(|a| a == RELAUNCHED_ARG)
}
