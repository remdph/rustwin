//! Windows that come and go little by little.
//!
//! It happens in a thread of its own, at the pace of the screen: the window goes on listening meanwhile.

use crate::anim::Spring;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{COLORREF, HANDLE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, w};

/// How fast one comes: about a quarter of a second. It leaves a little faster.
const COMES: f32 = 22.0;
const LEAVES: f32 = 30.0;

/// The last movement of each window. An older one stops as soon as there is another.
static TURNS: Mutex<Option<HashMap<isize, u64>>> = Mutex::new(None);

fn take_turn(hwnd: HWND) -> u64 {
    let mut turns = TURNS.lock().unwrap();
    let turns = turns.get_or_insert_default();
    let next = turns.values().max().map_or(1, |n| n + 1);
    turns.insert(hwnd.0 as isize, next);
    next
}

fn is_turn(hwnd: HWND, turn: u64) -> bool {
    TURNS.lock().unwrap().as_ref().and_then(|t| t.get(&(hwnd.0 as isize))) == Some(&turn)
}

fn end_turn(hwnd: HWND, turn: u64) -> bool {
    let mut turns = TURNS.lock().unwrap();
    let mine = turns.as_ref().and_then(|t| t.get(&(hwnd.0 as isize))) == Some(&turn);
    if mine && let Some(turns) = turns.as_mut() {
        turns.remove(&(hwnd.0 as isize));
    }
    mine
}

/// What a window has while it leaves. Other programs can see it.
const LEAVING: PCWSTR = w!("RustWin.Leaving");

/// Waits until the windows of RustWin that are leaving are gone, whatever program they belong to. It is for who is about
/// to take a picture of the screen, which may have been asked for from one of them.
pub fn wait_for_those_leaving() {
    const MOST: Duration = Duration::from_millis(600);
    unsafe extern "system" fn look(hwnd: HWND, found: LPARAM) -> BOOL {
        unsafe {
            let leaves = IsWindowVisible(hwnd).as_bool() && !GetPropW(hwnd, LEAVING).is_invalid();
            if leaves {
                *(found.0 as *mut bool) = true;
            }
            (!leaves).into()
        }
    }
    let start = Instant::now();
    let mut waited = false;
    while start.elapsed() < MOST {
        let mut found = false;
        let _ = unsafe { EnumWindows(Some(look), LPARAM(&raw mut found as isize)) };
        if !found {
            break;
        }
        waited = true;
        let _ = unsafe { DwmFlush() };
    }
    if waited {
        // Hidden is not yet gone from the screen.
        for _ in 0..2 {
            let _ = unsafe { DwmFlush() };
        }
    }
}

/// `deaf` lets the mouse through.
fn see_through(hwnd: HWND, deaf: bool) {
    unsafe {
        let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32) | WS_EX_LAYERED;
        let ex = if deaf { ex | WS_EX_TRANSPARENT } else { ex & !WS_EX_TRANSPARENT };
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex.0 as isize);
    }
}

fn set(hwnd: HWND, much: f32) -> bool {
    crate::shadow::fade(hwnd, much);
    unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), (much.clamp(0.0, 1.0) * 255.0).round() as u8, LWA_ALPHA) }.is_ok()
}

/// For who moves a window on its own: how much of it is seen, from 0 to 1.
pub fn hold(hwnd: HWND, much: f32) {
    see_through(hwnd, false);
    set(hwnd, much);
}

/// For who only shows something over the windows: whether the mouse goes through it, to what is behind.
pub fn let_through(hwnd: HWND, on: bool) {
    see_through(hwnd, on);
    set(hwnd, 1.0);
}

/// Whether the user has asked Windows for fewer animations.
pub fn wanted() -> bool {
    let mut on = BOOL(1);
    let _ = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    on.as_bool()
}

/// For a window that is ready but not shown yet: it will come from nothing, and from a little aside. Show it right after.
pub fn appear(hwnd: HWND, aside: (i32, i32)) {
    if wanted() {
        return come(hwnd, aside);
    }
    take_turn(hwnd);
    let _ = unsafe { RemovePropW(hwnd, LEAVING) };
    see_through(hwnd, false);
    set(hwnd, 1.0);
}

/// The same, also when Windows has its animations off: for what makes no sense without moving.
pub fn come(hwnd: HWND, aside: (i32, i32)) {
    let turn = take_turn(hwnd);
    let _ = unsafe { RemovePropW(hwnd, LEAVING) };
    see_through(hwnd, false);
    // One that was still leaving comes back from where it is.
    let from = if unsafe { IsWindowVisible(hwnd) }.as_bool() { seen(hwnd) } else { 0.0 };
    set(hwnd, from);
    let mut place = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd, &mut place) };
    let move_to = move |hwnd: HWND, far: f32| {
        let at = |to: i32, aside: i32| to + (aside as f32 * far).round() as i32;
        let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        let _ = unsafe { SetWindowPos(hwnd, None, at(place.left, aside.0), at(place.top, aside.1), 0, 0, flags) };
    };
    if aside != (0, 0) {
        move_to(hwnd, 1.0);
    }
    let raw = hwnd.0 as isize;
    std::thread::spawn(move || {
        let hwnd = HWND(raw as *mut _);
        let mut there = Spring::at(from);
        let mut last = Instant::now();
        while there != Spring::at(1.0) {
            let _ = unsafe { DwmFlush() };
            there.go(1.0, last.elapsed().as_secs_f32().min(0.034), COMES, 0.004);
            last = Instant::now();
            if !is_turn(hwnd, turn) || !set(hwnd, there.value) {
                return;
            }
            if aside != (0, 0) {
                move_to(hwnd, 1.0 - there.value);
            }
        }
        end_turn(hwnd, turn);
    });
}

/// Where each window that glides is going.
static GOES: Mutex<Option<HashMap<isize, (i32, i32)>>> = Mutex::new(None);

/// Takes a window to a place little by little. One that is on its way goes to the new one from where it is.
pub fn glide(hwnd: HWND, to: (i32, i32)) {
    let raw = hwnd.0 as isize;
    if GOES.lock().unwrap().get_or_insert_default().insert(raw, to).is_some() {
        return;
    }
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd, &mut r) };
    std::thread::spawn(move || {
        let hwnd = HWND(raw as *mut _);
        let (mut x, mut y, mut last) = (Spring::at(r.left as f32), Spring::at(r.top as f32), Instant::now());
        loop {
            let _ = unsafe { DwmFlush() };
            // Somebody else takes it from here.
            let Some(to) = GOES.lock().unwrap().as_ref().and_then(|g| g.get(&raw).copied()) else { return };
            let elapsed = last.elapsed().as_secs_f32().min(0.034);
            last = Instant::now();
            x.go(to.0 as f32, elapsed, COMES, 0.4);
            y.go(to.1 as f32, elapsed, COMES, 0.4);
            let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
            let moved = unsafe { SetWindowPos(hwnd, None, x.value.round() as i32, y.value.round() as i32, 0, 0, flags) };
            let mut goes = GOES.lock().unwrap();
            let Some(goes) = goes.as_mut() else { return };
            let there = goes.get(&raw) == Some(&to) && x == Spring::at(to.0 as f32) && y == Spring::at(to.1 as f32);
            if there || moved.is_err() {
                goes.remove(&raw);
                return;
            }
        }
    });
}

/// It stays where it is, as when the user takes it.
pub fn stay(hwnd: HWND) {
    if let Some(goes) = GOES.lock().unwrap().as_mut() {
        goes.remove(&(hwnd.0 as isize));
    }
}

/// How much of it is seen now.
fn seen(hwnd: HWND) -> f32 {
    let (mut alpha, mut flags) = (255u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
    let known = unsafe { GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)) }.is_ok() && flags.contains(LWA_ALPHA);
    if known { alpha as f32 / 255.0 } else { 1.0 }
}

/// Fades a window that no longer listens to the mouse, and then does something with it, unless it has come back.
fn leave(hwnd: HWND, end: impl FnOnce(HWND) + Send + 'static) {
    let from = seen(hwnd);
    let turn = take_turn(hwnd);
    let _ = unsafe { SetPropW(hwnd, LEAVING, Some(HANDLE(std::ptr::dangling_mut()))) };
    see_through(hwnd, true);
    set(hwnd, from);
    let raw = hwnd.0 as isize;
    std::thread::spawn(move || {
        let hwnd = HWND(raw as *mut _);
        let mut there = Spring::at(from);
        let mut last = Instant::now();
        while there.value > 0.01 {
            let _ = unsafe { DwmFlush() };
            there.go(0.0, last.elapsed().as_secs_f32().min(0.034), LEAVES, 0.004);
            last = Instant::now();
            if !is_turn(hwnd, turn) || !set(hwnd, there.value) {
                break;
            }
        }
        if end_turn(hwnd, turn) {
            end(hwnd);
        }
    });
}

fn at_once(hwnd: HWND) -> bool {
    !unsafe { IsWindowVisible(hwnd) }.as_bool() || !wanted()
}

/// Instead of destroying a window: it fades, and then goes. Its procedure has to let `WM_CLOSE` through.
pub fn vanish(hwnd: HWND) {
    if at_once(hwnd) {
        let _ = unsafe { DestroyWindow(hwnd) };
        return;
    }
    leave(hwnd, |hwnd| {
        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    });
}

/// For one that came with [`come`].
pub fn go(hwnd: HWND) {
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        let _ = unsafe { DestroyWindow(hwnd) };
        return;
    }
    leave(hwnd, |hwnd| {
        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    });
}

/// Instead of hiding a window that will be used again.
pub fn recede(hwnd: HWND) {
    if at_once(hwnd) {
        let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        return;
    }
    leave(hwnd, |hwnd| {
        let _ = unsafe { ShowWindowAsync(hwnd, SW_HIDE) };
    });
}
