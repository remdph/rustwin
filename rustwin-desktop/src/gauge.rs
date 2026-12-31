//! How loud it is, or how bright, while it changes: at the top right, under the bar, as on a Mac.
//!
//! Windows shows it with Explorer. Here it is a window that comes down from the bar, follows each press of the key, and
//! goes a moment after the last one. With the mouse over it, it stays, and the level can be dragged.

use crate::app::{self, Scene};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use rustwin_core::anim::{Clock, Glide};
use rustwin_core::backdrop::Monitor;
use rustwin_core::gfx::{self, Canvas, Gfx, RectF, Surface, rect};
use rustwin_core::material::{self, Applied, Material, Shape};
use rustwin_core::theme::Theme;
use rustwin_core::ui::{Align, Event, Fonts, Ui, id, inset};
use rustwin_core::win::*;
use rustwin_core::{fade, log};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, UpdateWindow, ValidateRect};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const CLASS: PCWSTR = w!("RustWin.Gauge");

const WIDTH: f32 = 292.0;
const HEIGHT: f32 = 66.0;
/// To the bar and to the edge of the screen, as what programs tell.
const GAP: f32 = 10.0;
/// How far above its place it comes from.
const ABOVE: f32 = 14.0;
/// What the number takes, so that a long name does not reach it.
const NUMBER: f32 = 44.0;
/// How thick the level is.
const THICK: f32 = 6.0;

const TIMER: usize = 1;
/// Milliseconds it stays after the last change, and after the mouse leaves it.
const REST: u32 = 1400;
const AFTER_MOUSE: u32 = 700;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Volume,
    Light,
}

/// What there is to show.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub kind: Kind,
    pub name: String,
    /// From 0 to 1.
    pub at: f32,
    pub muted: bool,
}

impl Reading {
    /// How much of the level is full.
    fn full(&self) -> f32 {
        if self.muted { 0.0 } else { self.at.clamp(0.0, 1.0) }
    }
}

fn percent(at: f32) -> String {
    format!("{}%", (at.clamp(0.0, 1.0) * 100.0).round())
}

#[derive(Default)]
pub struct Gauge {
    now: RefCell<Option<Rc<Sign>>>,
}

struct View {
    gfx: Rc<Gfx>,
    theme: Theme,
    surface: Surface,
    fonts: Fonts,
    applied: Applied,
    scale: f32,
}

struct Sign {
    hwnd: HWND,
    view: View,
    _material: Material,
    monitor: Monitor,
    size: (i32, i32),
    /// Where it stays.
    place: (i32, i32),
    reading: RefCell<Reading>,
    /// How much of it is seen, from 0 to 1, and how much has to be.
    seen: Cell<f32>,
    wanted: Cell<f32>,
    /// Where the level is drawn, on its way to where it is.
    level: Cell<f32>,
    /// How much it looks muted, and how much of what the mouse takes the level by is seen.
    muted: Cell<f32>,
    grip: Cell<f32>,
    glides: [Glide; 4],
    clock: Clock,
    pointer: Cell<(f32, f32)>,
    active: Cell<Option<u64>>,
    /// Where the mouse was when it came. Until it moves, it is not over it: it was there before.
    resting: Cell<Option<POINT>>,
    /// It is closing, and cannot come back.
    over: Cell<bool>,
    /// Moving it asks for another frame, which has to wait for the one being drawn.
    painting: Cell<bool>,
}

impl Gauge {
    pub fn show(&self, reading: Reading, scene: &Scene, monitor: Monitor) {
        let now = self.now.borrow().clone();
        if let Some(sign) = now.filter(|s| !s.over.get()) {
            if sign.monitor == monitor {
                sign.take(reading);
                return app::app().banners.arrange();
            }
            sign.leave();
        }
        match Sign::open(reading, scene, monitor) {
            Ok(new) => {
                self.now.replace(Some(new.clone()));
                new.clock.wake();
                new.paint();
                let _ = unsafe { ShowWindow(new.hwnd, SW_SHOWNOACTIVATE) };
            }
            Err(e) => return log!("level: {e}"),
        }
        app::app().banners.arrange();
    }

    pub fn clear(&self) {
        let now = self.now.borrow().clone();
        if let Some(sign) = now {
            sign.leave();
        }
    }

    /// What it takes at the top right of a monitor, for others to go below.
    pub fn room(&self, monitor: &Monitor) -> i32 {
        let now = self.now.borrow();
        now.as_ref().filter(|s| s.stays() && s.monitor == *monitor).map_or(0, |s| s.size.1 + (GAP * s.view.scale).round() as i32)
    }

    /// Paints it if it is waiting to, for who moves all the time and would not leave it a turn.
    pub fn catch_up(&self) {
        let now = self.now.borrow().clone();
        if let Some(sign) = now.filter(|s| !s.painting.get()) {
            let _ = unsafe { UpdateWindow(sign.hwnd) };
        }
    }

    fn gone(&self, hwnd: HWND) {
        // Dropped outside: it may be the last one that has it.
        let gone = self.now.borrow_mut().take_if(|s| s.hwnd == hwnd);
        drop(gone);
    }
}

impl Sign {
    fn open(reading: Reading, scene: &Scene, monitor: Monitor) -> Result<Rc<Self>> {
        register_class(CLASS, WNDCLASS_STYLES(0), Some(wndproc));
        let s = monitor.scale;
        let (theme, gfx) = (scene.theme.clone(), scene.gfx.clone());
        let fonts = Fonts::new(&gfx, &theme, s)?;
        let size = ((WIDTH * s).round() as i32, (HEIGHT * s).round() as i32);
        let gap = (GAP * s).round() as i32;
        let place = (monitor.rect.right - size.0 - gap, monitor.rect.top + crate::bar::height_px(&theme, s) + gap);
        let area = RECT { left: place.0, top: place.1, right: place.0 + size.0, bottom: place.1 + size.1 };
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = create_window(CLASS, &reading.name, ex, WS_POPUP, area, None)?;
        fade::hold(hwnd, 0.0);
        let material = Material::new(hwnd);
        let applied = material.apply(&theme, &theme.menu.material, Shape::Floating(theme.menu.radius), s);
        material.resize(size.0 as f32, size.1 as f32);
        let view = View { surface: Surface::new(&gfx, hwnd, size.0 as u32, size.1 as u32, true)?, fonts, gfx, theme, applied, scale: s };
        let sign = Rc::new(Self {
            hwnd,
            view,
            _material: material,
            monitor,
            size,
            place,
            seen: Cell::default(),
            wanted: Cell::new(1.0),
            level: Cell::new(reading.full()),
            muted: Cell::new(reading.muted as u8 as f32),
            grip: Cell::default(),
            glides: Default::default(),
            clock: Clock::default(),
            pointer: Cell::new((-1.0, -1.0)),
            active: Cell::default(),
            resting: Cell::new(Some(cursor())),
            over: Cell::default(),
            painting: Cell::default(),
            reading: RefCell::new(reading),
        });
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(sign.clone()) as isize) };
        sign.wait(REST);
        Ok(sign)
    }

    fn stays(&self) -> bool {
        self.wanted.get() > 0.0
    }

    fn wait(&self, ms: u32) {
        unsafe { SetTimer(Some(self.hwnd), TIMER, ms, None) };
    }

    fn wake(&self) {
        self.clock.wake();
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    /// Something has changed: it comes back if it was going, and the level goes on from where it is.
    fn take(&self, reading: Reading) {
        // What the mouse says is newer than what comes back from it.
        if self.active.get().is_some() {
            return;
        }
        let another = self.reading.borrow().kind != reading.kind;
        if another {
            self.level.set(reading.full());
            self.muted.set(reading.muted as u8 as f32);
        }
        self.reading.replace(reading);
        self.wanted.set(1.0);
        self.wait(REST);
        self.wake();
    }

    fn leave(&self) {
        if self.wanted.replace(0.0) > 0.0 {
            let _ = unsafe { KillTimer(Some(self.hwnd), TIMER) };
            self.wake();
            app::app().banners.arrange();
        }
    }

    fn close(&self) {
        if !self.over.replace(true) {
            let _ = unsafe { PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
    }

    fn is_under_mouse(&self) -> bool {
        self.active.get().is_some() || self.pointer.get().0 >= 0.0
    }

    /// One step more towards where everything has to be. Returns whether there are others left.
    ///
    /// It moves even when Windows has its animations off: a level that jumps says less than one that goes.
    fn go_on(&self) -> bool {
        let elapsed = self.clock.frame();
        let before = self.seen.get();
        let (full, muted) = {
            let reading = self.reading.borrow();
            (reading.full(), reading.muted)
        };
        let step = |i: usize, value: &Cell<f32>, goal: f32, pull: f32, near: f32| {
            value.set(self.glides[i].go(value.get(), goal, elapsed, pull, near));
            value.get() != goal
        };
        let mut moving = step(0, &self.seen, self.wanted.get(), if self.stays() { 20.0 } else { 15.0 }, 0.004);
        moving |= step(1, &self.level, full, 24.0, 0.0005);
        moving |= step(2, &self.muted, muted as u8 as f32, 24.0, 0.004);
        moving |= step(3, &self.grip, self.is_under_mouse() as u8 as f32, 26.0, 0.004);
        self.clock.keep(moving);
        let seen = self.seen.get();
        if seen != before {
            let above = ((1.0 - seen) * ABOVE * self.view.scale).round() as i32;
            let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
            let _ = unsafe { SetWindowPos(self.hwnd, None, self.place.0, self.place.1 - above, 0, 0, flags) };
            fade::hold(self.hwnd, seen);
        }
        if seen == 0.0 && !self.stays() {
            self.close();
            return false;
        }
        moving
    }

    fn paint(&self) {
        self.painting.set(true);
        self.draw();
        self.painting.set(false);
    }

    fn draw(&self) {
        let moving = self.go_on();
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let drawn = self.view.surface.draw(|c| {
            self.view.applied.draw(c, w, h);
            self.pass(Some(c), Event::None);
            Ok(())
        });
        if let Err(e) = drawn {
            log!("level: {e}");
            app::app().device_lost();
            return self.close();
        }
        if moving {
            // The bar has the same level, and what programs tell makes room.
            app::app().catch_up();
            app::app().banners.catch_up();
            let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
        }
    }

    fn pass(&self, canvas: Option<&Canvas>, event: Event) {
        let v = &self.view;
        let (s, t) = (v.scale, &v.theme);
        let colors = &t.colors;
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let ui = Ui { gfx: &v.gfx, t, fonts: &v.fonts, s, canvas, pointer: self.pointer.get(), event, active: &self.active, clip: rect(0.0, 0.0, w, h) };
        let reading = self.reading.borrow().clone();
        let side = 14.0 * s;
        let heading = rect(side, 9.0 * s, w - 2.0 * side, 20.0 * s);
        // The number goes with the level, and not ahead of it.
        ui.text(&percent(self.level.get()), &v.fonts.small, heading, colors.text_secondary, Align::Right);
        ui.text(&reading.name, &v.fonts.small, RectF { right: heading.right - NUMBER * s, ..heading }, colors.text, Align::Left);
        let row = rect(side, 32.0 * s, w - 2.0 * side, 22.0 * s);
        let mark = |x: f32| rect(x, row.top, 20.0 * s, row.bottom - row.top);
        let (first, last) = (mark(row.left), mark(row.right - 20.0 * s));
        let (low, high) = match reading.kind {
            Kind::Volume => ('\u{E992}', '\u{E995}'),
            Kind::Light => ('\u{EC8A}', '\u{E706}'),
        };
        // One sign turns into the other.
        let muted = self.muted.get().clamp(0.0, 1.0);
        for (glyph, much) in [(low, 1.0 - muted), ('\u{E74F}', muted)] {
            if much > 0.0 {
                ui.glyph(glyph, first, colors.text.faded(much));
            }
        }
        ui.glyph(high, last, colors.text);
        let middle = ((row.top + row.bottom) / 2.0).round();
        let half = (THICK * s / 2.0).round();
        let track = RectF { left: first.right + 10.0 * s, right: last.left - 10.0 * s, top: middle - half, bottom: middle + half };
        let long = track.right - track.left;
        let touch = ui.touch(id("level"), inset(track, -8.0 * s, -10.0 * s));
        ui.fill(track, THICK / 2.0, colors.text_disabled.faded(0.6));
        let full = long * self.level.get().clamp(0.0, 1.0);
        if let Some(c) = canvas
            && full > 0.0
        {
            // Cut from the whole shape: one narrower than its own corners would not be round.
            c.clipped(RectF { right: track.left + full.max(1.0), ..track }, || {
                let long = full.max(2.0 * half);
                c.fill_round(RectF { right: track.left + long, ..track }, half, colors.accent);
            });
        }
        let grip = self.grip.get().clamp(0.0, 1.0);
        if grip > 0.0 {
            let x = track.left + full;
            let circle = |r: f32| rect(x - r, middle - r, 2.0 * r, 2.0 * r);
            let (outer, inner) = (9.0 * s * grip, if touch.held { 5.0 } else { 6.0 } * s * grip);
            ui.fill(circle(outer), outer / s, t.window.solid());
            ui.stroke(circle(outer), outer / s, colors.stroke);
            ui.fill(circle(inner), inner / s, colors.accent);
        }
        if touch.moved {
            self.drag(((ui.pointer.0 - track.left) / long).clamp(0.0, 1.0));
        }
    }

    /// The level goes where the mouse is, without any delay.
    fn drag(&self, at: f32) {
        let kind = {
            let mut reading = self.reading.borrow_mut();
            reading.at = at;
            reading.muted &= at == 0.0;
            self.level.set(reading.full());
            reading.kind
        };
        app::app().set_level(kind, at);
    }

    fn react(&self, event: Event) {
        self.pass(None, event);
        if event == Event::Release {
            self.active.set(None);
        }
        self.wake();
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Sign;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        if msg == WM_NCDESTROY {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            app::app().gauge.gone(hwnd);
            drop(Rc::from_raw(raw));
            return DefWindowProcW(hwnd, msg, w, l);
        }
        // Keeps it alive while it closes itself.
        Rc::increment_strong_count(raw);
        let sign = Rc::from_raw(raw);
        let point = || {
            let p = point_from(l);
            (p.x as f32, p.y as f32)
        };
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                if !sign.over.get() {
                    sign.paint();
                }
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCACTIVATE => return material::stay_active(hwnd, l),
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                // Windows also says it when it is the window that comes under the mouse.
                if sign.resting.get() == Some(cursor()) {
                    return LRESULT(0);
                }
                sign.resting.set(None);
                let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut track);
                if sign.pointer.replace(point()) != point() {
                    if sign.active.get().is_some() { sign.react(Event::Drag) } else { sign.wake() }
                }
            }
            WM_MOUSELEAVE => {
                sign.pointer.set((-1.0, -1.0));
                if sign.stays() {
                    sign.wait(AFTER_MOUSE);
                }
                sign.wake();
            }
            WM_LBUTTONDOWN if sign.stays() => {
                sign.pointer.set(point());
                SetCapture(hwnd);
                sign.react(Event::Press);
            }
            WM_LBUTTONUP => {
                sign.pointer.set(point());
                sign.react(Event::Release);
                let _ = ReleaseCapture();
                // Let go outside, Windows does not say that it left.
                if !gfx::contains(&rect(0.0, 0.0, sign.size.0 as f32, sign.size.1 as f32), point().0, point().1) {
                    sign.pointer.set((-1.0, -1.0));
                }
                sign.wait(REST);
            }
            WM_CAPTURECHANGED => {
                sign.active.set(None);
                sign.wake();
            }
            WM_TIMER if sign.is_under_mouse() => {}
            WM_TIMER => sign.leave(),
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_muted_level_is_empty() {
        let reading = |at, muted| Reading { kind: Kind::Volume, name: String::new(), at, muted }.full();
        assert_eq!([reading(0.4, false), reading(0.4, true), reading(1.2, false)], [0.4, 0.0, 1.0]);
    }

    #[test]
    fn the_number_is_a_whole_one() {
        // Windows gives 0.29999998 for 30.
        assert_eq!([0.0, 0.29999998, 0.455, 1.0, 1.2].map(percent), ["0%", "30%", "46%", "100%", "100%"]);
    }
}
