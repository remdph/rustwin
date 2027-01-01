//! The sound panel: what is playing, where sound goes and comes from, how loud, and which application makes it.

use crate::app;
use crate::panel::{Content, Pass, Sign};
use crate::playing::{self, Order, Player, SECOND, Song};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};
use rustwin_core::gfx::{Bitmap, Gfx, RectF, rect};
use rustwin_core::i18n::tr;
use rustwin_core::log;
use rustwin_core::shell::images::app_icon;
use rustwin_core::sound::{Device, choose, devices, enable};
use rustwin_core::ui::{Align, Event, id};
use rustwin_core::win::{file_description, process_path};
use windows::Win32::Foundation::{HWND, S_OK};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::core::{Interface, Result};

/// An application that makes sound, with all its streams.
struct Source {
    /// Path of the program, or empty for the sounds of Windows.
    path: String,
    name: String,
    icon: Option<Bitmap>,
    streams: Vec<ISimpleAudioVolume>,
}

/// The microphone open only to see its level.
struct Trial(IAudioClient);

impl Drop for Trial {
    fn drop(&mut self) {
        let _ = unsafe { self.0.Stop() };
    }
}

pub struct Audio {
    gfx: Rc<Gfx>,
    system: Option<IMMDeviceEnumerator>,
    outputs: RefCell<Vec<Device>>,
    inputs: RefCell<Vec<Device>>,
    sources: RefCell<Vec<Source>>,
    peaks: Cell<(f32, f32)>,
    more: Cell<bool>,
    /// Whether the devices of each kind are listed: output and input.
    open: [Cell<bool>; 2],
    trial: RefCell<Option<Trial>>,
    songs: RefCell<Vec<Song>>,
    /// Their covers, with the number of each one.
    covers: RefCell<Vec<(u64, Bitmap)>>,
    /// Where the user is taking one of them, from 0 to 1, and until when it is shown there once it is let go of: programs
    /// take a moment to say that they are there.
    seeking: RefCell<Option<(Player, f32, Option<Instant>)>>,
    /// Something changed under the panel and has to be read again.
    stale: Cell<bool>,
}

impl Drop for Audio {
    fn drop(&mut self) {
        app::app().playing.leave();
    }
}

/// Windows puts first the one that was used last, and the user would find another one under the mouse after pausing it. While
/// they are seen, each one stays where it is, and new ones go at the end.
fn keep_order(before: &[Song], now: &mut [Song]) {
    now.sort_by_key(|song| before.iter().position(|b| b.player == song.player).unwrap_or(usize::MAX));
}

/// A time as players write it: 1:30, or 1:02:30.
fn minutes(time: i64) -> String {
    let all = time.max(0) / SECOND;
    let (h, m, s) = (all / 3600, all / 60 % 60, all % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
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

impl Audio {
    pub fn new(gfx: Rc<Gfx>) -> Self {
        let audio = Self {
            gfx,
            system: unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok(),
            outputs: RefCell::default(),
            inputs: RefCell::default(),
            sources: RefCell::default(),
            peaks: Cell::default(),
            more: Cell::default(),
            trial: RefCell::default(),
            songs: RefCell::default(),
            covers: RefCell::default(),
            seeking: RefCell::default(),
            stale: Cell::default(),
            open: Default::default(),
        };
        audio.read();
        app::app().playing.look();
        audio.read_songs();
        audio
    }

    /// Returns whether there is anything new.
    fn read_songs(&self) -> bool {
        let mut songs = app::app().playing.songs();
        keep_order(&self.songs.borrow(), &mut songs);
        let changed = *self.songs.borrow() != songs;
        let mut covers = self.covers.borrow_mut();
        covers.retain(|(number, _)| songs.iter().any(|s| s.look.as_ref().is_some_and(|(n, _)| n == number)));
        for (number, pixels) in songs.iter().filter_map(|s| s.look.as_ref()) {
            if !covers.iter().any(|(n, _)| n == number)
                && let Ok(bitmap) = self.gfx.bitmap(pixels)
            {
                covers.push((*number, bitmap));
            }
        }
        self.songs.replace(songs);
        changed
    }

    /// What a program is playing: its cover, what it is, how far it is, and the buttons.
    fn song(&self, p: &mut Pass, song: &Song) {
        let (s, t) = (p.s(), p.ui.t);
        let r = p.row(60.0);
        let side = 52.0 * s;
        let picture = rect(r.left, (r.top + r.bottom - side) / 2.0, side, side);
        let covers = self.covers.borrow();
        let bitmap = song.look.as_ref().and_then(|(number, _)| covers.iter().find(|(n, _)| n == number)).map(|(_, b)| b);
        if !song.has_cover {
            p.ui.fill(picture, t.shape.radius, t.colors.hover);
        }
        match (bitmap, p.ui.canvas) {
            // Videos have wide ones: the middle is seen.
            (Some(bitmap), Some(c)) if song.has_cover => {
                let (w, h) = rustwin_core::gfx::bitmap_size(bitmap);
                let most = w.min(h);
                c.image_part(bitmap, rect((w - most) / 2.0, (h - most) / 2.0, most, most), picture, t.shape.radius * s, false);
            }
            (Some(bitmap), Some(c)) => c.image(bitmap, rustwin_core::ui::inset(picture, 10.0 * s, 10.0 * s), 1.0),
            _ => p.ui.glyph('\u{E8D6}', picture, t.colors.text_secondary),
        }

        let each = 32.0 * s;
        let middle = (r.top + r.bottom - each) / 2.0;
        let switch = if song.playing { '\u{E769}' } else { '\u{E768}' };
        let buttons = [(Order::Previous, '\u{E892}', song.can_previous), (Order::Toggle, switch, song.can_switch), (Order::Next, '\u{E893}', song.can_next)];
        let left = r.right - each * 3.0 + 6.0 * s;
        for (i, (order, glyph, can)) in buttons.into_iter().enumerate() {
            let at = rect(left + i as f32 * each, middle, each, each);
            let touch = if can { p.ui.touch(id((&song.player, i)), at) } else { Default::default() };
            if touch.hover {
                p.ui.fill(at, t.shape.radius, t.colors.hover);
            }
            p.ui.glyph(glyph, at, if can { t.colors.text } else { t.colors.text_disabled });
            if touch.clicked {
                app::app().playing.order(&song.player, order);
            }
        }

        let text = RectF { left: picture.right + 12.0 * s, right: left - 8.0 * s, ..r };
        let name = if song.title.is_empty() { &song.app } else { &song.title };
        let detail = match (song.title.is_empty(), song.artist.is_empty()) {
            (true, _) => String::new(),
            (_, true) => song.app.clone(),
            _ => format!("{} · {}", song.artist, song.app),
        };
        let (top, under) = (r.top + 9.0 * s, r.top + 31.0 * s);
        if detail.is_empty() {
            p.ui.text(name, &p.ui.fonts.strong, text, t.colors.text, Align::Left);
        } else {
            p.ui.text(name, &p.ui.fonts.strong, RectF { top, bottom: under, ..text }, t.colors.text, Align::Left);
            p.ui.text(&detail, &p.ui.fonts.small, RectF { top: under, bottom: under + 20.0 * s, ..text }, t.colors.text_secondary, Align::Left);
        }
        if let Some(progress) = &song.progress {
            self.progress(p, song, progress.start, progress.end, progress.now(song.playing, playing::now()));
        }
    }

    fn progress(&self, p: &mut Pass, song: &Song, start: i64, end: i64, now: i64) {
        let (s, t) = (p.s(), p.ui.t);
        let r = p.row(28.0);
        let long = (end - start) as f32;
        let mut seeking = self.seeking.borrow_mut();
        let taken = seeking.as_ref().filter(|(player, ..)| *player == song.player).map(|(_, at, _)| *at);
        let mut at = taken.unwrap_or((now - start) as f32 / long);
        let side = 44.0 * s;
        let track = RectF { left: r.left + side, right: r.right - side, ..r };
        if song.can_seek {
            if let Some(to) = p.ui.slider(id(("seek", &song.player)), at, track) {
                at = to;
                *seeking = Some((song.player.clone(), to, None));
            } else if p.ui.event == Event::Release
                && let Some((player, to, until @ None)) = seeking.as_mut()
                && *player == song.player
            {
                // Only where it is left: programs do not like to be taken to a hundred places.
                *until = Some(Instant::now() + Duration::from_millis(900));
                app::app().playing.order(&song.player, Order::Seek(start + (*to as f64 * (end - start) as f64) as i64));
            }
        } else {
            let middle = (r.top + r.bottom) / 2.0;
            let bar = RectF { left: track.left + 10.0 * s, right: track.right - 10.0 * s, top: middle - 2.0 * s, bottom: middle + 2.0 * s };
            p.ui.fill(bar, 2.0, t.colors.hover);
            p.ui.fill(RectF { right: bar.left + (bar.right - bar.left) * at.clamp(0.0, 1.0), ..bar }, 2.0, t.colors.accent);
        }
        let shown = (at as f64 * (end - start) as f64) as i64;
        p.ui.text(&minutes(shown), &p.ui.fonts.small, RectF { right: track.left, ..r }, t.colors.text_secondary, Align::Left);
        p.ui.text(&minutes(end - start), &p.ui.fonts.small, RectF { left: track.right, ..r }, t.colors.text_secondary, Align::Right);
    }

    /// The volume of what is heard, with the arrows of the keyboard.
    fn turn_volume(&self, by: f32) {
        if let Some(device) = self.outputs.borrow().iter().find(|d| d.chosen && d.enabled) {
            device.set_level((device.level().0 + by).clamp(0.0, 1.0));
        }
    }

    fn read(&self) {
        let Some(system) = &self.system else { return };
        self.outputs.replace(devices(system, eRender).unwrap_or_default());
        self.inputs.replace(devices(system, eCapture).unwrap_or_default());
        self.read_sources();
    }

    fn read_sources(&self) {
        let Some(system) = &self.system else { return };
        let found = sources(&self.gfx, system, &self.sources.borrow()).unwrap_or_default();
        self.sources.replace(found);
    }

    /// Opens the microphone in use, which is what makes its meter move.
    fn try_microphone(&self) {
        let open = || -> Result<Trial> {
            unsafe {
                let system = self.system.as_ref().ok_or(windows::core::Error::empty())?;
                let device = system.GetDefaultAudioEndpoint(eCapture, eMultimedia)?;
                let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                let format = client.GetMixFormat()?;
                let ready = client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 10_000_000, 0, format, None);
                CoTaskMemFree(Some(format.cast()));
                ready?;
                client.Start()?;
                Ok(Trial(client))
            }
        };
        match open() {
            Ok(trial) => drop(self.trial.replace(Some(trial))),
            Err(e) => log!("try microphone: {e}"),
        }
    }

    /// List of the devices of one kind, and the volume of the one in use.
    fn side(&self, p: &mut Pass, list: &RefCell<Vec<Device>>, input: bool) {
        let devices = list.borrow();
        let kind = if input { "input" } else { "output" };
        p.heading(if input { tr("Input", "Entrada") } else { tr("Output", "Salida") });
        let current = devices.iter().find(|d| d.chosen && d.enabled);
        let Some(current) = current else {
            return p.note(if input { tr("There is no microphone.", "No hay ningún micrófono.") } else { tr("There is nowhere to play sound.", "No hay por dónde sonar.") });
        };
        // First which one it is, and below it how loud.
        let mut wanted = None;
        let usable = devices.iter().filter(|d| d.enabled).count();
        let open = &self.open[input as usize];
        if usable > 1 && p.opener(id((kind, "list")), Sign::Glyph(current.glyph), &current.name, &current.owner, open.get()) {
            open.set(!open.get());
        }
        for device in devices.iter().filter(|d| d.enabled && (usable == 1 || open.get())) {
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
        p.meter(if input { self.peaks.get().1 } else { self.peaks.get().0 });
        drop(devices);
        if let Some(device) = wanted {
            choose(&device);
            open.set(false);
            if input && self.trial.take().is_some() {
                self.try_microphone();
            }
            self.stale.set(true);
        }
    }

    fn details(&self, p: &mut Pass) {
        let balance = self.outputs.borrow().iter().find(|d| d.chosen).and_then(Device::balance);
        if let Some(now) = balance {
            p.heading(tr("Balance, left and right", "Balance, izquierda y derecha"));
            let r = p.row(36.0);
            let s = p.s();
            let track = rustwin_core::gfx::RectF { left: r.left + 4.0 * s, right: r.right - 4.0 * s, ..r };
            if let Some(at) = p.ui.slider(id("balance"), now / 2.0 + 0.5, track) {
                // The middle is easy to find.
                let to = at * 2.0 - 1.0;
                let to = if to.abs() < 0.06 { 0.0 } else { to };
                self.outputs.borrow().iter().filter(|d| d.chosen).for_each(|d| d.set_balance(to));
            }
        }
        for (list, title) in [(&self.outputs, tr("Output devices", "Dispositivos de salida")), (&self.inputs, tr("Input devices", "Dispositivos de entrada"))] {
            p.heading(title);
            let mut change = None;
            for device in list.borrow().iter() {
                let name = format!("{} · {}", device.name, device.owner);
                if let Some(on) = p.toggle(id(("enable", &device.id)), &name, "", device.enabled) {
                    change = Some((device.id.clone(), on));
                }
            }
            if let Some((device, on)) = change {
                enable(&device, on);
                self.stale.set(true);
            }
        }
    }
}

impl Content for Audio {
    fn draw(&self, p: &mut Pass) {
        p.title(tr("Sound", "Sonido"));
        let songs = self.songs.borrow();
        for (i, song) in songs.iter().enumerate() {
            if i > 0 {
                p.space(8.0);
            }
            self.song(p, song);
        }
        if !songs.is_empty() {
            p.line();
        }
        drop(songs);
        self.side(p, &self.outputs, false);
        self.side(p, &self.inputs, true);
        let testing = self.trial.borrow().is_some();
        let label = if testing { tr("Stop trying it", "Dejar de probarlo") } else { tr("Try the microphone", "Probar el micrófono") };
        if self.inputs.borrow().iter().any(|d| d.chosen && d.enabled) && p.buttons(id("trial"), &[(label, false)]).is_some() {
            if testing { drop(self.trial.take()) } else { self.try_microphone() }
        }
        let sources = self.sources.borrow();
        if !sources.is_empty() {
            p.line();
            p.heading(tr("Applications", "Aplicaciones"));
            for source in sources.iter() {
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
        drop(sources);
        p.line();
        let label = if self.more.get() { tr("Fewer options", "Menos opciones") } else { tr("More options", "Más opciones") };
        if p.buttons(id("more"), &[(label, false)]).is_some() {
            self.more.set(!self.more.get());
        }
        if self.more.get() {
            self.details(p);
        }
    }

    fn tick(&self, count: u32) -> bool {
        // Devices come and go, and the list of applications changes on its own.
        if self.stale.replace(false) || count.is_multiple_of(40) {
            self.read();
        } else if count.is_multiple_of(20) {
            self.read_sources();
        }
        let peak = |list: &RefCell<Vec<Device>>| list.borrow().iter().find(|d| d.chosen).map_or(0.0, Device::peak);
        let (was, now) = (self.peaks.get(), (peak(&self.outputs), peak(&self.inputs)));
        // Falls slower than it rises, which is how the eye reads a sound.
        let next = (now.0.max(was.0 * 0.8 - 0.002).max(0.0), now.1.max(was.1 * 0.8 - 0.002).max(0.0));
        self.peaks.set(next);
        self.seeking.borrow_mut().take_if(|(_, _, until)| until.is_some_and(|t| Instant::now() > t));
        let songs = self.read_songs();
        songs || next != was || count.is_multiple_of(5)
    }

    fn key(&self, key: VIRTUAL_KEY) -> bool {
        let first = self.songs.borrow().first().map(|s| (s.player.clone(), s.can_previous, s.can_next));
        let order = |order| {
            if let Some((player, ..)) = &first {
                app::app().playing.order(player, order);
            }
            true
        };
        match key {
            VK_SPACE => order(Order::Toggle),
            VK_LEFT => order(Order::Previous),
            VK_RIGHT => order(Order::Next),
            VK_UP => {
                self.turn_volume(0.02);
                true
            }
            VK_DOWN => {
                self.turn_volume(-0.02);
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn songs_stay_where_they_are() {
        let songs = |names: &[&str]| names.iter().map(|n| Song::sample(n)).collect::<Vec<_>>();
        let order = |before: &[&str], now: &[&str]| {
            let mut now = songs(now);
            keep_order(&songs(before), &mut now);
            now.into_iter().map(|s| s.title).collect::<Vec<_>>()
        };
        assert_eq!(order(&[], &["b", "a"]), ["b", "a"]);
        assert_eq!(order(&["a", "b"], &["b", "a"]), ["a", "b"]);
        assert_eq!(order(&["a", "b"], &["c", "b", "a"]), ["a", "b", "c"]);
        assert_eq!(order(&["a", "b"], &["b"]), ["b"]);
    }

    #[test]
    fn times_are_written_as_players_do() {
        assert_eq!([0, 9, 90, 244, 3750].map(|s| minutes(s * SECOND)), ["0:00", "0:09", "1:30", "4:04", "1:02:30"]);
        assert_eq!(minutes(-5 * SECOND), "0:00");
    }
}
