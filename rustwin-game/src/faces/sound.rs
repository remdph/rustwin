//! What is playing and how loud each thing is, with the same controls as the sound panel.

use crate::card::Face;
use crate::host;
use rustwin_core::gfx::Gfx;
use rustwin_core::i18n::tr;
use rustwin_core::mixer::{Ends, Mixer};
use rustwin_core::playing::Playing;
use rustwin_core::rows::Rows;
use rustwin_core::songs::Songs;
use std::cell::Cell;
use std::rc::Rc;
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};

pub struct Sound {
    system: Option<IMMDeviceEnumerator>,
    playing: Rc<Playing>,
    songs: Songs,
    outputs: Ends,
    mixer: Mixer,
    peak: Cell<f32>,
    stale: Cell<bool>,
}

impl Drop for Sound {
    fn drop(&mut self) {
        self.playing.leave();
    }
}

impl Sound {
    pub fn new(gfx: Rc<Gfx>) -> Self {
        let sound = Self {
            system: unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok(),
            playing: host::playing(),
            songs: Songs::new(gfx.clone()),
            outputs: Ends::new(false),
            mixer: Mixer::new(gfx),
            peak: Cell::default(),
            stale: Cell::default(),
        };
        sound.read();
        sound.playing.look();
        sound.songs.read(&sound.playing);
        sound
    }

    fn read(&self) {
        if let Some(system) = &self.system {
            self.outputs.read(system);
            self.mixer.read(system);
        }
    }
}

impl Face for Sound {
    fn draw(&self, p: &mut Rows) {
        p.title(tr("Sound", "Sonido"));
        if !self.songs.is_empty() {
            self.songs.draw(p, &self.playing);
            p.line();
        }
        if self.outputs.draw(p, self.peak.get()) {
            self.stale.set(true);
        }
        if !self.mixer.is_empty() {
            p.line();
            p.heading(tr("Applications", "Aplicaciones"));
            self.mixer.draw(p);
        }
    }

    fn pace(&self) -> u32 {
        50
    }

    fn tick(&self, count: u32) -> bool {
        if self.stale.replace(false) || count.is_multiple_of(40) {
            self.read();
        }
        let was = self.peak.get();
        // Falls slower than it rises, which is how the eye reads a sound.
        self.peak.set(self.outputs.peak().max(was * 0.8 - 0.002).max(0.0));
        self.songs.read(&self.playing) || self.peak.get() != was || count.is_multiple_of(5)
    }
}
