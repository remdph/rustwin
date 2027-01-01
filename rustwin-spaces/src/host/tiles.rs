//! Tiling mode: brings to the real windows what the board of [`crate::tiles`] says, and does what the user asks for.

use super::*;
use crate::grip;
use crate::marks::{Bars, Hold, Line, NAMES, Seams, Veil, seam_at};
use crate::model::DRAWER;
use crate::model::MOST;
use crate::resting;
use crate::ring::Look as Ring;
use crate::sheet::Poses;
use crate::tiles::tree::Edges;
use crate::tiles::{Board, Kind, Look, Mins, Room, Seen, Spot, Stands, Tabs, beside, half, nearest, seams, spread};
use crate::tiling::{can_change_size, with_border, work_area};
use rustwin_core::config::{self, TilesOptions};
use rustwin_core::gfx::RectF;
use rustwin_core::theme::{self, Theme};
use rustwin_core::mosaic::{self, TileOrder, Way};
use rustwin_core::win::{cursor, fullscreen, is_out_of_reach, process_path, visible_frame, window_pid, window_text};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use windows::Win32::Foundation::COLORREF;
use windows::Win32::Graphics::Dwm::DwmFlush;

/// How often it looks at the mouse, and how many times it does between looks at the windows. In milliseconds.
const WATCH: u32 = 40;
const WINDOWS: u32 = 4;
/// How long programs have to take their place before it looks whether they did.
const SETTLE: u32 = 140;

/// How many windows a desktop has on each monitor when this mode comes. The rest go to other desktops.
const TOGETHER: usize = 4;

/// The size of a small one that goes everywhere, in device-independent pixels.
const POP: (f32, f32) = (1300.0, 900.0);
/// How much of itself a window lets through when the user wants to see behind it.
const SHEER: u8 = 230;
/// What a place has to be from the one asked for to be another one. Nobody moves for less, but each one is told again until
/// it is where it was told.
const NEAR: f32 = 2.0;
const EXACT: f32 = 0.6;

/// What a window needs to be comfortable, whatever its program says, and the smallest tile. In device-independent pixels.
const COMFORT: (f32, f32) = (420.0, 280.0);
const LEAST: (f32, f32) = (170.0, 110.0);
/// How long a program has to take a size before it is given the next one, while the user changes it.
const BUSY: Duration = Duration::from_millis(90);

/// What the mouse needs to see of a window to go to it.
const WELL_SEEN: f32 = 0.4;

/// The buttons that a window in a tile does not have.
const BUTTONS: u32 = WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0;

/// How a window was before it had a tile.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
struct Before {
    pid: u32,
    r: crate::model::Rect4,
    zoomed: bool,
    /// The buttons of its title that were taken out.
    buttons: u32,
}

/// What is kept from one time to the next.
#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Kept {
    board: Board,
    before: HashMap<Id, Before>,
    /// See [`Tiles::mins`].
    limits: Mins,
    /// See [`Tiles::moved`] and [`Tiles::made`].
    moved: HashMap<Id, (u32, u32)>,
    made: HashSet<u32>,
}

/// A window that the user is taking somewhere, or whose size they are changing.
struct Pull {
    window: HWND,
    from: RECT,
    at: POINT,
    /// The board when it began: each step begins again from there.
    start: Board,
    /// Its own program moves it, and not this one.
    native: bool,
    moving: bool,
    sizing: Option<Edges>,
    /// Whether it goes with the mouse from side to side, and up and down.
    ways: (bool, bool),
    /// Where it would go.
    drop: Option<(Id, Way)>,
    /// What each window was told last while its size changes, and when.
    told: HashMap<Id, (RECT, Instant)>,
    /// What has the mouse when it was taken from the program.
    hold: Option<Hold>,
}

#[derive(Default)]
pub struct Tiles {
    board: RefCell<Option<Board>>,
    usual: Cell<Kind>,
    before: RefCell<HashMap<Id, Before>>,
    /// Those that do not take less than some size, whoever asks.
    mins: RefCell<Mins>,
    /// The smallest size that each program says. Below it, it does not show everything.
    needs: RefCell<Mins>,
    /// Windows that do not take the place they are given: it, and how many times they were told.
    told: RefCell<HashMap<Id, (RectF, u32)>>,
    /// The borders of each window that are not seen.
    borders: RefCell<HashMap<Id, RECT>>,
    /// The place that each window has been given. One that does not take it is not a reason to move anything again.
    asked: RefCell<HashMap<Id, RectF>>,
    spots: RefCell<Vec<(usize, Spot)>>,
    tabs: RefCell<Vec<(Tabs, f32)>>,
    /// Those of a tape that do not fit on the screen now.
    hidden: RefCell<HashSet<Id>>,
    /// The monitor in use, where new windows go.
    monitor: Cell<usize>,
    /// The space where the user was before, by its name, and those that were made only because they were asked for.
    former: Cell<Option<u32>>,
    made: RefCell<HashSet<u32>>,
    /// Those that went to another desktop when this mode came because there were too many: from which one, and to which.
    moved: RefCell<HashMap<Id, (u32, u32)>>,
    sheer: RefCell<HashSet<Id>>,
    /// Those whose program believes that it has the whole screen.
    inside: RefCell<HashSet<Id>>,
    /// Whether each window is of those that do not go in tiles.
    free: RefCell<HashMap<Id, bool>>,
    pull: RefCell<Option<Pull>>,
    mouse: Cell<POINT>,
    ticks: Cell<u32>,
    line: RefCell<Option<Line>>,
    bars: RefCell<Option<Bars>>,
    seams: RefCell<Option<Seams>>,
    veil: RefCell<Option<Veil>>,
    saved: RefCell<String>,
    reported: Cell<Option<usize>>,
}

fn file() -> std::path::PathBuf {
    log::data_dir().join("tiles.json")
}

fn to_f(r: &RECT) -> RectF {
    RectF { left: r.left as f32, top: r.top as f32, right: r.right as f32, bottom: r.bottom as f32 }
}

fn to_r(r: &RectF) -> RECT {
    RECT { left: r.left.round() as i32, top: r.top.round() as i32, right: r.right.round() as i32, bottom: r.bottom.round() as i32 }
}

fn style(window: HWND) -> u32 {
    unsafe { GetWindowLongPtrW(window, GWL_STYLE) as u32 }
}

fn is_zoomed(window: HWND) -> bool {
    unsafe { IsZoomed(window) }.as_bool()
}

/// Whether a window is seen right there, or as `near` as that.
fn sits(window: HWND, r: &RectF, near: f32) -> bool {
    let near = |a: i32, b: f32| (a as f32 - b).abs() <= near;
    let there = |f: RECT| near(f.left, r.left) && near(f.top, r.top) && near(f.right, r.right) && near(f.bottom, r.bottom);
    !is_zoomed(window) && visible_frame(window).is_some_and(there)
}

/// How far the real sides of a window are from what is seen of it. Windows takes a moment to know it after a change, and a
/// maximized one has other borders, which are out of sight: then it is what nearly all of them have.
fn borders(window: HWND) -> Option<RECT> {
    let b = with_border(window, &RECT::default());
    let b = RECT { left: -b.left, top: -b.top, ..b };
    let good = |side: i32| (0..=32).contains(&side);
    (!is_zoomed(window) && good(b.left) && good(b.top) && good(b.right) && good(b.bottom) && b.left == b.right).then_some(b)
}

fn usual_borders(window: HWND) -> RECT {
    let usual = unsafe { GetSystemMetrics(SM_CXSIZEFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER) } - 1;
    let side = if can_change_size(window) { usual } else { 0 };
    RECT { left: side, top: 0, right: side, bottom: side }
}

/// Takes a window out of being maximized, straight to a place.
fn unzoom(window: HWND, r: &RECT) {
    let mut placement = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    unsafe {
        if GetWindowPlacement(window, &mut placement).is_err() {
            return;
        }
        // Those coordinates begin at the work area of the first monitor.
        let mut work = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut work).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        placement.rcNormalPosition = RECT { left: r.left - work.left, top: r.top - work.top, right: r.right - work.left, bottom: r.bottom - work.top };
        placement.showCmd = SW_SHOWNOACTIVATE.0 as u32;
        let _ = SetWindowPlacement(window, &placement);
    }
}

/// Puts a window exactly there. Its program is not asked before, because it would not go below the smallest size that it
/// wants, and tiles would be one over another: it finds out when it is done, as with the ones of Hyprland.
fn put(window: HWND, r: &RECT) {
    if is_zoomed(window) {
        unzoom(window, r);
    }
    if is_out_of_reach(window) {
        return resize_to(window, r, false);
    }
    ipc::wake(window);
    let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS | SWP_NOSENDCHANGING;
    let _ = unsafe { SetWindowPos(window, None, r.left, r.top, width(r), height(r), flags) };
}

/// By which side the mouse has a window whose size is changing, and whether it goes from side to side and up and down.
fn taken_by(window: HWND) -> Option<(Edges, (bool, bool))> {
    let p = cursor();
    let at = (p.y as i16 as u16 as isize) << 16 | p.x as i16 as u16 as isize;
    let mut hit = 0;
    unsafe { SendMessageTimeoutW(window, WM_NCHITTEST, WPARAM(0), LPARAM(at), SMTO_ABORTIFHUNG, 60, Some(&mut hit)) };
    let side = |left, top, ways| Some((Edges { left, top }, ways));
    match hit as u32 {
        HTLEFT => return side(true, false, (true, false)),
        HTRIGHT => return side(false, false, (true, false)),
        HTTOP => return side(false, true, (false, true)),
        HTBOTTOM => return side(false, false, (false, true)),
        HTTOPLEFT => return side(true, true, (true, true)),
        HTTOPRIGHT => return side(false, true, (true, true)),
        HTBOTTOMLEFT => return side(true, false, (true, true)),
        HTBOTTOMRIGHT | HTSIZE => return side(false, false, (true, true)),
        _ => {}
    }
    // The mouse is not there any more, if it goes fast. Its picture still says what it was doing.
    let mut info = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
    unsafe { GetCursorInfo(&mut info) }.ok()?;
    let is = |name| unsafe { LoadCursorW(None, name) }.is_ok_and(|c| c == info.hCursor);
    let ways = match () {
        _ if is(IDC_SIZEWE) => (true, false),
        _ if is(IDC_SIZENS) => (false, true),
        _ if is(IDC_SIZENWSE) || is(IDC_SIZENESW) => (true, true),
        _ => return None,
    };
    let r = rect_of(window);
    side(ways.0 && p.x < (r.left + r.right) / 2, ways.1 && p.y < (r.top + r.bottom) / 2, ways)
}

/// The smallest size that a program says that its window can have, as it is seen.
fn least_size(window: HWND) -> Option<(f32, f32)> {
    let (mut info, mut answer) = (MINMAXINFO::default(), 0);
    let asked = unsafe { SendMessageTimeoutW(window, WM_GETMINMAXINFO, WPARAM(0), LPARAM(&raw mut info as isize), SMTO_ABORTIFHUNG, 80, Some(&mut answer)) };
    let (outer, seen) = (rect_of(window), visible_frame(window)?);
    let border = (width(&outer) - width(&seen), height(&outer) - height(&seen));
    let least = (info.ptMinTrackSize.x - border.0, info.ptMinTrackSize.y - border.1);
    (asked.0 != 0 && least.0 > 0 && least.1 > 0).then_some((least.0 as f32, least.1 as f32))
}

/// Over all the others, or like them.
fn set_over_all(window: HWND, on: bool) {
    we_move();
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS;
    let _ = unsafe { SetWindowPos(window, Some(if on { HWND_TOPMOST } else { HWND_NOTOPMOST }), 0, 0, 0, 0, flags) };
}

/// Takes some buttons out of the title of a window, or gives them back. Programs that draw their own title keep them: there
/// they do nothing, because the window goes back to its tile.
fn change_buttons(window: HWND, take: u32, give: u32) {
    let now = style(window);
    let wanted = now & !take | give;
    if now == wanted || unsafe { IsHungAppWindow(window) }.as_bool() {
        return;
    }
    unsafe {
        SetWindowLongPtrW(window, GWL_STYLE, wanted as isize);
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_FRAMECHANGED | SWP_ASYNCWINDOWPOS;
        let _ = SetWindowPos(window, None, 0, 0, 0, 0, flags);
    }
}

/// How much a window lets through, or nothing.
fn set_sheer(window: HWND, on: bool) {
    unsafe {
        let ex = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let layered = WS_EX_LAYERED.0 as isize;
        if on {
            SetWindowLongPtrW(window, GWL_EXSTYLE, ex | layered);
            let _ = SetLayeredWindowAttributes(window, COLORREF(0), SHEER, LWA_ALPHA);
        } else {
            let _ = SetLayeredWindowAttributes(window, COLORREF(0), 255, LWA_ALPHA);
            SetWindowLongPtrW(window, GWL_EXSTYLE, ex & !layered);
        }
    }
}

/// A video that goes over everything, as browsers call it in each language.
fn is_small_video(title: &str) -> bool {
    let title = title.to_lowercase();
    ["picture-in-picture", "picture in picture", "imagen en imagen", "imagen con imagen", "bild-in-bild", "image dans l'image", "incrustation vid"].iter().any(|t| title.contains(t))
}

impl Tiles {
    pub fn is_on(&self) -> bool {
        self.board.borrow().is_some()
    }

    pub fn knows(&self, id: Id) -> bool {
        self.board.borrow().as_ref().is_some_and(|b| b.knows(id))
    }

    /// Whether there is room on the screen for a window. Those of a tape go beyond it.
    pub fn stays(&self, id: Id) -> bool {
        !self.hidden.borrow().contains(&id)
    }

    pub fn is_pulling(&self) -> bool {
        self.pull.borrow().is_some()
    }

    fn with<R>(&self, f: impl FnOnce(&mut Board) -> R) -> Option<R> {
        self.board.borrow_mut().as_mut().map(f)
    }

    fn ask<R>(&self, f: impl FnOnce(&Board) -> R) -> Option<R> {
        self.board.borrow().as_ref().map(f)
    }

    /// Where a window has to be for what is seen of it to be at `r`.
    fn outer(&self, window: HWND, r: &RectF) -> RECT {
        let mut known = self.borders.borrow_mut();
        let b = match known.get(&id(window)) {
            Some(b) => *b,
            None => match borders(window) {
                Some(b) => *known.entry(id(window)).or_insert(b),
                None => usual_borders(window),
            },
        };
        let r = to_r(r);
        RECT { left: r.left - b.left, top: r.top - b.top, right: r.right + b.right, bottom: r.bottom + b.bottom }
    }

    /// Where a window is seen, or would be if it was not as large as the screen.
    fn tile_of(&self, id: Id) -> Option<(usize, RectF)> {
        self.spots.borrow().iter().find(|(_, s)| s.id == id).map(|(m, s)| (*m, s.tile))
    }
}

impl Host {
    fn tiles_options(&self) -> TilesOptions {
        self.config.borrow().tiles.clone()
    }

    fn room(&self, list: &[Monitor], monitor: usize, drawer: bool) -> Room {
        let (options, m) = (self.tiles_options(), &list[monitor]);
        let (work, whole) = (to_f(&work_area(m)), to_f(&m.rect));
        let mut margin = if options.tight { 0.0 } else { options.margin * m.scale };
        if drawer {
            // What is behind is seen around them.
            margin += (work.right - work.left).min(work.bottom - work.top) * 0.05;
        }
        let area = RectF { left: work.left + margin, top: work.top + margin, right: work.right - margin, bottom: work.bottom - margin };
        let next_to = |left: bool| list.iter().any(|o| if left { o.rect.right == m.rect.left } else { o.rect.left == m.rect.right } && o.rect.top < m.rect.bottom && m.rect.top < o.rect.bottom);
        Room { area, whole, left: next_to(true), right: next_to(false) }
    }

    fn tile_look(&self, scale: f32) -> Look {
        let options = self.tiles_options();
        Look { gap: if options.tight { 0.0 } else { (options.gap * scale).round() }, tabs: (NAMES * scale).round(), square: options.square, least: (LEAST.0 * scale, LEAST.1 * scale) }
    }

    fn areas(&self, list: &[Monitor]) -> Vec<RectF> {
        (0..list.len()).map(|m| self.room(list, m, false).area).collect()
    }

    fn space_now(&self) -> u32 {
        let model = self.model.borrow();
        model.spaces[model.current]
    }

    // It comes and goes.

    /// Does what the settings say about tiling mode.
    pub(super) fn follow_tiles(&self) {
        let options = self.tiles_options();
        self.tiles.usual.set(Kind::read(&options.layout));
        grip::use_mac_keys(self.config.borrow().keyboard.shortcuts != "windows");
        match (options.on, self.tiles.is_on()) {
            (true, false) => self.begin_tiles(),
            (false, true) => self.end_tiles(),
            (true, true) => self.retile(None),
            (false, false) => {}
        }
    }

    fn begin_tiles(&self) {
        let kept: Kept = std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let alive: HashMap<Id, u32> = applications().into_iter().collect();
        self.tiles.before.replace(kept.before.into_iter().filter(|(id, b)| alive.get(id) == Some(&b.pid)).collect());
        self.tiles.board.replace(Some(kept.board));
        self.tiles.mins.replace(kept.limits);
        self.tiles.moved.replace(kept.moved);
        self.tiles.made.replace(kept.made);
        // When RustWin comes back they are already as the user wants them.
        let fresh = self.tiles.before.borrow().is_empty();
        self.tiles.bars.replace(Some(Bars::new()));
        match Line::new() {
            Ok(line) => drop(self.tiles.line.replace(Some(line))),
            Err(e) => log!("line around the window in use: {e}"),
        }
        match Seams::new() {
            Ok(seams) => drop(self.tiles.seams.replace(Some(seams))),
            Err(e) => log!("between the tiles: {e}"),
        }
        let front = id(root(unsafe { GetForegroundWindow() }));
        self.tiles.monitor.set(monitor_at(&monitors(), cursor()));
        self.hear_births(true);
        if fresh {
            self.spread_out();
        }
        grip::start(self.hwnd);
        unsafe { SetTimer(Some(self.hwnd), TIMER_TILES, WATCH, None) };
        self.retile(Some(front).filter(|f| self.model.borrow().windows.contains_key(f)));
        log!("tiling mode on: {} windows", self.tiles.before.borrow().len());
    }

    /// Too many windows in one desktop would be too small to work with: the last ones used stay, and the rest go to the next
    /// desktops, which are made if they are not there.
    fn spread_out(&self) {
        self.sync();
        let list = monitors();
        let all: Vec<Stands> = {
            let model = self.model.borrow();
            let stands = |id: Id| {
                let (window, placed) = (hwnd(id), model.windows.get(&id)?);
                let desktop = model.spaces.iter().position(|s| *s == placed.space)?;
                let r = placed.home.map_or_else(|| super::turns::normal_rect(window), |home| unpack(&home));
                let in_tile = is_movable(window) && !tasks::is_minimized(window) && !self.is_free(window);
                in_tile.then(|| Stands { id, desktop, monitor: super::turns::monitor_of(&list, &r) })
            };
            applications().into_iter().filter_map(|(id, _)| stands(id)).collect()
        };
        let moves = spread(&all, TOGETHER, MOST);
        for (id, to) in &moves {
            self.make_desktops(*to);
            let from = self.model.borrow().windows[id].space;
            self.model.borrow_mut().send(*id, *to);
            let name = self.model.borrow().windows[id].space;
            self.tiles.moved.borrow_mut().insert(*id, (from, name));
        }
        if !moves.is_empty() {
            self.announce();
            log!("{} windows go to other desktops", moves.len());
        }
    }

    /// The desktops up to one of them, if there can be that many. They go when nobody is there.
    fn make_desktops(&self, last: usize) {
        while self.model.borrow().spaces.len() <= last {
            let Some(at) = self.model.borrow_mut().add() else { break };
            let name = self.model.borrow().spaces[at];
            self.tiles.made.borrow_mut().insert(name);
        }
    }

    /// A new desktop after the last one, for a window that the user takes beyond it, in any mode. It goes when nobody is
    /// there. A window that is alone would only leave an empty one behind.
    pub(super) fn desktop_after(&self, owner: Id, side: i32) -> Option<usize> {
        let (last, alone) = {
            let m = self.model.borrow();
            let here = m.windows.get(&owner)?.space;
            (m.spaces.len(), !m.windows.iter().any(|(id, w)| *id != owner && w.space == here))
        };
        if side < 0 || alone || last >= MOST {
            return None;
        }
        self.make_desktops(last);
        (self.model.borrow().spaces.len() > last).then_some(last)
    }

    /// Those that went to another desktop because there were too many come back, unless the user has taken them elsewhere.
    fn gather(&self) {
        let moved = self.tiles.moved.take();
        let place = |name: u32| self.model.borrow().spaces.iter().position(|s| *s == name);
        let back: Vec<(Id, usize)> = {
            let model = self.model.borrow();
            let still = |id: &Id, to: u32| model.windows.get(id).is_some_and(|w| w.space == to);
            moved.iter().filter(|(id, (_, to))| still(id, *to)).filter_map(|(id, (from, _))| Some((*id, place(*from)?))).collect()
        };
        // The user is in a desktop that is about to go: they come back with its windows.
        let here = self.space_now();
        if self.tiles.made.borrow().contains(&here) {
            let front = self.front.get();
            let to = back.iter().find(|(id, _)| *id == front).or(back.first()).map_or(0, |b| b.1);
            self.go(to, None);
        }
        back.into_iter().for_each(|(id, to)| self.model.borrow_mut().send(id, to));
        self.trim_desktops();
        self.tiles.made.take();
    }

    /// Every window goes back to where it was.
    fn end_tiles(&self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_TILES) };
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_SETTLE) };
        grip::stop();
        self.hear_births(false);
        self.close_drawer();
        self.gather();
        // Those kept apart have nowhere else to be.
        let here = self.model.borrow().current;
        let apart: Vec<Id> = self.model.borrow().windows.iter().filter(|(_, w)| w.space == DRAWER).map(|(id, _)| *id).collect();
        apart.iter().for_each(|id| self.model.borrow_mut().send(*id, here));
        self.take_marks();
        self.leave_windows();
        self.tiles.board.replace(None);
        self.tiles.hidden.take();
        self.tiles.spots.take();
        self.tiles.asked.take();
        let before = self.tiles.before.take();
        let on_screen: Vec<(Id, RECT)> = before.iter().filter(|(id, _)| !tasks::is_minimized(hwnd(**id)) && self.model.borrow().is_here(**id)).map(|(id, b)| (*id, unpack(&b.r))).collect();
        for (id, b) in &before {
            if let Some(w) = self.model.borrow_mut().windows.get_mut(id).filter(|w| w.home.is_some()) {
                w.home = Some(b.r);
                let (r, down) = (unpack(&b.r), height(&bounds(&monitors())) + 600);
                put(hwnd(*id), &RECT { top: r.top + down, bottom: r.bottom + down, ..r });
            }
        }
        self.move_all(None, on_screen);
        for (id, _) in before.iter().filter(|(_, b)| b.zoomed) {
            let _ = unsafe { ShowWindowAsync(hwnd(*id), SW_MAXIMIZE) };
        }
        let _ = std::fs::remove_file(file());
        self.tell_tiles();
        log!("tiling mode off");
    }

    fn take_marks(&self) {
        self.tiles.line.replace(None);
        self.tiles.seams.replace(None);
        if let Some(bars) = self.tiles.bars.take() {
            bars.forget_looks();
        }
        self.tiles.veil.replace(None);
        self.tiles.tabs.take();
        self.stage.underline(None);
    }

    /// Gives windows back what was taken from them, but not their place.
    fn leave_windows(&self) {
        for (id, b) in self.tiles.before.borrow_mut().iter_mut() {
            change_buttons(hwnd(*id), 0, std::mem::take(&mut b.buttons));
        }
        self.tiles.sheer.take().into_iter().for_each(|id| set_sheer(hwnd(id), false));
        self.tiles.ask(|b| b.pops().iter().for_each(|id| set_over_all(hwnd(*id), false)));
    }

    /// RustWin is closing. It will find everything as it was when it comes back.
    pub(super) fn leave_tiles(&self) {
        if self.tiles.is_on() {
            grip::stop();
            self.save_tiles();
            self.leave_windows();
            self.save_tiles();
            self.take_marks();
            self.hear_births(false);
        }
    }

    pub(super) fn forget_tile_looks(&self) {
        self.stage.underline(None);
        if let Some(bars) = &*self.tiles.bars.borrow() {
            bars.forget_looks();
        }
    }

    fn save_tiles(&self) {
        let Some(board) = self.tiles.board.borrow().clone() else { return };
        let text = serde_json::to_string(&Kept { board, before: self.tiles.before.borrow().clone(), limits: self.tiles.mins.borrow().clone(), moved: self.tiles.moved.borrow().clone(), made: self.tiles.made.borrow().clone() }).unwrap_or_default();
        if *self.tiles.saved.borrow() != text {
            if let Err(e) = std::fs::write(file(), &text) {
                log!("save the tiles: {e}");
            }
            self.tiles.saved.replace(text);
        }
    }

    /// Tells the bar how the windows of this desktop are put.
    fn tell_tiles(&self) {
        let state = self.tiles.ask(|b| match b.kind(self.space_now(), self.tiles.monitor.get(), self.tiles.usual.get()) {
            Kind::Tiles => ipc::TILES_TILES,
            Kind::Scroll => ipc::TILES_SCROLL,
            Kind::Float => ipc::TILES_FLOAT,
        });
        let state = state.unwrap_or(0);
        if self.tiles.reported.replace(Some(state)) != Some(state) {
            ipc::post(ipc::DESKTOP_CLASS, ipc::tiles_state_message(), WPARAM(state), LPARAM(0));
        }
    }

    // Who is who.

    /// Whether a window is of those that are not in tiles: it cannot change its size, it is over all the others, it is a
    /// dialog, or the user said so.
    fn is_free(&self, window: HWND) -> bool {
        if let Some(known) = self.tiles.free.borrow().get(&id(window)) {
            return *known;
        }
        let ex = WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32);
        let program = process_path(window_pid(window)).and_then(|p| Some(p.file_name()?.to_string_lossy().to_lowercase())).unwrap_or_default();
        let (title, class) = (window_text(window), class_name(window));
        let listed = self.tiles_options().floats.split([',', ';']).map(|p| p.trim().to_lowercase()).any(|p| !p.is_empty() && program.trim_end_matches(".exe") == p.trim_end_matches(".exe"));
        let free = !can_change_size(window)
            || is_out_of_reach(window)
            || (ex & (WS_EX_TOPMOST | WS_EX_DLGMODALFRAME | WS_EX_TOOLWINDOW)).0 != 0
            || class == "OperationStatusWindow"
            || class == "#32770" && style(window) & WS_MAXIMIZEBOX.0 == 0
            || fullscreen(window).is_some()
            // Its friends and its settings. The main one is called like the program.
            || program == "steamwebhelper.exe" && title != "Steam"
            || listed;
        self.tiles.free.borrow_mut().insert(id(window), free);
        free
    }

    /// Looks at the windows there are, and gives the new ones a place on the board.
    fn take_in(&self) {
        let list = monitors();
        let (areas, model, all) = (self.areas(&list), self.model.borrow().clone(), applications());
        let here = self.tiles.monitor.get().min(list.len().saturating_sub(1));
        self.tiles.monitor.set(here);
        let mut seen = Vec::new();
        for (owner, pid) in &all {
            let window = hwnd(*owner);
            let Some(placed) = model.windows.get(owner).filter(|_| is_movable(window)) else { continue };
            let r = placed.home.map_or_else(|| super::turns::normal_rect(window), |home| unpack(&home));
            // One in a tile is on its way back.
            let minimized = tasks::is_minimized(window) && self.tiles.ask(|b| b.is_tile(*owner)) != Some(true);
            if !minimized && !self.tiles.before.borrow().contains_key(owner) {
                let zoomed = is_zoomed(window);
                let r = if zoomed { crate::tiling::before_zoom(window) } else { r };
                self.tiles.before.borrow_mut().insert(*owner, Before { pid: *pid, r: pack(&r), zoomed, buttons: 0 });
            }
            seen.push(Seen { id: *owner, space: placed.space, monitor: super::turns::monitor_of(&list, &r), minimized, free: self.is_free(window) });
        }
        let gone = |id: &Id| !all.iter().any(|(owner, _)| owner == id);
        self.tiles.before.borrow_mut().retain(|id, _| !gone(id));
        self.tiles.free.borrow_mut().retain(|id, _| !gone(id));
        [&self.tiles.mins, &self.tiles.needs].iter().for_each(|sizes| sizes.borrow_mut().retain(|id, _| !gone(id)));
        self.tiles.told.borrow_mut().retain(|id, _| !gone(id));
        self.tiles.asked.borrow_mut().retain(|id, _| !gone(id));
        self.tiles.borders.borrow_mut().retain(|id, _| !gone(id));
        [&self.tiles.sheer, &self.tiles.inside].iter().for_each(|set| set.borrow_mut().retain(|id| !gone(id)));
        for s in seen.iter().filter(|s| !s.free && !s.minimized && !self.tiles.needs.borrow().contains_key(&s.id)) {
            let least = least_size(hwnd(s.id)).unwrap_or_default();
            self.tiles.needs.borrow_mut().insert(s.id, least);
        }
        let needs: Mins = {
            let (scale, gap) = (list[here].scale, self.tile_look(list[here].scale).gap);
            let comfortable = |(w, h): &(f32, f32)| (w.max(COMFORT.0 * scale) + gap, h.max(COMFORT.1 * scale) + gap);
            self.tiles.needs.borrow().iter().map(|(id, least)| (*id, comfortable(least))).collect()
        };
        let usual = self.tiles.usual.get();
        let new: Vec<Id> = seen.iter().filter(|s| !self.tiles.knows(s.id)).map(|s| s.id).collect();
        self.tiles.with(|b| {
            b.know_needs(needs);
            b.sync(&seen, here, &areas, usual);
            for id in new.iter().filter(|id| is_small_video(&window_text(hwnd(**id)))) {
                b.set_pop(*id);
            }
        });
        let managed = self.tiles.ask(|b| all.iter().filter(|(id, _)| b.knows(*id)).map(|(id, _)| *id).collect::<Vec<_>>());
        grip::know(managed.unwrap_or_default());
    }

    /// Takes the buttons out of the windows in tiles, and gives them back to those that are free.
    fn dress_windows(&self) {
        let mut before = self.tiles.before.borrow_mut();
        for (owner, b) in before.iter_mut() {
            let window = hwnd(*owner);
            if self.tiles.ask(|board| board.is_tile(*owner)) == Some(true) {
                let has = style(window) & BUTTONS;
                if has != 0 && !is_out_of_reach(window) {
                    change_buttons(window, has, 0);
                    b.buttons |= has;
                }
            } else if b.buttons != 0 {
                change_buttons(window, 0, std::mem::take(&mut b.buttons));
            }
        }
    }

    // Where they go.

    /// What has to move now in this space. The others are left ready out of the screen.
    fn lay_out(&self) -> Vec<(Id, RECT)> {
        let list = monitors();
        let screen = bounds(&list);
        let (spaces, drawer) = { let m = self.model.borrow(); (m.spaces.clone(), m.drawer) };
        let current = self.space_now();
        let mins = self.tiles.mins.borrow().clone();
        let (mut places, mut spots_now, mut tabs_now, mut hidden) = (Vec::new(), Vec::new(), Vec::new(), HashSet::new());
        for space in spaces.into_iter().chain([DRAWER]) {
            let on_screen = space == current || space == DRAWER && drawer;
            for (m, monitor) in list.iter().enumerate() {
                let (room, look) = (self.room(&list, m, space == DRAWER), self.tile_look(monitor.scale));
                let Some((spots, tabs)) = self.tiles.with(|b| b.arrange(space, m, &room, &look, &mins)) else { continue };
                for spot in &spots {
                    let window = hwnd(spot.id);
                    if tasks::is_minimized(window) {
                        continue;
                    }
                    let target = self.tiles.outer(window, &spot.r);
                    let mut model = self.model.borrow_mut();
                    let Some(placed) = model.windows.get_mut(&spot.id) else { continue };
                    match placed.home {
                        Some(_) if on_screen && spot.seen => places.push((spot.id, target)),
                        None if on_screen => {
                            if is_zoomed(window) || !sits(window, &spot.r, NEAR) && self.tiles.asked.borrow().get(&spot.id) != Some(&spot.r) {
                                places.push((spot.id, target));
                            }
                        }
                        Some(home) if home != pack(&target) => {
                            placed.home = Some(pack(&target));
                            let down = height(&screen) + 600;
                            put(window, &RECT { top: target.top + down, bottom: target.bottom + down, ..target });
                        }
                        _ => {}
                    }
                    if on_screen && !spot.seen {
                        hidden.insert(spot.id);
                    }
                    self.tiles.asked.borrow_mut().insert(spot.id, spot.r);
                }
                if on_screen {
                    spots_now.extend(spots.into_iter().map(|s| (m, s)));
                    tabs_now.extend(tabs.into_iter().map(|t| (t, monitor.scale)));
                }
            }
        }
        self.tiles.spots.replace(spots_now);
        self.tiles.tabs.replace(tabs_now);
        self.tiles.hidden.replace(hidden);
        places
    }

    /// Where each window in a tile would be if one of them went to a desktop, or where they are. A desktop past the last one
    /// is a new one.
    pub(super) fn foresee(&self, sent: Option<(Id, usize)>) -> Vec<(Id, RECT)> {
        let Some(mut board) = self.tiles.board.borrow().clone() else { return Vec::new() };
        let (list, mins) = (monitors(), self.tiles.mins.borrow().clone());
        let mut spaces = self.model.borrow().spaces.clone();
        if let Some((id, to)) = sent {
            if to >= spaces.len() {
                let new = (1..).find(|n| !spaces.contains(n)).unwrap_or(1);
                spaces.push(new);
            }
            let name = spaces[to.min(spaces.len() - 1)];
            if let Some((_, monitor)) = board.place(id).filter(|(from, _)| *from != name) {
                board.send(id, name, monitor, &self.areas(&list), self.tiles.usual.get());
            }
        }
        let mut all = Vec::new();
        for space in spaces {
            for (m, monitor) in list.iter().enumerate() {
                let (spots, _) = board.arrange(space, m, &self.room(&list, m, false), &self.tile_look(monitor.scale), &mins);
                all.extend(spots.iter().map(|s| (s.id, self.tiles.outer(hwnd(s.id), &s.r))));
            }
        }
        all
    }

    /// Windows have gone from one desktop to another behind the overview, or behind the row of desktops: each one takes its
    /// place there. Those that are seen wait until the row goes.
    pub(super) fn arrange_behind(&self) {
        self.arrange(self.stage.mode.get() == Mode::Overview);
    }

    /// The same, without waiting for the stage to take them there.
    pub(super) fn arrange_at_once(&self) {
        self.arrange(true);
    }

    fn arrange(&self, at_once: bool) {
        if !self.tiles.is_on() {
            return;
        }
        self.take_in();
        for (id, place) in self.lay_out() {
            if at_once {
                put(hwnd(id), &place);
            } else {
                self.tiles.asked.borrow_mut().remove(&id);
            }
        }
        self.save_tiles();
    }

    /// Where a window goes when it is in its tile.
    pub(super) fn place_in_tile(&self, id: Id) -> Option<RECT> {
        let spot = self.tiles.spots.borrow().iter().find(|(_, s)| s.id == id).map(|(_, s)| s.r)?;
        Some(self.tiles.outer(hwnd(id), &spot))
    }

    /// The last window used in this desktop.
    pub(super) fn last_tile_here(&self) -> Option<Id> {
        self.tiles.ask(|b| b.last(self.space_now(), self.tiles.monitor.get())).flatten()
    }

    /// Somebody else has the window that the user was taking.
    pub(super) fn forget_pull(&self) {
        self.tiles.pull.take();
        self.take_marks_off();
    }

    /// Puts every window in its tile. `front` is the one that will be in use.
    pub(super) fn retile(&self, front: Option<Id>) {
        self.retile_with(front, Vec::new());
    }

    /// The same, and some others go to a place of their own.
    fn retile_with(&self, front: Option<Id>, others: Vec<(Id, RECT)>) {
        if !self.tiles.is_on() {
            return;
        }
        if self.tiles.is_pulling() || !self.stage.mode.get().takes_turns() {
            return self.look_soon();
        }
        self.sync();
        self.take_in();
        let front = front.filter(|f| self.model.borrow().windows.contains_key(f));
        if let Some(front) = front {
            let apart = self.model.borrow().windows.get(&front).is_some_and(|w| w.space == DRAWER);
            if apart && !self.model.borrow().drawer {
                if self.stage.is_shown() {
                    // They would come under what is on screen. Once it has ended.
                    unsafe { SetTimer(Some(self.hwnd), TIMER_FOLLOW, 40, None) };
                    return;
                }
                return self.open_drawer(Some(front));
            }
            self.tiles.with(|b| b.touch(front));
            if let Some((_, monitor)) = self.tiles.ask(|b| b.place(front)).flatten() {
                self.tiles.monitor.set(monitor);
            }
        }
        let mut places = self.lay_out();
        places.retain(|(id, _)| !others.iter().any(|(o, _)| o == id));
        places.extend(others);
        self.move_all(front, places);
    }

    fn move_all(&self, front: Option<Id>, places: Vec<(Id, RECT)>) {
        let current = self.model.borrow().current;
        // Somebody has to come or go, although nobody on screen moves.
        let pending = {
            let model = self.model.borrow();
            model.windows.iter().any(|(id, w)| !resting::is_down(hwnd(*id)) && (model.is_here(*id) && self.tiles.stays(*id)) == w.home.is_some() && is_movable(hwnd(*id)))
        };
        if places.is_empty() && !pending {
            self.hand_over(front);
            return self.mark();
        }
        let ours = |id: Id| self.tiles.ask(|b| b.full(id).is_some()) == Some(true) || self.tiles.told.borrow().contains_key(&id);
        let in_use = id(root(unsafe { GetForegroundWindow() }));
        let game = !ours(in_use) && monitors().iter().any(|m| tasks::is_filled(&m.rect)) && !places.iter().any(|(id, _)| *id == in_use);
        let animated = self.config.borrow().spaces.animation && !game && !self.model.borrow().drawer && !places.is_empty();
        if animated {
            let order = self.stacked(front);
            let here: HashSet<Id> = {
                let model = self.model.borrow();
                model.windows.iter().filter(|(id, w)| model.is_here(**id) && !resting::is_down(hwnd(**id)) && (w.home.is_none() || self.tiles.stays(**id))).map(|(id, _)| *id).collect()
            };
            let moved = self.stage.swap(&self.model.borrow(), &Poses::new(), &Poses::new(), &order, &places, |id| here.contains(&id));
            match moved {
                Ok(true) => self.stage.go_on(),
                Ok(false) => {}
                Err(e) => {
                    log!("tiles: {e}");
                    self.stage.hide();
                }
            }
        }
        self.commit(current);
        for (id, place) in &places {
            if self.tiles.stays(*id) {
                put(hwnd(*id), place);
            } else if let Some(w) = self.model.borrow_mut().windows.get_mut(id) {
                // It comes back from the side where it went.
                w.home = Some(pack(place));
            }
        }
        // Those that have just gone to another desktop take their place there now, and not when the user goes.
        self.lay_out();
        self.dress_windows();
        self.hand_over(front);
        self.keep_free_over();
        self.stage.underline(self.underlined());
        self.play();
        if !self.stage.is_shown() {
            self.mark();
        }
        self.save();
        self.save_tiles();
        self.tell_tiles();
        unsafe { SetTimer(Some(self.hwnd), TIMER_SETTLE, SETTLE, None) };
    }

    /// The windows of this space from the highest to the lowest: the free ones are over the tiles.
    fn stacked(&self, front: Option<Id>) -> Vec<Id> {
        let is_tile = |id: &Id| self.tiles.ask(|b| b.is_tile(*id)) == Some(true);
        let all: Vec<Id> = applications().into_iter().map(|(id, _)| id).filter(|id| self.model.borrow().is_here(*id)).collect();
        let (tiles, free): (Vec<Id>, Vec<Id>) = all.into_iter().partition(is_tile);
        let first = |list: Vec<Id>| -> Vec<Id> { front.into_iter().filter(|f| list.contains(f)).chain(list.iter().copied().filter(|id| Some(*id) != front)).collect() };
        first(free).into_iter().chain(first(tiles)).collect()
    }

    /// A tile comes over the others when it is used, and the free windows have to be over it all the same.
    fn keep_free_over(&self) {
        let front = id(root(unsafe { GetForegroundWindow() }));
        let Some(true) = self.tiles.ask(|b| b.is_tile(front) && b.full(front) != Some(false)) else { return };
        let free: Vec<Id> = self.stacked(None).into_iter().filter(|id| self.tiles.ask(|b| b.knows(*id) && !b.is_tile(*id)) == Some(true)).collect();
        let f = to_f(&rect_of(hwnd(front)));
        let covers = |id: &Id| { let r = to_f(&rect_of(hwnd(*id))); r.left < f.right && f.left < r.right && r.top < f.bottom && f.top < r.bottom };
        for free in free.iter().rev().filter(|id| covers(id) && !tasks::is_minimized(hwnd(**id))) {
            raise(hwnd(*free));
        }
    }

    // What is drawn beside them.

    /// The window in use and how the line around it is, if it has one.
    fn underlined(&self) -> Option<(Id, Ring)> {
        let options = self.tiles_options();
        let front = self.front.get();
        let whole = self.tiles.ask(|b| b.knows(front).then(|| b.full(front)))??;
        if options.tight || options.line < 0.5 || whole == Some(false) || !self.on_screen(front) || tasks::is_minimized(hwnd(front)) {
            return None;
        }
        let list = monitors();
        let scale = list.get(super::turns::monitor_of(&list, &rect_of(hwnd(front)))).map_or(1.0, |m| m.scale);
        let theme = Theme::load(theme::Surface::System);
        let radius = if crate::stage::has_frame(hwnd(front)) { corners::curve() * scale } else { 0.0 };
        // Two of its pixels are over the window, so that nothing is seen between them.
        Some((front, Ring { radius, thick: (options.line * scale).round().max(1.0) + 2.0, color: theme.colors.accent.alpha(1.0) }))
    }

    /// Draws the line around the window in use and the names of the groups, where they are now.
    fn mark(&self) {
        self.mark_seams();
        self.mark_live();
    }

    /// The same while they move with the mouse.
    fn mark_live(&self) {
        if let Some(bars) = &*self.tiles.bars.borrow() {
            bars.show(&self.tiles.tabs.borrow());
        }
        self.mark_front();
    }

    fn mark_seams(&self) {
        let seams_now = self.tiles.seams.borrow();
        let Some(now) = seams_now.as_ref() else { return };
        let spots: Vec<Spot> = self.tiles.spots.borrow().iter().map(|(_, s)| *s).collect();
        let covered = self.model.borrow().drawer || spots.iter().any(|s| self.tiles.ask(|b| b.full(s.id)).flatten().is_some());
        let all = if covered { Vec::new() } else { seams(&spots) };
        // From the highest to the lowest.
        let lowest = applications().into_iter().map(|(id, _)| id).rfind(|id| spots.iter().any(|s| s.seen && s.id == *id));
        now.show(all, bounds(&monitors()), lowest.map(hwnd));
    }

    fn mark_front(&self) {
        let line = self.tiles.line.borrow();
        let Some(line) = line.as_ref() else { return };
        let shell = unsafe { GetForegroundWindow() == GetShellWindow() };
        match self.underlined().filter(|_| !shell).and_then(|(id, look)| Some((hwnd(id), visible_frame(hwnd(id))?, look))) {
            Some((window, r, look)) => line.show(window, &r, look),
            None => line.hide(),
        }
    }

    // What windows do.

    /// A window that is known is in front.
    pub(super) fn touch_tile(&self, owner: Id) {
        if let Some((_, monitor)) = self.tiles.ask(|b| b.place(owner)).flatten() {
            self.tiles.monitor.set(monitor);
        }
        if self.tiles.with(|b| b.touch(owner)) == Some(true) {
            return self.look_now();
        }
        if !self.stage.is_shown() {
            self.keep_free_over();
            self.mark_front();
        }
        self.tell_tiles();
    }

    fn look_now(&self) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_NOTICE, 1, None) };
    }

    /// Windows have come or gone.
    pub(super) fn look_at_tiles(&self) {
        if self.stage.is_shown() || self.tiles.is_pulling() || is_pressed() {
            return self.look_soon();
        }
        let (now, shell) = unsafe { (GetForegroundWindow(), GetShellWindow()) };
        let before = self.front.get();
        // The one in use has gone: the last one used there comes, as in Hyprland.
        let closed = (now.is_invalid() || now == shell) && before != id(shell) && !unsafe { IsWindowVisible(hwnd(before)) }.as_bool();
        self.sync();
        self.take_in();
        let next = closed.then(|| self.tiles.ask(|b| b.last(self.space_now(), self.tiles.monitor.get())).flatten()).flatten();
        self.retile(next);
    }

    /// In a tile nobody is minimized: it comes back at once.
    pub(super) fn refuse_minimize(&self, window: HWND) -> bool {
        let owner = id(window);
        let refuses = self.tiles.ask(|b| b.is_tile(owner)) == Some(true);
        if refuses {
            self.tiles.told.borrow_mut().remove(&owner);
            we_move();
            let how = if self.front.get() == owner { SW_RESTORE } else { SW_SHOWNOACTIVATE };
            let _ = unsafe { ShowWindowAsync(window, how) };
            self.look_soon();
        }
        refuses
    }

    /// Some programs take another size than the one they are given. They are told again, and if they insist, the others make
    /// room for them.
    pub(super) fn settle_tiles(&self) {
        if self.stage.is_shown() || self.tiles.is_pulling() {
            return self.settle_later();
        }
        let mut again = false;
        let spots = self.tiles.spots.borrow().clone();
        for (_, spot) in spots.iter().filter(|(_, s)| s.seen) {
            let window = hwnd(spot.id);
            let fills = fullscreen(window).is_some() && self.tiles.ask(|b| b.full(spot.id)) != Some(Some(false)) && !self.tiles.inside.borrow().contains(&spot.id);
            if sits(window, &spot.r, EXACT) {
                self.tiles.told.borrow_mut().remove(&spot.id);
                continue;
            }
            if tasks::is_minimized(window) || fills || unsafe { IsHungAppWindow(window) }.as_bool() {
                continue;
            }
            let times = {
                let mut told = self.tiles.told.borrow_mut();
                let (r, times) = told.entry(spot.id).or_insert((spot.r, 0));
                if (r.left, r.top, r.right, r.bottom) != (spot.r.left, spot.r.top, spot.r.right, spot.r.bottom) {
                    (*r, *times) = (spot.r, 0);
                }
                *times += 1;
                *times
            };
            match times {
                1..=3 => {
                    // It may be in a monitor with another scale now, or have another frame.
                    if times > 1 {
                        self.tiles.borders.borrow_mut().remove(&spot.id);
                    }
                    put(window, &self.tiles.outer(window, &spot.r));
                    self.settle_later();
                }
                4 => {
                    let Some(f) = visible_frame(window).map(|f| to_f(&f)) else { continue };
                    let (w, h) = (f.right - f.left, f.bottom - f.top);
                    let (asked_w, asked_h) = (spot.r.right - spot.r.left, spot.r.bottom - spot.r.top);
                    let mut mins = self.tiles.mins.borrow_mut();
                    let least = mins.entry(spot.id).or_default();
                    if w > asked_w + NEAR && w > least.0 {
                        (least.0, again) = (w, true);
                    }
                    if h > asked_h + NEAR && h > least.1 {
                        (least.1, again) = (h, true);
                    }
                }
                5 => {
                    // It does not fit in any tile here. It is better free than over the others.
                    let small = visible_frame(window).is_some_and(|f| width(&f) as f32 > spot.r.right - spot.r.left + 24.0 || height(&f) as f32 > spot.r.bottom - spot.r.top + 24.0);
                    if small && self.tiles.ask(|b| b.full(spot.id)) == Some(None) {
                        log!("{} does not take the size of its tile", program_of(spot.id));
                        self.tiles.with(|b| b.float(spot.id, None, RectF::default()));
                        again = true;
                    }
                }
                // It is as it wants to be.
                _ => {}
            }
        }
        if again {
            self.retile(None);
        } else {
            self.mark();
        }
    }

    fn settle_later(&self) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_SETTLE, SETTLE, None) };
    }

    /// Looks at the mouse all the time, and at the windows now and then.
    pub(super) fn watch_tiles(&self) {
        if self.stage.is_shown() || self.tiles.is_pulling() {
            return;
        }
        self.follow_mouse();
        let ticks = self.tiles.ticks.get().wrapping_add(1);
        self.tiles.ticks.set(ticks);
        if !ticks.is_multiple_of(WINDOWS) || is_pressed() {
            return;
        }
        self.look_for_gone();
        let mut moved = false;
        for (_, spot) in self.tiles.spots.borrow().iter().filter(|(_, s)| s.seen) {
            let window = hwnd(spot.id);
            // Nobody is maximized in a tile.
            if is_zoomed(window) {
                self.tiles.told.borrow_mut().remove(&spot.id);
            }
            moved |= is_zoomed(window) || !sits(window, &spot.r, EXACT) && !self.tiles.told.borrow().get(&spot.id).is_some_and(|(_, times)| *times > 4);
        }
        if moved {
            self.settle_tiles();
        }
        self.dress_windows();
        self.mark_front();
        if ticks.is_multiple_of(WINDOWS * 4)
            && let Some(bars) = &*self.tiles.bars.borrow()
        {
            bars.follow_titles();
        }
    }

    /// The window under the mouse is the one in use, but only when it is the mouse that moves.
    fn follow_mouse(&self) {
        let p = cursor();
        if self.tiles.mouse.replace(p) == p || !self.tiles_options().follow_mouse || grip::is_held() {
            return;
        }
        let pressed = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|b| unsafe { GetAsyncKeyState(b.0 as i32) } < 0);
        let under = root(unsafe { WindowFromPoint(p) });
        let front = root(unsafe { GetForegroundWindow() });
        if pressed || under == front || !self.tiles.knows(id(under)) || !self.on_screen(id(under)) {
            return;
        }
        // Going over the edge of a column of a tape does not move all the rest: it has to be seen well.
        let list = monitors();
        let hidden = self.tiles.spots.borrow().iter().find(|(_, s)| s.id == id(under)).is_some_and(|(m, s)| list.get(*m).is_some_and(|m| seen_share(&s.r, &to_f(&m.rect)) < WELL_SEEN));
        if hidden {
            return;
        }
        // A menu, or something of RustWin that closes when it is not in use, stays.
        let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        let busy = unsafe { GetGUIThreadInfo(0, &mut info) }.is_ok() && (info.flags & (GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE | GUI_INMOVESIZE)).0 != 0;
        let shell = unsafe { GetShellWindow() };
        if busy || front != shell && !front.is_invalid() && !self.tiles.knows(id(front)) {
            return;
        }
        tasks::focus(under);
    }

    /// Gives the keyboard to a window because of a key, and the mouse goes with it: otherwise, the next time that it moved it
    /// would take it back.
    fn go_to(&self, target: Id) {
        self.front.set(target);
        self.focus(Some(target));
        self.touch_tile(target);
        self.take_mouse(target);
    }

    fn take_mouse(&self, target: Id) {
        if !self.tiles_options().follow_mouse {
            return;
        }
        let r = self.tiles.spots.borrow().iter().find(|(_, s)| s.id == target && s.seen).map(|(_, s)| s.r).unwrap_or_else(|| to_f(&rect_of(hwnd(target))));
        let p = POINT { x: ((r.left + r.right) / 2.0) as i32, y: ((r.top + r.bottom) / 2.0) as i32 };
        self.tiles.mouse.set(p);
        let _ = unsafe { SetCursorPos(p.x, p.y) };
    }

    // What the user asks for.

    /// The window in use, if it is one of these, or the last one that was.
    fn tile_in_use(&self) -> Option<Id> {
        let front = id(root(unsafe { GetForegroundWindow() }));
        let good = |id: &Id| self.tiles.knows(*id) && self.on_screen(*id) && !tasks::is_minimized(hwnd(*id));
        Some(front).filter(good).or_else(|| {
            let space = if self.model.borrow().drawer { DRAWER } else { self.space_now() };
            self.tiles.ask(|b| b.last(space, self.tiles.monitor.get())).flatten().filter(good)
        })
    }

    pub(super) fn tile_order(&self, order: TileOrder) {
        let small = self.tiles.ask(|b| b.pops().to_vec()).unwrap_or_default();
        self.do_order(order);
        // One that is not small any more, whatever the reason, is not over the others either.
        for id in small.into_iter().filter(|id| self.tiles.ask(|b| b.is_pop(*id)) == Some(false)) {
            set_over_all(hwnd(id), false);
        }
    }

    fn do_order(&self, order: TileOrder) {
        if !self.tiles.is_on() || self.tiles.is_pulling() {
            return;
        }
        if !self.stage.mode.get().takes_turns() {
            // The overview is on screen, or the desktops are sliding.
            return;
        }
        if let TileOrder::Desktop(n) | TileOrder::Send(n) | TileOrder::SendQuietly(n) = order {
            return self.to_desktop(order, n as usize);
        }
        match order {
            TileOrder::CloseAll => return self.model.borrow().windows.keys().for_each(|id| tasks::ask_to_close(hwnd(*id))),
            TileOrder::Layout | TileOrder::LayoutBack => return self.change_layout(|now| now.next(order == TileOrder::LayoutBack)),
            TileOrder::Put(n) => return self.change_layout(|_| [Kind::Tiles, Kind::Scroll, Kind::Float][n as usize % 3]),
            // It is under what is on screen while the others move.
            TileOrder::Drawer if self.stage.is_shown() => {
                unsafe { SetTimer(Some(self.hwnd), TIMER_DRAWER, 20, None) };
                return;
            }
            TileOrder::Drawer if self.model.borrow().drawer => return self.shut_drawer(),
            TileOrder::Drawer => return self.open_drawer(None),
            TileOrder::Former => return self.go_back(),
            TileOrder::Gaps => return config::set("tiles.tight", (!self.tiles_options().tight).into()),
            TileOrder::Square => return config::set("tiles.square", (!self.tiles_options().square).into()),
            TileOrder::NextMonitor => return self.step_monitor(1),
            TileOrder::PreviousMonitor => return self.step_monitor(-1),
            _ => {}
        }
        // The rest is about a window.
        let Some(own) = self.tile_in_use() else {
            if let TileOrder::Focus(way) = order {
                self.to_monitor_beside(way);
            }
            return;
        };
        let Some((space, monitor)) = self.tiles.ask(|b| b.place(own)).flatten() else { return };
        let list = monitors();
        let (room, look) = (self.room(&list, monitor, space == DRAWER), self.tile_look(list[monitor].scale));
        let (scale, mins) = (list[monitor].scale, self.tiles.mins.borrow().clone());
        let is_tile = self.tiles.ask(|b| b.is_tile(own)) == Some(true);
        let next = |way: Way| self.beside(own, way);
        match order {
            TileOrder::Focus(way) => match next(way) {
                Some(other) => self.go_to(other),
                None => self.to_monitor_beside(way),
            },
            TileOrder::Swap(way) => {
                let other = next(way);
                if self.tiles.with(|b| b.swap(own, other, way)) == Some(true) {
                    self.retile(Some(own));
                    self.take_mouse(own);
                }
            }
            TileOrder::Join(way) => {
                if let Some(other) = next(way).filter(|_| is_tile) {
                    self.tiles.with(|b| b.join(own, other, room.area));
                    self.retile(Some(own));
                    self.take_mouse(own);
                }
            }
            TileOrder::ToMonitor(way) => {
                if let Some(to) = monitor_beside(&list, monitor, way) {
                    self.take_to_monitor(own, space, to, &list);
                }
            }
            TileOrder::AllToMonitor(way) => {
                if let Some(to) = monitor_beside(&list, monitor, way) {
                    self.tiles.with(|b| b.trade(space, monitor, to));
                    self.retile(Some(own));
                    self.take_mouse(own);
                }
            }
            TileOrder::Line(way, step) => {
                let far = step.far() * scale;
                let by = match way {
                    Way::Left => (-far, 0.0),
                    Way::Right => (far, 0.0),
                    Way::Up => (0.0, -far),
                    Way::Down => (0.0, far),
                };
                if is_tile {
                    self.tiles.with(|b| b.resize(own, by, None, &room, &look, &mins));
                    return self.retile(None);
                }
                let r = rect_of(hwnd(own));
                let least = (200.0 * scale) as i32;
                let (right, bottom) = ((r.right + by.0 as i32).max(r.left + least), (r.bottom + by.1 as i32).max(r.top + least));
                self.retile_with(None, vec![(own, RECT { right, bottom, ..r })]);
            }
            TileOrder::Turn => {
                self.tiles.with(|b| b.turn(own));
                self.retile(Some(own));
            }
            TileOrder::Float => self.toggle_free(own, &room),
            TileOrder::Full | TileOrder::Wide if is_tile => {
                self.tiles.with(|b| b.fill(own, order == TileOrder::Wide));
                self.retile(Some(own));
            }
            TileOrder::Full | TileOrder::Wide => {
                // A free one has no tile to come back to: it takes one first.
                self.tiles.with(|b| {
                    b.float(own, None, room.area);
                    b.fill(own, order == TileOrder::Wide);
                });
                self.retile(Some(own));
            }
            TileOrder::Inside => self.toggle_inside(own),
            TileOrder::Pop => self.toggle_pop(own, &room, scale),
            TileOrder::Close => tasks::ask_to_close(hwnd(own)),
            TileOrder::ToDrawer => {
                let apart = self.model.borrow().windows.get(&own).is_some_and(|w| w.space == DRAWER);
                if apart {
                    return self.shut_drawer();
                }
                self.model.borrow_mut().keep_apart(own);
                self.sync();
                self.take_in();
                let next = self.tiles.ask(|b| b.last(self.space_now(), monitor)).flatten();
                self.retile(next);
                if next.is_none() {
                    self.focus(None);
                }
            }
            TileOrder::Group => {
                self.tiles.with(|b| b.group(own, room.area));
                self.retile(Some(own));
            }
            TileOrder::Leave => {
                self.tiles.with(|b| b.leave(own, room.area));
                self.retile(Some(own));
                self.take_mouse(own);
            }
            TileOrder::NextInGroup | TileOrder::PreviousInGroup | TileOrder::InGroup(_) => {
                let (step, number) = match order {
                    TileOrder::NextInGroup => (1, None),
                    TileOrder::InGroup(n) => (0, Some(n as usize)),
                    _ => (-1, None),
                };
                if let Some(other) = self.tiles.ask(|b| b.in_group(own, step, number)).flatten() {
                    self.show_in_group(other);
                }
            }
            TileOrder::SaveWidth => {
                let wide = self.tiles.tile_of(own).map(|(_, r)| (r.right - r.left) / scale);
                if let Some(wide) = wide {
                    self.tiles.with(|b| b.save_width(&program_of(own), space, wide));
                    self.save_tiles();
                }
            }
            TileOrder::GiveWidth => {
                if let Some(wide) = self.tiles.ask(|b| b.saved_width(&program_of(own), space)).flatten() {
                    self.tiles.with(|b| b.set_width(own, wide * scale, &room, &look, &mins));
                    self.retile(None);
                }
            }
            TileOrder::Clear => {
                let on = !self.tiles.sheer.borrow().contains(&own);
                set_sheer(hwnd(own), on);
                if on { self.tiles.sheer.borrow_mut().insert(own) } else { self.tiles.sheer.borrow_mut().remove(&own) };
            }
            _ => {}
        }
    }

    /// The window beside another one, in its monitor. Those of a tape that are not on the screen count too.
    fn beside(&self, own: Id, way: Way) -> Option<Id> {
        let (space, monitor) = self.tiles.ask(|b| b.place(own))??;
        if let Some((_, from)) = self.tiles.tile_of(own) {
            let shown = |id: Id| self.tiles.tabs.borrow().iter().find(|(t, _)| t.windows.contains(&id)).is_none_or(|(t, _)| t.windows.get(t.shown) == Some(&id));
            let in_drawer = |id: Id| self.tiles.ask(|b| b.place(id)).flatten().map(|p| p.0) == Some(space);
            let list: Vec<(Id, RectF)> = self.tiles.spots.borrow().iter().filter(|(m, s)| *m == monitor && s.id != own && shown(s.id) && in_drawer(s.id)).map(|(_, s)| (s.id, s.tile)).collect();
            return beside(&from, &list, way, &self.tiles.ask(|b| b.recent(space, monitor))?);
        }
        let all = self.tiles.ask(|b| b.windows(space, monitor))?;
        let list: Vec<(Id, RectF)> = all.into_iter().filter(|id| *id != own && self.on_screen(*id) && !tasks::is_minimized(hwnd(*id))).map(|id| (id, to_f(&rect_of(hwnd(id))))).collect();
        nearest(&to_f(&rect_of(hwnd(own))), &list, way)
    }

    fn take_to_monitor(&self, own: Id, space: u32, to: usize, list: &[Monitor]) {
        let (areas, usual) = (self.areas(list), self.tiles.usual.get());
        let is_tile = self.tiles.ask(|b| b.is_tile(own)) == Some(true);
        self.tiles.with(|b| b.send(own, space, to, &areas, usual));
        self.tiles.monitor.set(to);
        let others = if is_tile { Vec::new() } else { vec![(own, centred(&rect_of(hwnd(own)), &areas[to]))] };
        self.retile_with(Some(own), others);
        self.take_mouse(own);
    }

    fn step_monitor(&self, step: i32) {
        let count = monitors().len() as i32;
        let to = (self.tiles.monitor.get() as i32 + step).rem_euclid(count.max(1)) as usize;
        self.look_at_monitor(to);
    }

    fn to_monitor_beside(&self, way: Way) {
        let list = monitors();
        if let Some(to) = monitor_beside(&list, self.tiles.monitor.get().min(list.len() - 1), way) {
            self.look_at_monitor(to);
        }
    }

    /// Goes to the last window used in a monitor, or to the monitor itself if it has none.
    fn look_at_monitor(&self, to: usize) {
        let list = monitors();
        if to == self.tiles.monitor.get() || to >= list.len() {
            return;
        }
        self.tiles.monitor.set(to);
        match self.tiles.ask(|b| b.last(self.space_now(), to)).flatten() {
            Some(last) => self.go_to(last),
            None => {
                let r = list[to].rect;
                let p = POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 };
                self.tiles.mouse.set(p);
                let _ = unsafe { SetCursorPos(p.x, p.y) };
                let desktop = unsafe { GetShellWindow() };
                self.front.set(id(desktop));
                tasks::take_foreground(desktop);
                self.mark_front();
                self.tell_tiles();
            }
        }
    }

    fn toggle_free(&self, own: Id, room: &Room) {
        let before = self.tiles.before.borrow().get(&own).copied();
        let seen = self.tiles.tile_of(own).map(|(_, r)| r);
        let near = self.under(own);
        self.tiles.asked.borrow_mut().remove(&own);
        match self.tiles.with(|b| b.float(own, near, room.area)).flatten() {
            Some(true) => {
                // As large as it was before it had a tile, in the middle of that tile.
                let r = before.map_or_else(|| rect_of(hwnd(own)), |b| unpack(&b.r));
                let middle = seen.unwrap_or(room.area);
                self.retile_with(Some(own), vec![(own, kept_in(&centred(&r, &middle), &room.area))]);
            }
            Some(false) => self.retile(Some(own)),
            None => {}
        }
    }

    /// The tile under the middle of a free window, and the side of it where it is.
    fn under(&self, own: Id) -> Option<(Id, Way)> {
        let r = to_f(&rect_of(hwnd(own)));
        let spots: Vec<Spot> = self.tiles.spots.borrow().iter().map(|(_, s)| *s).collect();
        Board::tile_at(&spots, (r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0, own).map(|(id, way, _)| (id, way))
    }

    fn toggle_pop(&self, own: Id, room: &Room, scale: f32) {
        self.tiles.asked.borrow_mut().remove(&own);
        match self.tiles.with(|b| b.pop(own, room.area)).flatten() {
            Some(true) => {
                let (w, h) = ((room.area.right - room.area.left) * 0.9, (room.area.bottom - room.area.top) * 0.9);
                let size = RECT { left: 0, top: 0, right: (POP.0 * scale).min(w) as i32, bottom: (POP.1 * scale).min(h) as i32 };
                set_over_all(hwnd(own), true);
                self.retile_with(Some(own), vec![(own, centred(&size, &room.area))]);
            }
            Some(false) => self.retile(Some(own)),
            None => {}
        }
    }

    /// Asks a program for its full screen with the key that nearly all of them have, and keeps it in its tile.
    fn toggle_inside(&self, own: Id) {
        let on = self.tiles.inside.borrow_mut().insert(own) || !self.tiles.inside.borrow_mut().remove(&own);
        let window = hwnd(own);
        unsafe {
            const SCAN: isize = 0x57;
            let _ = PostMessageW(Some(window), WM_KEYDOWN, WPARAM(VK_F11.0 as usize), LPARAM(1 | SCAN << 16));
            let _ = PostMessageW(Some(window), WM_KEYUP, WPARAM(VK_F11.0 as usize), LPARAM(1 | SCAN << 16 | 0xC000_0000));
        }
        self.tiles.told.borrow_mut().remove(&own);
        log!("full screen inside a tile: {on}");
        self.settle_later();
    }

    /// Another window of a group takes the place of the one that was seen, without anything moving.
    fn show_in_group(&self, other: Id) {
        raise(hwnd(other));
        self.tiles.with(|b| b.touch(other));
        self.front.set(other);
        self.focus(Some(other));
        self.lay_out();
        self.mark();
    }

    fn change_layout(&self, to: impl FnOnce(Kind) -> Kind) {
        let (space, list) = (if self.model.borrow().drawer { DRAWER } else { self.space_now() }, monitors());
        let monitor = self.tiles.monitor.get().min(list.len() - 1);
        let (area, usual) = (self.room(&list, monitor, space == DRAWER).area, self.tiles.usual.get());
        let front = self.tile_in_use();
        let kind = to(self.tiles.ask(|b| b.kind(space, monitor, usual)).unwrap_or(usual));
        self.tiles.with(|b| b.set_kind(space, monitor, kind, usual, area));
        let mut others = Vec::new();
        self.tiles.asked.take();
        if kind == Kind::Float {
            let before = self.tiles.before.borrow();
            let all = self.tiles.ask(|b| b.windows(space, monitor)).unwrap_or_default();
            others.extend(all.into_iter().filter(|id| self.tiles.tile_of(*id).is_some()).filter_map(|id| Some((id, unpack(&before.get(&id)?.r)))));
        }
        self.retile_with(front, others);
        self.tell_tiles();
    }

    // Desktops.

    /// A desktop by its number. If there are not that many, they are made, and go when nobody is there.
    fn to_desktop(&self, order: TileOrder, n: usize) {
        if n >= MOST {
            return;
        }
        let own = self.tile_in_use();
        let sends = !matches!(order, TileOrder::Desktop(_));
        if sends && own.is_none() {
            return;
        }
        self.make_desktops(n);
        self.announce();
        let Some(own) = own.filter(|_| sends) else { return self.go(n, None) };
        let apart = self.model.borrow().windows.get(&own).is_some_and(|w| w.space == DRAWER);
        if !apart && self.model.borrow().current == n {
            return;
        }
        self.model.borrow_mut().send(own, n);
        self.sync();
        self.take_in();
        if order == TileOrder::Send(n as u8) && self.model.borrow().current != n {
            self.lay_out();
            return self.go(n, Some(own));
        }
        let next = if order == TileOrder::Send(n as u8) { Some(own) } else { self.tiles.ask(|b| b.last(self.space_now(), self.tiles.monitor.get())).flatten() };
        self.retile(next);
        if next.is_none() {
            self.focus(None);
        }
        self.trim_desktops();
    }

    /// Before going to another space: what goes with the user, and who will be in use there.
    pub(super) fn leave_space(&self, to: usize, wanted: Option<Id>) -> Option<Id> {
        if !self.tiles.is_on() {
            return wanted;
        }
        self.close_drawer();
        let (from, name) = { let m = self.model.borrow(); (m.spaces[m.current], m.spaces[to]) };
        if from == name {
            return wanted;
        }
        self.tiles.former.set(Some(from));
        self.stage.underline(None);
        if let Some(line) = &*self.tiles.line.borrow() {
            line.hide();
        }
        if let Some(bars) = &*self.tiles.bars.borrow() {
            bars.show(&[]);
        }
        let last = || self.tiles.ask(|b| b.last(name, self.tiles.monitor.get())).flatten();
        wanted.or_else(last)
    }

    /// The small ones that go everywhere change of space with the user.
    pub(super) fn take_pops(&self, to: usize) {
        let pops = self.tiles.ask(|b| b.pops().to_vec()).unwrap_or_default();
        pops.into_iter().for_each(|id| self.model.borrow_mut().send(id, to));
    }

    pub(super) fn first_pop(&self) -> Option<Id> {
        self.tiles.ask(|b| b.pops().first().copied()).flatten().filter(|id| self.on_screen(*id))
    }

    /// Everything has stopped in another space.
    pub(super) fn arrive_in_space(&self) {
        self.trim_desktops();
        if self.tiles.is_on() {
            self.retile(None);
            self.tell_tiles();
        }
    }

    /// Takes out the spaces at the end that were only made to go to them.
    fn trim_desktops(&self) {
        loop {
            let (last, name) = { let m = self.model.borrow(); (m.spaces.len() - 1, *m.spaces.last().unwrap_or(&0)) };
            let empty = last > 0 && last != self.model.borrow().current && self.tiles.made.borrow().contains(&name) && !self.model.borrow().windows.values().any(|w| w.space == name);
            if !empty {
                break;
            }
            self.model.borrow_mut().remove(last);
            self.tiles.made.borrow_mut().remove(&name);
        }
        self.announce();
    }

    fn go_back(&self) {
        let to = self.tiles.former.get().and_then(|name| self.model.borrow().spaces.iter().position(|s| *s == name));
        if let Some(to) = to.filter(|to| *to != self.model.borrow().current) {
            self.go(to, None);
        }
    }

    /// Shows the desktop: an empty one comes, and the next time the one that was.
    pub(super) fn empty_desktop(&self) {
        let (current, free) = {
            let m = self.model.borrow();
            let free = |i: &usize| !m.windows.values().any(|w| w.space == m.spaces[*i]);
            (m.current, if free(&m.current) { None } else { (0..m.spaces.len()).find(free).or(Some(m.spaces.len())) })
        };
        match free {
            Some(to) if to < MOST && to != current => self.to_desktop(TileOrder::Desktop(to as u8), to),
            _ => self.go_back(),
        }
    }

    // Those kept apart.

    fn open_drawer(&self, wanted: Option<Id>) {
        self.sync();
        let any = self.model.borrow().windows.values().any(|w| w.space == DRAWER);
        if !any {
            return;
        }
        self.model.borrow_mut().drawer = true;
        self.take_in();
        self.take_marks_off();
        let places = self.lay_out();
        let wanted = wanted.or_else(|| (0..monitors().len()).find_map(|m| self.tiles.ask(|b| b.last(DRAWER, m)).flatten()));
        let veil = Veil::new(bounds(&monitors()), None).inspect_err(|e| log!("veil: {e}")).ok();
        // Those without a tile come back to where they were.
        let apart: Vec<(Id, RECT)> = {
            let model = self.model.borrow();
            let place = |id: &Id, home: Option<&crate::model::Rect4>| places.iter().find(|(p, _)| p == id).map(|p| p.1).or(home.map(unpack));
            model.windows.iter().filter(|(id, w)| w.space == DRAWER && self.tiles.stays(**id) && !tasks::is_minimized(hwnd(**id))).filter_map(|(id, w)| Some((*id, place(id, w.home.as_ref())?))).collect()
        };
        let far = bounds(&monitors()).bottom;
        for (id, place) in &apart {
            let down = far - place.top + 20;
            put(hwnd(*id), &RECT { top: place.top + down, bottom: place.bottom + down, ..*place });
            if let Some(w) = self.model.borrow_mut().windows.get_mut(id) {
                w.home = None;
            }
        }
        let order: Vec<HWND> = apart.iter().map(|(id, _)| *id).filter(|id| Some(*id) != wanted).chain(wanted).map(hwnd).collect();
        order.iter().for_each(|h| raise(*h));
        if let (Some(veil), Some(lowest)) = (&veil, order.first()) {
            veil.go_under(*lowest);
        }
        self.slide_drawer(&apart, veil.as_ref(), true);
        let current = self.model.borrow().current;
        self.commit(current);
        self.tiles.veil.replace(veil);
        if let Some(wanted) = wanted {
            self.go_to(wanted);
        }
        self.mark();
        self.settle_later();
    }

    /// They come from under the screen and go back there, as fast at first as they are slow at the end, while the rest gets
    /// darker or comes back. Only their place changes, so their programs do not have to do anything.
    fn slide_drawer(&self, windows: &[(Id, RECT)], veil: Option<&Veil>, comes: bool) {
        let time = Duration::from_millis(if comes { 300 } else { 190 });
        let (bottom, start) = (bounds(&monitors()).bottom, Instant::now());
        let animated = self.config.borrow().spaces.animation;
        loop {
            // The user wants something else already, and does not wait.
            let hurry = unsafe { GetQueueStatus(QS_HOTKEY) } >> 16 & QS_HOTKEY.0 != 0;
            let t = if animated && !hurry { (start.elapsed().as_secs_f32() / time.as_secs_f32()).min(1.0) } else { 1.0 };
            let there = if comes { 1.0 - (1.0 - t).powi(4) } else { 1.0 - t * t };
            for (id, r) in windows {
                let below = (bottom - r.top + 20) as f32 * (1.0 - there);
                move_to(hwnd(*id), r.left, r.top + below.round() as i32);
            }
            if let Some(veil) = veil {
                veil.show(there);
            }
            if t >= 1.0 {
                return;
            }
            let _ = unsafe { DwmFlush() };
        }
    }

    fn take_marks_off(&self) {
        if let Some(line) = &*self.tiles.line.borrow() {
            line.hide();
        }
    }

    /// Takes them out of the screen without doing anything else.
    fn close_drawer(&self) -> bool {
        if !std::mem::take(&mut self.model.borrow_mut().drawer) {
            return false;
        }
        self.take_marks_off();
        let screen = bounds(&monitors());
        let on_screen: Vec<(Id, RECT)> = {
            let model = self.model.borrow();
            model.windows.iter().filter(|(id, w)| w.space == DRAWER && w.home.is_none() && !tasks::is_minimized(hwnd(**id))).map(|(id, _)| (*id, rect_of(hwnd(*id)))).collect()
        };
        let veil = self.tiles.veil.take();
        self.slide_drawer(&on_screen, veil.as_ref(), false);
        for (id, r) in &on_screen {
            move_to(hwnd(*id), r.left, r.top + height(&screen) + 600);
            if let Some(w) = self.model.borrow_mut().windows.get_mut(id) {
                w.home = Some(pack(r));
            }
        }
        let current = self.model.borrow().current;
        self.commit(current);
        true
    }

    pub(super) fn shut_drawer(&self) {
        if self.tiles.is_on() && self.close_drawer() {
            let last = self.tiles.ask(|b| b.last(self.space_now(), self.tiles.monitor.get())).flatten();
            self.focus(last);
            self.retile(last);
        }
    }

    // With the mouse.

    /// The user has taken a window by its title or by a border. Its program moves it, but it does not change the size of a
    /// tile: it would stop at the smallest one it wants, and the others have to go with it.
    pub(super) fn pull_native(&self, window: HWND) {
        let window = root(window);
        if !self.tiles.knows(id(window)) || self.tiles.is_pulling() {
            return;
        }
        let is_tile = self.tiles.ask(|b| b.is_tile(id(window))) == Some(true);
        let taken = if is_tile && is_pressed() && !is_out_of_reach(window) { taken_by(window) } else { None };
        let Some((edges, ways)) = taken else { return self.begin_pull(window, true, None) };
        let _ = unsafe { PostMessageW(Some(window), WM_CANCELMODE, WPARAM(0), LPARAM(0)) };
        self.begin_sizing(window, edges, ways);
    }

    /// The mouse has a side of a tile until its button is let go.
    fn begin_sizing(&self, window: HWND, edges: Edges, ways: (bool, bool)) {
        self.begin_pull(window, false, Some(edges));
        let hold = Hold::new(bounds(&monitors()), edges.left == edges.top, ways).inspect_err(|e| log!("mouse on a border: {e}")).ok();
        if let Some(pull) = self.tiles.pull.borrow_mut().as_mut() {
            (pull.ways, pull.hold) = (ways, hold);
        }
        unsafe { SetTimer(Some(self.hwnd), TIMER_DRAG, 8, None) };
    }

    /// The mouse has taken the space between two tiles, where neither of them has a border.
    pub(super) fn pull_seam(&self) {
        let p = cursor();
        let Some(seam) = seam_at(p.x, p.y).filter(|_| !self.tiles.is_pulling() && !self.stage.is_shown() && is_pressed()) else { return };
        self.begin_sizing(hwnd(seam.id), Edges { left: false, top: false }, (seam.upright, !seam.upright));
    }

    /// Whether the user changes the size of a tile, and it is not its program who does it.
    pub(super) fn is_sizing(&self) -> bool {
        self.tiles.pull.borrow().as_ref().is_some_and(|k| !k.native && k.sizing.is_some())
    }

    /// The same by any part of it, with the keys of this mode held.
    pub(super) fn pull(&self, button: usize, window: HWND) {
        if self.tiles.is_pulling() || self.stage.is_shown() || !self.tiles.knows(id(window)) || is_out_of_reach(window) {
            return;
        }
        let (r, p) = (rect_of(window), cursor());
        let edges = (button == 2).then(|| Edges { left: p.x < (r.left + r.right) / 2, top: p.y < (r.top + r.bottom) / 2 });
        if edges.is_some() && !can_change_size(window) {
            return;
        }
        tasks::focus(window);
        self.begin_pull(window, false, edges);
        if edges.is_none() && self.config.borrow().spaces.carry {
            self.carry.set(Some(Carry { window, from: r, moving: false, edge: None, wait: HOLD_TILE }));
        }
        unsafe { SetTimer(Some(self.hwnd), TIMER_DRAG, 8, None) };
    }

    fn begin_pull(&self, window: HWND, native: bool, sizing: Option<Edges>) {
        let Some(start) = self.tiles.board.borrow().clone() else { return };
        if let Some(line) = &*self.tiles.line.borrow() {
            line.hide();
        }
        let pull = Pull { window, from: rect_of(window), at: cursor(), start, native, moving: false, sizing, ways: (true, true), drop: None, told: HashMap::new(), hold: None };
        self.tiles.pull.replace(Some(pull));
    }

    /// The mouse goes on with it. Called many times per second.
    pub(super) fn go_on_pulling(&self) {
        let (p, list) = (cursor(), monitors());
        let Some((window, from, at, native, moving, sizing)) = self.tiles.pull.borrow().as_ref().map(|k| (k.window, k.from, k.at, k.native, k.moving, k.sizing)) else { return };
        let (ways, held) = self.tiles.pull.borrow().as_ref().map_or(((true, true), false), |k| (k.ways, k.hold.is_some()));
        if held && (!is_pressed() || unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) } < 0) {
            let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_DRAG) };
            return self.end_pull();
        }
        let (owner, now) = (id(window), rect_of(window));
        let is_tile = self.tiles.ask(|b| b.is_tile(owner)) == Some(true);
        let mut by = (if ways.0 { p.x - at.x } else { 0 }, if ways.1 { p.y - at.y } else { 0 });
        let mut edges = sizing;
        if native && !moving {
            let same = (width(&now), height(&now)) == (width(&from), height(&from));
            if !same {
                let (left, top) = (now.left != from.left, now.top != from.top);
                by = (if left { now.left - from.left } else { now.right - from.right }, if top { now.top - from.top } else { now.bottom - from.bottom });
                edges = Some(Edges { left, top });
            }
        }
        if let Some(edges) = edges {
            if let Some(pull) = self.tiles.pull.borrow_mut().as_mut() {
                pull.sizing = Some(edges);
            }
            if is_tile {
                return self.resize_live(owner, by, edges, &list);
            }
            if !native {
                let least = 160;
                let mut r = from;
                if edges.left { r.left = (from.left + by.0).min(from.right - least) } else { r.right = (from.right + by.0).max(from.left + least) }
                if edges.top { r.top = (from.top + by.1).min(from.bottom - least) } else { r.bottom = (from.bottom + by.1).max(from.top + least) }
                resize_to(window, &r, false);
            }
            return;
        }
        let far = if native { (now.left - from.left).abs() + (now.top - from.top).abs() } else { by.0.abs() + by.1.abs() };
        if !moving && far < 7 {
            return;
        }
        if !native {
            move_to(window, from.left + by.0, from.top + by.1);
        }
        let spots: Vec<Spot> = self.tiles.spots.borrow().iter().map(|(_, s)| *s).collect();
        let found = if is_tile { Board::tile_at(&spots, p.x as f32, p.y as f32, owner) } else { None };
        let monitor = monitor_at(&list, p);
        let gap = self.tile_look(list[monitor].scale).gap;
        let empty = is_tile && found.is_none() && !spots.iter().any(|s| s.id != owner && inside(&self.room(&list, monitor, false).whole, &s.r)) && self.tiles.ask(|b| b.place(owner)).flatten().map(|d| d.1) != Some(monitor);
        match found {
            Some((_, way, r)) => self.tiling.show_at(window, to_r(&half(&r, way, gap)), &list[monitor]),
            None if empty => self.tiling.show_at(window, to_r(&self.room(&list, monitor, false).area), &list[monitor]),
            None => self.tiling.hide_preview(),
        }
        if let Some(pull) = self.tiles.pull.borrow_mut().as_mut() {
            (pull.moving, pull.drop) = (true, found.map(|(id, way, _)| (id, way)));
        }
    }

    /// The lines go with the mouse, and the windows with them. Each one is told where to go when it is already where it was
    /// told before: a program that is slower than the mouse skips places instead of going behind it.
    fn resize_live(&self, owner: Id, mut by: (i32, i32), edges: Edges, list: &[Monitor]) {
        let Some((space, monitor)) = self.tiles.ask(|b| b.place(owner)).flatten() else { return };
        let (room, look, mins) = (self.room(list, monitor, space == DRAWER), self.tile_look(list[monitor].scale), self.tiles.mins.borrow().clone());
        let Some((mut board, ways)) = self.tiles.pull.borrow().as_ref().map(|k| (k.start.clone(), k.ways)) else { return };
        if ways != (true, true)
            && let Some(spot) = board.arrange(space, monitor, &room, &look, &mins).0.iter().find(|s| s.id == owner)
        {
            // By the side of the screen there is nobody to share with.
            let near = |a: f32, b: f32| (a - b).abs() < 3.0;
            let at_side = |first: bool, r: (f32, f32), all: (f32, f32)| if first { near(r.0, all.0) } else { near(r.1, all.1) };
            if at_side(edges.left, (spot.tile.left, spot.tile.right), (room.area.left, room.area.right)) {
                by.0 = 0;
            }
            if at_side(edges.top, (spot.tile.top, spot.tile.bottom), (room.area.top, room.area.bottom)) {
                by.1 = 0;
            }
        }
        board.resize(owner, (by.0 as f32, by.1 as f32), Some(edges), &room, &look, &mins);
        let (spots, tabs) = board.arrange(space, monitor, &room, &look, &mins);
        self.tiles.board.replace(Some(board));
        let mut told = self.tiles.pull.borrow_mut().as_mut().map(|k| std::mem::take(&mut k.told)).unwrap_or_default();
        for spot in spots.iter().filter(|s| s.seen && self.model.borrow().windows.get(&s.id).is_some_and(|w| w.home.is_none())) {
            let (window, place) = (hwnd(spot.id), to_r(&spot.r));
            let ready = match told.get(&spot.id) {
                Some((last, when)) => *last != place && (when.elapsed() > BUSY || sits(window, &to_f(last), NEAR)),
                None => !sits(window, &spot.r, NEAR),
            };
            if ready && !tasks::is_minimized(window) {
                put(window, &self.tiles.outer(window, &spot.r));
                told.insert(spot.id, (place, Instant::now()));
            }
        }
        if let Some(pull) = self.tiles.pull.borrow_mut().as_mut() {
            pull.told = told;
        }
        let here = |id: Id| spots.iter().any(|s| s.id == id);
        self.tiles.spots.borrow_mut().retain(|(_, s)| !here(s.id));
        self.tiles.tabs.borrow_mut().retain(|(t, _)| !t.windows.iter().any(|id| here(*id)));
        self.tiles.tabs.borrow_mut().extend(tabs.into_iter().map(|t| (t, list[monitor].scale)));
        self.tiles.spots.borrow_mut().extend(spots.into_iter().map(|s| (monitor, s)));
        self.mark_live();
    }

    /// It has just come to another space with the user, who goes on holding it.
    pub(super) fn pull_from_here(&self) {
        if self.tiles.is_pulling() {
            self.take_in();
            self.lay_out();
            let now = self.tiles.board.borrow().clone();
            if let (Some(pull), Some(now)) = (self.tiles.pull.borrow_mut().as_mut(), now) {
                (pull.start, pull.drop) = (now, None);
            }
        }
    }

    /// The user let go of it.
    pub(super) fn end_pull(&self) {
        if self.tiles.pull.borrow().as_ref().is_some_and(|k| k.native) {
            self.go_on_pulling();
        }
        let Some(pull) = self.tiles.pull.take() else { return };
        self.tiling.hide_preview();
        let (owner, list) = (id(pull.window), monitors());
        let given_up = unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) } < 0;
        if given_up {
            self.tiles.board.replace(Some(pull.start));
        }
        self.sync();
        self.take_in();
        let Some((space, monitor)) = self.tiles.ask(|b| b.place(owner)).flatten() else { return self.retile(None) };
        let to = monitor_at(&list, cursor());
        if pull.moving && !given_up {
            let is_tile = self.tiles.ask(|b| b.is_tile(owner)) == Some(true);
            match pull.drop {
                Some((near, way)) => drop(self.tiles.with(|b| b.drop_at(owner, near, way, self.room(&list, to, false).area))),
                None if to != monitor => {
                    let (areas, usual) = (self.areas(&list), self.tiles.usual.get());
                    self.tiles.with(|b| b.send(owner, space, to, &areas, usual));
                }
                None => {}
            }
            if !is_tile {
                self.tiles.before.borrow_mut().entry(owner).and_modify(|b| b.r = pack(&rect_of(pull.window)));
            }
        }
        self.tiles.mouse.set(cursor());
        // It is wherever the user left it.
        self.tiles.asked.borrow_mut().remove(&owner);
        self.retile(Some(owner));
    }

    /// The wheel with the keys of this mode held.
    pub(super) fn on_wheel(&self, down: bool, in_group: bool) {
        match (in_group, down) {
            (true, true) => self.tile_order(TileOrder::NextInGroup),
            (true, false) => self.tile_order(TileOrder::PreviousInGroup),
            (false, _) => self.order(if down { SpacesOrder::Next } else { SpacesOrder::Previous }),
        }
    }

    pub(super) fn choose_in_group(&self, id: Id) {
        if self.tiles.knows(id) && !self.stage.is_shown() {
            self.show_in_group(id);
        }
    }

    /// The keys of this mode, with their numbers: those of the user, and those that only the keyboard layer presses.
    pub(super) fn tile_keys(&self) -> Vec<(i32, Chord, bool)> {
        let mut all: Vec<(i32, Chord, bool)> = Vec::new();
        for (i, (order, chord)) in mosaic::keys(false).into_iter().enumerate() {
            all.push((TILE_KEYS + (i * mosaic::all().len() + order.code()) as i32, chord, order.repeats()));
        }
        all.extend(mosaic::all().iter().map(|o| (SECRET_KEYS + o.code() as i32, mosaic::secret(*o), o.repeats())));
        all
    }

    #[cfg(debug_assertions)]
    pub(super) fn describe_tiles(&self) -> String {
        format!("tiles={} spots={:?} hidden={:?}", self.tiles.ask(|b| b.write()).unwrap_or_default(), self.tiles.spots.borrow().iter().map(|(m, s)| (*m, s.id, to_r(&s.r), s.seen)).collect::<Vec<_>>(), self.tiles.hidden.borrow())
    }
}

/// The order of one of those keys.
pub(super) fn order_of(key: i32) -> Option<TileOrder> {
    let code = if key >= SECRET_KEYS { key - SECRET_KEYS } else { key - TILE_KEYS };
    (code >= 0).then(|| TileOrder::from_code(code as usize % mosaic::all().len()))?
}

/// Where the numbers of both begin. They are beyond those of the other keys.
pub(super) const TILE_KEYS: i32 = 1000;
pub(super) const SECRET_KEYS: i32 = 30000;

fn program_of(id: Id) -> String {
    process_path(window_pid(hwnd(id))).and_then(|p| Some(p.file_name()?.to_string_lossy().to_lowercase())).unwrap_or_default()
}

fn monitor_at(list: &[Monitor], p: POINT) -> usize {
    list.iter().position(|m| (m.rect.left..m.rect.right).contains(&p.x) && (m.rect.top..m.rect.bottom).contains(&p.y)).unwrap_or(0)
}

fn monitor_beside(list: &[Monitor], from: usize, way: Way) -> Option<usize> {
    let all: Vec<(Id, RectF)> = list.iter().enumerate().filter(|(i, _)| *i != from).map(|(i, m)| (i as Id, to_f(&m.rect))).collect();
    nearest(&to_f(&list.get(from)?.rect), &all, way).map(|i| i as usize)
}

fn inside(whole: &RectF, r: &RectF) -> bool {
    let (x, y) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    (whole.left..whole.right).contains(&x) && (whole.top..whole.bottom).contains(&y)
}

/// How much of the width of a window is on a screen.
fn seen_share(r: &RectF, screen: &RectF) -> f32 {
    (r.right.min(screen.right) - r.left.max(screen.left)).max(0.0) / (r.right - r.left).max(1.0)
}

/// A window of the same size in the middle of a place.
fn centred(r: &RECT, place: &RectF) -> RECT {
    let (w, h) = (width(r), height(r));
    let (x, y) = (((place.left + place.right) / 2.0) as i32 - w / 2, ((place.top + place.bottom) / 2.0) as i32 - h / 2);
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

/// The same inside a place, smaller if it does not fit.
fn kept_in(r: &RECT, place: &RectF) -> RECT {
    let p = to_r(place);
    let (w, h) = (width(r).min(width(&p)), height(r).min(height(&p)));
    let (x, y) = (r.left.clamp(p.left, p.right - w), r.top.clamp(p.top, p.bottom - h));
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_free_window_is_all_on_the_screen() {
        let place = RectF { left: 0.0, top: 40.0, right: 1000.0, bottom: 800.0 };
        let large = RECT { left: 900, top: -50, right: 1500, bottom: 1900 };
        let r = kept_in(&large, &place);
        assert_eq!((r.left, r.top, r.right, r.bottom), (400, 40, 1000, 800));
        let small = centred(&RECT { left: 7, top: 7, right: 107, bottom: 57 }, &place);
        assert_eq!((small.left, small.top, width(&small), height(&small)), (450, 395, 100, 50));
    }

    #[test]
    fn a_column_that_hardly_shows_is_not_under_the_mouse() {
        let screen = RectF { left: 0.0, top: 0.0, right: 1600.0, bottom: 900.0 };
        let at = |left: f32| seen_share(&RectF { left, top: 0.0, right: left + 800.0, bottom: 900.0 }, &screen);
        assert!(at(0.0) == 1.0 && at(1550.0) < WELL_SEEN && at(1200.0) > WELL_SEEN && at(-780.0) < WELL_SEEN && at(5000.0) == 0.0);
    }

    #[test]
    fn every_key_says_what_it_is_for() {
        for (i, order) in mosaic::all().iter().enumerate() {
            assert_eq!(order_of(SECRET_KEYS + i as i32), Some(*order));
            // The same order may have several.
            assert_eq!(order_of(TILE_KEYS + (7 * mosaic::all().len() + i) as i32), Some(*order));
        }
        // Windows does not take larger numbers, and both lists are apart.
        let most = TILE_KEYS as usize + mosaic::keys(false).len() * mosaic::all().len();
        assert!(most < SECRET_KEYS as usize && SECRET_KEYS as usize + mosaic::all().len() < 0xC000, "{most}");
    }

    #[test]
    fn videos_over_everything_are_known_by_their_title() {
        assert!(is_small_video("Picture-in-Picture") && is_small_video("Imagen en imagen") && !is_small_video("My pictures"));
    }
}
