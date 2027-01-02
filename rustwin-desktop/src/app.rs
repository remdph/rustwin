//! Coordinates the shell: owns the windows, the current mode and the switch between RustWin and Explorer.

use crate::active::Tracker;
use crate::aside::Aside;
use crate::alt_tab::AltTab;
use crate::audio::Audio;
use crate::banners::Banners;
use crate::bar::{self, Bar};
use crate::desktop::Desktop;
use crate::clippings::Clippings;
use crate::clips::Clips;
use rustwin_core::playing::{Order, Playing};
use crate::reach::{Reach, Wanted};
use crate::gamepad::Button;
use crate::gauge::{self, Gauge, Reading};
use crate::input::Input;
use crate::items;
use crate::network::Net;
use crate::notices::{self, Told};
use crate::panel::{self, Panel};
use crate::recent::Recent;
use crate::calendar::Calendar;
use crate::place;
use crate::quiet::Quiet;
use crate::status::{self, Status};
use crate::switcher;
use crate::takeover;
use crate::tray::Tray;
use crate::watch::Watch;
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};
use rustwin_core::backdrop::{self, Monitor};
use rustwin_core::gfx::{Bitmap, Gfx, Pixels};
use rustwin_core::ipc::{self, CaptureOrder, Command, GameOrder, Recording, Room};
use rustwin_core::{glass, log};
use rustwin_core::menu;
use rustwin_core::shortcuts::{self, Chord};
use rustwin_core::{process, reports, tasks};
use rustwin_core::shell::images::ImageLoader;
use rustwin_core::theme::{Surface, Theme};
use rustwin_core::i18n::tr;
use rustwin_core::{config, dialog, integration};
use rustwin_core::config::Config;
use rustwin_core::win::{create_window, cursor, register_class};
use rustwin_keyboard::Light;
use rustwin_keyboard::engine::Action;
use rustwin_keyboard::{everywhere, remote};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::SystemServices::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

const MSG_STATUS: u32 = WM_APP + 1;
const MSG_ICON: u32 = WM_APP + 2;
const MSG_FILES: u32 = WM_APP + 3;
pub const MSG_SWITCHER: u32 = WM_APP + 4;
const MSG_CONFIG_FILES: u32 = WM_APP + 5;
const MSG_APP_ICON: u32 = WM_APP + 6;
const MSG_NEWS: u32 = WM_APP + 7;
const MSG_TOLD: u32 = WM_APP + 8;
const MSG_XBOX: u32 = WM_APP + 9;
const MSG_LIGHT: u32 = WM_APP + 10;
const MSG_CLIPS: u32 = WM_APP + 11;
const MSG_TAPPED: u32 = WM_APP + 12;

/// How bright the screen is goes in `wParam`, up to this.
const BRIGHTEST: f32 = 10_000.0;

const TIMER_CLOCK: usize = 1;
const TIMER_REBUILD: usize = 2;
const TIMER_EXPLORER: usize = 3;
const TIMER_THEN: usize = 10;
const TIMER_HOUSEKEEPING: usize = 4;
const TIMER_INPUT: usize = 5;
const TIMER_ASKED: usize = 7;
const TIMER_OFFER: usize = 8;
const TIMER_STARTUP: usize = 9;
const TIMER_KEYS: usize = 11;
const TIMER_FILLED: usize = 12;
const TIMER_REACH: usize = 13;
const TIMER_SHARE: usize = 14;
const TIMER_PLAYED: usize = 15;
/// How long the button for captures of a controller is down when it is to record.
const HELD: u32 = 500;
/// How long a game is in front when it is being played, and has not just passed by.
const PLAYED: u32 = 8000;
/// How often it looks whether the program that the user wants has come.
const REACHES: u32 = 120;
pub const TIMER_WINDOW_KEY: usize = 6;

/// Start page of RustWin Files.
const FILES_HOME: &str = "rustwin:home";

/// Those of the user: the first number for the first of [`KEYS`], with room for a few keys for each.
const HOTKEY_USER: i32 = 200;
const ROOM: usize = 8;

#[derive(Clone, Copy, PartialEq)]
enum Does {
    Toggle,
    Run,
    Files,
    Terminal,
    Settings,
    Capture(CaptureOrder),
    Game(GameOrder),
    Perform(Action),
}

/// What this program does with the keys of the user, by the name of each shortcut. Search has its own, and so do the
/// windows and the desktops.
const KEYS: [(&str, Does); 26] = [
    ("general_explorer", Does::Toggle),
    ("general_run", Does::Run),
    ("general_files", Does::Files),
    ("general_terminal", Does::Terminal),
    ("general_settings", Does::Settings),
    ("general_find_files", Does::Perform(Action::FindFiles)),
    ("general_apps", Does::Perform(Action::Apps)),
    ("general_monitor", Does::Perform(Action::Monitor)),
    ("general_show_desktop", Does::Perform(Action::ShowDesktop)),
    ("general_dock", Does::Perform(Action::ToggleDock)),
    ("general_language", Does::Perform(Action::NextLanguage)),
    ("windows_minimize", Does::Perform(Action::Minimize)),
    ("windows_hide", Does::Perform(Action::Hide)),
    ("windows_hide_others", Does::Perform(Action::HideOthers)),
    ("windows_quit", Does::Perform(Action::Quit)),
    ("capture_area", Does::Capture(CaptureOrder::Area)),
    ("capture_later", Does::Capture(CaptureOrder::Later)),
    ("capture_screen", Does::Capture(CaptureOrder::Screen)),
    ("capture_copy_area", Does::Capture(CaptureOrder::CopyArea)),
    ("capture_copy_screen", Does::Capture(CaptureOrder::CopyScreen)),
    // The same one stops it.
    ("capture_video", Does::Capture(CaptureOrder::Video)),
    ("game_bar", Does::Game(GameOrder::Bar)),
    ("game_picture", Does::Game(GameOrder::Picture)),
    ("game_record", Does::Game(GameOrder::Record)),
    ("game_replay", Does::Game(GameOrder::Replay)),
    ("game_microphone", Does::Game(GameOrder::Microphone)),
];

/// Only while a window of administrator is in front.
const HOTKEY_SEARCH: i32 = 7;
/// The first of sixteen, one for each set of modifiers that may be down.
const HOTKEY_ASKED: i32 = 100;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    /// RustWin is the shell and Explorer is closed.
    RustWin,
    /// Explorer is the shell and RustWin waits in its notification area.
    Explorer,
}

/// Everything needed to paint, replaced as a whole when the environment changes.
pub struct Scene {
    pub gfx: Rc<Gfx>,
    pub theme: Theme,
    pub config: Config,
    pub monitors: Vec<Monitor>,
    /// One per monitor.
    pub wallpapers: Vec<Bitmap>,
}

pub struct App {
    hwnd: HWND,
    mode: Cell<Mode>,
    /// Fake monitor for `--preview`, which never touches Explorer.
    preview: Option<Monitor>,
    /// Guards against a second switch arriving from the nested message loop of the first.
    busy: Cell<bool>,
    scene: RefCell<Option<Rc<Scene>>>,
    desktop: RefCell<Option<Rc<Desktop>>>,
    bars: RefCell<Vec<Rc<Bar>>>,
    tray: RefCell<Option<Rc<Tray>>>,
    pub status: Status,
    pub input: Input,
    aside: Aside,
    pub tracker: Tracker,
    pub recent: Recent,
    pub alt_tab: AltTab,
    panel: RefCell<Option<Rc<Panel>>>,
    pub banners: Banners,
    pub gauge: Gauge,
    pub clips: Clips,
    pub playing: Playing,
    reached: Reach,
    /// Nobody appears before this time, besides what the options say.
    hush: Cell<i64>,
    /// How many things were told that the user has not looked at.
    unseen: Cell<u32>,
    /// The button for captures of a controller is down, and nothing has been done yet.
    sharing: Cell<bool>,
    /// The window that was in front the last time it was looked at, for the games.
    last_front: Cell<isize>,
    pub loader: ImageLoader,
    /// Dock window and the space it needs.
    reserved: Cell<(HWND, Room)>,
    /// Seconds without the dock, the search box, the keyboard layer and the spaces, and times each was started again.
    absent: [(Cell<u32>, Cell<u32>); 4],
    /// The windows were made while Windows did not let them be translucent.
    plain: Cell<bool>,
    /// The space on screen, and how many there are.
    spaces: Cell<(usize, usize)>,
    /// What RustWin Spaces says of stage mode.
    stage: Cell<usize>,
    /// How the windows of this desktop are put in tiling mode, or zero.
    tiles: Cell<usize>,
    /// What RustWin Capture is recording, and for how many seconds.
    recording: Cell<(Recording, u64)>,
    watch: Watch,
    /// The monitors where a window fills everything.
    filled: RefCell<Vec<RECT>>,
    /// Since when.
    fills: tasks::Filled,
    /// A newer version waits for this one to go.
    successor: Cell<bool>,
    /// It is asking whether to change to Explorer.
    offering: Cell<bool>,
    /// An application to open once Explorer is there.
    then: Cell<Option<&'static str>>,
    /// Seconds since Explorer was closed, while its panels may still turn up.
    settling: Cell<u32>,
    needs_device: Cell<bool>,
    /// State of the configuration files when they were last read.
    config_stamp: Cell<u64>,
    explorer_returns: RefCell<Vec<Instant>>,
    /// Whether the hotkey of the search for windows of administrator is registered.
    search_hotkey: Cell<bool>,
    /// How many times the keys of the user were asked for again.
    tries: Cell<u32>,
    /// What the keyboard layer asked for, until the key that follows arrives.
    asked: RefCell<Vec<Action>>,
    taskbar_created: u32,
    shell_hook: u32,
    run_dialog: Cell<bool>,
    quiet: Quiet,
}

thread_local! {
    static APP: OnceCell<Rc<App>> = const { OnceCell::new() };
}

/// It is there once this user has been told what RustWin is.
fn introduced() -> std::path::PathBuf {
    rustwin_core::log::data_dir().join("introduced")
}

pub fn app() -> Rc<App> {
    APP.with(|a| a.get().expect("app not started").clone())
}

fn try_app() -> Option<Rc<App>> {
    APP.with(|a| a.get().cloned())
}

pub fn is_desktop(hwnd: HWND) -> bool {
    try_app().is_some_and(|a| a.desktop.borrow().as_ref().is_some_and(|d| d.ground.hwnd == hwnd))
}

/// Some window went into another: it may be a wallpaper of another program.
pub fn wallpaper_event() {
    let desktop = try_app().and_then(|a| a.desktop.borrow().clone());
    if let Some(desktop) = desktop {
        desktop.ground.arrange_soon();
    }
}

pub fn active_window_event(hwnd: HWND) {
    if let Some(app) = try_app()
        && app.tracker.update(hwnd)
    {
        app.active_changed();
    }
}

/// Queues a command, so that menus and windows involved in it can unwind first.
pub fn request(command: Command) {
    let _ = unsafe {
        PostMessageW(Some(app().hwnd), ipc::command_message(), WPARAM(command as usize), LPARAM(0))
    };
}

/// `first`: there is no other desktop, as when the user signs in.
pub fn start(preview: Option<Monitor>, first: bool) -> std::result::Result<(), String> {
    register_class(ipc::DESKTOP_CLASS, WNDCLASS_STYLES(0), Some(wndproc));
    let hwnd = create_window(ipc::DESKTOP_CLASS, "RustWin", WS_EX_TOOLWINDOW, WS_POPUP, RECT::default(), None)
        .map_err(|e| e.to_string())?;
    let app = Rc::new(App {
        hwnd,
        mode: Cell::new(Mode::Explorer),
        preview,
        busy: Cell::new(false),
        scene: RefCell::default(),
        desktop: RefCell::default(),
        bars: RefCell::default(),
        tray: RefCell::default(),
        status: Status::new(hwnd, MSG_STATUS),
        input: Input::default(),
        aside: Aside::default(),
        tracker: Tracker::new(),
        recent: Recent::load(),
        alt_tab: AltTab::new(hwnd, MSG_APP_ICON, MSG_TAPPED),
        panel: RefCell::default(),
        banners: Banners::default(),
        gauge: Gauge::default(),
        clips: Clips::default(),
        playing: Playing::default(),
        reached: Reach::default(),
        hush: Cell::default(),
        unseen: Cell::default(),
        sharing: Cell::default(),
        last_front: Cell::default(),
        loader: ImageLoader::new(hwnd, MSG_ICON, 1),
        reserved: Cell::default(),
        absent: Default::default(),
        plain: Cell::new(false),
        spaces: Cell::new((0, 1)),
        stage: Cell::default(),
        tiles: Cell::default(),
        recording: Cell::default(),
        watch: Watch::default(),
        filled: RefCell::default(),
        fills: tasks::Filled::default(),
        successor: Cell::default(),
        offering: Cell::default(),
        then: Cell::default(),
        settling: Cell::default(),
        needs_device: Cell::new(false),
        config_stamp: Cell::new(config::stamp()),
        explorer_returns: RefCell::default(),
        search_hotkey: Cell::default(),
        tries: Cell::default(),
        asked: RefCell::default(),
        taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
        shell_hook: unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) },
        run_dialog: Cell::new(false),
        quiet: Quiet::default(),
    });
    APP.with(|a| a.set(app.clone()).ok());
    items::watch(items::desktop_dirs(), hwnd, MSG_FILES);
    let themes = rustwin_core::theme::folder();
    items::watch([Some(themes.as_path()), themes.parent()].into_iter().flatten().map(|p| p.to_string_lossy().into_owned()).collect(), hwnd, MSG_CONFIG_FILES);
    if app.preview.is_none() {
        integration::sync(&Config::load());
    }
    if app.preview.is_none() {
        app.user_hotkeys(false);
    }
    // With either shell. A development build has it in its preview too, unless another RustWin does.
    if app.preview.is_none() || cfg!(debug_assertions) {
        remote::start();
    }
    if app.preview.is_none() || cfg!(debug_assertions) {
        crate::news::start(hwnd, MSG_NEWS);
    }
    if app.preview.is_none() || cfg!(debug_assertions) {
        crate::notices::watch(hwnd, MSG_TOLD);
    }
    if rustwin_core::power::screen_light().is_some() {
        rustwin_core::power::follow_screen_light(app.light_told());
    }
    app.enter()?;
    app.clips.follow(app.scene().config.bar.clipboard, hwnd, MSG_CLIPS);
    if first {
        // Once the bar can take their icons.
        unsafe { SetTimer(Some(hwnd), TIMER_STARTUP, 1500, None) };
    }
    Ok(())
}

/// Whether the Windows key opens the applications when it is pressed on its own. With the shortcuts of macOS it is Option and
/// Cmd that do. The Cmd of an Apple keyboard is the Windows key, and Windows hears it before RustWin changes it: if RustWin
/// is late, or cannot hear the keys of the program in front, Windows takes it for the key on its own.
fn has_windows_key(shortcuts: &str, heard: bool, paused: bool) -> bool {
    shortcuts != "macos" || !heard || paused
}

impl App {
    pub fn preview(&self) -> bool {
        self.preview.is_some()
    }

    /// Whether RustWin is the shell now.
    pub fn is_shell(&self) -> bool {
        self.mode.get() == Mode::RustWin
    }

    pub fn scene(&self) -> Rc<Scene> {
        self.scene.borrow().clone().expect("no scene")
    }

    pub fn tray(&self) -> Option<Rc<Tray>> {
        self.tray.borrow().clone()
    }

    /// Takes the keys of the user, and lets go of those of before. While Explorer is the desktop, only the way back.
    fn user_hotkeys(&self, shell: bool) {
        let config = Config::load();
        let mut missing = false;
        for (i, (name, does)) in KEYS.iter().enumerate() {
            let ids = HOTKEY_USER + (i * ROOM) as i32..;
            ids.clone().take(ROOM).for_each(|id| drop(unsafe { UnregisterHotKey(Some(self.hwnd), id) }));
            if !shell && *does != Does::Toggle {
                continue;
            }
            let wanted = |chord: &Chord| match *name {
                "general_terminal" => config.terminal.hotkey,
                // The Print Screen key, unless the user prefers what Windows does with it.
                "capture_area" | "capture_later" => config.capture.print_screen || chord.key != VK_SNAPSHOT.0 || chord.mods & !shortcuts::CTRL != 0,
                name if name.starts_with("game_") => config.game.on,
                _ => true,
            };
            for (id, chord) in ids.zip(shortcuts::chords(name).into_iter().take(ROOM).filter(wanted)) {
                missing |= !shortcuts::register(Some(self.hwnd), id, chord, false);
            }
        }
        // Another program of RustWin may be about to let go of them.
        if missing && self.tries.replace(self.tries.get() + 1) < 3 {
            unsafe { SetTimer(Some(self.hwnd), TIMER_KEYS, 400, None) };
        }
    }

    fn user_key(&self, id: i32) {
        let Some((_, does)) = usize::try_from(id - HOTKEY_USER).ok().and_then(|i| KEYS.get(i / ROOM)) else { return };
        match *does {
            Does::Toggle => self.command(Command::Toggle),
            Does::Run => self.show_run_dialog(),
            Does::Files => drop(process::open_folder(FILES_HOME)),
            Does::Terminal => drop(process::open_terminal(None)),
            Does::Settings => drop(process::open_rustwin_settings("")),
            Does::Capture(order) => drop(process::ask_capture(order)),
            Does::Game(order) => drop(process::ask_game(order, unsafe { GetForegroundWindow() })),
            Does::Perform(action) => self.input.perform(action),
        }
    }

    // Switching.

    /// Shows RustWin and closes Explorer. On failure everything goes back to how it was.
    fn enter(&self) -> std::result::Result<(), String> {
        if self.mode.get() == Mode::RustWin || self.busy.replace(true) {
            return Ok(());
        }
        let result = self.take_over();
        self.busy.set(false);
        if let Err(e) = &result {
            log!("switch to RustWin failed: {e}");
            self.leave();
        }
        result
    }

    fn take_over(&self) -> std::result::Result<(), String> {
        let text = |e: windows::core::Error| e.to_string();
        // Its icons belong to the graphics device of the last time.
        self.alt_tab.forget_icons();
        self.build_scene(true).map_err(text)?;
        let scene = self.scene();
        // Shown before Explorer closes, so the screen never goes blank.
        let desktop = Desktop::new(&scene, self.preview()).map_err(text)?;
        self.desktop.replace(Some(desktop.clone()));
        if !self.preview() {
            switcher::hide(self.hwnd);
            takeover::start_guard()?;
            takeover::stop_explorer()?;
            takeover::close_panels();
            self.settling.set(0);
            let _ = unsafe { RegisterShellHookWindow(self.hwnd) };
            self.tries.set(0);
            self.user_hotkeys(true);
        }
        self.mode.set(Mode::RustWin);
        // Before any window that lets see what is behind.
        self.plain.set(!self.preview() && !glass::allow());
        self.claim_shell();
        self.build_bars().map_err(text)?;
        if !self.preview() {
            let tray = Tray::new(|balloon| {
                let app = app();
                app.repaint_bars();
                if let Some(key) = balloon {
                    app.balloon(key);
                }
            }).map_err(text)?;
            self.tray.replace(Some(tray.clone()));
            tray.announce();
        }
        // Only Explorer or another RustWin can have these keys. A development build tries them in its preview.
        if !self.preview() || cfg!(debug_assertions) {
            self.alt_tab.start();
        }
        self.tracker.start();
        self.active_changed();
        self.schedule_clock();
        unsafe { SetTimer(Some(self.hwnd), TIMER_HOUSEKEEPING, 1000, None) };
        // Before the windows are arranged, and only for who has never had RustWin: nobody else sees anything change.
        if !self.preview() && !introduced().exists() {
            config::set("stage.on", true.into());
        }
        self.start_dock();
        self.start_search();
        self.start_spaces();
        self.introduce();
        if !self.preview() {
            place::fit_all(&self.scene().monitors, |m| self.work_area(m));
            place::uncover_all(&self.scene().monitors, |m| self.work_area(m));
            // Now that Explorer is not there to have its keys.
            self.keyboard_changed();
            self.follow_controllers();
            self.follow_games();
        }
        log!("RustWin is the shell");
        Ok(())
    }

    /// Takes over everything Explorer sets up for itself when it runs as the shell.
    fn claim_shell(&self) {
        if !self.preview() {
            let desktop = self.desktop.borrow().as_ref().map(|d| d.ground.hwnd);
            if !desktop.is_some_and(takeover::set_shell_window) {
                log!("SetShellWindow failed");
            }
            if !desktop.is_some_and(|d| takeover::set_taskman_window(self.hwnd, d)) {
                log!("SetTaskmanWindow failed");
            }
            hide_minimized_windows();
            takeover::animate_windows(false);
        }
        self.apply_work_area();
    }

    /// Closes RustWin's windows and brings Explorer back.
    fn leave(&self) {
        if self.busy.replace(true) {
            return;
        }
        ipc::send(ipc::DOCK_CLASS, Command::Quit);
        ipc::send(ipc::SEARCH_CLASS, Command::Quit);
        // It brings back the windows of the other spaces before it goes.
        ipc::send(ipc::SPACES_CLASS, Command::Quit);
        // It may be resting. What is being recorded goes on.
        if self.recording.get().0 == Recording::None {
            ipc::send(ipc::CAPTURE_CLASS, Command::Quit);
        }
        // The one that waits for the space bar. Documents that are open stay.
        ipc::send(rustwin_core::preview::HOST_CLASS, Command::Quit);
        self.reserved.set(Default::default());
        self.stage.set(0);
        self.tiles.set(0);
        crate::gamepad::stop();
        self.alt_tab.stop();
        self.close_panel();
        self.banners.clear();
        self.gauge.clear();
        self.tracker.stop();
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_CLOCK);
            let _ = KillTimer(Some(self.hwnd), TIMER_HOUSEKEEPING);
            if !self.preview() {
                let _ = DeregisterShellHookWindow(self.hwnd);
                self.user_hotkeys(false);
                takeover::forget_taskman_window();
            }
        }
        // Taken out first: closing a window can deliver messages that look at these fields.
        let (tray, bars, desktop) = (self.tray.take(), self.bars.take(), self.desktop.take());
        if let Some(tray) = tray {
            tray.close();
        }
        bars.iter().for_each(|b| b.close());
        self.mode.set(Mode::Explorer);
        self.apply_work_area();
        if let Some(desktop) = desktop {
            desktop.close();
        }
        if !self.preview() && !self.successor.get() {
            takeover::animate_windows(true);
            if takeover::explorer_shell().is_none() {
                takeover::start_explorer();
            } else {
                switcher::show(self.hwnd);
            }
            unsafe { SetTimer(Some(self.hwnd), TIMER_EXPLORER, 10_000, None) };
        }
        self.busy.set(false);
        if !self.successor.get() {
            log!("Explorer is the shell");
        }
    }

    /// Leaves the desktop as it is for the newer version that asked for it. Going through Explorer would take
    /// seconds, and leave its panels behind.
    fn hand_over(&self) {
        log!("handing over to a newer version");
        self.successor.set(true);
        remote::stop();
        if self.mode.get() == Mode::RustWin {
            self.leave();
        }
        switcher::hide(self.hwnd);
        unsafe { PostQuitMessage(0) };
    }

    fn quit(&self) {
        if self.mode.get() == Mode::RustWin {
            self.leave();
        }
        switcher::hide(self.hwnd);
        remote::stop();
        // The guard ignores a clean exit, so make sure Explorer is really there.
        let deadline = Instant::now() + Duration::from_secs(15);
        while !self.preview() && takeover::explorer_shell().is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            crate::pump_pending();
        }
        unsafe { PostQuitMessage(0) };
    }

    fn command(&self, command: Command) {
        match (command, self.mode.get()) {
            (Command::UseRustWin | Command::Toggle, Mode::Explorer) => {
                let _ = self.enter();
            }
            (Command::UseExplorer | Command::Toggle, Mode::RustWin) if !self.preview() => self.leave(),
            (Command::NeedsExplorer, Mode::RustWin) => {
                self.offer_explorer(
                    tr("This app needs the Windows desktop", "Esta aplicación necesita el escritorio de Windows"),
                    &shortcuts::way_back(tr(
                        "It is one of the few that only start with Explorer. Ctrl+Alt+Shift+V brings RustWin back.",
                        "Es de las pocas que solo arrancan con Explorer. Ctrl+Alt+Mayús+V te devuelve a RustWin.",
                    )),
                    None,
                );
            }
            (Command::ShowNetwork, Mode::RustWin) => {
                let monitor = self.scene().monitors.first().copied();
                if let Some(monitor) = monitor {
                    self.toggle_panel(panel::Kind::Network, monitor, monitor.rect.right - (12.0 * monitor.scale) as i32);
                }
            }
            (Command::RestartKeyboard, _) => {
                remote::stop();
                remote::start();
            }
            (Command::NewVersion, _) => crate::news::look_now(),
            (Command::Quit, _) => self.quit(),
            (Command::HandOver, _) => self.hand_over(),
            _ => {}
        }
    }

    /// Someone announced a new taskbar: either our own tray host or Explorer.
    fn on_taskbar_created(&self) {
        if self.mode.get() == Mode::Explorer && !self.busy.get() && !self.preview() {
            switcher::show(self.hwnd);
            if self.then.get().is_some() {
                // Its taskbar comes before it can open anything.
                unsafe { SetTimer(Some(self.hwnd), TIMER_THEN, 3000, None) };
            }
        }
        self.defend_shell();
    }

    /// Removes an Explorer that became the shell next to RustWin. This should not happen, because Explorer
    /// respects the shell window, but two desktops at once would be unusable.
    fn defend_shell(&self) {
        let ours = self.mode.get() == Mode::RustWin && !self.busy.get() && !self.preview();
        if !ours || takeover::explorer_shell().is_none() {
            return;
        }
        let now = Instant::now();
        let returns = {
            let mut list = self.explorer_returns.borrow_mut();
            list.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
            list.push(now);
            list.len()
        };
        log!("explorer came back ({returns} in the last minute)");
        if returns > 3 {
            // Something insists on running it. Two shells at once is worse than giving in.
            return self.leave();
        }
        self.busy.set(true);
        let stopped = takeover::stop_explorer();
        self.settling.set(0);
        self.busy.set(false);
        if let Err(e) = stopped {
            log!("stop explorer: {e}");
        }
        self.claim_shell();
        if let Some(desktop) = self.desktop.borrow().as_ref() {
            desktop.invalidate();
        }
        // Programs moved their icons to the other taskbar.
        if let Some(tray) = self.tray() {
            tray.announce();
        }
    }

    // Scene.

    fn build_scene(&self, new_device: bool) -> Result<()> {
        let old = self.scene.borrow().clone();
        let gfx = match old {
            Some(old) if !new_device => old.gfx.clone(),
            _ => Rc::new(Gfx::new()?),
        };
        let monitors = self.preview.map_or_else(backdrop::monitors, |m| vec![m]);
        let config = Config::load();
        let wallpapers = backdrop::compose(&gfx, &monitors, &config.desktop)?;
        let theme = Theme::load(Surface::System);
        menu::follow(&theme);
        self.scene.replace(Some(Rc::new(Scene {
            theme,
            config,
            gfx,
            monitors,
            wallpapers,
        })));
        Ok(())
    }

    fn build_bars(&self) -> Result<()> {
        let scene = self.scene();
        let old = self.bars.take();
        old.iter().for_each(|b| b.close());
        let count = if scene.config.bar.all_monitors { scene.monitors.len() } else { 1 };
        let bars = (0..count).map(|i| Bar::new(&scene, i)).collect::<Result<Vec<_>>>()?;
        self.bars.replace(bars);
        Ok(())
    }

    /// Whether windows may be translucent changes with the settings of Windows, and while it saves energy.
    fn follow_glass(&self) {
        if self.preview() || self.mode.get() != Mode::RustWin || self.busy.get() || !glass::allow() || !self.plain.replace(false) {
            return;
        }
        if let Err(e) = self.build_bars() {
            log!("bars: {e}");
        }
        self.active_changed();
        // The housekeeping starts them again.
        for (i, class) in [ipc::DOCK_CLASS, ipc::SEARCH_CLASS].into_iter().enumerate() {
            ipc::send(class, Command::Quit);
            self.absent[i].1.set(0);
        }
    }

    /// Reacts to display, wallpaper, theme or GPU changes.
    fn rebuild(&self) {
        if self.mode.get() != Mode::RustWin || self.busy.get() {
            return;
        }
        self.follow_glass();
        let before = self.scene();
        let new_device = self.needs_device.replace(false);
        let desktop = self.desktop.borrow().clone();
        if new_device {
            self.alt_tab.forget_icons();
            self.close_panel();
            self.banners.clear();
            self.gauge.clear();
            if let Some(d) = &desktop {
                d.detach();
            }
            self.bars.borrow().iter().for_each(|b| b.detach());
            if let Some(tray) = self.tray() {
                tray.forget_bitmaps();
            }
        }
        let run = || -> Result<()> {
            self.build_scene(new_device)?;
            let scene = self.scene();
            if new_device || scene.monitors != before.monitors {
                self.apply_work_area();
                if let Some(d) = &desktop {
                    d.attach(&scene)?;
                }
                self.build_bars()?;
                self.active_changed();
            } else {
                if let Some(d) = &desktop {
                    d.reload();
                }
                self.restyle_bars(&scene)?;
            }
            Ok(())
        };
        if let Err(e) = run() {
            log!("rebuild: {e}");
            self.needs_device.set(true);
            self.rebuild_in(1000);
        }
    }

    fn restyle_bars(&self, scene: &Scene) -> Result<()> {
        if let Some(tray) = self.tray() {
            tray.forget_bitmaps();
        }
        self.bars.borrow().iter().try_for_each(|b| b.restyle(scene))
    }

    /// Applies a new theme or configuration at once; everything else stays as it is.
    fn reload_config(&self) {
        self.config_stamp.set(config::stamp());
        if self.scene.borrow().is_none() {
            return;
        }
        let old = self.scene();
        let (theme, config) = (Theme::load(Surface::System), Config::load());
        if theme == old.theme && config == old.config {
            return;
        }
        menu::follow(&theme);
        if theme != old.theme {
            self.gauge.clear();
        }
        if config != old.config && !self.preview() {
            integration::sync(&config);
        }
        let keys = config.shortcuts != old.config.shortcuts;
        if config.keyboard != old.config.keyboard || keys {
            remote::reload();
        }
        let picture = |c: &Config| (c.desktop.wallpaper.clone(), c.desktop.fit.clone());
        let wallpapers = if picture(&config) == picture(&old.config) {
            old.wallpapers.clone()
        } else {
            backdrop::compose(&old.gfx, &old.monitors, &config.desktop).unwrap_or_else(|e| {
                log!("wallpaper: {e}");
                old.wallpapers.clone()
            })
        };
        self.scene.replace(Some(Rc::new(Scene {
            gfx: old.gfx.clone(),
            monitors: old.monitors.clone(),
            wallpapers,
            theme,
            config,
        })));
        self.clips.follow(self.scene().config.bar.clipboard, self.hwnd, MSG_CLIPS);
        if self.mode.get() != Mode::RustWin || self.busy.get() {
            if keys && !self.preview() {
                self.user_hotkeys(false);
            }
            return;
        }
        let scene = self.scene();
        if keys {
            self.alt_tab.renew();
        }
        if scene.config.notifications.mute {
            self.banners.clear();
        }
        let asked = |c: &Config| (c.terminal.hotkey, c.capture.print_screen, c.game.on);
        if (keys || asked(&scene.config) != asked(&old.config)) && !self.preview() {
            self.tries.set(0);
            self.user_hotkeys(true);
        }
        let listens = |c: &Config| (c.system.xbox_button, c.game.on, c.game.controller, c.game.share);
        if listens(&scene.config) != listens(&old.config) && !self.preview() {
            self.follow_controllers();
        }
        self.follow_games();
        let run = || -> Result<()> {
            if scene.theme.bar.height != old.theme.bar.height {
                self.apply_work_area();
            }
            if scene.config.bar.all_monitors != old.config.bar.all_monitors {
                self.build_bars()?;
            } else {
                self.restyle_bars(&scene)?;
            }
            let desktop = self.desktop.borrow().clone();
            match desktop {
                Some(desktop) => desktop.restyle(&scene),
                None => Ok(()),
            }
        };
        if let Err(e) = run() {
            log!("apply configuration: {e}");
            self.device_lost();
        }
        self.schedule_clock();
        // Its options may have changed too.
        self.stage_changed(self.stage.get());
    }

    fn rebuild_in(&self, ms: u32) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_REBUILD, ms, None) };
    }

    pub fn device_lost(&self) {
        self.needs_device.set(true);
        self.rebuild_in(200);
    }

    pub fn repaint_bars(&self) {
        self.bars.borrow().iter().for_each(|b| b.invalidate());
    }

    /// Paints the bars that are waiting to. What moves all the time, such as the panel of the clock, asks to be painted
    /// again right after, and Windows would never get to them.
    pub fn catch_up(&self) {
        self.bars.borrow().clone().iter().for_each(|b| b.catch_up());
        self.gauge.catch_up();
    }

    fn active_changed(&self) {
        let active = self.tracker.get();
        if !self.preview() && !active.hwnd.is_invalid() {
            self.recent.touch(active.hwnd, &active.app);
            self.quiet.saw(active.hwnd);
            if self.last_front.replace(active.hwnd.0 as isize) != active.hwnd.0 as isize {
                unsafe { SetTimer(Some(self.hwnd), TIMER_PLAYED, PLAYED, None) };
            }
        }
        if !active.hwnd.is_invalid() {
            self.alt_tab.touch(active.hwnd, &self.scene());
        }
        self.input.refresh();
        self.alt_tab.follow_layout(self.input.layout());
        self.reach_search(active.hwnd);
        if self.is_shell() && !active.hwnd.is_invalid() {
            place::uncover(active.hwnd, &self.scene().monitors, |m| self.work_area(m));
        }
        self.filled.replace(self.look_filled());
        if self.is_filled() && self.scene().config.notifications.quiet {
            self.banners.clear();
        }
        for bar in self.bars.borrow().iter() {
            bar.yield_to_fullscreen(&self.filled.borrow());
            bar.invalidate();
        }
    }

    /// The monitors where a window fills everything.
    fn look_filled(&self) -> Vec<RECT> {
        let mut soon = None;
        let yes = |m: &RECT| match self.fills.look(m) {
            tasks::Fill::Yes => true,
            tasks::Fill::No => false,
            tasks::Fill::Soon(left) => {
                soon = Some(left);
                false
            }
        };
        let filled = self.scene().monitors.iter().map(|m| m.rect).filter(yes).collect();
        if let Some(left) = soon {
            // Nobody tells that it is still there.
            unsafe { SetTimer(Some(self.hwnd), TIMER_FILLED, left.as_millis() as u32 + 20, None) };
        }
        filled
    }

    fn is_filled(&self) -> bool {
        !self.filled.borrow().is_empty()
    }

    /// Windows does not always tell when a game comes forward, and nobody tells when it fills a monitor that is not the
    /// one in use.
    fn check_active(&self) {
        let front = unsafe { GetForegroundWindow() };
        let other = !front.is_invalid() && self.tracker.update(front);
        if other || *self.filled.borrow() != self.look_filled() {
            self.active_changed();
        }
    }

    /// The keyboard layer is ready, or changed.
    fn keyboard_changed(&self) {
        for held in 0..16 {
            let id = HOTKEY_ASKED + held;
            let _ = unsafe { UnregisterHotKey(Some(self.hwnd), id) };
            // Explorer has some of them. Without the key the action takes a moment longer.
            if remote::is_on() {
                let _ = unsafe { RegisterHotKey(Some(self.hwnd), id, HOT_KEY_MODIFIERS(held as u32) | MOD_NOREPEAT, ipc::KEYBOARD_KEY as u32) };
            }
        }
        self.reach_search(self.tracker.get().hwnd);
    }

    /// Windows only lets a program open something in front of the others when it has just received a key. The layer
    /// sends one after each action.
    fn ask(&self, action: Action) {
        self.asked.borrow_mut().push(action);
        unsafe { SetTimer(Some(self.hwnd), TIMER_ASKED, 150, None) };
    }

    fn perform_asked(&self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_ASKED) };
        for action in self.asked.take() {
            self.input.perform(action);
        }
    }

    /// In front of a window of administrator the keyboard layer hears nothing, unless it is installed for every
    /// program, but Windows still delivers hotkeys. On a Windows keyboard with the shortcuts of macOS, Cmd+Space is
    /// Alt+Space.
    fn reach_search(&self, front: HWND) {
        let needed = !self.preview()
            && !front.is_invalid()
            && remote::is_on()
            && !remote::is_everywhere()
            && Config::load().keyboard.shortcuts != "windows"
            && rustwin_core::win::is_out_of_reach(front);
        if self.search_hotkey.replace(needed) == needed {
            return;
        }
        if needed {
            shortcuts::register(Some(self.hwnd), HOTKEY_SEARCH, Chord::new(shortcuts::ALT, VK_SPACE), false);
            unsafe { SetTimer(Some(self.hwnd), TIMER_OFFER, 1500, None) };
        } else {
            let _ = unsafe { UnregisterHotKey(Some(self.hwnd), HOTKEY_SEARCH) };
        }
    }

    /// Says once that the shortcuts can work in windows of administrator too, when one is in front.
    fn offer_everywhere(&self) {
        let told = log::data_dir().join("told-about-administrator-keys");
        if !self.search_hotkey.get() || told.exists() || !everywhere::can_ask() || everywhere::is_installed() {
            return;
        }
        let _ = std::fs::write(told, "");
        let scene = self.scene();
        let Some(monitor) = scene.monitors.first() else { return };
        let question = dialog::Question {
            glyph: '\u{E765}',
            title: tr("Your shortcuts do not reach this program", "Tus atajos no llegan a este programa"),
            text: tr(
                "It runs as administrator. Windows can let RustWin in: it asks once, and they work everywhere.",
                "Se ejecuta como administrador. Windows puede dar paso a RustWin: pregunta una vez y funcionarán en todos.",
            ),
            accept: tr("Allow", "Permitir"),
            danger: false,
        };
        if dialog::ask(&question, &scene.gfx, &scene.theme, monitor) {
            everywhere::ask(true, || {});
        }
    }

    // Work area.

    /// The part of a monitor left for windows.
    pub fn work_area(&self, monitor: &Monitor) -> RECT {
        let mut area = monitor.rect;
        // While taking over, the desktop is laid out before the mode changes.
        if self.mode.get() == Mode::RustWin || self.busy.get() {
            area.top += self.scene.borrow().as_ref().map_or(0, |s| bar::height_px(&s.theme, monitor.scale));
            area.bottom -= self.reserved.get().1.on(monitor.scale, monitor.primary);
            if self.stage.get() & (ipc::STAGE_SIDE | ipc::STAGE_WHOLE) == ipc::STAGE_SIDE {
                area.left += Self::side_of(monitor);
            }
        }
        area
    }

    /// The part of a monitor left for the icons of the desktop, which never go under the sets of stage mode.
    pub fn icon_area(&self, monitor: &Monitor) -> RECT {
        let mut area = self.work_area(monitor);
        if self.stage.get() & ipc::STAGE_SIDE != 0 {
            area.left = monitor.rect.left + Self::side_of(monitor);
        }
        area
    }

    /// What the sets that wait in stage mode take of a monitor.
    fn side_of(monitor: &Monitor) -> i32 {
        (ipc::stage_column((monitor.rect.right - monitor.rect.left) as f32 / monitor.scale) * monitor.scale).round() as i32
    }

    fn apply_work_area(&self) {
        if self.preview() {
            return;
        }
        let monitors = match &*self.scene.borrow() {
            Some(scene) => scene.monitors.clone(),
            None => return,
        };
        for monitor in &monitors {
            let mut area = if self.mode.get() == Mode::RustWin { self.work_area(monitor) } else { monitor.rect };
            let result =
                unsafe { SystemParametersInfoW(SPI_SETWORKAREA, 0, Some((&raw mut area).cast()), SPIF_SENDCHANGE) };
            if let Err(e) = result {
                log!("work area: {e}");
            }
        }
        if self.mode.get() == Mode::RustWin {
            place::fit_all(&monitors, |m| self.work_area(m));
        }
    }

    fn reserve(&self, dock: HWND, room: Room) {
        if self.mode.get() != Mode::RustWin || self.reserved.get() == (dock, room) {
            return;
        }
        self.reserved.set((dock, room));
        self.apply_work_area();
        if let Some(desktop) = self.desktop.borrow().clone() {
            desktop.update_grid(&self.scene());
            desktop.arrange();
        }
    }

    pub fn is_stage_on(&self) -> bool {
        self.stage.get() & ipc::STAGE_ON != 0
    }

    /// How the windows of this desktop are put in tiling mode: one of `ipc::TILES_*`, or zero when it is off.
    pub fn tiles(&self) -> usize {
        self.tiles.get()
    }

    /// Stage mode is not as it was: windows have another room, and the icons go or come back.
    fn stage_changed(&self, state: usize) {
        let before = self.stage.replace(state);
        if (before ^ state) & (ipc::STAGE_SIDE | ipc::STAGE_WHOLE) != 0 {
            self.apply_work_area();
        }
        if let Some(desktop) = self.desktop.borrow().clone() {
            if (before ^ state) & ipc::STAGE_SIDE != 0 {
                desktop.update_grid(&self.scene());
                desktop.arrange();
            }
            let hides = self.is_stage_on() && state & ipc::STAGE_DESKTOP == 0 && !self.scene().config.stage.icons;
            desktop.veil(hides);
        }
        self.repaint_bars();
    }

    fn start_dock(&self) {
        if !self.preview()
            && let Some(dock) = process::component("rustwin-dock.exe")
            && let Err(e) = process::spawn(&dock, "--attached")
        {
            log!("start dock: {e}");
        }
    }

    /// What there is and how to use it, the first time that this user has RustWin as the desktop.
    fn introduce(&self) {
        let seen = introduced();
        if self.preview() || seen.exists() {
            return;
        }
        // Written down before, so that nothing that goes wrong with it can make it come back every time.
        if let Err(e) = std::fs::write(&seen, rustwin_core::releases::version()) {
            return log!("introduction: {e}");
        }
        if let Some(settings) = process::component(process::SETTINGS)
            && let Err(e) = process::spawn(&settings, process::INTRODUCTION)
        {
            log!("introduction: {e}");
        }
    }

    fn start_spaces(&self) {
        if !self.preview()
            && let Some(spaces) = process::component(process::SPACES)
            && let Err(e) = process::spawn(&spaces, "--attached")
        {
            log!("start spaces: {e}");
        }
    }

    pub fn recording(&self) -> (Recording, u64) {
        self.recording.get()
    }

    /// The space on screen, and how many there are.
    pub fn spaces(&self) -> (usize, usize) {
        self.spaces.get()
    }

    fn start_search(&self) {
        if !self.preview()
            && let Some(search) = process::component(process::SEARCH)
            && let Err(e) = process::spawn(&search, "--attached")
        {
            log!("start search: {e}");
        }
    }

    fn housekeeping(&self) {
        self.defend_shell();
        self.check_active();
        self.watch.look();
        // Nobody tells when Windows stops saving energy, or when the graphics card is ready.
        if self.plain.get() {
            self.follow_glass();
        }
        // Nobody tells when a wallpaper of another program leaves.
        let desktop = self.desktop.borrow().clone();
        if let Some(desktop) = desktop {
            desktop.ground.arrange();
        }
        // Windows does not always let it be the desktop while an Explorer is leaving.
        let desktop = self.desktop.borrow().clone().filter(|_| !self.preview() && unsafe { GetShellWindow() }.is_invalid());
        if desktop.is_some_and(|d| takeover::set_shell_window(d.ground.hwnd)) {
            log!("the desktop of Windows again");
            self.claim_shell();
        }
        // They start on their own time, some after Explorer is already gone.
        if !self.preview() && self.settling.get() < 60 {
            self.settling.set(self.settling.get() + 1);
            if self.settling.get() == 1 {
                self.watch.begin();
            }
            // What failed the last time, if nobody has answered about it or it could not be sent.
            if self.settling.get() == 25 && reports::is_pending() {
                reports::offer();
            }
            if self.settling.get() < 15 || self.settling.get().is_multiple_of(5) {
                takeover::close_panels();
                // An Explorer that is leaving puts it back as Windows has it.
                hide_minimized_windows();
            }
        }
        for (i, class) in [ipc::DOCK_CLASS, ipc::SEARCH_CLASS, ipc::KEYS_CLASS, ipc::SPACES_CLASS].into_iter().enumerate() {
            let (missing, restarts) = &self.absent[i];
            // It takes a moment to start, and an older one a moment to leave.
            let gone = !self.preview() && ipc::find(class).is_none();
            missing.set(if gone { missing.get() + 1 } else { 0 });
            if missing.get() >= 4 && restarts.get() < 5 {
                missing.set(0);
                restarts.set(restarts.get() + 1);
                match i {
                    0 => self.start_dock(),
                    1 => self.start_search(),
                    2 => remote::start(),
                    _ => self.start_spaces(),
                }
            }
        }
        if let Some(tray) = self.tray() {
            tray.remove_dead();
            self.quiet.look(&tray);
        }
        if self.recording.get().0 != Recording::None && ipc::find(ipc::CAPTURE_CLASS).is_none() && ipc::find(ipc::GAME_CLASS).is_none() {
            log!("the capture closed unexpectedly");
            self.recording.set((Recording::None, 0));
            crate::news::set_busy(false);
            self.repaint_bars();
        }
        let (dock, room) = self.reserved.get();
        if room.tall > 0.0 && !unsafe { IsWindow(Some(dock)) }.as_bool() {
            log!("the dock closed unexpectedly");
            self.reserve(HWND::default(), Room::default());
        }
    }

    /// A few applications of the Store cannot run without Explorer. Better said than left without an answer.
    /// `then` is opened once Explorer is there.
    fn offer_explorer(&self, title: &str, text: &str, then: Option<&'static str>) {
        let scene = self.scene();
        let Some(monitor) = scene.monitors.first() else { return };
        // Whoever asks again while it is asking is already being answered.
        if self.offering.replace(true) {
            return;
        }
        let question = dialog::Question { glyph: '\u{E719}', title, text, accept: tr("Switch to Windows", "Cambiar a Windows"), danger: false };
        let yes = dialog::ask(&question, &scene.gfx, &scene.theme, monitor);
        self.offering.set(false);
        if yes && !self.preview() {
            self.then.set(then);
            self.leave();
        }
    }

    // Timers and system events.

    /// Wakes up right after the next minute, or second, starts.
    fn schedule_clock(&self) {
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let seconds = self.scene.borrow().as_ref().is_some_and(|s| s.config.bar.seconds);
        let left = if seconds {
            1000 - t.wMilliseconds as u32
        } else {
            60_000 - (t.wSecond as u32 * 1000 + t.wMilliseconds as u32).min(59_990)
        };
        unsafe { SetTimer(Some(self.hwnd), TIMER_CLOCK, left + 20, None) };
    }

    fn on_timer(&self, id: usize) {
        match id {
            TIMER_CLOCK => {
                let second = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() }.wSecond;
                if second == 0 {
                    self.status.refresh_battery();
                    self.status.refresh_network();
                    self.status.refresh_bluetooth();
                }
                self.repaint_bars();
                self.schedule_clock();
            }
            TIMER_REACH => {
                if !self.reached.go_on() {
                    let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_REACH) };
                }
            }
            TIMER_SHARE => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_SHARE) };
                if self.sharing.take() {
                    log!("the button for captures, held");
                    process::ask_game(GameOrder::Record, unsafe { GetForegroundWindow() });
                }
            }
            TIMER_PLAYED => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_PLAYED) };
                // It reads and writes files, and the disk may be busy with the game.
                let front = unsafe { GetForegroundWindow() }.0 as isize;
                std::thread::spawn(move || rustwin_core::played::note(HWND(front as *mut _)));
            }
            TIMER_FILLED => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_FILLED) };
                self.check_active();
            }
            TIMER_REBUILD => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_REBUILD) };
                self.rebuild();
            }
            TIMER_THEN => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_THEN) };
                if let Some(app) = self.then.take() {
                    process::open(None, &format!(r"shell:AppsFolder\{app}"), "");
                }
            }
            TIMER_EXPLORER => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_EXPLORER) };
                if self.mode.get() == Mode::Explorer && takeover::explorer_shell().is_none() {
                    log!("explorer did not start, trying again");
                    // Some versions of Windows look at who is registered.
                    integration::step_back();
                    takeover::start_explorer();
                    unsafe { SetTimer(Some(self.hwnd), TIMER_EXPLORER, 10_000, None) };
                }
            }
            TIMER_HOUSEKEEPING => {
                self.look_at_input();
                self.housekeeping();
            }
            TIMER_STARTUP => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_STARTUP) };
                crate::startup::run();
            }
            TIMER_KEYS => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_KEYS) };
                self.user_hotkeys(self.mode.get() == Mode::RustWin);
            }
            TIMER_ASKED => self.perform_asked(),
            TIMER_OFFER => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_OFFER) };
                self.offer_everywhere();
            }
            TIMER_WINDOW_KEY => self.alt_tab.watch_window_key(&self.scene()),
            TIMER_INPUT => {
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_INPUT) };
                self.look_at_input();
            }
            _ => {}
        }
    }

    fn on_shell_hook(&self, code: u32, l: LPARAM) {
        match code {
            HSHELL_TASKMAN => self.on_windows_key(),
            HSHELL_LANGUAGE => self.look_at_input_soon(),
            HSHELL_APPCOMMAND => {
                // Explorer normally handles the volume keys.
                let command = APPCOMMAND_ID(((l.0 >> 16) as u32) & 0xFFF);
                match command {
                    APPCOMMAND_VOLUME_UP => self.change_volume(0.02),
                    APPCOMMAND_VOLUME_DOWN => self.change_volume(-0.02),
                    APPCOMMAND_VOLUME_MUTE => self.toggle_mute(),
                    // And those of what is playing.
                    APPCOMMAND_MEDIA_PLAY_PAUSE => self.playing.key(Order::Toggle),
                    APPCOMMAND_MEDIA_PLAY => self.playing.key(Order::Play),
                    APPCOMMAND_MEDIA_PAUSE => self.playing.key(Order::Pause),
                    APPCOMMAND_MEDIA_STOP => self.playing.key(Order::Stop),
                    APPCOMMAND_MEDIA_NEXTTRACK => self.playing.key(Order::Next),
                    APPCOMMAND_MEDIA_PREVIOUSTRACK => self.playing.key(Order::Previous),
                    // The key with a calculator on it.
                    APPCOMMAND_LAUNCH_APP2 => drop(process::open_component(process::CALCULATOR)),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    // How loud, and how bright.

    pub fn change_volume(&self, delta: f32) {
        self.status.change_volume(delta);
        self.show_volume();
    }

    pub fn toggle_mute(&self) {
        self.status.toggle_mute();
        self.show_volume();
    }

    fn show_volume(&self) {
        if let Some(volume) = self.status.volume() {
            self.show_level(Reading { kind: gauge::Kind::Volume, name: self.status.device(), at: volume.level, muted: volume.muted });
        }
    }

    fn show_level(&self, reading: Reading) {
        // The panel that is open may have it in it.
        let there = match reading.kind {
            gauge::Kind::Volume => panel::Kind::Audio,
            gauge::Kind::Light => panel::Kind::Battery,
        };
        if self.mode.get() != Mode::RustWin || self.panel.borrow().as_ref().is_some_and(|p| p.is_open() && p.kind == there) {
            return;
        }
        let scene = self.scene();
        // Where the user is looking.
        let p = cursor();
        let inside = |m: &&Monitor| p.x >= m.rect.left && p.x < m.rect.right && p.y >= m.rect.top && p.y < m.rect.bottom;
        let monitor = scene.monitors.iter().find(inside).or(scene.monitors.iter().find(|m| m.primary)).or(scene.monitors.first());
        if let Some(monitor) = monitor {
            self.gauge.show(reading, &scene, *monitor);
        }
    }

    /// The user drags it where it is shown.
    pub fn set_level(&self, kind: gauge::Kind, at: f32) {
        match kind {
            gauge::Kind::Volume => self.status.set_volume(at),
            gauge::Kind::Light => self.input.light(Light::To(at)),
        }
    }

    /// For the thread that changes how bright the screens are.
    pub fn light_told(&self) -> impl Fn(f32) + Send + 'static + use<> {
        let hwnd = self.hwnd.0 as isize;
        move |at| {
            let _ = unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), MSG_LIGHT, WPARAM((at * BRIGHTEST).round() as usize), LPARAM(0)) };
        }
    }

    /// Hears the buttons of a controller that are for RustWin.
    fn follow_controllers(&self) {
        let config = &self.scene().config;
        if config.system.xbox_button || config.game.on && (config.game.controller || config.game.share) {
            crate::gamepad::start(self.hwnd, MSG_XBOX);
        } else {
            crate::gamepad::stop();
        }
    }

    /// The game bar is there from the beginning when it has something to do over a game.
    fn follow_games(&self) {
        let scene = self.scene();
        let game = &scene.config.game;
        if !self.preview() && game.on && (game.replay || game.meter) && ipc::find(ipc::GAME_CLASS).is_none() {
            process::ask_game(GameOrder::Follow, HWND::default());
        }
    }

    fn on_xbox_button(&self) {
        if crate::gamepad::is_taken() {
            return;
        }
        let (scene, front) = (self.scene(), unsafe { GetForegroundWindow() });
        let game = &scene.config.game;
        log!("the Xbox button");
        // With the bar open, it is to close it.
        if game.on && game.controller {
            process::ask_game(GameOrder::Pad, front);
        } else if !self.is_filled() && scene.config.system.xbox_button {
            self.offer_explorer(
                tr("Xbox needs the Windows desktop", "Xbox necesita el escritorio de Windows"),
                &shortcuts::way_back(tr(
                    "Neither its app nor the Game Bar work without Explorer. RustWin can change to it and open Xbox there. Ctrl+Alt+Shift+V brings RustWin back.",
                    "Ni su aplicación ni la barra de juegos funcionan sin Explorer. RustWin puede cambiar a él y abrir Xbox allí. Ctrl+Alt+Mayús+V te devuelve a RustWin.",
                )),
                Some(crate::gamepad::XBOX),
            );
        }
    }

    /// The button for captures: a picture when it is let go, or a video when it is held.
    fn on_share_button(&self, down: bool) {
        let game = self.scene().config.game.clone();
        if !game.on || !game.share {
            return;
        }
        if down {
            self.sharing.set(true);
            unsafe { SetTimer(Some(self.hwnd), TIMER_SHARE, HELD, None) };
        } else if self.sharing.take() {
            let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_SHARE) };
            log!("the button for captures");
            process::ask_game(GameOrder::Picture, unsafe { GetForegroundWindow() });
        }
    }

    pub fn on_windows_key(&self) {
        // Read now: the one of the scene waits until the theme is ready.
        let shortcuts = Config::load().keyboard.shortcuts;
        if !has_windows_key(&shortcuts, remote::is_on(), remote::is_paused()) {
            return log!("the Windows key on its own does nothing with the shortcuts of macOS");
        }
        match self.scene().config.system.windows_key.as_str() {
            "off" => {}
            // Without the launcher, the key still does something.
            "launcher" if process::open_search(ipc::SearchMode::Apps) => {}
            _ => self.open_system_menu(),
        }
    }

    /// Programs take a moment to change the language.
    pub fn look_at_input_soon(&self) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_INPUT, 80, None) };
    }

    fn look_at_input(&self) {
        if self.input.refresh() {
            self.alt_tab.follow_layout(self.input.layout());
            self.repaint_bars();
        }
    }

    /// Opens a panel with its right edge at `right`, or closes it if it is the one open.
    pub fn toggle_panel(&self, kind: panel::Kind, monitor: Monitor, right: i32) {
        // Taken out first: closing it sends messages that come back here.
        let open = self.panel.take().filter(|p| p.is_open());
        if let Some(open) = open {
            open.close();
            if open.kind == kind {
                return;
            }
        }
        let scene = self.scene();
        let content: Box<dyn panel::Content> = match kind {
            panel::Kind::Audio => Box::new(Audio::new(scene.gfx.clone())),
            panel::Kind::Network => Box::new(Net::new()),
            panel::Kind::Bluetooth => Box::new(crate::bluetooth::Devices::new()),
            panel::Kind::Clipboard => Box::new(Clippings::new(scene.gfx.clone())),
            panel::Kind::Battery => Box::new(crate::battery::Charge::new()),
            panel::Kind::Clock => {
                self.unseen.set(0);
                self.banners.clear();
                self.repaint_bars();
                Box::new(Calendar::new())
            }
        };
        match Panel::open(kind, content, &scene, monitor, right) {
            Ok(panel) => drop(self.panel.replace(Some(panel))),
            Err(e) => log!("panel: {e}"),
        }
    }

    // What programs tell.

    /// The user wants to go to a program. `open` is for when it has no window.
    pub fn reach(&self, who: Wanted, open: impl FnOnce()) {
        self.reach_soon(self.reached.go(who, open));
    }

    /// The same once it has been told, in case it does nothing.
    pub fn reach_told(&self, who: Wanted, tell: impl FnOnce()) {
        self.reach_soon(self.reached.tell(who, tell));
    }

    fn reach_soon(&self, goes_on: bool) {
        if goes_on {
            unsafe { SetTimer(Some(self.hwnd), TIMER_REACH, REACHES, None) };
        }
    }

    fn balloon(&self, key: u64) {
        let Some(tray) = self.tray() else { return };
        let fresh = tray.balloons.borrow().iter().find(|b| b.key == key).map(|b| (Told::from(b), b.picture.clone()));
        if let Some((told, picture)) = fresh {
            self.told(told, picture);
        }
    }

    /// What a panel shows has changed. Returns whether it is open.
    fn hurry_panel(&self, kind: panel::Kind) -> bool {
        let panel = self.panel.borrow().clone().filter(|p| p.is_open() && p.kind == kind);
        panel.is_some_and(|p| {
            p.hurry();
            true
        })
    }

    fn told(&self, told: Told, picture: Option<Pixels>) {
        if self.hurry_panel(panel::Kind::Clock) {
            return;
        }
        // Explorer shows its own.
        if self.mode.get() != Mode::RustWin {
            return;
        }
        let scene = self.scene();
        // Without a place to look at them, the sign would never go.
        if scene.config.calendar.notifications {
            self.unseen.set(self.unseen.get() + 1);
            self.repaint_bars();
        }
        let options = &scene.config.notifications;
        let busy = options.quiet && (self.is_filled() || self.recording.get().0 != Recording::None);
        if !options.banners || self.is_muted() || busy || options.is_silent(&told.app) {
            return;
        }
        let monitor = scene.monitors.iter().find(|m| m.primary).or(scene.monitors.first());
        if let Some(monitor) = monitor {
            self.banners.show(told, picture.as_ref(), &scene, *monitor);
        }
    }

    /// Whether something was told that the user has not looked at.
    pub fn has_unseen(&self) -> bool {
        self.unseen.get() > 0
    }

    /// The user has gone to one of them.
    pub fn saw_one(&self) {
        self.unseen.set(self.unseen.get().saturating_sub(1));
        self.repaint_bars();
    }

    /// Whether what programs tell only goes to the panel of the clock.
    pub fn is_muted(&self) -> bool {
        self.scene().config.notifications.mute || rustwin_core::notices::now() < self.hush.get()
    }

    pub fn mute(&self, on: bool) {
        self.hush.set(0);
        if on {
            self.banners.clear();
        }
        if self.scene().config.notifications.mute != on {
            config::set("notifications.mute", on.into());
        }
        self.repaint_bars();
    }

    pub fn mute_for(&self, minutes: i64) {
        self.hush.set(rustwin_core::notices::now() + minutes * rustwin_core::notices::MINUTE);
        self.banners.clear();
        self.repaint_bars();
    }

    /// Puts all windows aside, or brings them back.
    pub fn show_desktop(&self) {
        // In tiling mode nobody is minimized: an empty desktop comes.
        if (self.is_stage_on() || self.tiles() != 0) && process::ask_spaces(ipc::SpacesOrder::Aside) {
            return;
        }
        self.aside.toggle(self.spaces().0);
    }

    fn close_panel(&self) {
        let open = self.panel.take();
        if let Some(open) = open {
            open.close();
        }
    }

    fn open_system_menu(&self) {
        let bar = self.bars.borrow().first().cloned();
        if let Some(bar) = bar {
            bar.open_system_menu();
        }
    }

    fn show_run_dialog(&self) {
        if !self.run_dialog.replace(true) {
            switcher::run_dialog(self.hwnd);
            self.run_dialog.set(false);
        }
    }
}

/// Without a taskbar, Windows would leave minimized windows as stubs on the desktop.
fn hide_minimized_windows() {
    let mut metrics = MINIMIZEDMETRICS { cbSize: size_of::<MINIMIZEDMETRICS>() as u32, ..Default::default() };
    let data = Some((&raw mut metrics).cast());
    let none = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
    unsafe {
        if SystemParametersInfoW(SPI_GETMINIMIZEDMETRICS, metrics.cbSize, data, none).is_ok() {
            metrics.iArrange.0 |= ARW_HIDE;
            let _ = SystemParametersInfoW(SPI_SETMINIMIZEDMETRICS, metrics.cbSize, data, none);
        }
    }
    // Those that are already there do not go on their own.
    for hwnd in rustwin_core::tasks::app_windows().into_iter().filter(|h| rustwin_core::tasks::is_minimized(*h) && rustwin_core::tasks::is_on_screen(*h)) {
        const NOWHERE: i32 = -32000;
        let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        let _ = unsafe { SetWindowPos(hwnd, None, NOWHERE, NOWHERE, 0, 0, flags) };
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if rustwin_core::win::is_for_an_installer(msg, l) {
        return LRESULT(0);
    }
    let default = || unsafe { DefWindowProcW(hwnd, msg, w, l) };
    let Some(app) = try_app() else { return default() };
    match msg {
        MSG_STATUS => {
            if w.0 == status::AUDIO_DEVICE_CHANGED {
                app.status.reopen_audio();
            }
            app.repaint_bars();
        }
        MSG_ICON => {
            let icon = unsafe { ImageLoader::receive(l) };
            let desktop = app.desktop.borrow().clone();
            if let Some(desktop) = desktop {
                desktop.set_icon(icon);
            }
        }
        MSG_FILES => {
            if let Some(desktop) = &*app.desktop.borrow() {
                desktop.reload_soon();
            }
        }
        MSG_SWITCHER => switcher::on_event(hwnd, l.0 as u32 & 0xFFFF),
        WM_TIMER => app.on_timer(w.0),
        MSG_NEWS => app.repaint_bars(),
        MSG_CLIPS => drop(app.hurry_panel(panel::Kind::Clipboard)),
        MSG_XBOX => match Button::from_wparam(w) {
            Some(Button::Xbox) => app.on_xbox_button(),
            Some(button) => app.on_share_button(button == Button::Share),
            None => {}
        },
        MSG_LIGHT => app.show_level(Reading {
            kind: gauge::Kind::Light,
            name: tr("Brightness", "Brillo").into(),
            at: w.0 as f32 / BRIGHTEST,
            muted: false,
        }),
        MSG_TOLD => {
            let (told, picture) = unsafe { notices::receive(l) };
            app.told(told, picture);
        }
        MSG_TAPPED => app.alt_tab.on_tap(w.0 as u32, l.0 != 0, &app.scene()),
        MSG_APP_ICON => unsafe { app.alt_tab.set_icon(l, &app.scene().gfx) },
        WM_HOTKEY if app.mode.get() == Mode::RustWin && app.alt_tab.on_hotkey(w.0 as i32, &app.scene()) => {}
        WM_HOTKEY => match w.0 as i32 {
            HOTKEY_SEARCH => {
                process::open_search(ipc::SearchMode::Everything);
            }
            id if (HOTKEY_ASKED..HOTKEY_ASKED + 16).contains(&id) => app.perform_asked(),
            id => app.user_key(id),
        },
        WM_COPYDATA => {
            let data = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
            if data.dwData != ipc::ASLEEP {
                return default();
            }
            let count = data.cbData as usize / size_of::<u32>();
            let asleep = if count == 0 { Vec::new() } else { unsafe { std::slice::from_raw_parts(data.lpData as *const u32, count) }.to_vec() };
            if let Some(tray) = app.tray() {
                app.quiet.hear(asleep, &tray);
            }
            return LRESULT(1);
        }
        WM_SETTINGCHANGE => {
            // Some program was asked to use a picture as the wallpaper, the way Windows knows.
            if w.0 as u32 == SPI_SETDESKWALLPAPER.0 && app.mode.get() == Mode::RustWin && !app.preview() {
                config::set("desktop.wallpaper", rustwin_core::wallpapers::WINDOWS.into());
            }
            // The user has changed them in Windows, where they stay for Explorer.
            if w.0 as u32 == SPI_SETANIMATION.0 && app.mode.get() == Mode::RustWin && !app.preview() {
                takeover::animate_windows(false);
            }
            // Our own work area changes come back as this message.
            if w.0 as u32 != SPI_SETWORKAREA.0 {
                app.rebuild_in(300);
            }
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED | WM_THEMECHANGED => app.rebuild_in(300),
        WM_POWERBROADCAST => {
            app.follow_glass();
            app.status.refresh_battery();
            app.status.refresh_network();
            app.status.refresh_bluetooth();
            app.repaint_bars();
            return LRESULT(1);
        }
        // The Windows key and Ctrl+Esc arrive here through SetTaskmanWindow.
        WM_SYSCOMMAND if w.0 as u32 & 0xFFF0 == SC_TASKLIST => app.open_system_menu(),
        m if m == ipc::command_message() => {
            if let Some(command) = Command::from_wparam(w) {
                app.command(command);
            }
        }
        // Also notices themes edited by hand, in any text editor.
        MSG_CONFIG_FILES => {
            if app.config_stamp.get() != config::stamp() {
                app.config_stamp.set(config::stamp());
                ipc::announce_config();
            }
        }
        m if m == ipc::keyboard_message() => {
            if let Some(action) = remote::action(w) {
                app.ask(action);
            }
        }
        m if m == ipc::watch_message() => app.watch.add(w.0 as u32),
        m if m == ipc::keys_state_message() => {
            if remote::note(w) {
                app.keyboard_changed();
            }
        }
        m if m == ipc::recording_message() => {
            app.recording.set((Recording::from_wparam(w), l.0.max(0) as u64));
            crate::news::set_busy(app.recording.get().0 != Recording::None);
            app.repaint_bars();
        }
        m if m == ipc::spaces_state_message() => {
            app.spaces.set((w.0, l.0.max(1) as usize));
            app.repaint_bars();
        }
        m if m == ipc::stage_state_message() => app.stage_changed(w.0),
        m if m == ipc::tiles_state_message() => {
            app.tiles.set(w.0);
            app.repaint_bars();
        }
        m if m == ipc::keys_layout_message() => app.input.use_layout(&remote::layout(w)),
        m if m == ipc::config_message() => app.reload_config(),
        m if m == ipc::reserve_message() => app.reserve(HWND(w.0 as *mut _), Room::unpack(l)),
        m if m == app.taskbar_created => app.on_taskbar_created(),
        m if m == app.shell_hook => app.on_shell_hook(w.0 as u32, l),
        _ => return default(),
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::has_windows_key;

    #[test]
    fn with_the_shortcuts_of_macos_it_opens_nothing() {
        assert!(!has_windows_key("macos", true, false));
        assert!(has_windows_key("windows", true, false) && has_windows_key("auto", true, false));
        // The keys are as they come: the user has paused them, or nobody is looking after them.
        assert!(has_windows_key("macos", true, true) && has_windows_key("macos", false, false));
    }
}
