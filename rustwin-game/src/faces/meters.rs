//! How the game and the computer are doing, with the last minute of each thing.

use super::tiles;
use crate::card::Face;
use crate::host;
use crate::meter::{Eye, KEPT, Sample};
use crate::target::Target;
use rustwin_core::config;
use rustwin_core::gfx::{self, RectF};
use rustwin_core::i18n::{fill, tr};
use rustwin_core::meters::frames::steady;
use rustwin_core::rows::Rows;
use rustwin_core::theme::Color;
use rustwin_core::ui::{Align, id};

pub struct Meters {
    _eye: Eye,
    has_program: bool,
}

/// The seconds that take the whole width at the beginning.
const FEW: usize = 15;

/// The values of a minute, the newest at the right.
fn graph(p: &mut Rows, r: RectF, values: &[f32], most: f32, color: Color) {
    let Some(c) = p.ui.canvas.filter(|_| values.len() > 1) else { return };
    // It begins with few of them, and then it goes as far as a minute.
    let (s, step) = (p.s(), (r.right - r.left) / (values.len().clamp(FEW, KEPT) - 1) as f32);
    let at = |i: usize, v: f32| (r.right - (values.len() - 1 - i) as f32 * step, r.bottom - (r.bottom - r.top) * (v / most.max(0.001)).clamp(0.0, 1.0));
    let points: Vec<(f32, f32)> = values.iter().enumerate().map(|(i, v)| at(i, *v)).collect();
    c.curve(&points, r.bottom, 1.6 * s, color, color.alpha(0.3));
}

/// What a card of graphics or the memory has in use, from all there is.
fn part((used, all): (u64, u64)) -> f32 {
    if all == 0 { 0.0 } else { used as f32 / all as f32 }
}

impl Meters {
    pub fn new(target: &Target) -> Self {
        Self { _eye: host::open_meter(), has_program: target.pid != 0 }
    }

    fn frames(&self, p: &mut Rows) {
        let (s, t) = (p.s(), p.ui.t);
        let samples: Vec<f32> = host::line(|s| s.frames).into_iter().flatten().collect();
        let r = p.row(46.0);
        let now = samples.last().map_or("–".to_owned(), |f| format!("{f:.0}"));
        if let Ok(font) = p.ui.gfx.font(&t.fonts.text, 34.0 * s, gfx::SEMIBOLD) {
            p.ui.text(&now, &font, r, t.colors.text, Align::Left);
            let left = r.left + p.ui.measure(&now, &font) + 8.0 * s;
            p.ui.text("FPS", &p.ui.fonts.text, RectF { left, top: r.top + 10.0 * s, ..r }, t.colors.text_secondary, Align::Left);
        }
        if let Some(steady) = steady(&samples) {
            let lines = [fill(tr("Average {}", "Media {}"), &[&format!("{:.0}", steady.average)]), fill(tr("Lowest {}", "Mínimo {}"), &[&format!("{:.0}", steady.low)])];
            for (i, line) in lines.iter().enumerate() {
                let top = r.top + (4.0 + 19.0 * i as f32) * s;
                p.ui.text(line, &p.ui.fonts.small, RectF { top, bottom: top + 19.0 * s, ..r }, t.colors.text_secondary, Align::Right);
            }
        }
        let r = p.row(52.0);
        let most = samples.iter().copied().fold(30.0, f32::max) * 1.1;
        graph(p, r, &samples, most, t.colors.accent);
        if samples.is_empty() {
            let text = if self.has_program { tr("Waiting for its first frames", "Esperando sus primeros fotogramas") } else { tr("Open it over a game to see its frames", "Ábrela sobre un juego para ver sus fotogramas") };
            p.ui.text(text, &p.ui.fonts.small, r, t.colors.text_secondary, Align::Left);
        }
        p.space(8.0);
    }
}

impl Face for Meters {
    fn draw(&self, p: &mut Rows) {
        p.title(tr("Performance", "Rendimiento"));
        self.frames(p);
        let now = host::last_sample().unwrap_or_default();
        let t = p.ui.t;
        let heat = |h: Option<f32>| h.map(|h| format!("{h:.0} °C")).unwrap_or_default();
        type Of = fn(&Sample) -> f32;
        let all: [(&str, String, String, Of, Color); 4] = [
            ("CPU", format!("{:.0}%", now.cpu * 100.0), heat(now.cpu_heat), |s| s.cpu, t.monitor.cpu),
            ("GPU", format!("{:.0}%", now.gpu * 100.0), heat(now.gpu_heat), |s| s.gpu, t.monitor.gpu),
            ("RAM", host::gigabytes(now.memory.0), fill(tr("of {}", "de {}"), &[&host::gigabytes(now.memory.1)]), |s| part(s.memory), t.monitor.memory),
            ("VRAM", host::gigabytes(now.video.0), if now.video.1 > 0 { fill(tr("of {}", "de {}"), &[&host::gigabytes(now.video.1)]) } else { String::new() }, |s| part(s.video), t.monitor.disk),
        ];
        for pair in all.chunks(2) {
            tiles(p, 2, 82.0, |p, i, r| {
                let (name, value, more, of, color) = &pair[i];
                let (s, t) = (p.s(), p.ui.t);
                p.ui.fill(r, t.shape.radius, t.colors.hover);
                let inner = rustwin_core::ui::inset(r, 10.0 * s, 0.0);
                let first = RectF { top: r.top + 6.0 * s, bottom: r.top + 24.0 * s, ..inner };
                p.ui.text(name, &p.ui.fonts.small, first, t.colors.text_secondary, Align::Left);
                p.ui.text(more, &p.ui.fonts.small, first, t.colors.text_secondary, Align::Right);
                p.ui.text(value, &p.ui.fonts.strong, RectF { top: r.top + 22.0 * s, bottom: r.top + 44.0 * s, ..inner }, t.colors.text, Align::Left);
                graph(p, RectF { top: r.top + 48.0 * s, bottom: r.bottom - 8.0 * s, ..inner }, &host::line(*of), 1.0, *color);
            });
            p.space(8.0);
        }
        let on = host::view().config.game.meter;
        if let Some(on) = p.toggle(id("always"), tr("Always over the game", "Siempre sobre el juego"), tr("Drag it wherever you want while this is open", "Arrástralo adonde quieras mientras esto está abierto"), on) {
            config::set("game.meter", on.into());
        }
    }

    fn pace(&self) -> u32 {
        500
    }

    fn tick(&self, _: u32) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_of_nothing_is_nothing() {
        assert_eq!((part((5, 0)), part((2, 8))), (0.0, 0.25));
    }
}
