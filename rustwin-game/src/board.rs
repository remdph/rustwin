//! The whole bar over the game: the game gets darker, and the cards come over it. It decides where each one goes, and who has
//! the keys.

use crate::card::{Card, Face, View};
use crate::faces::{captures::Captures, games::Games, home::Home, meters::Meters, modes::Modes, sound::Sound};
use crate::faces::nth;
use crate::host::{self, Seat};
use crate::{pad, seen};
use crate::target::Target;
use rustwin_core::anim::Spring;
use rustwin_core::gfx::RectF;
use rustwin_core::log;
use rustwin_core::tasks::{self, OVER, SHADE};
use rustwin_core::win::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Instant;
use windows::Win32::Foundation::{COLORREF, HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, FillRect, GetStockObject, HBRUSH, HDC};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Result;

/// Around the cards and between them, in device-independent pixels.
const EDGE: f32 = 24.0;
const BETWEEN: f32 = 14.0;
/// The bar of the desktop, which is there when the game does not fill the screen.
const BAR: f32 = 32.0;

/// The cards that can be shown or put away, from top to bottom at each side.
pub const LEFT: [&str; 2] = ["modes", "meters"];
pub const RIGHT: [&str; 2] = ["captures", "sound"];
/// The one under the home.
const UNDER: &str = "games";

pub struct Board {
    shade: HWND,
    pub target: Target,
    view: Rc<View>,
    home: Rc<Card>,
    cards: RefCell<Vec<Rc<Card>>>,
    /// What the keys are on: a card, by its name, and something in it.
    chosen: Cell<Option<(&'static str, u64)>>,
    /// The window of a question of Windows is over it, and it does not close for that.
    asking: Cell<bool>,
    /// It was opened with a controller, and something has to be chosen from the beginning.
    chooses: Cell<bool>,
    /// Where the mouse was the last time: a card that comes under it says that it moves, and it does not.
    mouse: Cell<(i32, i32)>,
}

thread_local!(static BOARD: RefCell<Option<Rc<Board>>> = const { RefCell::new(None) });

pub fn current() -> Option<Rc<Board>> {
    BOARD.with_borrow(|b| b.clone())
}

/// The last change of the shade. An older one stops as soon as there is another.
static TURN: AtomicU32 = AtomicU32::new(0);

/// Takes the shade little by little to a darkness, from 0 to 255, and then maybe closes it.
fn darken(shade: HWND, from: f32, to: f32, ends: bool) {
    let (turn, raw) = (TURN.fetch_add(1, Relaxed) + 1, shade.0 as isize);
    std::thread::spawn(move || {
        let shade = HWND(raw as *mut _);
        let (mut at, mut last) = (Spring::at(from), Instant::now());
        while at != Spring::at(to) {
            let _ = unsafe { DwmFlush() };
            at.go(to, last.elapsed().as_secs_f32().min(0.034), if ends { 26.0 } else { 18.0 }, 0.5);
            last = Instant::now();
            if (!ends && TURN.load(Relaxed) != turn) || unsafe { SetLayeredWindowAttributes(shade, COLORREF(0), at.value.clamp(0.0, 255.0) as u8, LWA_ALPHA) }.is_err() {
                return;
            }
        }
        if ends {
            let _ = unsafe { PostMessageW(Some(shade), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
    });
}

impl Board {
    /// `pad`: with a controller.
    pub fn open(view: &Rc<View>, target: Target, pad: bool) -> Result<()> {
        register_class(SHADE, WNDCLASS_STYLES(0), Some(shade_proc));
        let (monitor, s) = (target.monitor.rect, target.monitor.scale);
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED;
        let shade = create_window(SHADE, "", ex, WS_POPUP, monitor, None)?;
        seen::join(shade);
        unsafe {
            SetLayeredWindowAttributes(shade, COLORREF(0), 0, LWA_ALPHA)?;
            // For the desktop to know that the game is still there, and not to come over it.
            let _ = SetPropW(shade, OVER, Some(HANDLE(target.window.0)));
        }
        let home = Card::new(view, "home", Box::new(Home::new(&target)), s, height(&monitor))?;
        let (chooses, mouse) = (Cell::new(pad), Cell::new(mouse_now()));
        let board = Rc::new(Self { shade, chooses, mouse, target, view: view.clone(), home, cards: RefCell::default(), chosen: Cell::default(), asking: Cell::default() });
        BOARD.set(Some(board.clone()));
        let _ = unsafe { ShowWindow(shade, SW_SHOWNOACTIVATE) };
        darken(shade, 0.0, view.config.game.shade.clamp(0.0, 90.0) * 2.55, false);
        for name in [UNDER].into_iter().chain(LEFT).chain(RIGHT) {
            if host::seat(name).on {
                board.add(name);
            }
        }
        board.bring_all();
        board.has_games();
        tasks::take_foreground(board.home.hwnd);
        // Games keep the mouse inside them, and some do not let it go on their own.
        let _ = unsafe { ClipCursor(None) };
        pad::start(board.home.hwnd);
        host::looked_at(true);
        Ok(())
    }

    fn make(&self, name: &str) -> Option<(&'static str, Box<dyn Face>)> {
        Some(match name {
            "modes" => ("modes", Box::new(Modes::new())),
            "meters" => ("meters", Box::new(Meters::new(&self.target))),
            "games" => ("games", Box::new(Games::new(self.target.key()))),
            "captures" => ("captures", Box::new(Captures::new(&self.target))),
            "sound" => ("sound", Box::new(Sound::new(self.view.gfx.clone()))),
            _ => return None,
        })
    }

    fn add(&self, name: &str) {
        let Some((name, face)) = self.make(name) else { return };
        match Card::new(&self.view, name, face, self.target.monitor.scale, self.most()) {
            Ok(card) => self.cards.borrow_mut().push(card),
            Err(e) => log!("{name}: {e}"),
        }
    }

    fn most(&self) -> i32 {
        height(&self.target.monitor.rect) * 8 / 10
    }

    /// How far from the top the home ends, in device-independent pixels, with some space after it.
    pub fn below(&self) -> f32 {
        let covered = fullscreen(self.target.window).is_some();
        let under = self.under().map_or(0, |c| c.size().1) as f32 / self.home.scale;
        EDGE + if covered { 0.0 } else { BAR } + self.home.size().1 as f32 / self.home.scale + BETWEEN + if under > 0.0 { under + BETWEEN } else { 0.0 }
    }

    /// The card under the home, if it is there and the user has not taken it somewhere else.
    fn under(&self) -> Option<Rc<Card>> {
        self.cards.borrow().iter().find(|c| c.name == UNDER).filter(|_| host::seat(UNDER).at.is_none()).cloned()
    }

    /// The last games may be known. With a controller, the first one is ready to be opened, or to go back to it.
    pub fn has_games(&self) {
        if !self.chooses.get() || self.is_shown(UNDER) && host::games().is_none() {
            return;
        }
        self.chooses.set(false);
        if self.chosen.get().is_none() {
            let games = self.is_shown(UNDER) && host::games().is_some_and(|g| !g.is_empty());
            self.choose(Some(if games { (UNDER, nth("game", 0)) } else { ("home", nth("card", 0)) }));
        }
    }

    /// Where each card goes, and how tall it can be there.
    fn places(&self) -> Vec<(Rc<Card>, (i32, i32), i32)> {
        let (m, s) = (self.target.monitor.rect, self.target.monitor.scale);
        let far = |v: f32| (v * s).round() as i32;
        let covered = fullscreen(self.target.window).is_some();
        let top = m.top + far(EDGE) + if covered { 0 } else { far(BAR) };
        let (wide, tall) = self.home.size();
        let mut all = vec![(self.home.clone(), ((m.left + m.right - wide) / 2, top), tall)];
        let cards = self.cards.borrow();
        let mut low = top + tall + far(BETWEEN);
        if let Some(card) = cards.iter().find(|c| c.name == UNDER) {
            let (w, h) = card.size();
            match host::seat(UNDER).at {
                Some(at) => all.push((card.clone(), kept(&m, (w, h), at), self.most())),
                None => {
                    all.push((card.clone(), ((m.left + m.right - w) / 2, low), self.most()));
                    low += h + far(BETWEEN);
                }
            }
        }
        for (names, right) in [(LEFT, false), (RIGHT, true)] {
            // The first goes under the home, and each one under the one before, wherever the user has left others.
            let mut y = if width(&m) > wide + far(2.0 * (380.0 + 2.0 * EDGE)) { top } else { low };
            let mut left = names.iter().filter(|n| cards.iter().any(|c| c.name == **n && host::seat(n).at.is_none())).count();
            for card in names.iter().filter_map(|n| cards.iter().find(|c| c.name == *n)) {
                let (w, h) = card.size();
                if let Some(at) = host::seat(card.name).at {
                    all.push((card.clone(), kept(&m, (w, h), at), self.most()));
                    continue;
                }
                left -= 1;
                let x = if right { m.right - far(EDGE) - w } else { m.left + far(EDGE) };
                // The last one has all that is left, and leaves no less than a little for those after it.
                let room = m.bottom - far(EDGE) - y - left as i32 * far(190.0);
                all.push((card.clone(), (x, y), room));
                y += h.min(room) + far(BETWEEN);
            }
        }
        all
    }

    /// Puts on screen those that are not.
    fn bring_all(&self) {
        let middle = (self.target.monitor.rect.left + self.target.monitor.rect.right) / 2;
        let far = (26.0 * self.target.monitor.scale) as i32;
        for (card, at, room) in self.places() {
            card.move_to(at, room);
            if !unsafe { IsWindowVisible(card.hwnd) }.as_bool() {
                let aside = match card.name {
                    "home" | UNDER => (0, -far),
                    _ if at.0 + card.size().0 / 2 < middle => (-far, 0),
                    _ => (far, 0),
                };
                card.show(at, aside);
            }
        }
    }

    pub fn is_shown(&self, name: &str) -> bool {
        self.cards.borrow().iter().any(|c| c.name == name)
    }

    /// Shows a card, or puts it away, and remembers it.
    pub fn switch(&self, name: &'static str) {
        let out = {
            let mut cards = self.cards.borrow_mut();
            cards.iter().position(|c| c.name == name).map(|i| cards.remove(i))
        };
        host::set_seat(name, Seat { on: out.is_none(), ..host::seat(name) });
        match out {
            Some(card) => card.close(),
            None => self.add(name),
        }
        self.bring_all();
        self.home.repaint();
    }

    /// `back`: the game takes the keys again.
    pub fn close(&self, back: bool) {
        if BOARD.take().is_none() {
            return;
        }
        pad::stop();
        darken(self.shade, self.view.config.game.shade.clamp(0.0, 90.0) * 2.55, 0.0, true);
        if back && !self.target.is_screen() && self.target.is_there() {
            tasks::take_foreground(self.target.window);
        }
        self.home.close();
        self.cards.take().iter().for_each(|c| c.close());
        host::looked_at(false);
        host::settle();
    }

    /// Something else of Windows comes over it because it was asked for from here.
    pub fn ask(&self, on: bool) {
        self.asking.set(on);
        if !on {
            tasks::take_foreground(self.home.hwnd);
        }
    }

    pub fn repaint(&self) {
        self.home.repaint();
        self.cards.borrow().iter().for_each(|c| c.repaint());
    }

    // Without a mouse.

    /// Goes to what there is in a direction, or to the first thing.
    fn go(&self, way: (f32, f32)) {
        let cards: Vec<Rc<Card>> = std::iter::once(self.home.clone()).chain(self.cards.borrow().iter().cloned()).collect();
        let all: Vec<(&'static str, rustwin_core::ui::Spot)> = cards.iter().flat_map(|c| c.spots().into_iter().map(|s| (c.name, s))).collect();
        let now = self.chosen.get().and_then(|(name, id)| all.iter().find(|(n, s)| *n == name && s.id == id));
        let next = match now {
            None => all.first().map(|(n, s)| (*n, s.id)),
            Some((_, from)) => nearest(&from.place, &all.iter().map(|(_, s)| s.place).collect::<Vec<_>>(), way).map(|i| (all[i].0, all[i].1.id)),
        };
        if let Some(next) = next {
            self.choose(Some(next));
        }
    }

    fn choose(&self, next: Option<(&'static str, u64)>) {
        self.chosen.set(next);
        for card in std::iter::once(&self.home).chain(self.cards.borrow().iter()) {
            card.choose(next.filter(|(name, _)| *name == card.name).map(|(_, id)| id));
        }
    }

    /// Goes to the first thing of the next card, or of the one before.
    fn jump(&self, by: isize) {
        let cards = self.cards.borrow();
        let order: Vec<Rc<Card>> = std::iter::once(self.home.clone()).chain(LEFT.into_iter().chain([UNDER]).chain(RIGHT).filter_map(|n| cards.iter().find(|c| c.name == n).cloned())).collect();
        drop(cards);
        let now = self.chosen.get().and_then(|(name, _)| order.iter().position(|c| c.name == name));
        let from = now.map_or(if by > 0 { -1 } else { 0 }, |n| n as isize);
        // One may have nothing to choose.
        let next = (1..=order.len() as isize).map(|n| &order[(from + by * n).rem_euclid(order.len() as isize) as usize]).find_map(|c| c.spots().first().map(|s| (c.name, s.id)));
        if next.is_some() {
            self.choose(next);
        }
    }

    fn press(&self, by: Option<f32>) -> bool {
        let Some((name, _)) = self.chosen.get() else { return false };
        let card = std::iter::once(&self.home).chain(self.cards.borrow().iter()).find(|c| c.name == name).cloned();
        card.is_some_and(|c| c.press(by))
    }

    fn on_key(&self, key: VIRTUAL_KEY) -> bool {
        match key {
            VK_ESCAPE => host::soon(|| {
                if let Some(board) = current() {
                    board.close(true);
                }
            }),
            VK_LEFT if self.press(Some(-0.05)) => {}
            VK_RIGHT if self.press(Some(0.05)) => {}
            VK_LEFT => self.go((-1.0, 0.0)),
            VK_RIGHT => self.go((1.0, 0.0)),
            VK_UP => self.go((0.0, -1.0)),
            VK_DOWN | VK_TAB => self.go((0.0, 1.0)),
            VK_NEXT => self.jump(1),
            VK_PRIOR => self.jump(-1),
            VK_DELETE => {
                let games = host::games().filter(|_| self.chosen.get().is_some_and(|(name, _)| name == UNDER));
                let Some(game) = games.and_then(|all| all.iter().enumerate().find(|(i, _)| self.chosen.get() == Some((UNDER, nth("game", *i)))).map(|(_, g)| g.clone())) else { return false };
                host::forget_game(game);
            }
            VK_RETURN | VK_SPACE => return self.press(None),
            _ => return false,
        }
        true
    }
}

/// Where the user left a card: what part of the way it is from the left and from the top, so that it goes for any screen.
fn kept(m: &RECT, (w, h): (i32, i32), (across, down): (f32, f32)) -> (i32, i32) {
    let along = |from: i32, room: i32, part: f32| from + (room.max(0) as f32 * part.clamp(0.0, 1.0)).round() as i32;
    (along(m.left, width(m) - w, across), along(m.top, height(m) - h, down))
}

/// The opposite.
pub fn part_of(m: &RECT, (w, h): (i32, i32), (x, y): (i32, i32)) -> (f32, f32) {
    let part = |at: i32, room: i32| if room <= 0 { 0.0 } else { (at as f32 / room as f32).clamp(0.0, 1.0) };
    (part(x - m.left, width(m) - w), part(y - m.top, height(m) - h))
}

/// Which one is the next in a direction. What is a little aside is better than what is far.
fn nearest(from: &RectF, all: &[RectF], (x, y): (f32, f32)) -> Option<usize> {
    let middle = |r: &RectF| ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    let (a, b) = middle(from);
    let far = |r: &RectF| {
        let (c, d) = middle(r);
        let (along, aside) = ((c - a) * x + (d - b) * y, ((c - a) * y).abs() + ((d - b) * x).abs());
        // Two that are one over the other in that direction have nothing aside.
        let shares = if x != 0.0 { r.top < from.bottom && r.bottom > from.top } else { r.left < from.right && r.right > from.left };
        (along > 2.0).then_some(along + aside * if shares { 0.3 } else { 2.0 })
    };
    all.iter().enumerate().filter_map(|(i, r)| far(r).map(|f| (i, f))).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
}

// What the cards tell.

/// The size of one has changed.
pub fn arrange() {
    if let Some(board) = current() {
        for (card, at, room) in board.places() {
            card.move_to(at, room);
        }
    }
}

/// The user takes one somewhere else.
pub fn carry(card: &Rc<Card>, to: (i32, i32)) {
    if card.name != "home" {
        let _ = unsafe { SetWindowPos(card.hwnd, None, to.0, to.1, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
    }
}

pub fn dropped(card: &Rc<Card>) {
    let Some(board) = current().filter(|_| card.name != "home") else { return };
    let r = card.place();
    let at = part_of(&board.target.monitor.rect, card.size(), (r.left, r.top));
    host::set_seat(card.name, Seat { at: Some(at), ..host::seat(card.name) });
    board.bring_all();
}

/// It goes back to its place at first, with the others.
pub fn put_back(card: &Rc<Card>) {
    if let Some(board) = current().filter(|_| card.name != "home") {
        host::set_seat(card.name, Seat { at: None, ..host::seat(card.name) });
        board.bring_all();
    }
}

pub fn key(key: VIRTUAL_KEY) -> bool {
    current().is_some_and(|b| b.on_key(key))
}

fn mouse_now() -> (i32, i32) {
    let p = cursor();
    (p.x, p.y)
}

/// The mouse is being used again.
pub fn mouse() {
    if let Some(board) = current().filter(|b| b.mouse.replace(mouse_now()) != mouse_now() && b.chosen.get().is_some()) {
        board.choose(None);
    }
}

/// Another window takes the keys.
pub fn left(to: HWND) {
    let Some(board) = current() else { return };
    if board.asking.get() || class_name(to).starts_with("RustWin.Game.") || class_name(to).starts_with("RustWin.Menu") {
        return;
    }
    // Not in the middle of the change.
    host::soon(|| {
        let front = unsafe { GetForegroundWindow() };
        if let Some(board) = current().filter(|b| !b.asking.get() && !class_name(front).starts_with("RustWin.Game.")) {
            board.close(false);
        }
    });
}

/// The graphics card has started again.
pub fn lost() {
    host::soon(|| {
        if let Some(board) = current() {
            board.close(true);
        }
        host::renew();
    });
}

unsafe extern "system" fn shade_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => {
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                FillRect(HDC(w.0 as *mut _), &r, HBRUSH(GetStockObject(BLACK_BRUSH).0));
                LRESULT(1)
            }
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_LBUTTONUP => {
                host::soon(|| {
                    if let Some(board) = current() {
                        board.close(true);
                    }
                });
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustwin_core::gfx::rect;

    #[test]
    fn a_card_stays_where_it_was_left_in_any_screen() {
        let (small, large) = (RECT { left: 0, top: 0, right: 1920, bottom: 1080 }, RECT { left: -3840, top: 0, right: 0, bottom: 2160 });
        for at in [(0, 0), (1540, 780), (770, 390)] {
            assert_eq!(kept(&small, (380, 300), part_of(&small, (380, 300), at)), at);
        }
        // By the corner of one, by the corner of the other.
        let corner = part_of(&small, (380, 300), (1540, 780));
        assert_eq!(kept(&large, (760, 600), corner), (-760, 1560));
        // Out of the screen there is nobody.
        assert_eq!(kept(&small, (380, 300), part_of(&small, (380, 300), (-500, 5000))), (0, 780));
    }

    #[test]
    fn a_controller_goes_to_what_is_next() {
        // Two rows of two, and something far below that is wider.
        let all = [rect(0.0, 0.0, 40.0, 40.0), rect(60.0, 0.0, 40.0, 40.0), rect(0.0, 60.0, 40.0, 40.0), rect(60.0, 60.0, 40.0, 40.0), rect(0.0, 300.0, 400.0, 30.0)];
        let go = |from: usize, way| nearest(&all[from], &all, way);
        assert_eq!((go(0, (1.0, 0.0)), go(0, (0.0, 1.0)), go(3, (-1.0, 0.0)), go(3, (0.0, -1.0))), (Some(1), Some(2), Some(2), Some(1)));
        assert_eq!((go(3, (0.0, 1.0)), go(0, (-1.0, 0.0)), go(4, (0.0, 1.0))), (Some(4), None, None));
    }
}
