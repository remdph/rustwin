//! Everything that starts with Windows, by each of the ways that it has, and how to turn it off without losing it.

use crate::services::{self, Start};
use rustwin_core::i18n::{fill, tr};
use rustwin_core::reg::{self, HKCU, HKEY, HKLM};
use rustwin_core::win::{file_description, file_maker, from_wide};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, ERROR_SUCCESS, VARIANT_BOOL};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Registry::{KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW};
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Variant::VARIANT;
use windows::core::{BSTR, HSTRING, Interface};

/// The tabs, by the way things start.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Programs,
    Store,
    Tasks,
    Services,
    Drivers,
    Inside,
}

impl Kind {
    pub const ALL: [Self; 6] = [Self::Programs, Self::Store, Self::Tasks, Self::Services, Self::Drivers, Self::Inside];

    pub fn title(self) -> &'static str {
        match self {
            Self::Programs => tr("Programs", "Programas"),
            Self::Store => tr("Store apps", "De la Tienda"),
            Self::Tasks => tr("Tasks", "Tareas"),
            Self::Services => tr("Services", "Servicios"),
            Self::Drivers => tr("Drivers", "Controladores"),
            Self::Inside => tr("Inside Windows", "Internos"),
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Self::Programs => tr("They open when you sign in: from the registry and from the Startup folders.", "Se abren al iniciar sesión: desde el registro y las carpetas Inicio."),
            Self::Store => tr("Applications of the Microsoft Store that ask to open on their own.", "Aplicaciones de Microsoft Store que piden abrirse solas."),
            Self::Tasks => tr("Windows opens them at an hour, when you sign in or when something happens.", "Windows las abre a una hora, al iniciar sesión o cuando pasa algo."),
            Self::Services => tr("They run in the background, with or without anybody signed in.", "Funcionan de fondo, haya o no alguien con la sesión iniciada."),
            Self::Drivers => tr("They make the devices work. Turning off the wrong one can leave the computer without one of them.", "Hacen funcionar los dispositivos. Apagar el que no es puede dejarte sin alguno."),
            Self::Inside => tr("Corners of Windows from which programs also start. What Windows itself puts there cannot be touched.", "Rincones de Windows desde los que también arrancan programas. Lo que pone el propio Windows no se toca."),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Entry {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    /// What it runs.
    pub detail: String,
    pub path: String,
    pub maker: String,
    pub on: bool,
    /// When it starts, in words.
    pub when: String,
    /// The word of [`Start`], for the services.
    pub start: String,
    pub running: bool,
    /// Windows needs it as it is.
    pub locked: bool,
}

/// How each one is turned on and off.
#[derive(Clone, Debug)]
enum How {
    /// As the Task Manager does it: Windows has a list of those that are off.
    Listed { root: HKEY, list: &'static str, name: String },
    /// Windows has no way. Its value goes to a key next to it, where nobody looks at it, and comes back.
    Moved { root: HKEY, key: String, name: String },
    Number { root: HKEY, key: String, name: &'static str, on: u32, off: u32 },
    Service { name: String },
    Task { path: String },
    Nothing,
}

const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const ASIDE: &str = "RustWinDisabled";
const BEFORE: &str = r"SOFTWARE\RustWin\Starters";

/// Where Windows keeps what opens instead of a program, and that program. It may be for all those with that name, or only for
/// the one of a folder, in a key inside.
fn instead() -> Vec<(String, String)> {
    const BASES: [&str; 2] = [r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options", r"SOFTWARE\WOW6432Node\Microsoft\Windows NT\CurrentVersion\Image File Execution Options"];
    let mut found = Vec::new();
    for base in BASES {
        for program in reg::keys(HKLM, base) {
            let key = format!(r"{base}\{program}");
            found.extend(reg::keys(HKLM, &key).into_iter().filter(|k| k != ASIDE).map(|k| (format!(r"{key}\{k}"), program.clone())));
            found.push((key, program));
        }
    }
    found
}

/// The programs that only open through the one of a service, or through another that comes with it. Some cleaners put others
/// to sleep like this: without the service they do not open at all, and nothing says why.
pub fn open_through(path: &str) -> Vec<String> {
    through(path, instead().into_iter().filter_map(|(key, program)| Some((program, reg::string(HKLM, &key, "Debugger")?))))
}

fn through(path: &str, all: impl Iterator<Item = (String, String)>) -> Vec<String> {
    let folder = |path: &str| Path::new(path).parent().map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
    let (mine, windows) = (folder(path), std::env::var("SystemRoot").unwrap_or_default().to_lowercase());
    if mine.is_empty() || mine.starts_with(&windows) {
        return Vec::new();
    }
    let mut all: Vec<String> = all.filter(|(_, command)| folder(&rustwin_core::process::split(command).0) == mine).map(|(program, _)| program.trim_end_matches(".exe").to_owned()).collect();
    all.sort();
    all.dedup();
    all
}

struct Found {
    entry: Entry,
    how: How,
}

/// Remembers what each file says about itself: many services share one.
#[derive(Default)]
struct Files(HashMap<String, (String, String)>);

impl Files {
    fn of(&mut self, path: &str) -> (String, String) {
        let read = || (file_description(Path::new(path)).unwrap_or_default(), file_maker(Path::new(path)).unwrap_or_default());
        self.0.entry(path.to_lowercase()).or_insert_with(read).clone()
    }
}

fn expand(path: &str) -> String {
    let mut buffer = [0u16; 2048];
    unsafe { windows::Win32::System::Environment::ExpandEnvironmentStringsW(&HSTRING::from(path), Some(&mut buffer)) };
    from_wide(&buffer)
}

/// The program of a command, with or without quotes, and as drivers write it.
fn program(command: &str) -> String {
    let command = expand(command.trim());
    let windows = std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into());
    let path = if let Some(rest) = command.strip_prefix('"') {
        rest.split('"').next().unwrap_or_default().to_owned()
    } else {
        let lower = command.to_lowercase();
        let end = [".exe", ".sys", ".cmd", ".bat", ".dll", ".vbs", ".scr"].iter().filter_map(|e| lower.find(e).map(|i| i + e.len())).min();
        command[..end.or(command.find(' ')).unwrap_or(command.len())].to_owned()
    };
    let lower = path.to_lowercase();
    match () {
        _ if lower.starts_with(r"\??\") => path[4..].to_owned(),
        _ if lower.starts_with(r"\systemroot\") => format!(r"{windows}\{}", &path[12..]),
        _ if lower.starts_with(r"system32\") || lower.starts_with(r"syswow64\") => format!(r"{windows}\{path}"),
        // Without a folder, it is one of Windows, in one of its two places.
        _ if !path.is_empty() && !path.contains('\\') => {
            let first = format!(r"{windows}\{path}");
            if Path::new(&first).is_file() { first } else { format!(r"{windows}\System32\{path}") }
        }
        _ => path,
    }
}

// Values of the registry as they are, whatever their type.

fn raw(root: HKEY, key: &str, name: &str) -> Option<(REG_VALUE_TYPE, Vec<u8>)> {
    unsafe {
        let mut open = HKEY::default();
        if RegOpenKeyExW(root, &HSTRING::from(key), None, KEY_QUERY_VALUE, &mut open) != ERROR_SUCCESS {
            return None;
        }
        let (name, mut kind, mut size) = (HSTRING::from(name), REG_VALUE_TYPE::default(), 0);
        let mut data = Vec::new();
        let mut read = RegQueryValueExW(open, &name, None, Some(&mut kind), None, Some(&mut size)) == ERROR_SUCCESS;
        if read {
            data = vec![0u8; size as usize];
            read = RegQueryValueExW(open, &name, None, Some(&mut kind), Some(data.as_mut_ptr()), Some(&mut size)) == ERROR_SUCCESS;
        }
        let _ = RegCloseKey(open);
        read.then_some((kind, data))
    }
}

/// The texts of a value: one, or several in a row.
fn texts(root: HKEY, key: &str, name: &str) -> Vec<String> {
    let Some((_, data)) = raw(root, key, name) else { return Vec::new() };
    let wide: Vec<u16> = data.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    wide.split(|c| *c == 0).filter(|t| !t.is_empty()).map(String::from_utf16_lossy).collect()
}

fn carry(root: HKEY, from: &str, to: &str, name: &str) -> Result<(), String> {
    let (kind, data) = raw(root, from, name).ok_or("it is not there")?;
    unsafe {
        let mut open = HKEY::default();
        let done = RegCreateKeyExW(root, &HSTRING::from(to), None, None, REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut open, None);
        if done != ERROR_SUCCESS {
            return Err(windows::core::Error::from_hresult(done.to_hresult()).message());
        }
        let done = RegSetValueExW(open, &HSTRING::from(name), None, kind, Some(&data));
        let _ = RegCloseKey(open);
        if done != ERROR_SUCCESS {
            return Err(windows::core::Error::from_hresult(done.to_hresult()).message());
        }
    }
    // Only once it is safe in the other place.
    reg::delete_value(root, from, name)
}

fn place(root: HKEY) -> &'static str {
    if root == HKCU { "HKCU" } else { "HKLM" }
}

fn is_listed_on(root: HKEY, list: &str, name: &str) -> bool {
    reg::binary(root, &format!(r"{APPROVED}\{list}"), name).and_then(|s| s.first().copied()).is_none_or(|first| first & 1 == 0)
}

struct Look {
    files: Files,
    found: Vec<Found>,
}

impl Look {
    #[allow(clippy::too_many_arguments)]
    fn put(&mut self, kind: Kind, id: String, name: &str, command: &str, when: &str, on: bool, how: How) -> &mut Entry {
        let path = if command.is_empty() { String::new() } else { program(command) };
        let (title, maker) = if path.is_empty() { Default::default() } else { self.files.of(&path) };
        let own = [Kind::Services, Kind::Drivers, Kind::Tasks, Kind::Store].contains(&kind);
        let name = if own || title.is_empty() { name.to_owned() } else { title };
        let locked = matches!(how, How::Nothing);
        self.found.push(Found { entry: Entry { id, kind, name, detail: expand(command), path, maker, on, when: when.to_owned(), start: String::new(), running: false, locked }, how });
        &mut self.found.last_mut().unwrap().entry
    }

    /// The values of a key, each one a command, and those that are aside.
    fn commands(&mut self, kind: Kind, root: HKEY, key: &str, when: &str, listed: Option<&'static str>) {
        for name in reg::names(root, key) {
            let command = texts(root, key, &name).join(" ");
            let id = format!(r"{}\{key}\{name}", place(root));
            match listed {
                Some(list) => drop(self.put(kind, id, &name, &command, when, is_listed_on(root, list, &name), How::Listed { root, list, name: name.clone() })),
                None => drop(self.put(kind, id, &name, &command, when, true, How::Moved { root, key: key.to_owned(), name: name.clone() })),
            }
        }
        let aside = format!(r"{key}\{ASIDE}");
        for name in reg::names(root, &aside) {
            let command = texts(root, &aside, &name).join(" ");
            self.put(kind, format!(r"{}\{key}\{name}", place(root)), &name, &command, when, false, How::Moved { root, key: key.to_owned(), name: name.clone() });
        }
    }

    /// One value of a key that runs something, on or aside.
    fn value(&mut self, root: HKEY, key: &str, name: &str, title: &str, when: &str) {
        for (from, on) in [(key.to_owned(), true), (format!(r"{key}\{ASIDE}"), false)] {
            let command = texts(root, &from, name).join(" ");
            if !command.trim().is_empty() {
                let entry = self.put(Kind::Inside, format!(r"{}\{key}\{name}", place(root)), title, &command, when, on, How::Moved { root, key: key.to_owned(), name: name.to_owned() });
                entry.name = title.to_owned();
            }
        }
    }

    /// Something that is only shown.
    fn fixed(&mut self, id: String, title: &str, command: &str, when: &str) {
        let entry = self.put(Kind::Inside, id, title, command, when, true, How::Nothing);
        entry.name = title.to_owned();
    }

    fn programs(&mut self) {
        let (sign_in, once) = (tr("When you sign in", "Al iniciar sesión"), tr("Once, the next time", "Una vez, la próxima"));
        const CURRENT: &str = r"Software\Microsoft\Windows\CurrentVersion";
        const CURRENT_32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion";
        self.commands(Kind::Programs, HKCU, &format!(r"{CURRENT}\Run"), sign_in, Some("Run"));
        self.commands(Kind::Programs, HKLM, &format!(r"{CURRENT}\Run"), sign_in, Some("Run"));
        self.commands(Kind::Programs, HKLM, &format!(r"{CURRENT_32}\Run"), sign_in, Some("Run32"));
        for (root, base) in [(HKCU, CURRENT), (HKLM, CURRENT), (HKLM, CURRENT_32)] {
            self.commands(Kind::Programs, root, &format!(r"{base}\RunOnce"), once, None);
            self.commands(Kind::Programs, root, &format!(r"{base}\RunServices"), sign_in, None);
            self.commands(Kind::Programs, root, &format!(r"{base}\Policies\Explorer\Run"), sign_in, None);
        }
        for part in reg::keys(HKLM, &format!(r"{CURRENT}\RunOnceEx")).into_iter().filter(|k| k != ASIDE) {
            self.commands(Kind::Programs, HKLM, &format!(r"{CURRENT}\RunOnceEx\{part}"), once, None);
        }
        for (root, variable) in [(HKCU, "APPDATA"), (HKLM, "ProgramData")] {
            let folder = std::env::var_os(variable).map(|v| PathBuf::from(v).join(r"Microsoft\Windows\Start Menu\Programs\Startup"));
            for path in folder.and_then(|f| std::fs::read_dir(f).ok()).into_iter().flatten().flatten().map(|e| e.path()) {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                if name.eq_ignore_ascii_case("desktop.ini") {
                    continue;
                }
                let title = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                let how = How::Listed { root, list: "StartupFolder", name: name.clone() };
                let entry = self.put(Kind::Programs, format!(r"folder\{}\{name}", place(root)), &title, "", sign_in, is_listed_on(root, "StartupFolder", &name), how);
                (entry.path, entry.detail) = (path.to_string_lossy().into_owned(), path.to_string_lossy().into_owned());
            }
        }
    }

    fn store(&mut self) {
        const DATA: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";
        for package in reg::keys(HKCU, DATA) {
            for task in reg::keys(HKCU, &format!(r"{DATA}\{package}")) {
                let key = format!(r"{DATA}\{package}\{task}");
                // Only what starts on its own has both.
                let (Some(state), Some(_)) = (reg::dword(HKCU, &key, "State"), reg::dword(HKCU, &key, "LastDisabledTime").or(reg::dword(HKCU, &key, "UserEnabledStartupOnce"))) else { continue };
                let name = package.split('_').next().unwrap_or(&package);
                let title = name.split('.').next_back().filter(|n| n.len() > 3).unwrap_or(name);
                // By a policy, or by the user: 2 and 4 are on.
                let how = if state >= 3 { How::Nothing } else { How::Number { root: HKCU, key: key.clone(), name: "State", on: 2, off: 1 } };
                let entry = self.put(Kind::Store, format!(r"store\{package}\{task}"), title, "", tr("When you sign in", "Al iniciar sesión"), state == 2 || state == 4, how);
                entry.detail = format!("{package} · {task}");
                entry.maker = if name.starts_with("Microsoft") { "Microsoft".into() } else { String::new() };
            }
        }
    }

    fn services(&mut self, drivers: bool) {
        for service in services::all(drivers) {
            let when = match service.start {
                Start::Boot => tr("Before Windows", "Antes que Windows"),
                Start::System => tr("With Windows", "Con Windows"),
                Start::Automatic => tr("Automatic", "Automático"),
                Start::Later => tr("Automatic, a while later", "Automático, un rato después"),
                Start::Manual if service.called => tr("When something calls it", "Cuando algo lo llama"),
                Start::Manual => tr("When it is needed", "Cuando hace falta"),
                Start::Off => tr("Off", "Apagado"),
            };
            // Those of Windows that everything else rests on, and what is before Windows itself.
            let locked = service.start == Start::Boot || !drivers && is_needed(&service.name);
            let how = if locked { How::Nothing } else { How::Service { name: service.name.clone() } };
            let kind = if drivers { Kind::Drivers } else { Kind::Services };
            let entry = self.put(kind, format!(r"service\{}", service.name), &service.title, &service.command, when, service.start != Start::Off, how);
            (entry.start, entry.running) = (service.start.word().to_owned(), service.running);
            // Most of them live inside one program of Windows, and say in the registry which part is theirs.
            if entry.path.to_lowercase().ends_with(r"\svchost.exe") {
                let part = texts(HKLM, &format!(r"SYSTEM\CurrentControlSet\Services\{}\Parameters", service.name), "ServiceDll");
                if let Some(part) = part.first().map(|p| expand(p)) {
                    entry.path.clone_from(&part);
                    entry.detail = part;
                }
            }
            let path = entry.path.clone();
            let maker = self.files.of(&path).1;
            self.found.last_mut().unwrap().entry.maker = maker;
        }
    }

    fn tasks(&mut self) -> windows::core::Result<()> {
        let root = rustwin_keyboard::everywhere::tasks()?;
        let mut folders = vec![root];
        while let Some(folder) = folders.pop() {
            unsafe {
                let inside = folder.GetFolders(0)?;
                for i in 1..=inside.Count()? {
                    folders.push(inside.get_Item(&VARIANT::from(i))?);
                }
                let tasks = folder.GetTasks(TASK_ENUM_HIDDEN.0)?;
                for i in 1..=tasks.Count()? {
                    let task = tasks.get_Item(&VARIANT::from(i))?;
                    // One that cannot be read does not hide the others.
                    let _ = self.task(&task);
                }
            }
        }
        Ok(())
    }

    unsafe fn task(&mut self, task: &IRegisteredTask) -> windows::core::Result<()> {
        unsafe {
            let text = |t: &BSTR| String::from_utf16_lossy(t);
            let (name, path) = (text(&task.Name()?), text(&task.Path()?));
            let about = task.Definition()?;
            let triggers = about.Triggers()?;
            let mut count = 0;
            triggers.Count(&mut count)?;
            let mut when = Vec::new();
            for i in 1..=count {
                let mut kind = TASK_TRIGGER_TYPE2::default();
                triggers.get_Item(i)?.Type(&mut kind)?;
                when.push(match kind {
                    TASK_TRIGGER_BOOT => tr("When Windows starts", "Al arrancar Windows"),
                    TASK_TRIGGER_LOGON => tr("When you sign in", "Al iniciar sesión"),
                    TASK_TRIGGER_IDLE => tr("When nobody uses the computer", "Cuando nadie usa el equipo"),
                    TASK_TRIGGER_TIME | TASK_TRIGGER_DAILY | TASK_TRIGGER_WEEKLY | TASK_TRIGGER_MONTHLY | TASK_TRIGGER_MONTHLYDOW => tr("At its hour", "A su hora"),
                    _ => tr("When something happens", "Cuando pasa algo"),
                });
            }
            when.dedup();
            // Without anything that starts it, it only runs when somebody asks for it.
            if when.is_empty() {
                when.push(tr("When it is asked for", "Cuando se le pide"));
            }
            let actions = about.Actions()?;
            let mut command = String::new();
            let mut count = 0;
            actions.Count(&mut count)?;
            if count > 0
                && let Ok(run) = actions.get_Item(1)?.cast::<IExecAction>()
            {
                let (mut program, mut arguments) = (BSTR::new(), BSTR::new());
                run.Path(&mut program)?;
                let _ = run.Arguments(&mut arguments);
                command = format!("{} {}", text(&program), text(&arguments)).trim().to_owned();
            }
            let on = task.Enabled()?.as_bool();
            let running = task.State()? == TASK_STATE_RUNNING;
            // Those of RustWin are what makes this work.
            let how = if path.starts_with(r"\RustWin ") { How::Nothing } else { How::Task { path: path.clone() } };
            let entry = self.put(Kind::Tasks, format!("task{path}"), &name, &command, &when.join(" · "), on, how);
            entry.running = running;
            if path.starts_with(r"\Microsoft\Windows\") {
                entry.maker = "Microsoft Windows".into();
            }
            if entry.detail.is_empty() {
                entry.detail = path;
            }
        }
        Ok(())
    }

    /// The other ways, that few programs should use, and that bad ones like.
    fn inside(&mut self) {
        let sign_in = tr("When you sign in", "Al iniciar sesión");
        let start = tr("When Windows starts", "Al arrancar Windows");
        const LOGON: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon";
        for (root, name, title) in [(HKLM, "Userinit", tr("What prepares the session", "Lo que prepara la sesión")), (HKLM, "Shell", tr("The desktop, for everybody", "El escritorio, para todos")), (HKCU, "Shell", tr("The desktop of this user", "El escritorio de este usuario")), (HKLM, "VmApplet", "VmApplet")] {
            let command = texts(root, LOGON, name).join(" ");
            if !command.is_empty() {
                self.fixed(format!(r"{}\{LOGON}\{name}", place(root)), title, &command, sign_in);
            }
        }
        self.value(HKLM, LOGON, "Taskman", tr("Another task manager", "Otro administrador de tareas"), sign_in);
        const WINDOWS: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Windows";
        for name in ["Load", "Run"] {
            self.value(HKCU, WINDOWS, name, &format!("Windows · {name}"), sign_in);
        }
        self.value(HKCU, "Environment", "UserInitMprLogonScript", tr("Sign-in script", "Script de inicio de sesión"), sign_in);
        const MANAGER: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager";
        for name in ["BootExecute", "SetupExecute", "Execute"] {
            for command in texts(HKLM, MANAGER, name) {
                self.fixed(format!(r"HKLM\{MANAGER}\{name}\{command}"), &command, "", tr("Before Windows", "Antes que Windows"));
            }
        }
        for key in [r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Windows", r"SOFTWARE\WOW6432Node\Microsoft\Windows NT\CurrentVersion\Windows"] {
            let libraries = texts(HKLM, key, "AppInit_DLLs").join(" ");
            if !libraries.trim().is_empty() {
                let on = reg::dword(HKLM, key, "LoadAppInit_DLLs") == Some(1);
                let how = How::Number { root: HKLM, key: key.to_owned(), name: "LoadAppInit_DLLs", on: 1, off: 0 };
                let entry = self.put(Kind::Inside, format!(r"HKLM\{key}\AppInit_DLLs"), "AppInit_DLLs", &libraries, tr("With each program", "Con cada programa"), on, how);
                entry.name = tr("Libraries put into every program", "Bibliotecas que se meten en cada programa").into();
            }
        }
        self.commands(Kind::Inside, HKLM, &format!(r"{MANAGER}\AppCertDlls"), tr("With each program", "Con cada programa"), None);
        for base in [r"SOFTWARE\Microsoft\Active Setup\Installed Components", r"SOFTWARE\WOW6432Node\Microsoft\Active Setup\Installed Components"] {
            for part in reg::keys(HKLM, base) {
                let key = format!(r"{base}\{part}");
                let title = reg::string(HKLM, &key, "").filter(|t| !t.is_empty()).unwrap_or(part);
                self.value(HKLM, &key, "StubPath", &title, tr("Once for each user", "Una vez para cada usuario"));
                // Those of Windows prepare the session of a new user. Many do not even say which program they are.
                let id = format!(r"HKLM\{key}\StubPath");
                if let Some(one) = self.found.last_mut().filter(|f| f.entry.id == id && (f.entry.maker.is_empty() || f.entry.maker.contains("Microsoft"))) {
                    (one.how, one.entry.locked) = (How::Nothing, true);
                }
            }
        }
        for (key, program) in instead() {
            self.value(HKLM, &key, "Debugger", &fill(tr("Instead of {}", "En lugar de {}"), &[&program]), &fill(tr("When {} opens", "Al abrirse {}"), &[&program]));
        }
        const ENDS: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\SilentProcessExit";
        for program in reg::keys(HKLM, ENDS) {
            self.value(HKLM, &format!(r"{ENDS}\{program}"), "MonitorProcess", &fill(tr("After {}", "Después de {}"), &[&program]), &fill(tr("When {} closes", "Al cerrarse {}"), &[&program]));
        }
        const LSA: &str = r"SYSTEM\CurrentControlSet\Control\Lsa";
        for (key, name) in [(LSA.to_owned(), "Authentication Packages"), (LSA.to_owned(), "Notification Packages"), (format!(r"{LSA}\OSConfig"), "Security Packages")] {
            for part in texts(HKLM, &key, name).into_iter().filter(|p| p.trim_matches('"').len() > 1) {
                self.fixed(format!(r"HKLM\{key}\{name}\{part}"), &format!("{} · {part}", tr("Signing in", "Inicio de sesión")), &format!("{part}.dll"), start);
            }
        }
        const PRINT: &str = r"SYSTEM\CurrentControlSet\Control\Print\Monitors";
        for part in reg::keys(HKLM, PRINT) {
            let driver = texts(HKLM, &format!(r"{PRINT}\{part}"), "Driver").join(" ");
            self.fixed(format!(r"HKLM\{PRINT}\{part}"), &format!("{} · {part}", tr("Printing", "Impresión")), &driver, start);
        }
        for (root, moment) in [(HKLM, "Startup"), (HKLM, "Shutdown"), (HKCU, "Logon"), (HKCU, "Logoff")] {
            let base = format!(r"Software\Policies\Microsoft\Windows\System\Scripts\{moment}");
            for policy in reg::keys(root, &base) {
                for script in reg::keys(root, &format!(r"{base}\{policy}")) {
                    let command = texts(root, &format!(r"{base}\{policy}\{script}"), "Script").join(" ");
                    self.fixed(format!(r"{}\{base}\{policy}\{script}", place(root)), &fill(tr("Script of a policy ({})", "Script de una directiva ({})"), &[moment]), &command, if moment == "Startup" { start } else { sign_in });
                }
            }
        }
    }
}

/// Without them Windows does not start, or nobody can sign in.
const NEEDED: [&str; 38] = [
    "RpcSs", "RpcEptMapper", "DcomLaunch", "LSM", "SamSs", "PlugPlay", "Power", "ProfSvc", "UserManager", "Schedule", "EventLog", "EventSystem", "SENS", "CryptSvc", "KeyIso", "VaultSvc",
    "BrokerInfrastructure", "SystemEventsBroker", "TimeBrokerSvc", "CoreMessagingRegistrar", "StateRepository", "gpsvc", "nsi", "Dhcp", "Dnscache", "BFE", "mpssvc", "Winmgmt", "TrustedInstaller",
    "WinDefend", "SecurityHealthService", "wscsvc", "Netlogon", "NgcSvc", "NgcCtnrSvc", "camsvc", "AppXSvc", "msiserver",
];

pub fn is_needed(service: &str) -> bool {
    NEEDED.iter().any(|n| n.eq_ignore_ascii_case(service))
}

fn look(wanted: impl Fn(Kind) -> bool) -> Vec<Found> {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut look = Look { files: Files::default(), found: Vec::new() };
    for kind in Kind::ALL.into_iter().filter(|k| wanted(*k)) {
        match kind {
            Kind::Programs => look.programs(),
            Kind::Store => look.store(),
            Kind::Services => look.services(false),
            Kind::Drivers => look.services(true),
            Kind::Inside => look.inside(),
            Kind::Tasks => {
                if let Err(e) = look.tasks() {
                    rustwin_core::log!("tasks: {e}");
                }
            }
        }
    }
    look.found
}

/// All those of a kind. It takes a moment.
pub fn all(kind: Kind) -> Vec<Entry> {
    let mut all: Vec<Entry> = look(|k| k == kind).into_iter().map(|f| f.entry).collect();
    all.sort_by_key(|e| (!e.on, e.name.to_lowercase()));
    all
}

/// The kind of what has an identifier, so as not to look at everything.
fn kind_of(id: &str) -> impl Fn(Kind) -> bool + '_ {
    let begins = |with: &str| id.starts_with(with);
    move |kind| match kind {
        Kind::Services | Kind::Drivers => begins(r"service\"),
        Kind::Tasks => begins(r"task\"),
        Kind::Store => begins(r"store\"),
        Kind::Programs => begins(r"folder\") || begins("HK"),
        Kind::Inside => begins("HK"),
    }
}

fn find(id: &str) -> Result<Found, String> {
    look(kind_of(id)).into_iter().find(|f| f.entry.id == id).ok_or_else(|| tr("It is not there any more.", "Ya no está.").to_owned())
}

/// Whether only an administrator can change it.
pub fn is_for_everybody(id: &str) -> bool {
    !(id.starts_with("HKCU") || id.starts_with(r"store\") || id.starts_with(r"folder\HKCU"))
}

/// Whether something defends a service even from an administrator, as antivirus and private networks do with theirs. Some
/// say it in odd ways: that of Fortinet, that what was asked for is not right.
fn is_guarded(error: &windows::core::Error) -> bool {
    [ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER].iter().any(|e| e.to_hresult() == error.code())
}

/// Turns one on or off, or gives a service another way to start. It is looked for again: whoever asks only says which one
/// of those there are, and nothing else can be touched through here.
pub fn set(id: &str, to: &str) -> Result<(), String> {
    let Found { entry, how } = find(id)?;
    let on = to != "off";
    let said = |e: windows::core::Error| e.message();
    match how {
        How::Nothing => Err(tr("Windows needs it as it is.", "Windows lo necesita como está.").into()),
        How::Listed { root, list, name } => {
            let mut state = [0u8; 12];
            state[0] = if on { 2 } else { 3 };
            reg::set_binary(root, &format!(r"{APPROVED}\{list}"), &name, &state)
        }
        How::Moved { root, key, name } => {
            if on == entry.on {
                return Ok(());
            }
            let aside = format!(r"{key}\{ASIDE}");
            if on {
                carry(root, &aside, &key, &name)?;
                reg::delete_if_empty(root, &aside);
                Ok(())
            } else {
                carry(root, &key, &aside, &name)
            }
        }
        How::Number { root, key, name, on: yes, off } => reg::set_dword(root, &key, name, if on { yes } else { off }),
        How::Service { name } => {
            let before = || reg::string(HKLM, BEFORE, &name).and_then(|w| Start::from_word(&w));
            let start = match to {
                "on" => before().filter(|s| *s != Start::Off).unwrap_or(Start::Manual),
                word => Start::from_word(word).filter(|s| *s != Start::Boot).ok_or("unknown")?,
            };
            if start == Start::Off {
                // To come back to what it was.
                reg::set_string(HKLM, BEFORE, &name, &entry.start)?;
            }
            let done = services::set_start(&name, start);
            if done.is_err() || start != Start::Off {
                let _ = reg::delete_value(HKLM, BEFORE, &name);
            }
            done.map_err(|e| if is_guarded(&e) { tr("The program it belongs to does not let anybody change it. Turn it off from that program.", "El programa al que pertenece no deja que nadie lo cambie. Apágalo desde ese programa.").into() } else { said(e) })
        }
        How::Task { path } => unsafe {
            let root = rustwin_keyboard::everywhere::tasks().map_err(said)?;
            root.GetTask(&BSTR::from(path)).and_then(|t| t.SetEnabled(VARIANT_BOOL::from(on))).map_err(said)
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_found_in_their_commands() {
        let windows = std::env::var("SystemRoot").unwrap();
        for (command, path) in [
            (r#""C:\Program Files\A b\c.exe" --quiet "x""#, r"C:\Program Files\A b\c.exe".to_owned()),
            (r"C:\Program Files\A b\c.exe -k", r"C:\Program Files\A b\c.exe".to_owned()),
            (r"\??\C:\Drivers\d.sys", r"C:\Drivers\d.sys".to_owned()),
            (r"\SystemRoot\System32\drivers\e.sys", format!(r"{windows}\System32\drivers\e.sys")),
            (r"system32\drivers\f.sys", format!(r"{windows}\system32\drivers\f.sys")),
            ("userinit.exe,", format!(r"{windows}\System32\userinit.exe")),
            ("explorer.exe", format!(r"{windows}\explorer.exe")),
            ("", String::new()),
        ] {
            assert_eq!(program(command), path, "{command}");
        }
    }

    #[test]
    fn who_opens_through_a_service_is_known() {
        let cleaner = r#""C:\Program Files\Cleaner\Wakes.exe""#;
        let all = || [("game launcher.exe", cleaner), ("editor.exe", r"C:\Tools\debugger.exe -p"), ("another.exe", cleaner), ("another.exe", cleaner)].map(|(a, b)| (a.to_owned(), b.to_owned())).into_iter();
        assert_eq!(through(r"c:\program files\cleaner\service.exe", all()), ["another", "game launcher"]);
        // Everything that Windows brings is in the same folder.
        let windows = std::env::var("SystemRoot").unwrap();
        assert!(through(r"C:\Other\service.exe", all()).is_empty() && through("", all()).is_empty());
        assert!(through(&format!(r"{windows}\System32\svchost.exe"), [("a.exe".to_owned(), format!(r"{windows}\System32\b.exe"))].into_iter()).is_empty());
    }

    #[test]
    fn a_service_that_defends_itself_is_told_apart() {
        let error = |e: windows::Win32::Foundation::WIN32_ERROR| windows::core::Error::from_hresult(e.to_hresult());
        assert!(is_guarded(&error(ERROR_INVALID_PARAMETER)) && is_guarded(&error(ERROR_ACCESS_DENIED)));
        assert!(!is_guarded(&error(windows::Win32::Foundation::ERROR_SERVICE_DOES_NOT_EXIST)));
    }

    /// Only reads.
    #[test]
    fn this_computer_starts_things_in_many_ways() {
        let start = std::time::Instant::now();
        let all: Vec<Entry> = Kind::ALL.into_iter().flat_map(all).collect();
        println!("INICIO {} en {:?}", all.len(), start.elapsed());
        for kind in Kind::ALL {
            let some: Vec<&Entry> = all.iter().filter(|e| e.kind == kind).collect();
            println!("INICIO {kind:?}: {} ({} encendidos, {} fijos, {} sin ser de Microsoft)", some.len(), some.iter().filter(|e| e.on).count(), some.iter().filter(|e| e.locked).count(), some.iter().filter(|e| !e.maker.contains("Microsoft")).count());
        }
        let mut ids: Vec<&str> = all.iter().map(|e| e.id.as_str()).collect();
        ids.sort_unstable();
        let many = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), many, "two with the same name");
        assert!(all.iter().any(|e| e.kind == Kind::Services && e.locked) && all.iter().any(|e| e.kind == Kind::Tasks && !e.when.is_empty()));
        assert!(all.iter().all(|e| !e.name.is_empty()));
    }

    #[test]
    fn one_goes_aside_and_comes_back_as_it_was() {
        // In the key of this user for programs that run once, with a command that does nothing.
        const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\RunServices";
        const NAME: &str = "RustWin test";
        let there_was = reg::exists(HKCU, KEY);
        reg::set_string(HKCU, KEY, NAME, "cmd.exe /c rem").unwrap();
        let id = format!(r"HKCU\{KEY}\{NAME}");
        let on = || find(&id).map(|f| f.entry.on);
        assert_eq!(on(), Ok(true));
        set(&id, "off").unwrap();
        assert!(on() == Ok(false) && reg::string(HKCU, KEY, NAME).is_none());
        set(&id, "on").unwrap();
        assert!(on() == Ok(true) && reg::string(HKCU, KEY, NAME).as_deref() == Some("cmd.exe /c rem") && !reg::exists(HKCU, &format!(r"{KEY}\{ASIDE}")));
        reg::delete_value(HKCU, KEY, NAME).unwrap();
        if !there_was {
            reg::delete_if_empty(HKCU, KEY);
        }
        assert!(on().is_err() && set(r"service\RpcSs", "off").is_err());
    }
}
