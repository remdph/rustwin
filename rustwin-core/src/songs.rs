//! What is playing, as it is seen in the sound panel and in the game bar: its cover, what it is, how far it is, and the
//! buttons.

use crate::gfx::{Bitmap, Gfx, RectF, rect};
use crate::playing::{Order, Player, Playing, SECOND, Song, now};
use crate::rows::Rows;
use crate::ui::{Align, Event, id};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub struct Songs {
    gfx: Rc<Gfx>,
    songs: RefCell<Vec<Song>>,
    /// Their covers, with the number of each one.
    covers: RefCell<Vec<(u64, Bitmap)>>,
    /// Where the user is taking one of them, from 0 to 1, and until when it is shown there once it is let go of: programs
    /// take a moment to say that they are there.
    seeking: RefCell<Option<(Player, f32, Option<Instant>)>>,
}

/// Windows puts first the one that was used last, and the user would find another one under the mouse after pausing it. While
/// they are seen, each one stays where it is, and new ones go at the end.
fn keep_order(before: &[Song], now: &mut [Song]) {
    now.sort_by_key(|song| before.iter().position(|b| b.player == song.player).unwrap_or(usize::MAX));
}

/// A time as players write it: 1:30, or 1:02:30.
fn minutes(time: i64) -> String {
    let all = time.max(0) / SECOND;
    let (h, m, s) = (all / 3600, all / 60 % 60, all % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

impl Songs {
    pub fn new(gfx: Rc<Gfx>) -> Self {
        Self { gfx, songs: RefCell::default(), covers: RefCell::default(), seeking: RefCell::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.songs.borrow().is_empty()
    }

    /// The one that the keys of the panel are for.
    pub fn first(&self) -> Option<Player> {
        self.songs.borrow().first().map(|s| s.player.clone())
    }

    /// Returns whether there is anything new.
    pub fn read(&self, playing: &Playing) -> bool {
        let mut songs = playing.songs();
        keep_order(&self.songs.borrow(), &mut songs);
        // Programs say where they are a moment after they are taken there.
        self.seeking.borrow_mut().take_if(|(_, _, until)| until.is_some_and(|t| Instant::now() > t));
        let changed = *self.songs.borrow() != songs;
        let mut covers = self.covers.borrow_mut();
        covers.retain(|(number, _)| songs.iter().any(|s| s.look.as_ref().is_some_and(|(n, _)| n == number)));
        for (number, pixels) in songs.iter().filter_map(|s| s.look.as_ref()) {
            if !covers.iter().any(|(n, _)| n == number)
                && let Ok(bitmap) = self.gfx.bitmap(pixels)
            {
                covers.push((*number, bitmap));
            }
        }
        self.songs.replace(songs);
        changed
    }

    pub fn draw(&self, p: &mut Rows, playing: &Playing) {
        for (i, song) in self.songs.borrow().iter().enumerate() {
            if i > 0 {
                p.space(8.0);
            }
            self.song(p, playing, song);
        }
    }

    /// What a program is playing: its cover, what it is, how far it is, and the buttons.
    fn song(&self, p: &mut Rows, playing: &Playing, song: &Song) {
        let (s, t) = (p.s(), p.ui.t);
        let r = p.row(60.0);
        let side = 52.0 * s;
        let picture = rect(r.left, (r.top + r.bottom - side) / 2.0, side, side);
        let covers = self.covers.borrow();
        let bitmap = song.look.as_ref().and_then(|(number, _)| covers.iter().find(|(n, _)| n == number)).map(|(_, b)| b);
        if !song.has_cover {
            p.ui.fill(picture, t.shape.radius, t.colors.hover);
        }
        match (bitmap, p.ui.canvas) {
            // Videos have wide ones: the middle is seen.
            (Some(bitmap), Some(c)) if song.has_cover => {
                let (w, h) = crate::gfx::bitmap_size(bitmap);
                let most = w.min(h);
                c.image_part(bitmap, rect((w - most) / 2.0, (h - most) / 2.0, most, most), picture, t.shape.radius * s, false);
            }
            (Some(bitmap), Some(c)) => c.image(bitmap, crate::ui::inset(picture, 10.0 * s, 10.0 * s), 1.0),
            _ => p.ui.glyph('\u{E8D6}', picture, t.colors.text_secondary),
        }

        let each = 32.0 * s;
        let middle = (r.top + r.bottom - each) / 2.0;
        let switch = if song.playing { '\u{E769}' } else { '\u{E768}' };
        let buttons = [(Order::Previous, '\u{E892}', song.can_previous), (Order::Toggle, switch, song.can_switch), (Order::Next, '\u{E893}', song.can_next)];
        let left = r.right - each * 3.0 + 6.0 * s;
        for (i, (order, glyph, can)) in buttons.into_iter().enumerate() {
            let at = rect(left + i as f32 * each, middle, each, each);
            let touch = if can { p.ui.touch(id((&song.player, i)), at) } else { Default::default() };
            if touch.hover {
                p.ui.fill(at, t.shape.radius, t.colors.hover);
            }
            p.ui.glyph(glyph, at, if can { t.colors.text } else { t.colors.text_disabled });
            if touch.clicked {
                playing.order(&song.player, order);
            }
        }

        let text = RectF { left: picture.right + 12.0 * s, right: left - 8.0 * s, ..r };
        let name = if song.title.is_empty() { &song.app } else { &song.title };
        let detail = match (song.title.is_empty(), song.artist.is_empty()) {
            (true, _) => String::new(),
            (_, true) => song.app.clone(),
            _ => format!("{} · {}", song.artist, song.app),
        };
        let (top, under) = (r.top + 9.0 * s, r.top + 31.0 * s);
        if detail.is_empty() {
            p.ui.text(name, &p.ui.fonts.strong, text, t.colors.text, Align::Left);
        } else {
            p.ui.text(name, &p.ui.fonts.strong, RectF { top, bottom: under, ..text }, t.colors.text, Align::Left);
            p.ui.text(&detail, &p.ui.fonts.small, RectF { top: under, bottom: under + 20.0 * s, ..text }, t.colors.text_secondary, Align::Left);
        }
        if let Some(progress) = &song.progress {
            self.progress(p, playing, song, progress.start, progress.end, progress.now(song.playing, now()));
        }
    }

    fn progress(&self, p: &mut Rows, playing: &Playing, song: &Song, start: i64, end: i64, at_now: i64) {
        let (s, t) = (p.s(), p.ui.t);
        let r = p.row(28.0);
        let long = (end - start) as f32;
        let mut seeking = self.seeking.borrow_mut();
        let taken = seeking.as_ref().filter(|(player, ..)| *player == song.player).map(|(_, at, _)| *at);
        let mut at = taken.unwrap_or((at_now - start) as f32 / long);
        let side = 44.0 * s;
        let track = RectF { left: r.left + side, right: r.right - side, ..r };
        if song.can_seek {
            if let Some(to) = p.ui.slider(id(("seek", &song.player)), at, track) {
                at = to;
                *seeking = Some((song.player.clone(), to, None));
            } else if p.ui.event == Event::Release
                && let Some((player, to, until @ None)) = seeking.as_mut()
                && *player == song.player
            {
                // Only where it is left: programs do not like to be taken to a hundred places.
                *until = Some(Instant::now() + Duration::from_millis(900));
                playing.order(&song.player, Order::Seek(start + (*to as f64 * (end - start) as f64) as i64));
            }
        } else {
            let middle = (r.top + r.bottom) / 2.0;
            let bar = RectF { left: track.left + 10.0 * s, right: track.right - 10.0 * s, top: middle - 2.0 * s, bottom: middle + 2.0 * s };
            p.ui.fill(bar, 2.0, t.colors.hover);
            p.ui.fill(RectF { right: bar.left + (bar.right - bar.left) * at.clamp(0.0, 1.0), ..bar }, 2.0, t.colors.accent);
        }
        let shown = (at as f64 * (end - start) as f64) as i64;
        p.ui.text(&minutes(shown), &p.ui.fonts.small, RectF { right: track.left, ..r }, t.colors.text_secondary, Align::Left);
        p.ui.text(&minutes(end - start), &p.ui.fonts.small, RectF { left: track.right, ..r }, t.colors.text_secondary, Align::Right);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn songs_stay_where_they_are() {
        let songs = |names: &[&str]| names.iter().map(|n| Song::sample(n)).collect::<Vec<_>>();
        let order = |before: &[&str], now: &[&str]| {
            let mut now = songs(now);
            keep_order(&songs(before), &mut now);
            now.into_iter().map(|s| s.title).collect::<Vec<_>>()
        };
        assert_eq!(order(&[], &["b", "a"]), ["b", "a"]);
        assert_eq!(order(&["a", "b"], &["b", "a"]), ["a", "b"]);
        assert_eq!(order(&["a", "b"], &["c", "b", "a"]), ["a", "b", "c"]);
        assert_eq!(order(&["a", "b"], &["b"]), ["b"]);
    }

    #[test]
    fn times_are_written_as_players_do() {
        assert_eq!([0, 9, 90, 244, 3750].map(|s| minutes(s * SECOND)), ["0:00", "0:09", "1:30", "4:04", "1:02:30"]);
        assert_eq!(minutes(-5 * SECOND), "0:00");
    }
}
