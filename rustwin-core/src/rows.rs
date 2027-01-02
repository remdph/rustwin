//! Rows one under the other, with what panels are made of: the same in those of the status bar and in the game bar.

use crate::gfx::{Bitmap, RectF, rect};
use crate::theme::Color;
use crate::ui::{Align, Ui, id};

/// One pass over them: the place reached so far and the tools to go on.
pub struct Rows<'a, 'b> {
    pub ui: &'a mut Ui<'b>,
    pub x: f32,
    pub w: f32,
    pub y: f32,
}

/// What goes at the left of a row.
#[derive(Clone, Copy)]
pub enum Sign<'a> {
    Glyph(char),
    Picture(Option<&'a Bitmap>),
}

impl Rows<'_, '_> {
    pub fn s(&self) -> f32 {
        self.ui.s
    }

    pub fn space(&mut self, height: f32) {
        self.y += (height * self.s()).round();
    }

    /// The name of the panel. Returns the row, for what goes at its right.
    pub fn title(&mut self, text: &str) -> RectF {
        let r = self.row(36.0);
        self.ui.text(text, &self.ui.fonts.strong, r, self.ui.t.colors.text, Align::Left);
        r
    }

    pub fn heading(&mut self, text: &str) {
        self.space(8.0);
        let r = self.row(28.0);
        self.ui.text(text, &self.ui.fonts.small, r, self.ui.t.colors.text_secondary, Align::Left);
    }

    pub fn note(&mut self, text: &str) {
        let r = self.row(24.0);
        self.ui.text(text, &self.ui.fonts.small, r, self.ui.t.colors.text_secondary, Align::Left);
    }

    pub fn line(&mut self) {
        self.space(8.0);
        let thick = self.s().round().max(1.0);
        self.ui.fill(rect(self.x, self.y, self.w, thick), 0.0, self.ui.t.colors.stroke);
        self.space(4.0);
    }

    /// Takes a row as wide as the panel.
    pub fn row(&mut self, height: f32) -> RectF {
        let h = (height * self.s()).round();
        let r = rect(self.x, self.y, self.w, h);
        self.y += h;
        r
    }

    /// A row that can be clicked, with a sign or a picture, a name and something under it.
    pub fn option(&mut self, key: u64, sign: Sign, name: &str, detail: &str, chosen: bool) -> (RectF, bool) {
        let s = self.s();
        let r = self.row(if detail.is_empty() { 40.0 } else { 50.0 });
        let r = RectF { left: r.left - 8.0 * s, right: r.right + 8.0 * s, ..r };
        let touch = self.ui.touch(key, r);
        let t = self.ui.t;
        if chosen {
            self.ui.fill(r, t.shape.radius, t.colors.selection);
        } else if touch.hover {
            self.ui.fill(r, t.shape.radius, t.colors.hover);
        }
        let side = 32.0 * s;
        let mark = rect(r.left + 8.0 * s, (r.top + r.bottom - side) / 2.0, side, side);
        self.sign(sign, mark, if chosen { t.colors.accent } else { t.colors.text });
        let text = RectF { left: mark.right + 10.0 * s, right: r.right - 12.0 * s, ..r };
        if detail.is_empty() {
            self.ui.text(name, &self.ui.fonts.text, text, t.colors.text, Align::Left);
        } else {
            let first = RectF { top: r.top + 6.0 * s, bottom: r.top + 27.0 * s, ..text };
            let second = RectF { top: r.top + 26.0 * s, bottom: r.top + 45.0 * s, ..text };
            self.ui.text(name, &self.ui.fonts.text, first, t.colors.text, Align::Left);
            self.ui.text(detail, &self.ui.fonts.small, second, t.colors.text_secondary, Align::Left);
        }
        (r, touch.clicked)
    }

    /// An option that shows or hides others below it.
    pub fn opener(&mut self, key: u64, sign: Sign, name: &str, detail: &str, open: bool) -> bool {
        let s = self.s();
        let (r, clicked) = self.option(key, sign, name, detail, false);
        let at = RectF { left: r.right - 34.0 * s, right: r.right - 10.0 * s, ..r };
        let glyph = if open { "\u{E70E}" } else { "\u{E70D}" };
        self.ui.text(glyph, &self.ui.fonts.small_glyphs, at, self.ui.t.colors.text_secondary, Align::Center);
        clicked
    }

    pub fn sign(&self, sign: Sign, r: RectF, color: Color) {
        match sign {
            Sign::Glyph(glyph) => self.ui.glyph(glyph, r, color),
            Sign::Picture(Some(bitmap)) => {
                if let Some(c) = self.ui.canvas.filter(|_| self.ui.visible(&r)) {
                    let i = 4.0 * self.s();
                    let r = RectF { left: r.left + i, top: r.top + i, right: r.right - i, bottom: r.bottom - i };
                    c.image(bitmap, r, 1.0);
                }
            }
            Sign::Picture(None) => {}
        }
    }

    /// A level with its button at the left and its value at the right. Returns the new level, and whether
    /// the button was clicked.
    pub fn level(&mut self, key: u64, sign: Sign, at: f32, off: bool) -> (Option<f32>, bool) {
        let s = self.s();
        let r = self.row(40.0);
        let side = 32.0 * s;
        let button = rect(r.left, (r.top + r.bottom - side) / 2.0, side, side);
        let touch = self.ui.touch(id((key, "mute")), button);
        if touch.hover {
            self.ui.fill(button, self.ui.t.shape.radius, self.ui.t.colors.hover);
        }
        self.sign(sign, button, if off { self.ui.t.colors.text_disabled } else { self.ui.t.colors.text });
        let track = RectF { left: button.right + 6.0 * s, right: r.right - 44.0 * s, ..r };
        let moved = self.ui.slider(id((key, "level")), at, track);
        let text = RectF { left: r.right - 42.0 * s, ..r };
        let shown = if off { "–".to_owned() } else { format!("{:.0}", moved.unwrap_or(at) * 100.0) };
        self.ui.text(&shown, &self.ui.fonts.text, text, self.ui.t.colors.text_secondary, Align::Right);
        (moved, touch.clicked)
    }

    /// A name with a switch. Returns the new state when it changes.
    pub fn toggle(&mut self, key: u64, name: &str, detail: &str, on: bool) -> Option<bool> {
        let s = self.s();
        let r = self.row(if detail.is_empty() { 38.0 } else { 48.0 });
        let text = RectF { right: r.right - 56.0 * s, ..r };
        if detail.is_empty() {
            self.ui.text(name, &self.ui.fonts.text, text, self.ui.t.colors.text, Align::Left);
        } else {
            let first = RectF { top: r.top + 5.0 * s, bottom: r.top + 26.0 * s, ..text };
            let second = RectF { top: r.top + 25.0 * s, bottom: r.top + 44.0 * s, ..text };
            self.ui.text(name, &self.ui.fonts.text, first, self.ui.t.colors.text, Align::Left);
            self.ui.text(detail, &self.ui.fonts.small, second, self.ui.t.colors.text_secondary, Align::Left);
        }
        self.ui.switch(key, on, r.right, (r.top + r.bottom) / 2.0)
    }

    /// How strong a sound is, from 0 to 1.
    pub fn meter(&mut self, at: f32) {
        let s = self.s();
        let r = self.row(14.0);
        let track = RectF { left: r.left + 48.0 * s, right: r.right - 54.0 * s, top: r.top + 4.0 * s, bottom: r.top + 8.0 * s };
        self.ui.fill(track, 2.0, self.ui.t.colors.hover);
        let right = track.left + (track.right - track.left) * at.clamp(0.0, 1.0);
        self.ui.fill(RectF { right, ..track }, 2.0, self.ui.t.colors.accent);
    }

    /// Buttons in a row, sharing its width. Returns the one clicked.
    pub fn buttons(&mut self, key: u64, labels: &[(&str, bool)]) -> Option<usize> {
        let s = self.s();
        let r = self.row(40.0);
        let gap = 8.0 * s;
        let w = (self.w - gap * (labels.len() - 1) as f32) / labels.len() as f32;
        let mut clicked = None;
        for (i, (label, main)) in labels.iter().enumerate() {
            let at = rect(r.left + i as f32 * (w + gap), r.top + 4.0 * s, w, 32.0 * s);
            if self.ui.button(id((key, i)), label, at, *main) {
                clicked = Some(i);
            }
        }
        clicked
    }
}
