//! The buttons of a controller that are not for the game: that of Xbox and that of captures.
//!
//! In Windows they are for its game bar, which cannot live without Explorer. Here they are for that of RustWin. Windows has
//! a service that says when they are pressed, and with some controllers, such as those of Xbox by Bluetooth, it says
//! nothing. So the controller is asked too, and the first one that tells counts.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::Thread;
use std::time::{Duration, Instant};
use rustwin_core::log;
use rustwin_core::reg::{self, HKCU};
use windows::Win32::Foundation::{ERROR_SUCCESS, HMODULE, HWND, LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{HRESULT, IUnknown, Interface, PCSTR, interface, s, w};

/// What to open.
pub const XBOX: &str = "Microsoft.GamingApp_8wekyb3d8bbwe!Microsoft.Xbox.App";

const GUIDE: u32 = 1;
const SHARE: u32 = 2;

/// What has happened, as it arrives in `wParam`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(usize)]
pub enum Button {
    Xbox = 1,
    /// That of captures is down, and it is up again.
    Share = 2,
    ShareUp = 3,
}

impl Button {
    pub fn from_wparam(w: WPARAM) -> Option<Self> {
        [Self::Xbox, Self::Share, Self::ShareUp].into_iter().find(|b| *b as usize == w.0)
    }
}

type Pressed = unsafe extern "system" fn(token: u64, context: *mut c_void, device: *mut c_void, time: u64, now: u32, before: u32);

/// The part of Windows for controllers. Only what is used is described; the rest is there for the order.
#[interface("11be2a7e-4254-445a-9c09-ffc40f006918")]
unsafe trait IGameInput: IUnknown {
    fn now(&self) -> u64;
    fn current(&self) -> HRESULT;
    fn next(&self) -> HRESULT;
    fn previous(&self) -> HRESULT;
    fn temporal(&self) -> HRESULT;
    fn on_reading(&self) -> HRESULT;
    fn on_device(&self) -> HRESULT;
    fn on_button(&self, device: *mut c_void, which: u32, context: *mut c_void, pressed: Pressed, token: *mut u64) -> HRESULT;
    fn on_layout(&self) -> HRESULT;
    fn stop(&self, token: u64);
    fn forget(&self, token: u64, wait: u64) -> bool;
}

/// Who hears about it, and the message.
static TARGET: AtomicIsize = AtomicIsize::new(0);
static MESSAGE: AtomicIsize = AtomicIsize::new(0);
/// The thread that listens, and what tells it to stop.
static WORK: Mutex<Option<(Thread, Arc<AtomicBool>)>> = Mutex::new(None);

fn tell(what: Button) {
    let target = TARGET.load(Relaxed);
    if target != 0 {
        let _ = unsafe { PostMessageW(Some(HWND(target as *mut _)), MESSAGE.load(Relaxed) as u32, WPARAM(what as usize), LPARAM(0)) };
    }
}

/// Who has said that a button is pressed.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    Service,
    Asked,
}

/// Both may say the same, one a little after the other.
const TOGETHER: Duration = Duration::from_millis(400);

#[derive(Default)]
struct Last(Option<(Source, Instant)>);

impl Last {
    /// Whether what one says is new.
    fn is_new(&mut self, from: Source, at: Instant) -> bool {
        if self.0.is_some_and(|(who, when)| who != from && at.saturating_duration_since(when) < TOGETHER) {
            return false;
        }
        self.0 = Some((from, at));
        true
    }
}

fn hear(from: Source, what: Button) {
    static XBOX: Mutex<Last> = Mutex::new(Last(None));
    if what != Button::Xbox || XBOX.lock().unwrap_or_else(|e| e.into_inner()).is_new(from, Instant::now()) {
        tell(what);
    }
}

unsafe extern "system" fn pressed(_: u64, _: *mut c_void, _: *mut c_void, _: u64, now: u32, before: u32) {
    went(now, before).into_iter().flatten().for_each(|b| hear(Source::Service, b));
}

/// What has changed from one moment to another.
fn went(now: u32, before: u32) -> [Option<Button>; 2] {
    let new = now ^ before;
    [(new & now & GUIDE != 0).then_some(Button::Xbox), (new & SHARE != 0).then_some(if now & SHARE != 0 { Button::Share } else { Button::ShareUp })]
}

fn library(name: windows::core::PCWSTR) -> Option<HMODULE> {
    unsafe { LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok()
}

fn listen() -> Option<(IGameInput, u64)> {
    unsafe {
        let create = GetProcAddress(library(w!("GameInput.dll"))?, s!("GameInputCreate"))?;
        let create: unsafe extern "system" fn(*mut *mut c_void) -> HRESULT = std::mem::transmute(create);
        let mut raw = std::ptr::null_mut();
        create(&mut raw).ok().inspect_err(|e| log!("controllers: {e}")).ok()?;
        // Later versions hand over something else, and answer for this one when asked.
        let input: IGameInput = IUnknown::from_raw(raw).cast().inspect_err(|e| log!("controllers: {e}")).ok()?;
        let mut token = 0;
        // A version that only knew the first one would not take both.
        let mut hear = |which| input.on_button(std::ptr::null_mut(), which, std::ptr::null_mut(), pressed, &mut token).ok();
        hear(GUIDE | SHARE).or_else(|_| hear(GUIDE)).inspect_err(|e| log!("controllers: {e}")).ok()?;
        Some((input, token))
    }
}

/// The controller is asked, and only while there is one. It says nothing of the button for captures.
fn ask(stop: &AtomicBool) {
    #[repr(C)]
    #[derive(Default)]
    struct State {
        packet: u32,
        buttons: u16,
        rest: [u8; 10],
        more: u32,
    }
    const BUTTON: u16 = 0x400;
    // The one that knows about this button has a number and no name.
    const NUMBER: usize = 100;
    let Some(read) = library(w!("XInput1_4.dll")).and_then(|l| unsafe { GetProcAddress(l, PCSTR(NUMBER as *const u8)) }) else { return };
    let read: unsafe extern "system" fn(u32, *mut State) -> u32 = unsafe { std::mem::transmute(read) };
    let mut before = false;
    while !stop.load(Relaxed) {
        let (mut any, mut down) = (false, false);
        for i in 0..4 {
            let mut state = State::default();
            if unsafe { read(i, &mut state) } == ERROR_SUCCESS.0 {
                any = true;
                down |= state.buttons & BUTTON != 0;
            }
        }
        if down && !before {
            hear(Source::Asked, Button::Xbox);
        }
        before = down;
        std::thread::park_timeout(Duration::from_millis(if any { 30 } else { 3000 }));
    }
}

/// `message` arrives to the window with each [`Button`]. It listens in a thread of its own: Windows has to start
/// a service for it, and the desktop does not wait.
pub fn start(target: HWND, message: u32) {
    TARGET.store(target.0 as isize, Relaxed);
    MESSAGE.store(message as isize, Relaxed);
    let mut work = WORK.lock().unwrap();
    if work.is_some() {
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let seen = stop.clone();
    let thread = std::thread::spawn(move || {
        let service = listen();
        ask(&seen);
        // Where it cannot be asked.
        while !seen.load(Relaxed) {
            std::thread::park();
        }
        if let Some((input, token)) = service {
            unsafe { input.forget(token, 500) };
        }
    });
    *work = Some((thread.thread().clone(), stop));
}

pub fn stop() {
    TARGET.store(0, Relaxed);
    if let Some((thread, stop)) = WORK.lock().unwrap().take() {
        stop.store(true, Relaxed);
        thread.unpark();
    }
}

/// Whether the user has told Windows that this button is for something else, such as Steam.
pub fn is_taken() -> bool {
    reg::dword(HKCU, r"Software\Microsoft\GameBar", "UseNexusForGameBarEnabled") == Some(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_two_say_at_once_counts_once() {
        let (mut last, start) = (Last::default(), Instant::now());
        let mut says = |from, ms: u64| last.is_new(from, start + Duration::from_millis(ms));
        assert_eq!((says(Source::Asked, 0), says(Source::Service, 20), says(Source::Asked, 200)), (true, false, true));
        // Each one on its own, as quickly as the user wants.
        assert_eq!((says(Source::Asked, 300), says(Source::Service, 900), says(Source::Asked, 930)), (true, true, false));
    }

    #[test]
    fn each_button_is_heard_once() {
        assert_eq!((went(GUIDE, 0), went(GUIDE, GUIDE), went(0, GUIDE)), ([Some(Button::Xbox), None], [None, None], [None, None]));
        assert_eq!((went(SHARE, 0), went(SHARE, SHARE), went(0, SHARE)), ([None, Some(Button::Share)], [None, None], [None, Some(Button::ShareUp)]));
        assert_eq!(went(GUIDE | SHARE, SHARE), [Some(Button::Xbox), None]);
        assert_eq!((Button::from_wparam(WPARAM(3)), Button::from_wparam(WPARAM(0))), (Some(Button::ShareUp), None));
    }

    #[test]
    #[ignore = "asks the service for controllers"]
    fn windows_says_when_the_button_is_pressed() {
        let (input, token) = listen().expect("this Windows has it");
        assert!(token != 0 && unsafe { input.now() } > 0);
        assert!(unsafe { input.forget(token, 500) });
        // And it can be started and stopped as many times as the user likes.
        for _ in 0..3 {
            start(HWND::default(), 1);
            start(HWND::default(), 1);
            stop();
        }
        assert!(WORK.lock().unwrap().is_none());
    }
}
