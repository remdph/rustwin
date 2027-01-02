//! Decides which windows are on screen, and answers to the keys, the other components and what windows do.

use crate::corners;
use crate::grip;
use crate::marks;
use crate::model::{DRAWER, Id, Model};
use crate::resting;
use crate::stage::{Choice, Mode, Stage, set_the_pace};
use crate::tiling::{Tiling, let_windows_dock};
use crate::windows_now::*;
use crate::zones::Arrow;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant};
use rustwin_core::backdrop::{Monitor, bounds, monitors};
use rustwin_core::config::{Config, TilingOptions};
use rustwin_core::ipc::{self, Command, SpacesOrder};
use rustwin_core::log;
use rustwin_core::shortcuts::{self, Chord};
use rustwin_core::tasks;
use rustwin_core::win::{class_name, create_window, height, is_maximized, maximized_in, overlap, register_class, width};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Result;

mod asks;
mod closing;
mod hold;
mod room;
mod shelf;
mod tiles;
mod turns;

const TIMER_DRAG: usize = 1;
const TIMER_FOLLOW: usize = 2;
const TIMER_LOOK: usize = 3;
const TIMER_SCREEN: usize = 4;
const TIMER_WARM: usize = 5;
const TIMER_LOST: usize = 6;
const TIMER_KEYS: usize = 7;
const TIMER_WATCH: usize = 8;
const TIMER_NOTICE: usize = 9;
const TIMER_ORDER: usize = 10;
const TIMER_TILES: usize = 11;
const TIMER_SETTLE: usize = 12;
const TIMER_DRAWER: usize = 13;
const TIMER_ORDERED: usize = 14;
const TIMER_WEIGH: usize = 15;
const TIMER_ROW: usize = 16;
const TIMER_UNSEEN: usize = 17;
const TIMER_CLOSING: usize = 18;
const TIMER_TAKEN: usize = 19;
/// What Windows says to the shell when a window blinks.
const BLINKS: u32 = HSHELL_REDRAW | HSHELL_HIGHBIT;

/// Someone has gone to a window.
const MSG_FOLLOW: u32 = WM_APP + 1;
/// The row of spaces is still there after going to another.
const MSG_ROW: u32 = WM_APP + 2;

pub struct Host {
    hwnd: HWND,
    model: RefCell<Model>,
    stage: Rc<Stage>,
    tiling: Tiling,
    config: RefCell<Config>,
    hooks: Cell<[HWINEVENTHOOK; 3]>,
    /// Of the windows that come and go.
    shell_hook: u32,
    turns: turns::Turns,
    /// Those that the user has closed at the side.
    closing: RefCell<Vec<closing::Closing>>,
    tiles: tiles::Tiles,
    /// The numbers of the keys of tiling mode that are registered.
    tile_keys: RefCell<Vec<i32>>,
    /// The last window in front that was meant to be there.
    front: Cell<Id>,
    /// Whether the options are being followed, and whether they have changed again since.
    reloads: Cell<u8>,
    carry: Cell<Option<Carry>>,
    /// Since when a window is held at the top of the screen, and the one that has the desktops there.
    top: Cell<Option<Instant>>,
    asks: asks::Asks,
    shelf: Cell<Option<shelf::Shelf>>,
    /// Those that go out once nobody sees them.
    late: RefCell<Vec<Id>>,
    /// How many times more it looks for the window that has taken the place of the overview.
    waits: Cell<u32>,
    /// How many times the keys were asked for again.
    tries: Cell<u32>,
    /// What was asked for while the last movement was ending.
    next: Cell<Option<SpacesOrder>>,
}

/// A window that the user is dragging, which may go to another space with them.
#[derive(Clone, Copy)]
struct Carry {
    window: HWND,
    from: RECT,
    /// It is really going somewhere, and not changing its size.
    moving: bool,
    /// Since when the mouse has been at a side of the screen, and at which one.
    edge: Option<(Instant, i32)>,
    /// How long it has to stay there.
    wait: Duration,
}

/// How long a window has to be held at the side of the screen to go to the space beside, and then to the next. There it can
/// also be left to take half of the screen, so it is not at once.
const HOLD: Duration = Duration::from_millis(600);
const HOLD_AGAIN: Duration = Duration::from_millis(900);
/// The same when there is no other space, and a new one has to be made.
const HOLD_NEW: Duration = Duration::from_millis(1200);
/// The same in tiling mode and in stage mode, where the side of the screen is for nothing else.
const HOLD_TILE: Duration = Duration::from_millis(350);
const HOLD_TILE_AGAIN: Duration = Duration::from_millis(800);

thread_local!(static HOST: OnceCell<Rc<Host>> = const { OnceCell::new() });

fn with<R>(f: impl FnOnce(&Rc<Host>) -> R) -> Option<R> {
    HOST.with(|h| h.get().cloned()).map(|h| f(&h))
}

fn file() -> std::path::PathBuf {
    log::data_dir().join("spaces.json")
}

/// What each shortcut asks for, by its name.
const KEYS: &[(SpacesOrder, &str)] = &[
    (SpacesOrder::Overview, "desktops_overview"),
    (SpacesOrder::Stage, "desktops_stage"),
    (SpacesOrder::Previous, "desktops_previous"),
    (SpacesOrder::Next, "desktops_next"),
    (SpacesOrder::To1, "desktops_1"),
    (SpacesOrder::To2, "desktops_2"),
    (SpacesOrder::To3, "desktops_3"),
    (SpacesOrder::To4, "desktops_4"),
    (SpacesOrder::To5, "desktops_5"),
    (SpacesOrder::To6, "desktops_6"),
    (SpacesOrder::New, "desktops_new"),
    (SpacesOrder::Remove, "desktops_remove"),
    (SpacesOrder::SendPrevious, "desktops_send_previous"),
    (SpacesOrder::SendNext, "desktops_send_next"),
    (SpacesOrder::TileLeft, "windows_left"),
    (SpacesOrder::TileRight, "windows_right"),
    (SpacesOrder::TileUp, "windows_up"),
    (SpacesOrder::TileDown, "windows_down"),
    (SpacesOrder::Fill, "windows_fill"),
    (SpacesOrder::Restore, "windows_restore"),
];
/// The second keys for something go this far from the first ones, and so on.
const ANOTHER: i32 = 100;
const ROOM: i32 = 8;

/// Brings back every window that waits out of the screen. For when nobody else will.
pub fn rescue() {
    let Some(mut model) = std::fs::read_to_string(file()).ok().and_then(|t| Model::read(&t)) else { return };
    model.sync(&applications());
    bring_all_home(&mut model);
    let _ = std::fs::write(file(), model.write());
}

fn bring_all_home(model: &mut Model) {
    let parts = parts_of(&applications());
    let homes: Vec<(Id, RECT)> = model.windows.iter().filter_map(|(id, w)| Some((*id, unpack(&w.home?)))).collect();
    for (owner, home) in homes {
        bring_group(&parts, owner, &home);
    }
    model.windows.values_mut().for_each(|w| w.home = None);
}

/// Brings a window with everything that goes with it.
fn bring_group(parts: &[(HWND, Id)], owner: Id, home: &RECT) {
    let main = hwnd(owner);
    if tasks::is_minimized(main) {
        return bring_home(main, home);
    }
    let now = rect_of(main);
    let mut home = *home;
    if !monitors().iter().any(|m| overlap(&m.rect, &home)) {
        // The monitor it was on is not there any more.
        let first = monitors().first().map_or(home, |m| m.rect);
        let (dx, dy) = (first.left + 60 - home.left, first.top + 100 - home.top);
        home = RECT { left: home.left + dx, top: home.top + dy, right: home.right + dx, bottom: home.bottom + dy };
    }
    // The part of the screen for windows may be another since it went out.
    let grows = is_maximized(main) && {
        home = fitted(&home);
        (width(&home), height(&home)) != (width(&now), height(&now))
    };
    for (part, _) in parts.iter().filter(|(_, o)| *o == owner) {
        if grows && *part == main {
            resize_to(main, &home, false);
            continue;
        }
        let r = rect_of(*part);
        move_to(*part, r.left + home.left - now.left, r.top + home.top - now.top);
    }
}

/// Where a maximized window goes in its monitor now.
fn fitted(home: &RECT) -> RECT {
    let middle = ((home.left + home.right) / 2, (home.top + home.bottom) / 2);
    let holds = |m: &Monitor| (m.rect.left..m.rect.right).contains(&middle.0) && (m.rect.top..m.rect.bottom).contains(&middle.1);
    monitors().into_iter().find(holds).map_or(*home, |m| maximized_in(home, &m.rect, &crate::tiling::work_area(&m)))
}

impl Host {
    pub fn start() -> Result<()> {
        register_class(ipc::SPACES_CLASS, WNDCLASS_STYLES(0), Some(wndproc));
        let hwnd = create_window(ipc::SPACES_CLASS, "RustWin Spaces", WS_EX_TOOLWINDOW, WS_POPUP, RECT::default(), None)?;
        let model = std::fs::read_to_string(file()).ok().and_then(|t| Model::read(&t)).unwrap_or_default();
        let stage = Stage::new(Box::new(|choice| {
            with(|h| h.chosen(choice));
        }))?;
        let host = Rc::new(Self {
            hwnd,
            model: RefCell::new(model),
            stage,
            tiling: Tiling::new(),
            config: RefCell::new(Config::load()),
            hooks: Cell::default(),
            shell_hook: unsafe { RegisterWindowMessageW(windows::core::w!("SHELLHOOK")) },
            turns: turns::Turns::default(),
            closing: RefCell::default(),
            tiles: tiles::Tiles::default(),
            tile_keys: RefCell::default(),
            front: Cell::default(),
            reloads: Cell::default(),
            carry: Cell::default(),
            top: Cell::default(),
            asks: asks::Asks::default(),
            shelf: Cell::default(),
            late: RefCell::default(),
            waits: Cell::default(),
            tries: Cell::default(),
            next: Cell::default(),
        });
        HOST.with(|h| drop(h.set(host.clone())));
        marks::tell(hwnd);
        host.stage.follow_seats(Box::new(|id| with(|h| h.turns.pose_of(id)).flatten()));
        host.register();
        host.listen();
        let current = host.model.borrow().current;
        host.commit(current);
        host.announce();
        let count = host.model.borrow().spaces.len();
        host.warm_soon();
        let _ = unsafe { RegisterShellHookWindow(hwnd) };
        corners::follow();
        host.follow_stage();
        host.tell_desktop();
        host.follow_tiles();
        host.hear_those_who_ask();
        log!("{count} spaces, on {}", current + 1);
        Ok(())
    }

    fn warm_soon(&self) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_WARM, 1500, None) };
    }

    fn register(&self) {
        let options = self.config.borrow().tiling.clone();
        for (order, _) in KEYS {
            (0..ROOM).for_each(|n| drop(unsafe { UnregisterHotKey(Some(self.hwnd), *order as i32 + n * ANOTHER) }));
        }
        self.tile_keys.take().into_iter().for_each(|key| drop(unsafe { UnregisterHotKey(Some(self.hwnd), key) }));
        let mut missing = false;
        // While windows have their tiles, nobody puts them in a part of the screen.
        let tiled = self.config.borrow().tiles.on;
        let own = if tiled { self.tile_keys() } else { Vec::new() };
        let taken: HashSet<Chord> = own.iter().map(|(_, chord, _)| *chord).collect();
        let mut kept = Vec::new();
        for (number, chord, repeats) in own {
            if shortcuts::register(Some(self.hwnd), number, chord, repeats) {
                self.tile_keys.borrow_mut().push(number);
            } else {
                kept.push(grip::Key { chord, number, repeats });
            }
        }
        // Windows, or another program, has them: they are taken before it sees them.
        grip::take_keys(kept);
        for (order, name) in KEYS.iter().filter(|(order, _)| options.keys && !tiled || !order.is_tile()) {
            // The desktop has Win+Tab, which is also for the switcher of applications.
            let theirs = |c: &Chord| *order == SpacesOrder::Overview && *c == Chord::new(shortcuts::WIN, VK_TAB);
            for (n, chord) in (0..ROOM).zip(shortcuts::chords(name).into_iter().filter(|c| !theirs(c) && !taken.contains(c))) {
                // Holding it down goes through spaces, but windows must not flicker.
                let repeats = !order.is_tile() && !matches!(order, SpacesOrder::Overview | SpacesOrder::Stage);
                missing |= !shortcuts::register(Some(self.hwnd), *order as i32 + n * ANOTHER, chord, repeats);
            }
        }
        // Another program of RustWin may be about to let go of them.
        if missing && self.tries.replace(self.tries.get() + 1) < 3 {
            unsafe { SetTimer(Some(self.hwnd), TIMER_KEYS, 400, None) };
        }
        let_windows_dock(!options.edges && !tiled);
    }

    fn listen(&self) {
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let hook = |from, to| unsafe { SetWinEventHook(from, to, None, Some(on_event), 0, 0, flags) };
        self.hooks.set([hook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), hook(EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND), hook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND)]);
        self.front.set(id(unsafe { GetForegroundWindow() }));
    }

    fn save(&self) {
        if let Err(e) = std::fs::write(file(), self.model.borrow().write()) {
            log!("save: {e}");
        }
    }

    /// Tells the bar which space is on screen.
    fn announce(&self) {
        let model = self.model.borrow();
        ipc::post(ipc::DESKTOP_CLASS, ipc::spaces_state_message(), WPARAM(model.current), LPARAM(model.spaces.len() as isize));
    }

    fn sync(&self) -> Vec<(Id, u32)> {
        let alive = applications();
        self.model.borrow_mut().sync(&alive);
        alive
    }

    /// Makes `to` the space on screen: its windows come, and the others go out. In stage mode, those that wait at the
    /// side go out too. Nothing is animated here.
    ///
    /// While everything slides, the maximized ones wait for the end to go out. Windows cuts them in another way when they
    /// are away, and that would be seen in their picture.
    fn commit(&self, to: usize) {
        we_move();
        let alive = self.sync();
        self.notice();
        let parts = parts_of(&alive);
        let screen = bounds(&monitors());
        // Straight down, so that they stay nearest to the same monitor and keep its scale.
        let away = height(&screen) + 600;
        let slides = self.stage.mode.get().is_passing();
        let mut model = self.model.borrow_mut();
        model.current = to;
        let (here, drawer) = (model.spaces[to], model.drawer);
        for (owner, _) in &alive {
            let Some(placed) = model.windows.get_mut(owner) else { continue };
            let main = hwnd(*owner);
            if (placed.space == here || placed.space == DRAWER && drawer) && self.stays(*owner) {
                resting::wake(main);
                // It may have been waiting to go out.
                self.late.borrow_mut().retain(|id| id != owner);
                if let Some(home) = placed.home.take() {
                    bring_group(&parts, *owner, &unpack(&home));
                }
            } else if placed.home.is_none() && !tasks::is_minimized(main) && is_movable(main) {
                // One that has given room to the side gets it back on its way.
                let full = self.turns.room.full(*owner);
                placed.home = Some(pack(&full.unwrap_or_else(|| rect_of(main))));
                let shifts = self.stage.mode.get() == Mode::Shifting;
                if slides && (unsafe { IsZoomed(main) }.as_bool() || full.is_some() && !shifts) {
                    self.late.borrow_mut().push(*owner);
                    if shifts {
                        self.give_back(*owner, false);
                    }
                    continue;
                }
                self.send_out(&parts, *owner, away);
            }
        }
        drop(model);
        self.save();
    }

    /// Takes a window out of the screen with everything that goes with it.
    fn send_out(&self, parts: &[(HWND, Id)], owner: Id, away: i32) {
        let full = self.turns.room.forget(owner);
        for (part, _) in parts.iter().filter(|(_, o)| *o == owner) {
            match full.filter(|_| *part == hwnd(owner)) {
                Some(r) => resize_to(*part, &RECT { top: r.top + away, bottom: r.bottom + away, ..r }, false),
                None => {
                    let r = rect_of(*part);
                    move_to(*part, r.left, r.top + away);
                }
            }
        }
    }

    /// Waits for the windows to do something, but not for a program that does not answer. What the user asks for meanwhile is
    /// done: it returns false if things have moved again and it is all over.
    fn wait_for(&self, most: Duration, done: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + most;
        let attends = self.stage.mode.get().is_open();
        while !done() && Instant::now() < deadline {
            if attends && !self.stage.attend() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        true
    }

    /// The ones that waited go out. Nobody sees it: the stage is still in front.
    fn clear_out(&self) -> bool {
        let late = self.late.take();
        let screen = bounds(&monitors());
        let parts = parts_of(&applications());
        let gone: Vec<HWND> = {
            let model = self.model.borrow();
            late.into_iter().filter(|id| model.windows.get(id).is_some_and(|w| w.home.is_some())).map(hwnd).collect()
        };
        let here = |h: &HWND| unsafe { IsWindow(Some(*h)) }.as_bool() && !tasks::is_minimized(*h) && overlap(&rect_of(*h), &screen);
        let gone: Vec<HWND> = gone.into_iter().filter(here).collect();
        for main in &gone {
            self.send_out(&parts, id(*main), height(&screen) + 600);
        }
        self.wait_for(Duration::from_millis(250), || !gone.iter().any(here))
    }

    /// Before anything moves, the maximized windows that come are already in their place. Returns false if it is all over.
    fn begin(&self) -> bool {
        if !self.stage.mode.get().is_passing() || !self.stage.is_still() {
            return true;
        }
        let zoomed = |id: &Id| unsafe { IsZoomed(hwnd(*id)) }.as_bool();
        let come = self.model.borrow().windows.keys().any(|id| self.on_screen(*id) && zoomed(id));
        if come {
            if !self.settle(Duration::from_millis(100)) {
                return false;
            }
            self.stage.begin();
        }
        true
    }

    /// Waits until the windows of this space are really in their place.
    fn settle(&self, most: Duration) -> bool {
        let screen = bounds(&monitors());
        let mine: Vec<HWND> = {
            let model = self.model.borrow();
            model.windows.iter().filter(|(id, w)| model.is_here(**id) && w.home.is_none()).map(|(id, _)| hwnd(*id)).collect()
        };
        let arrived = |h: &HWND| tasks::is_minimized(*h) || overlap(&rect_of(*h), &screen);
        self.wait_for(most, || mine.iter().all(arrived))
    }

    /// Gives the keyboard to a window, or to the first of this space, or to the desktop.
    fn focus(&self, wanted: Option<Id>) {
        let first = || applications().into_iter().map(|(id, _)| id).find(|id| self.on_screen(*id) && !tasks::is_minimized(hwnd(*id)));
        match wanted.or_else(first) {
            Some(target) => {
                self.front.set(target);
                tasks::focus(hwnd(target));
            }
            None => {
                let desktop = unsafe { GetShellWindow() };
                self.front.set(id(desktop));
                tasks::take_foreground(desktop);
            }
        }
    }

    /// Moves what is on the stage until it stops, and takes it away. A call from inside the movement only changes
    /// its way.
    fn play(&self) {
        // Until the very end, and not only while the stage moves: the sides would wait for the screen on their own.
        let before = set_the_pace(true);
        if self.begin() {
            self.stage.run();
            self.arrive();
        }
        set_the_pace(before);
    }

    /// Everything has stopped: if it was on its way to a space, the real windows are already there.
    fn arrive(&self) {
        if !self.stage.is_still() {
            return;
        }
        if !self.clear_out() {
            return;
        }
        let mode = self.stage.mode.get();
        if mode.is_passing() {
            if !self.settle(Duration::from_millis(220)) {
                return;
            }
            // The sides are over the stage, and already have what it was taking there.
            self.land();
            if self.stage.keeps_row() {
                return self.rest_under_row();
            }
            if mode == Mode::Leaving {
                self.show_sides(true);
            }
            self.stage.give_way();
            if mode.is_open() { self.stage.end() } else { self.stage.hide() }
            self.look_soon();
            if mode != Mode::Shifting {
                self.arrive_in_space();
            }
        }
    }

    /// A window that the user has just dropped into a space goes there before anything else is done.
    fn deliver(&self) {
        if let Some((id, space)) = self.stage.take_dropped() {
            self.chosen(Choice::Send(id, space));
        }
    }

    fn go(&self, to: usize, wanted: Option<Id>) {
        self.deliver();
        if to >= self.model.borrow().spaces.len() {
            return;
        }
        let wanted = self.leave_space(to, wanted);
        self.sync();
        let same = self.model.borrow().current == to;
        self.bring(wanted);
        match self.stage.mode.get() {
            Mode::Overview | Mode::Leaving => self.leave(to, wanted),
            Mode::Beside => self.stage.hide(),
            _ if same => return self.focus(wanted),
            _ => {}
        }
        if self.config.borrow().spaces.animation && self.stage.mode.get() != Mode::Leaving {
            let slide = self.stage.slide(&self.model.borrow(), to, self.first_pop(), |id| self.stays(id));
            if let Err(e) = slide {
                log!("slide: {e}");
                self.stage.hide();
            }
        }
        self.take_pops(to);
        self.commit(to);
        self.reseat(to);
        self.focus(wanted);
        self.announce();
        self.tell_desktop();
        self.play();
    }

    /// In stage mode, puts a window in the middle of its space.
    fn bring(&self, wanted: Option<Id>) {
        self.notice();
        wanted.into_iter().for_each(|id| self.turns.bring(id));
    }

    /// The overview stays, and shows another space.
    fn turn(&self, to: usize) {
        self.deliver();
        self.commit(to);
        self.stage.turn(to);
        self.announce();
        self.play();
    }

    fn overview(&self) {
        self.shut_drawer();
        match self.stage.mode.get() {
            Mode::Overview => return self.chosen(Choice::Leave),
            Mode::Hidden => {}
            _ => return,
        }
        self.sync();
        let front = root(unsafe { GetForegroundWindow() });
        if !front.is_invalid() {
            self.front.set(id(front));
        }
        self.notice();
        let current = self.model.borrow().current;
        self.reseat(current);
        let poses = self.turns.poses();
        let badges = self.turns.badges(true);
        // Those that may come to a side afterwards have their icons ready.
        self.turns.load_icons(self.model.borrow().windows.keys().copied());
        let opened = self.stage.overview(&self.model.borrow(), &poses, &badges);
        if let Err(e) = opened {
            log!("overview: {e}");
            return self.stage.hide();
        }
        self.show_sides(false);
        self.play();
    }

    /// From the overview to a space, where `front` will be the one in use.
    fn leave(&self, to: usize, front: Option<Id>) {
        let poses = self.reseat(to);
        self.stage.leave(to, front, &poses, &self.turns.badges(false));
    }

    fn chosen(&self, choice: Choice) {
        if choice == Choice::Lost && self.stage.mode.get() == Mode::Overview {
            // Windows says it before the other one is in front.
            self.waits.set(20);
            unsafe { SetTimer(Some(self.hwnd), TIMER_LOST, 10, None) };
            return;
        }
        if !matches!(choice, Choice::Send(..) | Choice::Still | Choice::Over(..)) {
            self.deliver();
        }
        let current = self.model.borrow().current;
        match choice {
            Choice::Lost => {
                self.stage.hide();
                self.show_sides(true);
            }
            Choice::Leave if self.stage.mode.get() == Mode::Beside => self.stage.hide(),
            Choice::Leave => {
                let kept = Some(self.front.get()).filter(|f| unsafe { IsWindow(Some(hwnd(*f))) }.as_bool() && self.model.borrow().is_here(*f) && !tasks::is_minimized(hwnd(*f)));
                self.leave(current, kept.filter(|f| self.model.borrow().windows.contains_key(f)));
                // Whatever is in front now was chosen by the user, unless it is the stage.
                if unsafe { GetForegroundWindow() } == self.stage.glass() {
                    self.focus(kept);
                }
                self.play();
            }
            Choice::Window(id) => {
                self.bring(Some(id));
                self.leave(current, Some(id));
                if self.turns.is_on() {
                    self.commit(current);
                    self.tell_desktop();
                }
                self.focus(Some(id));
                self.play();
            }
            Choice::Space(i) => self.go(i, None),
            Choice::Still => self.arrive(),
            Choice::AddSpace => {
                self.model.borrow_mut().add();
                self.changed();
            }
            Choice::RemoveSpace(i) => {
                self.model.borrow_mut().remove(i);
                let current = self.model.borrow().current;
                self.commit(current);
                // With only the row, the windows that come from there are seen at once.
                if self.stage.mode.get() == Mode::Shelf { self.arrange_at_once() } else { self.arrange_behind() }
                self.changed();
            }
            Choice::Over(id, to) => self.stage.foresee(&self.foresee(to.map(|to| (id, to)))),
            Choice::Send(id, i) => {
                self.notice();
                let sent = {
                    let mut model = self.model.borrow_mut();
                    let to = if i >= model.spaces.len() { model.add() } else { Some(i) };
                    to.filter(|to| model.index_of(id) != Some(*to)).map(|to| {
                        model.send(id, to);
                        model.spaces[to]
                    })
                };
                // In stage mode it is the one in the middle there, so it has to be over the one that was.
                if sent.is_some_and(|space| self.turns.send(id, space)) {
                    raise(hwnd(id));
                }
                self.commit(current);
                self.arrange_behind();
                self.changed();
            }
            Choice::Close(id) => {
                tasks::ask_to_close(hwnd(id));
                unsafe { SetTimer(Some(self.hwnd), TIMER_LOOK, 350, None) };
            }
            Choice::Beside(id) => {
                let free = self.stage.free_side();
                self.stage.hide();
                if self.turns.gather(id) {
                    self.commit(current);
                    self.reseat(current);
                }
                let options = self.config.borrow().tiling.clone();
                if let Some((zone, monitor)) = crate::zones::of(&free, options.gap) {
                    self.tiling.put(hwnd(id), zone, Some(monitor), &options);
                }
                self.focus(Some(id));
            }
        }
    }

    /// Another window has taken the place of the overview, because the user has chosen it in the dock, for example. The
    /// overview goes to it, in whatever space it is.
    fn make_way(&self) {
        let front = unsafe { GetForegroundWindow() };
        if self.stage.mode.get() != Mode::Overview || front == self.stage.glass() {
            return;
        }
        let waits = self.waits.get();
        if front.is_invalid() && waits > 0 {
            self.waits.set(waits - 1);
            unsafe { SetTimer(Some(self.hwnd), TIMER_LOST, 10, None) };
            return;
        }
        self.sync();
        let front = id(root(front));
        let to = self.model.borrow().index_of(front);
        if let Some(to) = to {
            if to == self.model.borrow().current || self.config.borrow().spaces.follow {
                return self.go(to, Some(front));
            }
            self.focus(None);
        }
        self.chosen(Choice::Leave);
    }

    /// Spaces or their windows are not the same: the stage and the bar have to know.
    fn changed(&self) {
        self.save();
        self.announce();
        if matches!(self.stage.mode.get(), Mode::Overview | Mode::Shelf) {
            self.stage.follow(&self.model.borrow(), &self.foresee(None));
            self.play();
        }
    }

    fn order(&self, order: SpacesOrder) {
        if self.stage.mode.get().makes_wait(order, self.stage.is_still()) {
            self.next.set(Some(order));
            unsafe { SetTimer(Some(self.hwnd), TIMER_ORDER, 15, None) };
            return;
        }
        self.drop_hand();
        let current = self.model.borrow().current;
        match order {
            SpacesOrder::Overview => self.overview(),
            SpacesOrder::Row => self.open_row(),
            SpacesOrder::Stage => self.toggle_stage(),
            SpacesOrder::Desktop if self.turns.is_on() => self.see_desktop(Some(self.pointed_monitor()), false),
            SpacesOrder::Aside if self.turns.is_on() => self.see_desktop(None, true),
            SpacesOrder::Aside if self.tiles.is_on() => self.empty_desktop(),
            SpacesOrder::Desktop | SpacesOrder::Aside | SpacesOrder::PutAway | SpacesOrder::Bring => {}
            SpacesOrder::Previous | SpacesOrder::Next => {
                let step = if order == SpacesOrder::Next { 1 } else { -1 };
                let to = self.model.borrow().beside(step);
                match (to, self.stage.mode.get()) {
                    // The overview stays, and goes to the next page.
                    (Some(to), Mode::Overview) => self.turn(to),
                    (Some(to), _) => self.go(to, None),
                    (None, _) => {}
                }
            }
            _ if order.space().is_some() => {
                let to = order.space().filter(|to| *to < self.model.borrow().spaces.len());
                match (to, self.stage.mode.get()) {
                    (Some(to), Mode::Overview) => self.turn(to),
                    (Some(to), _) => self.go(to, None),
                    // There are not that many.
                    (None, _) => {}
                }
            }
            SpacesOrder::New => {
                let added = self.model.borrow_mut().add();
                if let Some(to) = added {
                    match self.stage.mode.get() {
                        Mode::Overview => self.changed(),
                        _ => self.go(to, None),
                    }
                }
            }
            SpacesOrder::Remove => {
                if self.model.borrow().spaces.len() < 2 {
                    return;
                }
                if self.stage.mode.get() == Mode::Overview {
                    return self.chosen(Choice::RemoveSpace(current));
                }
                // First to the one that keeps its windows, and then it goes.
                let heir = if current > 0 { current - 1 } else { 1 };
                self.go(heir, None);
                self.model.borrow_mut().remove(current);
                let current = self.model.borrow().current;
                self.commit(current);
                self.changed();
            }
            SpacesOrder::SendPrevious | SpacesOrder::SendNext => {
                self.sync();
                let front = id(root(unsafe { GetForegroundWindow() }));
                let step = if order == SpacesOrder::SendNext { 1 } else { -1 };
                let to = self.model.borrow().beside(step);
                if let Some(to) = to.filter(|_| self.model.borrow().windows.contains_key(&front)) {
                    self.model.borrow_mut().send(front, to);
                    self.go(to, Some(front));
                }
            }
            _ => self.tile(order),
        }
    }

    fn tile(&self, order: SpacesOrder) {
        let front = root(unsafe { GetForegroundWindow() });
        if !applications().iter().any(|(w, _)| *w == id(front)) {
            return;
        }
        let options = self.config.borrow().tiling.clone();
        self.give_back(id(front), true);
        match order {
            SpacesOrder::TileLeft => self.tiling.arrow(front, Arrow::Left, &options),
            SpacesOrder::TileRight => self.tiling.arrow(front, Arrow::Right, &options),
            SpacesOrder::TileUp => self.tiling.arrow(front, Arrow::Up, &options),
            SpacesOrder::TileDown => self.tiling.arrow(front, Arrow::Down, &options),
            SpacesOrder::Fill => {
                self.tiling.put(front, crate::zones::WHOLE, None, &options);
            }
            SpacesOrder::Restore => self.tiling.restore(front),
            _ => {}
        }
    }

    // What windows do.

    fn on_front(&self, window: HWND) {
        self.weigh_front_soon();
        if !self.sees_front(window) {
            return;
        }
        let owner = id(root(window));
        // While things move it counts too: the user has not waited for them to end.
        if matches!(self.stage.mode.get(), Mode::Overview | Mode::Beside) || self.turns.hold.borrow().is_some() || window.is_invalid() {
            return;
        }
        let ours = class_name(window).starts_with("RustWin.");
        if ours {
            return;
        }
        let known = self.turns.knows(owner) || self.tiles.knows(owner);
        if self.organizes() && (!known || !self.on_screen(owner)) {
            // It has just opened, or it was at the side.
        } else if self.model.borrow().is_here(owner) {
            self.asks.it_comes(None);
            self.front.set(owner);
            self.turns.touch(owner);
            if self.tiles.is_on() {
                self.touch_tile(owner);
            }
            return;
        }
        // Windows gives the front to any window when the one that had it goes, and then it is seen in a moment. If it is
        // still there, someone has chosen this one.
        self.asks.it_comes(Some(owner));
        let before = hwnd(self.front.get());
        let goes = unsafe { !IsWindowVisible(before).as_bool() } || tasks::is_minimized(before);
        unsafe {
            if goes {
                SetTimer(Some(self.hwnd), TIMER_FOLLOW, 40, None);
            } else {
                let _ = PostMessageW(Some(self.hwnd), MSG_FOLLOW, WPARAM(0), LPARAM(0));
            }
        }
    }

    /// A window of another space is in front. If someone wanted it, that space comes.
    fn follow(&self) {
        let owner = root(unsafe { GetForegroundWindow() });
        if self.asks.waits_for_another(id(owner)) {
            unsafe { SetTimer(Some(self.hwnd), TIMER_FOLLOW, 25, None) };
            return;
        }
        let mode = self.stage.mode.get();
        if matches!(mode, Mode::Overview | Mode::Beside) {
            return self.look_soon();
        }
        if self.organizes() {
            self.sync();
        }
        let to = self.model.borrow().index_of(id(owner));
        let stays = to.is_none_or(|to| to == self.model.borrow().current);
        if !mode.lets_come(stays) {
            // Once it has ended.
            unsafe { SetTimer(Some(self.hwnd), TIMER_FOLLOW, 40, None) };
            return;
        }
        let before = hwnd(self.front.get());
        let left = unsafe { !IsWindowVisible(before).as_bool() } || tasks::is_minimized(before);
        if stays {
            if self.turns.is_on() {
                self.turn_to(id(owner), left);
            } else if self.tiles.is_on() {
                self.front.set(id(owner));
                self.retile(Some(id(owner)));
            }
            return;
        }
        let Some(to) = to else { return };
        if left || !self.config.borrow().spaces.follow {
            return self.focus(None);
        }
        self.go(to, Some(id(owner)));
    }

    /// What dragging a window to an edge of the screen does. In stage mode it never offers a part of the screen: every edge
    /// is for going to another space, or for the windows that wait at the side.
    fn drag_options(&self) -> TilingOptions {
        let mut options = self.config.borrow().tiling.clone();
        if self.turns.is_on() {
            (options.edges, options.layouts) = (false, false);
        }
        options
    }

    fn on_drag(&self, window: HWND, begins: bool) {
        let options = self.drag_options();
        if !begins && self.turns.hold.borrow().is_some() {
            // It is not its program who takes it now.
            return;
        }
        if !begins && (self.is_sizing() || self.has_shelf()) {
            return;
        }
        if begins {
            self.drop_hand();
            self.grab(window);
            // In stage mode too: one that filled the screen takes another size, and it has to be known.
            let tiles = !self.tiles.is_on() && (options.edges || options.layouts || self.turns.is_on()) && self.tiling.begin(window, &options);
            if self.tiles.is_on() {
                self.pull_native(window);
                if self.is_sizing() {
                    return self.carry.set(None);
                }
            }
            let with_mouse = is_pressed();
            let travels = with_mouse && self.config.borrow().spaces.carry && !rustwin_core::win::is_out_of_reach(window);
            self.carry.set(travels.then(|| Carry { window, from: rect_of(window), moving: false, edge: None, wait: if self.organizes() { HOLD_TILE } else { HOLD } }));
            if tiles || travels || with_mouse && self.organizes() {
                unsafe { SetTimer(Some(self.hwnd), TIMER_DRAG, 8, None) };
            }
            return;
        }
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_DRAG) };
        self.carry.set(None);
        if self.tiles.is_on() {
            return self.end_pull();
        }
        if self.is_over_side() {
            self.tiling.let_go_of_edge();
        }
        let end = self.tiling.end();
        if self.leave_aside() {
            return;
        }
        let Some((window, zone, monitor)) = end.filter(|_| !self.stage.is_shown()) else { return };
        let free = self.tiling.put(window, zone, monitor, &options);
        if let Some(free) = free.filter(|_| options.beside) {
            self.sync();
            let shown = self.stage.beside(&self.model.borrow(), id(window), free);
            match shown {
                Ok(true) => self.play(),
                Ok(false) => {}
                Err(e) => {
                    log!("beside: {e}");
                    self.stage.hide();
                }
            }
        }
    }

    /// Takes the window being dragged to the space beside when it is held at the side of the screen.
    fn carry_on(&self) {
        let Some(mut carry) = self.carry.get() else { return };
        let now = rect_of(carry.window);
        if !carry.moving {
            let same = (now.right - now.left, height(&now)) == (carry.from.right - carry.from.left, height(&carry.from));
            // One that filled the screen takes another size when it is dragged.
            let zoomed = self.tiling.was_zoomed();
            if !same && !zoomed {
                return self.carry.set(None);
            }
            carry.moving = (now.left - carry.from.left).abs() + (now.top - carry.from.top).abs() > 8;
        }
        let (screen, mouse) = (bounds(&monitors()), rustwin_core::win::cursor());
        let side = match mouse.x {
            // There it goes with the sets of stage mode, but not at the very edge.
            x if self.is_over_side() && x > screen.left => 0,
            x if x <= screen.left => -1,
            x if x >= screen.right - 1 => 1,
            _ => 0,
        };
        carry.edge = match carry.edge {
            _ if side == 0 || !carry.moving => None,
            Some((since, before)) if before == side => Some((since, before)),
            _ => Some((Instant::now(), side)),
        };
        let (first, again) = if self.organizes() { (HOLD_TILE, HOLD_TILE_AGAIN) } else { (HOLD, HOLD_AGAIN) };
        if carry.edge.is_none() {
            carry.wait = first;
        }
        let there_is = |side: i32| self.organizes() || self.model.borrow().beside(side).is_some();
        let ripe = carry.edge.filter(|(since, side)| since.elapsed() >= if there_is(*side) { carry.wait } else { HOLD_NEW });
        if let Some((_, side)) = ripe {
            (carry.edge, carry.wait) = (None, again);
            self.carry.set(Some(carry));
            return self.take_along(carry.window, side);
        }
        self.carry.set(Some(carry));
    }

    /// Goes to the space beside with a window that the user is still holding.
    fn take_along(&self, window: HWND, side: i32) {
        self.sync();
        let owner = id(root(window));
        let next = self.model.borrow().beside(side);
        let to = next.or_else(|| self.desktop_after(owner, side));
        let Some(to) = to.filter(|_| self.model.borrow().windows.contains_key(&owner)) else { return };
        self.tiling.let_go_of_edge();
        self.model.borrow_mut().send(owner, to);
        if self.config.borrow().spaces.animation {
            let slide = self.stage.slide(&self.model.borrow(), to, Some(owner), |id| self.turns.stays(id));
            if let Err(e) = slide {
                log!("slide: {e}");
                self.stage.hide();
            }
        }
        self.bring(Some(owner));
        self.commit(to);
        self.reseat(to);
        // It already has the keyboard, and taking it again would end the movement.
        self.front.set(owner);
        self.announce();
        self.play();
        self.pull_from_here();
    }

    fn on_timer(&self, timer: usize) {
        if timer == TIMER_DRAG {
            // The movement between spaces attends messages too.
            if !self.stage.is_shown() {
                let options = self.drag_options();
                if self.tiles.is_pulling() {
                    self.go_on_pulling();
                } else if self.is_over_side() {
                    self.tiling.let_go_of_edge();
                } else {
                    self.tiling.go_on(&options);
                }
                self.carry_on();
                self.reach_top();
                self.reach_side();
            }
            return;
        }
        if timer == TIMER_WATCH {
            return self.watch_sides();
        }
        if timer == TIMER_TILES {
            return self.watch_tiles();
        }
        let _ = unsafe { KillTimer(Some(self.hwnd), timer) };
        if timer == TIMER_SCREEN {
            self.drop_hand();
        }
        match timer {
            TIMER_NOTICE => {
                self.turns.soon.set(false);
                self.look_again();
            }
            TIMER_FOLLOW => self.follow(),
            TIMER_SETTLE => self.settle_tiles(),
            TIMER_ORDERED => self.look_at_order(),
            TIMER_WEIGH => self.weigh_front(),
            TIMER_ROW => self.open_row(),
            TIMER_UNSEEN => self.take_from_unseen(),
            TIMER_CLOSING => self.look_at_closing(),
            TIMER_TAKEN => drop(self.look_at_taken()),
            TIMER_DRAWER => self.tile_order(rustwin_core::mosaic::TileOrder::Drawer),
            TIMER_ORDER => {
                if let Some(order) = self.next.take() {
                    self.order(order);
                }
            }
            TIMER_LOST => self.make_way(),
            TIMER_KEYS => self.register(),
            TIMER_WARM => self.stage.warm(),
            TIMER_LOOK => {
                self.sync();
                self.changed();
            }
            TIMER_SCREEN => {
                self.stage.forget_looks();
                self.tiling.forget_looks();
                self.forget_tile_looks();
                self.warm_soon();
                // Windows brings to the screen those it finds out of it.
                let away: Vec<(Id, i32)> = {
                    let screen = bounds(&monitors());
                    let model = self.model.borrow();
                    let lost = model.windows.iter().filter(|(id, w)| w.home.is_some() && overlap(&rect_of(hwnd(**id)), &screen));
                    lost.map(|(id, _)| (*id, height(&screen) + 600)).collect()
                };
                for (id, down) in away {
                    let r = rect_of(hwnd(id));
                    move_to(hwnd(id), r.left, r.top + down);
                }
                self.build_sides();
                self.look_again();
            }
            _ => {}
        }
    }

    /// The options have changed. While windows move because of it, messages are attended, and another change may come: it
    /// waits until everything is in its place.
    fn reload(&self) {
        if self.reloads.get() > 0 {
            return self.reloads.set(2);
        }
        loop {
            self.reloads.set(1);
            self.follow_options();
            if self.reloads.replace(0) < 2 {
                return;
            }
        }
    }

    fn follow_options(&self) {
        corners::follow();
        let new = Config::load();
        let old = self.config.replace(new.clone());
        if old != new {
            self.stage.forget_looks();
            self.tiling.forget_looks();
            self.warm_soon();
        }
        if old.tiling != new.tiling || old.shortcuts != new.shortcuts || old.tiles.on != new.tiles.on {
            self.tries.set(0);
            self.register();
        }
        if old != new {
            self.forget_tile_looks();
        }
        // The one that goes leaves the windows as they were before the other one takes them.
        if old.tiles.on && !new.tiles.on {
            self.follow_tiles();
        }
        if old.stage != new.stage {
            self.drop_hand();
            self.follow_stage();
        }
        if new.tiles.on {
            self.follow_tiles();
        }
    }

    fn quit(&self) {
        self.stop_hearing();
        self.drop_hand();
        self.stage.hide();
        self.hear_births(false);
        self.turns.clear();
        self.leave_tiles();
        self.sync();
        let mut away = self.model.borrow().clone();
        bring_all_home(&mut away);
        self.model.replace(away);
        self.save();
        let_windows_dock(true);
        corners::leave();
        for hook in self.hooks.take() {
            let _ = unsafe { UnhookWinEvent(hook) };
        }
        unsafe { PostQuitMessage(0) };
    }
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, event: u32, hwnd: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object != OBJID_WINDOW.0 {
        return;
    }
    with(|h| match event {
        EVENT_SYSTEM_FOREGROUND => h.on_front(hwnd),
        EVENT_SYSTEM_MOVESIZESTART => h.on_drag(hwnd, true),
        EVENT_SYSTEM_MOVESIZEEND => h.on_drag(hwnd, false),
        EVENT_SYSTEM_MINIMIZESTART => h.on_minimize(hwnd),
        EVENT_SYSTEM_MINIMIZEEND => h.on_restore(hwnd),
        _ => {}
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if rustwin_core::win::is_for_an_installer(msg, l) {
        return LRESULT(0);
    }
    // Whoever asks only waits to know whether it is for this one.
    if msg == ipc::spaces_message() && w.0 == SpacesOrder::Bring as usize && unsafe { InSendMessage() }.as_bool() {
        let mine = resting::is_resting(HWND(l.0 as *mut _));
        let posted = mine && unsafe { PostMessageW(Some(hwnd), msg, w, l) }.is_ok();
        return LRESULT(posted as isize);
    }
    let handled = with(|h| {
        match msg {
            WM_HOTKEY if w.0 >= tiles::TILE_KEYS as usize => {
                if let Some(order) = tiles::order_of(w.0 as i32) {
                    h.tile_order(order);
                }
            }
            WM_HOTKEY => {
                if let Some(order) = SpacesOrder::from_wparam(WPARAM(w.0 % ANOTHER as usize)) {
                    h.order(order);
                }
            }
            WM_TIMER => h.on_timer(w.0),
            MSG_FOLLOW => h.on_timer(TIMER_FOLLOW),
            MSG_ROW => h.look_from_row(),
            WM_DISPLAYCHANGE => unsafe {
                SetTimer(Some(hwnd), TIMER_SCREEN, 1200, None);
            },
            // The bar or the dock take another room.
            WM_SETTINGCHANGE if w.0 as u32 == SPI_SETWORKAREA.0 && h.tiles.is_on() => h.look_soon(),
            m if m == ipc::spaces_message() => match SpacesOrder::from_wparam(w) {
                Some(SpacesOrder::PutAway) => h.put_away(HWND(l.0 as *mut _)),
                Some(SpacesOrder::Bring) => h.bring_back(HWND(l.0 as *mut _)),
                Some(order) => h.order(order),
                None => {}
            },
            m if m == ipc::command_message() => {
                if matches!(Command::from_wparam(w), Some(Command::Quit)) {
                    h.quit();
                }
            }
            m if m == ipc::tiles_message() => {
                if let Some(order) = rustwin_core::mosaic::TileOrder::from_code(w.0) {
                    h.tile_order(order);
                }
            }
            grip::MSG_TAKE => h.pull(w.0, HWND(l.0 as *mut _)),
            grip::MSG_LEAVE => {
                let _ = unsafe { KillTimer(Some(hwnd), TIMER_DRAG) };
                h.end_pull();
            }
            grip::MSG_WHEEL => h.on_wheel(w.0 == 1, l.0 == 1),
            marks::MSG_CHOSEN => h.choose_in_group(w.0 as Id),
            marks::MSG_VEIL => h.shut_drawer(),
            marks::MSG_SEAM => h.pull_seam(),
            m if m == ipc::config_message() => h.reload(),
            m if m == h.shell_hook => {
                match w.0 as u32 {
                    HSHELL_WINDOWCREATED | HSHELL_WINDOWDESTROYED => h.look_soon(),
                    BLINKS => h.on_blink(HWND(l.0 as *mut _)),
                    _ => {}
                }
            }
            #[cfg(debug_assertions)]
            m if m == unsafe { RegisterWindowMessageW(windows::core::w!("RustWin.Spaces.Debug")) } => {
                log!("STATE {} | {} | {}", h.model.borrow().write(), h.stage.describe(), h.describe_turns());
                log!("{}", h.describe_tiles());
                // Everything moves but the real windows: to look at it on a computer in use. Half of them go to a space
                // that does not exist.
                if w.0 > 0 {
                    let mut model = h.model.borrow().clone();
                    model.add();
                    let all: Vec<Id> = applications().iter().map(|(id, _)| *id).collect();
                    model.sync(&applications());
                    if w.0 == 1 {
                        all.iter().skip(1).step_by(2).for_each(|id| model.send(*id, 1));
                    }
                    let shown = h.stage.slide(&model, if w.0 == 1 { 1 } else { 0 }, None, |_| true);
                    log!("REHEARSAL {shown:?}");
                    if w.0 == 2 {
                        std::thread::sleep(Duration::from_millis(700));
                    }
                    h.stage.run();
                    h.stage.hide();
                }
            }
            _ => return false,
        }
        true
    });
    if handled == Some(true) { LRESULT(0) } else { unsafe { DefWindowProcW(hwnd, msg, w, l) } }
}
