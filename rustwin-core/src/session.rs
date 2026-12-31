//! Ending the session of the user.

use crate::ipc;
use crate::win::Handle;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Shutdown::{EXIT_WINDOWS_FLAGS, ExitWindowsEx, SHTDN_REASON_FLAG_PLANNED};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::WindowsAndMessaging::{GetPropW, GetSystemMetrics, SM_SHUTTINGDOWN, SetPropW};
use windows::core::{PCWSTR, Result, w};

/// Lets this program use a right its user already has, such as `SE_SHUTDOWN_NAME`.
pub fn allow(right: PCWSTR) -> Result<()> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token)?;
        let token = Handle(token);
        let mut privileges = TOKEN_PRIVILEGES { PrivilegeCount: 1, ..Default::default() };
        LookupPrivilegeValueW(None, right, &mut privileges.Privileges[0].Luid)?;
        privileges.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        AdjustTokenPrivileges(token.0, false, Some(&privileges), 0, None, None)
    }
}

/// What the window of the desktop has since RustWin asked Windows to end the session.
const ENDING: PCWSTR = w!("RustWin.Ending");
/// After this long it did not end: something else stopped it, or the user did.
const LONGEST: u64 = 3 * 60 * 1000;

/// Whether the session is ending, whoever asked for it.
pub fn is_ending() -> bool {
    let asked = ipc::find(ipc::DESKTOP_CLASS).map_or(0, |d| unsafe { GetPropW(d, ENDING) }.0 as u64);
    unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 || asked != 0 && GetTickCount64().saturating_sub(asked) < LONGEST }
}

/// Restarts, shuts down or signs out, letting programs save their work.
pub fn end(flags: EXIT_WINDOWS_FLAGS) -> Result<()> {
    allow(windows::Win32::Security::SE_SHUTDOWN_NAME)?;
    unsafe {
        if let Some(desktop) = ipc::find(ipc::DESKTOP_CLASS) {
            let _ = SetPropW(desktop, ENDING, Some(HANDLE(GetTickCount64() as *mut _)));
        }
        ExitWindowsEx(flags, SHTDN_REASON_FLAG_PLANNED)
    }
}
