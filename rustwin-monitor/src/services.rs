//! The services and the drivers of Windows: which there are, when each one starts, and how to change it.

use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_NOT_ACTIVE};
use windows::Win32::System::Services::*;
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR, Result};

struct Handle(SC_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}

/// When a service starts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Start {
    /// Before Windows itself: the disks and what they need.
    Boot,
    System,
    Automatic,
    /// A while after the others.
    Later,
    Manual,
    Off,
}

impl Start {
    fn of(kind: SERVICE_START_TYPE, later: bool) -> Self {
        match kind {
            SERVICE_BOOT_START => Self::Boot,
            SERVICE_SYSTEM_START => Self::System,
            SERVICE_AUTO_START if later => Self::Later,
            SERVICE_AUTO_START => Self::Automatic,
            SERVICE_DISABLED => Self::Off,
            _ => Self::Manual,
        }
    }

    /// As it is written down and sent.
    pub fn word(self) -> &'static str {
        match self {
            Self::Boot => "boot",
            Self::System => "system",
            Self::Automatic => "auto",
            Self::Later => "later",
            Self::Manual => "manual",
            Self::Off => "off",
        }
    }

    pub fn from_word(word: &str) -> Option<Self> {
        [Self::Boot, Self::System, Self::Automatic, Self::Later, Self::Manual, Self::Off].into_iter().find(|s| s.word() == word)
    }

    fn kind(self) -> SERVICE_START_TYPE {
        match self {
            Self::Boot => SERVICE_BOOT_START,
            Self::System => SERVICE_SYSTEM_START,
            Self::Automatic | Self::Later => SERVICE_AUTO_START,
            Self::Manual => SERVICE_DEMAND_START,
            Self::Off => SERVICE_DISABLED,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Service {
    pub name: String,
    pub title: String,
    pub command: String,
    pub start: Start,
    pub running: bool,
    /// Something wakes it up: a device, a network…
    pub called: bool,
}

fn manager(rights: u32) -> Result<Handle> {
    unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), rights) }.map(Handle)
}

fn open(name: &str, rights: u32) -> Result<Handle> {
    let manager = manager(SC_MANAGER_CONNECT)?;
    unsafe { OpenServiceW(manager.0, &HSTRING::from(name), rights) }.map(Handle)
}

fn state(service: &Handle) -> Result<SERVICE_STATUS_CURRENT_STATE> {
    let mut status = SERVICE_STATUS::default();
    unsafe { QueryServiceStatus(service.0, &mut status)? };
    Ok(status.dwCurrentState)
}

pub fn is_running(name: &str) -> bool {
    open(name, SERVICE_QUERY_STATUS).and_then(|s| state(&s)).is_ok_and(|s| s == SERVICE_RUNNING)
}

fn wait_for(service: &Handle, wanted: SERVICE_STATUS_CURRENT_STATE) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) && state(service).is_ok_and(|s| s != wanted) {
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Stops it, unless others need it. It starts again when Windows does.
pub fn stop(name: &str) -> Result<()> {
    let service = open(name, SERVICE_STOP | SERVICE_QUERY_STATUS)?;
    let mut status = SERVICE_STATUS::default();
    match unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) } {
        Err(e) if e.code() == ERROR_SERVICE_NOT_ACTIVE.to_hresult() => Ok(()),
        Err(e) => Err(e),
        Ok(()) => {
            wait_for(&service, SERVICE_STOPPED);
            Ok(())
        }
    }
}

pub fn start(name: &str) -> Result<()> {
    let service = open(name, SERVICE_START)?;
    match unsafe { StartServiceW(service.0, None) } {
        Err(e) if e.code() == ERROR_SERVICE_ALREADY_RUNNING.to_hresult() => Ok(()),
        done => done,
    }
}

/// From the next time that Windows starts.
pub fn set_start(name: &str, start: Start) -> Result<()> {
    let service = open(name, SERVICE_CHANGE_CONFIG)?;
    let none = PCWSTR::null();
    unsafe {
        ChangeServiceConfigW(service.0, ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE), start.kind(), SERVICE_ERROR(SERVICE_NO_CHANGE), none, none, None, none, none, none, none)?;
        if matches!(start, Start::Automatic | Start::Later) {
            let later = SERVICE_DELAYED_AUTO_START_INFO { fDelayedAutostart: BOOL((start == Start::Later) as i32) };
            // Drivers do not have it.
            let _ = ChangeServiceConfig2W(service.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some((&raw const later).cast()));
        }
    }
    Ok(())
}

fn text(raw: PWSTR) -> String {
    if raw.is_null() { String::new() } else { unsafe { raw.to_string() }.unwrap_or_default() }
}

/// Its command, when it starts, and whether something calls it.
fn configuration(manager: &Handle, name: PCWSTR) -> Option<(String, Start, bool)> {
    unsafe {
        let service = Handle(OpenServiceW(manager.0, name, SERVICE_QUERY_CONFIG).ok()?);
        // In pieces of eight bytes, for the records to be aligned.
        let mut data = vec![0u64; 1024];
        let mut needed = 0;
        let size = (data.len() * 8) as u32;
        QueryServiceConfigW(service.0, Some(data.as_mut_ptr().cast()), size, &mut needed).ok()?;
        let about = &*(data.as_ptr() as *const QUERY_SERVICE_CONFIGW);
        let (command, kind) = (text(about.lpBinaryPathName), about.dwStartType);
        let mut ask = |what: SERVICE_CONFIG| {
            data.fill(0);
            let bytes = std::slice::from_raw_parts_mut(data.as_mut_ptr().cast::<u8>(), data.len() * 8);
            QueryServiceConfig2W(service.0, what, Some(bytes), &mut needed).is_ok().then_some(data[0])
        };
        let later = ask(SERVICE_CONFIG_DELAYED_AUTO_START_INFO).is_some_and(|d| d as u32 != 0);
        let called = ask(SERVICE_CONFIG_TRIGGER_INFO).is_some_and(|d| d as u32 != 0);
        Some((command, Start::of(kind, later), called))
    }
}

/// All of them, or all the drivers.
pub fn all(drivers: bool) -> Vec<Service> {
    /// The copies of a service that each user has. They follow the one they come from.
    const COPY: u32 = 0x80;
    let mut found = Vec::new();
    let Ok(manager) = manager(SC_MANAGER_ENUMERATE_SERVICE | SC_MANAGER_CONNECT) else { return found };
    let kind = if drivers { SERVICE_DRIVER } else { SERVICE_WIN32 };
    let mut buffer = vec![0u64; 1 << 15];
    let mut from = 0;
    loop {
        let (mut needed, mut count) = (0, 0);
        let more = unsafe {
            let bytes = std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast::<u8>(), buffer.len() * 8);
            EnumServicesStatusExW(manager.0, SC_ENUM_PROCESS_INFO, kind, SERVICE_STATE_ALL, Some(bytes), &mut needed, &mut count, Some(&mut from), PCWSTR::null()).is_err()
        };
        let some = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(), count as usize) };
        for one in some.iter().filter(|s| s.ServiceStatusProcess.dwServiceType.0 & COPY == 0) {
            if let Some((command, start, called)) = configuration(&manager, PCWSTR(one.lpServiceName.0)) {
                found.push(Service { name: text(one.lpServiceName), title: text(one.lpDisplayName), command, start, running: one.ServiceStatusProcess.dwCurrentState == SERVICE_RUNNING, called });
            }
        }
        // It says that there are others by failing, and where to go on from.
        if !more || count == 0 {
            return found;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_services_of_this_computer_are_read() {
        let (services, drivers) = (all(false), all(true));
        println!("SERVICIOS {} ({} en marcha), controladores {}", services.len(), services.iter().filter(|s| s.running).count(), drivers.len());
        let log = services.iter().find(|s| s.name == "EventLog").unwrap();
        assert!(log.running && log.start == Start::Automatic && log.command.to_lowercase().contains("svchost") && is_running("EventLog"));
        assert!(drivers.iter().any(|d| d.start == Start::Boot) && services.iter().any(|s| s.start == Start::Later) && services.iter().any(|s| s.called));
        assert!([Start::Boot, Start::Later, Start::Off].into_iter().all(|s| Start::from_word(s.word()) == Some(s)));
    }
}
