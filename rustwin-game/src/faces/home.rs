//! The card at the top: the game, which cards there are, the time, and the way out.

use super::nth;
use crate::board;
use crate::card::Face;
use crate::host;
use crate::store;
use crate::target::Target;
use rustwin_core::gfx::{RectF, rect};
use rustwin_core::i18n::tr;
use rustwin_core::rows::Rows;
use rustwin_core::ui::{Align, id};
use rustwin_core::{power, process};
use windows::Win32::Globalization::{GetTimeFormatEx, TIME_NOSECONDS};
use windows::core::PCWSTR;

pub struct Home {
    name: String,
    program: String,
    is_game: bool,
}

/// The cards, as they are called here.
fn cards() -> [(&'static str, char, &'static str); 5] {
    [
        ("modes", '\u{EC4A}', tr("Mode", "Modo")),
        ("meters", '\u{E9D9}', tr("Performance", "Rendimiento")),
        ("games", '\u{E7FC}', tr("Games", "Juegos")),
        ("captures", '\u{E722}', tr("Captures", "Capturas")),
        ("sound", '\u{E767}', tr("Sound", "Sonido")),
    ]
}

fn time() -> String {
    let mut buf = [0u16; 32];
    unsafe { GetTimeFormatEx(PCWSTR::null(), TIME_NOSECONDS, None, None, Some(&mut buf)) };
    rustwin_core::win::from_wide(&buf)
}

impl Home {
    pub fn new(target: &Target) -> Self {
        Self { name: target.name.clone(), program: target.program.to_string_lossy().into_owned(), is_game: target.is_game }
    }

    /// How it goes, in a few words.
    fn about(&self) -> String {
        let state = host::live().state();
        let frames = host::last_sample().and_then(|s| s.frames).map(|f| format!("{f:.0} FPS"));
        let recording = state.recording.map(|seconds| format!("{} {}", if state.paused { tr("Paused", "En pausa") } else { tr("Recording", "Grabando") }, store::length(seconds)));
        let all: Vec<String> = frames.into_iter().chain(recording).collect();
        if all.is_empty() && !self.is_game { host::nobody().into() } else { all.join(" · ") }
    }
}

impl Face for Home {
    fn width(&self) -> f32 {
        super::games::WIDE
    }

    fn tall(&self) -> Option<f32> {
        Some(64.0)
    }

    fn draw(&self, p: &mut Rows) {
        let (s, t) = (p.s(), p.ui.t);
        let (w, h) = (p.w, 64.0 * s);
        let side = 36.0 * s;
        let picture = rect(14.0 * s, (h - side) / 2.0, side, side);
        match (host::image(&self.program, 128, true).filter(|_| !self.program.is_empty()), p.ui.canvas) {
            (Some(bitmap), Some(c)) => c.image(&bitmap, picture, 1.0),
            _ => p.ui.glyph('\u{E7FC}', picture, t.colors.text_secondary),
        }
        // From the right, and the name has what is left.
        let each = 36.0 * s;
        let close = rect(w - 12.0 * s - each, (h - each) / 2.0, each, each);
        if p.ui.icon_button(id("close"), '\u{E8BB}', close) {
            host::soon(|| {
                if let Some(board) = board::current() {
                    board.close(true);
                }
            });
        }
        let gear = rect(close.left - each - 2.0 * s, close.top, each, each);
        let touch = p.ui.touch(id("settings"), gear);
        if touch.hover {
            p.ui.fill(gear, t.shape.radius, t.window.item_hover);
        }
        p.ui.glyph('\u{E713}', gear, t.colors.text_secondary);
        if touch.clicked {
            host::soon(|| {
                if let Some(board) = board::current() {
                    board.close(false);
                }
                process::open_rustwin_settings("game");
            });
        }
        let now = time();
        let battery = power::battery().map(|b| format!("{}%", b.percent));
        let wide = p.ui.measure(&now, &p.ui.fonts.strong).max(battery.as_ref().map_or(0.0, |b| p.ui.measure(b, &p.ui.fonts.small))) + 20.0 * s;
        let clock = RectF { left: gear.left - 8.0 * s - wide, right: gear.left - 8.0 * s, top: 0.0, bottom: h };
        match &battery {
            None => p.ui.text(&now, &p.ui.fonts.strong, clock, t.colors.text, Align::Center),
            Some(battery) => {
                p.ui.text(&now, &p.ui.fonts.strong, RectF { top: 12.0 * s, bottom: 33.0 * s, ..clock }, t.colors.text, Align::Center);
                p.ui.text(battery, &p.ui.fonts.small, RectF { top: 32.0 * s, bottom: 51.0 * s, ..clock }, t.colors.text_secondary, Align::Center);
            }
        }
        let board = board::current();
        let (tile, tall) = (84.0 * s, 50.0 * s);
        let first = clock.left - 8.0 * s - cards().len() as f32 * tile;
        for (i, (name, glyph, title)) in cards().into_iter().enumerate() {
            let r = rect(first + i as f32 * tile + 2.0 * s, (h - tall) / 2.0, tile - 4.0 * s, tall);
            let on = board.as_ref().is_some_and(|b| b.is_shown(name));
            let touch = p.ui.touch(nth("card", i), r);
            if on {
                p.ui.fill(r, t.shape.radius, t.colors.selection);
            }
            if touch.hover {
                p.ui.fill(r, t.shape.radius, t.colors.hover);
            }
            let color = if on { t.colors.accent } else { t.colors.text_secondary };
            p.ui.glyph(glyph, RectF { top: r.top + 5.0 * s, bottom: r.top + 28.0 * s, ..r }, color);
            p.ui.text(title, &p.ui.fonts.small, RectF { top: r.top + 27.0 * s, bottom: r.bottom - 4.0 * s, ..r }, if on { t.colors.text } else { t.colors.text_secondary }, Align::Center);
            if touch.clicked {
                host::soon(move || {
                    if let Some(board) = board::current() {
                        board.switch(name);
                    }
                });
            }
        }
        let text = RectF { left: picture.right + 12.0 * s, right: first - 12.0 * s, top: 0.0, bottom: h };
        let about = self.about();
        if about.is_empty() {
            return p.ui.text(&self.name, &p.ui.fonts.strong, text, t.colors.text, Align::Left);
        }
        p.ui.text(&self.name, &p.ui.fonts.strong, RectF { top: 12.0 * s, bottom: 33.0 * s, ..text }, t.colors.text, Align::Left);
        p.ui.text(&about, &p.ui.fonts.small, RectF { top: 32.0 * s, bottom: 51.0 * s, ..text }, t.colors.text_secondary, Align::Left);
    }

    fn tick(&self, count: u32) -> bool {
        count.is_multiple_of(2)
    }
}
