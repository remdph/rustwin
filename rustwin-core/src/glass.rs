//! The permission of Windows 11 to see what is behind a window.
//!
//! The compositor only gives the blurred background to new windows once it has been told that it may, and who tells it
//! is Explorer, when it starts. On a computer that goes straight into RustWin nobody would, and everything translucent,
//! of any program, would be plain grey until Explorer was opened. So RustWin says the same, for the same reasons.

use crate::win::is_windows_11;
use crate::{log, material, power, theme};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};

/// `WNF_IMSN_TRANSPARENCYPOLICY`. It lasts as long as the session, whoever wrote it.
const POLICY: u64 = 0x0F95_0324_A3BC_4035;

windows_core::link!("ntdll.dll" "system" fn NtQueryWnfStateData(name: *const u64, kind: *const core::ffi::c_void, scope: *const core::ffi::c_void, change: *mut u32, data: *mut core::ffi::c_void, size: *mut u32) -> i32);
windows_core::link!("ntdll.dll" "system" fn RtlPublishWnfStateData(name: u64, kind: *const core::ffi::c_void, data: *const core::ffi::c_void, size: u32, scope: *const core::ffi::c_void) -> i32);

/// What the compositor was told last. `None` when nobody has told it anything since the session began.
pub fn told() -> Option<bool> {
    let (mut change, mut value, mut size) = (0u32, 0u32, size_of::<u32>() as u32);
    let status = unsafe { NtQueryWnfStateData(&POLICY, std::ptr::null(), std::ptr::null(), &mut change, (&raw mut value).cast(), &mut size) };
    (status >= 0 && change > 0 && size == size_of::<u32>() as u32).then_some(value != 0)
}

/// Tells the compositor, if what it knows is something else, and says whether it is allowed. A window that is made while it
/// is not stays grey for good.
pub fn allow() -> bool {
    if !is_windows_11() {
        return true;
    }
    let allowed = allowed(theme::windows_is_translucent(), high_contrast(), power::is_saving(), material::effects_are_fast().unwrap_or(true));
    if told() != Some(allowed) {
        tell(allowed);
    }
    allowed
}

pub fn tell(allowed: bool) {
    let value = allowed as u32;
    let status = unsafe { RtlPublishWnfStateData(POLICY, std::ptr::null(), (&raw const value).cast(), size_of::<u32>() as u32, std::ptr::null()) };
    log!("translucency: {}{}", if allowed { "allowed" } else { "not allowed" }, if status < 0 { format!(", but Windows said {status:#010X}") } else { String::new() });
}

fn allowed(chosen: bool, high_contrast: bool, saving: bool, fast: bool) -> bool {
    chosen && !high_contrast && !saving && fast
}

fn high_contrast() -> bool {
    let mut now = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    let asked = unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, now.cbSize, Some((&raw mut now).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    asked.is_ok() && now.dwFlags.contains(HCF_HIGHCONTRASTON)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_explorer_would_say() {
        assert!(allowed(true, false, false, true));
        for reason in [(false, false, false, true), (true, true, false, true), (true, false, true, true), (true, false, false, false)] {
            assert!(!allowed(reason.0, reason.1, reason.2, reason.3), "{reason:?}");
        }
    }
}
