//! Tiles that share the screen: each window that opens takes half of the place of another one, and gives it back when it
//! goes. It is the layout that Hyprland calls Dwindle. Nothing here touches the screen.

use super::{Mins, height, width};
use crate::model::Id;
use rustwin_core::gfx::RectF;
use rustwin_core::mosaic::Way;
use serde::{Deserialize, Serialize};

/// How much of a place its first half may take.
const LEAST: f32 = 0.05;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
enum Node {
    Tile(Id),
    Pair(Box<Pair>),
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct Pair {
    /// One over the other, and not side by side.
    down: bool,
    /// What the first one takes of the place of both.
    share: f32,
    first: Node,
    second: Node,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Tree {
    root: Option<Node>,
}

/// The sides of a window that go with the mouse when it changes its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edges {
    pub left: bool,
    pub top: bool,
}

impl Node {
    fn has(&self, id: Id) -> bool {
        match self {
            Self::Tile(own) => *own == id,
            Self::Pair(p) => p.first.has(id) || p.second.has(id),
        }
    }

    /// The smallest size in which everything fits.
    fn least(&self, mins: &Mins) -> (f32, f32) {
        match self {
            Self::Tile(id) => mins.get(id).copied().unwrap_or_default(),
            Self::Pair(p) => {
                let (a, b) = (p.first.least(mins), p.second.least(mins));
                if p.down { (a.0.max(b.0), a.1 + b.1) } else { (a.0 + b.0, a.1.max(b.1)) }
            }
        }
    }

    fn place(&self, r: RectF, mins: &Mins, out: &mut Vec<(Id, RectF)>) {
        match self {
            Self::Tile(id) => out.push((*id, r)),
            Self::Pair(p) => {
                let (a, b) = p.halves(r, mins);
                p.first.place(a, mins, out);
                p.second.place(b, mins, out);
            }
        }
    }

    /// Changes the tile of `id`, if it is here.
    fn change(&mut self, id: Id, with: &mut dyn FnMut(Node) -> Node) -> bool {
        match self {
            Self::Tile(own) if *own == id => {
                let old = std::mem::replace(self, Self::Tile(0));
                *self = with(old);
                true
            }
            Self::Tile(_) => false,
            Self::Pair(p) => p.first.change(id, with) || p.second.change(id, with),
        }
    }

    /// The same without one. Whoever shared its place has it all.
    fn without(self, id: Id) -> Option<Self> {
        match self {
            Self::Tile(own) => (own != id).then_some(self),
            Self::Pair(p) => {
                let Pair { down, share, first, second } = *p;
                match (first.without(id), second.without(id)) {
                    (Some(first), Some(second)) => Some(Self::Pair(Box::new(Pair { down, share, first, second }))),
                    (one, other) => one.or(other),
                }
            }
        }
    }

    fn each(&mut self, f: &mut dyn FnMut(&mut Id)) {
        match self {
            Self::Tile(id) => f(id),
            Self::Pair(p) => {
                p.first.each(f);
                p.second.each(f);
            }
        }
    }
}

impl Pair {
    fn halves(&self, r: RectF, mins: &Mins) -> (RectF, RectF) {
        let (a, b) = (self.first.least(mins), self.second.least(mins));
        let cut = |whole: f32, a: f32, b: f32| {
            // When there is not enough for both, each one gives as much as it has.
            if a + b <= whole { (whole * self.share).clamp(a, whole - b) } else { whole * a / (a + b) }
        };
        if self.down {
            let y = r.top + cut(height(&r), a.1, b.1);
            (RectF { bottom: y, ..r }, RectF { top: y, ..r })
        } else {
            let x = r.left + cut(width(&r), a.0, b.0);
            (RectF { right: x, ..r }, RectF { left: x, ..r })
        }
    }
}

/// How two windows would share a place.
struct Cut {
    down: bool,
    /// What the first one takes.
    share: f32,
    /// How much of what they need they have: with 1, both are comfortable.
    fits: f32,
}

/// The best way to share a place between who has it and who comes: side by side if it is wider than tall, and one over the
/// other if not, unless they only fit the other way.
fn cut(r: &RectF, old: (f32, f32), new: (f32, f32)) -> Cut {
    let way = |down: bool| {
        let (whole, across) = if down { (height(r), width(r)) } else { (width(r), height(r)) };
        let (a, b, least) = if down { (old.1, new.1, old.0.max(new.0)) } else { (old.0, new.0, old.1.max(new.1)) };
        let share = if a + b <= whole { (whole * 0.5).clamp(a, whole - b) / whole.max(1.0) } else { a / (a + b) };
        Cut { down, share, fits: (whole / (a + b).max(1.0)).min(across / least.max(1.0)).min(1.0) }
    };
    let usual = way(height(r) >= width(r));
    let other = way(!usual.down);
    if usual.fits < 1.0 && other.fits > usual.fits + 0.05 { other } else { usual }
}

/// On which side of a window something dropped at a point goes: that of the nearest one, as if it was cut from corner to
/// corner.
pub fn way_at(r: &RectF, x: f32, y: f32) -> Way {
    let (dx, dy) = ((x - (r.left + r.right) / 2.0) / width(r).max(1.0), (y - (r.top + r.bottom) / 2.0) / height(r).max(1.0));
    match dx.abs() > dy.abs() {
        true if dx < 0.0 => Way::Left,
        true => Way::Right,
        false if dy < 0.0 => Way::Up,
        false => Way::Down,
    }
}

impl Tree {
    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.root.is_none()
    }

    pub fn has(&self, id: Id) -> bool {
        self.root.as_ref().is_some_and(|r| r.has(id))
    }

    /// From the first place to the last.
    pub fn order(&self) -> Vec<Id> {
        self.places(RectF::default(), &Mins::new()).into_iter().map(|(id, _)| id).collect()
    }

    pub fn places(&self, area: RectF, mins: &Mins) -> Vec<(Id, RectF)> {
        let mut out = Vec::new();
        if let Some(root) = &self.root {
            root.place(area, mins, &mut out);
        }
        out
    }

    /// Gives a new window half of the place of `beside`, on the side of it that `way` says.
    ///
    /// Without a `way`, it goes at the right if that place is wider than tall, and below if not. When both would be too small
    /// there, or nobody is said, the largest place where they fit is the one that is shared. `needs`: what each one needs to
    /// be comfortable.
    pub fn insert(&mut self, new: Id, beside: Option<Id>, way: Option<Way>, area: RectF, needs: &Mins) {
        let places = self.places(area, &Mins::new());
        let need = |id: Id| needs.get(&id).copied().unwrap_or_default();
        let near = places.iter().find(|(id, _)| Some(*id) == beside);
        let cut_of = |(id, r): &(Id, RectF)| (*id, cut(r, need(*id), need(new)));
        let chosen = match (near, way) {
            (Some((other, _)), Some(way)) => Some((*other, way, 0.5)),
            _ => {
                let near = near.map(cut_of).filter(|(_, c)| c.fits >= 1.0);
                let size = |r: &RectF| width(r) * height(r);
                // Among those as large as each other, the last one.
                let rank = |p: &(Id, RectF)| (cut_of(p).1.fits, size(&p.1));
                let better = |a: &(Id, RectF), b: &(Id, RectF)| {
                    let ((fits_a, size_a), (fits_b, size_b)) = (rank(a), rank(b));
                    let same = (size_a - size_b).abs() < size_a * 0.02;
                    fits_a.total_cmp(&fits_b).then(if same { std::cmp::Ordering::Equal } else { size_a.total_cmp(&size_b) })
                };
                near.or_else(|| places.iter().max_by(|a, b| better(a, b)).map(cut_of)).map(|(id, c)| (id, if c.down { Way::Down } else { Way::Right }, c.share))
            }
        };
        let Some((other, way, share)) = chosen else {
            self.root = Some(Node::Tile(new));
            return;
        };
        let pair = |old: Node| {
            let (first, second) = if matches!(way, Way::Left | Way::Up) { (Node::Tile(new), old) } else { (old, Node::Tile(new)) };
            Node::Pair(Box::new(Pair { down: matches!(way, Way::Up | Way::Down), share, first, second }))
        };
        if let Some(root) = &mut self.root {
            root.change(other, &mut { pair });
        }
    }

    pub fn remove(&mut self, id: Id) {
        self.root = self.root.take().and_then(|r| r.without(id));
    }

    pub fn swap(&mut self, a: Id, b: Id) {
        if let Some(root) = &mut self.root {
            root.each(&mut |id| *id = if *id == a { b } else if *id == b { a } else { *id });
        }
    }

    /// Another window, or a group of them, takes the place of one.
    pub fn replace(&mut self, old: Id, new: Id) {
        self.swap(old, new);
    }

    /// Those side by side go one over the other, or the other way round.
    pub fn turn(&mut self, id: Id) {
        fn turn(node: &mut Node, id: Id) {
            let Node::Pair(p) = node else { return };
            if [&p.first, &p.second].iter().any(|n| matches!(n, Node::Tile(own) if *own == id)) {
                p.down = !p.down;
                return;
            }
            turn(&mut p.first, id);
            turn(&mut p.second, id);
        }
        if let Some(root) = &mut self.root {
            turn(root, id);
        }
    }

    /// The way to a window: in each pair, whether it is in the second half.
    fn path(&self, id: Id) -> Option<Vec<bool>> {
        fn go(node: &Node, id: Id, path: &mut Vec<bool>) -> bool {
            match node {
                Node::Tile(own) => *own == id,
                Node::Pair(p) => {
                    for (second, half) in [(false, &p.first), (true, &p.second)] {
                        path.push(second);
                        if go(half, id, path) {
                            return true;
                        }
                        path.pop();
                    }
                    false
                }
            }
        }
        let mut path = Vec::new();
        go(self.root.as_ref()?, id, &mut path).then_some(path)
    }

    /// The pair that is some steps along a way, and its place.
    fn pair(&mut self, path: &[bool], area: RectF, mins: &Mins) -> Option<(&mut Pair, RectF)> {
        let (mut node, mut r) = (self.root.as_mut()?, area);
        for second in path {
            let Node::Pair(p) = node else { return None };
            let (a, b) = p.halves(r, mins);
            (node, r) = if *second { (&mut p.second, b) } else { (&mut p.first, a) };
        }
        match node {
            Node::Pair(p) => Some((p, r)),
            Node::Tile(_) => None,
        }
    }

    /// Moves the lines around a window. With `edges`, those are the sides that go with the mouse, and who is beyond the
    /// other side keeps its size. Without them, it is the nearest line in each way, wherever the window is.
    pub fn resize(&mut self, id: Id, (dx, dy): (f32, f32), edges: Option<Edges>, area: RectF, mins: &Mins) {
        let Some(path) = self.path(id) else { return };
        let Some((_, own)) = self.places(area, mins).into_iter().find(|(o, _)| *o == id) else { return };
        let touches = |a: f32, b: f32| (a - b).abs() < 1.5;
        for (down, by) in [(false, dx), (true, dy)] {
            let (at_start, at_end) = if down { (touches(own.top, area.top), touches(own.bottom, area.bottom)) } else { (touches(own.left, area.left), touches(own.right, area.right)) };
            if by == 0.0 || at_start && at_end {
                continue;
            }
            // At the side of the screen only the other one can move.
            let start = at_end || !at_start && edges.is_some_and(|e| if down { e.top } else { e.left });
            let (mut outer, mut inner) = (None, None);
            for depth in (0..path.len()).rev() {
                let Some((pair, _)) = self.pair(&path[..depth], area, mins) else { return };
                if pair.down != down {
                    continue;
                }
                if edges.is_none() || path[depth] == start {
                    outer = Some(depth);
                    break;
                }
                inner = inner.or(Some(depth));
            }
            let length = |r: &RectF| if down { height(r) } else { width(r) };
            let size_in = |tree: &mut Self, depth: usize| {
                let (pair, r) = tree.pair(&path[..depth], area, mins)?;
                let (a, b) = pair.halves(r, mins);
                Some(length(if path[depth] { &b } else { &a }))
            };
            let Some(outer) = outer else { continue };
            let before = inner.and_then(|depth| size_in(self, depth));
            if let Some((pair, r)) = self.pair(&path[..outer], area, mins) {
                // From where the line is seen, and not from where it would be without the smallest sizes.
                let now = length(&pair.halves(r, mins).0) / length(&r).max(1.0);
                pair.share = (now + by / length(&r).max(1.0)).clamp(LEAST, 1.0 - LEAST);
            }
            if let (Some(depth), Some(before)) = (inner, before)
                && let Some((pair, r)) = self.pair(&path[..depth], area, mins)
            {
                let wanted = (if start { before - by } else { before + by }) / length(&r).max(1.0);
                pair.share = (if path[depth] { 1.0 - wanted } else { wanted }).clamp(LEAST, 1.0 - LEAST);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustwin_core::gfx::rect;

    fn area() -> RectF {
        rect(0.0, 0.0, 1600.0, 900.0)
    }

    fn open(count: Id) -> Tree {
        let mut t = Tree::default();
        (1..=count).for_each(|id| t.insert(id, Some(id - 1), None, area(), &Mins::new()));
        t
    }

    fn at(t: &Tree, id: Id) -> [i32; 4] {
        let places = t.places(area(), &Mins::new());
        let r = places.iter().find(|(o, _)| *o == id).unwrap().1;
        [r.left, r.top, r.right, r.bottom].map(|v| v.round() as i32)
    }

    #[test]
    fn each_new_window_takes_half_of_the_one_in_use() {
        let t = open(4);
        assert_eq!(at(&t, 1), [0, 0, 800, 900]);
        assert_eq!(at(&t, 2), [800, 0, 1600, 450]);
        assert_eq!(at(&t, 3), [800, 450, 1200, 900]);
        assert_eq!(at(&t, 4), [1200, 450, 1600, 900]);
        assert_eq!(t.order(), [1, 2, 3, 4]);
    }

    #[test]
    fn whoever_shared_its_place_gets_it_back() {
        let mut t = open(4);
        t.remove(3);
        assert_eq!(at(&t, 4), [800, 450, 1600, 900]);
        t.remove(1);
        assert_eq!((at(&t, 2), at(&t, 4)), ([0, 0, 1600, 450], [0, 450, 1600, 900]));
        t.remove(2);
        t.remove(4);
        assert!(t.is_empty() && t.places(area(), &Mins::new()).is_empty());
    }

    #[test]
    fn a_pair_can_be_turned() {
        let mut t = open(3);
        t.turn(3);
        assert_eq!((at(&t, 2), at(&t, 3)), ([800, 0, 1200, 900], [1200, 0, 1600, 900]));
        // The one of all is that of the first one and the other two.
        t.turn(1);
        assert_eq!(at(&t, 1), [0, 0, 1600, 450]);
        t.turn(1);
        t.turn(3);
        assert_eq!(t, open(3));
    }

    #[test]
    fn they_change_places_without_changing_the_others() {
        let mut t = open(3);
        t.swap(1, 3);
        assert_eq!((at(&t, 3), at(&t, 1), at(&t, 2)), ([0, 0, 800, 900], [800, 450, 1600, 900], [800, 0, 1600, 450]));
    }

    #[test]
    fn a_window_goes_where_it_is_dropped() {
        let r = rect(0.0, 0.0, 400.0, 100.0);
        assert_eq!([way_at(&r, 30.0, 50.0), way_at(&r, 370.0, 60.0), way_at(&r, 200.0, 10.0), way_at(&r, 210.0, 90.0)], [Way::Left, Way::Right, Way::Up, Way::Down]);
        let mut t = open(2);
        t.insert(9, Some(1), Some(Way::Up), area(), &Mins::new());
        assert_eq!((at(&t, 9), at(&t, 1)), ([0, 0, 800, 450], [0, 450, 800, 900]));
        t.insert(8, Some(1), Some(Way::Left), area(), &Mins::new());
        assert_eq!((at(&t, 8), at(&t, 1)), ([0, 450, 400, 900], [400, 450, 800, 900]));
    }

    #[test]
    fn many_at_once_share_the_screen_alike() {
        let spread = |count: Id, needs: &Mins| {
            let mut t = Tree::default();
            (1..=count).for_each(|id| t.insert(id, None, None, area(), needs));
            t
        };
        // The first one has half, as when they open one after another.
        let t = spread(3, &Mins::new());
        assert_eq!((at(&t, 1), at(&t, 2), at(&t, 3)), ([0, 0, 800, 900], [800, 0, 1600, 450], [800, 450, 1600, 900]));
        // And none of eight is smaller than another.
        let t = spread(8, &Mins::new());
        assert!((1..=8).all(|id| { let r = at(&t, id); (r[2] - r[0], r[3] - r[1]) == (400, 450) }), "{t:?}");
        // Some need more than others. Nobody is over anybody, and all of them have nearly what they need.
        let needs = Mins::from([(1, (260.0, 180.0)), (2, (260.0, 180.0)), (3, (350.0, 230.0)), (4, (310.0, 385.0)), (5, (400.0, 190.0)), (6, (600.0, 385.0)), (7, (315.0, 250.0)), (8, (350.0, 230.0))]);
        let t = spread(8, &needs);
        for (id, need) in &needs {
            let r = at(&t, *id);
            assert!((r[2] - r[0]) as f32 >= need.0 * 0.85 && (r[3] - r[1]) as f32 >= need.1 * 0.85, "{id}: {r:?} {need:?}");
        }
    }

    #[test]
    fn a_new_one_goes_elsewhere_when_it_would_be_too_small() {
        let needs: Mins = (1..=9).map(|id| (id, (300.0, 200.0))).collect();
        let mut t = Tree::default();
        (1..=5).for_each(|id| t.insert(id, Some(id - 1), None, area(), &needs));
        // As always while there is room beside the one in use.
        assert_eq!((at(&t, 3), at(&t, 4), at(&t, 5)), ([800, 450, 1200, 900], [1200, 450, 1600, 675], [1200, 675, 1600, 900]));
        // There is not any more: the first one, which is the largest, shares its place.
        t.insert(6, Some(5), None, area(), &needs);
        assert_eq!((at(&t, 1), at(&t, 6), at(&t, 5)), ([0, 0, 800, 450], [0, 450, 800, 900], [1200, 675, 1600, 900]));
        // One that needs more has more.
        let mut t = Tree::default();
        let needs = Mins::from([(1, (300.0, 200.0)), (2, (1100.0, 200.0))]);
        [1, 2].into_iter().for_each(|id| t.insert(id, Some(1), None, area(), &needs));
        assert_eq!((at(&t, 1), at(&t, 2)), ([0, 0, 500, 900], [500, 0, 1600, 900]));
    }

    #[test]
    fn the_keys_move_the_nearest_line() {
        let mut t = open(3);
        t.resize(1, (100.0, 0.0), None, area(), &Mins::new());
        assert_eq!((at(&t, 1)[2], at(&t, 2)[0]), (900, 900));
        // It is the same line for who is at the other side.
        t.resize(3, (-100.0, -50.0), None, area(), &Mins::new());
        assert_eq!((at(&t, 1)[2], at(&t, 2)[3], at(&t, 3)[1]), (800, 400, 400));
        // One that goes from top to bottom has no line to move there.
        t.resize(1, (0.0, 80.0), None, area(), &Mins::new());
        assert_eq!(at(&t, 1), [0, 0, 800, 900]);
        t.resize(1, (9000.0, 0.0), None, area(), &Mins::new());
        assert_eq!(at(&t, 1)[2], 1520);
    }

    #[test]
    fn the_mouse_moves_the_side_it_has_and_the_other_stays() {
        let mut t = open(4);
        // 3 is between 1 and 4. By its left side, 4 keeps its size.
        t.resize(3, (-100.0, 0.0), Some(Edges { left: true, top: false }), area(), &Mins::new());
        assert_eq!((at(&t, 1)[2], at(&t, 3), at(&t, 4)), (700, [700, 450, 1200, 900], [1200, 450, 1600, 900]));
        // By its right side it is only between them.
        t.resize(3, (60.0, 0.0), Some(Edges { left: false, top: false }), area(), &Mins::new());
        assert_eq!((at(&t, 1)[2], at(&t, 3)[2]), (700, 1260));
        // At the right of the screen only its left side moves, wherever it was taken.
        t.resize(4, (-60.0, 0.0), Some(Edges { left: false, top: false }), area(), &Mins::new());
        assert_eq!(at(&t, 4)[0], 1200);
    }

    #[test]
    fn nobody_is_smaller_than_it_can_be_while_there_is_room() {
        let t = open(3);
        let mins = Mins::from([(1, (900.0, 0.0)), (3, (0.0, 600.0))]);
        let places = t.places(area(), &mins);
        assert_eq!((places[0].1.right, places[1].1.left), (900.0, 900.0));
        assert_eq!(places[2].1.top, 300.0);
        // There is not enough for both.
        let tight = Mins::from([(1, (900.0, 0.0)), (2, (900.0, 0.0))]);
        assert_eq!(t.places(area(), &tight)[0].1.right, 800.0);
        // The line moves from where it is seen.
        let mut t = open(2);
        t.resize(1, (50.0, 0.0), None, area(), &Mins::from([(1, (900.0, 0.0))]));
        assert_eq!(at(&t, 1)[2], 950);
    }

    #[test]
    fn it_survives_being_saved() {
        let t = open(5);
        assert_eq!(serde_json::from_str::<Tree>(&serde_json::to_string(&t).unwrap()).unwrap(), t);
    }
}
