//! Programs that want one of their windows in front, such as a game that has found a match. Wherever it is, in another
//! space or waiting at the side, it comes with the keyboard.
//!
//! They do it in two ways. Most of them ask Windows, which refuses it while the user does something else, for as long as it
//! has been told: RustWin takes that wait away while it is here. Others put their window over all the rest on their own, and
//! then only the order of the windows says so. One that only blinks does not ask for the front: that is what those of
//! messages do with each one, and it is for the dock to show it.
//!
//! There are also programs that put in front a window that is not seen, such as the one of WSL each time that it starts. The
//! user would write for nobody, so the one that had the keyboard has it again. Others are only slow to start, such as Task
//! Manager: they take the front first, and are seen a second later. Those have it back then.

use super::*;
use rustwin_core::win::{process_path, window_pid};
use windows::Win32::UI::WindowsAndMessaging::{GUI_INMENUMODE, GUI_POPUPMENUMODE, GUI_SYSTEMMENUMODE, GUITHREADINFO, GetGUIThreadInfo};
use windows::core::BOOL;

/// How long it waits for the order of the windows to stop changing, and for a window that has come to the front to take the
/// whole screen.
const SOON: u32 = 80;
const SETTLED: u32 = 1200;
/// For how long after moving windows itself it does not take it for something of their programs.
const OWN: Duration = Duration::from_millis(500);
/// How long a window that is in front has to be seen, and how long it waits to look again at one with a menu.
const UNSEEN: u32 = 200;
const AGAIN: u32 = 400;
/// How long a window that lost the keyboard for being hidden has to be seen, and how often it looks.
const SHOWS: Duration = Duration::from_secs(10);
const LOOKS: u32 = 60;
/// How long a program may take to attend that its window is in front.
const COMES: Duration = Duration::from_secs(2);
/// How many times in a row the keyboard is taken from the same program. One that insists knows what it does.
const TIMES: u32 = 3;
const IN_A_ROW: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct Asks {
    /// The windows there were, from the highest to the lowest, and when.
    order: RefCell<Vec<Id>>,
    when: Cell<Option<Instant>>,
    hook: Cell<HWINEVENTHOOK>,
    /// How long Windows refused them before, in milliseconds.
    usual: Cell<Option<u32>>,
    lifted: Cell<bool>,
    blinked: Cell<Option<(Id, Instant)>>,
    /// The last window in front that was seen.
    last: Cell<Option<Id>>,
    /// The one that Windows has said that is in front, from somewhere else, and when.
    comes: Cell<Option<(Id, Instant)>>,
    /// The program from which the keyboard has been taken, how many times in a row, and when.
    unseen: Cell<Option<(u32, u32, Instant)>>,
    /// The window that lost it, who has it since, once it is known, and when.
    taken: Cell<Option<(Id, Option<Id>, Instant)>>,
}

impl Asks {
    pub(super) fn it_comes(&self, owner: Option<Id>) {
        self.comes.set(owner.map(|owner| (owner, Instant::now())));
    }

    /// Windows says that a window comes to the front before its program has attended it. One that is busy, such as a browser
    /// that opens a page, takes a moment, and until then the one in front is still the one of before, or nobody. `front`: the
    /// one that is now.
    pub(super) fn waits_for_another(&self, front: Id) -> bool {
        let waits = self.comes.get().is_some_and(|(owner, when)| owner != front && when.elapsed() < COMES);
        if !waits {
            self.comes.set(None);
        }
        waits
    }
}

/// A window in the order they are now.
#[derive(Clone, Copy)]
struct Seen {
    id: Id,
    over_all: bool,
    minimized: bool,
}

/// The one that has been put over others that are still there, if it is now over all those of its kind. `before`: the order
/// they had, from the highest to the lowest.
fn raised(before: &[Id], now: &[Seen]) -> Option<Id> {
    let firsts = [true, false].map(|over_all| now.iter().find(|s| s.over_all == over_all && !s.minimized));
    firsts.into_iter().flatten().map(|s| s.id).find(|id| {
        let Some(was) = before.iter().position(|b| b == id) else { return false };
        let over_it = |other: &Id| now.iter().any(|s| s.id == *other && !s.minimized && !s.over_all);
        before[..was].iter().any(over_it)
    })
}

fn program_of(id: Id) -> String {
    process_path(window_pid(hwnd(id))).and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned())).unwrap_or_default()
}

/// Whether the user is in something that has the whole screen, such as a game. The desktop has it too, and does not count.
fn is_busy() -> bool {
    let front = root(unsafe { GetForegroundWindow() });
    let ours = front == unsafe { GetShellWindow() } || class_name(front).starts_with("RustWin.");
    !ours && tasks::fills(front).is_some()
}

/// Whether a window is hidden. One that is minimized or in another space is not: the user knows where it is.
fn is_hidden(window: HWND) -> bool {
    !window.is_invalid() && window != unsafe { GetShellWindow() } && !unsafe { IsWindowVisible(window) }.as_bool()
}

/// Whether the program of a hidden window shows something that hangs from it: a menu, or a small window of its own over the
/// others. Those of the notification area do it so, and they close when the keyboard goes.
fn has_menu(window: HWND) -> bool {
    unsafe {
        let mut pid = 0;
        let thread = GetWindowThreadProcessId(window, Some(&mut pid));
        let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        if GetGUIThreadInfo(thread, &mut info).is_ok() && (info.flags & (GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE)).0 != 0 {
            return true;
        }
        unsafe extern "system" fn look(hwnd: HWND, data: LPARAM) -> BOOL {
            let (pid, found) = unsafe { &mut *(data.0 as *mut (u32, bool)) };
            let over = || WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32).contains(WS_EX_TOPMOST);
            let large = || { let r = rect_of(hwnd); width(&r) > 1 && height(&r) > 1 };
            *found = window_pid(hwnd) == *pid && tasks::is_on_sight(hwnd) && over() && large();
            (!*found).into()
        }
        let mut data = (pid, false);
        let _ = EnumWindows(Some(look), LPARAM(&raw mut data as isize));
        data.1
    }
}

#[derive(Debug, PartialEq)]
enum Late {
    Wait,
    Forget,
    /// It is seen at last, and the user has not gone anywhere meanwhile.
    Give,
}

/// What to do with a window that lost the keyboard for being hidden. `seen`: nothing if it is not there any more. `has`: who
/// has the keyboard since, and `front` who has it now, 0 for nobody.
fn late(own: Id, seen: Option<bool>, has: Option<Id>, front: Id, age: Duration) -> Late {
    let stays = front == 0 || front == own || has.is_none_or(|has| has == front);
    match seen {
        Some(false) if stays && age < SHOWS => Late::Wait,
        Some(true) if stays && front != own => Late::Give,
        _ => Late::Forget,
    }
}

/// How many times in a row it has been done with a program, with this one. Nothing if it has to be left alone.
fn again(before: Option<(u32, u32, Instant)>, pid: u32, now: Instant) -> Option<u32> {
    let times = before.filter(|(p, _, when)| *p == pid && now - *when < IN_A_ROW).map_or(0, |(_, times, _)| times);
    (times < TIMES).then_some(times + 1)
}

fn refusal() -> Option<u32> {
    let mut time = 0u32;
    unsafe { SystemParametersInfoW(SPI_GETFOREGROUNDLOCKTIMEOUT, 0, Some((&raw mut time).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.ok()?;
    Some(time)
}

/// Only until the session ends: what is written in the settings of Windows stays as it is.
fn refuse_for(time: u32) -> bool {
    let set = || unsafe { SystemParametersInfoW(SPI_SETFOREGROUNDLOCKTIMEOUT, 0, Some(time as usize as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    // Only who could put a window in front now can change it.
    let done = set().or_else(|_| {
        tasks::have_the_last_word();
        set()
    });
    done.inspect_err(|e| log!("windows that ask for the front: {e}")).is_ok()
}

fn order_now() -> Vec<Seen> {
    let over_all = |h: HWND| WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } as u32).contains(WS_EX_TOPMOST);
    applications().into_iter().map(|(id, _)| Seen { id, over_all: over_all(hwnd(id)), minimized: tasks::is_minimized(hwnd(id)) }).collect()
}

unsafe extern "system" fn on_reorder(_: HWINEVENTHOOK, _: u32, hwnd: HWND, _: i32, _: i32, _: u32, _: u32) {
    if hwnd == unsafe { GetDesktopWindow() } {
        with(|h| unsafe { SetTimer(Some(h.hwnd), TIMER_ORDERED, SOON, None) });
    }
}

impl Host {
    pub(super) fn hear_those_who_ask(&self) {
        self.asks.order.replace(order_now().iter().map(|s| s.id).collect());
        // What RustWin moves counts too, for the order to be always that of now.
        self.asks.hook.set(unsafe { SetWinEventHook(EVENT_OBJECT_REORDER, EVENT_OBJECT_REORDER, None, Some(on_reorder), 0, 0, WINEVENT_OUTOFCONTEXT) });
        self.weigh_front();
    }

    pub(super) fn stop_hearing(&self) {
        let hook = self.asks.hook.take();
        if !hook.is_invalid() {
            let _ = unsafe { UnhookWinEvent(hook) };
        }
        self.let_them_ask(false);
    }

    fn let_them_ask(&self, on: bool) {
        if self.asks.lifted.get() == on {
            return;
        }
        if on {
            // One that closed in a hurry may have left it at nothing.
            self.asks.usual.set(refusal().filter(|time| *time > 0).or(self.asks.usual.get()).or(Some(200_000)));
        }
        if refuse_for(if on { 0 } else { self.asks.usual.get().unwrap_or(200_000) }) {
            self.asks.lifted.set(on);
        }
    }

    /// Nobody takes the user out of a game, or of anything else that has the whole screen, unless Windows allows it.
    pub(super) fn weigh_front(&self) {
        self.let_them_ask(!is_busy());
    }

    /// Another window is in front. Returns whether it is seen: one that is not has a moment to be, and nothing moves for it.
    pub(super) fn sees_front(&self, window: HWND) -> bool {
        let owner = root(window);
        if is_hidden(owner) {
            unsafe { SetTimer(Some(self.hwnd), TIMER_UNSEEN, UNSEEN, None) };
            return false;
        }
        if !owner.is_invalid() {
            self.asks.last.set(Some(id(owner)));
        }
        true
    }

    /// The one in front is still hidden: the one that was before it has the keyboard again.
    pub(super) fn take_from_unseen(&self) {
        let front = root(unsafe { GetForegroundWindow() });
        if !is_hidden(front) {
            return;
        }
        if self.stage.is_shown() || self.has_shelf() || has_menu(front) {
            unsafe { SetTimer(Some(self.hwnd), TIMER_UNSEEN, AGAIN, None) };
            return;
        }
        let (pid, now) = (window_pid(front), Instant::now());
        let Some(times) = again(self.asks.unseen.get(), pid, now) else { return };
        self.asks.unseen.set(Some((pid, times, now)));
        let desktop = unsafe { GetShellWindow() };
        let last = self.asks.last.get().filter(|last| tasks::is_on_sight(hwnd(*last)));
        log!("{} was in front without being seen, and {} has the keyboard again", program_of(id(front)), last.map(program_of).unwrap_or_default());
        match last {
            Some(last) if hwnd(last) == desktop => tasks::take_foreground(desktop),
            Some(last) if applications().iter().all(|(known, _)| *known != last) => tasks::take_foreground(hwnd(last)),
            last => self.focus(last.filter(|last| self.on_screen(*last))),
        }
        self.asks.taken.set(Some((id(front), last, now)));
        unsafe { SetTimer(Some(self.hwnd), TIMER_TAKEN, LOOKS, None) };
    }

    /// The window that lost the keyboard for being hidden may be seen by now. Returns whether it has it again.
    pub(super) fn look_at_taken(&self) -> bool {
        let Some((own, has, when)) = self.asks.taken.get() else { return false };
        let window = hwnd(own);
        let front = id(root(unsafe { GetForegroundWindow() }));
        let has = has.or(Some(front).filter(|front| *front != 0 && *front != own));
        let seen = unsafe { IsWindow(Some(window)) }.as_bool().then(|| tasks::is_on_sight(window));
        let turn = late(own, seen, has, front, when.elapsed());
        if turn == Late::Wait {
            self.asks.taken.set(Some((own, has, when)));
            unsafe { SetTimer(Some(self.hwnd), TIMER_TAKEN, LOOKS, None) };
            return false;
        }
        self.asks.taken.set(None);
        let gives = turn == Late::Give && !is_busy();
        if gives {
            log!("{} is seen now, and has the keyboard", program_of(own));
            tasks::focus(window);
        }
        gives
    }

    /// Another window is in front, which may take the whole screen in a moment.
    pub(super) fn weigh_front_soon(&self) {
        self.weigh_front();
        unsafe { SetTimer(Some(self.hwnd), TIMER_WEIGH, SETTLED, None) };
    }

    /// The order of the windows has changed. If it is because the program of one has put it over the others, it comes.
    pub(super) fn look_at_order(&self) {
        if self.stage.is_shown() || self.has_shelf() {
            unsafe { SetTimer(Some(self.hwnd), TIMER_ORDERED, 120, None) };
            return;
        }
        let now = order_now();
        let before = self.asks.order.replace(now.iter().map(|s| s.id).collect());
        // Anything that RustWin has moved since the last look may be the reason.
        let since = self.asks.when.replace(Some(Instant::now())).map_or(OWN, |when| when.elapsed().max(OWN));
        let front = id(root(unsafe { GetForegroundWindow() }));
        if let Some(asks) = raised(&before, &now).filter(|asks| *asks != front && !moved_by_us(since)) {
            self.come(asks, "is put over the others");
        }
    }

    /// Goes to a window that its program wants in front.
    pub(super) fn come(&self, owner: Id, why: &str) {
        let busy = is_busy();
        log!("{} {why}{}", program_of(owner), if busy { ", but something has the whole screen" } else { "" });
        if !busy {
            tasks::focus(hwnd(owner));
        }
    }

    /// A window blinks. It is only written down, once for each time.
    pub(super) fn on_blink(&self, window: HWND) {
        let owner = id(root(window));
        let again = self.asks.blinked.get().is_some_and(|(id, when)| id == owner && when.elapsed() < Duration::from_secs(60));
        if !again {
            log!("{} blinks", program_of(owner));
            self.asks.blinked.set(Some((owner, Instant::now())));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_one_that_comes_is_waited_for() {
        let asks = Asks::default();
        // Nobody has said that anyone comes.
        assert!(!asks.waits_for_another(1));
        asks.it_comes(Some(7));
        // The one of before is still in front, or nobody is, until it is there.
        assert!(asks.waits_for_another(1) && asks.waits_for_another(0) && !asks.waits_for_another(7));
        // Only once, and not for ever.
        assert!(!asks.waits_for_another(1));
        asks.comes.set(Instant::now().checked_sub(COMES).map(|when| (7, when)));
        assert!(!asks.waits_for_another(1));
        // The user has gone to another one meanwhile.
        asks.it_comes(Some(7));
        asks.it_comes(None);
        assert!(!asks.waits_for_another(1));
    }

    #[test]
    fn one_that_was_only_slow_to_be_seen_has_the_keyboard_again() {
        let (own, has, soon) = (7, Some(1), Duration::from_millis(900));
        assert_eq!(late(own, Some(false), has, 1, soon), Late::Wait);
        assert_eq!(late(own, Some(true), has, 1, soon), Late::Give);
        // Windows still says that it is the one in front, or nobody is, until the other attends it.
        assert_eq!(late(own, Some(false), has, own, soon), Late::Wait);
        assert_eq!(late(own, Some(true), None, 0, soon), Late::Give);
        // It has it already.
        assert_eq!(late(own, Some(true), has, own, soon), Late::Forget);
        // The user has gone to another one, it has closed, or it is never seen, as the one of WSL.
        assert_eq!(late(own, Some(true), has, 3, soon), Late::Forget);
        assert_eq!(late(own, None, has, 1, soon), Late::Forget);
        assert_eq!(late(own, Some(false), has, 1, SHOWS), Late::Forget);
    }

    #[test]
    fn a_program_that_insists_is_left_alone() {
        let now = Instant::now();
        assert_eq!(again(None, 7, now), Some(1));
        assert_eq!(again(Some((7, 1, now)), 7, now), Some(2));
        assert_eq!(again(Some((7, 3, now)), 7, now + Duration::from_secs(1)), None);
        // Another one, or the same much later, as the one of WSL.
        assert_eq!(again(Some((7, 3, now)), 8, now), Some(1));
        assert_eq!(again(Some((7, 3, now)), 7, now + Duration::from_secs(100)), Some(1));
    }

    fn now(list: &[Id]) -> Vec<Seen> {
        list.iter().map(|id| Seen { id: *id, over_all: false, minimized: false }).collect()
    }

    #[test]
    fn one_that_goes_over_the_others_is_noticed() {
        assert_eq!(raised(&[1, 2, 3], &now(&[3, 1, 2])), Some(3));
        assert_eq!(raised(&[1, 2, 3], &now(&[1, 2, 3])), None);
        // A new one is for who looks at those that open.
        assert_eq!(raised(&[1, 2], &now(&[9, 1, 2])), None);
    }

    #[test]
    fn being_the_first_because_another_has_gone_is_not_asking() {
        assert_eq!(raised(&[1, 2, 3], &now(&[2, 3])), None);
        // One that is minimized goes to the end.
        let mut after = now(&[2, 3, 1]);
        after[2].minimized = true;
        assert_eq!(raised(&[1, 2, 3], &after), None);
    }

    #[test]
    fn those_always_over_all_do_not_hide_it() {
        let mut after = now(&[7, 3, 1, 2]);
        after[0].over_all = true;
        assert_eq!(raised(&[7, 1, 2, 3], &after), Some(3));
        // Or it has just become one of them.
        after[1].over_all = true;
        assert_eq!(raised(&[7, 1, 2, 3], &now(&[7, 1, 2, 3])), None);
        let mut alone = now(&[3, 1, 2]);
        alone[0].over_all = true;
        assert_eq!(raised(&[1, 2, 3], &alone), Some(3));
    }
}
