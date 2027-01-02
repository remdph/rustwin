//! For who takes a picture of the screen, the bar is a window like any other. Only when it is this program who takes it, or
//! who records, it stays out: what is wanted then is the game.

use crate::host;
use rustwin_core::log;
use std::cell::RefCell;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

/// How many want it out of the way.
static ASIDE: AtomicUsize = AtomicUsize::new(0);

thread_local!(static WINDOWS: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) });

/// While there is one, the windows of the bar are not in any picture of the screen.
pub struct Aside {
    /// Some window was on screen, and it takes a little to be out.
    late: bool,
}

/// Only for the thread of the windows.
pub fn aside() -> Aside {
    let first = ASIDE.fetch_add(1, Relaxed) == 0;
    Aside { late: first && settle() }
}

impl Aside {
    /// Waits until they are out. Not for the thread of the windows.
    pub fn wait(&self) {
        for _ in 0..if self.late { 3 } else { 0 } {
            let _ = unsafe { DwmFlush() };
        }
    }
}

impl Drop for Aside {
    fn drop(&mut self) {
        if ASIDE.fetch_sub(1, Relaxed) == 1 {
            host::back(|| {
                settle();
            });
        }
    }
}

/// Keeps a window out, or lets it be seen.
pub fn keep(hwnd: HWND, out: bool) {
    // To be able to look at them while they are made.
    let out = out && !(cfg!(debug_assertions) && std::env::var_os("RUSTWIN_SEEN").is_some());
    if let Err(e) = unsafe { SetWindowDisplayAffinity(hwnd, if out { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE }) } {
        log!("keep out of captures: {e}");
    }
}

/// From now on this window does as the others.
pub fn join(hwnd: HWND) {
    WINDOWS.with_borrow_mut(|w| w.push(hwnd));
    with_its_own(hwnd, ASIDE.load(Relaxed) > 0);
}

/// Each window as it has to be now. Says whether any of them is on screen.
fn settle() -> bool {
    let out = ASIDE.load(Relaxed) > 0;
    WINDOWS.with_borrow_mut(|all| {
        all.retain(|w| unsafe { IsWindow(Some(*w)) }.as_bool());
        all.iter().for_each(|w| with_its_own(*w, out));
        all.iter().any(|w| unsafe { IsWindowVisible(*w) }.as_bool())
    })
}

/// A window and those that go with it, such as its shadow.
fn with_its_own(hwnd: HWND, out: bool) {
    unsafe extern "system" fn look(hwnd: HWND, found: LPARAM) -> BOOL {
        let (owner, all) = unsafe { &mut *(found.0 as *mut (HWND, Vec<HWND>)) };
        if unsafe { GetWindow(hwnd, GW_OWNER) }.is_ok_and(|o| o == *owner) {
            all.push(hwnd);
        }
        true.into()
    }
    let mut found = (hwnd, Vec::new());
    let _ = unsafe { EnumThreadWindows(windows::Win32::System::Threading::GetCurrentThreadId(), Some(look), LPARAM(&raw mut found as isize)) };
    keep(hwnd, out);
    found.1.into_iter().for_each(|w| keep(w, out));
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustwin_core::win::{create_window, register_class};
    use windows::Win32::Foundation::{LRESULT, RECT, WPARAM};
    use windows::core::w;

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, w, l) }
    }

    fn is_out(hwnd: HWND) -> bool {
        let mut seen = 0;
        unsafe { GetWindowDisplayAffinity(hwnd, &mut seen) }.unwrap();
        seen == WDA_EXCLUDEFROMCAPTURE.0
    }

    #[test]
    fn is_only_out_of_its_own_captures() {
        let class = w!("RustWin.Game.SeenTest");
        register_class(class, WNDCLASS_STYLES(0), Some(wndproc));
        let place = RECT { left: 0, top: 0, right: 10, bottom: 10 };
        // Never on screen.
        let card = create_window(class, "", WS_EX_TOOLWINDOW, WS_POPUP, place, None).unwrap();
        let shadow = create_window(class, "", WS_EX_TOOLWINDOW, WS_POPUP, place, Some(card)).unwrap();
        keep(card, true);
        join(card);
        assert!(!is_out(card) && !is_out(shadow));
        // A picture while it records: it comes back when both have ended.
        let (video, picture) = (aside(), aside());
        assert!(is_out(card) && is_out(shadow));
        let notice = create_window(class, "", WS_EX_TOOLWINDOW, WS_POPUP, place, None).unwrap();
        join(notice);
        assert!(is_out(notice));
        drop(picture);
        settle();
        assert!(is_out(card) && is_out(notice));
        drop(video);
        settle();
        assert!(!is_out(card) && !is_out(shadow) && !is_out(notice));
        [card, notice].into_iter().for_each(|w| unsafe { DestroyWindow(w) }.unwrap());
        // One that is not there any more does not matter.
        settle();
        WINDOWS.with_borrow(|w| assert!(w.is_empty()));
    }
}
