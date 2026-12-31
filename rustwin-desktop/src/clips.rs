//! What has been copied, to take back something older than the last thing.
//!
//! It is only in memory, and goes with RustWin. What a program marks as private, as those that keep passwords do, is not
//! even read.
//!
//! It works in a thread of its own: a program may take its time to give what it copied, and the bar cannot wait for it.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use rustwin_core::clipboard::{self, Open};
use rustwin_core::gfx::{self, Pixels};
use rustwin_core::log;
use rustwin_core::notices::now;
use rustwin_core::win::*;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Imaging::IWICImagingFactory;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::DataExchange::{AddClipboardFormatListener, GetClipboardSequenceNumber, RemoveClipboardFormatListener};
use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

const CLASS: PCWSTR = w!("RustWin.Clips");

/// The last thing, and twenty steps back.
const MOST: usize = 21;
/// How many bytes all of them can take: enough for that many pictures of a large screen.
const ROOM: usize = 512 << 20;
/// What is larger is left alone: a text, a way of writing it with its format, and a picture as programs give it.
const LONGEST: usize = 16 << 20;
const RICHEST: usize = 2 << 20;
const LARGEST: usize = 300 << 20;
/// The side of the small pictures, in pixels.
const SMALL: u32 = 360;

const ORDER_PUT: u32 = WM_APP + 1;
const ORDER_EMPTY: u32 = WM_APP + 2;
const TIMER_LOOK: usize = 1;
/// Some programs copy in several goes.
const SETTLED: u32 = 60;
const AGAIN: u32 = 500;

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Text(String),
    /// A PNG file, with its size in pixels.
    Picture { png: Vec<u8>, size: (u32, u32) },
    Files(Vec<String>),
}

/// The same thing in the formats of some programs.
type Rich = Vec<(u32, Vec<u8>)>;

pub struct Clip {
    pub id: u64,
    pub when: i64,
    pub what: What,
    /// The same text with its format, for the programs that know it.
    rich: Rich,
    /// How it looks, in small.
    pub look: Option<Pixels>,
}

impl Clip {
    #[cfg(test)]
    pub fn sample(what: What) -> Self {
        Self { id: 1, when: 0, what, rich: Vec::new(), look: None }
    }

    fn weight(&self) -> usize {
        let what = match &self.what {
            What::Text(text) => text.len(),
            What::Picture { png, .. } => png.len(),
            What::Files(files) => files.iter().map(String::len).sum(),
        };
        what + self.rich.iter().map(|(_, data)| data.len()).sum::<usize>() + self.look.as_ref().map_or(0, |p| p.data.len())
    }
}

/// The last one first.
#[derive(Default)]
struct History {
    all: Vec<Arc<Clip>>,
    last_id: u64,
    /// The one that is in the clipboard now.
    current: Option<u64>,
}

impl History {
    /// The same thing twice is only there once.
    fn add(&mut self, what: What, rich: Rich, look: Option<Pixels>, when: i64) {
        self.all.retain(|c| c.what != what);
        self.last_id += 1;
        self.current = Some(self.last_id);
        self.all.insert(0, Arc::new(Clip { id: self.last_id, when, what, rich, look }));
        let mut room = ROOM;
        let mut kept = 0;
        self.all.retain(|c| {
            kept += 1;
            let fits = c.weight() <= room;
            room = room.saturating_sub(c.weight());
            kept == 1 || kept <= MOST && fits
        });
    }

    fn get(&self, id: u64) -> Option<Arc<Clip>> {
        self.all.iter().find(|c| c.id == id).cloned()
    }

    /// It is in the clipboard again.
    fn raise(&mut self, id: u64) {
        if let Some(at) = self.all.iter().position(|c| c.id == id) {
            let clip = self.all.remove(at);
            self.all.insert(0, clip);
            self.current = Some(id);
        }
    }

    /// Returns whether it was the one in the clipboard.
    fn remove(&mut self, id: u64) -> bool {
        self.all.retain(|c| c.id != id);
        self.current.take_if(|c| *c == id).is_some()
    }
}

struct Listener {
    history: Arc<Mutex<History>>,
    window: isize,
}

#[derive(Default)]
pub struct Clips {
    now: RefCell<Option<Listener>>,
}

impl Clips {
    /// Begins to look at what is copied, or stops and forgets it all. `message` arrives at `window` when something changes.
    pub fn follow(&self, on: bool, window: HWND, message: u32) {
        if on == self.now.borrow().is_some() {
            return;
        }
        if !on {
            self.order(WM_CLOSE, 0);
            drop(self.now.take());
            return;
        }
        let history = Arc::<Mutex<History>>::default();
        let (ready, answer) = channel();
        let (theirs, teller) = (history.clone(), (window.0 as isize, message));
        std::thread::spawn(move || listen(theirs, teller, ready));
        match answer.recv() {
            Ok(window) => drop(self.now.replace(Some(Listener { history, window }))),
            Err(_) => log!("clipboard: nobody listens"),
        }
    }

    fn order(&self, order: u32, id: u64) {
        if let Some(now) = &*self.now.borrow() {
            let _ = unsafe { PostMessageW(Some(HWND(now.window as *mut _)), order, WPARAM(id as usize), LPARAM(0)) };
        }
    }

    /// Everything there is, the last thing first, and which one is in the clipboard.
    pub fn all(&self) -> (Vec<Arc<Clip>>, Option<u64>) {
        let now = self.now.borrow();
        let Some(now) = &*now else { return Default::default() };
        let history = now.history.lock().unwrap();
        (history.all.clone(), history.current)
    }

    /// Puts one in the clipboard.
    pub fn put(&self, id: u64) {
        self.order(ORDER_PUT, id);
    }

    /// What is not in the list cannot be pasted either.
    pub fn remove(&self, id: u64) {
        let was_there = self.now.borrow().as_ref().is_some_and(|n| n.history.lock().unwrap().remove(id));
        if was_there {
            self.order(ORDER_EMPTY, 0);
        }
    }

    pub fn clear(&self) {
        if let Some(now) = &*self.now.borrow() {
            let mut history = now.history.lock().unwrap();
            history.all.clear();
            history.current = None;
        }
        self.order(ORDER_EMPTY, 0);
    }
}

// From here on, in its thread.

struct Watcher {
    history: Arc<Mutex<History>>,
    /// Who wants to know, and the message for it.
    teller: (isize, u32),
    wic: Option<IWICImagingFactory>,
    /// The state of the clipboard that is already known.
    seen: Cell<u32>,
    tries: Cell<u32>,
}

thread_local! {
    static WATCHER: RefCell<Option<Watcher>> = const { RefCell::new(None) };
}

fn listen(history: Arc<Mutex<History>>, teller: (isize, u32), ready: Sender<isize>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        register_class(CLASS, WNDCLASS_STYLES(0), Some(wndproc));
        let window = create_window(CLASS, "", WINDOW_EX_STYLE(0), WINDOW_STYLE(0), RECT::default(), Some(HWND_MESSAGE));
        let Ok(hwnd) = window.inspect_err(|e| log!("clipboard: {e}")) else { return };
        WATCHER.set(Some(Watcher { history, teller, wic: gfx::wic_factory().ok(), seen: Cell::default(), tries: Cell::default() }));
        if let Err(e) = AddClipboardFormatListener(hwnd) {
            log!("clipboard: {e}");
        }
        let _ = ready.send(hwnd.0 as isize);
        // What was there before.
        SetTimer(Some(hwnd), TIMER_LOOK, SETTLED, None);
        run_message_loop();
        drop(WATCHER.take());
    }
}

/// What was read, before working on it: the clipboard is not kept for longer than needed.
enum Found {
    Text(String, Rich),
    Picture(Vec<u8>),
    Files(Vec<String>),
}

/// Programs say in these ways that something is not to be kept.
fn is_private(open: &Open) -> bool {
    let has = |name| open.has(clipboard::format(name));
    has("ExcludeClipboardContentFromMonitorProcessing")
        || has("Clipboard Viewer Ignore")
        || open.read(clipboard::format("CanIncludeInClipboardHistory")).is_some_and(|d| d.iter().take(4).all(|b| *b == 0))
}

fn read(open: &Open) -> Option<Found> {
    const TEXT: u32 = 13;
    const BITMAP: u32 = 8;
    if is_private(open) {
        return None;
    }
    let files = open.files();
    if !files.is_empty() {
        return Some(Found::Files(files));
    }
    // A spreadsheet also gives a picture of what was copied, and what is wanted is the text.
    if open.has(TEXT) && open.size(TEXT) <= LONGEST * 2 && let Some(text) = open.text().filter(|t| !t.trim().is_empty()) {
        let rich = ["HTML Format", "Rich Text Format"].map(clipboard::format).into_iter();
        let rich = rich.filter(|f| open.has(*f) && open.size(*f) <= RICHEST).filter_map(|f| Some((f, open.read(f)?)));
        return Some(Found::Text(text, rich.collect()));
    }
    if open.has(clipboard::format("PNG")) || open.has(BITMAP) && open.size(BITMAP) <= LARGEST {
        return open.picture().map(Found::Picture);
    }
    None
}

/// The first file in small, if it is at hand: one in another computer could take long.
fn look_of(wic: &IWICImagingFactory, file: &str) -> Option<Pixels> {
    const REMOTE: u32 = 4;
    let root: String = file.chars().take(3).collect();
    if file.starts_with(r"\\") || unsafe { GetDriveTypeW(&HSTRING::from(root)) } == REMOTE {
        return None;
    }
    let item: IShellItemImageFactory = unsafe { SHCreateItemFromParsingName(&HSTRING::from(file), None) }.ok()?;
    gfx::shell_image(wic, &item, 96, false).ok()
}

/// For who does not know about transparency, which is what there is behind.
fn over_white(pixels: &mut Pixels) {
    for p in pixels.data.as_chunks_mut::<4>().0 {
        let rest = 255 - p[3];
        p.iter_mut().for_each(|c| *c = c.saturating_add(rest));
    }
}

impl Watcher {
    fn tell(&self) {
        let _ = unsafe { PostMessageW(Some(HWND(self.teller.0 as *mut _)), self.teller.1, WPARAM(0), LPARAM(0)) };
    }

    /// Something was copied.
    fn look(&self, hwnd: HWND) {
        let state = unsafe { GetClipboardSequenceNumber() };
        if state == self.seen.get() {
            return;
        }
        let found = match Open::insist(hwnd) {
            Ok(open) => read(&open),
            // Some programs do not let go of it for a while.
            Err(e) => {
                if self.tries.replace(self.tries.get() + 1) < 5 {
                    unsafe { SetTimer(Some(hwnd), TIMER_LOOK, AGAIN, None) };
                } else {
                    log!("clipboard: {e}");
                }
                return;
            }
        };
        self.tries.set(0);
        self.seen.set(state);
        let kept = found.and_then(|found| self.work(found).inspect_err(|e| log!("clipboard: {e}")).ok());
        {
            let mut history = self.history.lock().unwrap();
            match kept {
                Some((what, rich, look)) => history.add(what, rich, look, now()),
                None => history.current = None,
            }
        }
        self.tell();
    }

    fn work(&self, found: Found) -> Result<(What, Rich, Option<Pixels>)> {
        let wic = self.wic.as_ref().ok_or(windows::core::Error::empty())?;
        Ok(match found {
            Found::Text(text, rich) => (What::Text(text), rich, None),
            Found::Files(files) => {
                let look = look_of(wic, &files[0]);
                (What::Files(files), Vec::new(), look)
            }
            Found::Picture(data) => {
                let whole = gfx::pixels_from_memory(wic, &data)?;
                let size = (whole.width, whole.height);
                // As it comes from most programs it takes a hundred times more.
                let png = if data.starts_with(b"\x89PNG") { data } else { gfx::png(wic, &whole)? };
                drop(whole);
                let look = gfx::pixels_from_file(wic, &png, SMALL)?;
                (What::Picture { png, size }, Vec::new(), Some(look))
            }
        })
    }

    fn put(&self, hwnd: HWND, id: u64) {
        let clip = self.history.lock().unwrap().get(id);
        let Some(clip) = clip else { return };
        let all = match &clip.what {
            What::Text(text) => [clipboard::as_text(text)].into_iter().chain(clip.rich.iter().cloned()).collect(),
            What::Files(files) => {
                let there: Vec<String> = files.iter().filter(|f| Path::new(f).exists()).cloned().collect();
                if there.is_empty() {
                    return;
                }
                clipboard::as_files(&there).to_vec()
            }
            What::Picture { png, .. } => {
                let pixels = self.wic.as_ref().ok_or(windows::core::Error::empty()).and_then(|wic| gfx::pixels_from_memory(wic, png));
                match pixels {
                    Ok(mut pixels) => {
                        over_white(&mut pixels);
                        clipboard::as_image(pixels.width, pixels.height, &pixels.data, png).to_vec()
                    }
                    Err(e) => return log!("clipboard: {e}"),
                }
            }
        };
        let done = Open::insist(hwnd).and_then(|open| open.put(&all));
        self.seen.set(unsafe { GetClipboardSequenceNumber() });
        match done {
            Ok(()) => self.history.lock().unwrap().raise(id),
            Err(e) => log!("clipboard: {e}"),
        }
        self.tell();
    }

    fn empty(&self, hwnd: HWND) {
        // Something may have been copied since it was asked for.
        if unsafe { GetClipboardSequenceNumber() } == self.seen.get() {
            if let Err(e) = Open::insist(hwnd).and_then(|open| open.clear()) {
                log!("clipboard: {e}");
            }
            self.seen.set(unsafe { GetClipboardSequenceNumber() });
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let with = |what: &dyn Fn(&Watcher)| WATCHER.with(|t| t.try_borrow().ok().and_then(|t| t.as_ref().map(what)));
    unsafe {
        match msg {
            WM_CLIPBOARDUPDATE => {
                with(&|t| t.tries.set(0));
                SetTimer(Some(hwnd), TIMER_LOOK, SETTLED, None);
            }
            WM_TIMER => {
                let _ = KillTimer(Some(hwnd), TIMER_LOOK);
                with(&|t| t.look(hwnd));
            }
            ORDER_PUT => drop(with(&|t| t.put(hwnd, w.0 as u64))),
            ORDER_EMPTY => drop(with(&|t| t.empty(hwnd))),
            WM_CLOSE => {
                let _ = RemoveClipboardFormatListener(hwnd);
                let _ = DestroyWindow(hwnd);
                PostQuitMessage(0);
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &str) -> What {
        What::Text(t.into())
    }

    fn told(h: &History) -> Vec<&str> {
        h.all.iter().map(|c| if let What::Text(t) = &c.what { t.as_str() } else { "" }).collect()
    }

    fn with(texts: &[&str]) -> History {
        let mut history = History::default();
        texts.iter().enumerate().for_each(|(i, t)| history.add(text(t), Vec::new(), None, i as i64));
        history
    }

    #[test]
    fn the_same_thing_is_there_only_once() {
        let history = with(&["one", "two", "one"]);
        assert_eq!(told(&history), ["one", "two"]);
        assert_eq!(history.current, Some(3));
    }

    #[test]
    fn what_is_taken_back_goes_first() {
        let mut history = with(&["one", "two", "three"]);
        history.raise(1);
        assert_eq!((told(&history), history.current), (vec!["one", "three", "two"], Some(1)));
        // One that is gone changes nothing.
        history.raise(9);
        assert_eq!(history.current, Some(1));
    }

    #[test]
    fn removing_says_whether_it_can_still_be_pasted() {
        let mut history = with(&["one", "two"]);
        assert!(!history.remove(1));
        assert!(history.remove(2));
        assert_eq!((history.all.len(), history.current), (0, None));
    }

    #[test]
    fn old_things_make_room() {
        let many: Vec<String> = (0..MOST + 5).map(|i| i.to_string()).collect();
        let history = with(&many.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!((history.all.len(), told(&history)[0]), (MOST, many.last().unwrap().as_str()));
        // Even one that fills everything is there, alone.
        let mut history = with(&["small"]);
        let large = What::Picture { png: vec![0; ROOM + 1], size: (1, 1) };
        history.add(large.clone(), Vec::new(), None, 0);
        assert!(history.all.len() == 1 && history.all[0].what == large);
    }

    /// It changes the clipboard, so it goes alone, in a station where there is another:
    /// `cargo test -p rustwin-desktop -- --ignored a_real_clipboard`.
    #[test]
    #[ignore]
    fn a_real_clipboard_is_followed_and_filled() {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn CreateWindowStationW(name: PCWSTR, flags: u32, access: u32, security: *const u8) -> isize;
            fn SetProcessWindowStation(station: isize) -> i32;
            fn CreateDesktopW(name: PCWSTR, device: PCWSTR, mode: *const u8, flags: u32, access: u32, security: *const u8) -> isize;
            fn SetThreadDesktop(desktop: isize) -> i32;
        }
        unsafe extern "system" fn plain(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(hwnd, msg, w, l) }
        }
        const ALL: u32 = 0x1000_0000;
        // Windows tells the one that had the clipboard that it has lost it, and waits for it to know.
        let rest = |ms: u64| unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            std::thread::sleep(std::time::Duration::from_millis(ms));
        };
        let settle = || (0..20).for_each(|_| rest(10));
        type Ready<'a> = &'a dyn Fn(&[Arc<Clip>], Option<u64>) -> bool;
        let wait = |clips: &Clips, ready: Ready| {
            for _ in 0..150 {
                let (all, current) = clips.all();
                if ready(&all, current) {
                    return all;
                }
                rest(20);
            }
            panic!("it did not come: {:?}, {:?}", clips.all().0.iter().map(|c| c.what.clone()).collect::<Vec<_>>(), clips.all().1);
        };
        unsafe {
            let nothing = std::ptr::null();
            assert!(SetProcessWindowStation(CreateWindowStationW(PCWSTR::null(), 0, ALL, nothing)) != 0);
            assert!(SetThreadDesktop(CreateDesktopW(w!("test"), PCWSTR::null(), nothing, 0, ALL, nothing)) != 0);
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let nobody = HWND::default();
        // A window of nobody cannot own the clipboard.
        register_class(w!("RustWin.Test"), WNDCLASS_STYLES(0), Some(plain));
        let own = create_window(w!("RustWin.Test"), "", WINDOW_EX_STYLE(0), WINDOW_STYLE(0), RECT::default(), Some(HWND_MESSAGE)).unwrap();
        clipboard::set_text(own, "from before").unwrap();
        let clips = Clips::default();
        clips.follow(true, nobody, WM_NULL);
        wait(&clips, &|all, _| all.len() == 1);
        let html = clipboard::format("HTML Format");
        clipboard::set(own, &[clipboard::as_text("some\nlines ñ"), (html, b"<b>some</b>".to_vec())]).unwrap();
        wait(&clips, &|all, _| all.len() == 2);
        let wic = gfx::wic_factory().unwrap();
        let picture = Pixels { width: 700, height: 2, data: [[9, 8, 7, 255u8], [1, 2, 3, 255]].concat().repeat(700) };
        // Only the bitmap, as most programs do.
        let [_, bitmap] = clipboard::as_image(700, 2, &picture.data, b"");
        clipboard::set(own, &[bitmap]).unwrap();
        let all = wait(&clips, &|all, _| all.len() == 3);
        assert!(matches!(all[0].what, What::Picture { size: (700, 2), .. }));
        assert!((SMALL - 1..=SMALL).contains(&all[0].look.as_ref().unwrap().width));
        let file = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        clipboard::set(own, &clipboard::as_files(&[file.clone(), r"C:\not there".into()])).unwrap();
        wait(&clips, &|all, _| all.len() == 4 && all[0].look.is_some());
        // What is private is neither kept nor said to be there.
        clipboard::set(own, &[clipboard::as_text("secret"), (clipboard::format("ExcludeClipboardContentFromMonitorProcessing"), vec![1])]).unwrap();
        let all = wait(&clips, &|_, current| current.is_none());
        assert_eq!(all.len(), 4);

        // Each kind comes back whole.
        clips.put(all[2].id);
        wait(&clips, &|now, current| current == Some(all[2].id) && now[0].id == all[2].id);
        assert_eq!((clipboard::text(own).as_deref(), clipboard::read(own, html).as_deref()), (Some("some\nlines ñ"), Some(&b"<b>some</b>"[..])));
        clips.put(all[1].id);
        wait(&clips, &|_, current| current == Some(all[1].id));
        let back = gfx::pixels_from_memory(&wic, &clipboard::picture(own).unwrap()).unwrap();
        assert!((back.width, back.height) == (700, 2) && back.data == picture.data);
        assert!(clipboard::read(own, 8).is_some());
        clips.put(all[0].id);
        wait(&clips, &|_, current| current == Some(all[0].id));
        assert_eq!((clipboard::files(own), clipboard::is_move()), (vec![file], false));

        // It does not count what it does itself, and what is removed cannot be pasted.
        settle();
        assert_eq!(clips.all().0.len(), 4);
        clips.remove(all[0].id);
        settle();
        assert!(clipboard::files(own).is_empty() && clips.all().0.len() == 3);
        clipboard::set_text(own, "last").unwrap();
        wait(&clips, &|all, _| all.len() == 4);
        clips.clear();
        settle();
        assert!(clipboard::text(own).is_none() && clips.all().0.is_empty());
        clips.follow(false, nobody, WM_NULL);
        clipboard::set_text(own, "not looked at").unwrap();
        settle();
        assert!(clips.all().0.is_empty());
    }

    #[test]
    fn transparency_becomes_white() {
        let mut pixels = Pixels { width: 3, height: 1, data: vec![0, 0, 0, 0, 10, 20, 30, 255, 0, 0, 128, 128] };
        over_white(&mut pixels);
        assert_eq!(pixels.data, [255, 255, 255, 255, 10, 20, 30, 255, 127, 127, 255, 255]);
    }
}
