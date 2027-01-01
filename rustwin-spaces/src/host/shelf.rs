//! A window that the user takes to the top of the screen. The row of desktops of the overview comes, without the rest, and
//! the window goes on in their hand as a picture that gets as small as those of the row. Over a desktop, its windows make
//! room for it, and that is where it goes if they let it go. Away from the top it is a window again.

use super::*;
use crate::grip;
use crate::stage::{Spot, set_the_pace};
use crate::tiling::work_area;
use crate::windows_now::{go_on_dragging, seen_at, stop_dragging};
use crate::zones::WHOLE;
use rustwin_core::win::{cursor, is_out_of_reach, width};
use windows::Win32::Graphics::Dwm::DwmFlush;

/// How long it has to be at the top of the screen, which ends under the status bar. With free windows, the top is also for those that will fill the
/// screen, and for the layouts.
const SOON: Duration = Duration::from_millis(80);
const LATE: Duration = Duration::from_millis(400);
/// How long the desktops stay once everything in them has taken its place, and how long with the mouse still over them, for
/// the user to go to one.
const SEEN: Duration = Duration::from_millis(420);
const STAYS: Duration = Duration::from_millis(2500);
/// How long the mouse can be out of the row when it is only for looking.
const OUT: Duration = Duration::from_millis(220);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Held,
    /// There is no window: the user only looks. Since when the mouse is out of the row.
    Looks(Option<Instant>),
    /// It is in another desktop, or on its way to it. Since when nothing moves there.
    Goes(Instant),
    /// It comes back to the screen, to that place.
    Back(RECT),
    /// Nothing else moves here. What comes now may move everything else, so it waits until this has ended.
    Done(Then),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Then {
    /// The window, if it is in this desktop. Whether it has to fill the screen.
    Stay(Option<Id>, bool),
    /// The user wants to go to another desktop.
    Go(usize),
    /// The window goes on in their hand.
    Hold,
    Nothing,
}

#[derive(Clone, Copy)]
pub struct Shelf {
    id: Id,
    /// Where it was when the user took it.
    home: RECT,
    /// It was let go at the very top, where it fills the screen.
    fills: bool,
    /// Where the mouse was, and on what its button went down, once the window is in a desktop.
    mouse: POINT,
    pressed: Option<Option<Spot>>,
    /// The user wants nothing of the row, wherever the mouse is.
    leaves: bool,
    phase: Phase,
}

fn is_held() -> bool {
    is_pressed() || grip::holds()
}

impl Host {
    /// Whether a window is in the hand of the user as a picture, and the real one is out of the screen.
    pub(super) fn is_on_shelf(&self, id: Id) -> bool {
        self.shelf.get().is_some_and(|s| s.id == id)
    }

    pub(super) fn has_shelf(&self) -> bool {
        self.shelf.get().is_some()
    }

    /// The user goes on with a window. If they stay with it at the top of the screen, the desktops come.
    pub(super) fn reach_top(&self) {
        let Some(carry) = self.carry.get().filter(|c| c.moving && !self.stage.is_shown()) else { return self.top.set(None) };
        let (p, list) = (cursor(), monitors());
        // While Windows moves a window it does not let the mouse go over the status bar.
        let at_top = |m: &Monitor| (m.rect.left..m.rect.right).contains(&p.x) && (m.rect.top..=work_area(m).top + (2.0 * m.scale) as i32).contains(&p.y);
        // With another monitor over it, the window is only going there.
        let goes_up = |m: &Monitor| list.iter().any(|o| o.rect.bottom == m.rect.top && (o.rect.left..o.rect.right).contains(&p.x));
        if self.is_over_side() || !list.iter().any(|m| at_top(m) && !goes_up(m)) {
            return self.top.set(None);
        }
        let since = self.top.get().unwrap_or_else(Instant::now);
        self.top.set(Some(since));
        let wait = if self.organizes() { SOON } else { LATE };
        if since.elapsed() >= wait {
            self.top.set(None);
            self.open_shelf(&carry);
        }
    }

    fn open_shelf(&self, carry: &Carry) {
        let main = root(carry.window);
        let owner = id(main);
        self.sync();
        self.notice();
        if !self.model.borrow().windows.get(&owner).is_some_and(|w| w.home.is_none()) || is_out_of_reach(main) {
            return;
        }
        // Taken by any part of it with the keys of tiling mode, and its program knows nothing.
        let gripped = grip::holds();
        // One that filled the screen has taken another size since.
        let (from, now) = (carry.from, rect_of(main));
        let same = (width(&from), height(&from)) == (width(&now), height(&now));
        let home = self.place_in_tile(owner).unwrap_or(if same { from } else { now });
        if let Err(e) = self.stage.shelf(&self.model.borrow(), Some(owner), cursor()) {
            log!("desktops at the top: {e}");
            return self.stage.hide();
        }
        // In another desktop it is where it was, and not where the user has taken it now.
        self.stage.foresee(&[(owner, home)]);
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_DRAG) };
        self.carry.set(None);
        self.tiling.forget();
        self.turns.grabbed.set(None);
        self.forget_pull();
        self.shelf.set(Some(Shelf { id: owner, home, fills: false, mouse: cursor(), pressed: None, leaves: false, phase: Phase::Held }));
        // Its picture is already over it. Its program stops moving it, and it goes out of the screen.
        stop_dragging(main, cursor());
        if let Some(placed) = self.model.borrow_mut().windows.get_mut(&owner) {
            placed.home = Some(pack(&home));
        }
        self.keep_away(main);
        let before = set_the_pace(true);
        self.stage.run_shelf(|| self.follow_shelf());
        set_the_pace(before);
        let ended = self.shelf.take();
        if !matches!(ended.map(|s| s.phase), Some(Phase::Done(Then::Go(_)))) {
            self.stage.hide();
        }
        match ended.map(|s| s.phase) {
            Some(Phase::Done(then)) => self.after_shelf(main, gripped, then),
            Some(_) => {
                // RustWin is closing, or something went wrong.
                self.model.borrow_mut().windows.entry(owner).and_modify(|w| w.home = None);
                move_to(main, home.left, home.top);
            }
            // The window has closed.
            None => {}
        }
        self.look_soon();
    }

    fn after_shelf(&self, main: HWND, gripped: bool, then: Then) {
        self.save();
        match then {
            Then::Nothing => {}
            Then::Go(to) => self.go_from_row(to),
            Then::Hold if gripped => self.pull(1, main),
            Then::Hold => go_on_dragging(main),
            Then::Stay(back, fills) => {
                if self.tiles.is_on() {
                    let next = back.or_else(|| self.last_tile_here());
                    self.retile(next);
                    if next.is_none() {
                        self.focus(None);
                    }
                } else if back.is_none() {
                    self.focus(None);
                }
                if fills {
                    let options = self.config.borrow().tiling.clone();
                    self.tiling.put(main, WHOLE, None, &options);
                }
            }
        }
    }

    /// Nothing else has to be done here. Returns that it is so.
    fn end_shelf(&self, then: Then) -> bool {
        let shelf = self.shelf.get();
        self.shelf.set(shelf.map(|s| Shelf { phase: Phase::Done(then), ..s }));
        false
    }

    /// Its program may put it back on the screen when it is taken from it.
    fn keep_away(&self, main: HWND) {
        let (now, screen) = (rect_of(main), bounds(&monitors()));
        if overlap(&now, &screen) {
            move_to(main, now.left, now.top + height(&screen) + 600);
        }
    }

    /// Once for each frame. Returns whether there is more to do.
    fn follow_shelf(&self) -> bool {
        let Some(shelf) = self.shelf.get() else { return false };
        if let Phase::Looks(out) = shelf.phase {
            return self.look_from_shelf(shelf, out);
        }
        let main = hwnd(shelf.id);
        if !unsafe { IsWindow(Some(main)) }.as_bool() {
            self.shelf.set(None);
            return false;
        }
        match shelf.phase {
            Phase::Done(_) | Phase::Looks(_) => false,
            Phase::Held => self.hold_on_shelf(shelf, main),
            Phase::Goes(since) => self.stay_on_shelf(shelf, since),
            Phase::Back(place) => {
                if !self.stage.is_back(shelf.id) {
                    return true;
                }
                self.come_back_from_shelf(main, &place);
                self.end_shelf(Then::Stay(Some(shelf.id), shelf.fills))
            }
        }
    }

    /// The mouse is at the top of the screen, where there is nothing: the desktops come, for the user to go to one.
    pub(super) fn open_row(&self) {
        let front = unsafe { GetForegroundWindow() };
        // The launcher, a menu, or a panel of the bar.
        let busy = class_name(front).starts_with("RustWin.") && front != unsafe { GetShellWindow() } && !is_application(front);
        let taken = self.carry.get().is_some() || self.tiles.is_pulling() || self.turns.hold.borrow().is_some() || self.has_shelf();
        if !self.config.borrow().spaces.reveal || busy || taken || is_pressed() {
            return;
        }
        if self.stage.is_shown() {
            // Windows are still moving. Once they have ended, if the mouse is still there.
            let p = cursor();
            if self.stage.mode.get().is_passing() && monitors().iter().any(|m| (m.rect.left..m.rect.right).contains(&p.x) && (m.rect.top..=m.rect.top + 1).contains(&p.y)) {
                unsafe { SetTimer(Some(self.hwnd), TIMER_ROW, 60, None) };
            }
            return;
        }
        self.sync();
        self.notice();
        if let Err(e) = self.stage.shelf(&self.model.borrow(), None, cursor()) {
            log!("desktops at the top: {e}");
            return self.stage.hide();
        }
        self.look_from_row();
    }

    /// Goes to a desktop, and the row stays until the mouse leaves it.
    fn go_from_row(&self, to: usize) {
        if to == self.model.borrow().current {
            return self.look_from_row();
        }
        if !self.config.borrow().spaces.animation {
            self.stage.hide();
        }
        self.go(to, None);
    }

    /// The new desktop is there, with the row still over it.
    pub(super) fn rest_under_row(&self) {
        self.stage.leave_only_row();
        self.arrive_in_space();
        if self.stage.is_behind(&self.model.borrow()) {
            self.changed();
        }
        // Once everything that has brought it here has ended.
        let _ = unsafe { PostMessageW(Some(self.hwnd), MSG_ROW, WPARAM(0), LPARAM(0)) };
    }

    /// Attends the mouse while the row of desktops is there.
    pub(super) fn look_from_row(&self) {
        if self.stage.mode.get() != Mode::Shelf || self.has_shelf() {
            return;
        }
        self.shelf.set(Some(Shelf { id: 0, home: RECT::default(), fills: false, mouse: cursor(), pressed: None, leaves: false, phase: Phase::Looks(None) }));
        let before = set_the_pace(true);
        self.stage.run_shelf(|| self.follow_shelf());
        set_the_pace(before);
        match self.shelf.take().map(|s| s.phase) {
            Some(Phase::Done(Then::Go(to))) => self.go_from_row(to),
            _ => self.stage.hide(),
        }
        self.look_soon();
    }

    fn look_from_shelf(&self, mut shelf: Shelf, out: Option<Instant>) -> bool {
        let (spot, over) = self.stage.look_at_row(cursor());
        shelf.pressed = if is_pressed() { shelf.pressed.or(Some(spot)) } else { None };
        // A click on anything else is for it.
        shelf.leaves |= unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) } < 0 || shelf.pressed == Some(None);
        let leaves = shelf.leaves;
        let out = if over && !leaves { None } else { out.or(Some(Instant::now())) };
        shelf.phase = Phase::Looks(out);
        self.shelf.set(Some(shelf));
        match self.stage.take_click() {
            Some(Spot::Space(to)) if to != self.model.borrow().current => return self.end_shelf(Then::Go(to)),
            Some(Spot::AddSpace) => self.chosen(Choice::AddSpace),
            Some(Spot::RemoveSpace(i)) => self.chosen(Choice::RemoveSpace(i)),
            _ => {}
        }
        let goes = leaves || out.is_some_and(|since| since.elapsed() >= OUT);
        self.stage.show_row(!goes);
        if goes && self.stage.is_row_away() {
            return self.end_shelf(Then::Nothing);
        }
        true
    }

    /// The window is in its desktop. The row leaves on its own, but not from under the mouse: the user may want to go there.
    fn stay_on_shelf(&self, mut shelf: Shelf, since: Instant) -> bool {
        let p = cursor();
        let (_, over) = self.stage.look_at_row(p);
        if over {
            self.stage.show_row(true);
        }
        let (down, moves) = (is_pressed(), p != shelf.mouse);
        shelf.mouse = p;
        let busy = !self.stage.is_row_still() || over && (moves || down);
        shelf.phase = Phase::Goes(if busy { Instant::now() } else { since });
        self.shelf.set(Some(shelf));
        match self.stage.take_click() {
            Some(Spot::Space(to)) => {
                // It may be still on its way there.
                self.deliver();
                return self.end_shelf(Then::Go(to));
            }
            Some(Spot::AddSpace) => self.chosen(Choice::AddSpace),
            Some(Spot::RemoveSpace(i)) => {
                self.deliver();
                self.chosen(Choice::RemoveSpace(i));
            }
            _ => {}
        }
        if !busy && since.elapsed() >= if over { STAYS } else { SEEN } {
            self.stage.show_row(false);
            if self.stage.is_row_away() {
                return self.end_shelf(Then::Stay(None, false));
            }
        }
        true
    }

    fn hold_on_shelf(&self, shelf: Shelf, main: HWND) -> bool {
        self.keep_away(main);
        let p = cursor();
        self.stage.take_to(p);
        if unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) } < 0 {
            self.send_back_from_shelf(shelf, shelf.home);
            return true;
        }
        if is_held() {
            if self.stage.is_out_of_shelf() {
                // Away from the top, the window goes on in their hand as it was.
                let place = self.real_place(main).unwrap_or(shelf.home);
                self.come_back_from_shelf(main, &place);
                return self.end_shelf(if is_held() { Then::Hold } else { Then::Stay(Some(shelf.id), false) });
            }
            return true;
        }
        let current = self.model.borrow().current;
        match self.stage.space_under() {
            Some(to) if to != current => {
                self.stage.drop_from_hand(to);
                self.shelf.set(Some(Shelf { phase: Phase::Goes(Instant::now()), ..shelf }));
            }
            _ if self.tiles.is_on() => {
                let place = self.place_in_tile(shelf.id).unwrap_or(shelf.home);
                self.send_back_from_shelf(shelf, place);
            }
            _ => {
                let list = monitors();
                let monitor = list.get(self.pointed_monitor());
                let top = monitor.map(|m| work_area(m).top);
                let mut place = self.real_place(main).unwrap_or(shelf.home);
                // Its title always within reach.
                let down = top.map_or(0, |top| (top - place.top).max(0));
                (place.top, place.bottom) = (place.top + down, place.bottom + down);
                let fills = self.drag_options().edges && top.is_some_and(|top| p.y <= top + 2);
                self.send_back_from_shelf(Shelf { fills, ..shelf }, place);
            }
        }
        true
    }

    /// Where a window would be in its true size with the mouse where it is.
    fn real_place(&self, main: HWND) -> Option<RECT> {
        let (now, seen, r) = (rect_of(main), seen_at(main, &rect_of(main)), self.stage.place_in_hand()?);
        let (left, top) = (r.left - (seen.left - now.left), r.top - (seen.top - now.top));
        Some(RECT { left, top, right: left + width(&now), bottom: top + height(&now) })
    }

    fn send_back_from_shelf(&self, shelf: Shelf, place: RECT) {
        let seen = seen_at(hwnd(shelf.id), &place);
        self.stage.take_back(shelf.id, &seen);
        self.shelf.set(Some(Shelf { phase: Phase::Back(place), ..shelf }));
    }

    /// The real window takes the place of its picture, which goes once it is there.
    fn come_back_from_shelf(&self, main: HWND, place: &RECT) {
        self.model.borrow_mut().windows.entry(id(main)).and_modify(|w| w.home = None);
        move_to(main, place.left, place.top);
        let there = || (rect_of(main).left, rect_of(main).top) == (place.left, place.top);
        let deadline = Instant::now() + Duration::from_millis(200);
        while !there() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        // Its program paints it, and Windows shows it, before its picture goes.
        for _ in 0..2 {
            let _ = unsafe { DwmFlush() };
        }
    }
}
