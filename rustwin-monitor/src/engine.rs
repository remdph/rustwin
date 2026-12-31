//! Carries out a mode: looks at who is in front, who is playing and who has just arrived, and gives each process its pace.

use crate::boost;
use crate::pace::{self, Held};
use crate::system::{self, Process};
use crate::tuning::{self, Mode, Nature, Options, Treatment, may_be_game};
use rustwin_core::reg::{self, HKCU, HKEY, HKLM};
use rustwin_core::win::{file_description, fullscreen, is_administrator, process_path, window_pid};
use rustwin_core::{log, tasks};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

/// How long one stays awake after the user leaves it, and after it starts.
const AFTER_USE: Duration = Duration::from_secs(8);
const AFTER_START: Duration = Duration::from_secs(20);

/// They work for the program that opened them, and do whatever it does.
const PARTS: [&str; 5] = ["msedgewebview2.exe", "crashpad_handler.exe", "cefsharp.browsersubprocess.exe", "qtwebengineprocess.exe", "openconsole.exe"];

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
    /// When each one was seen for the first time. Those that were there before have no date.
    since: HashMap<(u32, i64), Option<Instant>>,
    held: HashMap<(u32, i64), Held>,
    /// Those that Windows does not let anybody change.
    refused: HashSet<(u32, i64)>,
    /// The memory each one had when it fell asleep.
    slept_with: HashMap<(u32, i64), u64>,
    awake: HashMap<String, Instant>,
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
        Treatment::Sleeps if options.wait && !around.playing => Treatment::Runs,
        wanted => wanted,
    }
}

impl Engine {
    /// Undoes what another one left halfway.
    pub fn recover() -> Self {
        let left = Undo::load();
        if left != Undo::default() {
            log!("undoing what was left halfway: {left:?}");
            let there: HashSet<(u32, i64)> = system::processes().iter().map(|p| (p.pid, p.created)).collect();
            left.asleep.iter().filter(|p| there.contains(p)).for_each(|p| pace::wake(p.0));
            let mut engine = Self { undo: Undo { asleep: Vec::new(), ..left }, ..Self::default() };
            engine.settle();
            return engine;
        }
        Self::default()
    }

    pub fn report(&self) -> Report {
        self.report.clone()
    }

    /// Whether it has to look at the processes from time to time.
    pub fn is_busy(&self) -> bool {
        self.options.looks_after_processes()
    }

    /// Changes to a mode, or to what the user has just chosen for the one there is.
    pub fn follow(&mut self, mut options: Options) {
        // Whatever was asked for.
        options.services.retain(|s| !crate::starters::is_needed(s));
        if options.mode != self.options.mode {
            log!("mode: {:?}", options.mode);
            // Everybody begins again.
            self.held.clear();
            self.games.clear();
        }
        if self.since.is_empty() {
            self.since = system::processes().iter().map(|p| ((p.pid, p.created), None)).collect();
        }
        self.options = options;
        self.settle();
        self.look();
    }

    /// The plan, the cards and the services, as the mode wants them.
    fn settle(&mut self) {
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
        // Written before the services, which take a while.
        if self.undo != before {
            self.undo.save();
        }
        let wanted = &self.options.services;
        let (stay, come_back): (Vec<String>, Vec<String>) = self.undo.services.drain(..).partition(|s| wanted.contains(s));
        for name in &come_back {
            if let Err(e) = crate::services::start(name) {
                log!("start {name}: {e}");
            }
        }
        let new: Vec<String> = wanted.iter().filter(|s| !stay.contains(s) && crate::services::is_running(s)).cloned().collect();
        self.undo.services = stay;
        for name in new {
            match crate::services::stop(&name) {
                Ok(()) => self.undo.services.push(name),
                Err(e) => log!("stop {name}: {e}"),
            }
        }
        if self.undo != before {
            self.undo.save();
        }
        self.report.plan = self.options.plan;
        self.report.card = self.undo.cards.is_some();
        self.report.services.clone_from(&self.undo.services);
        self.report.mode = self.options.mode;
    }

    /// Something else is in front: it wakes up at once, and the one before may sleep in a while.
    pub fn front_changed(&mut self) {
        if !self.is_busy() {
            return;
        }
        let pid = window_pid(unsafe { GetForegroundWindow() });
        let key = self.about.iter().find(|((p, _), _)| *p == pid).map(|(_, a)| a.key.clone());
        match key {
            Some(key) if key != self.front => {
                self.awake.insert(std::mem::replace(&mut self.front, key.clone()), Instant::now() + AFTER_USE);
                let mut woken = false;
                for (id, held) in self.held.iter_mut() {
                    if held.now == Treatment::Sleeps && self.about.get(id).is_some_and(|a| a.key == key) {
                        held.go(Treatment::Runs, false, false);
                        woken = true;
                    }
                }
                if woken {
                    self.look();
                }
            }
            Some(_) => {}
            None => self.look(),
        }
    }

    fn learn(&mut self, all: &[&Process]) {
        let alive: HashSet<(u32, i64)> = all.iter().map(|p| (p.pid, p.created)).collect();
        self.about.retain(|id, _| alive.contains(id));
        self.since.retain(|id, _| alive.contains(id));
        self.held.retain(|id, _| alive.contains(id));
        self.slept_with.retain(|id, _| alive.contains(id));
        self.refused.retain(|id| alive.contains(id));
        self.games.retain(|id| alive.contains(id));
        let ids: HashMap<u32, &Process> = all.iter().map(|p| (p.pid, *p)).collect();
        for process in all {
            let id = (process.pid, process.created);
            if self.about.contains_key(&id) {
                continue;
            }
            let path_of = |p: &Process| process_path(p.pid).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            // A part does what its application does.
            let mut owner = *process;
            for _ in 0..6 {
                match ids.get(&owner.parent) {
                    Some(parent) if PARTS.contains(&tuning::key(&owner.name).as_str()) && parent.created <= owner.created => owner = parent,
                    _ => break,
                }
            }
            let (key, path) = (tuning::key(&owner.name), path_of(owner));
            let nature = tuning::nature(&key, &path);
            let first = self.since.entry(id).or_insert_with(|| Some(Instant::now()));
            // Opened by the user, or by another: those of the same application may have to answer.
            if first.is_some() {
                self.awake.insert(key.clone(), Instant::now() + AFTER_START);
            }
            self.about.insert(id, About { key, path, nature });
        }
    }

    /// Looks at everybody, and gives each one its pace.
    pub fn look(&mut self) {
        if !self.is_busy() {
            self.held.clear();
            self.report = Report { mode: self.report.mode, plan: self.report.plan, card: self.report.card, services: std::mem::take(&mut self.report.services), ..Report::default() };
            return self.write_down();
        }
        let all = system::processes();
        let me = std::process::id();
        let session = *self.session.get_or_insert_with(|| all.iter().find(|p| p.pid == me).map_or(0, |p| p.session));
        let mine: Vec<&Process> = all.iter().filter(|p| p.session == session && p.pid != me && p.pid > 4).collect();
        self.learn(&mine);
        let windows = tasks::app_windows();
        let with_window: HashSet<u32> = windows.iter().map(|h| window_pid(*h)).collect();
        let front = unsafe { GetForegroundWindow() };
        let front_pid = window_pid(front);
        let now = Instant::now();
        self.awake.retain(|_, until| *until > now);
        for process in &mine {
            let id = (process.pid, process.created);
            let about = &self.about[&id];
            if process.pid == front_pid && about.key != self.front {
                let before = std::mem::replace(&mut self.front, about.key.clone());
                self.awake.insert(before, now + AFTER_USE);
            }
            let known = about.nature == Nature::Game && with_window.contains(&process.pid);
            // One that no store has put there is known by filling the screen.
            let fills = process.pid == front_pid && about.nature == Nature::Other && may_be_game(&about.key) && !tasks::is_minimized(front) && fullscreen(front).is_some();
            let told = about.nature == Nature::Other && with_window.contains(&process.pid) && self.options.apps.get(&about.key) == Some(&Treatment::First);
            if known || fills || told {
                self.games.insert(id);
            }
        }
        let playing = !self.games.is_empty();
        let mut fresh = Vec::new();
        for process in &mine {
            let id = (process.pid, process.created);
            let about = &self.about[&id];
            let around = Around {
                has_window: with_window.contains(&process.pid),
                in_front: about.key == self.front,
                recent: self.awake.contains_key(&about.key),
                plays: self.games.contains(&id),
                playing,
            };
            let to = decide(&self.options, &about.key, about.nature, around);
            if self.held.get(&id).map_or(Treatment::Runs, |h| h.now) != to && !self.refused.contains(&id) {
                fresh.push((id, to, around.plays, process.memory));
            }
        }
        for (id, to, plays, memory) in fresh {
            if to == Treatment::Sleeps {
                self.slept_with.insert(id, memory);
            }
            let mut held = self.held.remove(&id).or_else(|| Held::new(id.0));
            if held.as_mut().is_some_and(|h| h.go(to, plays, self.options.memory)) {
                self.held.extend(held.map(|h| (id, h)));
            } else {
                self.refused.insert(id);
            }
        }
        self.held.retain(|_, h| h.now != Treatment::Runs);
        self.tell(&mine);
        self.write_down();
    }

    fn tell(&mut self, all: &[&Process]) {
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

    /// Everything goes back to how it was.
    pub fn end(&mut self) {
        self.options = Options::default();
        self.held.clear();
        self.settle();
        self.look();
    }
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
