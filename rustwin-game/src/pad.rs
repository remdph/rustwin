//! The controller, while the bar is open: the cross or the stick go through it, A chooses, B closes it, the buttons above
//! the triggers go from one card to another, and X takes a game out of the list.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND, LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_KEYDOWN};
use windows::core::{s, w};

/// As XInput gives it.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct State {
    packet: u32,
    buttons: u16,
    triggers: [u8; 2],
    left: [i16; 2],
    right: [i16; 2],
}

const KEYS: [(u16, VIRTUAL_KEY); 9] = [
    (1, VK_UP), (2, VK_DOWN), (4, VK_LEFT), (8, VK_RIGHT), (0x1000, VK_RETURN), (0x2000, VK_ESCAPE), (0x4000, VK_DELETE), (0x100, VK_PRIOR), (0x200, VK_NEXT),
];
/// How far the stick goes before it counts.
const FAR: i16 = 18_000;
/// What is held goes on after a while, and then quickly.
const FIRST: Duration = Duration::from_millis(380);
const NEXT: Duration = Duration::from_millis(110);

/// The one that listens now. An older one leaves.
static TURN: AtomicU32 = AtomicU32::new(0);
static WORK: Mutex<()> = Mutex::new(());

/// The buttons that are down, with the stick as if it was the cross.
fn down(state: &State) -> u16 {
    let [x, y] = state.left;
    let stick = (y > FAR) as u16 | ((y < -FAR) as u16) << 1 | ((x < -FAR) as u16) << 2 | ((x > FAR) as u16) << 3;
    state.buttons | stick
}

/// What a button that is down means now: it has just been pressed, or it has been held for long enough.
#[derive(Default)]
struct Held(Option<(u16, Instant)>);

impl Held {
    fn look(&mut self, before: u16, now: u16, at: Instant) -> Option<VIRTUAL_KEY> {
        if let Some((bit, key)) = KEYS.into_iter().find(|(bit, _)| now & !before & bit != 0) {
            self.0 = Some((bit, at + FIRST));
            return Some(key);
        }
        let (bit, when) = self.0?;
        if now & bit == 0 {
            self.0 = None;
            return None;
        }
        // Choosing twice is not what anybody wants.
        if at < when || bit > 8 {
            return None;
        }
        self.0 = Some((bit, at + NEXT));
        KEYS.into_iter().find(|(b, _)| *b == bit).map(|(_, key)| key)
    }
}

pub fn start(target: HWND) {
    let (turn, target) = (TURN.fetch_add(1, Relaxed) + 1, target.0 as isize);
    std::thread::spawn(move || {
        let _one = WORK.lock().unwrap_or_else(|e| e.into_inner());
        let Some(read) = (unsafe { LoadLibraryExW(w!("XInput1_4.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok().and_then(|l| GetProcAddress(l, s!("XInputGetState"))) }) else { return };
        let read: unsafe extern "system" fn(u32, *mut State) -> u32 = unsafe { std::mem::transmute(read) };
        let look = || (0..4).filter_map(|i| {
            let mut state = State::default();
            (unsafe { read(i, &mut state) } == ERROR_SUCCESS.0).then(|| down(&state))
        }).fold(None, |all: Option<u16>, one| Some(all.unwrap_or(0) | one));
        // What was down when it opened is of the game.
        let (mut before, mut held) = (look().unwrap_or(0), Held::default());
        while TURN.load(Relaxed) == turn {
            let now = look();
            if let Some(key) = held.look(before, now.unwrap_or(0), Instant::now()) {
                let _ = unsafe { PostMessageW(Some(HWND(target as *mut _)), WM_KEYDOWN, WPARAM(key.0 as usize), LPARAM(0)) };
            }
            before = now.unwrap_or(0);
            // Without one there is nothing to hurry for, and asking is slow.
            std::thread::sleep(Duration::from_millis(if now.is_some() { 16 } else { 1500 }));
        }
    });
}

pub fn stop() {
    TURN.fetch_add(1, Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_held_goes_on_and_choosing_does_not() {
        let (mut held, start) = (Held::default(), Instant::now());
        let at = |ms: u64| start + Duration::from_millis(ms);
        assert_eq!((held.look(0, 2, at(0)), held.look(2, 2, at(100)), held.look(2, 2, at(400)), held.look(2, 2, at(430)), held.look(2, 2, at(520))), (Some(VK_DOWN), None, Some(VK_DOWN), None, Some(VK_DOWN)));
        assert_eq!((held.look(2, 0, at(600)), held.look(0, 0x1000, at(700)), held.look(0x1000, 0x1000, at(2000))), (None, Some(VK_RETURN), None));
        // One more while another is down.
        assert_eq!(held.look(0x1000, 0x1008, at(2100)), Some(VK_RIGHT));
    }

    #[test]
    fn the_stick_is_as_the_cross() {
        assert_eq!(down(&State { left: [0, 30_000], ..State::default() }), 1);
        assert_eq!(down(&State { left: [-30_000, -30_000], buttons: 0x1000, ..State::default() }), 0x1006);
        assert_eq!(down(&State { left: [9_000, -9_000], ..State::default() }), 0);
    }
}
