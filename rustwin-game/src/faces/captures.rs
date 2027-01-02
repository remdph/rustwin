//! Pictures and videos of the game, and the last ones.

use super::{Big, nth, tiles};
use crate::board;
use crate::card::Face;
use crate::host;
use crate::small::RED;
use crate::store;
use crate::target::Target;
use rustwin_core::config::{self, Config};
use rustwin_core::gfx::{self, rect};
use rustwin_core::i18n::{fill, tr};
use rustwin_core::process;
use rustwin_core::rows::Rows;
use rustwin_core::shortcuts;
use rustwin_core::theme::Color;
use rustwin_core::ui::{Align, id};
use std::cell::RefCell;
use std::path::PathBuf;

/// The last ones that are shown.
const SHOWN: usize = 3;

pub struct Captures {
    target: Target,
    last: RefCell<Vec<PathBuf>>,
}

/// The keys of something, in the keyboard of the user.
fn keys(config: &Config, name: &str) -> String {
    shortcuts::hint(&if config.keyboard.shortcuts == "macos" { format!("mac_{name}") } else { name.to_owned() })
}

fn leave_and(run: impl FnOnce() + 'static) {
    host::soon(move || {
        if let Some(board) = board::current() {
            board.close(false);
        }
        run();
    });
}

impl Captures {
    pub fn new(target: &Target) -> Self {
        let captures = Self { target: target.clone(), last: RefCell::default() };
        captures.look();
        captures
    }

    fn folder(&self) -> PathBuf {
        store::folder(&host::view().config.game, &self.target.name)
    }

    fn look(&self) -> bool {
        let now = store::last(&self.folder(), SHOWN);
        self.last.replace(now.clone()) != now
    }

    fn gallery(&self, p: &mut Rows) {
        let last = self.last.borrow();
        if last.is_empty() {
            return;
        }
        p.space(6.0);
        let tall = (p.w / p.s() - 16.0) / 3.0 * 9.0 / 16.0;
        tiles(p, SHOWN, tall, |p, i, r| {
            let Some(path) = last.get(i) else { return };
            let (s, t) = (p.s(), p.ui.t);
            let touch = p.ui.touch(nth("last", i), r);
            p.ui.fill(r, t.shape.radius, t.colors.hover);
            if let (Some(bitmap), Some(c)) = (host::image(&path.to_string_lossy(), 256, false), p.ui.canvas) {
                // The middle of it, as large as the place.
                let (w, h) = gfx::bitmap_size(&bitmap);
                let zoom = ((r.right - r.left) / w).max((r.bottom - r.top) / h);
                let (wide, high) = ((r.right - r.left) / zoom, (r.bottom - r.top) / zoom);
                c.image_part(&bitmap, rect((w - wide) / 2.0, (h - high) / 2.0, wide, high), r, t.shape.radius * s, false);
            }
            if store::is_video(path) {
                let side = 26.0 * s;
                let at = rect((r.left + r.right - side) / 2.0, (r.top + r.bottom - side) / 2.0, side, side);
                p.ui.fill(at, 13.0, Color::rgb(0, 0, 0).alpha(0.55));
                p.ui.text("\u{E768}", &p.ui.fonts.small_glyphs, at, Color::rgb(255, 255, 255), Align::Center);
            }
            if touch.hover {
                p.ui.stroke(r, t.shape.radius, t.colors.accent);
            }
            if touch.clicked {
                let path = path.to_string_lossy().into_owned();
                leave_and(move || {
                    process::open(None, &path, "");
                });
            }
        });
        p.space(6.0);
        if p.buttons(id("folder"), &[(tr("Open the folder", "Abrir la carpeta"), false)]).is_some() {
            let folder = self.folder().to_string_lossy().into_owned();
            leave_and(move || {
                process::open_folder(&folder);
            });
        }
    }
}

impl Face for Captures {
    fn draw(&self, p: &mut Rows) {
        let config = host::view().config.clone();
        let (game, state) = (&config.game, host::live().state());
        p.title(tr("Captures", "Capturas"));
        p.space(2.0);
        tiles(p, 3, 84.0, |p, i, r| {
            let time = state.recording.map(store::length);
            let keys = keys(&config, ["game_picture", "game_record", "game_replay"][i]);
            let last = fill(tr("Last {} s", "Últimos {} s"), &[&game.replay_seconds]);
            let big = match i {
                0 => Big { glyph: '\u{E722}', name: tr("Picture", "Captura"), detail: &keys, chosen: false, color: None, can: true },
                1 if time.is_some() => Big { glyph: '\u{E71A}', name: tr("Stop", "Parar"), detail: time.as_deref().unwrap_or_default(), chosen: false, color: Some(RED), can: true },
                1 => Big { glyph: '\u{E7C8}', name: tr("Record", "Grabar"), detail: &keys, chosen: false, color: None, can: true },
                _ => Big { glyph: '\u{E81C}', name: &last, detail: &keys, chosen: false, color: None, can: state.ready },
            };
            if big.draw(p, nth("capture", i), r).clicked {
                let (live, target) = (host::live(), &self.target);
                match i {
                    0 => live.picture(target),
                    1 => live.record(target),
                    _ => live.keep(target),
                }
            }
        });
        p.space(6.0);
        let label = fill(tr("Keep the last {} seconds ready", "Tener listos los últimos {} segundos"), &[&game.replay_seconds]);
        for (path, label, on) in [
            ("game.replay", label.as_str(), game.replay),
            ("game.microphone", tr("Include my microphone", "Incluir mi micrófono"), game.microphone),
            ("game.sound", tr("Only the sound of the game", "Solo el sonido del juego"), game.sound == "game"),
        ] {
            if let Some(on) = p.toggle(id(path), label, "", on) {
                config::set(path, if path == "game.sound" { if on { "game" } else { "all" }.into() } else { on.into() });
            }
        }
        self.gallery(p);
    }

    fn tick(&self, count: u32) -> bool {
        count.is_multiple_of(4) && self.look() || count.is_multiple_of(2)
    }
}
