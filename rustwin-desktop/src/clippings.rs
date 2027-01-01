//! The panel of what was copied. A click on something puts it in the clipboard again.

use crate::app;
use crate::clips::{Clip, What};
use crate::notices::ago;
use crate::panel::{Content, Pass};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use rustwin_core::gfx::{Bitmap, Gfx, RectF, bitmap_size, rect};
use rustwin_core::i18n::{counted, fill, tr};
use rustwin_core::log;
use rustwin_core::notices::now;
use rustwin_core::ui::{Align, id};

/// How tall the panel can be.
const TALLEST: f32 = 620.0;
/// Letters of a text that are looked at to show it.
const SEEN: usize = 400;

pub struct Clippings {
    gfx: Rc<Gfx>,
    all: RefCell<Vec<Arc<Clip>>>,
    current: Cell<Option<u64>>,
    pictures: RefCell<HashMap<u64, Option<Bitmap>>>,
    /// The one whose files are not there any more.
    lost: Cell<Option<u64>>,
}

/// The beginning of a text in one line, and how many it has.
fn first_line(text: &str) -> (String, usize) {
    let start: String = text.trim_start().chars().take(SEEN).collect();
    let line = start.lines().next().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
    (line, text.trim().lines().count())
}

fn name_of(file: &str) -> String {
    // A whole drive has no name.
    Path::new(file).file_name().map_or(file.to_owned(), |n| n.to_string_lossy().into_owned())
}

fn folder_of(file: &str) -> String {
    Path::new(file).parent().map(name_of_folder).unwrap_or_default()
}

fn name_of_folder(folder: &Path) -> String {
    name_of(&folder.to_string_lossy())
}

/// What a clip says of itself, and under it.
fn describe(clip: &Clip, now: i64) -> (String, String) {
    let when = ago(clip.when, now);
    match &clip.what {
        What::Text(text) => match first_line(text) {
            (line, 0 | 1) => (line, when),
            (line, lines) => (line, format!("{} · {when}", counted(lines as u64, ("line", "línea"), ("lines", "líneas")))),
        },
        What::Picture { size, .. } => (tr("Picture", "Imagen").to_owned(), format!("{} × {} · {when}", size.0, size.1)),
        What::Files(files) => {
            let name = name_of(&files[0]);
            let name = match files.len() - 1 {
                0 => name,
                more => fill(tr("{} and {} more", "{} y {} más"), &[&name, &more.to_string()]),
            };
            (name, format!("{} · {when}", folder_of(&files[0])))
        }
    }
}

fn glyph_of(what: &What) -> char {
    match what {
        What::Text(text) if text.trim_start().starts_with("http") && !text.trim().contains(char::is_whitespace) => '\u{E71B}',
        What::Text(_) => '\u{E8D2}',
        What::Picture { .. } => '\u{E8B9}',
        What::Files(_) => '\u{E8A5}',
    }
}

impl Clippings {
    pub fn new(gfx: Rc<Gfx>) -> Self {
        let this = Self { gfx, all: RefCell::default(), current: Cell::default(), pictures: RefCell::default(), lost: Cell::default() };
        this.look();
        this
    }

    fn look(&self) {
        let (all, current) = app::app().clips.all();
        self.pictures.borrow_mut().retain(|id, _| all.iter().any(|c| c.id == *id));
        self.all.replace(all);
        self.current.set(current);
    }

    fn picture(&self, clip: &Clip) -> Option<Bitmap> {
        let make = || clip.look.as_ref().and_then(|p| self.gfx.bitmap(p).inspect_err(|e| log!("clipboard: {e}")).ok());
        self.pictures.borrow_mut().entry(clip.id).or_insert_with(make).clone()
    }

    fn row(&self, p: &mut Pass, clip: &Clip, now: i64) {
        let s = p.s();
        let t = p.ui.t;
        let is_picture = matches!(clip.what, What::Picture { .. });
        let r = p.row(if is_picture { 78.0 } else { 54.0 });
        let r = RectF { left: r.left - 8.0 * s, right: r.right + 8.0 * s, ..r };
        let touch = p.ui.touch(id(("clip", clip.id)), r);
        let is_current = self.current.get() == Some(clip.id);
        if is_current {
            p.ui.fill(r, t.shape.radius, t.colors.selection);
        } else if touch.hover {
            p.ui.fill(r, t.shape.radius, t.colors.hover);
        }
        // After the row, so that the click is for the cross.
        let cross = rect(r.right - 34.0 * s, (r.top + r.bottom) / 2.0 - 14.0 * s, 28.0 * s, 28.0 * s);
        let removed = p.ui.touch(id(("remove", clip.id)), cross);
        if touch.hover || removed.hover {
            if removed.hover {
                p.ui.fill(cross, t.shape.radius, t.colors.pressed);
            }
            p.ui.text("\u{E711}", &p.ui.fonts.small_glyphs, cross, t.colors.text_secondary, Align::Center);
        }
        let (wide, tall) = if is_picture { (96.0 * s, 62.0 * s) } else { (32.0 * s, 32.0 * s) };
        let place = rect(r.left + 8.0 * s, (r.top + r.bottom - tall) / 2.0, wide, tall);
        match self.picture(clip).filter(|_| p.ui.visible(&r)) {
            Some(bitmap) => {
                let (w, h) = bitmap_size(&bitmap);
                let scale = (wide / w).min(tall / h);
                let (w, h) = ((w * scale).round(), (h * scale).round());
                let at = rect((place.left + (wide - w) / 2.0).round(), (place.top + (tall - h) / 2.0).round(), w, h);
                if is_picture {
                    p.ui.fill(place, t.shape.radius, t.colors.hover);
                }
                if let Some(c) = p.ui.canvas {
                    c.image_round(&bitmap, at, if is_picture { 3.0 * s } else { 0.0 });
                }
            }
            None => p.ui.glyph(glyph_of(&clip.what), place, if is_current { t.colors.accent } else { t.colors.text }),
        }
        let text = RectF { left: place.right + 12.0 * s, right: cross.left - 4.0 * s, ..r };
        let middle = (r.top + r.bottom) / 2.0;
        let first = RectF { top: middle - 21.0 * s, bottom: middle, ..text };
        let second = RectF { top: middle, bottom: middle + 19.0 * s, ..text };
        let (name, detail) = describe(clip, now);
        let detail = if self.lost.get() == Some(clip.id) { tr("It is not there any more.", "Ya no está ahí.").to_owned() } else { detail };
        p.ui.text(&name, &p.ui.fonts.text, first, t.colors.text, Align::Left);
        p.ui.text(&detail, &p.ui.fonts.small, second, t.colors.text_secondary, Align::Left);
        if removed.clicked {
            app::app().clips.remove(clip.id);
            self.look();
        } else if touch.clicked {
            self.take(p, clip);
        }
    }

    fn take(&self, p: &mut Pass, clip: &Clip) {
        if let What::Files(files) = &clip.what
            && !files.iter().any(|f| Path::new(f).exists())
        {
            return self.lost.set(Some(clip.id));
        }
        app::app().clips.put(clip.id);
        p.panel.close();
    }
}

impl Content for Clippings {
    fn draw(&self, p: &mut Pass) {
        let s = p.s();
        let t = p.ui.t;
        let (r, rest) = p.fixed_title(tr("Clipboard", "Portapapeles"));
        // A copy: a click may change them.
        let all = self.all.borrow().clone();
        if all.is_empty() {
            p.note(tr("What you copy will be here.", "Aquí estará lo que copies."));
            return;
        }
        let label = tr("Clear", "Limpiar");
        let w = p.ui.measure(label, &p.ui.fonts.text) + 46.0 * s;
        let at = rect((r.right - w).round(), (r.top + 3.0 * s).round(), w.round(), (30.0 * s).round());
        let cleared = p.ui.button(id("clear clips"), "", at, false);
        let glyph = RectF { left: at.left + 9.0 * s, right: at.left + 27.0 * s, ..at };
        p.ui.text("\u{E74D}", &p.ui.fonts.small_glyphs, glyph, t.colors.text, Align::Center);
        p.ui.text(label, &p.ui.fonts.text, RectF { left: glyph.right + 6.0 * s, ..at }, t.colors.text, Align::Left);
        let now = now();
        p.under(rest, |p| {
            for clip in &all {
                self.row(p, clip, now);
                p.space(2.0);
            }
        });
        if cleared {
            app::app().clips.clear();
            self.look();
            p.panel.rewind();
        }
    }

    fn tallest(&self) -> f32 {
        TALLEST
    }

    fn tick(&self, count: u32) -> bool {
        // How long ago each one was.
        count.is_multiple_of(20 * 20)
    }

    fn hurry(&self) {
        self.look();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_shows_its_first_line() {
        assert_eq!(first_line("\n\n   let  a = 1;\r\nlet b = 2;\n"), ("let a = 1;".into(), 2));
        assert_eq!(first_line("one"), ("one".into(), 1));
        assert_eq!(first_line(&"x".repeat(5000)).0.len(), SEEN);
    }

    #[test]
    fn files_say_their_name_and_where_they_are() {
        let files = |all: &[&str]| describe(&Clip::sample(What::Files(all.iter().map(|f| f.to_string()).collect())), 0);
        let (one, more) = (files(&[r"C:\Work\a.pdf"]), files(&[r"C:\Work\a.pdf", r"C:\Work\b.pdf", r"C:\Work\c.pdf"]));
        assert_eq!(one.0, "a.pdf");
        assert!(one.1.starts_with("Work · "), "{}", one.1);
        assert!(more.0.starts_with("a.pdf") && more.0.contains('2'), "{}", more.0);
        assert_eq!(files(&[r"D:\"]).0, r"D:\");
    }

    #[test]
    fn addresses_have_their_sign() {
        let sign = |t: &str| glyph_of(&What::Text(t.into()));
        assert_ne!(sign("https://rustwin.dev"), sign("https://rustwin.dev and more"));
        assert_eq!(sign("https://rustwin.dev and more"), sign("text"));
    }
}
