//! The last games, to go back to one or to open it.

use super::{nth, reading, tiles, tiny};
use crate::board;
use crate::card::Face;
use crate::host;
use rustwin_core::gfx::{RectF, rect};
use rustwin_core::i18n::tr;
use rustwin_core::played::Game;
use rustwin_core::rows::Rows;
use rustwin_core::ui::Align;

/// How many fit.
pub const SHOWN: usize = 6;
/// As wide as the home, which is above it.
pub const WIDE: f32 = 808.0;

pub struct Games {
    /// The folder of the one the bar is over.
    now: String,
}

impl Games {
    pub fn new(now: String) -> Self {
        host::look_for_games();
        Self { now }
    }

    fn one(&self, p: &mut Rows, i: usize, r: RectF, game: &Game) {
        let (s, t) = (p.s(), p.ui.t);
        let touch = p.ui.touch(nth("game", i), r);
        if touch.hover || touch.held {
            p.ui.fill(r, t.shape.radius, t.colors.hover);
        }
        let side = 52.0 * s;
        let picture = rect(((r.left + r.right - side) / 2.0).round(), r.top + 8.0 * s, side, side);
        match (host::image(&game.picture, 128, true).filter(|_| !game.picture.is_empty()), p.ui.canvas) {
            (Some(bitmap), Some(c)) => c.image(&bitmap, picture, 1.0),
            _ => p.ui.glyph('\u{E7FC}', picture, t.colors.text_secondary),
        }
        let line = |top: f32, tall: f32| RectF { left: r.left + 6.0 * s, right: r.right - 6.0 * s, top: r.top + top * s, bottom: r.top + (top + tall) * s };
        if let Some(font) = reading(p) {
            p.ui.text(&game.name, &font, line(64.0, 19.0), t.colors.text, Align::Center);
        }
        if let Some(font) = tiny(p) {
            let running = game.running || game.key == self.now;
            let when = if running { tr("Running", "En marcha").into() } else { game.ago() };
            p.ui.text(&when, &font, line(82.0, 16.0), if running { t.colors.accent } else { t.colors.text_secondary }, Align::Center);
        }
        // Only with the mouse over it, and after the rest for it to be what is pressed.
        let mut out = false;
        if touch.hover {
            let corner = rect(r.right - 24.0 * s, r.top + 3.0 * s, 21.0 * s, 21.0 * s);
            let cross = p.ui.touch(nth("out", i), corner);
            if cross.hover {
                p.ui.fill(corner, t.shape.radius, t.colors.hover);
            }
            p.ui.text("\u{E711}", &p.ui.fonts.small_glyphs, corner, if cross.hover { t.colors.text } else { t.colors.text_secondary }, Align::Center);
            out = cross.clicked;
        }
        if out {
            host::forget_game(game.clone());
        } else if touch.clicked {
            let (game, here) = (game.clone(), game.key == self.now);
            host::soon(move || {
                if let Some(board) = board::current() {
                    board.close(here);
                }
                if !here {
                    host::play(game);
                }
            });
        }
    }
}

impl Face for Games {
    fn width(&self) -> f32 {
        WIDE
    }

    fn draw(&self, p: &mut Rows) {
        p.title(tr("Last games", "Últimos juegos"));
        let Some(games) = host::games() else { return p.space(104.0) };
        if games.is_empty() {
            return super::paragraph(p, tr("The games that you play will be here.", "Aquí saldrán los juegos a los que juegues."));
        }
        tiles(p, SHOWN, 104.0, |p, i, r| {
            if let Some(game) = games.get(i) {
                self.one(p, i, r, game);
            }
        });
    }
}
