//! Windows that have been minimized in stage mode. Windows keeps the last picture of each one, so they wait at the side with
//! the others, and everything takes them as if they were still where they were.
//!
//! They are only brought back when the user wants them, behind the stage: for a moment they have nothing painted.

use crate::model::Id;
use crate::windows_now::{hwnd, id, we_move};
use rustwin_core::backdrop::monitors;
use rustwin_core::tasks::is_minimized;
use rustwin_core::win::{overlap, visible_frame};
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmFlush, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::GetUpdateRect;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

/// How a window was the last time that it was not minimized.
#[derive(Clone, Copy)]
struct Last {
    place: RECT,
    /// What is seen of it, without the borders that are not.
    frame: RECT,
    zoomed: bool,
}

thread_local! {
    static LAST: RefCell<HashMap<Id, Last>> = RefCell::default();
    static RESTING: RefCell<HashMap<Id, Last>> = RefCell::default();
}

/// Takes how each window is. Once it is minimized it is late to ask.
pub fn remember(windows: impl Iterator<Item = Id>) {
    let old = LAST.take();
    let look = |id: Id| {
        let (h, mut place) = (hwnd(id), RECT::default());
        if is_minimized(h) {
            return Some((id, *old.get(&id)?));
        }
        unsafe { GetWindowRect(h, &mut place) }.ok()?;
        Some((id, Last { place, frame: visible_frame(h)?, zoomed: unsafe { IsZoomed(h) }.as_bool() }))
    };
    LAST.set(windows.filter_map(look).collect());
}

/// What Windows has written down of a window that was not seen before.
fn from_windows(h: HWND) -> Option<Last> {
    let mut there = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    unsafe { GetWindowPlacement(h, &mut there) }.ok()?;
    let r = there.rcNormalPosition;
    let list = monitors();
    let monitor = list.iter().find(|m| overlap(&m.rect, &r)).or(list.first())?;
    let work = crate::tiling::work_area(monitor);
    if there.flags.contains(WPF_RESTORETOMAXIMIZED) {
        return Some(Last { place: work, frame: work, zoomed: true });
    }
    // Those coordinates begin at the part of the monitor for windows.
    let (dx, dy) = (work.left - monitor.rect.left, work.top - monitor.rect.top);
    let place = RECT { left: r.left + dx, top: r.top + dy, right: r.right + dx, bottom: r.bottom + dy };
    Some(Last { place, frame: place, zoomed: false })
}

/// A window has just been minimized. Returns whether it waits here from now on: not if its program has hidden it, as
/// those that go to the bar do.
pub fn begin(h: HWND) -> bool {
    // By then its program has done all that it does when it is minimized.
    let answers = unsafe { SendMessageTimeoutW(h, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 150, None) }.0 != 0;
    if !answers || !unsafe { IsWindowVisible(h) }.as_bool() || !is_minimized(h) {
        return false;
    }
    let on_screen = |l: &Last| monitors().iter().any(|m| overlap(&m.rect, &l.place));
    let last = LAST.with_borrow(|all| all.get(&id(h)).copied()).filter(on_screen).or_else(|| from_windows(h));
    RESTING.with_borrow_mut(|all| all.extend(last.map(|l| (id(h), l))));
    last.is_some()
}

fn last(h: HWND) -> Option<Last> {
    RESTING.with_borrow(|all| all.get(&id(h)).copied()).filter(|_| is_minimized(h))
}

pub fn is_resting(h: HWND) -> bool {
    last(h).is_some()
}

/// Whether nothing is seen of a window, not even at the side.
pub fn is_down(h: HWND) -> bool {
    is_minimized(h) && !is_resting(h)
}

pub fn place_of(h: HWND) -> Option<RECT> {
    last(h).map(|l| l.place)
}

/// What is seen of a window, or would be.
pub fn frame_of(h: HWND) -> Option<RECT> {
    last(h).map(|l| l.frame).or_else(|| visible_frame(h))
}

pub fn is_zoomed(h: HWND) -> bool {
    last(h).map_or_else(|| unsafe { IsZoomed(h) }.as_bool(), |l| l.zoomed)
}

/// Somebody else has brought it back. Returns whether it was here.
pub fn has_gone(h: HWND) -> bool {
    !is_minimized(h) && RESTING.with_borrow_mut(|all| all.remove(&id(h))).is_some()
}

/// Brings it back to its place, without giving it the keyboard nor being seen on its way.
pub fn wake(h: HWND) {
    if RESTING.with_borrow_mut(|all| all.remove(&id(h))).is_none() {
        return;
    }
    we_move();
    let at_once = |on: bool| {
        let on = BOOL::from(on);
        let _ = unsafe { DwmSetWindowAttribute(h, DWMWA_TRANSITIONS_FORCEDISABLED, (&raw const on).cast(), size_of::<BOOL>() as u32) };
    };
    rustwin_core::ipc::wake_now(h);
    at_once(true);
    let deadline = Instant::now() + Duration::from_millis(250);
    let asked = unsafe { ShowWindowAsync(h, SW_SHOWNOACTIVATE) }.as_bool();
    while asked && is_minimized(h) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
    }
    at_once(false);
    wait_for_paint(h);
}

/// Until its program has painted it, so that it does not begin to move empty. Those that do not paint in the way of Windows
/// take a frame or two, which cannot be known.
fn wait_for_paint(h: HWND) {
    unsafe extern "system" fn look(h: HWND, missing: LPARAM) -> BOOL {
        unsafe {
            if IsWindowVisible(h).as_bool() && GetUpdateRect(h, None, false).as_bool() {
                *(missing.0 as *mut bool) = true;
            }
        }
        true.into()
    }
    let deadline = Instant::now() + Duration::from_millis(160);
    loop {
        let _ = unsafe { DwmFlush() };
        let mut missing = unsafe { GetUpdateRect(h, None, false) }.as_bool();
        let _ = unsafe { EnumChildWindows(Some(h), Some(look), LPARAM(&raw mut missing as isize)) };
        if !missing || Instant::now() > deadline {
            break;
        }
    }
    let _ = unsafe { DwmFlush() };
}

/// Forgets those that are not there any more.
pub fn tidy() {
    RESTING.with_borrow_mut(|all| all.retain(|id, _| unsafe { IsWindowVisible(hwnd(*id)) }.as_bool() && is_minimized(hwnd(*id))));
}

/// Without stage mode they are windows that are minimized, as any other.
pub fn clear() {
    RESTING.set(HashMap::new());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows_now::rect_of;
    use rustwin_core::win::{create_window, register_class};
    use windows::Win32::Foundation::LRESULT;
    use windows::core::w;

    unsafe extern "system" fn plain(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(h, msg, w, l) }
    }

    #[test]
    fn a_minimized_window_is_taken_as_if_it_was_still_there() {
        // Out of every screen, for nobody to see it.
        let place = RECT { left: 300, top: 9000, right: 900, bottom: 9400 };
        register_class(w!("RustWin.Test.Resting"), WNDCLASS_STYLES(0), Some(plain));
        let h = create_window(w!("RustWin.Test.Resting"), "", WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_OVERLAPPEDWINDOW, place, None).unwrap();
        let _ = unsafe { ShowWindow(h, SW_SHOWNOACTIVATE) };
        remember([id(h)].into_iter());
        let _ = unsafe { ShowWindow(h, SW_SHOWMINNOACTIVE) };
        assert!(is_down(h) && !is_resting(h) && rect_of(h) != place);
        RESTING.with_borrow_mut(|all| all.insert(id(h), LAST.with_borrow(|l| l[&id(h)])));
        assert!(is_resting(h) && !is_down(h) && rect_of(h) == place && !is_zoomed(h));
        assert!(frame_of(h).is_some_and(|f| overlap(&f, &place)));
        // While it stays minimized what was known of it is not lost.
        remember([id(h)].into_iter());
        assert!(LAST.with_borrow(|l| l[&id(h)].place) == place);
        // And once somebody restores it, it is where Windows says.
        let _ = unsafe { ShowWindow(h, SW_SHOWNOACTIVATE) };
        assert!(!is_resting(h) && has_gone(h) && !has_gone(h));
        let _ = unsafe { ShowWindow(h, SW_SHOWMINNOACTIVE) };
        assert!(is_down(h));
        let _ = unsafe { DestroyWindow(h) };
        tidy();
    }
}
