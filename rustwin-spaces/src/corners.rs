//! How round the corners of the windows are, also those of other programs.
//!
//! Windows 11 draws them, and only knows three ways. It takes the word of anybody for any window, but forgets it with the
//! window: each new one has to be told.

use std::cell::Cell;
use rustwin_core::material;
use rustwin_core::theme::{self, Corners, Theme};
use rustwin_core::win::is_windows_11;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

thread_local! {
    static NOW: Cell<Corners> = const { Cell::new(Corners::Round) };
    static HOOKS: Cell<[HWINEVENTHOOK; 2]> = Cell::default();
}

/// The curve that they have, in device-independent pixels.
pub fn curve() -> f32 {
    material::curve(NOW.get())
}

/// One that Windows rounds: with a title or a border to take it by, and not a menu or a part of another.
fn has_corners(window: HWND) -> bool {
    let style = WINDOW_STYLE(unsafe { GetWindowLongPtrW(window, GWL_STYLE) } as u32);
    !style.contains(WS_CHILD) && (style.contains(WS_CAPTION) || style.contains(WS_THICKFRAME))
}

fn tell_all(corners: Corners) {
    unsafe extern "system" fn tell(window: HWND, corners: LPARAM) -> BOOL {
        if has_corners(window) {
            material::round(window, unsafe { *(corners.0 as *const Corners) });
        }
        true.into()
    }
    let _ = unsafe { EnumWindows(Some(tell), LPARAM(&raw const corners as isize)) };
}

unsafe extern "system" fn on_window(_: HWINEVENTHOOK, _: u32, window: HWND, object: i32, child: i32, _: u32, _: u32) {
    if object == OBJID_WINDOW.0 && child == 0 && has_corners(window) {
        material::round(window, NOW.get());
    }
}

/// Takes what the theme says. While it is what Windows does on its own, nothing is touched.
pub fn follow() {
    if is_windows_11() {
        change(Theme::load(theme::Surface::System).window.corners);
    }
}

/// Leaves them as Windows has them.
pub fn leave() {
    change(Corners::Round);
}

fn change(corners: Corners) {
    let before = NOW.replace(corners);
    if before == corners {
        return;
    }
    tell_all(corners);
    if (before == Corners::Round) == (corners == Corners::Round) {
        return;
    }
    for hook in HOOKS.take().into_iter().filter(|h| !h.is_invalid()) {
        let _ = unsafe { UnhookWinEvent(hook) };
    }
    if corners != Corners::Round {
        let hear = |event| unsafe { SetWinEventHook(event, event, None, Some(on_window), 0, 0, WINEVENT_OUTOFCONTEXT) };
        // As soon as it is there, before it is seen, and when it is.
        HOOKS.set([EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW].map(hear));
    }
}
