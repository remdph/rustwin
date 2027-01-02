//! Scrolling in another screen while a game has its own.
//!
//! Windows gives the wheel to the window under the mouse. Games do not wait for it: they read the mouse on their own, and
//! get it wherever it is for as long as they are in front. So whoever scrolls a conversation in the other screen moves the
//! game too, and nobody can keep it from the game: one that takes the wheel for itself only takes it from the window under
//! the mouse. What a game does not get is what happens while it is not in front. So the window that is scrolled takes the
//! front, as with a click, and the game has it again as soon as the mouse is back.
//!
//! Nothing listens to the mouse while it is in the game, which would make it slower. A game that runs as administrator
//! keeps all this from normal programs, and is for the supervisor.

use crate::tasks;
use crate::win::{class_name, create_window, is_administrator_window, process_path, reaches_everything, register_class, window_pid};
use crate::{ipc, log};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::PtInRect;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::Input::*;
use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const CLASS: PCWSTR = w!("RustWin.Wheel");
/// How often it looks, in milliseconds: for a game, and for the mouse once there is one.
const SELDOM: u32 = 1000;
const OFTEN: u32 = 100;
/// What the change of window takes to settle: until then nothing that is seen is of the user.
const SETTLES: Duration = Duration::from_millis(300);
/// A game that is minimized when it loses the front does it in less than this.
const HIDES: Duration = Duration::from_millis(1500);
/// How long the mouse has been still when it is really over what it scrolls.
const STILL: Duration = Duration::from_millis(300);
/// What the clocks of the mouse and of Windows may differ, in milliseconds.
const SLACK: u32 = 60;

/// They fill the screen with something that is not a game.
const PLAYERS: [&str; 18] = [
    "chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "opera.exe", "vivaldi.exe", "zen.exe", "arc.exe", "vlc.exe", "mpc-hc64.exe", "mpv.exe", "potplayermini64.exe", "powerpnt.exe",
    "netflix.exe", "spotify.exe", "code.exe", "mstsc.exe", "vmware.exe",
];

/// Whether a program that fills the screen may be a game, by its name in lower case.
pub fn may_be_game(program: &str) -> bool {
    !PLAYERS.contains(&program)
}

/// A game that is not in front for a while.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Loan {
    game: isize,
    to: isize,
    since: Instant,
}

/// What is known when looking at a loan.
struct Now {
    front: isize,
    /// The window under the mouse.
    under: isize,
    /// A click or a key in the window that has the front.
    used: bool,
    minimized: bool,
}

#[derive(Debug, PartialEq)]
enum Turn {
    Wait,
    /// The user is working there, or has gone somewhere else: as always in Windows.
    Forget,
    GiveBack,
    /// It does not stand losing the front.
    Restore,
}

fn turn(loan: &Loan, now: &Now, time: Instant) -> Turn {
    let age = time - loan.since;
    if now.minimized {
        return if age < HIDES { Turn::Restore } else { Turn::Forget };
    }
    if age < SETTLES {
        return Turn::Wait;
    }
    match () {
        _ if now.front != loan.to || now.used => Turn::Forget,
        _ if now.under == loan.game => Turn::GiveBack,
        _ => Turn::Wait,
    }
}

/// How the mouse is in the other screen.
struct Hand {
    /// It was not seen over the game: the game moves the view with it, and it may have left without the user knowing.
    hidden: bool,
    still: Duration,
    /// How many times the wheel has turned since it stopped.
    turns: u32,
}

/// Whether whoever turns the wheel looks at what is under the mouse.
fn is_meant(hand: &Hand) -> bool {
    !hand.hidden || hand.still >= STILL && hand.turns >= 2
}

/// Whether the keyboard was used after the mouse. `moved`: the last time of the mouse, `last`: that of anything.
fn is_key(last: u32, moved: u32) -> bool {
    let after = last.wrapping_sub(moved);
    after > SLACK && after < u32::MAX / 2
}

#[derive(Default)]
struct Wheel {
    hwnd: Cell<HWND>,
    /// Those of administrator, and only them.
    raised: bool,
    pace: Cell<u32>,
    listens: Cell<bool>,
    hidden: Cell<bool>,
    moved: Cell<Option<Instant>>,
    turns: Cell<u32>,
    loan: Cell<Option<Loan>>,
    /// The last time of the mouse, as Windows counts it, and whether a button was pressed since the loan.
    heard: Cell<u32>,
    pressed: Cell<bool>,
    /// The programs that were minimized for it.
    shy: RefCell<HashSet<String>>,
}

thread_local! {
    static WHEEL: RefCell<Option<Wheel>> = const { RefCell::new(None) };
}

fn hwnd(id: isize) -> HWND {
    HWND(id as *mut _)
}

/// The window that owns another one.
fn root(window: HWND) -> HWND {
    unsafe { GetAncestor(window, GA_ROOTOWNER) }
}

fn program(window: HWND) -> String {
    process_path(window_pid(window)).and_then(|p| Some(p.file_name()?.to_string_lossy().to_lowercase())).unwrap_or_default()
}

fn mouse() -> POINT {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    p
}

fn is_seen() -> bool {
    let mut info = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
    unsafe { GetCursorInfo(&mut info) }.is_ok() && info.flags == CURSOR_SHOWING
}

/// With a key down the user is playing, and it would be written in the other window.
fn holds_a_key() -> bool {
    (0x08..0xFF).any(|key| unsafe { GetAsyncKeyState(key) } < 0)
}

fn last_input() -> u32 {
    let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, ..Default::default() };
    let _ = unsafe { GetLastInputInfo(&mut info) };
    info.dwTime
}

impl Wheel {
    /// The one in front, if it is a game that fills its screen and it is for this program.
    fn game(&self) -> Option<(HWND, RECT)> {
        let front = root(unsafe { GetForegroundWindow() });
        let screen = pretended(front).or_else(|| tasks::fills(front))?;
        let ours = front == unsafe { GetShellWindow() } || class_name(front).starts_with("RustWin.");
        let mine = is_administrator_window(front) == self.raised || !self.raised && reaches_everything();
        (!ours && mine && may_be_game(&program(front))).then_some((front, screen))
    }

    fn set_pace(&self, pace: u32) {
        if self.pace.replace(pace) != pace {
            unsafe { SetTimer(Some(self.hwnd.get()), 1, pace, None) };
        }
    }

    /// Hears the mouse wherever it is. It is told once Windows has moved it, so it does not make anybody wait.
    fn listen(&self, on: bool) {
        if self.listens.replace(on) == on {
            return;
        }
        let flags = if on { RIDEV_INPUTSINK } else { RIDEV_REMOVE };
        let device = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: flags, hwndTarget: if on { self.hwnd.get() } else { HWND::default() } };
        if let Err(e) = unsafe { RegisterRawInputDevices(&[device], size_of::<RAWINPUTDEVICE>() as u32) } {
            log!("the wheel: {e}");
        }
        self.moved.set(Some(Instant::now()));
        self.turns.set(0);
    }

    fn look(&self) {
        // With only one there is nowhere else to scroll, and in Explorer all is as Windows does it.
        let many = unsafe { GetSystemMetrics(SM_CMONITORS) } > 1 || cfg!(test);
        if !many || ipc::find(ipc::DESKTOP_CLASS).is_none() && !cfg!(test) {
            self.loan.set(None);
            self.listen(false);
            return self.set_pace(SELDOM);
        }
        if self.loan.get().is_some() {
            return self.look_at_loan();
        }
        let Some((_, screen)) = self.game() else {
            self.listen(false);
            return self.set_pace(SELDOM);
        };
        self.set_pace(OFTEN);
        let inside = unsafe { PtInRect(&screen, mouse()) }.as_bool();
        if inside {
            self.hidden.set(!is_seen());
        }
        self.listen(!inside);
    }

    fn look_at_loan(&self) {
        let Some(loan) = self.loan.get() else { return };
        let game = hwnd(loan.game);
        if !unsafe { IsWindow(Some(game)) }.as_bool() {
            return self.loan.set(None);
        }
        let now = Now {
            front: root(unsafe { GetForegroundWindow() }).0 as isize,
            under: root(unsafe { WindowFromPoint(mouse()) }).0 as isize,
            used: self.pressed.get() || is_key(last_input(), self.heard.get()),
            minimized: tasks::is_minimized(game),
        };
        match turn(&loan, &now, Instant::now()) {
            Turn::Wait => {
                // What came while it settled is not of the user.
                if loan.since.elapsed() < SETTLES {
                    self.heard.set(unsafe { GetTickCount() });
                }
            }
            Turn::Forget => {
                self.loan.set(None);
                if now.front == loan.game && !now.used {
                    log!("the wheel: {} did not take the front", program(hwnd(loan.to)));
                }
            }
            Turn::GiveBack => {
                self.loan.set(None);
                tasks::take_foreground(game);
            }
            Turn::Restore => {
                self.loan.set(None);
                log!("the wheel: {} hides when it is not in front, and will be left alone", program(game));
                self.shy.borrow_mut().insert(program(game));
                tasks::focus(game);
            }
        }
    }

    /// The wheel has turned out of the game.
    fn lend(&self) {
        let (Some((game, screen)), p) = (self.game(), mouse()) else { return };
        let under = root(unsafe { WindowFromPoint(p) });
        if unsafe { PtInRect(&screen, p) }.as_bool() || window_pid(under) == window_pid(game) || !(tasks::is_app_window(under) || cfg!(test)) {
            return;
        }
        let hand = Hand { hidden: self.hidden.get(), still: self.moved.get().map_or(STILL, |when| when.elapsed()), turns: self.turns.get() };
        // One that has the screen for itself alone would be minimized.
        let alone = unsafe { SHQueryUserNotificationState() }.is_ok_and(|state| state == QUNS_RUNNING_D3D_FULL_SCREEN);
        if !is_meant(&hand) || alone || holds_a_key() || self.shy.borrow().contains(&program(game)) {
            return;
        }
        self.pressed.set(false);
        self.heard.set(unsafe { GetTickCount() });
        // Whether it has it is seen later: Windows says it is the one of before until its program attends it.
        tasks::take_foreground(under);
        log!("the wheel: {} has the front while the mouse is out of {}", program(under), program(game));
        self.loan.set(Some(Loan { game: game.0 as isize, to: under.0 as isize, since: Instant::now() }));
    }

    fn hear(&self, l: LPARAM) {
        let mut input = RAWINPUT::default();
        let mut size = size_of::<RAWINPUT>() as u32;
        let read = unsafe { GetRawInputData(HRAWINPUT(l.0 as *mut _), RID_INPUT, Some((&raw mut input).cast()), &mut size, size_of::<RAWINPUTHEADER>() as u32) };
        if read == u32::MAX || input.header.dwType != RIM_TYPEMOUSE.0 {
            return;
        }
        let mouse = unsafe { input.data.mouse };
        let what = unsafe { mouse.Anonymous.Anonymous.usButtonFlags } as u32;
        self.heard.set(unsafe { GetMessageTime() } as u32);
        if mouse.lLastX != 0 || mouse.lLastY != 0 {
            self.moved.set(Some(Instant::now()));
            self.turns.set(0);
        }
        let buttons = RI_MOUSE_LEFT_BUTTON_DOWN | RI_MOUSE_RIGHT_BUTTON_DOWN | RI_MOUSE_MIDDLE_BUTTON_DOWN | RI_MOUSE_BUTTON_4_DOWN | RI_MOUSE_BUTTON_5_DOWN;
        if what & buttons != 0 {
            self.pressed.set(true);
        }
        if self.loan.get().is_some() {
            // At once: the next thing may be a click in the game.
            return self.look_at_loan();
        }
        if what & (RI_MOUSE_WHEEL | RI_MOUSE_HWHEEL) != 0 {
            self.turns.set(self.turns.get() + 1);
            self.lend();
        }
    }
}

/// In the tests, a window that is a game without filling any screen.
fn pretended(_front: HWND) -> Option<RECT> {
    #[cfg(test)]
    return tests::pretended(_front);
    #[cfg(not(test))]
    None
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let with = |f: fn(&Wheel, LPARAM)| WHEEL.with(|wheel| if let Ok(wheel) = wheel.try_borrow() && let Some(wheel) = &*wheel { f(wheel, l) });
    match msg {
        WM_TIMER => with(|wheel, _| wheel.look()),
        WM_INPUT => with(|wheel, l| wheel.hear(l)),
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// Looks after it until the program ends. `raised`: the games that run as administrator, for a program that does too. The
/// rest are for the desktop.
pub fn watch(raised: bool) {
    std::thread::spawn(move || {
        register_class(CLASS, WNDCLASS_STYLES(0), Some(wndproc));
        let hwnd = match create_window(CLASS, "", WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_POPUP, RECT::default(), None) {
            Ok(hwnd) => hwnd,
            Err(e) => return log!("the wheel: {e}"),
        };
        let wheel = Wheel { raised, ..Default::default() };
        wheel.hwnd.set(hwnd);
        wheel.set_pace(SELDOM);
        WHEEL.set(Some(wheel));
        crate::win::run_message_loop();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static GAME: Mutex<Option<(isize, RECT)>> = Mutex::new(None);

    pub(super) fn pretended(front: HWND) -> Option<RECT> {
        GAME.lock().unwrap().filter(|(game, _)| *game == front.0 as isize).map(|(_, screen)| screen)
    }

    fn loan(age: Duration) -> (Loan, Instant) {
        let now = Instant::now();
        (Loan { game: 1, to: 2, since: now }, now + age)
    }

    const LATER: Duration = Duration::from_secs(5);

    #[test]
    fn the_game_has_the_front_again_when_the_mouse_is_back() {
        let (loan, time) = loan(LATER);
        let now = |front, under, used| Now { front, under, used, minimized: false };
        assert_eq!(turn(&loan, &now(2, 2, false), time), Turn::Wait);
        assert_eq!(turn(&loan, &now(2, 1, false), time), Turn::GiveBack);
        // The user wrote there, or chose another one: the mouse alone does not take them out of it.
        assert_eq!(turn(&loan, &now(2, 1, true), time), Turn::Forget);
        assert_eq!(turn(&loan, &now(3, 1, false), time), Turn::Forget);
        // Back in the game with a click.
        assert_eq!(turn(&loan, &now(1, 1, false), time), Turn::Forget);
    }

    #[test]
    fn nothing_is_decided_while_the_windows_change() {
        let (loan, time) = loan(Duration::from_millis(50));
        assert_eq!(turn(&loan, &Now { front: 1, under: 1, used: true, minimized: false }, time), Turn::Wait);
    }

    #[test]
    fn a_game_that_hides_comes_back() {
        let hides = Now { front: 2, under: 2, used: false, minimized: true };
        let (one, time) = loan(Duration::from_millis(200));
        assert_eq!(turn(&one, &hides, time), Turn::Restore);
        // Much later it is the user who minimizes it.
        let (one, time) = loan(LATER);
        assert_eq!(turn(&one, &hides, time), Turn::Forget);
    }

    #[test]
    fn a_mouse_that_has_left_on_its_own_does_not_count() {
        let hand = |hidden, still, turns| Hand { hidden, still: Duration::from_millis(still), turns };
        assert!(is_meant(&hand(false, 0, 1)));
        // Changing weapon while looking around.
        assert!(!is_meant(&hand(true, 20, 5)) && !is_meant(&hand(true, 900, 1)));
        assert!(is_meant(&hand(true, 900, 2)));
    }

    #[test]
    fn a_key_is_what_comes_after_the_mouse() {
        assert!(!is_key(1000, 1000) && !is_key(1030, 1000) && is_key(1200, 1000));
        // The mouse was the last one, and the clock that starts again.
        assert!(!is_key(900, 1000) && !is_key(u32::MAX - 5, 10) && is_key(200, u32::MAX - 5));
    }

    #[test]
    fn a_film_is_not_a_game() {
        assert!(!may_be_game("chrome.exe") && !may_be_game("vlc.exe") && may_be_game("genshinimpact.exe"));
    }

    /// With the real mouse, on a computer that nobody uses: `RUSTWIN_GAME='window,left,top,right,bottom,seconds'`.
    #[test]
    #[ignore]
    fn the_real_wheel() {
        let told = std::env::var("RUSTWIN_GAME").unwrap();
        let n: Vec<isize> = told.split(',').map(|n| n.trim().parse().unwrap()).collect();
        *GAME.lock().unwrap() = Some((n[0], RECT { left: n[1] as i32, top: n[2] as i32, right: n[3] as i32, bottom: n[4] as i32 }));
        watch(false);
        std::thread::sleep(Duration::from_secs(n[5] as u64));
    }
}
