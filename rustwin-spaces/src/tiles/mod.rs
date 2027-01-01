//! Tiling mode: which windows are in tiles, which ones are free, and which ones go together in a group. Each desktop has its
//! own on each monitor. Nothing here touches the screen.

pub mod tape;
pub mod tree;

use crate::model::Id;
use rustwin_core::gfx::RectF;
use rustwin_core::mosaic::Way;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tape::Tape;
use tree::{Edges, Tree, way_at};

/// A size for some windows: the smallest that they accept, or what they need to be comfortable.
pub type Mins = HashMap<Id, (f32, f32)>;

pub fn width(r: &RectF) -> f32 {
    r.right - r.left
}

pub fn height(r: &RectF) -> f32 {
    r.bottom - r.top
}

fn holds(r: &RectF, x: f32, y: f32) -> bool {
    (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y)
}

/// How the windows of a desktop are put.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum Kind {
    #[default]
    Tiles,
    Scroll,
    /// As always: each one where the user leaves it.
    Float,
}

impl Kind {
    pub fn read(text: &str) -> Self {
        match text {
            "scroll" => Self::Scroll,
            "float" => Self::Float,
            _ => Self::Tiles,
        }
    }

    /// The one after, or the one before.
    pub fn next(self, back: bool) -> Self {
        match (self, back) {
            (Self::Tiles, false) | (Self::Scroll, true) => Self::Float,
            (Self::Float, false) | (Self::Tiles, true) => Self::Scroll,
            _ => Self::Tiles,
        }
    }
}

/// Windows that share a tile, of which only one is seen. In the layouts it is one more, with a number that is not that of
/// any window.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct Group {
    key: Id,
    windows: Vec<Id>,
    shown: usize,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct Free {
    id: Id,
    /// It is free whatever its desktop is like: it is that kind of window, or the user took it out.
    own: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Desk {
    space: u32,
    monitor: usize,
    kind: Kind,
    /// The user has chosen how it is.
    chosen: bool,
    tree: Tree,
    tape: Tape,
    free: Vec<Free>,
    /// The one that is as large as the screen, or as what is left by the bar.
    full: Option<(Id, bool)>,
    /// From the last one used to the first. Groups are in it with their own number.
    recent: Vec<Id>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Board {
    desks: Vec<Desk>,
    groups: Vec<Group>,
    /// Those that go with the user to every desktop.
    pops: Vec<Id>,
    /// What the user asked to remember of each program in each desktop.
    widths: Vec<(String, u32, f32)>,
    /// What each window needs to be comfortable, which only says where new ones go.
    #[serde(skip)]
    needs: Mins,
}

/// How a window gets its tile.
#[derive(Clone, Copy, PartialEq)]
enum Comes {
    /// It was there before this mode: all of those share the screen alike.
    Before,
    /// It has just opened. It goes in the group in use, if there is one.
    Opens,
    /// It comes from elsewhere.
    Sent,
}

/// A window as it is now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    pub id: Id,
    pub space: u32,
    pub monitor: usize,
    pub minimized: bool,
    /// It never goes in a tile unless the user says so.
    pub free: bool,
}

/// The part of a monitor for windows, in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    /// Without the bar, the dock and the margins.
    pub area: RectF,
    pub whole: RectF,
    /// There is another monitor beyond that side, where what hangs out would be seen.
    pub left: bool,
    pub right: bool,
}

/// How tiles are, in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub gap: f32,
    /// Of the names of those in a group.
    pub tabs: f32,
    pub square: bool,
    /// No tile is smaller than this while there is room for all of them.
    pub least: (f32, f32),
}

/// Where a window goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub id: Id,
    pub r: RectF,
    /// Its tile, which is another thing when it is as large as the screen.
    pub tile: RectF,
    /// There is room for it on the screen now.
    pub seen: bool,
}

/// The names of the windows of a group, over it.
#[derive(Clone, Debug, PartialEq)]
pub struct Tabs {
    pub key: Id,
    pub r: RectF,
    pub windows: Vec<Id>,
    pub shown: usize,
}

/// Where a window is before this mode comes: its desktop, by its place, and its monitor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stands {
    pub id: Id,
    pub desktop: usize,
    pub monitor: usize,
}

/// Which windows have to go to another desktop, and to which one, so that there are never more than `most` together.
///
/// `all`: from the last one used to the first. The last ones stay with the user, and the rest go to the desktops after
/// theirs, first to those there are and then to new ones, up to `limit`. With no room anywhere, they stay.
pub fn spread(all: &[Stands], most: usize, limit: usize) -> Vec<(Id, usize)> {
    let mut count: HashMap<(usize, usize), usize> = HashMap::new();
    let mut room = |desktop: usize, monitor: usize| {
        let here = count.entry((desktop, monitor)).or_default();
        *here += 1;
        *here <= most
    };
    let rest: Vec<&Stands> = all.iter().filter(|w| !room(w.desktop, w.monitor)).collect();
    let mut place = |w: &Stands| (w.desktop + 1..limit).chain(0..w.desktop).find(|d| room(*d, w.monitor));
    rest.into_iter().map(|w| (w.id, place(w))).filter_map(|(id, to)| Some((id, to?))).collect()
}

/// The one beside another. `recent`: who goes first when there are several.
pub fn beside(from: &RectF, list: &[(Id, RectF)], way: Way, recent: &[Id]) -> Option<Id> {
    let rank = |(id, r): &(Id, RectF)| {
        let away = match way {
            Way::Left => from.left - r.right,
            Way::Right => r.left - from.right,
            Way::Up => from.top - r.bottom,
            Way::Down => r.top - from.bottom,
        };
        let shared = match way {
            Way::Left | Way::Right => from.bottom.min(r.bottom) - from.top.max(r.top),
            Way::Up | Way::Down => from.right.min(r.right) - from.left.max(r.left),
        };
        let used = recent.iter().position(|o| o == id).unwrap_or(usize::MAX);
        // Those that begin where this one ends are all as near.
        (away > -12.0 && shared > 4.0).then_some(((away.max(0.0) / 48.0) as i32, used, -shared as i32, *id))
    };
    list.iter().filter_map(rank).min().map(|r| r.3)
}

/// The nearest one in a way, when they can be anywhere.
pub fn nearest(from: &RectF, list: &[(Id, RectF)], way: Way) -> Option<Id> {
    let middle = |r: &RectF| ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    let (x, y) = middle(from);
    let rank = |(id, r): &(Id, RectF)| {
        let (dx, dy) = (middle(r).0 - x, middle(r).1 - y);
        let (along, across) = match way {
            Way::Left => (-dx, dy),
            Way::Right => (dx, dy),
            Way::Up => (-dy, dx),
            Way::Down => (dy, dx),
        };
        (along > 1.0).then_some(((along + 2.0 * across.abs()) as i32, *id))
    };
    list.iter().filter_map(rank).min().map(|r| r.1)
}

impl Desk {
    fn has_tile(&self, slot: Id) -> bool {
        self.tree.has(slot) || self.tape.has(slot)
    }

    fn has(&self, slot: Id) -> bool {
        self.has_tile(slot) || self.free.iter().any(|f| f.id == slot)
    }

    /// Those in tiles, from the first to the last.
    fn tiles(&self) -> Vec<Id> {
        let mut all = self.tree.order();
        all.extend(self.tape.order());
        all
    }

    fn touch(&mut self, slot: Id) {
        self.recent.retain(|id| *id != slot);
        self.recent.insert(0, slot);
    }

    fn last_tile(&self) -> Option<Id> {
        self.recent.iter().copied().find(|id| self.has_tile(*id))
    }

    fn remove(&mut self, slot: Id) {
        self.tree.remove(slot);
        self.tape.remove(slot);
        self.free.retain(|f| f.id != slot);
        self.recent.retain(|id| *id != slot);
        self.full.take_if(|(id, _)| *id == slot);
    }

    fn insert(&mut self, slot: Id, near: Option<Id>, way: Option<Way>, area: RectF, needs: &Mins) {
        match self.kind {
            Kind::Tiles => self.tree.insert(slot, near, way, area, needs),
            Kind::Scroll => self.tape.insert(slot, near, way),
            Kind::Float => self.free.push(Free { id: slot, own: false }),
        }
        self.touch(slot);
        self.tape.look_at(slot);
    }

    fn replace(&mut self, old: Id, new: Id) {
        self.tree.replace(old, new);
        self.tape.replace(old, new);
        self.recent.iter_mut().filter(|id| **id == old).for_each(|id| *id = new);
        if let Some((id, _)) = self.full.as_mut().filter(|(id, _)| *id == old) {
            *id = new;
        }
    }
}

impl Board {
    #[cfg(test)]
    fn read(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }

    #[cfg(any(test, debug_assertions))]
    pub fn write(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// The group of a window, or the window itself.
    fn slot(&self, id: Id) -> Id {
        self.groups.iter().find(|g| g.windows.contains(&id)).map_or(id, |g| g.key)
    }

    /// The window that is seen in a tile.
    fn shown(&self, slot: Id) -> Id {
        self.groups.iter().find(|g| g.key == slot).map_or(slot, |g| g.windows[g.shown])
    }

    fn members(&self, slot: Id) -> Vec<Id> {
        self.groups.iter().find(|g| g.key == slot).map_or_else(|| vec![slot], |g| g.windows.clone())
    }

    fn group_mut(&mut self, key: Id) -> Option<&mut Group> {
        self.groups.iter_mut().find(|g| g.key == key)
    }

    fn at(&self, id: Id) -> Option<usize> {
        let slot = self.slot(id);
        self.desks.iter().position(|d| d.has(slot))
    }

    fn desk(&self, space: u32, monitor: usize) -> Option<&Desk> {
        self.desks.iter().find(|d| (d.space, d.monitor) == (space, monitor))
    }

    fn desk_mut(&mut self, space: u32, monitor: usize, usual: Kind) -> &mut Desk {
        let found = self.desks.iter().position(|d| (d.space, d.monitor) == (space, monitor));
        let at = found.unwrap_or_else(|| {
            self.desks.push(Desk { space, monitor, kind: usual, ..Default::default() });
            self.desks.len() - 1
        });
        &mut self.desks[at]
    }

    pub fn know_needs(&mut self, needs: Mins) {
        self.needs = needs;
    }

    pub fn knows(&self, id: Id) -> bool {
        self.at(id).is_some()
    }

    /// The desktop and the monitor of a window.
    pub fn place(&self, id: Id) -> Option<(u32, usize)> {
        self.at(id).map(|d| (self.desks[d].space, self.desks[d].monitor))
    }

    pub fn is_tile(&self, id: Id) -> bool {
        self.at(id).is_some_and(|d| self.desks[d].has_tile(self.slot(id)))
    }

    pub fn is_pop(&self, id: Id) -> bool {
        self.pops.contains(&id)
    }

    pub fn pops(&self) -> &[Id] {
        &self.pops
    }

    pub fn kind(&self, space: u32, monitor: usize, usual: Kind) -> Kind {
        self.desk(space, monitor).map_or(usual, |d| d.kind)
    }

    /// Whether a window is as large as the screen, or as what the bar leaves (`Some(true)`).
    pub fn full(&self, id: Id) -> Option<bool> {
        let desk = &self.desks[self.at(id)?];
        desk.full.filter(|(slot, _)| *slot == self.slot(id)).map(|(_, wide)| wide)
    }

    /// Everybody there, from the first tile to the last, and then those that are free.
    pub fn windows(&self, space: u32, monitor: usize) -> Vec<Id> {
        let Some(desk) = self.desk(space, monitor) else { return Vec::new() };
        desk.tiles().into_iter().flat_map(|slot| self.members(slot)).chain(desk.free.iter().map(|f| f.id)).collect()
    }

    /// The last one used there.
    pub fn last(&self, space: u32, monitor: usize) -> Option<Id> {
        self.desk(space, monitor)?.recent.first().map(|slot| self.shown(*slot))
    }

    /// Who goes first among those at a side.
    pub fn recent(&self, space: u32, monitor: usize) -> Vec<Id> {
        self.desk(space, monitor).map_or_else(Vec::new, |d| d.recent.iter().map(|slot| self.shown(*slot)).collect())
    }

    // Windows come and go.

    fn forget(&mut self, id: Id) {
        self.pops.retain(|p| *p != id);
        let slot = self.slot(id);
        if let Some(group) = self.group_mut(slot) {
            group.windows.retain(|w| *w != id);
            group.shown = group.shown.min(group.windows.len().saturating_sub(1));
            if !group.windows.is_empty() {
                return;
            }
            self.groups.retain(|g| g.key != slot);
        }
        self.desks.iter_mut().for_each(|d| d.remove(slot));
    }

    fn add(&mut self, id: Id, (space, monitor): (u32, usize), own: bool, comes: Comes, usual: Kind, area: RectF) {
        let desk = self.desk_mut(space, monitor, usual);
        if own {
            desk.free.push(Free { id, own: true });
            return desk.touch(id);
        }
        let near = desk.last_tile().filter(|slot| *slot < 0 && comes == Comes::Opens && desk.recent.first() == Some(slot));
        match near.and_then(|key| self.groups.iter_mut().find(|g| g.key == key)) {
            Some(group) => {
                group.windows.insert(group.shown + 1, id);
                group.shown += 1;
            }
            None => {
                let needs = std::mem::take(&mut self.needs);
                let desk = self.desk_mut(space, monitor, usual);
                let near = desk.last_tile().filter(|_| comes != Comes::Before || desk.kind != Kind::Tiles);
                desk.insert(id, near, None, area, &needs);
                self.needs = needs;
            }
        }
    }

    /// Takes the windows there are, topmost first. New ones go beside the one in use, in the monitor `here`; if nobody was
    /// known, each one stays in its own. `areas` is the room of each monitor.
    pub fn sync(&mut self, now: &[Seen], here: usize, areas: &[RectF], usual: Kind) {
        let first = self.desks.iter().all(|d| d.recent.is_empty());
        let area = |m: usize| areas.get(m).copied().unwrap_or_default();
        let known: Vec<Id> = self.desks.iter().flat_map(|d| d.tiles().into_iter().chain(d.free.iter().map(|f| f.id))).flat_map(|slot| self.members(slot)).collect();
        for id in known {
            if !now.iter().any(|s| s.id == id && !s.minimized) {
                self.forget(id);
            }
        }
        // Those of a monitor that is not there go to the first one.
        let lost: Vec<(Id, u32, bool)> = {
            let gone = self.desks.iter().filter(|d| d.monitor >= areas.len().max(1));
            gone.flat_map(|d| self.windows(d.space, d.monitor).into_iter().map(|id| (id, d.space, d.free.iter().any(|f| f.id == id && f.own)))).collect()
        };
        for (id, space, own) in lost {
            let pop = self.is_pop(id);
            self.forget(id);
            self.add(id, (space, 0), own, Comes::Sent, usual, area(0));
            self.pops.extend(pop.then_some(id));
        }
        for s in now.iter().filter(|s| !s.minimized) {
            match self.place(s.id) {
                Some((space, _)) if space == s.space => {}
                Some((_, monitor)) => self.send(s.id, s.space, monitor, areas, usual),
                None => self.add(s.id, (s.space, if first { s.monitor } else { here }), s.free, if first { Comes::Before } else { Comes::Opens }, usual, area(here)),
            }
        }
        self.desks.retain(|d| d.chosen || !d.recent.is_empty());
    }

    /// A window is in use. Returns whether others have to move because of it.
    pub fn touch(&mut self, id: Id) -> bool {
        let (slot, Some(at)) = (self.slot(id), self.at(id)) else { return false };
        let mut changed = false;
        if let Some(group) = self.group_mut(slot) {
            let shown = group.windows.iter().position(|w| *w == id).unwrap_or(0);
            changed |= std::mem::replace(&mut group.shown, shown) != shown;
        }
        let desk = &mut self.desks[at];
        desk.touch(slot);
        if desk.has_tile(slot) {
            let before = desk.tape.clone();
            desk.tape.look_at(slot);
            changed |= before != desk.tape;
            // Whoever comes while one is over the others takes its place there.
            if let Some((full, _)) = desk.full.as_mut().filter(|(full, _)| *full != slot) {
                *full = slot;
                changed = true;
            }
        }
        changed
    }

    /// Takes a window to another desktop or monitor, and leaves it as it was.
    pub fn send(&mut self, id: Id, space: u32, monitor: usize, areas: &[RectF], usual: Kind) {
        let slot = self.slot(id);
        let own = self.at(id).is_some_and(|d| self.desks[d].free.iter().any(|f| f.id == slot && f.own));
        let pop = self.is_pop(id);
        self.forget(id);
        self.add(id, (space, monitor), own, Comes::Sent, usual, areas.get(monitor).copied().unwrap_or_default());
        self.pops.extend(pop.then_some(id));
    }

    /// Everything in a monitor goes to another, and the other way round.
    pub fn trade(&mut self, space: u32, a: usize, b: usize) {
        for desk in self.desks.iter_mut().filter(|d| d.space == space) {
            desk.monitor = if desk.monitor == a { b } else if desk.monitor == b { a } else { desk.monitor };
        }
    }

    // What the user asks for.

    /// Another way to put the windows of a desktop.
    pub fn set_kind(&mut self, space: u32, monitor: usize, kind: Kind, usual: Kind, area: RectF) {
        let desk = self.desk_mut(space, monitor, usual);
        desk.chosen = true;
        if desk.kind == kind {
            return;
        }
        let used = desk.recent.clone();
        let mut slots = desk.tiles();
        slots.extend(desk.free.iter().filter(|f| !f.own).map(|f| f.id));
        desk.free.retain(|f| f.own);
        (desk.tree, desk.tape, desk.full, desk.kind) = (Tree::default(), Tape::default(), None, kind);
        if kind == Kind::Float {
            // There is no tile to share.
            slots = slots.into_iter().flat_map(|slot| self.members(slot)).collect();
            self.groups.retain(|g| !used.contains(&g.key));
        }
        let needs = std::mem::take(&mut self.needs);
        let desk = self.desk_mut(space, monitor, usual);
        let mut before = None;
        for slot in slots {
            desk.insert(slot, before.filter(|_| kind != Kind::Tiles), None, area, &needs);
            before = Some(slot);
        }
        desk.recent.sort_by_key(|slot| used.iter().position(|u| u == slot).unwrap_or(usize::MAX));
        if let Some(slot) = desk.last_tile() {
            desk.tape.look_at(slot);
        }
    }

    /// Takes a window out of the tiles, or puts it in one: beside that of `near`, and on a side of it. Returns whether it is
    /// free now.
    pub fn float(&mut self, id: Id, near: Option<(Id, Way)>, area: RectF) -> Option<bool> {
        let at = self.at(id)?;
        if self.is_tile(id) {
            let place = (self.desks[at].space, self.desks[at].monitor);
            self.forget(id);
            self.add(id, place, true, Comes::Sent, Kind::Tiles, area);
            return Some(true);
        }
        let near = near.map(|(other, way)| (self.slot(other), way));
        self.pops.retain(|p| *p != id);
        let desk = &mut self.desks[at];
        if desk.kind == Kind::Float {
            // All of them are free there.
            return None;
        }
        desk.remove(id);
        let beside = near.map(|n| n.0).or(desk.last_tile());
        desk.insert(id, beside, near.map(|n| n.1), area, &self.needs);
        Some(false)
    }

    /// Takes a tile beside another one, where the user has dropped it.
    pub fn drop_at(&mut self, id: Id, near: Id, way: Way, area: RectF) {
        let (slot, other) = (self.slot(id), self.slot(near));
        let (Some(from), Some(to)) = (self.at(id), self.at(near)) else { return };
        if slot == other || !self.desks[to].has_tile(other) {
            return;
        }
        self.desks[from].remove(slot);
        self.desks[to].insert(slot, Some(other), Some(way), area, &self.needs);
    }

    /// Small, over the others and in every desktop. Returns whether it is so now.
    pub fn pop(&mut self, id: Id, area: RectF) -> Option<bool> {
        if self.is_pop(id) {
            self.pops.retain(|p| *p != id);
            self.float(id, None, area);
            return Some(false);
        }
        if self.is_tile(id) {
            self.float(id, None, area)?;
        } else {
            let at = self.at(id)?;
            self.desks[at].free.iter_mut().filter(|f| f.id == id).for_each(|f| f.own = true);
        }
        self.pops.push(id);
        Some(true)
    }

    pub fn set_pop(&mut self, id: Id) {
        if self.knows(id) && !self.is_pop(id) {
            self.pops.push(id);
        }
    }

    pub fn fill(&mut self, id: Id, wide: bool) {
        let slot = self.slot(id);
        let Some(at) = self.at(id) else { return };
        let desk = &mut self.desks[at];
        desk.full = if desk.full == Some((slot, wide)) { None } else { Some((slot, wide)) };
    }

    /// Turns the pair of a window. On a tape, it goes with the column before or leaves the one it shares.
    pub fn turn(&mut self, id: Id) {
        let slot = self.slot(id);
        if let Some(at) = self.at(id) {
            let desk = &mut self.desks[at];
            desk.tree.turn(slot);
            desk.tape.stack(slot);
            desk.tape.look_at(slot);
        }
    }

    pub fn swap(&mut self, id: Id, other: Option<Id>, way: Way) -> bool {
        let (slot, other) = (self.slot(id), other.map(|o| self.slot(o)));
        let Some(at) = self.at(id) else { return false };
        let desk = &mut self.desks[at];
        if desk.kind == Kind::Scroll {
            let done = desk.tape.swap(slot, way);
            desk.tape.look_at(slot);
            return done;
        }
        let Some(other) = other.filter(|o| desk.tree.has(*o) && desk.tree.has(slot)) else { return false };
        desk.tree.swap(slot, other);
        true
    }

    /// Moves the lines around a tile. See [`Tree::resize`].
    pub fn resize(&mut self, id: Id, by: (f32, f32), edges: Option<Edges>, room: &Room, look: &Look, mins: &Mins) {
        let slot = self.slot(id);
        let Some(at) = self.at(id) else { return };
        let mins = self.mins_of_slots(mins, look);
        let area = grown(&self.tiled_area(at, room, look), look.gap / 2.0);
        let desk = &mut self.desks[at];
        desk.tree.resize(slot, by, edges, area, &mins);
        // The left side of a column is where the one before ends.
        let (left, top) = edges.map_or((false, false), |e| (e.left, e.top));
        desk.tape.resize(slot, (if left { -by.0 } else { by.0 }, if top { -by.1 } else { by.1 }), &area);
        desk.tape.look_at(slot);
    }

    pub fn save_width(&mut self, program: &str, space: u32, wide: f32) {
        self.widths.retain(|(p, s, _)| (p.as_str(), *s) != (program, space));
        self.widths.push((program.into(), space, wide));
    }

    pub fn saved_width(&self, program: &str, space: u32) -> Option<f32> {
        self.widths.iter().find(|(p, s, _)| (p.as_str(), *s) == (program, space)).map(|w| w.2)
    }

    /// Makes a tile as wide as asked, as far as the others allow.
    pub fn set_width(&mut self, id: Id, wide: f32, room: &Room, look: &Look, mins: &Mins) {
        let (slot, Some(at)) = (self.slot(id), self.at(id)) else { return };
        let area = grown(&self.tiled_area(at, room, look), look.gap / 2.0);
        if self.desks[at].tape.has(slot) {
            self.desks[at].tape.set_width(slot, (wide + look.gap) / width(&area).max(1.0));
            return self.desks[at].tape.look_at(slot);
        }
        let places = self.desks[at].tree.places(area, &self.mins_of_slots(mins, look));
        let Some((_, r)) = places.into_iter().find(|(id, _)| *id == slot) else { return };
        let more = wide + look.gap - width(&r);
        let at_end = (r.right - area.right).abs() < 1.5;
        self.resize(id, (if at_end { -more } else { more }, 0.0), Some(Edges { left: at_end, top: false }), room, look, mins);
    }

    // Groups.

    /// Makes a group of a tile, or leaves each of its windows on its own.
    pub fn group(&mut self, id: Id, area: RectF) {
        let (slot, Some(at)) = (self.slot(id), self.at(id)) else { return };
        if !self.desks[at].has_tile(slot) {
            return;
        }
        if slot > 0 {
            let key = self.groups.iter().map(|g| g.key).min().unwrap_or(0) - 1;
            self.groups.push(Group { key, windows: vec![id], shown: 0 });
            return self.desks[at].replace(slot, key);
        }
        let all = self.members(slot);
        self.groups.retain(|g| g.key != slot);
        self.desks[at].replace(slot, all[0]);
        for pair in all.windows(2) {
            self.desks[at].insert(pair[1], Some(pair[0]), None, area, &self.needs);
        }
        self.touch(id);
    }

    /// Takes a window out of its group, to a tile of its own.
    pub fn leave(&mut self, id: Id, area: RectF) {
        let (slot, Some(at)) = (self.slot(id), self.at(id)) else { return };
        if slot > 0 {
            return;
        }
        if self.members(slot).len() == 1 {
            return self.group(id, area);
        }
        self.forget(id);
        self.desks[at].insert(id, Some(slot), None, area, &self.needs);
    }

    /// Takes a window to the tile of another one, with which it makes a group.
    pub fn join(&mut self, id: Id, other: Id, area: RectF) {
        if self.slot(id) == self.slot(other) || !self.is_tile(other) {
            return;
        }
        if self.slot(other) > 0 {
            self.group(other, area);
        }
        self.forget(id);
        let key = self.slot(other);
        if let Some(group) = self.group_mut(key) {
            group.windows.insert(group.shown + 1, id);
            group.shown += 1;
        }
        self.touch(id);
    }

    /// Another window of the group: the next one, the one before, or the one with a number.
    pub fn in_group(&self, id: Id, step: i32, number: Option<usize>) -> Option<Id> {
        let group = self.groups.iter().find(|g| g.windows.contains(&id))?;
        match number {
            Some(n) => group.windows.get(n).copied(),
            None => Some(group.windows[(group.shown as i32 + step).rem_euclid(group.windows.len() as i32) as usize]),
        }
    }

    #[cfg(test)]
    fn is_grouped(&self, id: Id) -> bool {
        self.slot(id) < 0
    }

    // Where they go.

    /// Those of a group are as large as the largest of them needs.
    fn mins_of_slots(&self, mins: &Mins, look: &Look) -> Mins {
        let mut all: Mins = self.desks.iter().flat_map(|d| d.tiles()).map(|slot| (slot, (look.least.0 + look.gap, look.least.1 + look.gap))).collect();
        all.extend(mins.iter().map(|(id, (w, h))| (*id, (w.max(look.least.0) + look.gap, h.max(look.least.1) + look.gap))));
        for group in &self.groups {
            let of = group.windows.iter().filter_map(|w| mins.get(w));
            let (w, h) = of.fold((0.0f32, 0.0f32), |a, b| (a.0.max(b.0), a.1.max(b.1)));
            if w + h > 0.0 {
                all.insert(group.key, (w.max(look.least.0) + look.gap, h.max(look.least.1) + look.gap + look.tabs));
            }
        }
        all
    }

    fn tiled_area(&self, at: usize, room: &Room, look: &Look) -> RectF {
        let (area, alone) = (room.area, self.desks[at].tiles().len() == 1);
        if !look.square || !alone {
            return area;
        }
        let spare = (width(&area) - height(&area)).max(0.0) / 2.0;
        RectF { left: area.left + spare, right: area.right - spare, ..area }
    }

    /// Where the tiles of a desktop go, and the names of the groups.
    pub fn arrange(&mut self, space: u32, monitor: usize, room: &Room, look: &Look, mins: &Mins) -> (Vec<Spot>, Vec<Tabs>) {
        let Some(at) = self.desks.iter().position(|d| (d.space, d.monitor) == (space, monitor)) else { return Default::default() };
        let mins = self.mins_of_slots(mins, look);
        let half = look.gap / 2.0;
        // Half of the space goes with each one, and at the sides there is only the margin.
        let area = grown(&self.tiled_area(at, room, look), half);
        let desk = &mut self.desks[at];
        let mut places = desk.tree.places(area, &mins);
        places.extend(desk.tape.places(area));
        let full = desk.full;
        let (mut spots, mut tabs) = (Vec::new(), Vec::new());
        for (slot, r) in places {
            let tile = grown(&r, -half);
            let mut r = tile;
            let fills = full.filter(|(id, _)| *id == slot);
            if let Some((_, wide)) = fills {
                r = if wide { room.area } else { room.whole };
            }
            let shown = (r.right.min(room.whole.right) - r.left.max(room.whole.left)) / width(&r).max(1.0);
            let hangs = r.left < room.whole.left - 1.0 && room.left || r.right > room.whole.right + 1.0 && room.right;
            let seen = shown > if hangs { 0.99 } else { 0.02 };
            if let Some(group) = self.groups.iter().find(|g| g.key == slot)
                && fills.is_none_or(|(_, wide)| wide)
            {
                if seen {
                    tabs.push(Tabs { key: slot, r: RectF { bottom: r.top + look.tabs, ..r }, windows: group.windows.clone(), shown: group.shown });
                }
                r.top = (r.top + look.tabs).min(r.bottom);
            }
            let r = r.rounded();
            spots.extend(self.members(slot).into_iter().map(|id| Spot { id, r, tile, seen }));
        }
        (spots, tabs)
    }

    /// The tile at a point, and on which side of it.
    pub fn tile_at(spots: &[Spot], x: f32, y: f32, but: Id) -> Option<(Id, Way, RectF)> {
        let spot = spots.iter().find(|s| s.seen && s.id != but && holds(&s.r, x, y))?;
        Some((spot.id, way_at(&spot.r, x, y), spot.r))
    }
}

/// The space between a tile and those after it, by which the mouse takes the line between them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seam {
    /// The one at the left of it, or over it.
    pub id: Id,
    pub r: RectF,
    /// It goes from top to bottom, with one at each side.
    pub upright: bool,
}

/// All the spaces between tiles.
pub fn seams(spots: &[Spot]) -> Vec<Seam> {
    let mut all: Vec<Seam> = Vec::new();
    for a in spots.iter().filter(|s| s.seen && s.r == s.tile.rounded()) {
        for b in spots.iter().filter(|b| b.seen && b.id != a.id) {
            let (across, down) = (b.tile.left - a.tile.right, b.tile.top - a.tile.bottom);
            let (top, bottom) = (a.tile.top.max(b.tile.top), a.tile.bottom.min(b.tile.bottom));
            let (left, right) = (a.tile.left.max(b.tile.left), a.tile.right.min(b.tile.right));
            if (1.0..WIDEST).contains(&across) && bottom > top {
                all.push(Seam { id: a.id, r: RectF { left: a.tile.right, top, right: b.tile.left, bottom }, upright: true });
            } else if (1.0..WIDEST).contains(&down) && right > left {
                all.push(Seam { id: a.id, r: RectF { left, top: a.tile.bottom, right, bottom: b.tile.top }, upright: false });
            }
        }
    }
    all
}

/// Two tiles that are farther than this from each other are not neighbours.
const WIDEST: f32 = 120.0;

trait Rounded {
    fn rounded(&self) -> Self;
}

impl Rounded for RectF {
    fn rounded(&self) -> Self {
        Self { left: self.left.round(), top: self.top.round(), right: self.right.round(), bottom: self.bottom.round() }
    }
}

/// The half of a place that a window dropped on a side of it takes.
pub fn half(r: &RectF, way: Way, gap: f32) -> RectF {
    let (x, y) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    match way {
        Way::Left => RectF { right: x - gap / 2.0, ..*r },
        Way::Right => RectF { left: x + gap / 2.0, ..*r },
        Way::Up => RectF { bottom: y - gap / 2.0, ..*r },
        Way::Down => RectF { top: y + gap / 2.0, ..*r },
    }
}

fn grown(r: &RectF, by: f32) -> RectF {
    RectF { left: r.left - by, top: r.top - by, right: r.right + by, bottom: r.bottom + by }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustwin_core::gfx::rect;

    const LOOK: Look = Look { gap: 10.0, tabs: 30.0, square: false, least: (140.0, 90.0) };

    fn room() -> Room {
        Room { area: rect(10.0, 40.0, 1580.0, 850.0), whole: rect(0.0, 0.0, 1600.0, 900.0), left: false, right: false }
    }

    fn seen(id: Id, space: u32) -> Seen {
        Seen { id, space, monitor: 0, minimized: false, free: false }
    }

    fn sync(b: &mut Board, ids: &[Id]) {
        let all: Vec<Seen> = ids.iter().map(|id| seen(*id, 1)).collect();
        b.sync(&all, 0, &[room().area], Kind::Tiles);
    }

    /// One after another, each one in use when the next one opens.
    fn open(count: Id) -> Board {
        let mut b = Board::default();
        for n in 1..=count {
            sync(&mut b, &(1..=n).collect::<Vec<_>>());
            b.touch(n);
        }
        b
    }

    fn at(b: &mut Board, id: Id) -> [i32; 4] {
        let (spots, _) = b.arrange(1, 0, &room(), &LOOK, &Mins::new());
        let r = spots.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("{id} has no tile")).r;
        [r.left, r.top, r.right, r.bottom].map(|v| v as i32)
    }

    #[test]
    fn there_is_the_same_space_between_all_of_them() {
        let mut b = open(1);
        assert_eq!(at(&mut b, 1), [10, 40, 1590, 890]);
        let mut b = open(3);
        assert_eq!((at(&mut b, 1), at(&mut b, 2), at(&mut b, 3)), ([10, 40, 795, 890], [805, 40, 1590, 460], [805, 470, 1590, 890]));
    }

    #[test]
    fn a_window_that_goes_or_is_minimized_leaves_its_tile() {
        let mut b = open(3);
        b.sync(&[seen(1, 1), Seen { minimized: true, ..seen(2, 1) }, seen(3, 1)], 0, &[room().area], Kind::Tiles);
        assert!(!b.knows(2));
        assert_eq!(at(&mut b, 3), [805, 40, 1590, 890]);
        sync(&mut b, &[3]);
        assert_eq!((at(&mut b, 3), b.last(1, 0)), ([10, 40, 1590, 890], Some(3)));
    }

    #[test]
    fn each_desktop_has_its_own() {
        let mut b = open(3);
        b.sync(&[seen(1, 1), seen(2, 2), seen(3, 1)], 0, &[room().area], Kind::Tiles);
        assert_eq!((b.place(2), b.windows(1, 0), b.windows(2, 0)), (Some((2, 0)), vec![1, 3], vec![2]));
        assert_eq!(at(&mut b, 3), [805, 40, 1590, 890]);
    }

    #[test]
    fn some_are_free_and_take_no_room() {
        let mut b = open(2);
        b.sync(&[seen(1, 1), seen(2, 1), Seen { free: true, ..seen(3, 1) }], 0, &[room().area], Kind::Tiles);
        assert_eq!((b.is_tile(3), at(&mut b, 2)[3]), (false, 890));
        // The user wants it in a tile, and then out again.
        assert_eq!(b.float(3, Some((1, Way::Up)), room().area), Some(false));
        assert_eq!((at(&mut b, 3), at(&mut b, 1)), ([10, 40, 795, 460], [10, 470, 795, 890]));
        assert_eq!(b.float(3, None, room().area), Some(true));
        assert_eq!(at(&mut b, 1), [10, 40, 795, 890]);
    }

    #[test]
    fn a_small_one_goes_everywhere() {
        let mut b = open(2);
        assert_eq!(b.pop(2, room().area), Some(true));
        assert_eq!((at(&mut b, 1)[2], b.pops(), b.is_tile(2)), (1590, &[2][..], false));
        b.sync(&[seen(1, 1), seen(2, 2)], 0, &[room().area], Kind::Tiles);
        assert_eq!((b.pops(), b.place(2)), (&[2][..], Some((2, 0))));
        assert_eq!(b.pop(2, room().area), Some(false));
        assert!(b.is_tile(2) && b.pops().is_empty());
    }

    #[test]
    fn whoever_comes_takes_the_whole_screen_from_the_one_that_had_it() {
        let mut b = open(3);
        b.fill(1, false);
        assert_eq!((at(&mut b, 1), at(&mut b, 2)), ([0, 0, 1600, 900], [805, 40, 1590, 460]));
        assert!(b.touch(2));
        assert_eq!((at(&mut b, 1), at(&mut b, 2), b.full(2)), ([10, 40, 795, 890], [0, 0, 1600, 900], Some(false)));
        b.fill(2, true);
        assert_eq!(at(&mut b, 2), [10, 40, 1590, 890]);
        b.fill(2, true);
        assert_eq!(b.full(2), None);
    }

    #[test]
    fn a_group_is_one_tile_and_new_windows_join_it() {
        let mut b = open(2);
        b.group(2, room().area);
        assert_eq!(at(&mut b, 2), [805, 70, 1590, 890]);
        sync(&mut b, &[1, 2, 3]);
        b.touch(3);
        assert_eq!((at(&mut b, 3), at(&mut b, 2)), (at(&mut b, 2), [805, 70, 1590, 890]));
        let (_, tabs) = b.arrange(1, 0, &room(), &LOOK, &Mins::new());
        assert_eq!((tabs.len(), &tabs[0].windows, tabs[0].shown), (1, &vec![2, 3], 1));
        assert_eq!((b.in_group(3, 1, None), b.in_group(3, 0, Some(1)), b.in_group(1, 1, None)), (Some(2), Some(3), None));
        // With another one in use they open beside it.
        b.touch(1);
        sync(&mut b, &[1, 2, 3, 4]);
        assert!(!b.is_grouped(4));
        b.join(4, 2, room().area);
        assert_eq!(b.windows(1, 0), [1, 2, 3, 4]);
        b.leave(3, room().area);
        assert!(!b.is_grouped(3) && b.is_grouped(4));
        b.group(4, room().area);
        assert!(!b.is_grouped(2) && b.groups.is_empty());
        assert_eq!(b.windows(1, 0).len(), 4);
    }

    #[test]
    fn closing_the_last_one_of_a_group_closes_the_group() {
        let mut b = open(2);
        b.group(2, room().area);
        sync(&mut b, &[1]);
        assert!(b.groups.is_empty());
        assert_eq!(at(&mut b, 1), [10, 40, 1590, 890]);
    }

    #[test]
    fn the_way_they_are_put_changes_and_comes_back() {
        let mut b = open(3);
        b.group(1, room().area);
        b.touch(3);
        let change = |b: &mut Board| {
            let kind = b.kind(1, 0, Kind::Tiles).next(true);
            b.set_kind(1, 0, kind, Kind::Tiles, room().area);
            kind
        };
        assert_eq!(change(&mut b), Kind::Scroll);
        assert_eq!(b.windows(1, 0), [1, 2, 3]);
        assert!(at(&mut b, 3)[2] <= 1590 && at(&mut b, 1)[0] < 10);
        assert_eq!(change(&mut b), Kind::Float);
        assert!(!b.is_tile(1) && b.groups.is_empty());
        assert_eq!(change(&mut b), Kind::Tiles);
        assert_eq!((b.windows(1, 0), b.last(1, 0)), (vec![1, 2, 3], Some(3)));
        // Another desktop goes on as usual.
        assert_eq!(b.kind(2, 0, Kind::Scroll), Kind::Scroll);
    }

    #[test]
    fn what_hangs_out_is_not_seen_in_the_next_monitor() {
        let mut b = open(3);
        b.set_kind(1, 0, Kind::Scroll, Kind::Tiles, room().area);
        let see = |b: &mut Board, room: &Room| b.arrange(1, 0, room, &LOOK, &Mins::new()).0.iter().map(|s| s.seen).collect::<Vec<_>>();
        // A little of the one before, which says that there is more.
        assert_eq!(see(&mut b, &room()), [true, true, true]);
        assert_eq!(see(&mut b, &Room { left: true, ..room() }), [false, true, true]);
    }

    #[test]
    fn the_one_beside_is_the_last_that_was_used() {
        let mut b = open(3);
        let list = |b: &mut Board| b.arrange(1, 0, &room(), &LOOK, &Mins::new()).0.iter().map(|s| (s.id, s.r)).collect::<Vec<_>>();
        let all = list(&mut b);
        let go = |b: &Board, id: Id, way: Way| beside(&all.iter().find(|s| s.0 == id).unwrap().1, &all, way, &b.recent(1, 0));
        assert_eq!((go(&b, 1, Way::Right), go(&b, 3, Way::Left), go(&b, 3, Way::Up), go(&b, 2, Way::Right)), (Some(3), Some(1), Some(2), None));
        b.touch(2);
        b.touch(1);
        assert_eq!(go(&b, 1, Way::Right), Some(2));
        assert!(b.swap(1, Some(2), Way::Right));
        assert_eq!(list(&mut b).iter().map(|s| s.0).collect::<Vec<_>>(), [2, 1, 3]);
    }

    #[test]
    fn a_tile_goes_where_it_is_dropped() {
        let mut b = open(3);
        let (spots, _) = b.arrange(1, 0, &room(), &LOOK, &Mins::new());
        let (near, way, r) = Board::tile_at(&spots, 400.0, 60.0, 3).unwrap();
        assert_eq!((near, way, half(&r, way, 10.0).bottom), (1, Way::Up, 460.0));
        b.drop_at(3, near, way, room().area);
        assert_eq!((at(&mut b, 3), at(&mut b, 2)), ([10, 40, 795, 460], [805, 40, 1590, 890]));
        // On itself, nothing happens.
        b.drop_at(3, 3, Way::Down, room().area);
        assert_eq!(at(&mut b, 3), [10, 40, 795, 460]);
    }

    #[test]
    fn there_is_something_to_take_between_tiles() {
        let mut b = open(3);
        let (spots, _) = b.arrange(1, 0, &room(), &LOOK, &Mins::new());
        let all: Vec<(Id, [i32; 4], bool)> = seams(&spots).iter().map(|s| (s.id, [s.r.left, s.r.top, s.r.right, s.r.bottom].map(|v| v as i32), s.upright)).collect();
        assert_eq!(all, [(1, [795, 40, 805, 460], true), (1, [795, 470, 805, 890], true), (2, [805, 460, 1590, 470], false)]);
        // Nothing when they are together, or when one is over all.
        let (spots, _) = b.arrange(1, 0, &room(), &Look { gap: 0.0, ..LOOK }, &Mins::new());
        assert!(seams(&spots).is_empty());
    }

    #[test]
    fn a_width_is_remembered() {
        let mut b = open(2);
        b.save_width("a.exe", 1, 500.0);
        assert_eq!((b.saved_width("a.exe", 1), b.saved_width("a.exe", 2)), (Some(500.0), None));
        for id in [1, 2] {
            b.set_width(id, 500.0, &room(), &LOOK, &Mins::new());
            let r = at(&mut b, id);
            assert_eq!(r[2] - r[0], 500, "{id}");
        }
        b.set_kind(1, 0, Kind::Scroll, Kind::Tiles, room().area);
        b.set_width(2, 700.0, &room(), &LOOK, &Mins::new());
        let r = at(&mut b, 2);
        assert!((r[2] - r[0] - 700).abs() <= 1);
    }

    #[test]
    fn there_is_room_for_everybody_beside_a_large_one() {
        let mut b = open(3);
        let mins = Mins::from([(2, (1100.0, 0.0))]);
        b.turn(3);
        let (spots, _) = b.arrange(1, 0, &room(), &LOOK, &mins);
        let wide: Vec<i32> = spots.iter().map(|s| width(&s.r) as i32).collect();
        assert!(wide[1] == 1100 && wide[0] >= 140 && wide[2] >= 140, "{wide:?}");
        // Two that are too large for the screen share it.
        let (spots, _) = b.arrange(1, 0, &room(), &LOOK, &Mins::from([(2, (1500.0, 0.0)), (1, (1500.0, 0.0))]));
        assert!(spots.iter().all(|s| width(&s.r) > 40.0), "{spots:?}");
    }

    #[test]
    fn too_many_windows_go_to_other_desktops() {
        let all = |list: &[(Id, usize)]| list.iter().map(|(id, desktop)| Stands { id: *id, desktop: *desktop, monitor: 0 }).collect::<Vec<_>>();
        // Four or less stay where they are.
        assert!(spread(&all(&[(1, 0), (2, 0), (3, 1), (4, 0), (5, 0)]), 4, 10).is_empty());
        // The last four used stay, and the rest go four by four.
        let many: Vec<(Id, usize)> = (1..=10).map(|id| (id, 0)).collect();
        assert_eq!(spread(&all(&many), 4, 10), [(5, 1), (6, 1), (7, 1), (8, 1), (9, 2), (10, 2)]);
        // Whoever was in the next one has its place there.
        assert_eq!(spread(&all(&[(1, 0), (2, 0), (3, 0), (4, 0), (5, 0), (6, 0), (7, 1), (8, 1), (9, 1)]), 4, 10), [(5, 1), (6, 2)]);
        // After the last desktop that there can be come the first ones, and then there is no room.
        let last: Vec<(Id, usize)> = (1..=9).map(|id| (id, 1)).collect();
        assert_eq!(spread(&all(&last), 4, 2), [(5, 0), (6, 0), (7, 0), (8, 0)]);
        // Each monitor has its own four.
        let two = [1, 2, 3, 4, 5, 6].map(|id| Stands { id, desktop: 0, monitor: (id % 2) as usize });
        assert!(spread(&two, 4, 10).is_empty());
    }

    #[test]
    fn a_window_on_its_own_can_be_square() {
        let mut b = open(1);
        let square = Look { square: true, ..LOOK };
        let r = b.arrange(1, 0, &room(), &square, &Mins::new()).0[0].r;
        assert_eq!((width(&r), height(&r), r.left + r.right), (850.0, 850.0, 1600.0));
        let mut b = open(2);
        assert_eq!(b.arrange(1, 0, &room(), &square, &Mins::new()).0[0].r.left, 10.0);
    }

    #[test]
    fn they_follow_the_monitors_there_are() {
        let mut b = Board::default();
        let areas = [room().area, room().area];
        b.sync(&[seen(1, 1), Seen { monitor: 1, ..seen(2, 1) }, Seen { monitor: 1, free: true, ..seen(3, 1) }], 0, &areas, Kind::Tiles);
        assert_eq!((b.windows(1, 0), b.windows(1, 1)), (vec![1], vec![2, 3]));
        b.trade(1, 0, 1);
        assert_eq!((b.windows(1, 0), b.windows(1, 1)), (vec![2, 3], vec![1]));
        b.sync(&[seen(1, 1), seen(2, 1), seen(3, 1)], 0, &areas[..1], Kind::Tiles);
        assert_eq!((b.windows(1, 0), b.is_tile(3)), (vec![2, 1, 3], false));
    }

    #[test]
    fn it_survives_being_saved() {
        let mut b = open(4);
        b.group(2, room().area);
        b.pop(4, room().area);
        b.save_width("a.exe", 1, 300.0);
        assert_eq!(Board::read(&b.write()), Some(b));
        assert_eq!(Board::read("nonsense"), None);
    }
}
