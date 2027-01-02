//! Joins everything: takes the orders, remembers where the cards go, and follows the game while there is something to do over
//! it. The program ends when there is not.

use crate::board::{self, Board};
use crate::card::View;
use crate::faces::games;
use crate::live::Live;
use crate::meter::{Eye, Meter, Sample};
use crate::small::{Piece, Pill, Place};
use crate::target::Target;
use rustwin_core::config::{self, Config};
use rustwin_core::gfx::{Bitmap, Gfx};
use rustwin_core::i18n::{fill, tr};
use rustwin_core::ipc::{self, Command, GameOrder};
use rustwin_core::log;
use rustwin_core::played::{self, Game};
use rustwin_core::playing::Playing;
use rustwin_core::shell::images::ImageLoader;
use rustwin_core::theme::{self, Theme};
use rustwin_core::win::*;
use serde::{Deserialize, Serialize};
use std::any::Any;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Result;

const MSG_SOON: u32 = WM_APP + 1;
const MSG_IMAGE: u32 = WM_APP + 2;
const TIMER_END: usize = 1;
const TIMER_LOOK: usize = 2;
const TIMER_TOLD: usize = 3;
/// How long it waits for something else to do before it closes. The next time it appears at once meanwhile.
const REST: u32 = if cfg!(debug_assertions) { 800 } else { 10 * 60 * 1000 };
/// How often it looks at the game.
const LOOK: u32 = 500;
/// How long what has just been done is said.
const TOLD: u32 = 2600;

/// A card: whether it is shown, and where the user left it, as [`board::part_of`] says.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Seat {
    pub on: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<(f32, f32)>,
}

impl Default for Seat {
    fn default() -> Self {
        Self { on: true, at: None }
    }
}

/// What is not an option, and is remembered.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
struct Memory {
    cards: BTreeMap<String, Seat>,
    /// Where how the computer is doing goes.
    meter: Option<(f32, f32)>,
}

fn memory_file() -> PathBuf {
    log::data_dir().join("game.json")
}

type Job = Box<dyn FnOnce()>;
type Then = Box<dyn FnOnce(Box<dyn Any + Send>)>;

/// What is over the game while it is played.
#[derive(Default)]
struct Signs {
    /// How the computer is doing, with who looks at it.
    meter: Option<(Rc<Pill>, Eye)>,
    /// How long it has been recording.
    clock: Option<Rc<Pill>>,
    /// What was said last.
    told: Option<Rc<Pill>>,
}

struct Host {
    view: RefCell<Rc<View>>,
    memory: RefCell<Memory>,
    live: Rc<Live>,
    meter: Meter,
    playing: Rc<Playing>,
    loader: ImageLoader,
    images: RefCell<HashMap<String, Option<Bitmap>>>,
    signs: RefCell<Signs>,
    /// The last games, once they are known. Those of the last time are shown while it looks again.
    games: RefCell<Option<Rc<Vec<Game>>>>,
    /// What is being done where nobody sees it.
    jobs: RefCell<HashMap<u64, Then>>,
    count: Cell<u64>,
}

thread_local! {
    static HOST: OnceCell<Host> = const { OnceCell::new() };
    static SOON: RefCell<Vec<Job>> = const { RefCell::new(Vec::new()) };
}

/// From other threads.
static BACK: Mutex<Vec<Box<dyn FnOnce() + Send>>> = Mutex::new(Vec::new());
static WINDOW: AtomicIsize = AtomicIsize::new(0);

fn with<R>(f: impl FnOnce(&Host) -> R) -> R {
    HOST.with(|h| f(h.get().expect("the host is there from the start")))
}

fn window() -> HWND {
    HWND(WINDOW.load(Relaxed) as *mut _)
}

fn wake() {
    let _ = unsafe { PostMessageW(Some(window()), MSG_SOON, WPARAM(0), LPARAM(0)) };
}

/// Does something once the current message is over.
pub fn soon(job: impl FnOnce() + 'static) {
    SOON.with_borrow_mut(|s| s.push(Box::new(job)));
    wake();
}

/// Does something on the thread of the windows.
pub fn back(job: impl FnOnce() + Send + 'static) {
    BACK.lock().unwrap().push(Box::new(job));
    wake();
}

/// Works on another thread, and then goes on with the result on this one.
pub fn work<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(T) + 'static) {
    let number = with(|h| {
        h.count.set(h.count.get() + 1);
        let then: Then = Box::new(move |result| {
            if let Ok(result) = result.downcast::<T>() {
                then(*result);
            }
        });
        h.jobs.borrow_mut().insert(h.count.get(), then);
        h.count.get()
    });
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let result: Box<dyn Any + Send> = Box::new(job());
        back(move || {
            let then = with(|h| h.jobs.borrow_mut().remove(&number));
            if let Some(then) = then {
                then(result);
            }
            settle();
        });
    });
}

pub fn view() -> Rc<View> {
    with(|h| h.view.borrow().clone())
}

pub fn live() -> Rc<Live> {
    with(|h| h.live.clone())
}

pub fn playing() -> Rc<Playing> {
    with(|h| h.playing.clone())
}

pub fn open_meter() -> Eye {
    with(|h| h.meter.open())
}

/// One thing of each sample of the last minute, the newest last.
pub fn line<T>(of: impl Fn(&Sample) -> T) -> Vec<T> {
    with(|h| h.meter.line(of))
}

pub fn last_sample() -> Option<Sample> {
    with(|h| h.meter.last())
}

/// The icon of a program or the picture of a file, once it is there. Somebody has to paint again then, which is done for
/// them.
pub fn image(name: &str, size: u32, icon: bool) -> Option<Bitmap> {
    with(|h| {
        let mut images = h.images.borrow_mut();
        if let Some(there) = images.get(name) {
            return there.clone();
        }
        images.insert(name.to_owned(), None);
        h.loader.request_name(name, size, icon);
        None
    })
}

fn new_view(gfx: Rc<Gfx>) -> Rc<View> {
    Rc::new(View { gfx, theme: Theme::load(theme::Surface::System), config: Config::load() })
}

fn reload() {
    let new = new_view(view().gfx.clone());
    with(|h| h.view.replace(new.clone()));
    live().follow_options(&new.config);
    if let Some(board) = board::current() {
        board.repaint();
    }
    look();
}

/// After the graphics card has started again.
pub fn renew() {
    let Ok(gfx) = Gfx::new().inspect_err(|e| log!("graphics: {e}")) else { return };
    let new = new_view(Rc::new(gfx));
    with(|h| {
        h.view.replace(new);
        h.images.borrow_mut().clear();
        let Signs { meter, clock, told } = h.signs.take();
        meter.map(|(pill, _)| pill).into_iter().chain(clock).chain(told).for_each(|p| p.close());
    });
    look();
}

// What is remembered.

pub fn seat(name: &str) -> Seat {
    with(|h| h.memory.borrow().cards.get(name).copied().unwrap_or_default())
}

fn remember(change: impl FnOnce(&mut Memory)) {
    let new = with(|h| {
        let mut memory = h.memory.borrow_mut();
        let before = memory.clone();
        change(&mut memory);
        (*memory != before).then(|| memory.clone())
    });
    let Some(new) = new else { return };
    let written = serde_json::to_value(new).map_err(std::io::Error::from).and_then(|v| config::write_json(&memory_file(), &v));
    if let Err(e) = written {
        log!("game.json: {e}");
    }
}

pub fn set_seat(name: &str, seat: Seat) {
    remember(|m| {
        if seat == Seat::default() {
            m.cards.remove(name);
        } else {
            m.cards.insert(name.to_owned(), seat);
        }
    });
}

pub fn set_meter_place(at: (f32, f32)) {
    remember(|m| m.meter = Some(at));
}

// How long it lives.

/// Ends the program in a while, unless there is something else to do by then.
pub fn settle() {
    unsafe { SetTimer(Some(window()), TIMER_END, REST, None) };
}

/// Whether it has to be there for a game that may begin at any moment.
fn is_waiting() -> bool {
    let game = &view().config.game;
    game.on && (game.replay || game.meter) && ipc::find(ipc::DESKTOP_CLASS).is_some()
}

fn is_busy() -> bool {
    board::current().is_some() || !live().is_idle() || is_waiting() || with(|h| !h.jobs.borrow().is_empty()) || !SOON.with_borrow(|s| s.is_empty())
}

pub fn start(order: GameOrder, front: HWND) -> Result<()> {
    register_class(ipc::GAME_CLASS, WNDCLASS_STYLES(0), Some(wndproc));
    let hwnd = create_window(ipc::GAME_CLASS, "Game Bar", WS_EX_TOOLWINDOW, WS_POPUP, RECT::default(), None)?;
    WINDOW.store(hwnd.0 as isize, Relaxed);
    let memory = std::fs::read_to_string(memory_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let host = Host {
        view: RefCell::new(new_view(Rc::new(Gfx::new()?))),
        memory: RefCell::new(memory),
        live: Rc::default(),
        meter: Meter::default(),
        playing: Rc::default(),
        loader: ImageLoader::new(hwnd, MSG_IMAGE, 1),
        images: RefCell::default(),
        signs: RefCell::default(),
        games: RefCell::default(),
        jobs: RefCell::default(),
        count: Cell::default(),
    };
    HOST.with(|h| drop(h.set(host)));
    unsafe { SetTimer(Some(hwnd), TIMER_LOOK, LOOK, None) };
    obey(order, front);
    Ok(())
}

fn obey(order: GameOrder, front: HWND) {
    // What is asked for from the bar, or with its keys while it is open, is about its game.
    let target = || board::current().map_or_else(|| Target::of(front), |b| b.target.clone());
    match order {
        GameOrder::Bar | GameOrder::Pad => match board::current() {
            Some(board) => board.close(true),
            None => {
                let begun = std::time::Instant::now();
                if let Err(e) = Board::open(&view(), Target::of(front), order == GameOrder::Pad) {
                    log!("bar: {e}");
                    board::lost();
                }
                log!("the bar, in {} ms", begun.elapsed().as_millis());
            }
        },
        GameOrder::Picture => live().picture(&target()),
        GameOrder::Record => live().record(&target()),
        GameOrder::Stop => live().stop(),
        GameOrder::Replay => live().keep(&target()),
        GameOrder::Microphone => live().microphone(),
        GameOrder::Follow => look(),
    }
    settle();
}

// The last games.

pub fn games() -> Option<Rc<Vec<Game>>> {
    with(|h| h.games.borrow().clone())
}

fn have_games(games: Vec<Game>) {
    with(|h| h.games.replace(Some(Rc::new(games))));
    if let Some(board) = board::current() {
        board.has_games();
        board.repaint();
    }
}

/// Some more than those that are seen, for one that is taken out to leave its place to another.
const KNOWN: usize = games::SHOWN * 2;

pub fn look_for_games() {
    work(|| played::last(KNOWN), have_games);
}

/// Takes one out of the list. At once: the files come later.
pub fn forget_game(game: Game) {
    have_games(games().iter().flat_map(|all| all.iter()).filter(|g| g.key != game.key).cloned().collect());
    work(
        move || {
            played::forget(&game);
            played::last(KNOWN)
        },
        have_games,
    );
}

/// Goes to a game, or opens it, which takes as long as its store wants.
pub fn play(game: Game) {
    if !game.running {
        tell('\u{E7FC}', &fill(tr("Opening {}", "Abriendo {}"), &[&game.name]));
    }
    let name = game.name.clone();
    work(
        move || game.play(),
        move |done| {
            if !done {
                tell('\u{E783}', &fill(tr("{} could not be opened", "No se pudo abrir {}"), &[&name]));
            }
        },
    );
}

// What is over the game while it is played.

/// Something about the captures has changed.
pub fn changed() {
    show_clock();
    live().tell_desktop();
    if let Some(board) = board::current() {
        board.repaint();
    }
}

/// The bar has come, or has gone: who is over the game can be taken with the mouse only while it is there.
pub fn looked_at(_on: bool) {
    look();
    let on = board::current().is_some();
    with(|h| {
        if let Some((pill, _)) = &h.signs.borrow().meter {
            pill.listen(on);
        }
    });
}

/// Looks at the game, and at what there has to be over it.
fn look() {
    let (view, board) = (view(), board::current());
    let live = live();
    let meter = view.config.game.meter && view.config.game.on;
    if !meter && !view.config.game.replay && live.is_idle() && board.is_none() && with(|h| h.signs.borrow().meter.is_none()) {
        return;
    }
    let playing = match &board {
        Some(board) => Some(board.target.clone()).filter(|t| t.is_game),
        None => Target::playing(),
    };
    live.look(playing.as_ref());
    show_clock();
    // With the bar open it is there even without a game, for the user to take it where they want it.
    let over = playing.clone().or_else(|| board.as_ref().map(|b| b.target.clone())).filter(|_| meter);
    let pid = board.as_ref().map(|b| b.target.pid).or(playing.as_ref().map(|p| p.pid));
    with(|h| {
        if let Some(pid) = pid {
            h.meter.follow(pid);
        }
        let mut signs = h.signs.borrow_mut();
        let Some(over) = over else {
            if let Some((pill, _)) = signs.meter.take() {
                pill.close();
            }
            return;
        };
        if signs.meter.as_ref().is_some_and(|(p, _)| p.monitor != over.monitor)
            && let Some((pill, _)) = signs.meter.take()
        {
            pill.close();
        }
        if signs.meter.is_none() {
            let (x, y) = h.memory.borrow().meter.unwrap_or((0.0, 0.0));
            match Pill::new(&view, over.monitor, Place::At(x, y)) {
                Ok(pill) => signs.meter = Some((pill, h.meter.open())),
                Err(e) => log!("sign: {e}"),
            }
        }
        if let (Some((pill, _)), Some(now)) = (&signs.meter, h.meter.last()) {
            let new = !unsafe { IsWindowVisible(pill.hwnd) }.as_bool();
            pill.say(readings(&now));
            if new && board.is_some() {
                pill.listen(true);
            }
        }
    });
}

fn percent(part: f32) -> String {
    format!("{:.0}%", part.clamp(0.0, 1.0) * 100.0)
}

fn degrees(heat: f32) -> String {
    format!("{heat:.0}°")
}

pub fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64)
}

/// The same number of pieces each time, for the sign not to change its size.
fn readings(now: &Sample) -> Vec<Piece> {
    let mut all = vec![Piece::Strong(now.frames.map_or("–".into(), |f| format!("{f:.0}"))), Piece::Faint("FPS".into())];
    for (name, part, heat) in [("CPU", now.cpu, now.cpu_heat), ("GPU", now.gpu, now.gpu_heat)] {
        all.extend([Piece::Gap, Piece::Faint(name.into()), Piece::Text(percent(part))]);
        all.extend(heat.map(|h| Piece::Text(degrees(h))));
    }
    all.extend([Piece::Gap, Piece::Faint("RAM".into()), Piece::Text(gigabytes(now.memory.0))]);
    if now.video.1 > 0 {
        all.extend([Piece::Gap, Piece::Faint("VRAM".into()), Piece::Text(gigabytes(now.video.0))]);
    }
    all
}

fn show_clock() {
    let (view, live) = (view(), live());
    // The bar says it too, and is there for the user to stop it.
    let said = live.sign().filter(|_| view.config.game.clock && board::current().is_none());
    let place = with(|h| h.signs.borrow().clock.is_none());
    let Some(said) = said else {
        if let Some(pill) = with(|h| h.signs.borrow_mut().clock.take()) {
            pill.close();
        }
        return;
    };
    if place {
        let monitor = Target::of(unsafe { GetForegroundWindow() }).monitor;
        match Pill::new(&view, monitor, Place::Corner(0)) {
            Ok(pill) => with(|h| h.signs.borrow_mut().clock = Some(pill)),
            Err(e) => return log!("sign: {e}"),
        }
    }
    let pill = with(|h| h.signs.borrow().clock.clone());
    if let Some(pill) = pill {
        pill.say(said);
    }
}

/// Says something over the game for a moment.
pub fn tell(glyph: char, text: &str) {
    log!("{text}");
    let view = view();
    let (monitor, place) = match board::current() {
        Some(board) => (board.target.monitor, Place::Middle(board.below())),
        None => (Target::of(unsafe { GetForegroundWindow() }).monitor, Place::Corner(1)),
    };
    let before = with(|h| h.signs.borrow_mut().told.take());
    if let Some(pill) = before {
        pill.close();
    }
    match Pill::new(&view, monitor, place) {
        Ok(pill) => {
            pill.say(vec![Piece::Glyph(glyph), Piece::Text(text.into())]);
            with(|h| h.signs.borrow_mut().told = Some(pill));
            unsafe { SetTimer(Some(window()), TIMER_TOLD, TOLD, None) };
        }
        Err(e) => log!("sign: {e}"),
    }
}

/// The same, about a capture that has just been kept: who shows them looks again.
pub fn kept(glyph: char, text: &str) {
    tell(glyph, text);
    changed();
}

/// What Windows calls this, when nothing has a better name.
pub fn nobody() -> &'static str {
    tr("No game in front", "Ningún juego delante")
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        MSG_SOON => {
            loop {
                let next = SOON.with_borrow_mut(|s| if s.is_empty() { None } else { Some(s.remove(0)) });
                let Some(job) = next else { break };
                job();
            }
            let jobs = std::mem::take(&mut *BACK.lock().unwrap());
            jobs.into_iter().for_each(|job| job());
        }
        MSG_IMAGE => {
            // SAFETY: it is the message of the loader, which comes once.
            let image = unsafe { ImageLoader::receive(l) };
            let bitmap = view().gfx.bitmap(&image.pixels).ok();
            with(|h| h.images.borrow_mut().insert(image.key, bitmap));
            if let Some(board) = board::current() {
                board.repaint();
            }
        }
        WM_TIMER if w.0 == TIMER_LOOK => look(),
        WM_TIMER if w.0 == TIMER_TOLD => {
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_TOLD) };
            if let Some(pill) = with(|h| h.signs.borrow_mut().told.take()) {
                pill.close();
            }
        }
        WM_TIMER if w.0 == TIMER_END => {
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_END) };
            if is_busy() {
                settle();
            } else {
                unsafe { PostQuitMessage(0) };
            }
        }
        m if m == ipc::game_message() => {
            if let Some(order) = GameOrder::from_wparam(w) {
                obey(order, HWND(l.0 as *mut _));
            }
        }
        m if m == ipc::command_message() => {
            if Command::from_wparam(w) == Some(Command::Quit) {
                live().end();
                unsafe { PostQuitMessage(0) };
            }
        }
        m if m == ipc::config_message() => reload(),
        WM_ENDSESSION if w.0 != 0 => live().end(),
        _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
    LRESULT(0)
}
