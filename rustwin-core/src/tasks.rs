//! The windows and programs the user is working with.

use crate::{process, resolver};
use crate::win::{
    Handle, class_name, file_description, from_wide, fullscreen, overlap, process_path, take_pwstr, visible_frame, window_pid,
    window_text,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{COLORREF, HANDLE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_MOUSE, IsWindowEnabled, SendInput};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCWSTR, Result, w};

pub const FILES: &str = "rustwin-files.exe";

/// AppUserModelID of a packaged process.
pub fn package_aumid(pid: u32) -> Option<String> {
    windows_core::link!("kernel32.dll" "system" fn GetApplicationUserModelId(process: HANDLE, length: *mut u32, id: *mut u16) -> i32);
    unsafe {
        let process = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        (GetApplicationUserModelId(process.0, &mut len, buf.as_mut_ptr()) == 0).then(|| from_wide(&buf))
    }
}

/// Whether Windows would give this window a taskbar button.
pub fn is_app_window(hwnd: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32);
        if !ex.contains(WS_EX_APPWINDOW) {
            let owned = GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid());
            if owned || ex.contains(WS_EX_TOOLWINDOW) || ex.contains(WS_EX_NOACTIVATE) {
                return false;
            }
        }
        // Suspended Store apps and windows on other virtual desktops are "cloaked".
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        cloaked == 0 && GetWindowTextLengthW(hwnd) > 0 && !class_name(hwnd).starts_with("RustWin.")
    }
}

/// Whether an application window is seen on top of `area`.
pub fn is_covered(area: &RECT) -> bool {
    // The position rules out nearly all of them, and is much cheaper to ask for than the rest.
    unsafe extern "system" fn check(hwnd: HWND, data: LPARAM) -> BOOL {
        let (area, found) = unsafe { &mut *(data.0 as *mut (RECT, bool)) };
        let near = || {
            let mut r = RECT::default();
            unsafe { GetWindowRect(hwnd, &mut r) }.is_ok() && overlap(&r, area)
        };
        *found = unsafe { IsWindowVisible(hwnd) }.as_bool()
            && !is_minimized(hwnd)
            && near()
            && is_app_window(hwnd)
            && visible_frame(hwnd).is_some_and(|frame| overlap(&frame, area));
        (!*found).into()
    }
    let mut data = (*area, false);
    let _ = unsafe { EnumWindows(Some(check), LPARAM(&raw mut data as isize)) };
    data.1
}

/// Whether what is seen of a monitor is a window that fills it: a game without borders, a video. As in Windows, it does
/// not have to be the one in use: the user may be working in another monitor, and some games take a while to come
/// forward.
pub fn is_filled(monitor: &RECT) -> bool {
    let front = unsafe { GetForegroundWindow() };
    let class = class_name(front);
    // The desktop fills the screen too, but it is what is seen when there is nothing else.
    let ours = class.starts_with("RustWin.") || class == "Progman" || class == "WorkerW";
    if !front.is_invalid() && !ours && fills(front) == Some(*monitor) {
        return true;
    }
    if class.starts_with("RustWin.Game.")
        && let Some(game) = under_the_bar(monitor)
    {
        return fullscreen(game) == Some(*monitor);
    }
    first_there(monitor).is_some_and(|h| fills(h) == Some(*monitor))
}

/// The window that darkens a game behind the game bar, and what it has: the window of the game.
pub const SHADE: PCWSTR = w!("RustWin.Game.Shade");
pub const OVER: PCWSTR = w!("RustWin.Over");

/// The game that has the game bar over it. It is still what there is in that monitor.
fn under_the_bar(monitor: &RECT) -> Option<HWND> {
    unsafe {
        let shade = FindWindowW(SHADE, None).ok()?;
        let mut r = RECT::default();
        GetWindowRect(shade, &mut r).ok()?;
        let game = HWND(GetPropW(shade, OVER).0);
        (r == *monitor && !game.is_invalid()).then_some(game)
    }
}

/// The monitor that a window fills with something that is seen. Programs also put there windows that are not for the user:
/// hidden ones that they use to attend messages, and transparent ones to draw over the others, as those of NVIDIA or
/// Discord over a game.
pub fn fills(hwnd: HWND) -> Option<RECT> {
    fullscreen(hwnd).filter(|m| is_on_sight(hwnd) && !is_transparent(hwnd) && has_the_mouse(hwnd, m))
}

/// Whether Windows shows it: one that is hidden can be in front too, and then nobody sees who has the keyboard.
pub fn is_on_sight(hwnd: HWND) -> bool {
    unsafe {
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        IsWindowVisible(hwnd).as_bool() && cloaked == 0 && !is_minimized(hwnd)
    }
}

/// Whether what is behind a window is seen through it, as Windows knows it.
fn is_transparent(hwnd: HWND) -> bool {
    /// From 0 to 255. With less than this nearly nothing is seen of it.
    const FAINT: u8 = 40;
    let ex = WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32);
    if !ex.contains(WS_EX_LAYERED) {
        return false;
    }
    // The mouse goes through it.
    if ex.contains(WS_EX_TRANSPARENT) {
        return true;
    }
    let (mut key, mut alpha, mut how) = (COLORREF(0), 255u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
    match unsafe { GetLayeredWindowAttributes(hwnd, Some(&mut key), Some(&mut alpha), Some(&mut how)) } {
        Ok(()) => how.contains(LWA_COLORKEY) || how.contains(LWA_ALPHA) && alpha < FAINT,
        // Each of its points has its own transparency. Nothing that fills the screen to be seen is made so.
        Err(_) => true,
    }
}

/// Whether the mouse finds the window where it is, or only what is behind it. What RustWin has over it does not count.
fn has_the_mouse(hwnd: HWND, r: &RECT) -> bool {
    // Windows does not look at those that are waiting for a dialog of their own.
    if !unsafe { IsWindowEnabled(hwnd) }.as_bool() {
        return true;
    }
    let (w, h, pid) = (r.right - r.left, r.bottom - r.top, window_pid(hwnd));
    let mut asked = false;
    for (x, y) in (0..9).map(|i| (r.left + w * (1 + 2 * (i % 3)) / 6, r.top + h * (1 + 2 * (i / 3)) / 6)) {
        let there = unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) };
        if there == hwnd || window_pid(there) == pid {
            return true;
        }
        asked |= !class_name(there).starts_with("RustWin.");
    }
    !asked
}

/// How long something has to fill the screen for the rest to go: what comes and goes in less is not for the user, and
/// everything would blink with it.
const LASTS: Duration = Duration::from_millis(500);

/// What fills each monitor, for those who step aside.
#[derive(Default)]
pub struct Filled(RefCell<Vec<(RECT, Instant)>>);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    No,
    /// It may be nothing. It has to be looked at again after this time.
    Soon(Duration),
    Yes,
}

impl Filled {
    pub fn look(&self, monitor: &RECT) -> Fill {
        self.see(monitor, is_filled(monitor), Instant::now())
    }

    pub fn is_it(&self, monitor: &RECT) -> bool {
        self.look(monitor) == Fill::Yes
    }

    fn see(&self, monitor: &RECT, filled: bool, now: Instant) -> Fill {
        let mut since = self.0.borrow_mut();
        if !filled {
            since.retain(|(m, _)| m != monitor);
            return Fill::No;
        }
        let begun = since.iter().find(|(m, _)| m == monitor).map(|(_, when)| *when).unwrap_or_else(|| {
            since.push((*monitor, now));
            now
        });
        match LASTS.checked_sub(now - begun).filter(|left| !left.is_zero()) {
            Some(left) => Fill::Soon(left),
            None => Fill::Yes,
        }
    }
}

/// The application window that is in front of the others in a monitor. The ones that are always on top do not count:
/// a small video over a game does not take anybody out of it.
fn first_there(monitor: &RECT) -> Option<HWND> {
    unsafe extern "system" fn check(hwnd: HWND, data: LPARAM) -> BOOL {
        let (inner, found) = unsafe { &mut *(data.0 as *mut (RECT, Option<HWND>)) };
        let over = || WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32).0 & (WS_EX_TOPMOST | WS_EX_TRANSPARENT).0 != 0;
        let seen = unsafe { IsWindowVisible(hwnd) }.as_bool()
            && !is_minimized(hwnd)
            && !over()
            && visible_frame(hwnd).is_some_and(|frame| overlap(&frame, inner))
            && is_app_window(hwnd)
            && !is_transparent(hwnd);
        if seen {
            *found = Some(hwnd);
        }
        (!seen).into()
    }
    // Windows of the next monitor may come in by a few pixels.
    let edge = 16;
    let inner = RECT { left: monitor.left + edge, top: monitor.top + edge, right: monitor.right - edge, bottom: monitor.bottom - edge };
    let mut data = (inner, None);
    let _ = unsafe { EnumWindows(Some(check), LPARAM(&raw mut data as isize)) };
    data.1
}

/// Every application window, topmost first.
pub fn app_windows() -> Vec<HWND> {
    unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
        unsafe { (*(list.0 as *mut Vec<HWND>)).push(hwnd) };
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut all as isize)) };
    all.retain(|h| is_app_window(*h));
    all
}

/// How an application is recognised: by its AppUserModelID, or by its program.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Identity {
    pub aumid: String,
    pub exe: String,
    /// The Start menu knows that identifier: it is an application of its own, even if it shares its program with
    /// others, as web applications do.
    pub listed: bool,
}

/// A program without the folder of its version. Some keep each one apart, as in `Discord\app-1.0.9275\Discord.exe`,
/// and are opened through another program one folder up.
fn without_version(exe: &str) -> String {
    let is_version = |folder: &str| {
        let number = folder.strip_prefix("app-").or(folder.strip_prefix('v')).unwrap_or(folder);
        number.contains('.') && number.starts_with(|c: char| c.is_ascii_digit()) && number.chars().all(|c| c.is_ascii_digit() || c == '.')
    };
    let lower = exe.to_lowercase();
    lower.split('\\').filter(|part| !is_version(part)).collect::<Vec<_>>().join("\\")
}

/// The program that a shortcut really opens. Installers of the same kind put themselves in between, as in
/// `Discord\Update.exe --processStart Discord.exe`.
pub fn real_program(exe: &str, arguments: &str) -> String {
    let Some(folder) = exe.to_lowercase().ends_with(r"\update.exe").then(|| &exe[..exe.len() - "Update.exe".len()]) else {
        return exe.to_owned();
    };
    let program = arguments.split_once("--processStart").map(|(_, rest)| rest.trim_start_matches([' ', '=']));
    match program.and_then(|p| p.split(['"', ' ']).find(|w| !w.is_empty())) {
        Some(program) => format!("{folder}{program}"),
        None => exe.to_owned(),
    }
}

impl Identity {
    /// Whether a window with identity `window` belongs to this application.
    pub fn owns(&self, window: &Identity) -> bool {
        let same_exe = !self.exe.is_empty() && without_version(&self.exe) == without_version(&window.exe);
        if !self.aumid.is_empty() && self.aumid.eq_ignore_ascii_case(&window.aumid) {
            return true;
        }
        // Some programs give each window, or each user profile, an identifier of its own. It is still one
        // application, and has one icon.
        same_exe && !(self.listed && window.listed)
    }

    pub fn is_files(&self) -> bool {
        self.exe.to_lowercase().ends_with(FILES)
    }

    /// Name to load the icon from. `launch` is what opens the application.
    pub fn icon_source(&self, launch: &str) -> String {
        // RustWin Files looks like the explorer it replaces, straight from the user's own Windows.
        if self.is_files() {
            return process::windows_explorer().to_string_lossy().into_owned();
        }
        if launch.is_empty() { self.exe.clone() } else { launch.to_owned() }
    }
}

/// Works out which application each window belongs to, and what it is called.
#[derive(Default)]
pub struct Identifier {
    /// Resolving an identity opens the process, so remember it per window.
    windows: HashMap<isize, Identity>,
    /// Display name of each AppUserModelID known to the Start menu.
    known: HashMap<String, Option<String>>,
}

impl Identifier {
    pub fn identify(&mut self, hwnd: HWND) -> Identity {
        let key = hwnd.0 as isize;
        if let Some(identity) = self.windows.get(&key) {
            return identity.clone();
        }
        let pid = window_pid(hwnd);
        // For programs that do not say who they are, Windows answers with their path.
        let own = resolver::of_window(hwnd).filter(|id| !id.contains('\\'));
        let exe = process_path(pid).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        // Folder windows do not say who they are.
        let folder = || exe.to_lowercase().ends_with(r"\explorer.exe").then(|| "Microsoft.Windows.Explorer".to_owned());
        let aumid = own.or_else(|| package_aumid(pid)).or_else(folder);
        let aumid = aumid.unwrap_or_default();
        let identity = Identity { listed: self.is_listed(&aumid), aumid, exe };
        self.windows.insert(key, identity.clone());
        identity
    }

    /// Name of the application, and what to open to start it.
    pub fn describe(&mut self, identity: &Identity, hwnd: HWND) -> (String, String) {
        let known = if identity.listed { self.known_name(&identity.aumid) } else { None };
        match known {
            Some(name) => (name, apps_folder(&identity.aumid)),
            None => (display_program(&identity.exe).unwrap_or_else(|| window_text(hwnd)), identity.exe.clone()),
        }
    }

    /// Windows reuses the handles of closed windows.
    pub fn forget_closed(&mut self, open: &[HWND]) {
        self.windows.retain(|key, _| open.iter().any(|h| h.0 as isize == *key));
    }

    /// Whether the Start menu has an application with that identifier.
    pub fn is_listed(&mut self, aumid: &str) -> bool {
        !aumid.is_empty() && self.known_name(aumid).is_some()
    }

    fn known_name(&mut self, aumid: &str) -> Option<String> {
        self.known.entry(aumid.to_owned()).or_insert_with(|| display_name(&apps_folder(aumid)).ok()).clone()
    }
}

/// Name of an application in the shell, to open it or to get its icon.
pub fn apps_folder(aumid: &str) -> String {
    format!(r"shell:AppsFolder\{aumid}")
}

fn display_name(parsing_name: &str) -> Result<String> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(parsing_name), None)?;
        Ok(take_pwstr(item.GetDisplayName(SIGDN_NORMALDISPLAY)?))
    }
}

/// AppUserModelID stored in a shortcut.
pub fn string_property(store: &IPropertyStore) -> Option<String> {
    unsafe {
        let value = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
        let text = take_pwstr(PropVariantToStringAlloc(&value).ok()?);
        (!text.is_empty()).then_some(text)
    }
}

/// Description from the program's version information, as Task Manager shows it.
fn display_program(exe: &str) -> Option<String> {
    let path = PathBuf::from(exe);
    file_description(&path)
        .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .filter(|name| !name.is_empty())
}

pub fn is_minimized(hwnd: HWND) -> bool {
    unsafe { IsIconic(hwnd) }.as_bool()
}

/// Whether some of a window is on a screen. In stage mode, and with several spaces, many are out of all of them.
pub fn is_on_screen(hwnd: HWND) -> bool {
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd, &mut r) };
    crate::backdrop::monitors().iter().any(|m| crate::win::overlap(&r, &m.rect))
}

/// Windows puts a picture in the place of a window that does not answer. This is the window behind it, or the same one.
pub fn real_window(hwnd: HWND) -> HWND {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    type Behind = unsafe extern "system" fn(HWND) -> HWND;
    type Any = unsafe extern "system" fn() -> isize;
    static BEHIND: std::sync::OnceLock<Option<Behind>> = std::sync::OnceLock::new();
    if hwnd.is_invalid() || class_name(hwnd) != "Ghost" {
        return hwnd;
    }
    // Windows does not describe it.
    let behind = BEHIND.get_or_init(|| unsafe {
        let user = GetModuleHandleW(windows::core::w!("user32.dll")).ok()?;
        GetProcAddress(user, windows::core::s!("HungWindowFromGhostWindow")).map(|f| std::mem::transmute::<Any, Behind>(f))
    });
    behind.map(|f| unsafe { f(hwnd) }).filter(|h| !h.is_invalid()).unwrap_or(hwnd)
}

/// Gives a window the keyboard, restoring it if it was minimized.
pub fn focus(hwnd: HWND) {
    let hwnd = real_window(hwnd);
    if is_minimized(hwnd) && crate::ipc::bring(hwnd) {
        return;
    }
    crate::ipc::wake(hwnd);
    unsafe {
        // Programs run as administrator do not take the request, only the switch Windows itself uses.
        if is_minimized(hwnd) && !ShowWindowAsync(hwnd, SW_RESTORE).as_bool() {
            SwitchToThisWindow(hwnd, true);
        }
        // A window blocked by a dialog hands the focus to that dialog.
        take_foreground(GetLastActivePopup(hwnd));
    }
}

/// Puts a window in front. Windows only allows it to the program that got the last key or click, which may
/// have gone elsewhere a moment ago; an empty input event makes it this one.
pub fn take_foreground(hwnd: HWND) {
    unsafe {
        if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
            return;
        }
        have_the_last_word();
        let _ = SetForegroundWindow(hwnd);
    }
}

/// An empty input event: Windows takes this program for the one that got the last key or click, and lets it choose who is in
/// front.
pub fn have_the_last_word() {
    unsafe { SendInput(&[INPUT { r#type: INPUT_MOUSE, ..Default::default() }], size_of::<INPUT>() as i32) };
}

/// Asks a window to close, which lets it save first.
pub fn ask_to_close(hwnd: HWND) {
    crate::ipc::wake(hwnd);
    let _ = unsafe { PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)) };
}

pub fn minimize(hwnd: HWND) {
    if is_held_in_place(hwnd) {
        return;
    }
    crate::ipc::wake(hwnd);
    let _ = unsafe { ShowWindowAsync(hwnd, SW_MINIMIZE) };
}

/// Whether a window is in a tile, where nobody is minimized: it can change its size, but does not have the button.
pub fn is_held_in_place(hwnd: HWND) -> bool {
    let style = WINDOW_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32);
    style.contains(WS_THICKFRAME) && !style.contains(WS_MINIMIZEBOX)
}

/// Brings every window of an application to the front, given topmost first, and focuses the first one that is
/// not minimized. When all of them are, only the first one comes back.
pub fn bring_forward(windows: &[HWND]) {
    windows.iter().for_each(|h| crate::ipc::wake(*h));
    let shown: Vec<HWND> = windows.iter().copied().filter(|h| !is_minimized(*h)).collect();
    for &hwnd in shown.iter().skip(1).rev() {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        let _ = unsafe { SetWindowPos(hwnd, Some(HWND_TOP), 0, 0, 0, 0, flags) };
    }
    if let Some(&first) = shown.first().or(windows.first()) {
        focus(first);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(aumid: &str, exe: &str) -> Identity {
        Identity { aumid: aumid.into(), exe: exe.into(), listed: !aumid.is_empty() && !aumid.contains("Profile") }
    }

    #[test]
    fn what_fills_the_screen_has_to_last() {
        let (one, other) = (RECT { right: 100, bottom: 100, ..Default::default() }, RECT { left: 100, right: 200, bottom: 100, ..Default::default() });
        let (filled, begun) = (Filled::default(), Instant::now());
        let at = |ms: u64| begun + Duration::from_millis(ms);
        assert_eq!(filled.see(&one, false, at(0)), Fill::No);
        assert_eq!(filled.see(&one, true, at(0)), Fill::Soon(LASTS));
        assert_eq!(filled.see(&one, true, at(400)), Fill::Soon(Duration::from_millis(100)));
        // Each monitor has its own time.
        assert_eq!(filled.see(&other, true, at(400)), Fill::Soon(LASTS));
        assert_eq!(filled.see(&one, true, at(500)), Fill::Yes);
        // It goes at once, and begins again.
        assert_eq!(filled.see(&one, false, at(600)), Fill::No);
        assert_eq!(filled.see(&one, true, at(700)), Fill::Soon(LASTS));
        assert_eq!(filled.see(&other, true, at(900)), Fill::Yes);
    }

    /// Writes down what fills the screen in this computer, as it was known before and as it is now. It only looks.
    #[test]
    #[ignore = "it takes as long as RUSTWIN_LOOK says, in seconds"]
    fn a_real_screen() {
        let seconds = std::env::var("RUSTWIN_LOOK").ok().and_then(|s| s.parse().ok()).unwrap_or(20);
        let (filled, begun) = (Filled::default(), Instant::now());
        let monitor = crate::backdrop::monitors()[0].rect;
        let mut last = None;
        while begun.elapsed() < Duration::from_secs(seconds) {
            let front = unsafe { GetForegroundWindow() };
            let class = class_name(front);
            let ours = class.starts_with("RustWin.") || class == "Progman" || class == "WorkerW";
            let before = !front.is_invalid() && !ours && fullscreen(front) == Some(monitor);
            let now = (before, is_filled(&monitor), filled.is_it(&monitor), is_on_sight(front));
            if last.replace(now) != Some(now) {
                let program = process_path(window_pid(front)).and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()));
                println!("{:>8} ms  before={} filled={} for long={} | in front {} seen={}", begun.elapsed().as_millis(), now.0, now.1, now.2, program.unwrap_or_default(), now.3);
            }
            std::thread::sleep(Duration::from_millis(8));
        }
    }

    #[test]
    fn programs_that_keep_each_version_apart_are_one() {
        let pin = id("com.squirrel.Discord.Discord", r"C:\Users\yo\AppData\Local\Discord\Discord.exe");
        assert!(pin.owns(&id("", r"C:\Users\yo\AppData\Local\Discord\app-1.0.9275\Discord.exe")));
        // An update does not turn it into another one.
        let old = id("", r"C:\Users\yo\AppData\Local\Discord\app-1.0.9188\Discord.exe");
        assert!(old.owns(&id("", r"C:\Users\yo\AppData\Local\Discord\app-1.0.9275\Discord.exe")));
        assert!(!pin.owns(&id("", r"C:\Users\yo\AppData\Local\Postman\app-1.0.9275\Postman.exe")));
        assert!(!id("", r"C:\a\python3.12\p.exe").owns(&id("", r"C:\a\p.exe")));
        assert_eq!(real_program(r"C:\D\Update.exe", r#"--processStart "Discord.exe" --x"#), r"C:\D\Discord.exe");
        assert_eq!(real_program(r"C:\D\Update.exe", "--check"), r"C:\D\Update.exe");
        assert_eq!(real_program(r"C:\D\D.exe", "--processStart a.exe"), r"C:\D\D.exe");
    }

    #[test]
    fn web_apps_do_not_merge_with_their_browser() {
        let chrome = id("Chrome", r"C:\chrome.exe");
        assert!(chrome.owns(&id("chrome", r"C:\chrome.exe")));
        assert!(!chrome.owns(&id("Chrome._crx_mail", r"C:\chrome.exe")));
    }

    #[test]
    fn every_window_of_a_program_shares_its_icon() {
        // Another profile of the browser is not another application.
        let chrome = id("Chrome", r"C:\chrome.exe");
        let profile = id("Chrome.UserData.Profile1", r"C:\chrome.exe");
        assert!(chrome.owns(&profile) && profile.owns(&chrome));
        assert!(profile.owns(&id("Chrome.UserData.Profile2", r"C:\chrome.exe")));
        assert!(id("", r"C:\a.exe").owns(&id("", r"C:\a.exe")));
    }

    #[test]
    fn falls_back_to_the_program_when_one_side_has_no_id() {
        let code = id("Microsoft.VisualStudioCode", r"C:\Code.exe");
        assert!(code.owns(&id("", r"c:\code.EXE")));
        assert!(!code.owns(&id("", r"C:\other.exe")));
        // Unknown programs must not all collapse into one entry.
        assert!(!id("", "").owns(&id("", "")));
    }
}
