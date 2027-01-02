//! Window messages RustWin components use to talk to each other.

use crate::carry::Slot;
use std::sync::OnceLock;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, FindWindowW, HWND_BROADCAST, PostMessageW, RegisterWindowMessageW, SMTO_ABORTIFHUNG, SMTO_NORMAL, SendMessageTimeoutW, WM_NULL,
    WM_COPYDATA,
};
use windows::core::{PCWSTR, w};

/// Hidden window that receives commands for RustWin.
///
/// Debug builds use their own names, so they can run while the release build is in use.
pub const DESKTOP_CLASS: PCWSTR =
    if cfg!(debug_assertions) { w!("RustWin.Desktop.Controller.Dev") } else { w!("RustWin.Desktop.Controller") };
pub const DOCK_CLASS: PCWSTR = if cfg!(debug_assertions) { w!("RustWin.Dock.Dev") } else { w!("RustWin.Dock") };

pub const SEARCH_CLASS: PCWSTR =
    if cfg!(debug_assertions) { w!("RustWin.Search.Dev") } else { w!("RustWin.Search") };
/// Hidden window that receives orders for RustWin Intelligence.
pub const AGENTS_CLASS: PCWSTR =
    if cfg!(debug_assertions) { w!("RustWin.Agents.Host.Dev") } else { w!("RustWin.Agents.Host") };

/// Hidden window that receives orders for RustWin Spaces.
pub const SPACES_CLASS: PCWSTR =
    if cfg!(debug_assertions) { w!("RustWin.Spaces.Host.Dev") } else { w!("RustWin.Spaces.Host") };

/// What RustWin Spaces is asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(usize)]
pub enum SpacesOrder {
    /// See every window and every space, or stop seeing them.
    Overview = 1,
    Previous = 2,
    Next = 3,
    New = 4,
    /// Take the current space out.
    Remove = 5,
    /// Take the window in front to the space beside.
    SendPrevious = 6,
    SendNext = 7,
    /// Put the window in front on a side of the screen.
    TileLeft = 10,
    TileRight = 11,
    TileUp = 12,
    TileDown = 13,
    Fill = 14,
    Restore = 15,
    /// Turn stage mode on or off.
    Stage = 16,
    /// In stage mode, put aside what is in the middle of the monitor where the mouse is.
    Desktop = 17,
    /// The same on every monitor, or bring it back.
    Aside = 18,
    /// In stage mode, take a window to the side. `lParam` is the window.
    PutAway = 19,
    /// Bring one that was minimized in stage mode, and waits at the side. `lParam` is the window. Whoever sends it knows by
    /// the answer whether it was one of those.
    Bring = 20,
    /// Go straight to one of the first spaces.
    To1 = 21,
    To2 = 22,
    To3 = 23,
    To4 = 24,
    To5 = 25,
    To6 = 26,
    /// Show only the row of spaces at the top of the monitor where the mouse is, to go to one.
    Row = 27,
}

impl SpacesOrder {
    pub fn from_wparam(w: WPARAM) -> Option<Self> {
        let all = [
            Self::Overview, Self::Previous, Self::Next, Self::New, Self::Remove, Self::SendPrevious, Self::SendNext, Self::TileLeft,
            Self::TileRight, Self::TileUp, Self::TileDown, Self::Fill, Self::Restore, Self::To1, Self::To2, Self::To3, Self::To4, Self::To5,
            Self::To6, Self::Row, Self::Stage, Self::Desktop, Self::Aside, Self::PutAway, Self::Bring,
        ];
        all.into_iter().find(|o| *o as usize == w.0)
    }

    /// The one that leads to a space, counted from 0, if there is.
    pub fn to(space: usize) -> Option<Self> {
        Self::from_wparam(WPARAM(Self::To1 as usize + space)).filter(|o| o.space() == Some(space))
    }

    /// The space it leads to, counted from 0, if it is one of those.
    pub fn space(self) -> Option<usize> {
        (self as usize).checked_sub(Self::To1 as usize)
    }

    /// Whether it is about where a window goes, and not about spaces.
    pub fn is_tile(self) -> bool {
        (Self::TileLeft as usize..=Self::Restore as usize).contains(&(self as usize))
    }
}

/// To RustWin Spaces. `wParam`: a [`SpacesOrder`].
pub fn spaces_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Spaces.Order")) })
}

/// To Desktop, from RustWin Spaces, when it changes. `wParam`: the space on screen, from 0. `lParam`: how many.
pub fn spaces_state_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Spaces.State")) })
}

/// To the dock, from RustWin Spaces, when the overview comes or goes. `wParam`: the window it is seen in, or zero.
pub fn overview_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Spaces.Overview")) })
}

/// To Desktop, from RustWin Spaces, when stage mode changes. `wParam`: the sum of the constants below.
pub fn stage_state_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Spaces.Stage")) })
}
/// It is on.
pub const STAGE_ON: usize = 1;
/// The sets that wait are at the side, and what is on the desktop leaves them room.
pub const STAGE_SIDE: usize = 2;
/// Some monitor shows its desktop, with nothing in the middle.
pub const STAGE_DESKTOP: usize = 4;
/// Windows may take the whole screen all the same: the sets hide meanwhile.
pub const STAGE_WHOLE: usize = 8;

/// To Desktop, from RustWin Spaces, when tiling mode changes. `wParam`: how the windows of the desktop on screen are put, or
/// zero when it is off.
pub fn tiles_state_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Spaces.Tiles")) })
}
pub const TILES_TILES: usize = 1;
pub const TILES_SCROLL: usize = 2;
pub const TILES_FLOAT: usize = 3;

/// To RustWin Spaces. `wParam`: the number of a [`crate::mosaic::TileOrder`].
pub fn tiles_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Spaces.TileOrder")) })
}

/// The width of the side where windows wait in stage mode, for a monitor of that width. In device-independent pixels.
pub fn stage_column(monitor: f32) -> f32 {
    (monitor * 0.1).clamp(148.0, 216.0).round()
}

/// To the dock, from RustWin Search, when the launcher comes or goes. `wParam`: its window, or zero.
pub fn launcher_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Search.Launcher")) })
}

/// Hidden window that receives orders for RustWin Capture, while it has something on screen.
pub const CAPTURE_CLASS: PCWSTR =
    if cfg!(debug_assertions) { w!("RustWin.Capture.Host.Dev") } else { w!("RustWin.Capture.Host") };

/// What RustWin Capture is asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(usize)]
pub enum CaptureOrder {
    /// Choose a part of the screen, and write on it.
    Area = 1,
    /// The same, to the clipboard as soon as it is chosen.
    CopyArea = 2,
    /// Everything there is on screen, at once.
    Screen = 3,
    CopyScreen = 4,
    /// Choose what to record, or stop recording.
    Video = 5,
    Stop = 6,
    /// Choose a part of the screen in three seconds, to catch what closes with a key.
    Later = 7,
}

impl CaptureOrder {
    const ALL: [(Self, &str); 7] = [
        (Self::Area, "--area"),
        (Self::CopyArea, "--copy-area"),
        (Self::Screen, "--screen"),
        (Self::CopyScreen, "--copy-screen"),
        (Self::Video, "--video"),
        (Self::Stop, "--stop"),
        (Self::Later, "--later"),
    ];

    pub fn from_wparam(w: WPARAM) -> Option<Self> {
        Self::ALL.into_iter().map(|(order, _)| order).find(|o| *o as usize == w.0)
    }

    pub fn from_argument(argument: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|(_, name)| *name == argument).map(|(order, _)| order)
    }

    pub fn argument(self) -> &'static str {
        Self::ALL.into_iter().find(|(order, _)| *order == self).map_or("", |(_, name)| name)
    }
}

/// To RustWin Capture. `wParam`: a [`CaptureOrder`].
pub fn capture_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Capture.Order")) })
}

/// Hidden window that receives orders for the game bar, while it has something to do.
pub const GAME_CLASS: PCWSTR = if cfg!(debug_assertions) { w!("RustWin.Game.Host.Dev") } else { w!("RustWin.Game.Host") };

/// What the game bar is asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(usize)]
pub enum GameOrder {
    /// Shows it over the game, or puts it away.
    Bar = 1,
    Picture = 2,
    /// Records the game, or stops.
    Record = 3,
    /// Only stops.
    Stop = 4,
    /// Keeps the last seconds.
    Replay = 5,
    Microphone = 6,
    /// Begins to have the last seconds ready, or not, and shows what was left over the game: when the session begins.
    Follow = 7,
    /// As [`Self::Bar`], with the Xbox button of a controller: there may be no mouse at hand.
    Pad = 8,
}

impl GameOrder {
    const ALL: [(Self, &str); 8] = [
        (Self::Bar, "--bar"),
        (Self::Picture, "--picture"),
        (Self::Record, "--record"),
        (Self::Stop, "--stop"),
        (Self::Replay, "--replay"),
        (Self::Microphone, "--microphone"),
        (Self::Follow, "--follow"),
        (Self::Pad, "--pad"),
    ];

    pub fn from_wparam(w: WPARAM) -> Option<Self> {
        Self::ALL.into_iter().map(|(order, _)| order).find(|o| *o as usize == w.0)
    }

    pub fn from_argument(argument: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|(_, name)| *name == argument).map(|(order, _)| order)
    }

    pub fn argument(self) -> &'static str {
        Self::ALL.into_iter().find(|(order, _)| *order == self).map_or("", |(_, name)| name)
    }
}

/// To the game bar. `wParam`: a [`GameOrder`]. `lParam`: the window that was in front.
pub fn game_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Game.Order")) })
}

/// How a recording is going.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(usize)]
pub enum Recording {
    #[default]
    None = 0,
    Running = 1,
    Paused = 2,
}

impl Recording {
    pub fn from_wparam(w: WPARAM) -> Self {
        [Self::Running, Self::Paused].into_iter().find(|r| *r as usize == w.0).unwrap_or_default()
    }
}

/// To Desktop, from RustWin Capture or the game bar, every second and when it changes. `wParam`: a [`Recording`]. `lParam`: seconds.
pub fn recording_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Capture.Recording")) })
}

/// What RustWin Search opens with.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(usize)]
pub enum SearchMode {
    Everything = 1,
    Apps = 2,
    Files = 3,
    Ai = 4,
}

impl SearchMode {
    pub fn from_wparam(w: WPARAM) -> Option<Self> {
        [Self::Everything, Self::Apps, Self::Files, Self::Ai].into_iter().find(|m| *m as usize == w.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(usize)]
pub enum Command {
    /// Desktop: replace Explorer. Dock: no effect.
    UseRustWin = 1,
    /// Desktop: bring Explorer back and wait in the background.
    UseExplorer = 2,
    Toggle = 3,
    /// Close the component. Desktop restores Explorer first.
    Quit = 4,
    /// Desktop: close without restoring anything, because a newer version is about to take its place.
    HandOver = 5,
    /// Desktop: say that an application only works with Explorer.
    NeedsExplorer = 6,
    /// Desktop: open its network panel.
    ShowNetwork = 7,
    /// Desktop: open the keyboard layer again, because which one to use has changed.
    RestartKeyboard = 8,
    /// Desktop: there is a new version of RustWin, which someone else has seen first.
    NewVersion = 9,
}

impl Command {
    pub fn from_wparam(w: WPARAM) -> Option<Self> {
        let all = [Self::UseRustWin, Self::UseExplorer, Self::Toggle, Self::Quit, Self::HandOver, Self::NeedsExplorer, Self::ShowNetwork, Self::RestartKeyboard, Self::NewVersion];
        all.into_iter().find(|c| *c as usize == w.0)
    }
}

/// `wParam`: a [`Command`].
pub fn command_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Command")) })
}

/// Key that follows [`keyboard_message`]. Windows only lets a program open something in front of the others when it
/// has just received a key.
pub const KEYBOARD_KEY: u8 = 0x87; // F24, which keyboards do not have.

/// Window of the keyboard layer.
/// The supervisor of the performance modes, which runs as administrator.
pub const SUPERVISOR_CLASS: PCWSTR = if cfg!(debug_assertions) { w!("RustWin.Supervisor.Dev") } else { w!("RustWin.Supervisor") };
/// To the supervisor. `wParam`: a window whose application has to be awake.
pub fn wake_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Wake")) })
}

/// Something is about to be done with a window: if a performance mode has its application asleep, it wakes up. It does not
/// wait, and what is asked of the window meanwhile is done when it can.
pub fn wake(window: HWND) {
    post(SUPERVISOR_CLASS, wake_message(), WPARAM(window.0 as usize), LPARAM(0));
}

/// What the supervisor answers to [`wake_message`] when somebody was asleep.
pub const WOKEN: isize = 2;

/// The same, and waits until the window answers, for who would be left waiting for it or would take it for a stuck one.
pub fn wake_now(window: HWND) {
    let Some(supervisor) = find(SUPERVISOR_CLASS) else { return };
    let mut answer = 0;
    unsafe {
        SendMessageTimeoutW(supervisor, wake_message(), WPARAM(window.0 as usize), LPARAM(0), SMTO_ABORTIFHUNG, 250, Some(&mut answer));
        if answer as isize == WOKEN {
            SendMessageTimeoutW(window, WM_NULL, WPARAM(0), LPARAM(0), SMTO_NORMAL, 400, None);
        }
    }
}

/// Asks RustWin Spaces for a window that is minimized. It returns whether Spaces brings it, because it was waiting at the
/// side: with anybody else it would be seen in its place before everything else moves.
pub fn bring(window: HWND) -> bool {
    let Some(spaces) = find(SPACES_CLASS) else { return false };
    let mut answer = 0;
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        SendMessageTimeoutW(spaces, spaces_message(), WPARAM(SpacesOrder::Bring as usize), LPARAM(window.0 as isize), SMTO_ABORTIFHUNG, 200, Some(&mut answer));
    }
    answer == 1
}

/// From the supervisor to Desktop, in `WM_COPYDATA`: the processes that sleep now, which cannot say anything themselves.
pub const ASLEEP: usize = 0x5653_4153;

pub const KEYS_CLASS: PCWSTR = if cfg!(debug_assertions) { w!("RustWin.Keys.Dev") } else { w!("RustWin.Keys") };

/// What Desktop asks the keyboard layer for.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(usize)]
pub enum KeysOrder {
    /// Read the configuration again.
    Reload = 1,
    TogglePause = 2,
    /// Let go of every key and close.
    Stop = 3,
    /// Leave the keys as they come for a while, because somebody is going to read them all. Answers how the keyboard being
    /// used works.
    Rest = 4,
    Wake = 5,
}

impl KeysOrder {
    pub fn from_wparam(w: WPARAM) -> Option<Self> {
        [Self::Reload, Self::TogglePause, Self::Stop, Self::Rest, Self::Wake].into_iter().find(|o| *o as usize == w.0)
    }
}

/// To the keyboard layer. `wParam`: a [`KeysOrder`].
pub fn keys_order_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Keys.Order")) })
}

/// To the keyboard layer when it reaches everything, from who does not: move a window of administrator. `wParam`:
/// the window. `lParam`: its place, 16 bits for each coordinate.
pub fn keys_move_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Keys.Move")) })
}

/// Some keyboard needs it, and it is listening.
pub const KEYS_ON: usize = 1;
pub const KEYS_PAUSED: usize = 2;
/// It also reaches the windows of administrator.
pub const KEYS_EVERYWHERE: usize = 4;

/// To Desktop, from the keyboard layer, whenever it changes. `wParam`: the bits above.
pub fn keys_state_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Keys.State")) })
}

/// To Desktop, when the user begins to type on a keyboard with another layout. `wParam`: a global atom with its
/// name, which the receiver deletes, or zero.
pub fn keys_layout_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Keys.Layout")) })
}

/// To Desktop, from the keyboard layer. `wParam`: which action.
pub fn keyboard_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Keyboard.Action")) })
}

/// Dock to Desktop. `wParam`: dock window. `lParam`: a [`Room`].
///
/// Only Desktop sets the work area, so that components never overwrite each other's reservation.
pub fn reserve_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Reserve")) })
}

/// What to keep free at the bottom of the monitors.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Room {
    /// In device-independent pixels.
    pub tall: f32,
    /// On every monitor, and not only on the main one.
    pub everywhere: bool,
}

impl Room {
    const EVERYWHERE: isize = 1 << 24;

    pub fn pack(self) -> LPARAM {
        LPARAM((self.tall.max(0.0) * 100.0).round() as isize | if self.everywhere { Self::EVERYWHERE } else { 0 })
    }

    pub fn unpack(l: LPARAM) -> Self {
        Self { tall: (l.0 & (Self::EVERYWHERE - 1)) as f32 / 100.0, everywhere: l.0 & Self::EVERYWHERE != 0 }
    }

    /// In the pixels of a monitor.
    pub fn on(self, scale: f32, primary: bool) -> i32 {
        if primary || self.everywhere { (self.tall * scale).round() as i32 } else { 0 }
    }
}

/// To RustWin Search. `wParam`: a [`SearchMode`]. Asking again for the one on screen closes it.
pub fn search_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Search.Open")) })
}

/// To RustWin Search, when the tasks of the agents change. `wParam` is 1 when only a conversation grew.
pub fn agents_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe {
        RegisterWindowMessageW(if cfg!(debug_assertions) { w!("RustWin.Agents.Dev") } else { w!("RustWin.Agents") })
    })
}

/// To Desktop, from each program of RustWin when it starts. `wParam`: its process, to know if it fails.
pub fn watch_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Watch")) })
}

/// Sent to every window when the configuration or the theme changes.
pub fn config_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe {
        RegisterWindowMessageW(if cfg!(debug_assertions) { w!("RustWin.Config.Dev") } else { w!("RustWin.Config") })
    })
}

pub fn announce_config() {
    let _ = unsafe { PostMessageW(Some(HWND_BROADCAST), config_message(), WPARAM(0), LPARAM(0)) };
}

/// Asks the dock to keep an application. The parts travel separated by tabs, which none of them can contain.
pub fn pin_to_dock(name: &str, id: &str, program: &str) -> bool {
    pin(name, id, program, "") != 0
}

/// The same, for one that has been let go over the dock. Returns where its icon goes, if it is somewhere.
pub fn pin_at(name: &str, id: &str, program: &str, p: POINT) -> Option<Slot> {
    Slot::unpack(pin(name, id, program, &format!("{} {}", p.x, p.y)))
}

fn pin(name: &str, id: &str, program: &str, place: &str) -> usize {
    let text = format!("{name}\t{id}\t{program}\t{place}");
    let data = COPYDATASTRUCT { dwData: PIN, cbData: text.len() as u32, lpData: text.as_ptr() as *mut _ };
    let l = LPARAM(&raw const data as isize);
    let mut answer = 0;
    let send = |dock| unsafe { SendMessageTimeoutW(dock, WM_COPYDATA, WPARAM(0), l, SMTO_ABORTIFHUNG, 1000, Some(&mut answer)) };
    if find(DOCK_CLASS).map(send).is_some_and(|sent| sent.0 != 0) { answer } else { 0 }
}

const PIN: usize = 1;

/// An application for the dock to keep.
pub struct Pin {
    pub name: String,
    pub id: String,
    pub program: String,
    /// Where it was let go, on screen.
    pub at: Option<POINT>,
}

/// Reads what [`pin_to_dock`] or [`pin_at`] sent.
///
/// # Safety
/// `l` must be the `lParam` of a `WM_COPYDATA`.
pub unsafe fn pinned(l: LPARAM) -> Option<Pin> {
    let data = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
    if data.dwData != PIN {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize) };
    let mut parts = std::str::from_utf8(bytes).ok()?.split('\t');
    let mut next = || parts.next().map(str::to_owned);
    let (name, id, program) = (next()?, next()?, next()?);
    let at = next().and_then(|place| {
        let (x, y) = place.split_once(' ')?;
        Some(POINT { x: x.parse().ok()?, y: y.parse().ok()? })
    });
    Some(Pin { name, id, program, at })
}

pub fn find(class: PCWSTR) -> Option<HWND> {
    unsafe { FindWindowW(class, None) }.ok().filter(|h| !h.is_invalid())
}

pub fn send(class: PCWSTR, command: Command) -> bool {
    post(class, command_message(), WPARAM(command as usize), LPARAM(0))
}

pub fn post(class: PCWSTR, message: u32, w: WPARAM, l: LPARAM) -> bool {
    find(class).is_some_and(|hwnd| unsafe { PostMessageW(Some(hwnd), message, w, l) }.is_ok())
}

#[cfg(test)]
mod room {
    use super::Room;

    #[test]
    fn it_arrives_as_it_was_sent() {
        for room in [Room::default(), Room { tall: 68.0, everywhere: true }, Room { tall: 57.5, everywhere: false }] {
            assert_eq!(Room::unpack(room.pack()), room);
        }
        let room = Room { tall: 60.0, everywhere: true };
        assert_eq!((room.on(1.0, true), room.on(1.5, false)), (60, 90));
        // Only on the main one, if the dock never leaves it.
        assert_eq!((Room { everywhere: false, ..room }).on(1.5, false), 0);
    }
}
