//! Small signs over the game while it is played: how the computer is doing, how long it has been recording, and what has just
//! been kept. The mouse goes through them, and nothing of them is in the captures.

use crate::board;
use crate::card::View;
use crate::seen;
use crate::host;
use rustwin_core::backdrop::Monitor;
use rustwin_core::fade;
use rustwin_core::gfx::{self, Font, RectF, Surface, rect};
use rustwin_core::log;
use rustwin_core::theme::Color;
use rustwin_core::win::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const CLASS: PCWSTR = w!("RustWin.Game.Pill");
const TALL: f32 = 30.0;
/// From the edges of the screen.
const EDGE: f32 = 14.0;

/// What is always the same whatever the theme: games are bright and dark at once.
const BEHIND: Color = Color { r: 0.05, g: 0.055, b: 0.065, a: 0.72 };
const WHITE: Color = Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
pub const RED: Color = Color { r: 0.93, g: 0.2, b: 0.22, a: 1.0 };

#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Dot(Color),
    Glyph(char),
    /// What matters, what it is, and the rest.
    Strong(String),
    Faint(String),
    Text(String),
    /// Between two groups.
    Gap,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// At the top right, and which one from the top.
    Corner(i32),
    /// In the middle, this far from the top: under the home of the bar, whose cards are at the sides.
    Middle(f32),
    /// Where the user left it.
    At(f32, f32),
}

struct Fonts {
    strong: Font,
    text: Font,
    faint: Font,
    glyphs: Font,
}

pub struct Pill {
    pub hwnd: HWND,
    view: Rc<View>,
    surface: Surface,
    fonts: Fonts,
    pub monitor: Monitor,
    place: Cell<Place>,
    /// The widest it has been with what it shows, so that it does not tremble with each number.
    wide: Cell<(usize, f32)>,
    size: Cell<(i32, i32)>,
    said: RefCell<Vec<Piece>>,
    /// Where the mouse took it, while the bar is open.
    held: Cell<Option<(i32, i32)>>,
}

thread_local!(static PILLS: RefCell<Vec<Rc<Pill>>> = const { RefCell::new(Vec::new()) });

impl Pill {
    pub fn new(view: &Rc<View>, monitor: Monitor, place: Place) -> Result<Rc<Self>> {
        register_class(CLASS, WNDCLASS_STYLES(0), Some(wndproc));
        let s = monitor.scale;
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
        let tall = (TALL * s).round() as i32;
        let hwnd = create_window(CLASS, "", ex, WS_POPUP, RECT { left: 0, top: 0, right: 10, bottom: tall }, None)?;
        seen::join(hwnd);
        let (text, icons) = (&view.theme.fonts.text, &view.theme.fonts.icons);
        let fonts = Fonts {
            strong: view.gfx.font(text, 14.5 * s, gfx::SEMIBOLD)?,
            text: view.gfx.font(text, 13.0 * s, gfx::REGULAR)?,
            faint: view.gfx.font(text, 11.0 * s, gfx::REGULAR)?,
            glyphs: view.gfx.font(icons, 14.0 * s, gfx::REGULAR)?,
        };
        let pill = Rc::new(Self {
            hwnd,
            surface: Surface::new(&view.gfx, hwnd, 10, tall as u32, true)?,
            view: view.clone(),
            fonts,
            monitor,
            place: Cell::new(place),
            wide: Cell::default(),
            size: Cell::new((10, tall)),
            said: RefCell::default(),
            held: Cell::default(),
        });
        PILLS.with_borrow_mut(|p| p.push(pill.clone()));
        Ok(pill)
    }

    fn measure(&self, text: &str, font: &Font) -> f32 {
        self.view.gfx.kept(text, font, 4000.0, 80.0).map_or(0.0, |l| gfx::measure(&l).0)
    }

    /// Shows something, or changes what it shows.
    pub fn say(&self, pieces: Vec<Piece>) {
        let s = self.monitor.scale;
        if *self.said.borrow() != pieces {
            let all: f32 = pieces.iter().map(|p| self.width(p)).sum::<f32>() + 20.0 * s;
            let (count, before) = self.wide.get();
            let wide = if count == pieces.len() { before.max(all) } else { all };
            self.wide.set((pieces.len(), wide));
            let size = (wide.ceil() as i32, self.size.get().1);
            if self.size.replace(size) != size
                && let Err(e) = self.surface.resize(size.0 as u32, size.1 as u32)
            {
                log!("sign: {e}");
            }
            self.said.replace(pieces);
            self.paint();
        }
        let new = !unsafe { IsWindowVisible(self.hwnd) }.as_bool();
        self.settle();
        if new {
            fade::come(self.hwnd, (0, (-8.0 * s) as i32));
            let _ = unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
            self.listen(false);
        }
    }

    /// Whether the mouse can take it, or goes through it to the game.
    pub fn listen(&self, on: bool) {
        let ex = WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) } as u32) | WS_EX_LAYERED;
        let ex = if on { ex & !WS_EX_TRANSPARENT } else { ex | WS_EX_TRANSPARENT };
        unsafe { SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex.0 as isize) };
        if on {
            // Over the shade, which has just come.
            let _ = unsafe { SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        }
    }

    /// In its place, with the size it has now.
    fn settle(&self) {
        if self.held.get().is_some() {
            return;
        }
        let (m, s, (w, h)) = (self.monitor.rect, self.monitor.scale, self.size.get());
        let edge = (EDGE * s).round() as i32;
        let (x, y) = match self.place.get() {
            Place::Corner(nth) => (m.right - edge - w, m.top + edge + nth * (h + (6.0 * s) as i32)),
            Place::Middle(down) => ((m.left + m.right - w) / 2, m.top + (down * s).round() as i32),
            Place::At(across, down) => {
                let along = |from: i32, room: i32, part: f32| from + edge + ((room - 2 * edge).max(0) as f32 * part).round() as i32;
                (along(m.left, width(&m) - w, across), along(m.top, height(&m) - h, down))
            }
        };
        let _ = unsafe { SetWindowPos(self.hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    fn width(&self, piece: &Piece) -> f32 {
        let s = self.monitor.scale;
        match piece {
            Piece::Dot(_) => 17.0 * s,
            Piece::Glyph(g) => self.measure(&g.to_string(), &self.fonts.glyphs) + 7.0 * s,
            Piece::Strong(t) => self.measure(t, &self.fonts.strong) + 4.0 * s,
            Piece::Faint(t) => self.measure(t, &self.fonts.faint) + 5.0 * s,
            Piece::Text(t) => self.measure(t, &self.fonts.text) + 5.0 * s,
            Piece::Gap => 9.0 * s,
        }
    }

    fn paint(&self) {
        let (w, h) = (self.size.get().0 as f32, self.size.get().1 as f32);
        let s = self.monitor.scale;
        let drawn = self.surface.draw(|c| {
            let whole = rect(0.0, 0.0, w, h);
            c.fill_round(whole, 8.0 * s, BEHIND);
            c.stroke_round(whole, 8.0 * s, s.round().max(1.0), WHITE.alpha(0.12));
            let mut x = 11.0 * s;
            for piece in self.said.borrow().iter() {
                let wide = self.width(piece);
                // Each font has its own middle, which is where all of them have to be.
                let text = |t: &str, font: &Font, color: Color| {
                    if let Ok(layout) = self.view.gfx.kept(t, font, wide + 40.0, h) {
                        c.text(&layout, x.round(), 0.0, color);
                    }
                };
                match piece {
                    Piece::Dot(color) => c.fill_round(rect(x, h / 2.0 - 5.0 * s, 10.0 * s, 10.0 * s), 5.0 * s, *color),
                    Piece::Glyph(g) => text(&g.to_string(), &self.fonts.glyphs, WHITE),
                    Piece::Strong(t) => text(t, &self.fonts.strong, WHITE),
                    Piece::Faint(t) => text(t, &self.fonts.faint, WHITE.alpha(0.62)),
                    Piece::Text(t) => text(t, &self.fonts.text, WHITE.alpha(0.95)),
                    Piece::Gap => c.fill(RectF { left: x + 1.0 * s, right: x + 1.0 * s + s.round().max(1.0), top: h * 0.28, bottom: h * 0.72 }, WHITE.alpha(0.18)),
                }
                x += wide;
            }
            Ok(())
        });
        if let Err(e) = drawn {
            log!("sign: {e}");
            board::lost();
        }
    }

    pub fn close(&self) {
        fade::go(self.hwnd);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(pill) = PILLS.with_borrow(|p| p.iter().find(|p| p.hwnd == hwnd).cloned()) else { return unsafe { DefWindowProcW(hwnd, msg, w, l) } };
    unsafe {
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
            }
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_LBUTTONDOWN => {
                let p = point_from(l);
                SetCapture(hwnd);
                pill.held.set(Some((p.x, p.y)));
            }
            WM_MOUSEMOVE => {
                if let Some((x, y)) = pill.held.get() {
                    let to = cursor();
                    let _ = SetWindowPos(hwnd, None, to.x - x, to.y - y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                if pill.held.take().is_some() {
                    let mut r = RECT::default();
                    let _ = GetWindowRect(hwnd, &mut r);
                    let (m, edge) = (pill.monitor.rect, (EDGE * pill.monitor.scale).round() as i32);
                    let inside = RECT { left: m.left + edge, top: m.top + edge, right: m.right - edge, bottom: m.bottom - edge };
                    let (across, down) = board::part_of(&inside, pill.size.get(), (r.left, r.top));
                    pill.place.set(Place::At(across, down));
                    pill.settle();
                    host::set_meter_place((across, down));
                }
            }
            WM_NCDESTROY => {
                let gone = PILLS.with_borrow_mut(|p| p.iter().position(|p| p.hwnd == hwnd).map(|i| p.remove(i)));
                let result = DefWindowProcW(hwnd, msg, w, l);
                drop(gone);
                return result;
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}
