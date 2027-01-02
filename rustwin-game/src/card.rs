//! A card of the bar: a window of glass over the game, with whatever its face draws. It can be taken by its background and
//! left anywhere, and two clicks there take it back.

use crate::{board, seen};
use rustwin_core::anim::{Clock, Glide};
use rustwin_core::config::Config;
use rustwin_core::fade;
use rustwin_core::gfx::{Canvas, Gfx, RectF, Surface, rect};
use rustwin_core::log;
use rustwin_core::material::{self, Applied, Material, Shape};
use rustwin_core::rows::Rows;
use rustwin_core::theme::Theme;
use rustwin_core::ui::{self, Event, Fonts, Spot, Ui};
use rustwin_core::win::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::System::SystemServices::MK_LBUTTON;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const CLASS: PCWSTR = w!("RustWin.Game.Card");
const TIMER: usize = 1;
/// Around what a card shows, in device-independent pixels.
const PAD: f32 = 18.0;

/// What everything is painted with.
pub struct View {
    pub gfx: Rc<Gfx>,
    pub theme: Theme,
    pub config: Config,
}

/// What a card shows and does. The same code paints and answers.
pub trait Face {
    /// In device-independent pixels.
    fn width(&self) -> f32 {
        380.0
    }
    /// How tall it is, when it does not depend on what is in it. Then it has no space around.
    fn tall(&self) -> Option<f32> {
        None
    }
    fn draw(&self, p: &mut Rows);
    /// Milliseconds between two looks at what it shows.
    fn pace(&self) -> u32 {
        250
    }
    /// Returns whether there is anything new.
    fn tick(&self, _count: u32) -> bool {
        false
    }
}

pub struct Card {
    /// Which one it is, to remember where it goes.
    pub name: &'static str,
    pub hwnd: HWND,
    view: Rc<View>,
    surface: Surface,
    fonts: Fonts,
    material: Material,
    applied: Applied,
    pub face: Box<dyn Face>,
    pub scale: f32,
    size: Cell<(i32, i32)>,
    /// The tallest it can be where it is.
    room: Cell<i32>,
    /// Height of the contents, known after drawing them.
    length: Cell<f32>,
    scroll: Cell<f32>,
    goal: Cell<f32>,
    glide: Glide,
    clock: Clock,
    pointer: Cell<(f32, f32)>,
    active: Cell<Option<u64>>,
    /// Where it was taken by its background, and whether it has moved since.
    held: Cell<Option<((f32, f32), bool)>>,
    /// What the keys or the controller are on.
    chosen: Cell<Option<u64>>,
    ticks: Cell<u32>,
}

thread_local!(static CARDS: RefCell<Vec<Rc<Card>>> = const { RefCell::new(Vec::new()) });

fn card(hwnd: HWND) -> Option<Rc<Card>> {
    CARDS.with_borrow(|c| c.iter().find(|c| c.hwnd == hwnd).cloned())
}

impl Card {
    /// Ready, and not on screen yet. `room` is the tallest it can be.
    pub fn new(view: &Rc<View>, name: &'static str, face: Box<dyn Face>, scale: f32, room: i32) -> Result<Rc<Self>> {
        register_class(CLASS, CS_DBLCLKS, Some(wndproc));
        let wide = (face.width() * scale).round() as i32;
        let first = face.tall().map_or(40, |t| (t * scale).round() as i32);
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = create_window(CLASS, "RustWin", ex, WS_POPUP, RECT { left: 0, top: 0, right: wide, bottom: first }, None)?;
        // Its shadow is made like it is, and on Windows 10 one that can be seen in captures could not be kept out later.
        seen::keep(hwnd, true);
        let material = Material::new(hwnd);
        let applied = material.apply(&view.theme, &view.theme.menu.material, Shape::Floating(view.theme.menu.radius), scale);
        material.resize(wide as f32, first as f32);
        seen::join(hwnd);
        let card = Rc::new(Self {
            name,
            hwnd,
            surface: Surface::new(&view.gfx, hwnd, wide as u32, first as u32, true)?,
            fonts: Fonts::new(&view.gfx, &view.theme, scale)?,
            view: view.clone(),
            material,
            applied,
            face,
            scale,
            size: Cell::new((wide, first)),
            room: Cell::new(room),
            length: Cell::new(first as f32),
            scroll: Cell::default(),
            goal: Cell::default(),
            glide: Glide::default(),
            clock: Clock::default(),
            pointer: Cell::new((-1.0, -1.0)),
            active: Cell::default(),
            held: Cell::default(),
            chosen: Cell::default(),
            ticks: Cell::default(),
        });
        // A pass that only measures, for it to have its size before it is seen.
        card.pass(None, Event::None);
        card.fit();
        CARDS.with_borrow_mut(|c| c.push(card.clone()));
        Ok(card)
    }

    /// On screen, coming from a little aside.
    pub fn show(&self, at: (i32, i32), aside: (i32, i32)) {
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), at.0 + aside.0, at.1 + aside.1, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
            self.paint();
            fade::come(self.hwnd, (0, 0));
            fade::glide(self.hwnd, at);
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            SetTimer(Some(self.hwnd), TIMER, self.face.pace(), None);
        }
    }

    pub fn close(&self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER);
        }
        fade::go(self.hwnd);
    }

    pub fn size(&self) -> (i32, i32) {
        self.size.get()
    }

    pub fn place(&self) -> RECT {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        r
    }

    pub fn move_to(&self, at: (i32, i32), room: i32) {
        let changes = self.room.replace(room) != room;
        if unsafe { IsWindowVisible(self.hwnd) }.as_bool() && !self.is_held() {
            fade::glide(self.hwnd, at);
        }
        if changes {
            self.fit();
            self.repaint();
        }
    }

    pub fn is_held(&self) -> bool {
        self.held.get().is_some()
    }

    pub fn repaint(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    /// As tall as what it shows, if there is room. Returns whether it has changed.
    fn fit(&self) -> bool {
        let size = (self.size.get().0, (self.length.get() as i32).clamp(20, self.room.get().max(80)));
        let changes = self.size.replace(size) != size;
        if changes {
            if let Err(e) = self.surface.resize(size.0 as u32, size.1 as u32) {
                log!("card: {e}");
            }
            self.material.resize(size.0 as f32, size.1 as f32);
            let _ = unsafe { SetWindowPos(self.hwnd, None, 0, 0, size.0, size.1, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE) };
        }
        let last = (self.length.get() - size.1 as f32).max(0.0);
        self.goal.set(self.goal.get().clamp(0.0, last));
        self.scroll.set(self.scroll.get().clamp(0.0, last));
        changes
    }

    fn pass(&self, canvas: Option<&Canvas>, event: Event) -> Vec<Spot> {
        let (w, h) = (self.size.get().0 as f32, self.size.get().1 as f32);
        let s = self.scale;
        let mut ui = Ui {
            gfx: &self.view.gfx,
            t: &self.view.theme,
            fonts: &self.fonts,
            s,
            canvas,
            pointer: self.pointer.get(),
            event,
            active: &self.active,
            clip: rect(0.0, 0.0, w, h),
        };
        let pad = if self.face.tall().is_some() { 0.0 } else { (PAD * s).round() };
        let start = if pad == 0.0 { 0.0 } else { (10.0 * s).round() - self.scroll.get().round() };
        let mut end = 0.0;
        let spots = ui::spots(|| {
            let mut rows = Rows { ui: &mut ui, x: pad, w: w - 2.0 * pad, y: start };
            self.face.draw(&mut rows);
            end = rows.y;
        });
        if pad > 0.0 {
            self.length.set((end - start + 24.0 * s).round());
        }
        spots
    }

    fn react(&self, event: Event) {
        self.pass(None, event);
        if event == Event::Release {
            self.active.set(None);
        }
        self.repaint();
    }

    fn paint(&self) {
        self.scroll.set(self.glide.go(self.scroll.get(), self.goal.get(), self.clock.frame(), 30.0, 0.5));
        let moving = self.scroll.get() != self.goal.get();
        self.clock.keep(moving);
        let _ = ui::restless();
        let before = self.length.get();
        let (w, h) = (self.size.get().0 as f32, self.size.get().1 as f32);
        let drawn = self.surface.draw(|c| {
            self.applied.draw(c, w, h);
            let mut spots = Vec::new();
            c.clipped(rect(0.0, 0.0, w, h), || spots = self.pass(Some(c), Event::None));
            if let Some(at) = self.chosen.get().and_then(|id| spots.iter().find(|s| s.id == id)) {
                let more = 3.0 * self.scale;
                let r = RectF { left: at.place.left - more, top: at.place.top - more, right: at.place.right + more, bottom: at.place.bottom + more };
                c.stroke_round(r, (self.view.theme.shape.radius + 3.0) * self.scale, (2.0 * self.scale).round(), self.view.theme.colors.accent);
            }
            let total = self.length.get();
            if total > h + 1.0 {
                let long = (h / total * h).max(30.0 * self.scale);
                let thick = 3.0 * self.scale;
                let y = self.scroll.get() / (total - h) * (h - long);
                c.fill_round(rect(w - thick - 3.0 * self.scale, y, thick, long), thick / 2.0, self.view.theme.colors.text_disabled);
            }
            Ok(())
        });
        if let Err(e) = drawn {
            log!("card: {e}");
            return board::lost();
        }
        // What was drawn decides the size of the next frame, and where the others are.
        if self.length.get() != before && self.fit() {
            board::arrange();
            self.repaint();
        } else if moving || ui::restless() {
            self.repaint();
        }
    }

    // Without a mouse.

    /// Everything that can be chosen, on screen.
    pub fn spots(&self) -> Vec<Spot> {
        let (at, spots) = (self.place(), self.pass(None, Event::None));
        let on_screen = |r: RectF| RectF { left: r.left + at.left as f32, top: r.top + at.top as f32, right: r.right + at.left as f32, bottom: r.bottom + at.top as f32 };
        spots.into_iter().map(|s| Spot { place: on_screen(s.place), ..s }).collect()
    }

    pub fn choose(&self, id: Option<u64>) {
        if self.chosen.replace(id) == id {
            return;
        }
        // What is out of sight comes into it.
        if let Some(spot) = id.and_then(|id| self.pass(None, Event::None).into_iter().find(|s| s.id == id)) {
            let (h, more) = (self.size.get().1 as f32, 12.0 * self.scale);
            if spot.place.top < more {
                self.goal.set((self.goal.get() + spot.place.top - more).max(0.0));
            } else if spot.place.bottom > h - more {
                self.goal.set(self.goal.get() + spot.place.bottom - h + more);
            }
            self.fit();
            self.clock.wake();
        }
        self.repaint();
    }

    /// As if the mouse clicked on what is chosen. With `by`, one that has a level goes up or down. Returns whether there was
    /// something to do.
    pub fn press(&self, by: Option<f32>) -> bool {
        let Some(spot) = self.chosen.get().and_then(|id| self.pass(None, Event::None).into_iter().find(|s| s.id == id)) else { return false };
        let middle = ((spot.place.left + spot.place.right) / 2.0, (spot.place.top + spot.place.bottom) / 2.0);
        let at = match (by, spot.level) {
            (Some(by), Some(level)) => {
                let edge = 10.0 * self.scale;
                let (left, right) = (spot.place.left + edge, spot.place.right - edge);
                (left + (right - left) * (level + by).clamp(0.0, 1.0), middle.1)
            }
            (None, None) => middle,
            _ => return false,
        };
        let before = self.pointer.replace(at);
        self.react(Event::Press);
        self.react(Event::Release);
        self.pointer.set(before);
        true
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(card) = card(hwnd) else { return unsafe { DefWindowProcW(hwnd, msg, w, l) } };
    let point = || {
        let p = point_from(l);
        (p.x as f32, p.y as f32)
    };
    unsafe {
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                card.paint();
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCACTIVATE => return material::stay_active(hwnd, l),
            WM_ACTIVATE => {
                const INACTIVE: usize = 0;
                if w.0 & 0xFFFF == INACTIVE {
                    board::left(HWND(l.0 as *mut _));
                }
            }
            WM_MOUSEMOVE => {
                if card.pointer.replace(point()) != point() {
                    board::mouse();
                    if let Some((from, _)) = card.held.get() {
                        card.held.set(Some((from, true)));
                        let to = cursor();
                        board::carry(&card, (to.x - from.0 as i32, to.y - from.1 as i32));
                    } else if w.0 as u32 & MK_LBUTTON.0 != 0 && card.active.get().is_some() {
                        card.react(Event::Drag);
                    } else {
                        card.repaint();
                    }
                }
                let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut track);
            }
            WM_MOUSELEAVE => {
                card.pointer.set((-1.0, -1.0));
                card.repaint();
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                SetCapture(hwnd);
                card.pointer.set(point());
                card.react(Event::Press);
                if card.active.get().is_none() {
                    card.held.set(Some((point(), false)));
                    fade::stay(hwnd);
                    if msg == WM_LBUTTONDBLCLK {
                        board::put_back(&card);
                    }
                }
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                card.pointer.set(point());
                match card.held.take() {
                    Some((_, moved)) => {
                        if moved {
                            board::dropped(&card);
                        }
                    }
                    None => card.react(Event::Release),
                }
            }
            WM_MOUSEWHEEL => {
                let last = (card.length.get() - card.size.get().1 as f32).max(0.0);
                let far = -(hiword(w) as f32) / WHEEL_DELTA as f32 * 96.0 * card.scale;
                card.goal.set((card.goal.get() + far).clamp(0.0, last));
                card.clock.wake();
                card.repaint();
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if !board::key(VIRTUAL_KEY(w.0 as u16)) {
                    return DefWindowProcW(hwnd, msg, w, l);
                }
            }
            WM_TIMER if w.0 == TIMER => {
                card.ticks.set(card.ticks.get() + 1);
                if card.face.tick(card.ticks.get()) {
                    card.repaint();
                }
            }
            WM_NCDESTROY => {
                let gone = CARDS.with_borrow_mut(|c| c.iter().position(|c| c.hwnd == hwnd).map(|i| c.remove(i)));
                let result = DefWindowProcW(hwnd, msg, w, l);
                drop(gone);
                return result;
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}
