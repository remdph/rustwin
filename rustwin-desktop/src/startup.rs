//! What Windows leaves to the desktop when someone signs in: opening the programs that start on their own.
//!
//! Windows has a program for it (`runonce /AlternateShellStartup`), but it opens those that the user has turned off too:
//! only Explorer looks at that list, so here it is looked at as Explorer does. Each part is noted down where Explorer
//! does it, so that none of them runs twice in a session, whoever the desktop is.

use std::path::{Path, PathBuf};
use std::time::Duration;
use rustwin_core::reg::{self, HKCU, HKEY, HKLM};
use rustwin_core::{log, process};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::core::Result;

const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const CURRENT: &str = r"Software\Microsoft\Windows\CurrentVersion";
const CURRENT_32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion";
/// Between one and the next, so that the desktop answers meanwhile.
const APART: Duration = Duration::from_millis(150);
const REGISTRY_DONE: &str = "RunStuffHasBeenRun";
const FOLDERS_DONE: &str = "StartupHasBeenRun";

/// What Explorer keeps about this session. It goes when the session ends.
fn session() -> Result<String> {
    let mut id = 0;
    unsafe { ProcessIdToSessionId(std::process::id(), &mut id)? };
    Ok(format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\{id}"))
}

/// Whether the user left it on. The first byte says it, and there is nothing until something changes it.
fn is_on(state: Option<&[u8]>) -> bool {
    state.and_then(|s| s.first()).is_none_or(|first| first & 1 == 0)
}

pub fn is_left_on(root: HKEY, list: &str, name: &str) -> bool {
    is_on(reg::binary(root, &format!(r"{APPROVED}\{list}"), name).as_deref())
}

/// The commands of the registry that have to run each time, in the order of Explorer: first those of everybody.
fn in_registry() -> Vec<(String, String)> {
    let mut found = Vec::new();
    for (root, base, list) in [(HKLM, CURRENT, Some("Run")), (HKLM, CURRENT_32, Some("Run32")), (HKCU, CURRENT, Some("Run")), (HKLM, CURRENT, None), (HKCU, CURRENT, None)] {
        // Those of a policy have no list of what is off: the user does not decide on them.
        let key = if list.is_some() { format!(r"{base}\Run") } else { format!(r"{base}\Policies\Explorer\Run") };
        for name in reg::names(root, &key) {
            let command = reg::string(root, &key, &name).unwrap_or_default();
            if !command.trim().is_empty() && list.is_none_or(|list| is_left_on(root, list, &name)) {
                found.push((name, command));
            }
        }
    }
    found
}

/// Those of this user that run once. They are taken out before, so that one that fails does not come back every time.
fn once() -> Vec<(String, String)> {
    let key = format!(r"{CURRENT}\RunOnce");
    let take = |name: String| {
        let command = reg::string(HKCU, &key, &name)?;
        reg::delete_value(HKCU, &key, &name).ok()?;
        Some((name, command)).filter(|(_, c)| !c.trim().is_empty())
    };
    reg::names(HKCU, &key).into_iter().filter_map(take).collect()
}

fn open_command(name: &str, command: &str) {
    log!("startup: {name}");
    if let Err(e) = process::spawn_line(command) {
        // It may not be a program, or need an administrator.
        let (program, arguments) = process::split(command);
        if !process::open(None, &program, &arguments) {
            log!("startup: {name}: {e}");
        }
    }
}

fn folders() -> impl Iterator<Item = (HKEY, PathBuf)> {
    const INSIDE: &str = r"Microsoft\Windows\Start Menu\Programs\Startup";
    let folder = |variable: &str| Some(PathBuf::from(std::env::var_os(variable)?).join(INSIDE));
    [(HKCU, folder("APPDATA")), (HKLM, folder("ProgramData"))].into_iter().filter_map(|(root, f)| Some((root, f?)))
}

fn is_hidden(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    path.metadata().is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_HIDDEN.0 != 0)
}

/// What the Startup folders have that has to be opened.
fn in_folders() -> Vec<PathBuf> {
    let mut found = Vec::new();
    for (root, folder) in folders() {
        for path in std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()) {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if !name.eq_ignore_ascii_case("desktop.ini") && !is_hidden(&path) && is_left_on(root, "StartupFolder", &name) {
                found.push(path);
            }
        }
    }
    found
}

/// Opens everything that has to start with the session and has not started yet.
pub fn run() {
    let session = match session() {
        Ok(session) => session,
        Err(e) => return log!("startup: {e}"),
    };
    let done = format!(r"{session}\{REGISTRY_DONE}");
    if !reg::exists(HKCU, &done) {
        if let Err(e) = reg::create_volatile(HKCU, &done) {
            log!("startup: {e}");
        }
        std::thread::spawn(|| {
            // Those of everybody that run once need an administrator to be taken out: Windows does it, as with Explorer.
            if !reg::names(HKLM, &format!(r"{CURRENT}\RunOnce")).is_empty() {
                let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or(r"C:\Windows".into())).join("System32");
                if let Err(e) = process::spawn(&system.join("runonce.exe"), "/Explorer") {
                    log!("startup: {e}");
                }
            }
            for (name, command) in in_registry().into_iter().chain(once()) {
                open_command(&name, &command);
                std::thread::sleep(APART);
            }
        });
    }
    let done = format!(r"{session}\{FOLDERS_DONE}");
    if reg::exists(HKCU, &done) {
        return;
    }
    if let Err(e) = reg::create_volatile(HKCU, &done) {
        log!("startup: {e}");
    }
    for path in in_folders() {
        log!("startup: {}", path.display());
        process::open(None, &path.to_string_lossy(), "");
    }
}

#[cfg(test)]
mod tests {
    use super::{CURRENT, HKCU, HKLM, in_registry, is_left_on, is_on, reg};

    #[test]
    fn what_was_turned_off_stays_closed() {
        assert!(is_on(None) && is_on(Some(&[])) && is_on(Some(&[2, 0, 0])) && is_on(Some(&[6])));
        assert!(!is_on(Some(&[3, 0, 0, 0, 1])) && !is_on(Some(&[7])));
    }

    /// Only reads.
    #[test]
    fn nothing_that_is_off_in_this_computer_would_open() {
        let opens = in_registry();
        for (root, list) in [(HKCU, "Run"), (HKLM, "Run")] {
            for name in reg::names(root, &format!(r"{CURRENT}\Run")) {
                let on = is_left_on(root, list, &name);
                println!("INICIO {name}: {}", if on { "se abre" } else { "no se abre" });
                assert_eq!(opens.iter().any(|(n, _)| *n == name), on, "{name}");
            }
        }
    }
}
