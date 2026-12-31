//! Which icons have nothing to do in the bar: those of programs that sleep, and those of programs that the user turned
//! off at the start of the session and that something opened all the same.
//!
//! A program that the user opens or looks at is not one of them, whatever the list of the start says: its icon may be
//! the only way to reach it.

use crate::tray::Tray;
use rustwin_core::reg::{self, HKCU, HKEY, HKLM};
use rustwin_core::win::{process_path, window_pid};
use rustwin_core::{ipc, process, tasks};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::Path;
use windows::Win32::Foundation::{FILETIME, HWND};
use windows::Win32::System::RemoteDesktop::{ProcessIdToSessionId, WTSFreeMemory, WTSINFOW, WTSQuerySessionInformationW, WTSSessionInfo};
use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::core::PWSTR;

/// What begins within this time of the session, in tenths of a microsecond, began with it.
const WITH_IT: i64 = 4 * 60 * 10_000_000;
/// Seconds between one look and the next.
const EVERY: u32 = 3;

#[derive(Default)]
pub struct Quiet {
    /// Those that the supervisor of the modes has put to sleep. It tells at once.
    told: RefCell<Vec<u32>>,
    /// The programs that have been in front, by the name of their file.
    used: RefCell<HashSet<String>>,
    began: Cell<Option<i64>>,
    turn: Cell<u32>,
}

/// The name of the file of a program, to compare it.
fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().to_lowercase()
}

/// The program that a command of the start ends up opening. Some go through their updater.
fn opened_by(command: &str) -> String {
    let (program, arguments) = process::split(command);
    name_of(Path::new(&tasks::real_program(&program, &arguments)))
}

/// The programs that are off in the list of the start.
fn turned_off() -> HashSet<String> {
    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const RUN_32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
    let all: [(HKEY, &str, &str); 3] = [(HKCU, RUN, "Run"), (HKLM, RUN, "Run"), (HKLM, RUN_32, "Run32")];
    let off = |(root, key, list): (HKEY, &'static str, &'static str)| {
        let names = reg::names(root, key).into_iter().filter(move |name| !crate::startup::is_left_on(root, list, name));
        names.filter_map(move |name| reg::string(root, key, &name)).map(|command| opened_by(&command))
    };
    all.into_iter().flat_map(off).filter(|name| !name.is_empty()).collect()
}

fn ticks(time: FILETIME) -> i64 {
    (time.dwHighDateTime as i64) << 32 | time.dwLowDateTime as i64
}

/// When the user signed in.
fn session_began() -> Option<i64> {
    unsafe {
        let mut session = 0;
        ProcessIdToSessionId(std::process::id(), &mut session).ok()?;
        let (mut raw, mut size) = (PWSTR::null(), 0);
        WTSQuerySessionInformationW(None, session, WTSSessionInfo, &mut raw, &mut size).ok()?;
        let began = (size as usize >= size_of::<WTSINFOW>()).then(|| (*(raw.0 as *const WTSINFOW)).LogonTime);
        WTSFreeMemory(raw.0.cast());
        began.filter(|t| *t > 0)
    }
}

fn started(pid: u32) -> Option<i64> {
    unsafe {
        let process = rustwin_core::win::Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let (mut begun, mut other) = (FILETIME::default(), [FILETIME::default(); 3]);
        let [end, kernel, user] = &mut other;
        GetProcessTimes(process.0, &mut begun, end, kernel, user).ok()?;
        Some(ticks(begun))
    }
}

/// Whether something opened it with the session although the user had turned it off, and nobody has looked at it since.
fn is_unwanted(off: bool, began: Option<i64>, started: Option<i64>, used: bool) -> bool {
    off && !used && began.zip(started).is_some_and(|(session, program)| program - session < WITH_IT)
}

impl Quiet {
    /// Another window is in front.
    pub fn saw(&self, front: HWND) {
        if let Some(path) = process_path(window_pid(front)) {
            self.used.borrow_mut().insert(name_of(&path));
        }
    }

    pub fn hear(&self, asleep: Vec<u32>, tray: &Tray) {
        self.told.replace(asleep);
        self.arrange(tray);
    }

    /// Once a second.
    pub fn look(&self, tray: &Tray) {
        // Without it nobody sleeps by a mode, and nobody would say so.
        if !self.told.borrow().is_empty() && ipc::find(ipc::SUPERVISOR_CLASS).is_none() {
            self.told.borrow_mut().clear();
            self.turn.set(0);
        }
        if self.turn.get().is_multiple_of(EVERY) {
            self.arrange(tray);
        }
        self.turn.set(self.turn.get().wrapping_add(1));
    }

    fn arrange(&self, tray: &Tray) {
        let owners = tray.owners();
        let mut silent: HashSet<u32> = self.told.borrow().iter().copied().collect();
        silent.extend(process::asleep(&owners));
        if self.began.get().is_none() {
            self.began.set(session_began());
        }
        let off = turned_off();
        if !off.is_empty() {
            let mut used = self.used.borrow_mut();
            used.extend(tasks::app_windows().into_iter().filter_map(|h| process_path(window_pid(h))).map(|p| name_of(&p)));
            for pid in owners.iter().filter(|p| !silent.contains(p)).copied().collect::<Vec<_>>() {
                let Some(name) = process_path(pid).map(|p| name_of(&p)) else { continue };
                if off.contains(&name) && is_unwanted(true, self.began.get(), started(pid), used.contains(&name)) {
                    silent.insert(pid);
                }
            }
        }
        tray.silence(&silent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_nobody_wanted_is_out_of_the_bar() {
        const MINUTE: i64 = 60 * 10_000_000;
        let (session, early, late) = (Some(1000 * MINUTE), Some(1001 * MINUTE), Some(1060 * MINUTE));
        assert!(is_unwanted(true, session, early, false));
        // Opened by hand later, looked at, or left on by the user.
        assert!(!is_unwanted(true, session, late, false) && !is_unwanted(true, session, early, true) && !is_unwanted(false, session, early, false));
        // When it cannot be known, it is seen.
        assert!(!is_unwanted(true, None, early, false) && !is_unwanted(true, session, None, false));
    }

    #[test]
    fn the_program_behind_a_command_is_found() {
        assert_eq!(opened_by(r#""C:\Users\a\Discord\Update.exe" --processStart Discord.exe --process-start-args "x""#), "discord.exe");
        assert_eq!(opened_by(r"C:\Program Files\CyberGhost 8\Dashboard.exe /autostart /min"), "dashboard.exe");
    }

    /// Only reads.
    #[test]
    fn this_session_has_a_beginning() {
        let (began, own) = (session_began().unwrap(), started(std::process::id()).unwrap());
        println!("APAGADOS {:?}, sesion hace {} min", turned_off(), (own - began) / (60 * 10_000_000));
        assert!(began < own);
    }
}
