//! The icon of an application while the user takes it somewhere: it follows the pointer, and when it is let go it flies to
//! its place in the dock, or back to where it was.
//!
//! It is in a window of its own, over everything on every monitor, that the mouse goes through.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use rustwin_core::anim::{Clock, Spring};
use rustwin_core::backdrop;
use rustwin_core::gfx::{Bitmap, Gfx, Sprite, bitmap_size, rect};
use rustwin_core::win::*;
use rustwin_core::log;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const CLASS: PCWSTR = w!("RustWin.Search.Hand");
const MSG_FRAME: u32 = WM_APP + 1;

/// How fast it takes its size in the hand, how fast it goes to its place, and how fast it goes once it is there.
const GROWS: f32 = 26.0;
const FLIES: f32 = 19.0;
const FADES: f32 = 34.0;

/// How much larger it is in the hand.
pub const LIFTED: f32 = 1.14;

/// Where it is seen: its centre on screen, and its side.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pose {
    pub x: f32,
    pub y: f32,
    pub side: f32,
}

impl Pose {
    fn towards(self, to: Self, much: f32) -> Self {
        let between = |a: f32, b: f32| a + (b - a) * much;
        Self { x: between(self.x, to.x), y: between(self.y, to.y), side: between(self.side, to.side) }
    }
}

/// How it is held: the size it had when it was taken, and how far from the pointer its centre was.
#[derive(Clone, Copy)]
struct Grip {
    side: f32,
    away: (f32, f32),
}

impl Grip {
    /// The pointer stays on the same point of it whatever its size.
    fn pose(&self, p: POINT, side: f32) -> Pose {
        let z = side / self.side.max(1.0);
        Pose { x: p.x as f32 + self.away.0 * z, y: p.y as f32 + self.away.1 * z, side }
    }
}

#[derive(Clone, Copy)]
enum State {
    Held,
    /// From where, to where, and how much of the way it has done.
    Flying(Pose, Pose, Spring),
    /// It has arrived, or there is nowhere to go.
    Leaving(Spring),
}

pub struct Hand {
    glass: HWND,
    owner: HWND,
    /// The message for the owner when it arrives. `wParam`: the window it is in.
    arrived: u32,
    corner: POINT,
    sprite: Sprite,
    grip: Grip,
    /// The pointer had already moved when it was taken, and it catches up little by little.
    behind: Cell<[Spring; 2]>,
    side: Cell<Spring>,
    goal: Cell<f32>,
    pose: Cell<Pose>,
    state: Cell<State>,
    clock: Clock,
    /// A frame has been asked for and not made yet; and whether there will be more.
    waiting: Arc<AtomicBool>,
    beating: Arc<AtomicBool>,
}

impl Hand {
    /// Takes the picture that is seen at `from`, where the button was pressed at `p`.
    pub fn take(gfx: &Rc<Gfx>, picture: &Bitmap, from: Pose, p: POINT, owner: HWND, arrived: u32) -> Result<Rc<Self>> {
        register_class(CLASS, WNDCLASS_STYLES(0), Some(wndproc));
        let whole = backdrop::bounds(&backdrop::monitors());
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT;
        let glass = create_window(CLASS, "", ex, WS_POPUP, whole, None)?;
        let sprite = unsafe { SetLayeredWindowAttributes(glass, Default::default(), 255, LWA_ALPHA) }.and_then(|()| {
            Sprite::new(gfx, glass, from.side.round() as u32, |c| {
                let (w, h) = bitmap_size(picture);
                let fit = (from.side / w.max(h)).min(1.0);
                let (w, h) = ((w * fit).round(), (h * fit).round());
                c.image(picture, rect(((from.side - w) / 2.0).round(), ((from.side - h) / 2.0).round(), w, h), 1.0);
                Ok(())
            })
        });
        let sprite = sprite.inspect_err(|_| {
            let _ = unsafe { DestroyWindow(glass) };
        })?;
        let now = cursor();
        let hand = Rc::new(Self {
            glass,
            owner,
            arrived,
            corner: POINT { x: whole.left, y: whole.top },
            sprite,
            grip: Grip { side: from.side, away: (from.x - p.x as f32, from.y - p.y as f32) },
            behind: Cell::new([Spring::at((p.x - now.x) as f32), Spring::at((p.y - now.y) as f32)]),
            side: Cell::new(Spring::at(from.side)),
            goal: Cell::new(from.side),
            pose: Cell::new(from),
            state: Cell::new(State::Held),
            clock: Clock::default(),
            waiting: Arc::default(),
            beating: Arc::new(AtomicBool::new(true)),
        });
        // Its own window keeps it until it is gone.
        unsafe { SetWindowLongPtrW(glass, GWLP_USERDATA, Rc::into_raw(hand.clone()) as isize) };
        hand.show(from, 1.0);
        hand.come_first();
        hand.beat();
        Ok(hand)
    }

    /// Over everything, also over what has come to the front since.
    pub fn come_first(&self) {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
        let _ = unsafe { SetWindowPos(self.glass, Some(HWND_TOPMOST), 0, 0, 0, 0, flags) };
    }

    pub fn window(&self) -> HWND {
        self.glass
    }

    /// The size that it has to have in the hand.
    pub fn resize(&self, side: f32) {
        self.goal.set(side);
    }

    /// Lets it go to that place. Its owner knows when it arrives.
    pub fn fly(&self, to: Pose) {
        self.come_first();
        self.state.set(State::Flying(self.pose.get(), to, Spring::default()));
    }

    /// It is not going anywhere.
    pub fn leave(&self) {
        self.state.set(State::Leaving(Spring::at(1.0)));
    }

    /// Asks for a frame each time that the screen is ready for one, without filling the queue: the mouse has to go on.
    fn beat(&self) {
        let (waiting, beating, glass) = (self.waiting.clone(), self.beating.clone(), self.glass.0 as isize);
        std::thread::spawn(move || {
            while beating.load(Relaxed) {
                let _ = unsafe { DwmFlush() };
                if !waiting.swap(true, Relaxed) {
                    let _ = unsafe { PostMessageW(Some(HWND(glass as *mut _)), MSG_FRAME, WPARAM(0), LPARAM(0)) };
                }
            }
        });
    }

    fn show(&self, pose: Pose, much: f32) {
        self.pose.set(pose);
        let at = (pose.x - self.corner.x as f32, pose.y - self.corner.y as f32);
        if let Err(e) = self.sprite.put(at, pose.side, much) {
            log!("in the hand: {e}");
        }
    }

    fn frame(&self) {
        self.waiting.store(false, Relaxed);
        self.clock.wake();
        let elapsed = self.clock.frame();
        match self.state.get() {
            State::Held => {
                let mut side = self.side.get();
                side.go(self.goal.get(), elapsed, GROWS, 0.05);
                self.side.set(side);
                let mut behind = self.behind.get();
                behind.iter_mut().for_each(|b| b.go(0.0, elapsed, GROWS, 0.1));
                self.behind.set(behind);
                let pose = self.grip.pose(cursor(), side.value);
                self.show(Pose { x: pose.x + behind[0].value, y: pose.y + behind[1].value, ..pose }, 1.0);
            }
            State::Flying(from, to, mut done) => {
                done.go(1.0, elapsed, FLIES, 0.001);
                self.show(from.towards(to, done.value), 1.0);
                if done == Spring::at(1.0) {
                    self.leave();
                    unsafe { SendMessageW(self.owner, self.arrived, Some(WPARAM(self.glass.0 as usize)), None) };
                } else {
                    self.state.set(State::Flying(from, to, done));
                }
            }
            State::Leaving(mut much) => {
                much.go(0.0, elapsed, FADES, 0.01);
                self.show(self.pose.get(), much.value);
                self.state.set(State::Leaving(much));
                if much.value == 0.0 {
                    let _ = unsafe { DestroyWindow(self.glass) };
                }
            }
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Hand;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        match msg {
            MSG_FRAME => {
                // It may go away while it is making it.
                Rc::increment_strong_count(raw);
                Rc::from_raw(raw).frame();
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_DESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let hand = Rc::from_raw(raw);
                hand.beating.store(false, Relaxed);
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pointer_stays_on_the_same_point_of_the_icon() {
        // Taken by its lower right corner.
        let grip = Grip { side: 56.0, away: (-20.0, -20.0) };
        let large = grip.pose(POINT { x: 500, y: 300 }, 64.0);
        let small = grip.pose(POINT { x: 500, y: 300 }, 28.0);
        assert_eq!((small.x, small.y, small.side), (490.0, 290.0, 28.0));
        for pose in [large, small] {
            let inside = (500.0 - (pose.x - pose.side / 2.0)) / pose.side;
            assert!((inside - 48.0 / 56.0).abs() < 0.001, "{inside}");
        }
    }

    #[test]
    fn it_ends_exactly_where_it_goes() {
        let (from, to) = (Pose { x: 10.0, y: 20.0, side: 64.0 }, Pose { x: 900.0, y: 1040.0, side: 30.0 });
        assert_eq!((from.towards(to, 0.0), from.towards(to, 1.0)), (from, to));
        let half = from.towards(to, 0.5);
        assert_eq!((half.x, half.y, half.side), (455.0, 530.0, 47.0));
    }
}
