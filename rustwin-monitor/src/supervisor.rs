//! The part of the monitor that runs as administrator, all the time: it carries out the modes, and does for the window
//! what Windows only lets an administrator do.
//!
//! The user gives permission once. A copy of this program goes to Program Files, where nobody else can change it, and a
//! task of Windows opens it each time that the user signs in. The window talks with it through a pipe that only that
//! user can open, and can ask for the few things that are here and nothing else: it never runs a command that it is told.
//! It only listens to the window of the Monitor: any other program of the user would get through it what Windows denies it.
//! What anybody can ask for is in [`rustwin_core::modes`].

use crate::engine::{self, Engine, Job, Report};
use crate::record;
use crate::starters::{self, Entry, Kind};
use crate::trust::goes_with;
use crate::tuning::{Mode, Tuning};
use rustwin_core::i18n::tr;
use rustwin_core::reg::{self, HKLM};
use rustwin_core::win::{Handle, create_window, process_path, register_class, run_message_loop, window_pid};
use rustwin_core::meters::frames::Count;
use rustwin_core::modes::{self, send};
use rustwin_core::{ipc, log, process};
use rustwin_keyboard::everywhere;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use windows::Win32::Foundation::{ERROR_PIPE_CONNECTED, GetLastError, HANDLE, HLOCAL, HWND, LPARAM, LRESULT, LocalFree, RECT, WPARAM};
use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAGS_AND_ATTRIBUTES, FlushFileBuffers, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::*;
use windows::Win32::System::TaskScheduler::{TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, SetProcessShutdownParameters, TerminateProcess};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BSTR, HSTRING, PCWSTR};

/// Its name in Program Files, for it to be told from the window.
const PROGRAM: &str = "rustwin-supervisor.exe";
pub const RUN: &str = "--supervisor";
pub const INSTALL: &str = modes::INSTALL;
pub const REMOVE: &str = "--remove-supervisor";

/// Changes when the window and the supervisor stop understanding each other. With another one it has to be installed again.
const PROTOCOL: u32 = 2;
const NAME: &str = if cfg!(debug_assertions) { "RustWin Dev" } else { "RustWin" };
const CLASS: PCWSTR = ipc::SUPERVISOR_CLASS;
const TIMER: usize = 1;
/// How often it looks at everybody. Who comes to the front does not wait for it.
const STEP: u32 = 1500;
/// The longest that is listened to.
const LONGEST: u64 = 64 << 10;

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase", tag = "do")]
pub enum Request {
    /// How it goes.
    Report,
    /// The mode to be in, with what each one does. It is kept here, where only an administrator writes.
    Mode { tuning: Tuning },
    /// What each mode does was changed, and it is not the one in use.
    Keep { tuning: Tuning },
    /// Another mode, as it was left the last time.
    Switch { mode: Mode },
    /// The frames of a program, since it began.
    Frames { pid: u32 },
    /// Writes down all that a mode does, and how the mouse takes it. Without a mode, it ends the recording there is.
    Record { tuning: Option<Tuning> },
    /// What starts with Windows, of a kind.
    Starters { kind: Kind },
    Set { id: String, to: String },
    End { pids: Vec<u32> },
    /// Who asks is a newer one: it takes the place of the copy.
    Renew,
    Quit,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Answer {
    /// Empty when it went well.
    pub trouble: String,
    pub report: Option<Report>,
    pub starters: Option<Vec<Entry>>,
    /// The processes that could not be ended.
    pub refused: Vec<u32>,
    pub frames: Option<u64>,
}

impl Request {
    /// Whether any program of the user can ask for it, and not only the window. See [`modes`].
    fn is_for_anybody(&self) -> bool {
        matches!(self, Self::Report | Self::Switch { .. } | Self::Frames { .. })
    }
}

static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);
/// The window that listens to Windows, for the threads that talk with the others.
static WINDOW: OnceLock<isize> = OnceLock::new();

/// One change at a time: services take a while, and another change in the middle would not know of them.
static CHANGING: Mutex<()> = Mutex::new(());

/// Changes something that has work to do with services. Meanwhile whoever has to wake up does.
fn change(run: impl FnOnce(&mut Engine) -> Vec<Job>) {
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    for job in with_engine(run).unwrap_or_default() {
        let outcome = job.run();
        with_engine(|e| e.note(job, outcome));
    }
}

/// The same, for a recording.
fn change_for(run: &mut dyn FnMut(&mut Engine) -> Vec<Job>) {
    change(|e| {
        let jobs = run(e);
        keep_looking();
        jobs
    });
}

/// What there is to know before a recording begins.
fn about(tuning: &Tuning) -> Vec<String> {
    let options = tuning.options(tuning.mode);
    let mut lines = vec![
        format!("supervisor: RustWin {}, permission {}, who sleeps wakes up alone {}", rustwin_core::releases::version(), rustwin_core::win::is_administrator(), crate::pace::wakes_alone()),
        format!("mode: {:?}; what the user chose: {}", tuning.mode, serde_json::to_string(tuning).unwrap_or_default()),
        format!("what it does: power plan {}, card {}, frees memory {}, waits for a game {}", options.plan, options.card, options.memory, options.wait),
        format!("services that it stops: {}", options.services.iter().map(|s| format!("{s}{}", if crate::services::is_running(s) { "" } else { " (it was not running)" })).collect::<Vec<_>>().join(", ")),
        format!("known to listen to the mouse or the keys: {}", engine::known_listeners()),
        "programs, and what the mode does with each one:".into(),
    ];
    lines.extend(engine::who_is_who(&options));
    let running = crate::services::all(false).into_iter().filter(|s| s.running).map(|s| s.name).collect::<Vec<_>>().join(", ");
    lines.push(format!("services running: {running}"));
    let drivers = crate::services::all(true).into_iter().filter(|s| s.running).map(|s| s.name).collect::<Vec<_>>().join(", ");
    lines.push(format!("drivers running: {drivers}"));
    lines
}

/// What came of looking at whether the mouse and the keys answer with somebody asleep.
fn answered(time: u64, late: bool) {
    with_engine(|e| e.answered(time, late));
}

fn with_engine<R>(run: impl FnOnce(&mut Engine) -> R) -> Option<R> {
    ENGINE.lock().unwrap_or_else(|e| e.into_inner()).as_mut().map(run)
}

// Installing it.

fn key() -> String {
    format!(r"SOFTWARE\{NAME}\Supervisor")
}

fn copy() -> Option<PathBuf> {
    everywhere::folder().map(|f| f.join(PROGRAM))
}

fn task(user: &str) -> BSTR {
    BSTR::from(format!("{NAME} Supervisor {user}"))
}

/// Whether the user gave it permission, and it understands this version.
pub fn is_ready() -> bool {
    let there = copy().filter(|_| reg::dword(HKLM, &key(), "Protocol") == Some(PROTOCOL)).filter(|p| p.exists());
    // One that would not listen to this window is as if it were not there.
    there.zip(std::env::current_exe().ok()).is_some_and(|(there, own)| goes_with(&there, &own))
}

fn description(program: &str, user: &str) -> String {
    let program = program.replace('&', "&amp;").replace('<', "&lt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Author>RustWin</Author><Description>Carries out the performance modes of RustWin Monitor, and what starts with Windows.</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="User"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="User"><Exec><Command>{program}</Command><Arguments>{RUN}</Arguments></Exec></Actions>
</Task>"#
    )
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Asks the one that is running to leave, and waits for it. One that does not listen is ended: what it had asleep wakes up
/// then, or when the next one begins.
fn dismiss() {
    if ask(&Request::Quit).is_ok() {
        std::thread::sleep(Duration::from_millis(600));
    }
    let is_one = |pid: &u32| process_path(*pid).is_some_and(|p| p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with(PROGRAM)));
    for pid in everywhere::folder().map(|f| process::running_in(&f)).unwrap_or_default().into_iter().filter(is_one) {
        end(pid);
    }
}

/// Puts a program where the copy is. One in use cannot be written over, but it can be put aside.
fn replace_with(program: &Path) -> Result<PathBuf, String> {
    let place = copy().ok_or("no program files")?;
    let (new, old) = (place.with_extension("new"), place.with_extension("exe.old"));
    std::fs::copy(program, &new).map_err(text)?;
    // Looked at where nobody else can change it any more.
    let own = std::env::current_exe().map_err(text)?;
    if !goes_with(&new, &own) {
        let _ = std::fs::remove_file(&new);
        return Err("it is not from the same hands".into());
    }
    let _ = std::fs::remove_file(&old);
    if place.exists() {
        std::fs::rename(&place, &old).map_err(text)?;
    }
    std::fs::rename(&new, &place).map_err(text)?;
    Ok(place)
}

/// After an update of RustWin, the copy becomes the new one too. The user has already given permission.
pub fn keep_up() {
    let own = std::env::current_exe().ok();
    let differs = own.zip(copy()).is_some_and(|(own, copy)| std::fs::read(own).ok() != std::fs::read(copy).ok());
    if is_ready()
        && differs
        && let Err(e) = ask(&Request::Renew)
    {
        log!("the supervisor stays as it was: {e}");
    }
}

/// Only works as administrator.
pub fn install() -> Result<(), String> {
    let folder = everywhere::folder().ok_or("no program files")?;
    std::fs::create_dir_all(&folder).map_err(text)?;
    dismiss();
    let place = replace_with(&std::env::current_exe().map_err(text)?)?;
    let user = everywhere::user().map_err(text)?;
    // The user may start it, and not change it.
    let rights = format!("D:P(A;;FA;;;BA)(A;;FA;;;SY)(A;;FRFX;;;{user})");
    let none = VARIANT::default();
    let xml = BSTR::from(description(&place.to_string_lossy(), &user));
    unsafe {
        everywhere::tasks()
            .and_then(|t| t.RegisterTask(&task(&user), &xml, TASK_CREATE_OR_UPDATE.0, &none, &none, TASK_LOGON_INTERACTIVE_TOKEN, &VARIANT::from(BSTR::from(rights))))
            .map_err(text)?;
    }
    reg::set_dword(HKLM, &key(), "Protocol", PROTOCOL)?;
    start()
}

/// Everything goes back to how it was before it, when RustWin is taken out. The keyboard layer that is next to it goes too,
/// so that Windows asks only once. Only works as administrator.
pub fn remove() -> Result<(), String> {
    dismiss();
    *ENGINE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Engine::recover(answered));
    change(Engine::settle);
    if everywhere::is_installed() {
        let _ = everywhere::remove();
    }
    let user = everywhere::user().map_err(text)?;
    let _ = everywhere::tasks().and_then(|t| unsafe { t.DeleteTask(&task(&user), 0) });
    let _ = reg::delete_key(HKLM, &key());
    reg::delete_if_empty(HKLM, &format!(r"SOFTWARE\{NAME}"));
    if let Some(folder) = everywhere::folder() {
        for name in [PROGRAM.to_owned(), format!("{PROGRAM}.old")] {
            let path = folder.join(name);
            for _ in 0..40 {
                if !path.exists() || std::fs::remove_file(&path).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        for name in ["supervisor.log", "supervisor.old.log", "recording.log"] {
            let _ = std::fs::remove_file(folder.join(name));
        }
        // That of the keyboard may still be there.
        let _ = std::fs::remove_dir(folder);
    }
    Ok(())
}

/// Opens it without Windows asking anything.
fn start() -> Result<(), String> {
    let user = everywhere::user().map_err(text)?;
    unsafe { everywhere::tasks().and_then(|t| t.GetTask(&task(&user))).and_then(|t| t.Run(&VARIANT::default())) }.map(|_| ()).map_err(text)
}

/// Whether this user can give permission.
pub fn can_ask() -> bool {
    everywhere::can_ask() || rustwin_core::win::is_administrator()
}

/// Asks the user for permission, and waits. Returns whether they gave it.
pub fn ask_permission() -> bool {
    let Ok(own) = std::env::current_exe() else { return false };
    process::run_as_administrator_and_wait(&own.to_string_lossy(), INSTALL) && is_ready()
}

// Talking with it.

/// Asks it for something. It is opened if it is not there. In a thread: it may take a while.
pub fn ask(request: &Request) -> Result<Answer, String> {
    let answer: Answer = match send(request) {
        Ok(answer) => answer,
        Err(_) if is_ready() && !matches!(request, Request::Quit) => {
            start()?;
            let again = (0..30).find_map(|_| {
                std::thread::sleep(Duration::from_millis(100));
                send(request).ok()
            });
            again.ok_or_else(|| tr("The supervisor does not answer.", "El supervisor no contesta.").to_owned())?
        }
        Err(_) => return Err(tr("It needs your permission.", "Necesita tu permiso.").into()),
    };
    if answer.trouble.is_empty() { Ok(answer) } else { Err(answer.trouble) }
}

// What the user has chosen, for the next time that the session begins.

fn remember(tuning: &Tuning) {
    let (root, key) = engine::notes();
    let done = serde_json::to_string(tuning).map_err(text).and_then(|t| reg::set_string(root, key, "Modes", &t));
    if let Err(e) = done {
        log!("modes: {e}");
    }
}

fn remembered() -> Tuning {
    let (root, key) = engine::notes();
    reg::string(root, key, "Modes").and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

// Doing what it is asked for.

/// The program that takes the place of this one when it ends.
static NEXT: OnceLock<PathBuf> = OnceLock::new();

fn leave() {
    record::stop();
    change(Engine::end);
    if let Some(hwnd) = WINDOW.get() {
        let _ = unsafe { PostMessageW(Some(HWND(*hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
}

/// Changes to a mode, for now and for the next time.
fn follow(tuning: Tuning) {
    // A recording would put back the one before.
    record::stop();
    remember(&tuning);
    // It looks at who comes to the front from now on, and not once the services have stopped.
    change(|e| {
        let jobs = e.follow(tuning.options(tuning.mode));
        keep_looking();
        jobs
    });
}

/// `from`: the program that asks, if it goes with this one.
fn do_it(request: Request, from: Option<PathBuf>) -> Answer {
    let mut answer = Answer::default();
    match request {
        Request::Report => {}
        Request::Record { tuning: Some(tuning) } => {
            if let Err(e) = record::start(tuning.options(tuning.mode), about(&tuning), change_for) {
                answer.trouble = e;
            }
        }
        Request::Record { tuning: None } => record::stop(),
        Request::Mode { tuning } => follow(tuning),
        Request::Switch { mode } => follow(Tuning { mode, ..remembered() }),
        Request::Keep { tuning } => remember(&Tuning { mode: remembered().mode, ..tuning }),
        Request::Frames { pid } => {
            answer.frames = Count::of(pid).and_then(|c| c.now());
            return answer;
        }
        Request::Starters { kind } => {
            answer.starters = Some(starters::all(kind));
            return answer;
        }
        Request::Set { id, to } => {
            if let Err(e) = starters::set(&id, &to) {
                log!("{id} {to}: {e}");
                answer.trouble = e;
            }
            return answer;
        }
        Request::End { pids } => {
            answer.refused = pids.into_iter().filter(|p| !end(*p)).collect();
            return answer;
        }
        Request::Renew => {
            match from.ok_or_else(|| "nobody knows who asks".to_owned()).and_then(|f| replace_with(&f)) {
                Ok(place) => {
                    let _ = NEXT.set(place);
                    leave();
                }
                Err(e) => answer.trouble = e,
            }
        }
        Request::Quit => leave(),
    }
    answer.report = with_engine(|e| Report { recording: record::progress(), ..e.report() });
    answer
}

/// What Windows needs is not ended, whoever asks.
fn end(pid: u32) -> bool {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_TERMINATE | windows::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION, false, pid).map(Handle) else { return false };
        let mut critical = windows::core::BOOL(0);
        let _ = windows::Win32::System::Threading::IsProcessCritical(process.0, &mut critical);
        !critical.as_bool() && TerminateProcess(process.0, 1).is_ok()
    }
}

/// The timer only runs while there is something to look after.
fn keep_looking() {
    if let Some(hwnd) = WINDOW.get() {
        let _ = unsafe { PostMessageW(Some(HWND(*hwnd as *mut _)), WM_APP, WPARAM(0), LPARAM(0)) };
    }
}

/// Who is at the other side, if it is the window of the Monitor.
fn window_of(pipe: HANDLE) -> Option<PathBuf> {
    let mut pid = 0;
    unsafe { GetNamedPipeClientProcessId(pipe, &mut pid) }.ok()?;
    let (theirs, own) = (process_path(pid)?, std::env::current_exe().ok()?);
    (cfg!(debug_assertions) || goes_with(&theirs, &own)).then_some(theirs)
}

fn serve(pipe: OwnedHandle) {
    let mut line = String::new();
    let from = window_of(HANDLE(pipe.as_raw_handle()));
    let mut file = std::fs::File::from(pipe);
    if BufReader::new(Read::by_ref(&mut file).take(LONGEST)).read_line(&mut line).is_err() {
        return;
    }
    let answer = match serde_json::from_str(&line) {
        Ok(request) if from.is_some() || Request::is_for_anybody(&request) => do_it(request, from),
        Ok(_) => {
            // It may insist every second.
            static SAID: std::sync::Once = std::sync::Once::new();
            return SAID.call_once(|| log!("another program tried to talk with the supervisor"));
        }
        Err(e) => Answer { trouble: e.to_string(), ..Answer::default() },
    };
    let written = serde_json::to_string(&answer).unwrap_or_default() + "\n";
    if file.write_all(written.as_bytes()).is_ok() {
        // Until the other one has read it: closing before would lose it.
        let _ = unsafe { FlushFileBuffers(HANDLE(file.as_raw_handle())) };
    }
}

/// Only this user, from the programs of always, and administrators.
fn rights() -> Result<PSECURITY_DESCRIPTOR, String> {
    let user = everywhere::user().map_err(text)?;
    let rights = format!("D:P(A;;GRGW;;;{user})(A;;GA;;;SY)(A;;GA;;;BA)S:(ML;;NW;;;ME)");
    let mut described = PSECURITY_DESCRIPTOR::default();
    unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(rights), SDDL_REVISION_1, &mut described, None) }.map_err(text)?;
    Ok(described)
}

fn listen(first: OwnedHandle, described: usize) {
    let mut next = Some(first);
    loop {
        let pipe = match next.take() {
            Some(pipe) => pipe,
            None => match open_pipe(PSECURITY_DESCRIPTOR(described as *mut _), false) {
                Ok(pipe) => pipe,
                Err(e) => {
                    log!("pipe: {e}");
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
            },
        };
        let raw = HANDLE(pipe.as_raw_handle());
        let arrived = unsafe { ConnectNamedPipe(raw, None) }.is_ok() || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        if arrived {
            // Each one in its own thread: one that says nothing does not stop the others.
            std::thread::spawn(move || serve(pipe));
        }
    }
}

fn open_pipe(described: PSECURITY_DESCRIPTOR, first: bool) -> Result<OwnedHandle, String> {
    let attributes = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: described.0, bInheritHandle: false.into() };
    let only = if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { FILE_FLAGS_AND_ATTRIBUTES(0) };
    unsafe {
        let mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
        let pipe = CreateNamedPipeW(&modes::pipe(), PIPE_ACCESS_DUPLEX | only, mode, PIPE_UNLIMITED_INSTANCES, 1 << 16, 1 << 16, 0, Some(&attributes));
        if pipe.is_invalid() { Err(windows::core::Error::from_thread().message()) } else { Ok(OwnedHandle::from_raw_handle(pipe.0)) }
    }
}

unsafe extern "system" fn on_front(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    with_engine(Engine::front_changed);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_APP => {
                if with_engine(|e| e.is_busy()) == Some(true) {
                    SetTimer(Some(hwnd), TIMER, STEP, None);
                } else {
                    let _ = KillTimer(Some(hwnd), TIMER);
                }
            }
            WM_TIMER => _ = with_engine(Engine::look),
            m if m == ipc::wake_message() => {
                let pid = window_pid(HWND(w.0 as *mut _));
                let woken = with_engine(|e| e.wake(pid)) == Some(true);
                return LRESULT(if woken { ipc::WOKEN } else { 1 });
            }
            // Windows is about to ask everybody whether it may close, and who sleeps would not answer.
            WM_QUERYENDSESSION => {
                with_engine(|e| e.wait(true));
                return LRESULT(1);
            }
            WM_ENDSESSION if w.0 != 0 => _ = with_engine(Engine::leave),
            // Something else did not let it, or the user changed their mind.
            WM_ENDSESSION => _ = with_engine(|e| e.wait(false)),
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}

/// The body of the process that supervises.
pub fn run() {
    // Nothing of what it writes goes to the folders of the user, which may lead to others.
    match everywhere::folder().filter(|_| !cfg!(debug_assertions)) {
        Some(folder) => log::init_in("supervisor", folder),
        None => log::init("supervisor"),
    }
    if !engine::is_allowed() {
        return log!("the supervisor has no permission");
    }
    // The one before may be leaving.
    let mut opened = rights().and_then(|r| open_pipe(r, true).map(|p| (r, p)));
    for _ in 0..20 {
        if opened.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
        opened = rights().and_then(|r| open_pipe(r, true).map(|p| (r, p)));
    }
    let (described, pipe) = match opened {
        Ok(both) => both,
        // There is another one.
        Err(e) => return log!("the supervisor does not start: {e}"),
    };
    // Before all the others when Windows closes: they have to be awake to be asked.
    let _ = unsafe { SetProcessShutdownParameters(0x3FF, 0) };
    let engine = Engine::recover(answered);
    *ENGINE.lock().unwrap() = Some(engine);
    register_class(CLASS, WNDCLASS_STYLES(0), Some(wndproc));
    let hwnd = match create_window(CLASS, "RustWin Supervisor", WS_EX_TOOLWINDOW, WS_POPUP, RECT::default(), None) {
        Ok(hwnd) => hwnd,
        Err(e) => return log!("supervisor: {e}"),
    };
    let _ = WINDOW.set(hwnd.0 as isize);
    // Whoever plays has to choose it again: with it, what opens when the session begins would fall asleep.
    let tuning = remembered();
    let mode = if tuning.mode == Mode::Gaming { Mode::Normal } else { tuning.mode };
    let _ = unsafe { ChangeWindowMessageFilterEx(hwnd, ipc::wake_message(), MSGFLT_ALLOW, None) };
    let raw = described.0 as usize;
    // Not here: while a service stops, this thread has to go on answering who asks to wake somebody up.
    std::thread::spawn(move || {
        change(|e| {
            let jobs = e.follow(tuning.options(mode));
            keep_looking();
            std::thread::spawn(move || listen(pipe, raw));
            log!("the supervisor is ready, in mode {mode:?}");
            jobs
        })
    });
    // Only who runs as administrator sees what the user does while a game that also does is in front.
    rustwin_core::wheel::watch(true);
    unsafe { SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_front), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS) };
    run_message_loop();
    change(Engine::end);
    unsafe { LocalFree(Some(HLOCAL(raw as *mut _))) };
    if let Some(next) = NEXT.get()
        && let Err(e) = process::spawn(next, RUN)
    {
        log!("the new supervisor: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_task_is_for_this_user_and_starts_with_the_session() {
        let xml = description(r"C:\Program Files\A & B\rustwin-supervisor.exe", "S-1-5-21-1");
        assert!(xml.contains("<LogonTrigger><Enabled>true</Enabled><UserId>S-1-5-21-1</UserId>") && xml.contains(r"A &amp; B\rustwin-supervisor.exe</Command><Arguments>--supervisor<"));
    }

    #[test]
    fn only_a_few_things_can_be_asked_for() {
        let read = |text: &str| serde_json::from_str::<Request>(text);
        assert!(matches!(read(r#"{"do":"mode","tuning":{"mode":"gaming"}}"#), Ok(Request::Mode { tuning: Tuning { mode: Mode::Gaming, .. } })));
        assert!(matches!(read(r#"{"do":"starters","kind":"services"}"#), Ok(Request::Starters { kind: Kind::Services })));
        assert!(read(r#"{"do":"run","command":"cmd.exe"}"#).is_err() && read("").is_err());
        // Any program may ask for a mode, and only the Monitor for what it does.
        assert!(read(r#"{"do":"switch","mode":"gaming"}"#).unwrap().is_for_anybody() && read(r#"{"do":"frames","pid":4}"#).unwrap().is_for_anybody());
        for text in [r#"{"do":"mode","tuning":{}}"#, r#"{"do":"keep","tuning":{}}"#, r#"{"do":"set","id":"a","to":"off"}"#, r#"{"do":"end","pids":[1]}"#, r#"{"do":"renew"}"#, r#"{"do":"quit"}"#] {
            assert!(!read(text).unwrap().is_for_anybody(), "{text}");
        }
        assert!(!do_it(Request::Set { id: r"HKLM\SOFTWARE\Anything".into(), to: "off".into() }, None).trouble.is_empty());
        // Neither Windows nor what does not exist can be ended.
        assert_eq!(do_it(Request::End { pids: vec![4, 0xFFFF_FFF0] }, None).refused, [4, 0xFFFF_FFF0]);
    }
}
