//! In tiling mode, with its keys held, the mouse takes a window by any part of it: the left button moves it and the right
//! one changes its size. The wheel goes to the desktop beside.
//!
//! The mouse only goes through here while those keys are down, and in a thread that does nothing else: whoever listens to it
//! makes everybody wait. The keyboard does too, if Windows keeps some of the keys of this mode for itself: it does not give
//! its own key with the arrows to anybody.

use rustwin_core::log;
use rustwin_core::shortcuts::{self, Chord};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// To who owns this. `wParam`: 1 for the left button, 2 for the right one. `lParam`: the window.
pub const MSG_TAKE: u32 = WM_APP + 30;
/// The button is not down any more.
pub const MSG_LEAVE: u32 = WM_APP + 31;
/// The wheel. `wParam`: 1 towards the user. `lParam`: 1 if it is for the windows of a group.
pub const MSG_WHEEL: u32 = WM_APP + 32;

/// Those that can be taken, by their handles.
static WINDOWS: Mutex<Vec<isize>> = Mutex::new(Vec::new());
static OWNER: AtomicIsize = AtomicIsize::new(0);
static THREAD: AtomicU32 = AtomicU32::new(0);
/// Control and Option count too, which Windows sees as Ctrl and the left Alt.
static MAC: AtomicBool = AtomicBool::new(false);
/// The button that has something.
static BUTTON: AtomicU32 = AtomicU32::new(0);

/// Keys that could not be registered, with the number that they would have.
#[derive(Clone, Copy)]
pub struct Key {
    pub chord: Chord,
    pub number: i32,
    pub repeats: bool,
}
static KEYS: Mutex<Vec<Key>> = Mutex::new(Vec::new());
static LISTENS: AtomicBool = AtomicBool::new(false);
/// The last one that was taken, until it is let go.
static TAKEN: AtomicU32 = AtomicU32::new(0);

fn is_down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(key.0 as i32) < 0 }
}

/// Whether the keys of tiling mode are held.
pub fn is_held() -> bool {
    let windows = is_down(VK_LWIN) || is_down(VK_RWIN);
    windows || MAC.load(Relaxed) && is_down(VK_CONTROL) && is_down(VK_LMENU) && !is_down(VK_RMENU)
}

/// Whether the left button has a window taken with those keys, which nobody else knows.
pub fn holds() -> bool {
    BUTTON.load(Relaxed) == 1
}

/// Says which windows can be taken now.
pub fn know(windows: Vec<isize>) {
    *WINDOWS.lock().unwrap() = windows;
}

/// Takes some keys from Windows. Whoever owns this gets them as `WM_HOTKEY`, like the others.
pub fn take_keys(keys: Vec<Key>) {
    LISTENS.store(!keys.is_empty(), Relaxed);
    *KEYS.lock().unwrap() = keys;
}

pub fn use_mac_keys(on: bool) {
    MAC.store(on, Relaxed);
}

pub fn start(owner: HWND) {
    OWNER.store(owner.0 as isize, Relaxed);
    if THREAD.load(Relaxed) != 0 {
        return;
    }
    std::thread::spawn(|| unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        THREAD.store(GetCurrentThreadId(), Relaxed);
        SetTimer(None, 0, 30, None);
        let mut hook: Option<HHOOK> = None;
        let mut keys: Option<HHOOK> = None;
        let mut msg = MSG::default();
        let module = GetModuleHandleW(None).ok().map(Into::into);
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message != WM_TIMER {
                continue;
            }
            let wanted = is_held() || BUTTON.load(Relaxed) != 0;
            if wanted && hook.is_none() {
                hook = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), module, 0).inspect_err(|e| log!("mouse of the tiles: {e}")).ok();
            } else if !wanted && let Some(hook) = hook.take() {
                let _ = UnhookWindowsHookEx(hook);
            }
            let wanted = LISTENS.load(Relaxed);
            if wanted && keys.is_none() {
                keys = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), module, 0).inspect_err(|e| log!("keys of the tiles: {e}")).ok();
            } else if !wanted && let Some(hook) = keys.take() {
                let _ = UnhookWindowsHookEx(hook);
            }
        }
        for hook in hook.into_iter().chain(keys) {
            let _ = UnhookWindowsHookEx(hook);
        }
    });
}

pub fn stop() {
    let thread = THREAD.swap(0, Relaxed);
    BUTTON.store(0, Relaxed);
    take_keys(Vec::new());
    if thread != 0 {
        let _ = unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

/// Windows did not see the click, and would take its key for one pressed on its own. A key that means nothing tells it
/// otherwise.
fn excuse() {
    const NOTHING: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);
    let press = |flags| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: NOTHING, dwFlags: flags, ..Default::default() } } };
    unsafe { SendInput(&[press(KEYBD_EVENT_FLAGS(0)), press(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32) };
}

unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let pass = || CallNextHookEx(None, code, w, l);
        if code != HC_ACTION as i32 {
            return pass();
        }
        let key = (*(l.0 as *const KBDLLHOOKSTRUCT)).vkCode;
        if matches!(w.0 as u32, WM_KEYUP | WM_SYSKEYUP) {
            return if TAKEN.compare_exchange(key, 0, Relaxed, Relaxed).is_ok() { LRESULT(1) } else { pass() };
        }
        let held = [
            (shortcuts::WIN, is_down(VK_LWIN) || is_down(VK_RWIN)),
            (shortcuts::CTRL, is_down(VK_CONTROL)),
            (shortcuts::ALT, is_down(VK_MENU)),
            (shortcuts::SHIFT, is_down(VK_SHIFT)),
        ];
        let mods = held.into_iter().filter(|(_, down)| *down).fold(0, |mods, (bit, _)| mods | bit);
        if mods == 0 {
            return pass();
        }
        let found = KEYS.try_lock().ok().and_then(|all| all.iter().find(|k| k.chord.mods == mods && shortcuts::here(k.chord.key) as u32 == key).copied());
        let Some(found) = found else { return pass() };
        let again = TAKEN.swap(key, Relaxed) == key;
        if !again || found.repeats {
            let _ = PostMessageW(Some(HWND(OWNER.load(Relaxed) as *mut _)), WM_HOTKEY, WPARAM(found.number as usize), LPARAM(0));
        }
        if !again {
            excuse();
        }
        LRESULT(1)
    }
}

unsafe extern "system" fn on_mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let pass = || CallNextHookEx(None, code, w, l);
        if code != HC_ACTION as i32 {
            return pass();
        }
        let event = &*(l.0 as *const MSLLHOOKSTRUCT);
        let post = |msg: u32, w: usize, l: isize| drop(PostMessageW(Some(HWND(OWNER.load(Relaxed) as *mut _)), msg, WPARAM(w), LPARAM(l)));
        match w.0 as u32 {
            what @ (WM_LBUTTONDOWN | WM_RBUTTONDOWN) if BUTTON.load(Relaxed) == 0 && is_held() => {
                let root = GetAncestor(WindowFromPoint(event.pt), GA_ROOTOWNER).0 as isize;
                // Whoever has the list is changing it: this click is for the program.
                if !WINDOWS.try_lock().is_ok_and(|all| all.contains(&root)) {
                    return pass();
                }
                let button = if what == WM_LBUTTONDOWN { 1 } else { 2 };
                BUTTON.store(button, Relaxed);
                post(MSG_TAKE, button as usize, root);
                excuse();
                LRESULT(1)
            }
            what @ (WM_LBUTTONUP | WM_RBUTTONUP) if BUTTON.load(Relaxed) == if what == WM_LBUTTONUP { 1 } else { 2 } => {
                BUTTON.store(0, Relaxed);
                post(MSG_LEAVE, 0, 0);
                LRESULT(1)
            }
            WM_MOUSEWHEEL if is_held() => {
                // What Omarchy calls Alt: with the keys of a Mac it is Cmd, which Windows sees as Ctrl.
                let second = (is_down(VK_LWIN) || is_down(VK_RWIN)) && is_down(VK_MENU);
                post(MSG_WHEEL, usize::from((event.mouseData >> 16) as i16 <= 0), isize::from(second));
                excuse();
                LRESULT(1)
            }
            _ => pass(),
        }
    }
}
