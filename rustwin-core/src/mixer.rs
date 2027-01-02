//! How loud everything is, as it is seen in the sound panel and in the game bar: where sound goes and comes from, and each
//! application that makes it.

use crate::gfx::{Bitmap, Gfx};
use crate::i18n::tr;
use crate::rows::{Rows, Sign};
use crate::shell::images::app_icon;
use crate::sound::{Device, choose, devices};
use crate::ui::id;
use crate::win::{file_description, process_path};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windows::Win32::Foundation::{HWND, S_OK};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::core::{Interface, Result};

/// The devices of one kind: where sound comes out, or where it goes in.
pub struct Ends {
    input: bool,
    pub list: RefCell<Vec<Device>>,
    /// Whether they are listed, and not only the one in use.
    open: Cell<bool>,
}

impl Ends {
    pub fn new(input: bool) -> Self {
        Self { input, list: RefCell::default(), open: Cell::default() }
    }

    pub fn read(&self, system: &IMMDeviceEnumerator) {
        self.list.replace(devices(system, if self.input { eCapture } else { eRender }).unwrap_or_default());
    }

    /// Does something with the one in use.
    pub fn with<R>(&self, run: impl FnOnce(&Device) -> R) -> Option<R> {
        self.list.borrow().iter().find(|d| d.chosen && d.enabled).map(run)
    }

    pub fn peak(&self) -> f32 {
        self.with(Device::peak).unwrap_or(0.0)
    }

    pub fn turn(&self, by: f32) {
        self.with(|device| device.set_level((device.level().0 + by).clamp(0.0, 1.0)));
    }

    /// Which one is in use, with the others when it is opened, and how loud it is. Returns whether another one was chosen.
    pub fn draw(&self, p: &mut Rows, peak: f32) -> bool {
        let (list, input) = (self.list.borrow(), self.input);
        let kind = if input { "input" } else { "output" };
        let Some(current) = list.iter().find(|d| d.chosen && d.enabled) else {
            p.note(if input { tr("There is no microphone.", "No hay ningún micrófono.") } else { tr("There is nowhere to play sound.", "No hay por dónde sonar.") });
            return false;
        };
        // First which one it is, and below it how loud.
        let mut wanted = None;
        let usable = list.iter().filter(|d| d.enabled).count();
        if usable > 1 && p.opener(id((kind, "list")), Sign::Glyph(current.glyph), &current.name, &current.owner, self.open.get()) {
            self.open.set(!self.open.get());
        }
        for device in list.iter().filter(|d| d.enabled && (usable == 1 || self.open.get())) {
            let (_, clicked) = p.option(id((kind, &device.id)), Sign::Glyph(device.glyph), &device.name, &device.owner, device.chosen);
            if clicked && !device.chosen {
                wanted = Some(device.id.clone());
            }
        }
        let (level, off) = current.level();
        let sign = match (input, off, level) {
            (true, true, _) => '\u{F781}',
            (true, ..) => '\u{E720}',
            (_, true, _) => '\u{E74F}',
            (_, _, l) if l < 0.34 => '\u{E993}',
            (_, _, l) if l < 0.67 => '\u{E994}',
            _ => '\u{E995}',
        };
        let (moved, mute) = p.level(id((kind, "main")), Sign::Glyph(sign), level, off);
        if let Some(level) = moved {
            current.set_level(level);
        }
        if mute {
            current.switch_mute();
        }
        p.meter(peak);
        let Some(device) = wanted else { return false };
        choose(&device);
        self.open.set(false);
        true
    }
}

/// An application that makes sound, with all its streams.
struct Source {
    /// Path of the program, or empty for the sounds of Windows.
    path: String,
    name: String,
    icon: Option<Bitmap>,
    streams: Vec<ISimpleAudioVolume>,
}

impl Source {
    fn level(&self) -> (f32, bool) {
        let first = self.streams.first();
        let level = first.and_then(|s| unsafe { s.GetMasterVolume() }.ok()).unwrap_or(1.0);
        (level, first.is_some_and(|s| unsafe { s.GetMute() }.is_ok_and(|m| m.as_bool())))
    }

    fn set_level(&self, level: f32) {
        for stream in &self.streams {
            let _ = unsafe { stream.SetMasterVolume(level, std::ptr::null()) };
        }
    }

    fn switch_mute(&self) {
        let mute = !self.level().1;
        for stream in &self.streams {
            let _ = unsafe { stream.SetMute(mute, std::ptr::null()) };
        }
    }
}

/// Everything that makes sound on a device.
fn sources(gfx: &Gfx, system: &IMMDeviceEnumerator, known: &[Source]) -> Result<Vec<Source>> {
    let mut found: Vec<Source> = Vec::new();
    unsafe {
        let device = system.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
        let sessions = manager.GetSessionEnumerator()?;
        for i in 0..sessions.GetCount()? {
            let session: IAudioSessionControl2 = sessions.GetSession(i)?.cast()?;
            if session.GetState()? == AudioSessionStateExpired {
                continue;
            }
            let stream: ISimpleAudioVolume = session.cast()?;
            let windows = session.IsSystemSoundsSession() == S_OK;
            let program = if windows { None } else { process_path(session.GetProcessId()?) };
            let path = program.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            if !windows && path.is_empty() {
                continue; // It has just closed.
            }
            if let Some(source) = found.iter_mut().find(|s| s.path == path) {
                source.streams.push(stream);
                continue;
            }
            let name = match &program {
                None => tr("Windows sounds", "Sonidos de Windows").to_owned(),
                Some(p) => file_description(p).unwrap_or_else(|| p.file_stem().unwrap_or_default().to_string_lossy().into_owned()),
            };
            let icon = known.iter().find(|s| s.path == path).map(|s| s.icon.clone());
            let icon = icon.unwrap_or_else(|| {
                let pixels = app_icon(&gfx.wic, &path, &path, HWND::default(), 48).ok()?;
                gfx.bitmap(&pixels).ok()
            });
            found.push(Source { path, name, icon, streams: vec![stream] });
        }
    }
    found.sort_by_key(|s| (s.path.is_empty(), s.name.to_lowercase()));
    Ok(found)
}

/// The applications that make sound.
pub struct Mixer {
    gfx: Rc<Gfx>,
    sources: RefCell<Vec<Source>>,
}

impl Mixer {
    pub fn new(gfx: Rc<Gfx>) -> Self {
        Self { gfx, sources: RefCell::default() }
    }

    pub fn read(&self, system: &IMMDeviceEnumerator) {
        let found = sources(&self.gfx, system, &self.sources.borrow()).unwrap_or_default();
        self.sources.replace(found);
    }

    pub fn is_empty(&self) -> bool {
        self.sources.borrow().is_empty()
    }

    pub fn draw(&self, p: &mut Rows) {
        for source in self.sources.borrow().iter() {
            p.note(&source.name);
            let (level, off) = source.level();
            let sign = match &source.icon {
                Some(icon) => Sign::Picture(Some(icon)),
                None => Sign::Glyph('\u{E7F3}'),
            };
            let (moved, mute) = p.level(id(("app", &source.path)), sign, level, off);
            if let Some(level) = moved {
                source.set_level(level);
            }
            if mute {
                source.switch_mute();
            }
        }
    }
}
