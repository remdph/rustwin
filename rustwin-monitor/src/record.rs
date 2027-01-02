//! Writes down everything that a mode does and how the mouse takes it, for whoever has to find out what goes wrong in a
//! computer that is not in front of them.
//!
//! This is the half of the supervisor: it puts the mode on and takes its parts away one after the other, so that it can be
//! seen which one it is, and measures meanwhile. The other half, with what only a window of the user notices, is in
//! [`crate::probe`]. Which key was pressed, titles of windows and names of files are never written down.

use crate::engine::{Engine, Job};
use crate::system::{self, Doing};
use rustwin_core::meters::Times;
use crate::tuning::{Options, Treatment};
use rustwin_core::log;
use rustwin_core::win::{fullscreen, process_path, window_pid};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed, Ordering::SeqCst};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::SystemInformation::{GetLocalTime, GetTickCount};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
use windows::Win32::UI::WindowsAndMessaging::*;

/// What is being tried at each moment.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Part {
    /// The user goes back to the game.
    #[default]
    Ready,
    /// Nothing of the mode, to have something to compare with.
    Nothing,
    /// The mode as it is.
    Whole,
    /// The mode without one of its parts.
    Awake,
    Even,
    Plan,
    Card,
    Services,
}

impl Part {
    const ALL: [Self; 8] = [Self::Ready, Self::Nothing, Self::Whole, Self::Awake, Self::Even, Self::Plan, Self::Card, Self::Services];

    fn seconds(self) -> u32 {
        // To try it out without waiting for so long.
        let times = if cfg!(debug_assertions) && std::env::var_os("RUSTWIN_QUICK").is_some() { 3 } else { 1 };
        let seconds = match self {
            Self::Ready => 10,
            Self::Nothing => 20,
            Self::Whole => 45,
            Self::Awake | Self::Even | Self::Services => 15,
            Self::Plan | Self::Card => 12,
        };
        seconds / times
    }

    fn about(self) -> &'static str {
        match self {
            Self::Ready => "as it was before recording",
            Self::Nothing => "nothing: as Windows does it",
            Self::Whole => "the whole mode",
            Self::Awake => "the mode, and nobody sleeps",
            Self::Even => "the mode, and nobody goes first",
            Self::Plan => "the mode without its power plan",
            Self::Card => "the mode without touching the graphics card",
            Self::Services => "the mode with the services running",
        }
    }

    /// Whether there is something to take away.
    fn fits(self, of: &Options) -> bool {
        match self {
            Self::Plan => of.plan,
            Self::Card => of.card,
            Self::Services => !of.services.is_empty(),
            _ => true,
        }
    }

    fn of(self, whole: &Options) -> Options {
        let whole = whole.clone();
        match self {
            Self::Ready | Self::Whole => whole,
            Self::Nothing => Options::default(),
            Self::Awake => Options { without: Some(Treatment::Sleeps), ..whole },
            Self::Even => Options { without: Some(Treatment::First), ..whole },
            Self::Plan => Options { plan: false, ..whole },
            Self::Card => Options { card: false, ..whole },
            Self::Services => Options { services: Vec::new(), ..whole },
        }
    }
}

fn parts(whole: &Options) -> Vec<Part> {
    Part::ALL.into_iter().filter(|p| p.fits(whole)).collect()
}

/// How a recording goes, for the window.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Progress {
    pub part: Part,
    /// Seconds.
    pub left: u32,
    pub done: bool,
}

static ON: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<Option<Progress>> = Mutex::new(None);
static FILE: Mutex<Option<BufWriter<File>>> = Mutex::new(None);

/// Nothing goes wrong if who had it failed.
fn lock<T>(what: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

/// Next to the log of the supervisor, where the user can read and only an administrator writes.
pub fn path() -> Option<PathBuf> {
    folder().map(|f| f.join("recording.log"))
}

pub fn folder() -> Option<PathBuf> {
    if cfg!(debug_assertions) { Some(log::data_dir()) } else { rustwin_keyboard::everywhere::folder() }
}

pub fn progress() -> Option<Progress> {
    lock(&STATE).clone()
}

pub fn is_on() -> bool {
    ON.load(Relaxed)
}

/// The time as both halves write it, to put them together afterwards.
pub fn now() -> String {
    let t = unsafe { GetLocalTime() };
    format!("{:02}:{:02}:{:02}.{:03}", t.wHour, t.wMinute, t.wSecond, t.wMilliseconds)
}

pub fn write(text: &str) {
    if let Some(file) = lock(&FILE).as_mut() {
        let _ = writeln!(file, "{}  {text}", now());
    }
}

/// Writes something down, only if somebody is recording.
#[macro_export]
macro_rules! note {
    ($($arg:tt)*) => { if $crate::record::is_on() { $crate::record::write(&format!($($arg)*)) } };
}

/// Ends the one there is, and waits until everything is as it was.
pub fn stop() {
    STOP.store(true, SeqCst);
    for _ in 0..200 {
        if !is_on() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Who changes the mode, and waits for the services.
pub type Change = fn(&mut dyn FnMut(&mut Engine) -> Vec<Job>);

/// Begins with a mode, whatever the one in use is. It comes back to that one.
pub fn start(whole: Options, about: Vec<String>, change: Change) -> Result<(), String> {
    if ON.swap(true, SeqCst) {
        return Err("it is already recording".into());
    }
    STOP.store(false, SeqCst);
    let begun = path().ok_or_else(|| "no folder".to_owned()).and_then(|p| File::create(p).map_err(|e| e.to_string()));
    match begun {
        Ok(file) => *lock(&FILE) = Some(BufWriter::new(file)),
        Err(e) => {
            ON.store(false, SeqCst);
            return Err(e);
        }
    }
    *lock(&STATE) = Some(Progress { left: parts(&whole).iter().map(|p| p.seconds()).sum(), ..Default::default() });
    log!("recording {:?}", whole.mode);
    std::thread::spawn(move || {
        for line in about {
            write(&line);
        }
        let listener = std::thread::spawn(listen);
        let counter = std::thread::spawn(count);
        rehearse(&whole, change);
        ON.store(false, SeqCst);
        let _ = (listener.join(), counter.join());
        // Its last lines are written before anybody reads it.
        *lock(&FILE) = None;
        if let Some(state) = lock(&STATE).as_mut() {
            (state.left, state.done) = (0, true);
        }
        log!("recorded");
    });
    Ok(())
}

fn rehearse(whole: &Options, change: Change) {
    let mut before = Options::default();
    change(&mut |e| {
        before = e.options();
        Vec::new()
    });
    let all = parts(whole);
    for (i, part) in all.iter().copied().enumerate() {
        if STOP.load(SeqCst) {
            write("-------- the user stops it");
            break;
        }
        let after: u32 = all[i + 1..].iter().map(|p| p.seconds()).sum();
        set(part, after + part.seconds());
        write(&format!("======== {part:?}: {}", part.about()));
        if part != Part::Ready {
            let started = Instant::now();
            change(&mut |e| {
                let mut options = part.of(whole);
                // Without a game nobody would fall asleep, and there would be nothing to see.
                if options.wait && !e.is_playing() {
                    write("no game is seen: everybody sleeps as if there were one");
                    options.wait = false;
                }
                e.follow(options)
            });
            write(&format!("it took {:.1} s to be like this", started.elapsed().as_secs_f32()));
        }
        for second in 0..part.seconds() {
            set(part, after + part.seconds() - second);
            std::thread::sleep(Duration::from_secs(1));
            if STOP.load(SeqCst) {
                break;
            }
            // Who would be looked at by the timer, which may not be running.
            if part != Part::Ready && second % 2 == 1 {
                change(&mut |e| {
                    e.look();
                    Vec::new()
                });
            }
        }
    }
    write("======== End: as it was before recording");
    change(&mut |e| e.follow(before.clone()));
}

fn set(part: Part, left: u32) {
    *lock(&STATE) = Some(Progress { part, left, done: false });
}

// What the mouse and the keys wait for.

/// What has gone through since the last time that it was looked at. In microseconds.
struct Tally {
    count: AtomicU32,
    sum: AtomicU64,
    worst: AtomicU32,
    /// Those that waited ten milliseconds or more, and a hundred or more.
    slow: AtomicU32,
    stuck: AtomicU32,
    /// In milliseconds: what each one took to get here since the device said it, and the worst.
    late: AtomicU32,
    /// Sent by a program, and not by a device.
    sent: AtomicU32,
}

impl Tally {
    const fn new() -> Self {
        Self { count: AtomicU32::new(0), sum: AtomicU64::new(0), worst: AtomicU32::new(0), slow: AtomicU32::new(0), stuck: AtomicU32::new(0), late: AtomicU32::new(0), sent: AtomicU32::new(0) }
    }

    fn add(&self, waited: Duration, late: u32, sent: bool) {
        let us = waited.as_micros().min(u32::MAX as u128) as u32;
        self.count.fetch_add(1, Relaxed);
        self.sum.fetch_add(us as u64, Relaxed);
        self.worst.fetch_max(us, Relaxed);
        self.slow.fetch_add((us >= 10_000) as u32, Relaxed);
        self.stuck.fetch_add((us >= 100_000) as u32, Relaxed);
        self.late.fetch_max(late, Relaxed);
        self.sent.fetch_add(sent as u32, Relaxed);
    }

    /// Says it, and begins again. Returns how many there were.
    fn take(&self) -> (u32, String) {
        let [count, worst, slow, stuck, late, sent] = [&self.count, &self.worst, &self.slow, &self.stuck, &self.late, &self.sent].map(|a| a.swap(0, Relaxed));
        let sum = self.sum.swap(0, Relaxed);
        if count == 0 {
            return (0, "0".into());
        }
        let mut text = format!("{count}, waits {:.2} worst {:.1} ms, arrives {late} ms late", sum as f64 / count as f64 / 1000.0, worst as f64 / 1000.0);
        for (many, what) in [(slow, "over 10 ms"), (stuck, "over 100 ms"), (sent, "sent by a program")] {
            if many > 0 {
                text += &format!(", {many} {what}");
            }
        }
        (count, text)
    }
}

static MOUSE: Tally = Tally::new();
static KEYS: Tally = Tally::new();

fn late(time: u32) -> u32 {
    // It goes back to the beginning every fifty days.
    let late = unsafe { GetTickCount() }.wrapping_sub(time);
    if late < 60_000 { late } else { 0 }
}

unsafe extern "system" fn on_mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code != HC_ACTION as i32 {
            return CallNextHookEx(None, code, w, l);
        }
        let about = *(l.0 as *const MSLLHOOKSTRUCT);
        let (late, begun) = (late(about.time), Instant::now());
        // All the others that listen, one after the other.
        let answer = CallNextHookEx(None, code, w, l);
        let waited = begun.elapsed();
        MOUSE.add(waited, late, about.flags & LLMHF_INJECTED != 0);
        if waited >= Duration::from_millis(50) {
            note!("  !! the mouse waited {} ms", waited.as_millis());
        }
        answer
    }
}

/// Only how long it takes. Which key it is stays where it was.
unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code != HC_ACTION as i32 {
            return CallNextHookEx(None, code, w, l);
        }
        let (time, sent) = { let about = &*(l.0 as *const KBDLLHOOKSTRUCT); (about.time, about.flags.contains(LLKHF_INJECTED)) };
        let (late, begun) = (late(time), Instant::now());
        let answer = CallNextHookEx(None, code, w, l);
        let waited = begun.elapsed();
        KEYS.add(waited, late, sent);
        if waited >= Duration::from_millis(50) {
            note!("  !! the keys waited {} ms", waited.as_millis());
        }
        answer
    }
}

fn listen() {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let timer = SetTimer(None, 0, 250, None);
        let mut hooks: [Option<HHOOK>; 2] = [None, None];
        let mut msg = MSG::default();
        let mut turn = 0u32;
        loop {
            // The last one to come is asked first, and it has to be before those that come meanwhile.
            if turn.is_multiple_of(8) {
                let all: [(WINDOWS_HOOK_ID, HOOKPROC); 2] = [(WH_MOUSE_LL, Some(on_mouse)), (WH_KEYBOARD_LL, Some(on_key))];
                for (hook, (kind, answer)) in hooks.iter_mut().zip(all) {
                    // The new one first, so that nothing goes through without being seen.
                    let old = std::mem::replace(hook, SetWindowsHookExW(kind, answer, None, 0).inspect_err(|e| write(&format!("listening: {e}"))).ok());
                    if let Some(old) = old {
                        let _ = UnhookWindowsHookEx(old);
                    }
                }
            }
            turn += 1;
            while GetMessageW(&mut msg, None, 0, 0).as_bool() && msg.message != WM_TIMER {}
            if !is_on() {
                break;
            }
        }
        let _ = KillTimer(None, timer);
        for hook in hooks.into_iter().flatten() {
            let _ = UnhookWindowsHookEx(hook);
        }
    }
}

// Who works, and who does it each time that the mouse moves.

/// How what a thread does goes with what the mouse does, second by second.
#[derive(Clone, Debug, Default)]
struct Pair {
    n: f64,
    moves: f64,
    turns: f64,
    both: f64,
    moves2: f64,
    turns2: f64,
    /// Movements that it may have been there for.
    with: f64,
}

impl Pair {
    fn add(&mut self, moves: u32, turns: u32) {
        let (m, t) = (moves as f64, turns as f64);
        self.n += 1.0;
        self.moves += m;
        self.turns += t;
        self.both += m * t;
        self.moves2 += m * m;
        self.turns2 += t * t;
        self.with += m.min(t);
    }

    /// From 0 to 1: how many of the movements had a turn of it.
    fn covers(&self) -> f64 {
        if self.moves > 0.0 { self.with / self.moves } else { 0.0 }
    }

    /// From -1 to 1: whether it works more when the mouse moves more.
    fn follows(&self) -> f64 {
        let spread = (self.n * self.moves2 - self.moves * self.moves) * (self.n * self.turns2 - self.turns * self.turns);
        if spread > 0.0 { (self.n * self.both - self.moves * self.turns) / spread.sqrt() } else { 0.0 }
    }
}

/// Who wakes up with each movement of the mouse. Windows does not say who listens to it, but each one has to have a turn.
#[derive(Default)]
struct Followers {
    /// By process and thread: who it is, its turns so far, and how it goes.
    seen: HashMap<(u32, u32), (String, u32, Pair)>,
}

impl Followers {
    fn look(&mut self, all: &[Doing], moves: u32) {
        for one in all {
            for (thread, turns) in &one.threads {
                match self.seen.get_mut(&(one.pid, *thread)) {
                    Some((_, before, pair)) => {
                        pair.add(moves, turns.wrapping_sub(*before));
                        *before = *turns;
                    }
                    None => _ = self.seen.insert((one.pid, *thread), (one.name.clone(), *turns, Pair::default())),
                }
            }
        }
    }

    /// Those that do, the surest first.
    fn found(&self) -> Vec<(String, u32, Pair)> {
        let mut found: Vec<_> = self.seen.iter().filter(|(_, (_, _, p))| p.moves >= 100.0 && p.covers() >= 0.4 && p.follows() >= 0.4).map(|((pid, _), (name, _, p))| (name.clone(), *pid, p.clone())).collect();
        found.sort_by(|a, b| (b.2.covers() * b.2.follows()).total_cmp(&(a.2.covers() * a.2.follows())));
        found.truncate(30);
        found
    }

    fn say(&mut self, when: &str) {
        write(&format!("who wakes up each time that the mouse moves ({when}): program, part of the movements, how well it follows them, turns for each one"));
        for (name, pid, pair) in self.found() {
            write(&format!("    {name} [{pid}]  {:.0} %  {:.2}  {:.1}", pair.covers() * 100.0, pair.follows(), pair.turns / pair.moves));
        }
        self.seen.values_mut().for_each(|(_, _, pair)| *pair = Pair::default());
    }
}

/// A line each second, and who follows the mouse with each part.
fn count() {
    let (mut before, mut times, mut interruptions, mut at) = (system::doing(), Times::now(), system::interruptions(), Instant::now());
    let mut followers = Followers::default();
    let mut part = Part::Ready;
    while is_on() {
        std::thread::sleep(Duration::from_secs(1).saturating_sub(at.elapsed().saturating_sub(Duration::from_secs(1))));
        let (now, used, apart) = (system::doing(), Times::now(), system::interruptions());
        let elapsed = at.elapsed().as_secs_f64();
        at = Instant::now();
        let (moves, mouse) = MOUSE.take();
        let (_, keys) = KEYS.take();
        let current = progress().map_or(part, |p| p.part);
        if current != part {
            followers.say(part.about());
            part = current;
        }
        followers.look(&now, moves);
        let cores = used.since(&times);
        let all = (apart[2] - interruptions[2]).max(1) as f64 / 100.0;
        let (later, soon) = ((apart[0] - interruptions[0]) as f64 / all, (apart[1] - interruptions[1]) as f64 / all);
        let old: HashMap<(u32, i64), &Doing> = before.iter().map(|d| ((d.pid, d.created), d)).collect();
        let (mut busy, mut faults) = (Vec::new(), 0u32);
        for one in now.iter().filter(|d| d.pid > 4) {
            let Some(was) = old.get(&(one.pid, one.created)) else { continue };
            faults += one.hard_faults.wrapping_sub(was.hard_faults);
            // Of one processor: a program that fills one of them shows as 100.
            let share = (one.time - was.time) as f64 / 1e5 / elapsed;
            if share >= 3.0 {
                busy.push((share, format!("{} {share:.0}", one.name.trim_end_matches(".exe"))));
            }
        }
        busy.sort_by(|a, b| b.0.total_cmp(&a.0));
        busy.truncate(7);
        let front = unsafe { GetForegroundWindow() };
        let name = process_path(window_pid(front)).and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned())).unwrap_or_else(|| "?".into());
        let full = if fullscreen(front).is_some() { ", fills the screen" } else { "" };
        let cpu = cores.iter().sum::<f32>() / cores.len().max(1) as f32 * 100.0;
        let fullest = cores.iter().copied().fold(0.0, f32::max) * 100.0;
        write(&format!("{part:?} | mouse {mouse} | keys {keys}"));
        write(&format!("    cpu {cpu:.0} % (fullest core {fullest:.0}), devices {later:.1} + {soon:.1} %, {faults} reads of memory from disk | in front {name}{full} | {}", busy.iter().map(|b| b.1.as_str()).collect::<Vec<_>>().join(", ")));
        (before, times, interruptions) = (now, used, apart);
    }
    followers.say(part.about());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tuning::{Chosen, Mode};

    #[test]
    fn each_part_takes_away_only_its_own() {
        let whole = Options::of(Mode::Gaming, &Chosen::default());
        assert_eq!(parts(&whole), Part::ALL);
        assert_eq!(Part::Whole.of(&whole), whole);
        assert_eq!(Part::Nothing.of(&whole), Options::default());
        let awake = Part::Awake.of(&whole);
        assert!(awake.without == Some(Treatment::Sleeps) && awake.plan && awake.card && awake.services == whole.services);
        assert!(!Part::Plan.of(&whole).plan && !Part::Card.of(&whole).card && Part::Services.of(&whole).services.is_empty());
        // What it does not do is not tried.
        let chosen = Chosen { plan: Some(false), card: Some(false), ..Default::default() };
        assert_eq!(parts(&Options::of(Mode::Performance, &chosen)), [Part::Ready, Part::Nothing, Part::Whole, Part::Awake, Part::Even]);
        assert_eq!(parts(&whole).iter().map(|p| p.seconds()).sum::<u32>(), 144);
    }

    #[test]
    fn who_listens_to_the_mouse_is_told_from_who_is_only_busy() {
        let one = |pid: u32, name: &str, turns: u32| Doing { pid, name: name.into(), threads: vec![(pid * 10, turns)], ..Default::default() };
        let mut followers = Followers::default();
        let (mut listens, mut busy, mut quiet) = (0u32, 0u32, 0u32);
        for moves in [0, 0, 400, 120, 0, 480, 250, 30, 0, 500] {
            listens += moves + 3;
            busy += 2000;
            quiet += 5;
            followers.look(&[one(1, "listens.exe", listens), one(2, "busy.exe", busy), one(3, "quiet.exe", quiet)], moves);
        }
        let found = followers.found();
        assert_eq!(found.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["listens.exe"], "{found:?}");
        assert!(found[0].2.covers() > 0.99 && found[0].2.follows() > 0.99);
    }

    #[test]
    fn what_waits_is_counted() {
        let tally = Tally::new();
        assert_eq!(tally.take(), (0, "0".into()));
        tally.add(Duration::from_millis(1), 0, false);
        tally.add(Duration::from_millis(303), 16, true);
        let (count, text) = tally.take();
        assert_eq!((count, text.as_str()), (2, "2, waits 152.00 worst 303.0 ms, arrives 16 ms late, 1 over 10 ms, 1 over 100 ms, 1 sent by a program"));
        assert_eq!(tally.take().0, 0);
    }
}
