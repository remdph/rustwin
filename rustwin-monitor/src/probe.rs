//! The half of a recording that a program of the user has to do: how long messages take to arrive, whether the screen keeps
//! its pace, and what the mouse itself says. See [`crate::record`].
//!
//! A program of 32 bits that listens to all the others does it from its own process: if it sleeps, every window of 64 bits
//! waits for it. The supervisor does not notice, because nobody may listen to an administrator.

use crate::record::{self, now};
use crate::sample::{Computer, Sample};
use rustwin_core::backdrop::monitors;
use rustwin_core::places;
use rustwin_core::reg::{self, HKCU, HKLM};
use rustwin_core::reports::scrub;
use rustwin_core::win::{create_window, cursor, from_wide, register_class, windows_build};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Devices::HumanInterfaceDevice::{HidD_GetManufacturerString, HidD_GetProductString};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows::Win32::UI::Input::*;
use windows::Win32::UI::Shell::FOLDERID_Desktop;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

const PING: u32 = WM_APP + 1;
const CALL: u32 = WM_APP + 2;
/// How often a message is sent to see how long it takes.
const BEAT: Duration = Duration::from_millis(20);
/// The most that is taken from each log.
const LINES: usize = 250;

/// Since the last time that it was looked at.
#[derive(Default)]
struct Counts {
    /// Messages that arrived, and how long they took: all of them and the worst, in microseconds.
    messages: AtomicU32,
    took: AtomicU64,
    worst: AtomicU32,
    /// The worst of those that are waited for.
    call: AtomicU32,
    /// What the mouse says, and how far it went by its own count.
    raw: AtomicU32,
    far: AtomicU64,
    /// Pictures of the compositor, and the longest without one.
    frames: AtomicU32,
    gap: AtomicU32,
}

static COUNTS: Counts = Counts {
    messages: AtomicU32::new(0), took: AtomicU64::new(0), worst: AtomicU32::new(0), call: AtomicU32::new(0),
    raw: AtomicU32::new(0), far: AtomicU64::new(0), frames: AtomicU32::new(0), gap: AtomicU32::new(0),
};
static DEVICES: Mutex<BTreeMap<isize, u32>> = Mutex::new(BTreeMap::new());
static TARGET: AtomicIsize = AtomicIsize::new(0);

fn micros(from: Instant) -> u32 {
    from.elapsed().as_micros().min(u32::MAX as u128) as u32
}

/// Microseconds since the first time that it was asked, to put them in a message.
fn clock() -> u64 {
    static BEGUN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    BEGUN.get_or_init(Instant::now).elapsed().as_micros() as u64
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            PING => {
                let took = clock().saturating_sub(w.0 as u64).min(u32::MAX as u64);
                COUNTS.messages.fetch_add(1, Relaxed);
                COUNTS.took.fetch_add(took, Relaxed);
                COUNTS.worst.fetch_max(took as u32, Relaxed);
            }
            CALL => return LRESULT(1),
            WM_INPUT => {
                let mut input = RAWINPUT::default();
                let mut size = size_of::<RAWINPUT>() as u32;
                let got = GetRawInputData(HRAWINPUT(l.0 as *mut _), RID_INPUT, Some((&raw mut input).cast()), &mut size, size_of::<RAWINPUTHEADER>() as u32);
                if got != u32::MAX && input.header.dwType == RIM_TYPEMOUSE.0 {
                    let mouse = input.data.mouse;
                    COUNTS.raw.fetch_add(1, Relaxed);
                    COUNTS.far.fetch_add((mouse.lLastX.unsigned_abs() + mouse.lLastY.unsigned_abs()) as u64, Relaxed);
                    if let Ok(mut devices) = DEVICES.lock() {
                        *devices.entry(input.header.hDevice.0 as isize).or_default() += 1;
                    }
                }
                return DefWindowProcW(hwnd, msg, w, l);
            }
            WM_CLOSE => _ = DestroyWindow(hwnd),
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}

/// A window that nobody sees, which gets messages as any other does.
fn answer() {
    const CLASS: PCWSTR = w!("RustWin.Probe");
    register_class(CLASS, WNDCLASS_STYLES(0), Some(wndproc));
    let Ok(hwnd) = create_window(CLASS, "", WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_POPUP, RECT::default(), None) else { return };
    let mouse = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: RIDEV_INPUTSINK, hwndTarget: hwnd };
    let _ = unsafe { RegisterRawInputDevices(&[mouse], size_of::<RAWINPUTDEVICE>() as u32) };
    TARGET.store(hwnd.0 as isize, Relaxed);
    rustwin_core::win::run_message_loop();
    let mouse = RAWINPUTDEVICE { dwFlags: RIDEV_REMOVE, hwndTarget: HWND::default(), ..mouse };
    let _ = unsafe { RegisterRawInputDevices(&[mouse], size_of::<RAWINPUTDEVICE>() as u32) };
}

/// Measures until it is told to end. Everything is written in lines that begin with the time.
pub struct Probe {
    on: Arc<AtomicBool>,
    lines: Arc<Mutex<Vec<String>>>,
    about: Vec<String>,
}

impl Probe {
    pub fn start(computer: &Computer) -> Self {
        let (on, lines) = (Arc::new(AtomicBool::new(true)), Arc::new(Mutex::new(Vec::new())));
        std::thread::spawn(answer);
        let going = on.clone();
        std::thread::spawn(move || {
            while going.load(Relaxed) {
                let begun = Instant::now();
                let done = unsafe { DwmFlush() }.is_ok();
                if !done {
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                }
                COUNTS.frames.fetch_add(1, Relaxed);
                COUNTS.gap.fetch_max(micros(begun), Relaxed);
            }
        });
        let (going, out) = (on.clone(), lines.clone());
        std::thread::spawn(move || {
            let (mut said, mut turn, mut at) = (Instant::now(), 0u32, cursor());
            while going.load(Relaxed) {
                let hwnd = HWND(TARGET.load(Relaxed) as *mut _);
                if !hwnd.is_invalid() {
                    let _ = unsafe { PostMessageW(Some(hwnd), PING, WPARAM(clock() as usize), LPARAM(0)) };
                    if turn.is_multiple_of(5) {
                        let begun = Instant::now();
                        unsafe { SendMessageTimeoutW(hwnd, CALL, WPARAM(0), LPARAM(0), SMTO_BLOCK, 2000, None) };
                        COUNTS.call.fetch_max(micros(begun), Relaxed);
                    }
                }
                turn += 1;
                std::thread::sleep(BEAT);
                if said.elapsed() >= Duration::from_secs(1) {
                    said = Instant::now();
                    let here = cursor();
                    let moved = (here.x - at.x).abs() + (here.y - at.y).abs();
                    at = here;
                    let line = COUNTS.say(moved);
                    if let Ok(mut out) = out.lock() {
                        out.push(format!("{}      {line}", now()));
                    }
                }
            }
            let hwnd = HWND(TARGET.swap(0, Relaxed) as *mut _);
            let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        });
        Self { on, lines, about: about(computer) }
    }

    /// What the window sees each time that it looks at the computer.
    pub fn sample(&self, sample: &Sample) {
        let warm = |t: Option<f32>| t.map_or(String::new(), |t| format!(" {t:.0} °C"));
        let cards: Vec<String> = sample.cards.iter().map(|c| format!("card {:.0} %{} {} MB{}", c.busy * 100.0, warm(c.temperature), c.memory >> 20, c.clocks.map_or(String::new(), |(core, _)| format!(" {core} MHz")))).collect();
        let disks: Vec<String> = sample.disks.iter().map(|d| format!("{:?}", d.activity)).collect();
        let text = format!(
            "    computer: {:.0} MHz{} | memory {} of {} MB | {} | {}",
            sample.speed, warm(sample.cpu_temperature.map(|t| t.0)), sample.memory.used >> 20, sample.memory.total >> 20, cards.join(", "), disks.join(", ")
        );
        if let Ok(mut lines) = self.lines.lock() {
            lines.push(format!("{}  {text}", now()));
        }
    }

    /// Ends, and leaves everything in a file of the desktop. Takes a moment: not for the thread of a window.
    pub fn finish(self) -> Result<PathBuf, String> {
        self.finish_in(&places::known(&FOLDERID_Desktop).ok_or("no desktop")?)
    }

    fn finish_in(self, folder: &Path) -> Result<PathBuf, String> {
        self.on.store(false, Relaxed);
        std::thread::sleep(Duration::from_millis(1200));
        let read = |path: Option<PathBuf>| path.and_then(|p| std::fs::read(p).ok()).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let recorded = read(record::path());
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let name = format!("RustWin recording {:04}-{:02}-{:02} {:02}-{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute);
        let mut text: Vec<String> = vec!["RustWin: what a mode did, and how the mouse took it.".into(), "No keys, no titles of windows and no names of files are here.".into(), String::new()];
        text.extend(self.about);
        let mine = self.lines.lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default();
        text.push(String::new());
        text.extend(together(recorded.lines().map(str::to_owned).collect(), mine));
        let mut devices: Vec<(isize, u32)> = DEVICES.lock().map(|mut d| std::mem::take(&mut *d).into_iter().collect()).unwrap_or_default();
        devices.sort_by_key(|(_, times)| std::cmp::Reverse(*times));
        text.extend([String::new(), "-------- who moved the pointer, and how many times".into()]);
        text.extend(devices.iter().map(|(device, times)| format!("{times}{}", if *device == 0 { "    a program".into() } else { unsafe { mouse(HANDLE(*device as *mut _)) } })));
        for (title, file) in [("the supervisor, from before", record::folder().map(|f| f.join("supervisor.log"))), ("the monitor, from before", Some(rustwin_core::log::data_dir().join("monitor.log"))), ("the keys, from before", Some(rustwin_core::log::data_dir().join("keys.log")))] {
            let log = read(file);
            let lines: Vec<&str> = log.lines().collect();
            text.extend([String::new(), format!("-------- {title}")]);
            text.extend(lines[lines.len().saturating_sub(LINES)..].iter().map(|l| l.chars().take(400).collect()));
        }
        // With the ends of line of Windows, for whoever opens it with anything.
        let text: String = text.iter().map(|l| scrub(l) + "\r\n").collect();
        let path = places::free(folder, &name, "txt");
        std::fs::write(&path, text).map_err(|e| e.to_string())?;
        Ok(path)
    }
}

impl Counts {
    fn say(&self, moved: i32) -> String {
        let take = |a: &AtomicU32| a.swap(0, Relaxed);
        let (messages, took) = (take(&self.messages), self.took.swap(0, Relaxed));
        let average = if messages > 0 { took as f64 / messages as f64 / 1000.0 } else { 0.0 };
        let ms = |a: &AtomicU32| take(a) as f64 / 1000.0;
        format!(
            "window: {messages} messages take {average:.2} worst {:.1} ms, a call {:.1} ms | the mouse says {} times, {} steps, pointer {moved} away | {} pictures, longest wait {:.1} ms",
            ms(&self.worst), ms(&self.call), take(&self.raw), self.far.swap(0, Relaxed), take(&self.frames), ms(&self.gap)
        )
    }
}

/// Two lists in order of time. What has none goes with the line before it.
fn together(one: Vec<String>, other: Vec<String>) -> Vec<String> {
    let is_time = |l: &str| l.len() > 12 && l.as_bytes()[2] == b':' && l.as_bytes()[8] == b'.';
    let mut last = String::new();
    let mut all: Vec<(String, String)> = Vec::new();
    for list in [one, other] {
        for line in list {
            if is_time(&line) {
                last = line[..12].to_owned();
            }
            all.push((last.clone(), line));
        }
        last.clear();
    }
    // Recording through midnight, the small hours go after the last ones.
    let wraps = all.iter().any(|(t, _)| t.starts_with("23:")) && all.iter().any(|(t, _)| t.starts_with("00:"));
    all.sort_by(|(a, _), (b, _)| (wraps && a.starts_with("00:"), a).cmp(&(wraps && b.starts_with("00:"), b)));
    all.into_iter().map(|(_, line)| line).collect()
}

// The computer, as far as the mouse goes.

fn about(computer: &Computer) -> Vec<String> {
    const PLACE: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let windows = |name: &str| reg::string(HKLM, PLACE, name).unwrap_or_default();
    let mouse = |name: &str| reg::string(HKCU, r"Control Panel\Mouse", name).unwrap_or_default();
    let desktop = |name: &str| reg::string(HKCU, r"Control Panel\Desktop", name).or_else(|| reg::dword(HKCU, r"Control Panel\Desktop", name).map(|v| v.to_string())).unwrap_or_else(|| "as it comes".into());
    let cards: Vec<String> = computer.cards.iter().map(|(name, memory)| format!("{name} {} MB", memory >> 20)).collect();
    let mut lines = vec![
        format!("monitor: RustWin {}", rustwin_core::releases::version()),
        format!("Windows {} {} ({}.{}), build {}", windows("EditionID"), windows("DisplayVersion"), windows("CurrentBuildNumber"), reg::dword(HKLM, PLACE, "UBR").unwrap_or_default(), windows_build()),
        format!("{}, {} cores, {} threads | {} | {}", computer.processor.name, computer.processor.cores, computer.processor.threads, cards.join(", "), if on_battery() { "on battery" } else { "plugged in" }),
        format!("screens: {}", screens().join(", ")),
        format!("mouse: speed {}, acceleration {} ({}, {}), trails {}, Windows waits for who listens {} ms", mouse("MouseSensitivity"), mouse("MouseSpeed"), mouse("MouseThreshold1"), mouse("MouseThreshold2"), mouse("MouseTrails"), desktop("LowLevelHooksTimeout")),
        format!("between the mouse and Windows: {} | {}", filters("{4D36E96F-E325-11CE-BFC1-08002BE10318}"), filters("{745A17A0-74D3-11D0-B6FE-00A0C90F57DA}")),
        "mice:".into(),
    ];
    lines.extend(mice());
    lines
}

fn on_battery() -> bool {
    let mut state = windows::Win32::System::Power::SYSTEM_POWER_STATUS::default();
    unsafe { windows::Win32::System::Power::GetSystemPowerStatus(&mut state) }.is_ok() && state.ACLineStatus == 0
}

fn screens() -> Vec<String> {
    let all = monitors().into_iter().map(|m| format!("{}x{} {:.0} %", m.rect.right - m.rect.left, m.rect.bottom - m.rect.top, m.scale * 100.0));
    let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    let main = unsafe { EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut mode) }.as_bool().then(|| format!("the main one at {} Hz", mode.dmDisplayFrequency));
    all.chain(main).collect()
}

/// Drivers that other programs have put in the way of a kind of device.
fn filters(class: &str) -> String {
    let key = format!(r"SYSTEM\CurrentControlSet\Control\Class\{class}");
    let of = |name: &str| strings(&key, name).join(" + ");
    format!("{} / {}", of("UpperFilters"), of("LowerFilters"))
}

fn strings(key: &str, name: &str) -> Vec<String> {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_MULTI_SZ, RegGetValueW};
    let mut data = [0u16; 1024];
    let mut size = size_of_val(&data) as u32;
    let read = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_REG_MULTI_SZ, None, Some(data.as_mut_ptr().cast()), Some(&mut size)) };
    if read.is_err() {
        return Vec::new();
    }
    data[..(size as usize / 2).min(data.len())].split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}

fn mice() -> Vec<String> {
    unsafe {
        let size = size_of::<RAWINPUTDEVICELIST>() as u32;
        let mut count = 0;
        GetRawInputDeviceList(None, &mut count, size);
        let mut list = vec![RAWINPUTDEVICELIST::default(); count as usize + 8];
        count = list.len() as u32;
        let got = GetRawInputDeviceList(Some(list.as_mut_ptr()), &mut count, size);
        list.truncate(if got == u32::MAX { 0 } else { got as usize });
        list.iter().filter(|d| d.dwType == RIM_TYPEMOUSE).map(|d| mouse(d.hDevice)).collect()
    }
}

unsafe fn mouse(device: HANDLE) -> String {
    unsafe {
        let mut length = 0;
        GetRawInputDeviceInfoW(Some(device), RIDI_DEVICENAME, None, &mut length);
        let mut buffer = vec![0u16; length as usize + 1];
        GetRawInputDeviceInfoW(Some(device), RIDI_DEVICENAME, Some(buffer.as_mut_ptr().cast()), &mut length);
        let path = from_wide(&buffer);
        let mut about = RID_DEVICE_INFO { cbSize: size_of::<RID_DEVICE_INFO>() as u32, ..Default::default() };
        let mut size = about.cbSize;
        GetRawInputDeviceInfoW(Some(device), RIDI_DEVICEINFO, Some((&raw mut about).cast()), &mut size);
        let buttons = about.Anonymous.mouse.dwNumberOfButtons;
        // Without asking to read from it, which Windows keeps for itself.
        let (mut name, mut maker) = ([0u16; 128], [0u16; 128]);
        if let Ok(file) = CreateFileW(&HSTRING::from(&path), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) {
            HidD_GetProductString(file, name.as_mut_ptr().cast(), size_of_val(&name) as u32);
            HidD_GetManufacturerString(file, maker.as_mut_ptr().cast(), size_of_val(&maker) as u32);
            let _ = CloseHandle(file);
        }
        // The rest of it is a number of this one in particular.
        let model = rustwin_keyboard::devices::key(&path);
        format!("    {model} {} {}, {buttons} buttons", from_wide(&maker), from_wide(&name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_halves_make_one() {
        let lines = |all: &[&str]| all.iter().map(|l| l.to_string()).collect::<Vec<_>>();
        let one = lines(&["10:00:01.000  a", "10:00:03.000  c", "and more of it", "10:00:05.000  e"]);
        let other = lines(&["10:00:02.500  b", "10:00:04.000  d"]);
        assert_eq!(together(one, other), ["10:00:01.000  a", "10:00:02.500  b", "10:00:03.000  c", "and more of it", "10:00:04.000  d", "10:00:05.000  e"]);
        assert_eq!(together(lines(&["23:59:59.000  a", "00:00:01.000  c"]), lines(&["00:00:00.500  b"])), ["23:59:59.000  a", "00:00:00.500  b", "00:00:01.000  c"]);
    }

    #[test]
    fn it_measures_and_leaves_a_file() {
        let folder = std::env::temp_dir().join(format!("rustwin-probe-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let probe = Probe::start(&Computer::default());
        std::thread::sleep(Duration::from_millis(2300));
        probe.sample(&Sample::default());
        let text = std::fs::read_to_string(probe.finish_in(&folder).unwrap()).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        let lines: Vec<&str> = text.lines().filter(|l| l.contains("window: ")).collect();
        println!("GRABACION {}", lines.join("\n"));
        // It gets its own messages, and the compositor is there.
        assert!(lines.len() >= 2 && lines.iter().all(|l| !l.contains("window: 0 messages") && !l.contains("| 0 pictures")), "{text}");
        assert!(text.contains("    computer: ") && text.contains("mice:") && text.contains("-------- the supervisor"));
    }

    #[test]
    fn this_computer_is_described_without_its_owner() {
        let all: Vec<String> = about(&Computer::default()).iter().map(|l| scrub(l)).collect();
        println!("GRABACION {}", all.join("\n"));
        let user = std::env::var("USERNAME").unwrap_or_default();
        assert!(all.iter().any(|l| l.starts_with("mouse: speed")) && all.iter().all(|l| user.len() < 3 || !l.contains(&user)));
        assert!(filters("{4D36E96F-E325-11CE-BFC1-08002BE10318}").contains("mouclass"));
    }
}
