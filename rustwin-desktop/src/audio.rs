//! The sound panel: what is playing, where sound goes and comes from, how loud, and which application makes it.

use crate::app;
use crate::panel::{Content, Pass};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use rustwin_core::gfx::Gfx;
use rustwin_core::i18n::tr;
use rustwin_core::log;
use rustwin_core::mixer::{Ends, Mixer};
use rustwin_core::playing::Order;
use rustwin_core::songs::Songs;
use rustwin_core::sound::{Device, enable};
use rustwin_core::ui::id;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::core::Result;

/// The microphone open only to see its level.
struct Trial(IAudioClient);

impl Drop for Trial {
    fn drop(&mut self) {
        let _ = unsafe { self.0.Stop() };
    }
}

pub struct Audio {
    system: Option<IMMDeviceEnumerator>,
    outputs: Ends,
    inputs: Ends,
    mixer: Mixer,
    songs: Songs,
    peaks: Cell<(f32, f32)>,
    more: Cell<bool>,
    trial: RefCell<Option<Trial>>,
    /// Something changed under the panel and has to be read again.
    stale: Cell<bool>,
}

impl Drop for Audio {
    fn drop(&mut self) {
        app::app().playing.leave();
    }
}

impl Audio {
    pub fn new(gfx: Rc<Gfx>) -> Self {
        let audio = Self {
            system: unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok(),
            outputs: Ends::new(false),
            inputs: Ends::new(true),
            mixer: Mixer::new(gfx.clone()),
            songs: Songs::new(gfx),
            peaks: Cell::default(),
            more: Cell::default(),
            trial: RefCell::default(),
            stale: Cell::default(),
        };
        audio.read();
        app::app().playing.look();
        audio.songs.read(&app::app().playing);
        audio
    }

    fn read(&self) {
        let Some(system) = &self.system else { return };
        self.outputs.read(system);
        self.inputs.read(system);
        self.mixer.read(system);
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

    fn details(&self, p: &mut Pass) {
        let balance = self.outputs.with(Device::balance).flatten();
        if let Some(now) = balance {
            p.heading(tr("Balance, left and right", "Balance, izquierda y derecha"));
            let r = p.row(36.0);
            let s = p.s();
            let track = rustwin_core::gfx::RectF { left: r.left + 4.0 * s, right: r.right - 4.0 * s, ..r };
            if let Some(at) = p.ui.slider(id("balance"), now / 2.0 + 0.5, track) {
                // The middle is easy to find.
                let to = at * 2.0 - 1.0;
                let to = if to.abs() < 0.06 { 0.0 } else { to };
                self.outputs.with(|d| d.set_balance(to));
            }
        }
        for (list, title) in [(&self.outputs, tr("Output devices", "Dispositivos de salida")), (&self.inputs, tr("Input devices", "Dispositivos de entrada"))] {
            p.heading(title);
            let mut change = None;
            for device in list.list.borrow().iter() {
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
        if !self.songs.is_empty() {
            self.songs.draw(p, &app::app().playing);
            p.line();
        }
        let peaks = self.peaks.get();
        p.heading(tr("Output", "Salida"));
        if self.outputs.draw(p, peaks.0) {
            self.stale.set(true);
        }
        p.heading(tr("Input", "Entrada"));
        if self.inputs.draw(p, peaks.1) {
            if self.trial.take().is_some() {
                self.try_microphone();
            }
            self.stale.set(true);
        }
        let testing = self.trial.borrow().is_some();
        let label = if testing { tr("Stop trying it", "Dejar de probarlo") } else { tr("Try the microphone", "Probar el micrófono") };
        if self.inputs.with(|_| ()).is_some() && p.buttons(id("trial"), &[(label, false)]).is_some() {
            if testing { drop(self.trial.take()) } else { self.try_microphone() }
        }
        if !self.mixer.is_empty() {
            p.line();
            p.heading(tr("Applications", "Aplicaciones"));
            self.mixer.draw(p);
        }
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
        } else if count.is_multiple_of(20)
            && let Some(system) = &self.system
        {
            self.mixer.read(system);
        }
        let (was, now) = (self.peaks.get(), (self.outputs.peak(), self.inputs.peak()));
        // Falls slower than it rises, which is how the eye reads a sound.
        let next = (now.0.max(was.0 * 0.8 - 0.002).max(0.0), now.1.max(was.1 * 0.8 - 0.002).max(0.0));
        self.peaks.set(next);
        let songs = self.songs.read(&app::app().playing);
        songs || next != was || count.is_multiple_of(5)
    }

    fn key(&self, key: VIRTUAL_KEY) -> bool {
        let order = |order| {
            if let Some(player) = self.songs.first() {
                app::app().playing.order(&player, order);
            }
            true
        };
        match key {
            VK_SPACE => order(Order::Toggle),
            VK_LEFT => order(Order::Previous),
            VK_RIGHT => order(Order::Next),
            VK_UP => {
                self.outputs.turn(0.02);
                true
            }
            VK_DOWN => {
                self.outputs.turn(-0.02);
                true
            }
            _ => false,
        }
    }
}
