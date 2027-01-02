//! What each card shows.

pub mod captures;
pub mod games;
pub mod home;
pub mod meters;
pub mod modes;
pub mod sound;

use rustwin_core::gfx::{self, Font, RectF, rect};
use rustwin_core::rows::Rows;
use rustwin_core::theme::Color;
use rustwin_core::ui::{Align, Touch, id, inset};
use std::cell::RefCell;
use windows::core::Result;

/// A font and the size it was made with.
type Kept = Option<(f32, Font)>;

thread_local! {
    static READING: RefCell<Kept> = const { RefCell::new(None) };
    static TINY: RefCell<Kept> = const { RefCell::new(None) };
}

/// The one that is kept, made again only when its size changes.
fn kept(kept: &RefCell<Kept>, px: f32, make: impl FnOnce(f32) -> Result<Font>) -> Option<Font> {
    let mut kept = kept.borrow_mut();
    if kept.as_ref().is_none_or(|(size, _)| *size != px) {
        *kept = make(px).ok().map(|font| (px, font));
    }
    kept.as_ref().map(|(_, font)| font.clone())
}

/// For what is read.
fn reading(p: &Rows) -> Option<Font> {
    let ui = &p.ui;
    READING.with(|k| kept(k, (ui.t.window.font_size - 0.5) * ui.s, |px| ui.gfx.paragraph_font(&ui.t.fonts.text, px, gfx::REGULAR)))
}

/// For keys under a button, which may be long.
fn tiny(p: &Rows) -> Option<Font> {
    let ui = &p.ui;
    TINY.with(|k| kept(k, (ui.t.window.font_size - 2.5) * ui.s, |px| ui.gfx.font(&ui.t.fonts.text, px, gfx::REGULAR)))
}

/// A text that takes the lines it needs.
pub fn paragraph(p: &mut Rows, text: &str) {
    let s = p.s();
    let t = p.ui.t;
    let Some(font) = reading(p) else { return };
    let Ok(layout) = p.ui.gfx.kept(text, &font, p.w, 400.0 * s) else { return };
    let r = p.row(gfx::measure(&layout).1 / s + 8.0);
    if let Some(c) = p.ui.canvas {
        c.text(&layout, r.left, r.top + 2.0 * s, t.colors.text_secondary);
    }
}

/// Tiles of the same width in a row, `tall` in device-independent pixels.
pub fn tiles(p: &mut Rows, count: usize, tall: f32, mut draw: impl FnMut(&mut Rows, usize, RectF)) {
    let gap = 8.0 * p.s();
    let r = p.row(tall);
    let wide = (p.w - gap * (count - 1) as f32) / count as f32;
    for i in 0..count {
        draw(p, i, rect((r.left + i as f32 * (wide + gap)).round(), r.top, wide.floor(), r.bottom - r.top));
    }
}

/// A large button with its symbol, its name and what it says below.
pub struct Big<'a> {
    pub glyph: char,
    pub name: &'a str,
    pub detail: &'a str,
    /// It is the one in use.
    pub chosen: bool,
    /// Of another colour, as when it records.
    pub color: Option<Color>,
    pub can: bool,
}

impl Big<'_> {
    pub fn draw(&self, p: &mut Rows, key: u64, r: RectF) -> Touch {
        let (s, t) = (p.s(), p.ui.t);
        let touch = if self.can { p.ui.touch(key, r) } else { Touch::default() };
        let strong = self.color.or(self.chosen.then_some(t.colors.accent));
        p.ui.control(r, touch);
        if let Some(color) = strong {
            p.ui.fill(r, t.shape.radius, color.faded(if touch.held { 0.78 } else if touch.hover { 0.9 } else { 1.0 }));
        }
        let text = strong.map_or(if self.can { t.colors.text } else { t.colors.text_disabled }, rustwin_core::ui::on);
        let tall = r.bottom - r.top;
        let lines = 24.0 * s + 19.0 * s + if self.detail.is_empty() { 0.0 } else { 15.0 * s };
        let top = r.top + (tall - lines) / 2.0;
        p.ui.glyph(self.glyph, RectF { top, bottom: top + 24.0 * s, ..r }, text);
        let inner = inset(r, 5.0 * s, 0.0);
        p.ui.text(self.name, &p.ui.fonts.text, RectF { top: top + 24.0 * s, bottom: top + 43.0 * s, ..inner }, text, Align::Center);
        if let Some(tiny) = tiny(p).filter(|_| !self.detail.is_empty()) {
            let inner = inset(r, 2.0 * s, 0.0);
            p.ui.text(self.detail, &tiny, RectF { top: top + 41.0 * s, bottom: top + 58.0 * s, ..inner }, text.faded(0.68), Align::Center);
        }
        touch
    }
}

/// The key of something that is one of several.
pub fn nth(name: &str, i: usize) -> u64 {
    id((name, i))
}
