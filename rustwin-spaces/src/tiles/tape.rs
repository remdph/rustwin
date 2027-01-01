//! Tiles on a tape: columns side by side that go on beyond the screen, which moves to where the user is. It is the layout
//! that Hyprland calls Scrolling. Nothing here touches the screen.

use super::{height, width};
use crate::model::Id;
use rustwin_core::gfx::RectF;
use rustwin_core::mosaic::Way;
use serde::{Deserialize, Serialize};

/// What a new column takes of the screen. A little less than half, for the next one to be seen.
pub const COLUMN: f32 = 0.49;
const LEAST: f32 = 0.1;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct Column {
    /// Of the width of the screen.
    wide: f32,
    /// From top to bottom, with what each one takes of the height.
    tiles: Vec<(Id, f32)>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Tape {
    columns: Vec<Column>,
    /// What has gone by at the left, of the width of the screen.
    gone: f32,
}

impl Column {
    fn new(id: Id) -> Self {
        Self { wide: COLUMN, tiles: vec![(id, 1.0)] }
    }

    /// The same for all.
    fn level(&mut self) {
        let share = 1.0 / self.tiles.len().max(1) as f32;
        self.tiles.iter_mut().for_each(|t| t.1 = share);
    }
}

impl Tape {
    fn find(&self, id: Id) -> Option<(usize, usize)> {
        self.columns.iter().enumerate().find_map(|(c, column)| Some((c, column.tiles.iter().position(|t| t.0 == id)?)))
    }

    pub fn has(&self, id: Id) -> bool {
        self.find(id).is_some()
    }

    pub fn order(&self) -> Vec<Id> {
        self.columns.iter().flat_map(|c| &c.tiles).map(|t| t.0).collect()
    }

    /// A single column takes the whole screen.
    fn wide(&self, column: usize) -> f32 {
        if self.columns.len() == 1 { 1.0 } else { self.columns[column].wide }
    }

    fn start(&self, column: usize) -> f32 {
        (0..column).map(|c| self.wide(c)).sum()
    }

    /// A new column right after that of `beside`, or at the end. Dropped on a side of it, it goes there.
    pub fn insert(&mut self, new: Id, beside: Option<Id>, way: Option<Way>) {
        let at = beside.and_then(|id| self.find(id));
        match (at, way) {
            (Some((c, t)), Some(way @ (Way::Up | Way::Down))) => {
                let column = &mut self.columns[c];
                column.tiles.insert(if way == Way::Up { t } else { t + 1 }, (new, 1.0));
                column.level();
            }
            (Some((c, _)), Some(Way::Left)) => self.columns.insert(c, Column::new(new)),
            (Some((c, _)), _) => self.columns.insert(c + 1, Column::new(new)),
            (None, _) => self.columns.push(Column::new(new)),
        }
    }

    pub fn remove(&mut self, id: Id) {
        let Some((c, t)) = self.find(id) else { return };
        self.columns[c].tiles.remove(t);
        if self.columns[c].tiles.is_empty() {
            self.columns.remove(c);
        } else {
            self.columns[c].level();
        }
    }

    pub fn replace(&mut self, old: Id, new: Id) {
        self.columns.iter_mut().flat_map(|c| &mut c.tiles).filter(|t| t.0 == old).for_each(|t| t.0 = new);
    }

    /// Takes a window past the one beside it. At the sides its whole column goes, and after the last one comes the first.
    pub fn swap(&mut self, id: Id, way: Way) -> bool {
        let Some((c, t)) = self.find(id) else { return false };
        let (count, tall) = (self.columns.len(), self.columns[c].tiles.len());
        match way {
            Way::Left | Way::Right if count > 1 => {
                let other = if way == Way::Right { (c + 1) % count } else { (c + count - 1) % count };
                self.columns.swap(c, other);
            }
            Way::Up if t > 0 => self.columns[c].tiles.swap(t, t - 1),
            Way::Down if t + 1 < tall => self.columns[c].tiles.swap(t, t + 1),
            _ => return false,
        }
        true
    }

    /// A window alone in its column goes under those of the one before, and one that is not gets a column of its own.
    pub fn stack(&mut self, id: Id) {
        let Some((c, t)) = self.find(id) else { return };
        if self.columns[c].tiles.len() > 1 {
            let wide = self.columns[c].wide;
            self.columns[c].tiles.remove(t);
            self.columns[c].level();
            self.columns.insert(c + 1, Column { wide, tiles: vec![(id, 1.0)] });
        } else if self.columns.len() > 1 {
            let to = if c > 0 { c - 1 } else { 1 };
            self.columns[to].tiles.push((id, 1.0));
            self.columns[to].level();
            self.columns.remove(c);
        }
    }

    /// Makes a column wider or narrower, and a window taller or shorter in it.
    pub fn resize(&mut self, id: Id, (dx, dy): (f32, f32), area: &RectF) {
        let Some((c, t)) = self.find(id) else { return };
        let column = &mut self.columns[c];
        column.wide = (column.wide + dx / width(area).max(1.0)).clamp(LEAST, 1.0);
        // With the one below, or with the one above if it is the last.
        let other = if t + 1 < column.tiles.len() { t + 1 } else if t > 0 { t - 1 } else { return };
        let by = dy / height(area).max(1.0);
        let both = column.tiles[t].1 + column.tiles[other].1;
        let own = (column.tiles[t].1 + by).clamp(LEAST, (both - LEAST).max(LEAST));
        (column.tiles[t].1, column.tiles[other].1) = (own, both - own);
    }

    pub fn set_width(&mut self, id: Id, wide: f32) {
        if let Some((c, _)) = self.find(id) {
            self.columns[c].wide = wide.clamp(LEAST, 1.0);
        }
    }

    /// Moves the tape just enough for the column of a window to be seen whole.
    pub fn look_at(&mut self, id: Id) {
        if let Some((c, _)) = self.find(id) {
            let (start, wide) = (self.start(c), self.wide(c));
            self.gone = self.gone.clamp((start + wide - 1.0).min(start), start);
        }
    }

    /// What has gone by, as it makes sense: when all of them fit they are in the middle, and nothing is left at the sides.
    fn passed(&self) -> f32 {
        let all: f32 = self.start(self.columns.len());
        if all <= 1.0 { (all - 1.0) / 2.0 } else { self.gone.clamp(0.0, all - 1.0) }
    }

    /// Where each one is. Some are out of the screen.
    pub fn places(&mut self, area: RectF) -> Vec<(Id, RectF)> {
        self.gone = self.passed();
        let (w, h) = (width(&area), height(&area));
        let mut out = Vec::new();
        let mut x = area.left - self.gone * w;
        for (c, column) in self.columns.iter().enumerate() {
            let right = x + self.wide(c) * w;
            let mut y = area.top;
            for (id, share) in &column.tiles {
                out.push((*id, RectF { left: x, top: y, right, bottom: y + share * h }));
                y += share * h;
            }
            x = right;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustwin_core::gfx::rect;

    fn area() -> RectF {
        rect(0.0, 0.0, 1000.0, 800.0)
    }

    fn open(count: Id) -> Tape {
        let mut t = Tape::default();
        (1..=count).for_each(|id| {
            t.insert(id, Some(id - 1), None);
            t.look_at(id);
        });
        t
    }

    fn across(t: &mut Tape) -> Vec<(Id, i32, i32)> {
        t.places(area()).into_iter().map(|(id, r)| (id, r.left.round() as i32, r.right.round() as i32)).collect()
    }

    #[test]
    fn the_screen_follows_the_last_one() {
        assert_eq!(across(&mut open(1)), [(1, 0, 1000)]);
        // Both fit, and what is left goes to the sides.
        assert_eq!(across(&mut open(2)), [(1, 10, 500), (2, 500, 990)]);
        assert_eq!(across(&mut open(3)), [(1, -470, 20), (2, 20, 510), (3, 510, 1000)]);
    }

    #[test]
    fn it_only_moves_when_it_has_to() {
        let mut t = open(4);
        let before = across(&mut t);
        t.look_at(3);
        assert_eq!(across(&mut t), before);
        t.look_at(1);
        assert_eq!(across(&mut t)[0], (1, 0, 490));
        // The one that goes leaves no hole at the end.
        t.look_at(4);
        t.remove(4);
        assert_eq!(across(&mut t)[2], (3, 510, 1000));
    }

    #[test]
    fn a_new_one_opens_beside_the_one_in_use() {
        let mut t = open(3);
        t.insert(9, Some(1), None);
        assert_eq!(t.order(), [1, 9, 2, 3]);
        t.insert(8, Some(1), Some(Way::Left));
        t.insert(7, Some(2), Some(Way::Up));
        assert_eq!(t.order(), [8, 1, 9, 7, 2, 3]);
        assert_eq!(t.places(area()).iter().find(|p| p.0 == 2).unwrap().1.top, 400.0);
    }

    #[test]
    fn columns_change_places_and_go_round() {
        let mut t = open(3);
        assert!(t.swap(1, Way::Right));
        assert_eq!(t.order(), [2, 1, 3]);
        assert!(t.swap(2, Way::Left));
        assert_eq!(t.order(), [3, 1, 2]);
        assert!(!t.swap(1, Way::Up));
    }

    #[test]
    fn a_window_joins_a_column_and_leaves_it() {
        let mut t = open(3);
        t.stack(2);
        assert_eq!((t.columns.len(), t.order()), (2, vec![1, 2, 3]));
        assert!(t.swap(2, Way::Up));
        assert_eq!(t.order(), [2, 1, 3]);
        t.stack(2);
        assert_eq!((t.columns.len(), t.order()), (3, vec![1, 2, 3]));
        // The first one has nobody before it.
        t.stack(1);
        assert_eq!((t.columns.len(), t.order()), (2, vec![2, 1, 3]));
    }

    #[test]
    fn their_size_changes() {
        let mut t = open(3);
        t.resize(1, (100.0, 50.0), &area());
        t.look_at(1);
        assert_eq!(across(&mut t)[0], (1, 0, 590));
        t.stack(2);
        t.resize(1, (0.0, 80.0), &area());
        let places = t.places(area());
        assert!((places[0].1.bottom - 480.0).abs() < 0.1 && (places[1].1.bottom - 800.0).abs() < 0.1);
        t.resize(2, (0.0, 9000.0), &area());
        assert!((t.places(area())[0].1.bottom - 80.0).abs() < 0.1);
        t.set_width(3, 7.0);
        assert_eq!(t.columns[1].wide, 1.0);
    }
}
