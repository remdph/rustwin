//! What the bar is about: the game that was in front when it was asked for.

use rustwin_core::backdrop::{self, Monitor};
use rustwin_core::i18n::tr;
use rustwin_core::win::{class_name, cursor, overlap, process_path, visible_frame, window_pid};
use rustwin_core::{games, played, tasks};
use std::cell::RefCell;
use std::path::PathBuf;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, GetForegroundWindow, GetShellWindow, IsWindow};
use windows::core::BOOL;

#[derive(Clone, Debug)]
pub struct Target {
    /// Invalid when it is the screen, with no program in front.
    pub window: HWND,
    pub pid: u32,
    pub program: PathBuf,
    pub name: String,
    pub monitor: Monitor,
    pub is_game: bool,
}

/// Applications of the Store are inside the window of another program.
fn who_draws(window: HWND) -> u32 {
    unsafe extern "system" fn look(child: HWND, found: LPARAM) -> BOOL {
        let (found, pid) = (unsafe { &mut *(found.0 as *mut (u32, u32)) }, window_pid(child));
        if pid != found.0 {
            found.1 = pid;
        }
        (found.1 == 0).into()
    }
    let own = window_pid(window);
    let mut found = (own, 0u32);
    if class_name(window) == "ApplicationFrameWindow" {
        let _ = unsafe { EnumChildWindows(Some(window), Some(look), LPARAM(&raw mut found as isize)) };
    }
    if found.1 != 0 { found.1 } else { own }
}

/// What is part of the desktop, and nobody plays with.
fn is_desktop(window: HWND) -> bool {
    window.is_invalid() || window == unsafe { GetShellWindow() } || matches!(class_name(window).as_str(), c if c.starts_with("RustWin.") || c == "Progman" || c == "WorkerW" || c == "Shell_TrayWnd")
}

fn monitor_of(r: &RECT) -> Monitor {
    let all = backdrop::monitors();
    let shared = |m: &Monitor| {
        let (w, h) = (r.right.min(m.rect.right) - r.left.max(m.rect.left), r.bottom.min(m.rect.bottom) - r.top.max(m.rect.top));
        w.max(0) as i64 * h.max(0) as i64
    };
    // There is always one, except while Windows changes them.
    all.into_iter().max_by_key(shared).unwrap_or(Monitor { rect: RECT { left: 0, top: 0, right: 1920, bottom: 1080 }, scale: 1.0, primary: true })
}

impl Target {
    /// The program of a window, or the screen where the mouse is.
    pub fn of(window: HWND) -> Self {
        Self::known(window, None)
    }

    /// The same, with what was known of it a moment ago: what it is called is inside its file.
    fn known(window: HWND, before: Option<&Self>) -> Self {
        let window = tasks::real_window(window);
        if is_desktop(window) || !unsafe { IsWindow(Some(window)) }.as_bool() {
            let p = cursor();
            let monitor = monitor_of(&RECT { left: p.x, top: p.y, right: p.x + 1, bottom: p.y + 1 });
            return Self { window: HWND::default(), pid: 0, program: PathBuf::new(), name: tr("Screen", "Pantalla").into(), monitor, is_game: false };
        }
        let pid = who_draws(window);
        let monitor = monitor_of(&visible_frame(window).unwrap_or_default());
        let (program, name) = match before.filter(|b| b.window == window && b.pid == pid) {
            Some(before) => (before.program.clone(), before.name.clone()),
            None => {
                let program = process_path(pid).unwrap_or_default();
                let name = games::name(window, &program);
                (program, name)
            }
        };
        Self { window, pid, is_game: games::is_game(window, &program), name, program, monitor }
    }

    /// The game in front, if there is one.
    pub fn playing() -> Option<Self> {
        thread_local!(static LAST: RefCell<Option<Target>> = const { RefCell::new(None) });
        let front = unsafe { GetForegroundWindow() };
        if is_desktop(front) {
            return None;
        }
        LAST.with_borrow_mut(|last| {
            *last = Some(Self::known(front, last.as_ref()));
            last.clone().filter(|t| t.is_game)
        })
    }

    /// How it is known among the last games.
    pub fn key(&self) -> String {
        played::key(&self.program.to_string_lossy())
    }

    pub fn is_screen(&self) -> bool {
        self.window.is_invalid()
    }

    /// The part of the screen where it is.
    pub fn area(&self) -> RECT {
        let whole = self.monitor.rect;
        let seen = if self.is_screen() { None } else { visible_frame(self.window) };
        let Some(r) = seen.filter(|r| overlap(r, &whole)) else { return whole };
        RECT { left: r.left.max(whole.left), top: r.top.max(whole.top), right: r.right.min(whole.right), bottom: r.bottom.min(whole.bottom) }
    }

    /// Whether the user is with it, or with the bar over it. What is recorded is a part of the screen, and with another
    /// window there it would be that one.
    pub fn is_in_front(&self) -> bool {
        if self.is_screen() {
            return true;
        }
        let front = unsafe { GetForegroundWindow() };
        // Nobody is, while one leaves and another comes.
        front == self.window || front.is_invalid() || window_pid(front) == window_pid(self.window) || class_name(front).starts_with("RustWin.Game.")
    }

    pub fn is_there(&self) -> bool {
        self.is_screen() || unsafe { IsWindow(Some(self.window)) }.as_bool()
    }
}
