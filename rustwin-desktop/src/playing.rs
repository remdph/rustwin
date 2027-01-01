//! What other programs are playing, and the orders for them: the multimedia keys, and the buttons of the sound panel.
//!
//! Windows knows who plays what, but it is the shell who takes the keys to them, and that is RustWin.
//!
//! It works in a thread of its own: each order goes to another program, which may take its time or not answer at all.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use rustwin_core::gfx::{self, Pixels};
use rustwin_core::log;
use rustwin_core::shell::images::app_icon;
use rustwin_core::tasks::apps_folder;
use windows::Foundation::{AsyncStatus, IAsyncOperation};
use windows::Media::Control::*;
use windows::Storage::Streams::DataReader;
use windows::Win32::Foundation::{HWND, RPC_E_TIMEOUT};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY};
use windows::core::{HSTRING, Interface, Result, RuntimeType};

/// How often it looks at what is playing while somebody sees it, and right after an order.
const LOOK: Duration = Duration::from_millis(500);
const HURRY: Duration = Duration::from_millis(90);
/// How long a program has to answer.
const PATIENCE: Duration = Duration::from_secs(2);
/// A key that is held down is pressed only once.
const HELD: Duration = Duration::from_millis(250);
/// The most that are shown, and the largest cover that is read.
pub const MOST: usize = 3;
const LARGEST: u64 = 12 << 20;
/// The side of the covers, in pixels.
const SIDE: u32 = 160;
/// Times that a cover is read again: some programs give it after the title.
const TRIES: u32 = 8;
/// Windows counts the time in tenths of a microsecond.
pub const SECOND: i64 = 10_000_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Order {
    Toggle,
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    /// To a moment, as Windows counts it.
    Seek(i64),
}

/// Who plays: a program, and which of the things that it has.
pub type Player = (String, usize);

/// How far it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    pub start: i64,
    pub end: i64,
    /// Where it was, and when.
    at: i64,
    when: i64,
    rate: f64,
}

impl Progress {
    /// The same when it was taken to a moment. Many programs take seconds to say that they are there.
    fn after(self, to: i64, when: i64) -> Self {
        if self.when > when { self } else { Self { at: to, when, ..self } }
    }

    /// Where it is now. Programs only tell it from time to time.
    pub fn now(&self, playing: bool, now: i64) -> i64 {
        let since = if playing && self.when > 0 { ((now - self.when).max(0) as f64 * self.rate) as i64 } else { 0 };
        (self.at + since).clamp(self.start, self.end)
    }
}

#[derive(Clone)]
pub struct Song {
    pub player: Player,
    /// The name of the program.
    pub app: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub can_switch: bool,
    pub can_next: bool,
    pub can_previous: bool,
    pub can_seek: bool,
    pub progress: Option<Progress>,
    /// Its cover, or the icon of the program, and a number that changes with it.
    pub look: Option<(u64, Arc<Pixels>)>,
    /// Whether it is its cover.
    pub has_cover: bool,
}

impl Song {
    #[cfg(test)]
    pub fn sample(name: &str) -> Self {
        Self {
            player: (name.to_owned(), 0),
            app: String::new(),
            title: name.to_owned(),
            artist: String::new(),
            playing: false,
            can_switch: false,
            can_next: false,
            can_previous: false,
            can_seek: false,
            progress: None,
            look: None,
            has_cover: false,
        }
    }
}

impl PartialEq for Song {
    /// Whether they are seen alike. The cover is known by its number.
    fn eq(&self, other: &Self) -> bool {
        let all = |s: &Self| (s.player.clone(), s.title.clone(), s.artist.clone(), s.playing, [s.can_switch, s.can_next, s.can_previous, s.can_seek, s.has_cover], s.progress);
        all(self) == all(other) && self.look.as_ref().map(|l| l.0) == other.look.as_ref().map(|l| l.0)
    }
}

enum Ask {
    /// Somebody begins to look, or stops.
    Look(bool),
    /// `None` is for the one that the keys are for.
    Do(Option<Player>, Order),
}

#[derive(Default)]
pub struct Playing {
    ask: Mutex<Option<Sender<Ask>>>,
    seen: Arc<Mutex<Option<Vec<Song>>>>,
    /// The last key, and when.
    last: Mutex<Option<(Order, Instant)>>,
}

impl Playing {
    fn ask(&self, what: Ask) {
        let mut ask = self.ask.lock().unwrap();
        // The thread is there from the first time that it is needed.
        let ask = ask.get_or_insert_with(|| {
            let (ask, orders) = channel();
            let seen = self.seen.clone();
            std::thread::spawn(move || work(&orders, &seen));
            ask
        });
        let _ = ask.send(what);
    }

    /// A multimedia key.
    pub fn key(&self, order: Order) {
        let (now, mut last) = (Instant::now(), self.last.lock().unwrap());
        let held = last.replace((order, now)).is_some_and(|(before, when)| before == order && now - when < HELD);
        if !held {
            self.ask(Ask::Do(None, order));
        }
    }

    pub fn order(&self, player: &Player, order: Order) {
        self.ask(Ask::Do(Some(player.clone()), order));
    }

    /// What is playing is looked at from now on, until [`Self::leave`]. It waits a little for the first look, which nearly
    /// always is there at once.
    pub fn look(&self) {
        self.seen.lock().unwrap().take();
        self.ask(Ask::Look(true));
        let begun = Instant::now();
        while self.seen.lock().unwrap().is_none() && begun.elapsed() < Duration::from_millis(150) {
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    pub fn leave(&self) {
        self.ask(Ask::Look(false));
    }

    pub fn songs(&self) -> Vec<Song> {
        self.seen.lock().unwrap().clone().unwrap_or_default()
    }
}

/// The time of now, as programs tell it.
pub fn now() -> i64 {
    let t = unsafe { GetSystemTimeAsFileTime() };
    ((t.dwHighDateTime as i64) << 32) | t.dwLowDateTime as i64
}

/// Which one the keys are for: the one that is heard. When there is none, the one that Windows says.
fn choose(current: Option<usize>, playing: &[bool]) -> Option<usize> {
    let is_heard = |i: &usize| playing.get(*i) == Some(&true);
    current.filter(is_heard).or_else(|| playing.iter().position(|p| *p)).or(current).or(if playing.is_empty() { None } else { Some(0) })
}

/// Waits for another program, but not for ever.
fn wait<T: RuntimeType + 'static>(asked: IAsyncOperation<T>) -> Result<T> {
    let begun = Instant::now();
    while asked.Status()? == AsyncStatus::Started {
        if begun.elapsed() > PATIENCE {
            let _ = asked.Cancel();
            return Err(RPC_E_TIMEOUT.into());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    asked.GetResults()
}

type Session = GlobalSystemMediaTransportControlsSession;
type Manager = GlobalSystemMediaTransportControlsSessionManager;

/// The ones there are, the one that Windows puts before the others first.
fn sessions(manager: &Manager) -> Result<Vec<(Player, Session)>> {
    let mut times: HashMap<String, usize> = HashMap::new();
    let mut all: Vec<(Player, Session)> = Vec::new();
    for session in &manager.GetSessions()? {
        let owner = session.SourceAppUserModelId()?.to_string_lossy();
        let nth = times.entry(owner.clone()).or_default();
        all.push(((owner, *nth), session));
        *nth += 1;
    }
    // Each time it may be another object for the same one.
    if let Ok(current) = manager.GetCurrentSession()
        && let Ok(owner) = current.SourceAppUserModelId()
        && let Some(at) = all.iter().position(|(_, s)| *s == current).or_else(|| all.iter().position(|((name, _), _)| owner == name.as_str()))
    {
        let first = all.remove(at);
        all.insert(0, first);
    }
    Ok(all)
}

fn is_playing(session: &Session) -> bool {
    session.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|s| s == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
}

fn obey(manager: &Manager, player: Option<&Player>, order: Order) -> Result<()> {
    let all = sessions(manager)?;
    let chosen = match player {
        Some(player) => all.iter().position(|(p, _)| p == player),
        None => choose(if all.is_empty() { None } else { Some(0) }, &all.iter().map(|(_, s)| is_playing(s)).collect::<Vec<_>>()),
    };
    let Some((_, session)) = chosen.and_then(|i| all.get(i)) else { return Ok(()) };
    let can = session.GetPlaybackInfo()?.Controls()?;
    let asked = match order {
        // Some only know how to do one thing or the other.
        Order::Toggle if is_playing(session) && can.IsPauseEnabled()? => session.TryPauseAsync(),
        Order::Toggle if !is_playing(session) && can.IsPlayEnabled()? => session.TryPlayAsync(),
        Order::Toggle => session.TryTogglePlayPauseAsync(),
        Order::Play => session.TryPlayAsync(),
        Order::Stop if can.IsStopEnabled()? => session.TryStopAsync(),
        Order::Pause | Order::Stop => session.TryPauseAsync(),
        Order::Next => session.TrySkipNextAsync(),
        Order::Previous => session.TrySkipPreviousAsync(),
        Order::Seek(to) => session.TryChangePlaybackPositionAsync(to),
    }?;
    if !wait(asked)? {
        log!("playing: {order:?} was not taken");
    }
    Ok(())
}

/// What is known of a program that plays, to not ask for it each time.
#[derive(Default)]
struct Known {
    name: String,
    icon: Option<(u64, Arc<Pixels>)>,
    /// What was playing when the cover was read, and how many times it has been.
    song: (String, String, String),
    tries: u32,
    cover: Option<(u64, Arc<Pixels>)>,
    /// Where it was taken, and when, until the program says where it is.
    sought: Option<(i64, i64)>,
}

fn number(data: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    data.hash(&mut hasher);
    hasher.finish()
}

/// The name and the icon of a program. Both are of the part of Windows that wants a thread where COM lives alone.
fn introduce(owner: &str) -> Known {
    let owner = owner.to_owned();
    let found = std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let place = apps_folder(&owner);
        let name = || -> Result<String> {
            unsafe {
                let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(place.as_str()), None)?;
                let text = item.GetDisplayName(SIGDN_NORMALDISPLAY)?;
                let name = text.to_string().unwrap_or_default();
                CoTaskMemFree(Some(text.0.cast()));
                Ok(name)
            }
        };
        // Those that are not in the list of applications are called as their file.
        let name = name().ok().filter(|n| !n.is_empty()).unwrap_or_else(|| {
            let file = owner.rsplit(['\\', '/']).next().unwrap_or_default();
            file.strip_suffix(".exe").unwrap_or(file).to_owned()
        });
        let icon = gfx::wic_factory().and_then(|wic| app_icon(&wic, &place, &owner, HWND::default(), 64)).ok();
        (name, icon)
    });
    let (name, icon) = found.join().unwrap_or_default();
    Known { name, icon: icon.map(|p| (number(&p.data), Arc::new(p))), ..Known::default() }
}

/// The file of the cover, as the program gives it.
fn cover(about: &GlobalSystemMediaTransportControlsSessionMediaProperties) -> Result<Vec<u8>> {
    let stream = wait(about.Thumbnail()?.OpenReadAsync()?)?;
    let size = stream.Size()?.min(LARGEST);
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    let read = wait(reader.LoadAsync(size as u32)?.cast::<IAsyncOperation<u32>>()?)?;
    let mut data = vec![0; read as usize];
    reader.ReadBytes(&mut data)?;
    Ok(data)
}

fn describe(player: &Player, session: &Session, known: &mut Known) -> Result<Song> {
    let (info, about) = (session.GetPlaybackInfo()?, wait(session.TryGetMediaPropertiesAsync()?)?);
    let can = info.Controls()?;
    let text = |t: Result<HSTRING>| t.map(|t| t.to_string_lossy().trim().to_owned()).unwrap_or_default();
    let (title, album) = (text(about.Title()), text(about.AlbumTitle()));
    let artist = Some(text(about.Artist())).filter(|a| !a.is_empty()).unwrap_or_else(|| text(about.AlbumArtist()));
    let song = (title.clone(), artist.clone(), album);
    if known.song != song {
        // The cover of before stays until there is another one, or it is clear that there is none.
        (known.song, known.tries, known.sought) = (song, 0, None);
    }
    if known.tries < TRIES {
        known.tries += 1;
        match cover(&about).ok().filter(|data| !data.is_empty()) {
            Some(data) => {
                let sign = number(&data);
                if known.cover.as_ref().is_none_or(|(before, _)| *before != sign) {
                    let pixels = gfx::wic_factory().and_then(|wic| gfx::pixels_from_file(&wic, &data, SIDE));
                    known.cover = pixels.ok().map(|p| (sign, Arc::new(p)));
                }
            }
            None if known.tries >= 3 => known.cover = None,
            None => {}
        }
    }
    let mut progress = session.GetTimelineProperties().ok().and_then(|t| {
        let (start, end) = (t.StartTime().ok()?.duration, t.EndTime().ok()?.duration);
        let rate = info.PlaybackRate().and_then(|r| r.Value()).unwrap_or(1.0);
        // What is live has no end.
        (end - start >= SECOND).then_some(Progress { start, end, at: t.Position().ok()?.duration, when: t.LastUpdatedTime().ok()?.universal_time, rate })
    });
    if let (Some(progress), Some((to, when))) = (&mut progress, known.sought) {
        *progress = progress.after(to, when);
    }
    let yes = |can: Result<bool>| can.unwrap_or(false);
    Ok(Song {
        player: player.clone(),
        app: known.name.clone(),
        title,
        artist,
        playing: info.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing,
        can_switch: yes(can.IsPlayEnabled()) || yes(can.IsPauseEnabled()) || yes(can.IsPlayPauseToggleEnabled()),
        can_next: yes(can.IsNextEnabled()),
        can_previous: yes(can.IsPreviousEnabled()),
        can_seek: yes(can.IsPlaybackPositionEnabled()),
        progress,
        look: known.cover.clone().or_else(|| known.icon.clone()),
        has_cover: known.cover.is_some(),
    })
}

/// Until nobody asks for anything.
fn work(orders: &Receiver<Ask>, seen: &Mutex<Option<Vec<Song>>>) {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut manager: Option<Manager> = None;
    let mut known: HashMap<Player, Known> = HashMap::new();
    let (mut looking, mut hurry) = (false, 0);
    loop {
        let ask = if looking {
            match orders.recv_timeout(if hurry > 0 { HURRY } else { LOOK }) {
                Ok(ask) => Some(ask),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match orders.recv() {
                Ok(ask) => Some(ask),
                Err(_) => return,
            }
        };
        hurry = (hurry - 1).max(0);
        if manager.is_none() {
            manager = Manager::RequestAsync().and_then(wait).inspect_err(|e| log!("playing: {e}")).ok();
        }
        let mut done = Ok(());
        match ask {
            Some(Ask::Look(on)) => looking = on,
            Some(Ask::Do(player, order)) => {
                if let Some(manager) = &manager {
                    done = obey(manager, player.as_ref(), order);
                }
                if let (Order::Seek(to), Some(known)) = (order, player.and_then(|p| known.get_mut(&p))) {
                    known.sought = Some((to, now()));
                }
                hurry = 6;
            }
            None => {}
        }
        if looking {
            let all = manager.as_ref().map_or(Ok(Vec::new()), sessions);
            let songs = all.as_ref().map_or(Vec::new(), |all| {
                known.retain(|player, _| all.iter().any(|(p, _)| p == player));
                let describe = |(player, session): &(Player, Session)| describe(player, session, known.entry(player.clone()).or_insert_with(|| introduce(&player.0))).ok();
                all.iter().filter_map(describe).take(MOST).collect()
            });
            seen.lock().unwrap().replace(songs);
            done = done.and(all.map(|_| ()));
        }
        if let Err(e) = done {
            // The service may have started again, and then this one is for nothing.
            log!("playing: {e}");
            manager = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_for_what_is_heard() {
        assert_eq!(choose(None, &[]), None);
        assert_eq!(choose(Some(0), &[false, false]), Some(0));
        // Windows says one that is paused, and another one is playing.
        assert_eq!(choose(Some(0), &[false, true]), Some(1));
        assert_eq!(choose(Some(1), &[true, true]), Some(1));
        assert_eq!(choose(None, &[false, false]), Some(0));
    }

    #[test]
    fn time_goes_on_between_two_looks() {
        let p = Progress { start: 0, end: 100 * SECOND, at: 10 * SECOND, when: 1000, rate: 1.0 };
        assert_eq!(p.now(true, 1000 + 5 * SECOND), 15 * SECOND);
        assert_eq!(p.now(false, 1000 + 5 * SECOND), 10 * SECOND);
        // Never beyond its end, nor back because of a clock that is set again.
        assert_eq!(p.now(true, 1000 + 500 * SECOND), 100 * SECOND);
        assert_eq!(p.now(true, 0), 10 * SECOND);
        // There are programs that do not say when it was.
        assert_eq!(Progress { when: 0, ..p }.now(true, 9999 * SECOND), 10 * SECOND);
        assert_eq!(Progress { rate: 2.0, ..p }.now(true, 1000 + 5 * SECOND), 20 * SECOND);
        // The user has taken it to another moment, and the program still says the one of before.
        let taken = p.after(50 * SECOND, 1000 + SECOND);
        assert_eq!(taken.now(true, 1000 + 3 * SECOND), 52 * SECOND);
        assert_eq!(p.after(50 * SECOND, 500), p);
    }

    #[test]
    fn a_key_that_is_held_counts_once() {
        let playing = Playing::default();
        let (ask, orders) = channel();
        playing.ask.lock().unwrap().replace(ask);
        (0..5).for_each(|_| playing.key(Order::Next));
        playing.key(Order::Previous);
        let all: Vec<Order> = orders.try_iter().filter_map(|a| if let Ask::Do(None, o) = a { Some(o) } else { None }).collect();
        assert_eq!(all, [Order::Next, Order::Previous]);
    }

    /// With a player of the one who tries it, whose titles begin with "Trial". It gives no orders to any other.
    #[test]
    #[ignore = "needs a player"]
    fn a_real_player() {
        let playing = Playing::default();
        playing.look();
        let mine = || playing.songs().into_iter().find(|s| s.title.starts_with("Trial"));
        let show = |what: &str| {
            std::thread::sleep(Duration::from_millis(900));
            let s = mine().expect("the player is not there");
            let at = s.progress.map(|p| p.now(s.playing, now()) as f64 / SECOND as f64);
            println!("{what}: {} / {} / {} playing={} at={at:?} can={:?} cover={:?}", s.title, s.artist, s.app, s.playing, [s.can_switch, s.can_previous, s.can_next, s.can_seek], s.look.as_ref().map(|(_, p)| (p.width, p.height, s.has_cover)));
            s
        };
        let first = show("begins");
        let player = first.player.clone();
        playing.order(&player, Order::Next);
        assert_ne!(show("next").title, first.title);
        playing.order(&player, Order::Previous);
        assert_eq!(show("previous").title, first.title);
        playing.order(&player, Order::Seek(20 * SECOND));
        assert!(show("to 20 s").progress.unwrap().now(true, now()) >= 20 * SECOND);
        playing.order(&player, Order::Toggle);
        assert!(!show("paused").playing);
        playing.order(&player, Order::Toggle);
        assert!(show("goes on").playing);
        // The key goes to the one that is heard, when no other is.
        if playing.songs().iter().all(|s| s.player == player || !s.playing) {
            playing.key(Order::Next);
            assert_ne!(show("key: next").title, first.title);
            playing.key(Order::Toggle);
            assert!(!show("key: paused").playing);
        }
        println!("first of all: {}", playing.songs()[0].player == player);
    }
}
