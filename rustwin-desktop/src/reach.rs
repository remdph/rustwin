//! Going to the program of something that the user has clicked, such as a notification: to its window, wherever it waits,
//! and not only to the program, which may think that it has nothing to do.

use rustwin_core::log;
use rustwin_core::tasks::{self, Identifier, Identity, apps_folder, is_app_window, real_program};
use rustwin_core::win::{file_description, process_path, take_pwstr, window_pid};
use std::cell::RefCell;
use std::path::Path;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, PROPERTYKEY};
use windows::Win32::Storage::EnhancedStorage::{PKEY_Link_Arguments, PKEY_Link_TargetParsingPath};
use windows::Win32::UI::Shell::{IShellItem2, SHCreateItemFromParsingName};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::core::HSTRING;

/// How long a program has to do it on its own, once it knows that the user wants it.
const ON_ITS_OWN: Duration = Duration::from_millis(400);
/// How long it has to show a window, if it has none.
const LONGEST: Duration = Duration::from_secs(10);

/// A program, as what it told says it.
#[derive(Clone, Debug)]
pub struct Wanted {
    who: Identity,
    /// Its name, for those that say one thing in their notifications and another in their windows.
    name: String,
}

/// The program behind an application of the Start menu, if it is not of the Store.
fn program_of(aumid: &str) -> Option<String> {
    unsafe {
        let item: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(apps_folder(aumid)), None).ok()?;
        let text = |key: &PROPERTYKEY| item.GetString(key).ok().map(take_pwstr).filter(|t| !t.is_empty());
        Some(real_program(&text(&PKEY_Link_TargetParsingPath)?, &text(&PKEY_Link_Arguments).unwrap_or_default()))
    }
}

impl Wanted {
    /// `aumid`: how Windows knows it.
    pub fn told(aumid: &str, name: &str) -> Self {
        Self { who: Identity { aumid: aumid.to_owned(), exe: program_of(aumid).unwrap_or_default(), listed: true }, name: name.trim().to_lowercase() }
    }

    /// The program of a window, which may be one that is never seen.
    pub fn of_window(hwnd: HWND) -> Option<Self> {
        let exe = process_path(window_pid(hwnd))?.to_string_lossy().into_owned();
        Some(Self { who: Identity { exe, ..Default::default() }, name: String::new() })
    }

    /// Whether a window is of this program.
    fn owns(&self, window: &Identity, names: impl FnOnce() -> Vec<String>) -> bool {
        // All those of a package are one, whatever comes after.
        let family = |id: &str| id.split_once('!').map(|(family, _)| family.to_lowercase());
        let same_package = family(&self.who.aumid).is_some_and(|f| family(&window.aumid) == Some(f));
        same_package || self.who.owns(window) || !self.name.is_empty() && names().iter().any(|n| n.trim().to_lowercase() == self.name)
    }

    fn has(&self, hwnd: HWND, names: &mut Identifier) -> bool {
        let identity = names.identify(hwnd);
        self.owns(&identity, || {
            let listed = names.describe(&identity, hwnd).0;
            // An application of a browser is not called as its program.
            let own = if identity.listed { None } else { file_description(Path::new(&identity.exe)) };
            [Some(listed), own].into_iter().flatten().collect()
        })
    }

    /// The window of this program that was used last, be it where it is.
    fn window(&self) -> Option<HWND> {
        let mut names = Identifier::default();
        tasks::app_windows().into_iter().find(|h| self.has(*h, &mut names))
    }
}

struct Waited {
    who: Wanted,
    /// The window that was in front. If another one comes, it is where the user is now.
    front: Option<HWND>,
    since: Instant,
    patience: Duration,
}

#[derive(Default)]
pub struct Reach(RefCell<Option<Waited>>);

/// The window in use, leaving out those of RustWin that only are there for a moment.
fn front() -> Option<HWND> {
    let hwnd = unsafe { GetForegroundWindow() };
    if is_app_window(hwnd) { Some(hwnd) } else { tasks::app_windows().into_iter().find(|h| tasks::is_on_screen(*h) && !tasks::is_minimized(*h)) }
}

impl Reach {
    /// Goes to a window of the program. Without any, `open` is for it to have one, and then it goes. Returns whether
    /// [`Self::go_on`] has to be called from time to time.
    pub fn go(&self, who: Wanted, open: impl FnOnce()) -> bool {
        if let Some(window) = who.window() {
            self.0.take();
            tasks::focus(window);
            return false;
        }
        self.wait(who, Duration::ZERO, open)
    }

    /// The same for a program that is told what the user has chosen, which may be something else than its window.
    pub fn tell(&self, who: Wanted, tell: impl FnOnce()) -> bool {
        self.wait(who, ON_ITS_OWN, tell)
    }

    fn wait(&self, who: Wanted, patience: Duration, first: impl FnOnce()) -> bool {
        self.0.replace(Some(Waited { who, front: front(), since: Instant::now(), patience }));
        first();
        true
    }

    /// Returns whether it has to go on.
    pub fn go_on(&self) -> bool {
        let waited = self.0.borrow();
        let Some(w) = waited.as_ref() else { return false };
        let now = unsafe { GetForegroundWindow() };
        let other = is_app_window(now) && Some(now) != w.front;
        // It has come, or the user is already somewhere else.
        let mut goes_on = !other && w.since.elapsed() < LONGEST;
        if goes_on && w.since.elapsed() >= w.patience
            && let Some(window) = w.who.window()
        {
            if window != now {
                log!("the window of what was clicked comes");
                tasks::focus(window);
            }
            goes_on = false;
        }
        drop(waited);
        if !goes_on {
            self.0.take();
        }
        goes_on
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(aumid: &str, exe: &str, listed: bool) -> Identity {
        Identity { aumid: aumid.into(), exe: exe.into(), listed }
    }

    #[test]
    fn what_is_told_is_of_a_window() {
        let wanted = |aumid: &str, exe: &str, name: &str| Wanted { who: id(aumid, exe, true), name: name.into() };
        let nobody = Vec::new;
        // The same identifier, or the same package with another entry.
        assert!(wanted("com.squirrel.Discord.Discord", "", "").owns(&id("com.squirrel.discord.discord", r"C:\D\Discord.exe", true), nobody));
        assert!(wanted("5319.WhatsApp_cv1g!App", "", "").owns(&id("5319.WhatsApp_cv1g!Main", r"C:\W\WhatsApp.exe", true), nobody));
        // A window that does not say who it is, by its program.
        assert!(wanted("com.nvidia.nvapp", r"C:\N\NVIDIA App.exe", "").owns(&id("", r"c:\n\nvidia app.exe", false), nobody));
        // An application of the browser is not the browser.
        assert!(!wanted("Chrome", r"C:\C\chrome.exe", "").owns(&id("Chrome._crx_music", r"C:\C\chrome.exe", true), nobody));
        // By its name when nothing else is known.
        assert!(wanted("electron.app.Studio", "", "studio").owns(&id("", r"C:\S\studio-app.exe", false), || vec!["Studio ".into()]));
        assert!(!wanted("electron.app.Studio", "", "studio").owns(&id("", r"C:\S\other.exe", false), || vec!["Other".into()]));
        assert!(!wanted("electron.app.Studio", "", "").owns(&id("", r"C:\S\other.exe", false), || vec![String::new()]));
    }

    /// Says which window each program that has told something in this computer would go to. It only looks.
    #[test]
    #[ignore = "it looks at the windows of this computer"]
    fn the_real_programs() {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
        for aumid in std::env::var("RUSTWIN_TOLD").unwrap_or_default().split('|').filter(|a| !a.is_empty()) {
            let (begun, wanted) = (Instant::now(), Wanted::told(aumid, ""));
            let found = wanted.window().and_then(|h| process_path(window_pid(h))).and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()));
            println!("{aumid} -> {} (program {:?}) in {} ms", found.unwrap_or("no window".into()), Path::new(&wanted.who.exe).file_name().unwrap_or_default(), begun.elapsed().as_millis());
        }
    }
}
