//! Carries out a mode: looks at who is in front, who is playing and who has just arrived, and gives each process its pace.

use crate::{boost, note};
use crate::pace::{self, Held};
use crate::system::{self, Process};
use crate::tuning::{self, Mode, Nature, Options, Treatment};
use crate::watch::{self, Doubt, Tell};
use rustwin_core::reg::{self, HKCU, HKEY, HKLM};
use rustwin_core::backdrop::monitors;
use rustwin_core::win::{cursor, file_description, fullscreen, is_administrator, overlap, process_path, visible_frame, window_pid};
use rustwin_core::wheel::may_be_game;
use rustwin_core::{ipc, log, tasks};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_COPYDATA};

/// How long one stays awake after the user leaves it, and after it starts.
const AFTER_USE: Duration = Duration::from_secs(8);
const AFTER_START: Duration = Duration::from_secs(20);

/// The same when nobody plays.
const AFTER_USE_WORKING: Duration = Duration::from_secs(60);

/// The desktop itself, with the keys. If the game had more right to the processor than they do, the keys would come late.
const PIECES: [&str; 6] = ["rustwin-desktop.exe", "rustwin-keys.exe", "rustwin-dock.exe", "rustwin-spaces.exe", "rustwin-search.exe", "rustwin-game.exe"];
/// They only open programs, which go on their own. What runs inside the others of RustWin is theirs: a command in the
/// terminal, an assistant that is working, what the store installs or a recording.
const OPENERS: [&str; 9] = [
    "rustwin-desktop.exe", "rustwin-dock.exe", "rustwin-search.exe", "rustwin-files.exe", "rustwin-spaces.exe", "rustwin-keys.exe", "rustwin-preview.exe", "rustwin-setup.exe",
    "rustwin-supervisor.exe",
];
/// They are between an application and what it runs.
const SHELLS: [&str; 7] = ["cmd.exe", "powershell.exe", "pwsh.exe", "conhost.exe", "openconsole.exe", "wsl.exe", "bash.exe"];

/// Something to do with a service.
#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    Start(String),
    Stop(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    Stopped,
    /// It does not let itself.
    Refused,
    Nothing,
}

impl Job {
    /// It may take seconds.
    pub fn run(&self) -> Outcome {
        let begun = Instant::now();
        let outcome = self.do_it();
        note!("  service {self:?}: {outcome:?}, {:.1} s", begun.elapsed().as_secs_f32());
        outcome
    }

    fn do_it(&self) -> Outcome {
        match self {
            Self::Start(name) => {
                if let Err(e) = crate::services::start(name) {
                    log!("start {name}: {e}");
                }
                Outcome::Nothing
            }
            Self::Stop(name) if !crate::services::is_running(name) => Outcome::Nothing,
            Self::Stop(name) => match crate::services::stop(name) {
                Ok(()) => Outcome::Stopped,
                // Some say that they could not, and stop anyway: those have to come back too.
                Err(_) if !crate::services::is_running(name) => Outcome::Stopped,
                Err(e) => {
                    log!("stop {name}: {e}");
                    Outcome::Refused
                }
            },
        }
    }
}

/// What the window shows of the mode in use.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Report {
    pub mode: Mode,
    /// The game that is being played, if there is one.
    pub game: String,
    /// The applications that sleep, by their key, and the processes they add up to.
    pub asleep: Vec<String>,
    pub processes: usize,
    /// Bytes that they were using.
    pub freed: u64,
    /// Services that have stopped.
    pub services: Vec<String>,
    pub plan: bool,
    pub card: bool,
    /// How the recording of a problem goes, if there is one.
    pub recording: Option<crate::record::Progress>,
}

/// What has to be undone, kept in case the computer goes off in the middle.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
struct Undo {
    plan: Option<boost::Plan>,
    cards: Option<boost::Before>,
    services: Vec<String>,
    /// Processes that would not wake up on their own, with when each one began.
    asleep: Vec<(u32, i64)>,
}

/// The place for it. Only an administrator writes in the first one, and the second is for trying things out.
pub fn notes() -> (HKEY, &'static str) {
    if cfg!(debug_assertions) { (HKCU, r"SOFTWARE\RustWin Dev\Supervisor") } else { (HKLM, r"SOFTWARE\RustWin\Supervisor") }
}

/// Applications that were found listening to the mouse or to the keys, by their key. It is known for ever: to find out, the
/// mouse has to stop for a moment.
fn listeners() -> BTreeSet<String> {
    let (root, key) = notes();
    reg::string(root, key, "Listeners").and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

fn remember(listeners: &BTreeSet<String>) {
    let (root, key) = notes();
    if let Err(e) = reg::set_string(root, key, "Listeners", &serde_json::to_string(listeners).unwrap_or_default()) {
        log!("who listens: {e}");
    }
}

impl Undo {
    fn load() -> Self {
        let (root, key) = notes();
        reg::string(root, key, "Undo").and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    fn save(&self) {
        let (root, key) = notes();
        let done = if *self == Self::default() { reg::delete_value(root, key, "Undo") } else { reg::set_string(root, key, "Undo", &serde_json::to_string(self).unwrap_or_default()) };
        if let Err(e) = done {
            log!("what to undo: {e}");
        }
    }
}

#[derive(Debug)]
struct About {
    key: String,
    path: String,
    nature: Nature,
}

#[derive(Default)]
pub struct Engine {
    options: Options,
    session: Option<u32>,
    about: HashMap<(u32, i64), About>,
    /// The application of each one, by its key.
    leaders: HashMap<(u32, i64), String>,
    /// When each one was seen for the first time. Those that were there before have no date.
    since: HashMap<(u32, i64), Option<Instant>>,
    held: HashMap<(u32, i64), Held>,
    /// Those that Windows does not let anybody change.
    refused: HashSet<(u32, i64)>,
    /// The memory each one had when it fell asleep.
    slept_with: HashMap<(u32, i64), u64>,
    awake: HashMap<String, Instant>,
    /// Those that listen to the mouse or to the keys: with one of them asleep, Windows waits for it with each movement.
    listeners: BTreeSet<String>,
    doubt: Doubt,
    /// Who is told what came of looking, and the last time that it began.
    tell: Option<Tell>,
    watched: u64,
    /// Services that do not let themselves be stopped. They are asked once.
    stubborn: HashSet<String>,
    /// Windows is closing: nobody sleeps.
    waiting: bool,
    /// What the desktop was told, and which one it was.
    told: (isize, Vec<u32>),
    front: String,
    games: HashSet<(u32, i64)>,
    undo: Undo,
    report: Report,
}

/// What is going on around a process, to decide.
#[derive(Clone, Copy, Debug, Default)]
struct Around {
    has_window: bool,
    in_front: bool,
    /// Used or opened a moment ago.
    recent: bool,
    /// One of its windows is on a screen.
    in_sight: bool,
    plays: bool,
    /// Somebody plays.
    playing: bool,
}

/// What to do with a process right now.
fn decide(options: &Options, key: &str, nature: Nature, around: Around) -> Treatment {
    let wanted = options.treatment(key, nature, around.has_window);
    if nature == Nature::Needed {
        return Treatment::Runs;
    }
    // Something that turned out to be a game, unless the user has said what to do with it.
    if around.plays && options.mode != Mode::Normal && !options.apps.contains_key(key) {
        return Treatment::First;
    }
    match wanted {
        Treatment::Slow | Treatment::Sleeps if around.in_front || around.recent => Treatment::Runs,
        // Without a game, what is seen works.
        Treatment::Sleeps if around.in_sight && !around.playing => Treatment::Runs,
        Treatment::Sleeps if options.wait && !around.playing => Treatment::Runs,
        wanted => wanted,
    }
}

/// The application that each process belongs to: the nearest one above it that has a window or, if none does, the first of
/// all. What Windows or the desktop open does not belong to them.
fn owners(all: &[&Process], about: &HashMap<(u32, i64), About>, with_window: &HashSet<u32>) -> HashMap<(u32, i64), (u32, i64)> {
    let ids: HashMap<u32, &Process> = all.iter().map(|p| (p.pid, *p)).collect();
    let find = |process: &Process| {
        let (mut at, mut owner) = (process, (process.pid, process.created));
        for _ in 0..16 {
            let mine = about.get(&(at.pid, at.created));
            if with_window.contains(&at.pid) && mine.is_some_and(|a| a.nature != Nature::Needed) {
                return (at.pid, at.created);
            }
            // Numbers are used again: a parent cannot be younger than its child.
            let Some(parent) = ids.get(&at.parent).filter(|p| p.created <= at.created && p.pid != at.pid) else { break };
            let id = (parent.pid, parent.created);
            let Some(its) = about.get(&id) else { break };
            match its.nature {
                Nature::Needed if its.key.starts_with("rustwin-") && !OPENERS.contains(&its.key.as_str()) => return id,
                Nature::Needed if SHELLS.contains(&its.key.as_str()) => {}
                Nature::Needed => break,
                _ => owner = id,
            }
            at = parent;
        }
        owner
    };
    all.iter().map(|p| ((p.pid, p.created), find(p))).collect()
}

impl Engine {
    /// Wakes up who another one left asleep. [`Engine::settle`] undoes the rest.
    pub fn recover(tell: Tell) -> Self {
        let fresh = Self { listeners: listeners(), tell: Some(tell), ..Self::default() };
        let left = Undo::load();
        if left != Undo::default() {
            log!("undoing what was left halfway: {left:?}");
            let there: HashSet<(u32, i64)> = system::processes().iter().map(|p| (p.pid, p.created)).collect();
            left.asleep.iter().filter(|p| there.contains(p)).for_each(|p| pace::wake(p.0));
            let undo = Undo { asleep: Vec::new(), ..left };
            undo.save();
            return Self { undo, ..fresh };
        }
        fresh
    }

    pub fn report(&self) -> Report {
        self.report.clone()
    }

    pub fn options(&self) -> Options {
        self.options.clone()
    }

    pub fn is_playing(&self) -> bool {
        !self.games.is_empty()
    }

    /// Whether it has to look at the processes from time to time.
    pub fn is_busy(&self) -> bool {
        !self.waiting && self.options.looks_after_processes()
    }

    /// Changes to a mode, or to what the user has just chosen for the one there is.
    pub fn follow(&mut self, mut options: Options) -> Vec<Job> {
        // Whatever was asked for.
        options.services.retain(|s| !crate::starters::is_needed(s));
        if options.mode != self.options.mode {
            log!("mode: {:?}", options.mode);
            // Everybody begins again.
            self.held.clear();
            self.games.clear();
            self.doubt = Doubt::default();
        }
        if self.since.is_empty() {
            self.since = system::processes().iter().map(|p| ((p.pid, p.created), None)).collect();
        }
        self.options = options;
        let jobs = self.settle();
        self.look();
        jobs
    }

    /// The plan and the cards, as the mode wants them. What is left for the services takes a while: it has to be done
    /// without holding this, or nobody would wake up meanwhile.
    pub fn settle(&mut self) -> Vec<Job> {
        let before = self.undo.clone();
        match (self.options.plan, self.undo.plan.take()) {
            (true, None) => self.undo.plan = boost::raise_plan(),
            (true, plan) => self.undo.plan = plan,
            (false, Some(plan)) => boost::lower_plan(&plan),
            (false, None) => {}
        }
        match (self.options.card, self.undo.cards.take()) {
            (true, None) => self.undo.cards = Some(boost::raise_cards()).filter(|b| !b.is_empty()),
            (true, cards) => self.undo.cards = cards,
            (false, Some(cards)) => boost::lower_cards(&cards),
            (false, None) => {}
        }
        if self.undo != before {
            note!("  power plan: {:?} -> {:?}", before.plan, self.undo.plan);
            note!("  graphics card: {:?} -> {:?}", before.cards, self.undo.cards);
            self.undo.save();
        }
        self.report.plan = self.options.plan;
        self.report.card = self.undo.cards.is_some();
        self.report.mode = self.options.mode;
        let wanted = &self.options.services;
        let back = self.undo.services.iter().filter(|s| !wanted.contains(s)).cloned().map(Job::Start);
        let stop = wanted.iter().filter(|s| !self.undo.services.contains(s) && !self.stubborn.contains(*s)).cloned().map(Job::Stop);
        back.chain(stop).collect()
    }

    /// What became of a job. It is written down each time, in case the next one does not end.
    pub fn note(&mut self, job: Job, outcome: Outcome) {
        match (job, outcome) {
            (Job::Start(name), _) => self.undo.services.retain(|s| *s != name),
            (Job::Stop(name), Outcome::Stopped) => self.undo.services.push(name),
            (Job::Stop(name), Outcome::Refused) => drop(self.stubborn.insert(name)),
            (Job::Stop(_), Outcome::Nothing) => return,
        }
        self.undo.save();
        self.report.services.clone_from(&self.undo.services);
    }

    /// Something else is in front: it wakes up at once, and the one before may sleep in a while.
    pub fn front_changed(&mut self) {
        if !self.is_busy() {
            return;
        }
        match self.leader(window_pid(tasks::real_window(unsafe { GetForegroundWindow() }))) {
            Some(key) if key != self.front => {
                let before = std::mem::replace(&mut self.front, key.clone());
                note!("  in front: {key}, before {before}");
                self.stay(before, self.after_use());
                self.rouse(&key);
            }
            Some(_) => {}
            None => self.look(),
        }
    }

    /// The desktop is about to do something with a window: its application has to be able to answer.
    /// Returns whether it slept.
    pub fn wake(&mut self, pid: u32) -> bool {
        let Some(key) = self.leader(pid).filter(|_| self.is_busy()) else { return false };
        self.stay(key.clone(), AFTER_START);
        self.rouse(&key)
    }

    /// Nobody of an application sleeps for a while.
    fn stay(&mut self, key: String, time: Duration) {
        let until = Instant::now() + time;
        self.awake.entry(key).and_modify(|u| *u = until.max(*u)).or_insert(until);
    }

    /// The application that a process belongs to, as it was the last time.
    fn leader(&self, pid: u32) -> Option<String> {
        self.leaders.iter().find(|((p, _), _)| *p == pid).map(|(_, key)| key.clone())
    }

    /// Wakes up all of an application. Returns whether anybody slept.
    fn rouse(&mut self, key: &str) -> bool {
        let mut woken = false;
        for (id, held) in self.held.iter_mut() {
            if held.now == Treatment::Sleeps && self.leaders.get(id).is_some_and(|k| k == key) {
                held.go(Treatment::Runs, false, false);
                woken = true;
            }
        }
        if woken {
            note!("  wakes up at once: {key}");
            self.tell_desktop();
        }
        woken
    }

    /// The mouse and the keys have been seen with somebody asleep, and whether they were kept waiting.
    pub fn answered(&mut self, time: u64, late: bool) {
        if !late {
            if time == self.watched {
                self.doubt.fine();
            }
            return;
        }
        let (mut wake, mut found) = self.doubt.late();
        if wake.is_empty() {
            // One that had been asleep for a while, then.
            let asleep = self.held.iter().filter(|(_, h)| h.now == Treatment::Sleeps).filter_map(|(id, _)| self.leaders.get(id));
            asleep.for_each(|key| self.doubt.falls_asleep(key));
            (wake, found) = self.doubt.late();
        }
        // Of an application with a single program, the program itself: another time it may be opened by another one.
        let own: BTreeSet<&String> = self.leaders.iter().filter(|(_, lead)| found.as_ref() == Some(lead)).filter_map(|(id, _)| self.about.get(id)).map(|a| &a.key).collect();
        let own = if own.len() == 1 { own.first().map(|k| k.to_string()) } else { None };
        for key in &wake {
            self.rouse(key);
        }
        log!("the mouse or the keys waited for somebody: {} applications wake up", wake.len());
        note!("  the mouse or the keys waited for somebody: {} wake up", wake.join(", "));
        if let Some(key) = found {
            log!("{key} listens to them: it does not sleep any more");
            note!("  {key} listens to them: it does not sleep any more");
            self.listeners.extend(own);
            self.listeners.insert(key);
            remember(&self.listeners);
        }
    }

    /// Who plays needs the computer soon. Otherwise the user goes from one to another, and waking up takes a moment.
    fn after_use(&self) -> Duration {
        if self.games.is_empty() { AFTER_USE_WORKING } else { AFTER_USE }
    }

    fn learn(&mut self, all: &[&Process]) {
        let alive: HashSet<(u32, i64)> = all.iter().map(|p| (p.pid, p.created)).collect();
        self.about.retain(|id, _| alive.contains(id));
        self.since.retain(|id, _| alive.contains(id));
        self.held.retain(|id, _| alive.contains(id));
        self.slept_with.retain(|id, _| alive.contains(id));
        self.refused.retain(|id| alive.contains(id));
        self.games.retain(|id| alive.contains(id));
        for process in all {
            let id = (process.pid, process.created);
            if self.about.contains_key(&id) {
                continue;
            }
            let path = process_path(process.pid).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            let key = tuning::key(&process.name);
            let nature = tuning::nature(&key, &path);
            let is_new = self.since.entry(id).or_insert_with(|| Some(Instant::now())).is_some();
            // Opened by the user, or by another: those of the same application may have to answer.
            if is_new {
                note!("  starts: {key} [{}]", process.pid);
                self.stay(key.clone(), AFTER_START);
            }
            self.about.insert(id, About { key, path, nature });
        }
    }

    /// Looks at everybody, and gives each one its pace.
    pub fn look(&mut self) {
        if !self.is_busy() {
            self.held.clear();
            self.doubt = Doubt::default();
            self.report = Report { mode: self.report.mode, plan: self.report.plan, card: self.report.card, services: std::mem::take(&mut self.report.services), ..Report::default() };
            self.tell_desktop();
            return self.write_down();
        }
        let all = system::processes();
        let me = std::process::id();
        let session = *self.session.get_or_insert_with(|| all.iter().find(|p| p.pid == me).map_or(0, |p| p.session));
        // To try a mode out without touching what the user has open.
        let only = std::env::var("RUSTWIN_ONLY").ok().filter(|_| cfg!(debug_assertions)).unwrap_or_default();
        let mine: Vec<&Process> = all.iter().filter(|p| p.session == session && p.pid != me && p.pid > 4 && p.name.starts_with(&only)).collect();
        self.learn(&mine);
        let windows = tasks::app_windows();
        let with_window: HashSet<u32> = windows.iter().map(|h| window_pid(*h)).collect();
        let screens: Vec<RECT> = monitors().iter().map(|m| m.rect).collect();
        let is_seen = |h: &HWND| !tasks::is_minimized(*h) && visible_frame(*h).is_some_and(|f| screens.iter().any(|s| overlap(&f, s)));
        let in_sight: HashSet<u32> = windows.iter().filter(|h| is_seen(h)).map(|h| window_pid(*h)).collect();
        let family = owners(&mine, &self.about, &with_window);
        self.leaders = family.iter().filter_map(|(id, owner)| Some((*id, self.about.get(owner)?.key.clone()))).collect();
        let seen_keys: HashSet<String> = self.leaders.iter().filter(|((pid, _), _)| in_sight.contains(pid)).map(|(_, key)| key.clone()).collect();
        let front = tasks::real_window(unsafe { GetForegroundWindow() });
        let front_pid = window_pid(front);
        let now = Instant::now();
        self.awake.retain(|_, until| *until > now);
        // Whoever has the mouse on top is about to be used: a click does not reach one that sleeps.
        let at = cursor();
        let holds = |f: RECT| at.x >= f.left && at.x < f.right && at.y >= f.top && at.y < f.bottom;
        let under = windows.iter().find(|h| !tasks::is_minimized(**h) && visible_frame(**h).is_some_and(holds));
        if let Some(key) = under.and_then(|h| self.leader(window_pid(*h))) {
            self.stay(key, AFTER_USE);
        }
        if let Some(key) = self.leader(front_pid).filter(|k| *k != self.front) {
            let before = std::mem::replace(&mut self.front, key);
            self.stay(before, self.after_use());
        }
        for process in &mine {
            let id = (process.pid, process.created);
            let about = &self.about[&id];
            let known = about.nature == Nature::Game && with_window.contains(&process.pid);
            // One that no store has put there is known by filling the screen.
            let fills = process.pid == front_pid && about.nature == Nature::Other && may_be_game(&about.key) && !tasks::is_minimized(front) && fullscreen(front).is_some();
            let told = about.nature == Nature::Other && with_window.contains(&process.pid) && self.options.apps.get(&about.key) == Some(&Treatment::First);
            if (known || fills || told) && self.games.insert(id) {
                let why = if known { "its folder" } else if fills { "it fills the screen" } else { "the user says so" };
                note!("  a game: {} [{}], by {why}", about.key, process.pid);
            }
        }
        let playing = !self.games.is_empty();
        let mut fresh = Vec::new();
        for process in &mine {
            let id = (process.pid, process.created);
            let about = &self.about[&id];
            let lead = &self.about[&family[&id]];
            // Who has something of its own goes on its own, and the others do what their application does.
            let own = about.nature != Nature::Other || self.options.apps.contains_key(&about.key);
            let what = if own { about } else { lead };
            let hosted = lead.nature == Nature::Needed && about.nature == Nature::Other;
            let around = Around {
                has_window: with_window.contains(&process.pid) || with_window.contains(&family[&id].0),
                in_front: lead.key == self.front,
                recent: self.awake.contains_key(&lead.key) || self.awake.contains_key(&about.key),
                in_sight: seen_keys.contains(&lead.key),
                plays: self.games.contains(&id),
                playing,
            };
            let piece = self.options.mode != Mode::Normal && PIECES.contains(&about.key.as_str());
            let (to, most) = match () {
                // The keys, the bar and the windows have to answer however much the game asks for.
                _ if piece => (Treatment::First, true),
                _ if hosted && !around.plays => (Treatment::Runs, false),
                // Not before everything, as the desktop: who listens to the mouse would be left without a turn, and the
                // pointer would wait for it.
                _ => (decide(&self.options, &what.key, what.nature, around), false),
            };
            let sleeps = self.held.get(&id).is_some_and(|h| h.now == Treatment::Sleeps);
            let to = match to {
                Treatment::Sleeps | Treatment::Slow if self.listeners.contains(&lead.key) || self.listeners.contains(&about.key) => if playing { Treatment::First } else { Treatment::Runs },
                Treatment::Sleeps if !sleeps && !self.doubt.allows(&lead.key) => Treatment::Runs,
                to if self.options.without == Some(to) => Treatment::Runs,
                to => to,
            };
            if self.held.get(&id).map_or(Treatment::Runs, |h| h.now) != to && !self.refused.contains(&id) {
                fresh.push((id, to, most, process.memory));
            }
        }
        let mut fell = false;
        for (id, to, most, memory) in fresh {
            if to == Treatment::Sleeps {
                self.slept_with.insert(id, memory);
            }
            let mut held = self.held.remove(&id).or_else(|| Held::new(id.0));
            let (from, begun) = (held.as_ref().map(|h| h.now), Instant::now());
            let done = held.as_mut().is_some_and(|h| h.go(to, most, self.options.memory));
            if crate::record::is_on() {
                let (key, lead) = (&self.about[&id].key, self.leaders.get(&id));
                let of = lead.filter(|l| *l != key).map(|l| format!(" of {l}")).unwrap_or_default();
                let result = if done { "" } else { ", Windows does not let it" };
                crate::record::write(&format!("  {key} [{}]{of}: {:?} -> {to:?}{}{result}, {} MB, {:.1} ms", id.0, from.unwrap_or(Treatment::Runs), if most { " before everybody" } else { "" }, memory >> 20, begun.elapsed().as_secs_f32() * 1000.0));
            }
            if done {
                self.held.extend(held.map(|h| (id, h)));
                if to == Treatment::Sleeps {
                    self.doubt.falls_asleep(self.leaders.get(&id).unwrap_or(&self.about[&id].key));
                    fell = true;
                }
            } else {
                self.refused.insert(id);
            }
        }
        if crate::record::is_on() {
            self.held.iter().filter(|(_, h)| h.now == Treatment::Runs).filter_map(|(id, _)| self.about.get(id)).for_each(|a| note!("  {}: as always again", a.key));
        }
        self.held.retain(|_, h| h.now != Treatment::Runs);
        match self.tell {
            Some(tell) if fell => self.watched = watch::begin(self.doubt.is_about_one(), tell),
            _ => self.doubt.skip(),
        }
        self.sum_up(&mine);
        self.tell_desktop();
        self.write_down();
    }

    fn sum_up(&mut self, all: &[&Process]) {
        let asleep: Vec<&&Process> = all.iter().filter(|p| self.held.get(&(p.pid, p.created)).is_some_and(|h| h.now == Treatment::Sleeps)).collect();
        let mut keys: Vec<String> = asleep.iter().filter_map(|p| self.about.get(&(p.pid, p.created))).map(|a| a.key.clone()).collect();
        keys.sort();
        keys.dedup();
        let freed = asleep.iter().map(|p| self.slept_with.get(&(p.pid, p.created)).map_or(0, |had| had.saturating_sub(p.memory))).sum();
        let game = self.games.iter().filter_map(|id| self.about.get(id)).next().map(|a| file_description(Path::new(&a.path)).unwrap_or_else(|| a.key.trim_end_matches(".exe").to_owned()));
        self.report = Report { game: game.unwrap_or_default(), processes: asleep.len(), asleep: keys, freed, ..std::mem::take(&mut self.report) };
    }

    /// Those that would sleep for ever if this program went.
    fn write_down(&mut self) {
        if pace::wakes_alone() {
            return;
        }
        let mut asleep: Vec<(u32, i64)> = self.held.iter().filter(|(_, h)| h.now == Treatment::Sleeps).map(|(id, _)| *id).collect();
        asleep.sort_unstable();
        if asleep != self.undo.asleep {
            self.undo.asleep = asleep;
            self.undo.save();
        }
    }

    /// The icons of who sleeps go from the bar: they do not answer, and nobody is there.
    fn tell_desktop(&mut self) {
        let Some(desktop) = ipc::find(ipc::DESKTOP_CLASS) else { return };
        let mut asleep: Vec<u32> = self.held.iter().filter(|(_, h)| h.now == Treatment::Sleeps).map(|((pid, _), _)| *pid).collect();
        asleep.sort_unstable();
        let now = (desktop.0 as isize, asleep);
        // One that has just started knows nothing, and nothing is what there is to know.
        if now == self.told || now.1.is_empty() && self.told.1.is_empty() {
            return;
        }
        let data = COPYDATASTRUCT { dwData: ipc::ASLEEP, cbData: size_of_val(&now.1[..]) as u32, lpData: now.1.as_ptr() as *mut _ };
        // It may be busy. The next time it is told again.
        let heard = unsafe { SendMessageTimeoutW(desktop, WM_COPYDATA, WPARAM(0), LPARAM(&raw const data as isize), SMTO_ABORTIFHUNG, 300, None) };
        if heard.0 != 0 {
            self.told = now;
        }
    }

    /// Everybody wakes up and stays awake, or it goes on as it was.
    pub fn wait(&mut self, on: bool) {
        self.waiting = on;
        self.look();
    }

    /// Windows closes, and there is no time. What is left is undone the next time that it starts.
    pub fn leave(&mut self) {
        self.waiting = true;
        self.held.clear();
        if let Some(plan) = self.undo.plan.take() {
            boost::lower_plan(&plan);
            self.undo.save();
        }
    }

    /// Everything goes back to how it was.
    pub fn end(&mut self) -> Vec<Job> {
        self.options = Options::default();
        self.held.clear();
        let jobs = self.settle();
        self.look();
        jobs
    }
}

/// Everything that runs here and what a mode would do with it, for a recording. Without folders, which say who the user is.
pub fn who_is_who(options: &Options) -> Vec<String> {
    let windows: HashSet<u32> = tasks::app_windows().iter().map(|h| window_pid(*h)).collect();
    let mut all: std::collections::BTreeMap<String, (usize, u64, bool, String)> = Default::default();
    let (processes, me) = (system::processes(), std::process::id());
    let session = processes.iter().find(|p| p.pid == me).map_or(0, |p| p.session);
    for process in processes.iter().filter(|p| p.pid > 4) {
        let path = process_path(process.pid).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let (key, mine) = (tuning::key(&process.name), process.session == session);
        let has_window = windows.contains(&process.pid);
        let one = all.entry(key.clone()).or_insert_with(|| {
            let nature = tuning::nature(&key, &path);
            let what = if mine { format!("{nature:?} -> {:?}", options.treatment(&key, nature, has_window)) } else { "of Windows or a service: it is not touched".into() };
            let said = [file_description(Path::new(&path)), rustwin_core::win::file_maker(Path::new(&path))].into_iter().flatten().collect::<Vec<_>>().join(", ");
            (0, 0, false, format!("{what} | {said}"))
        });
        (one.0, one.1, one.2) = (one.0 + 1, one.1 + process.memory, one.2 || has_window);
    }
    all.into_iter().map(|(key, (many, memory, window, what))| format!("    {key} x{many}, {} MB{} | {what}", memory >> 20, if window { ", with a window" } else { "" })).collect()
}

/// Those that were found before to listen to the mouse or to the keys.
pub fn known_listeners() -> String {
    listeners().into_iter().collect::<Vec<_>>().join(", ")
}

/// Whether this program has the permission that all of it needs.
pub fn is_allowed() -> bool {
    is_administrator() || cfg!(debug_assertions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tuning::Chosen;

    fn gaming() -> Options {
        Options::of(Mode::Gaming, &Chosen::default())
    }

    #[test]
    fn while_someone_plays_the_rest_sleeps() {
        let (options, playing) = (gaming(), Around { playing: true, ..Default::default() });
        assert_eq!(decide(&options, "chrome.exe", Nature::Other, playing), Treatment::Sleeps);
        assert_eq!(decide(&options, "discord.exe", Nature::Voice, playing), Treatment::First);
        assert_eq!(decide(&options, "steam.exe", Nature::Helper, playing), Treatment::Runs);
        assert_eq!(decide(&options, "dwm.exe", Nature::Needed, playing), Treatment::Runs);
        // What the user looks at, or has just left, is awake.
        assert_eq!(decide(&options, "chrome.exe", Nature::Other, Around { in_front: true, ..playing }), Treatment::Runs);
        assert_eq!(decide(&options, "chrome.exe", Nature::Other, Around { recent: true, ..playing }), Treatment::Runs);
        // A game that nobody knew.
        assert_eq!(decide(&options, "odd.exe", Nature::Other, Around { plays: true, ..playing }), Treatment::First);
    }

    #[test]
    fn what_an_application_runs_is_of_the_application() {
        let process = |pid: u32, parent: u32, name: &str| Process { pid, parent, created: pid as i64, name: name.into(), ..Default::default() };
        let all = [
            process(1, 0, "rustwin-dock.exe"), process(2, 1, "code.exe"), process(3, 2, "cmd.exe"), process(4, 3, "node.exe"), process(5, 1, "chrome.exe"), process(6, 5, "chrome.exe"),
            process(13, 1, "rustwin-store.exe"), process(14, 13, "winget.exe"), process(15, 14, "installer.exe"),
            process(7, 1, "rustwin-terminal.exe"), process(8, 7, "powershell.exe"), process(9, 8, "claude.exe"), process(10, 2, "browser.exe"), process(11, 99, "tray.exe"), process(12, 11, "helper.exe"),
        ];
        let mine: Vec<&Process> = all.iter().collect();
        let windows = |name: &str| name.starts_with("rustwin") || SHELLS.contains(&name);
        let about = all.iter().map(|p| ((p.pid, p.created), About { key: p.name.clone(), path: String::new(), nature: if windows(&p.name) { Nature::Needed } else { Nature::Other } })).collect();
        let of = owners(&mine, &about, &HashSet::from([2, 5, 7, 10]));
        let owner = |pid: u32| of[&(pid, pid as i64)].0;
        // Through the console in between, and not up to the Dock, which only opened it.
        assert_eq!([owner(2), owner(4), owner(6)], [2, 2, 5]);
        // What runs in the terminal or for the store is of RustWin.
        assert_eq!([owner(9), owner(14), owner(15)], [7, 13, 13]);
        // One with a window of its own goes on its own, and without any the first one leads.
        assert_eq!([owner(10), owner(12)], [10, 11]);
    }

    #[test]
    fn without_a_game_what_is_seen_works() {
        let at_once = Options { wait: false, ..gaming() };
        let seen = Around { in_sight: true, ..Default::default() };
        assert_eq!(decide(&at_once, "chrome.exe", Nature::Other, seen), Treatment::Runs);
        assert_eq!(decide(&at_once, "chrome.exe", Nature::Other, Around { playing: true, ..seen }), Treatment::Sleeps);
    }

    #[test]
    fn without_a_game_nobody_sleeps() {
        assert_eq!(decide(&gaming(), "chrome.exe", Nature::Other, Around::default()), Treatment::Runs);
        let at_once = Options { wait: false, ..gaming() };
        assert_eq!(decide(&at_once, "chrome.exe", Nature::Other, Around::default()), Treatment::Sleeps);
        // What the user has said counts more than what it looks like.
        let mut told = gaming();
        told.apps.insert("odd.exe".into(), Treatment::Slow);
        assert_eq!(decide(&told, "odd.exe", Nature::Other, Around { plays: true, playing: true, ..Default::default() }), Treatment::Slow);
    }
}
