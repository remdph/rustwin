//! How fast a process goes: first, as always, slowly, or not at all.

use crate::tuning::Treatment;
use rustwin_core::win::Handle;
use std::ffi::c_void;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::Threading::*;
use windows::core::{BOOL, Result};

windows_core::link!("ntdll.dll" "system" fn NtSuspendProcess(process: HANDLE) -> i32);
windows_core::link!("ntdll.dll" "system" fn NtResumeProcess(process: HANDLE) -> i32);

type Create = unsafe extern "system" fn(*mut HANDLE, u32, *const c_void, HANDLE, u64) -> i32;
type Change = unsafe extern "system" fn(HANDLE, HANDLE, i32, *const c_void, usize, u64) -> i32;
type Any = unsafe extern "system" fn() -> isize;

/// Windows 11 ties the sleep of a process to a handle: when who put it to sleep is gone, whatever the reason, it wakes up.
struct Tied {
    create: Create,
    change: Change,
}

fn tied() -> Option<&'static Tied> {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::core::{s, w};
    static KNOWN: std::sync::OnceLock<Option<Tied>> = std::sync::OnceLock::new();
    KNOWN
        .get_or_init(|| unsafe {
            let ntdll = GetModuleHandleW(w!("ntdll.dll")).ok()?;
            let (create, change) = (GetProcAddress(ntdll, s!("NtCreateProcessStateChange"))?, GetProcAddress(ntdll, s!("NtChangeProcessState"))?);
            Some(Tied { create: std::mem::transmute::<Any, Create>(create), change: std::mem::transmute::<Any, Change>(change) })
        })
        .as_ref()
}

/// Whether what sleeps wakes up on its own when this program goes. Otherwise it has to be written down.
pub fn wakes_alone() -> bool {
    tied().is_some()
}

/// A process that sleeps for as long as this is kept.
struct Asleep {
    process: HANDLE,
    /// `None` where Windows does not have it.
    tie: Option<Handle>,
}

impl Asleep {
    fn new(process: HANDLE) -> Option<Self> {
        const EVERYTHING: u32 = 0x001F_0001;
        const SUSPEND: i32 = 0;
        unsafe {
            let Some(tied) = tied() else { return (NtSuspendProcess(process) >= 0).then_some(Self { process, tie: None }) };
            let mut raw = HANDLE::default();
            if (tied.create)(&mut raw, EVERYTHING, std::ptr::null(), process, 0) < 0 {
                return None;
            }
            let tie = Handle(raw);
            ((tied.change)(tie.0, process, SUSPEND, std::ptr::null(), 0, 0) >= 0).then_some(Self { process, tie: Some(tie) })
        }
    }
}

impl Drop for Asleep {
    fn drop(&mut self) {
        if self.tie.is_none() {
            unsafe { NtResumeProcess(self.process) };
        }
    }
}

/// Wakes up a process that someone before left asleep.
pub fn wake(pid: u32) {
    if let Ok(process) = unsafe { OpenProcess(PROCESS_SUSPEND_RESUME, false, pid) } {
        unsafe {
            NtResumeProcess(process);
            let _ = CloseHandle(process);
        }
    }
}

/// A process with a pace of its own. It goes back to how it was when this is gone.
pub struct Held {
    // In this order: it wakes up before its handle closes.
    asleep: Option<Asleep>,
    process: Handle,
    before: u32,
    pub now: Treatment,
}

// SAFETY: a handle is a number for Windows, which any thread may use.
unsafe impl Send for Held {}

fn throttle(process: HANDLE, control: u32, state: u32) {
    let how = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: control, StateMask: state };
    let _ = unsafe { SetProcessInformation(process, ProcessPowerThrottling, (&raw const how).cast(), size_of_val(&how) as u32) };
}

impl Held {
    /// `None` when Windows does not let anybody change it.
    pub fn new(pid: u32) -> Option<Self> {
        let rights = PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SUSPEND_RESUME | PROCESS_SET_QUOTA;
        unsafe {
            let process = Handle(OpenProcess(rights, false, pid).ok()?);
            let mut critical = BOOL(0);
            let _ = IsProcessCritical(process.0, &mut critical);
            if critical.as_bool() {
                return None;
            }
            let before = GetPriorityClass(process.0);
            (before != 0).then_some(Self { asleep: None, process, before, now: Treatment::Runs })
        }
    }

    fn priority(&self, class: PROCESS_CREATION_FLAGS) -> Result<()> {
        unsafe { SetPriorityClass(self.process.0, class) }
    }

    /// `most`: before everybody else, for a game. Returns whether it was possible.
    pub fn go(&mut self, to: Treatment, most: bool, give_memory: bool) -> bool {
        const SPEED: u32 = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
        if to != Treatment::Sleeps {
            self.asleep = None;
        }
        let done = match to {
            Treatment::First => {
                throttle(self.process.0, SPEED, 0);
                self.priority(if most { HIGH_PRIORITY_CLASS } else { ABOVE_NORMAL_PRIORITY_CLASS }).is_ok()
            }
            Treatment::Runs => {
                throttle(self.process.0, 0, 0);
                self.priority(PROCESS_CREATION_FLAGS(self.before)).is_ok()
            }
            Treatment::Slow => {
                throttle(self.process.0, SPEED, SPEED);
                self.priority(BELOW_NORMAL_PRIORITY_CLASS).is_ok()
            }
            Treatment::Sleeps => {
                if self.asleep.is_none() {
                    self.asleep = Asleep::new(self.process.0);
                }
                if give_memory && self.asleep.is_some() {
                    let _ = unsafe { EmptyWorkingSet(self.process.0) };
                }
                self.asleep.is_some()
            }
        };
        self.now = to;
        done
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if self.now != Treatment::Runs {
            self.go(Treatment::Runs, false, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::os::windows::process::CommandExt;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    use std::time::Duration;

    #[test]
    fn a_process_sleeps_and_wakes_up_as_it_was() {
        const HIDDEN: u32 = 0x0800_0000;
        let mut child = std::process::Command::new("ping").args(["-t", "-w", "50", "127.0.0.1"]).stdout(std::process::Stdio::piped()).creation_flags(HIDDEN).spawn().unwrap();
        let lines = Arc::new(AtomicU32::new(0));
        let (counted, out) = (lines.clone(), child.stdout.take().unwrap());
        std::thread::spawn(move || BufReader::new(out).lines().for_each(|_| _ = counted.fetch_add(1, Relaxed)));
        let grows = |ms: u64| {
            let before = lines.load(Relaxed);
            std::thread::sleep(Duration::from_millis(ms));
            lines.load(Relaxed) - before
        };
        let class = || unsafe {
            let process = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, child.id()).unwrap());
            GetPriorityClass(process.0)
        };
        std::thread::sleep(Duration::from_millis(400));
        let before = class();
        let mut held = Held::new(child.id()).unwrap();
        assert!(held.go(Treatment::Slow, false, false) && class() == BELOW_NORMAL_PRIORITY_CLASS.0);
        assert!(held.go(Treatment::First, false, false) && class() == ABOVE_NORMAL_PRIORITY_CLASS.0);
        assert!(held.go(Treatment::Sleeps, false, true));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(grows(1500), 0, "it goes on while it sleeps");
        // It is put to sleep once, however many times it is asked for.
        assert!(held.go(Treatment::Sleeps, false, false));
        drop(held);
        assert!(grows(1800) > 0 && class() == before, "it does not wake up");
        child.kill().unwrap();
        child.wait().unwrap();
        // What Windows needs is left alone.
        assert!(Held::new(4).is_none());
    }
}
