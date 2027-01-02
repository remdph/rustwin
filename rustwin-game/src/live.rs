//! Pictures and videos of the game. It is not asked what part of the screen: it is the game, with what the game plays, and
//! it goes to a folder with its name.
//!
//! What is recorded is the part of the screen where the game is, so it stops by itself while another program is there.

use crate::host;
use crate::seen::{self, Aside};
use crate::small::{Piece, RED};
use crate::store;
use crate::target::Target;
use rustwin_core::config::{self, Config, RecordOptions};
use rustwin_core::gfx;
use rustwin_core::i18n::{fill, tr};
use rustwin_core::ipc::{self, Recording};
use rustwin_core::record::tape::Tape;
use rustwin_core::record::{self, More, Plan, Recorder, encoder, screen};
use rustwin_core::theme::Color;
use rustwin_core::{fade, grab, log};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use windows::Win32::Foundation::{LPARAM, RECT, WPARAM};

/// A recording that only has the last seconds.
struct Follow {
    recorder: Recorder,
    tape: Arc<Tape>,
    target: Target,
    area: RECT,
    aside: Aside,
}

/// What is being recorded because the user asked for it.
struct Take {
    /// Nothing when it is a part of what [`Follow`] has.
    recorder: Option<Recorder>,
    file: PathBuf,
    target: Target,
    /// Nothing for the same reason.
    aside: Option<Aside>,
}

#[derive(Default)]
pub struct Live {
    follow: RefCell<Option<Follow>>,
    take: RefCell<Option<Take>>,
    /// Getting ready to record: the first time it has to find out who compresses.
    starting: Cell<bool>,
    /// It did not work with the one in front, and there is no use in trying again each second.
    refused: Cell<u32>,
    told: Cell<(u64, u8)>,
}

/// How it is going, for who shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct State {
    /// Seconds.
    pub recording: Option<u64>,
    pub paused: bool,
    /// The last seconds are ready to be kept.
    pub ready: bool,
}

fn options(config: &Config) -> RecordOptions {
    let (game, record) = (config.game.clone(), config.record.clone());
    // With sound in any case: what is heard can change in the middle.
    RecordOptions { quality: game.quality, fps: game.fps, size: game.size, sound: true, microphone: game.microphone, pointer: game.pointer, clicks: false, ..record }
}

fn plan(target: &Target, file: PathBuf, options: RecordOptions, engine: encoder::Engine) -> Plan {
    Plan { area: target.area(), file, options, engine }
}

/// Who compresses, once the bar is out of what will be recorded.
fn ready(options: &RecordOptions, aside: Aside) -> (encoder::Engine, Aside) {
    let engine = record::engine(options);
    aside.wait();
    (engine, aside)
}

fn can_record() -> bool {
    let there = encoder::program().is_some();
    if !there {
        host::tell('\u{E783}', tr("rustwin-ffmpeg.exe is missing", "Falta rustwin-ffmpeg.exe"));
    }
    there
}

impl Live {
    pub fn state(&self) -> State {
        let (take, follow) = (self.take.borrow(), self.follow.borrow());
        let seconds = take.as_ref().map(|t| match (&t.recorder, &*follow) {
            (Some(recorder), _) => recorder.seconds() as u64,
            (None, Some(follow)) => follow.tape.writing().map_or(0, |t| t.as_secs()),
            _ => 0,
        });
        let paused = take.as_ref().and_then(|t| t.recorder.as_ref()).or(follow.as_ref().map(|f| &f.recorder)).is_some_and(Recorder::is_paused);
        State { recording: seconds, paused: seconds.is_some() && paused, ready: follow.as_ref().is_some_and(|f| f.tape.is_ready()) }
    }

    pub fn is_idle(&self) -> bool {
        self.take.borrow().is_none() && self.follow.borrow().is_none() && !self.starting.get()
    }

    // Pictures.

    pub fn picture(&self, target: &Target) {
        let config = host::view().config.clone();
        let (area, pointer) = (target.area(), config.game.pointer);
        let file = match store::file(&config.game, target, "png") {
            Ok(file) => file,
            Err(e) => return host::tell('\u{E783}', &e.to_string()),
        };
        let aside = seen::aside();
        host::work(
            move || -> Result<PathBuf, String> {
                // The one that was opened from may be leaving.
                fade::wait_for_those_leaving();
                aside.wait();
                let pixels = grab::screen(&area, pointer && grab::shown_pointer().is_some());
                drop(aside);
                let pixels = pixels.map_err(|e| e.message())?;
                let png = gfx::wic_factory().and_then(|wic| gfx::png(&wic, &pixels)).map_err(|e| e.message())?;
                std::fs::write(&file, png).map_err(|e| e.to_string())?;
                Ok(file)
            },
            |done| match done {
                Ok(_) => host::kept('\u{E722}', tr("Picture saved", "Captura guardada")),
                Err(e) => {
                    log!("picture: {e}");
                    host::tell('\u{E783}', tr("The picture could not be saved", "No se pudo guardar la captura"));
                }
            },
        );
    }

    // Videos.

    /// Records, or stops.
    pub fn record(&self, target: &Target) {
        if self.take.borrow().is_some() {
            return self.stop();
        }
        if self.starting.get() || !can_record() {
            return;
        }
        let config = host::view().config.clone();
        let file = match store::file(&config.game, target, "mp4") {
            Ok(file) => file,
            Err(e) => return host::tell('\u{E783}', &e.to_string()),
        };
        // The same that already has the last seconds, if it is of this game: two at once would be too much.
        let on_tape = self.follow.borrow().as_ref().filter(|f| f.target.window == target.window).map(|f| f.tape.begin(&file));
        match on_tape {
            Some(Ok(())) => {
                self.take.replace(Some(Take { recorder: None, file, target: target.clone(), aside: None }));
                return host::changed();
            }
            Some(Err(e)) => log!("record: {e}"),
            None => {}
        }
        self.starting.set(true);
        let (options, target) = (options(&config), target.clone());
        let (asked, aside) = (options.clone(), seen::aside());
        host::work(
            move || ready(&asked, aside),
            move |(engine, aside)| {
                let live = host::live();
                live.starting.set(false);
                live.leave_follow();
                let recorder = live.start(plan(&target, file.clone(), options, engine), &target, None);
                live.take.replace(Some(Take { recorder: Some(recorder), file, target, aside: Some(aside) }));
                host::changed();
            },
        );
    }

    fn start(&self, plan: Plan, target: &Target, tape: Option<Arc<Tape>>) -> Recorder {
        let sound = host::view().config.game.sound.clone();
        let only = (sound == "game" && target.pid != 0).then_some(target.pid);
        let recorder = Recorder::start_with(plan, More { only, tape }, screen::frames, || {
            // It may end on its own, when something goes wrong.
            host::back(|| host::live().look(None));
        });
        recorder.sources().0.store(sound != "none", Relaxed);
        recorder
    }

    /// Ends what the user was recording. The file is complete a little later.
    pub fn stop(&self) {
        let Some(take) = self.take.take() else { return };
        host::changed();
        let tape = self.follow.borrow().as_ref().map(|f| f.tape.clone());
        host::work(
            move || {
                let _aside = take.aside;
                match take.recorder {
                    Some(recorder) => recorder.finish().map(|_| ()),
                    None => tape.ok_or_else(|| "the recording ended before".to_owned())?.end(&take.file),
                }
            },
            |done| match done {
                Ok(()) => host::kept('\u{E714}', tr("Video saved", "Vídeo guardado")),
                Err(e) => {
                    log!("video: {e}");
                    host::tell('\u{E783}', tr("The recording failed", "Falló la grabación"));
                }
            },
        );
    }

    /// Keeps the last seconds.
    pub fn keep(&self, target: &Target) {
        let config = host::view().config.clone();
        let tape = self.follow.borrow().as_ref().map(|f| (f.tape.clone(), f.target.clone()));
        let Some((tape, followed)) = tape.filter(|(tape, _)| tape.is_ready()) else {
            return host::tell('\u{E7BA}', if config.game.replay { tr("There is nothing of this game yet", "Todavía no hay nada de este juego") } else { tr("The last seconds are not being kept: turn it on in the bar", "No se están guardando los últimos segundos: actívalo en la barra") });
        };
        let of = if followed.name.is_empty() { target } else { &followed };
        let file = match store::file(&config.game, of, "mp4") {
            Ok(file) => file,
            Err(e) => return host::tell('\u{E783}', &e.to_string()),
        };
        let seconds = config.game.replay_seconds.clone();
        host::work(
            move || tape.keep(&file),
            move |done| match done {
                Ok(()) => host::kept('\u{E81C}', &fill(tr("The last {} seconds, saved", "Los últimos {} segundos, guardados"), &[&seconds])),
                Err(e) => {
                    log!("last seconds: {e}");
                    host::tell('\u{E783}', tr("They could not be saved", "No se pudieron guardar"));
                }
            },
        );
    }

    pub fn microphone(&self) {
        let on = !host::view().config.game.microphone;
        config::set("game.microphone", on.into());
        host::tell(if on { '\u{E720}' } else { '\u{EC54}' }, if on { tr("Microphone on", "Micrófono activado") } else { tr("Microphone off", "Micrófono apagado") });
    }

    /// The options have changed.
    pub fn follow_options(&self, config: &Config) {
        let set = |r: &Recorder| {
            r.sources().0.store(config.game.sound != "none", Relaxed);
            r.sources().1.store(config.game.microphone, Relaxed);
        };
        self.take.borrow().iter().filter_map(|t| t.recorder.as_ref()).for_each(set);
        self.follow.borrow().iter().for_each(|f| set(&f.recorder));
        self.refused.set(0);
    }

    // The last seconds.

    fn leave_follow(&self) {
        if let Some(follow) = self.follow.take() {
            // It takes what ffmpeg needs to end.
            host::work(
                move || {
                    let _aside = follow.aside;
                    drop(follow.recorder.finish());
                },
                |()| {},
            );
        }
    }

    fn begin_follow(&self, target: Target) {
        if self.starting.get() || self.refused.get() == target.pid || !can_record() {
            return;
        }
        self.starting.set(true);
        let config = host::view().config.clone();
        let (options, seconds) = (options(&config), config.game.replay_seconds.parse().unwrap_or(30));
        let (asked, aside) = (options.clone(), seen::aside());
        host::work(
            move || ready(&asked, aside),
            move |(engine, aside)| {
                let live = host::live();
                live.starting.set(false);
                if live.take.borrow().is_some() || live.follow.borrow().is_some() {
                    return;
                }
                let (tape, area) = (Tape::new(seconds), target.area());
                // Nothing is written there.
                let recorder = live.start(plan(&target, std::env::temp_dir().join("rustwin-game.mp4"), options, engine), &target, Some(tape.clone()));
                log!("the last {seconds} s of {}", target.name);
                live.follow.replace(Some(Follow { recorder, tape, target, area, aside }));
            },
        );
    }

    /// Goes with the game: `playing` is the one in front, when it is known.
    pub fn look(&self, playing: Option<&Target>) {
        let wanted = host::view().config.game.replay && host::view().config.game.on;
        // Of what the user asked for.
        let (mut ended, mut alone) = (false, true);
        if let Some(take) = &*self.take.borrow() {
            match &take.recorder {
                Some(recorder) => {
                    recorder.pause(!take.target.is_in_front());
                    ended = recorder.is_over() || !take.target.is_there();
                }
                None => alone = false,
            }
            ended |= !take.target.is_there();
        }
        let gone = self.follow.borrow().as_ref().is_some_and(|f| {
            f.recorder.pause(!f.target.is_in_front());
            let other = playing.is_some_and(|p| p.window != f.target.window);
            // The game has changed its size, and what is recorded is a part of the screen.
            let moved = f.target.is_in_front() && f.target.is_there() && f.target.area() != f.area;
            f.recorder.is_over() || !f.target.is_there() || other || moved || !wanted
        });
        if ended || gone && !alone {
            self.stop();
        }
        if gone {
            if let Some(pid) = self.follow.borrow().as_ref().filter(|f| f.recorder.is_over()).map(|f| f.target.pid) {
                self.refused.set(pid);
            }
            self.leave_follow();
        }
        if wanted && self.follow.borrow().is_none() && self.take.borrow().is_none()
            && let Some(playing) = playing
        {
            self.begin_follow(playing.clone());
        }
        self.tell_desktop();
    }

    /// Says in the bar of the desktop how it goes.
    pub fn tell_desktop(&self) {
        let state = self.state();
        let (kind, seconds) = match (state.recording, state.paused) {
            (None, _) => (Recording::None, 0),
            (Some(seconds), false) => (Recording::Running, seconds),
            (Some(seconds), true) => (Recording::Paused, seconds),
        };
        if self.told.replace((seconds, kind as u8)) != (seconds, kind as u8) {
            ipc::post(ipc::DESKTOP_CLASS, ipc::recording_message(), WPARAM(kind as usize), LPARAM(seconds as isize));
        }
    }

    /// The sign over the game.
    pub fn sign(&self) -> Option<Vec<Piece>> {
        let state = self.state();
        let time = store::length(state.recording?);
        let mut all = vec![Piece::Dot(if state.paused { Color { r: 0.6, g: 0.6, b: 0.6, a: 1.0 } } else { RED }), Piece::Strong(time)];
        if state.paused {
            all.push(Piece::Text(tr("Paused", "En pausa").into()));
        }
        if host::view().config.game.microphone {
            all.push(Piece::Glyph('\u{E720}'));
        }
        Some(all)
    }

    /// Windows is going away, or the program is: what is being recorded is not lost.
    pub fn end(&self) {
        let (take, follow) = (self.take.take(), self.follow.take());
        if let Some(take) = take {
            match (take.recorder, &follow) {
                (Some(recorder), _) => drop(recorder.finish()),
                (None, Some(follow)) => drop(follow.tape.end(&take.file)),
                _ => {}
            }
        }
        if let Some(follow) = follow {
            let _ = follow.recorder.finish();
        }
    }
}
