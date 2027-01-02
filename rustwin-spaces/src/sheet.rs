//! The screen as one sheet: the desktop, the shadow of each window and the window, in their order, put together by
//! the graphics card. Moving a space is moving one visual, and everything on it goes together.
//!
//! Where Windows cannot do what [`rustwin_core::miniature`] asks for, [`crate::stage`] shows plain thumbnails, which
//! cannot have anything between them.

use std::cell::Cell;
use std::collections::HashMap;
use crate::rim::Rim;
use crate::ring::{Look, Ring};
use rustwin_core::gfx::{Gfx, Pixels, RectF, Surface};
use rustwin_core::miniature::{Maker, Miniature, Picture, Shape, on_top, placed};
use rustwin_core::shadow::Cast;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::DirectComposition::*;
use windows::core::{Error, Interface, Result};
use windows_numerics::Matrix4x4;

/// How a window is seen while it waits at the side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub r: RectF,
    /// How much it is turned towards the middle of the screen, from 0 to 1, as a picture on the wall at the left.
    pub turn: f32,
    pub opacity: f32,
    /// The curve of its corners, in pixels of the screen.
    pub round: f32,
}

/// Of each window that is at the side, by its handle and on screen. The others are in their place.
pub type Poses = HashMap<crate::model::Id, Pose>;

/// A window on the sheet with its shadow.
pub struct Card {
    holder: IDCompositionVisual2,
    shadows: Box<Shadows>,
    miniature: Miniature,
    /// The line at its edge, which is only seen at the side.
    rim: Box<Rim>,
    layer: IDCompositionVisual2,
    /// What turns it, and whether it was turned the last time.
    depth: (IDCompositionEffectGroup, IDCompositionMatrixTransform3D),
    turned: Cell<bool>,
    /// What goes right over it without turning: the icons of its set.
    badge: Option<IDCompositionVisual2>,
}

struct Shadows {
    /// The one of any window, and the size of the window that it was made for.
    own: IDCompositionVisual2,
    casts: Cell<(f32, f32)>,
    /// What the window in use has over it, and whether it has been made.
    more: IDCompositionVisual2,
    has_more: Cell<bool>,
    /// The one it has when it waits at the side, which is made for a window of that size.
    small: IDCompositionVisual2,
    small_casts: Cell<Option<(f32, f32)>>,
    /// How much there is of the first two.
    shade: Cell<(f32, f32)>,
}

/// How much of its shadow is that of those at the side, from 0 to 1, for a picture `stretch` times as large as there and
/// turned by `turn`. It comes at the end of the way: made larger, it would be too much.
pub fn share_of_side(stretch: f32, turn: f32) -> f32 {
    let smooth = |t: f32| {
        let t = t.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    // With the mouse over them they are a little larger and less turned, and nothing changes in their shadow.
    smooth((2.6 - stretch) / 1.5) * smooth(turn / 0.4)
}

/// From the pixels of a card of that size to a pose. The side that is nearer is seen larger.
fn turned(size: (f32, f32), r: &RectF, turn: f32) -> Matrix4x4 {
    const ANGLE: f32 = 0.42;
    /// From where it is looked at, in times its width.
    const FAR: f32 = 2.6;
    let (w, h) = ((r.right - r.left).max(1.0), (r.bottom - r.top).max(1.0));
    let (x, y) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    let (sin, cos) = (ANGLE * turn).sin_cos();
    let (across, down, deep) = (w / size.0, h / size.1, sin / (FAR * w));
    let middle = 1.0 - w / 2.0 * deep;
    Matrix4x4 {
        m11: across * cos + x * across * deep,
        m12: y * across * deep,
        m13: 0.0,
        m14: across * deep,
        m21: 0.0,
        m22: down,
        m23: 0.0,
        m24: 0.0,
        m31: 0.0,
        m32: 0.0,
        m33: 1.0,
        m34: 0.0,
        m41: -w / 2.0 * cos + x * middle,
        m42: -h / 2.0 + y * middle,
        m43: 0.0,
        m44: middle,
    }
}

impl Card {
    /// Shows the same window as it is now.
    pub fn renew(&mut self, sheet: &Sheet, source: HWND, part: Option<RECT>) -> Result<()> {
        self.miniature.renew(sheet.maker.picture(source, part, None)?)
    }

    /// How much of its shadow there is, and how much of that of the window in use.
    ///
    /// It is seen with the next [`Card::pose`].
    pub fn shade(&self, much: f32, used: f32) {
        self.shadows.shade.set((much, used));
    }

    pub fn has_more(&self) -> bool {
        self.shadows.has_more.get()
    }

    pub fn pose(&self, pose: &Pose) {
        /// With less than this nobody sees that it is turned, and one that is straight can have the good filter.
        const STRAIGHT: f32 = 0.02;
        let (r, turn) = (&pose.r, if pose.turn < STRAIGHT { 0.0 } else { pose.turn });
        let size = ((r.right - r.left).max(1.0), (r.bottom - r.top).max(1.0));
        let full = self.miniature.full();
        // In its true size it has to be like the window, and also while it only gets narrower or wider.
        let zoom = (size.0 / full.0).max(size.1 / full.1);
        let trim = ((1.0 - zoom) / 0.2).clamp(0.0, 1.0);
        self.miniature.shape(Shape { size, round: pose.round, trim, turned: turn > 0.0 });
        let Shadows { own, more, small: aside, .. } = &*self.shadows;
        let (casts, small) = (self.shadows.casts.get(), self.shadows.small_casts.get());
        let share = small.map_or(0.0, |small| share_of_side(size.0 / small.0, turn));
        let (much, used) = self.shadows.shade.get();
        let place = || -> Result<()> {
            self.rim.place(size, |stretch| share_of_side(stretch, turn))?;
            let holder: IDCompositionVisual3 = self.holder.cast()?;
            unsafe {
                let left = much * (1.0 - share);
                for (shadow, (w, h), much) in [(own, casts, left), (more, casts, left * used), (aside, small.unwrap_or(casts), share)] {
                    shadow.SetTransform2(&placed(size.0 / w, size.1 / h, (0.0, 0.0)))?;
                    shadow.cast::<IDCompositionVisual3>()?.SetOpacity2(much)?;
                }
                // The two ways to place a visual add up.
                if turn <= 0.0 {
                    if self.turned.replace(false) {
                        self.holder.SetEffect(None)?;
                    }
                    self.holder.SetTransform2(&placed(1.0, 1.0, (r.left, r.top)))?;
                    return holder.SetOpacity2(pose.opacity);
                }
                let (group, matrix) = &self.depth;
                matrix.SetMatrix(&turned(size, r, turn))?;
                group.SetOpacity2(pose.opacity)?;
                if !self.turned.replace(true) {
                    self.holder.SetTransform2(&placed(1.0, 1.0, (0.0, 0.0)))?;
                    holder.SetOpacity2(1.0)?;
                    self.holder.SetEffect(group)?;
                }
                Ok(())
            }
        };
        if let Err(e) = place() {
            rustwin_core::log!("card: {e}");
        }
    }

    /// Something else shows the window from now on, with its shadow. Two would be darker than one.
    pub fn give_way(&self) {
        self.show(false);
    }

    pub fn show(&self, on: bool) {
        let _ = unsafe { self.holder.cast::<IDCompositionVisual3>().and_then(|v| v.SetVisible(on)) };
    }

    pub fn take_off(&self) {
        for visual in [Some(&self.holder), self.badge.as_ref()].into_iter().flatten() {
            let _ = unsafe { self.layer.RemoveVisual(visual) };
        }
    }

    /// Where its icons are, and how much of them is seen.
    pub fn place_badge(&self, (x, y): (f32, f32), opacity: f32) {
        let Some(badge) = &self.badge else { return };
        let place = || -> Result<()> {
            unsafe {
                badge.SetOffsetX2(x)?;
                badge.SetOffsetY2(y)?;
                let badge: IDCompositionVisual3 = badge.cast()?;
                badge.SetOpacity2(opacity)?;
                badge.SetVisible(opacity > 0.0)
            }
        };
        let _ = place();
    }

    /// Above everything on `layer`.
    pub fn raise(&mut self, layer: Option<&IDCompositionVisual2>) {
        self.take_off();
        if let Some(layer) = layer {
            self.layer = layer.clone();
        }
        for visual in [Some(&self.holder), self.badge.as_ref()].into_iter().flatten() {
            let _ = on_top(&self.layer, visual);
        }
    }
}

/// The desktop in the back of one monitor, twice: while a space goes, another comes.
struct Back {
    turns: [IDCompositionVisual2; 2],
    _pictures: [Picture; 2],
}

/// Small windows on the picture of a space.
pub struct Small {
    holder: IDCompositionVisual2,
    miniature: Miniature,
    /// Its shadow, and the size of the window that it was made for.
    under: Option<(IDCompositionVisual2, (f32, f32))>,
}

impl Small {
    /// Takes it to another place on the picture of its space, from the corner of it.
    pub fn place(&self, r: &RectF, round: f32) {
        let size = ((r.right - r.left).max(1.0), (r.bottom - r.top).max(1.0));
        self.miniature.shape(Shape { size, round, trim: 1.0, turned: false });
        unsafe {
            let _ = self.holder.SetOffsetX2(r.left);
            let _ = self.holder.SetOffsetY2(r.top);
            if let Some((under, (w, h))) = &self.under {
                let _ = under.SetTransform2(&placed(size.0 / w, size.1 / h, (0.0, 0.0)));
            }
        }
    }

    /// Shows the same window as it is now.
    pub fn renew(&mut self, sheet: &Sheet, source: HWND, part: Option<RECT>) -> Result<()> {
        self.miniature.renew(sheet.maker.picture(source, part, None)?)
    }

    pub fn show(&self, on: bool) {
        let _ = unsafe { self.holder.cast::<IDCompositionVisual3>().and_then(|v| v.SetVisible(on)) };
    }
}

pub struct Sheet {
    maker: Maker,
    _target: IDCompositionTarget,
    root: IDCompositionVisual2,
    /// The desktop and the windows, and what is drawn between them: all that is like the real screen.
    world: IDCompositionVisual2,
    /// One for each monitor, that shows nothing out of it.
    backs: Vec<(IDCompositionVisual2, Option<Back>)>,
    layers: Vec<IDCompositionVisual2>,
    ring: Ring,
    /// The pictures of the spaces: all those of a monitor, and then all those of the next one.
    tiles: Vec<IDCompositionVisual2>,
    /// For what the user holds.
    top: IDCompositionVisual2,
    drawn: IDCompositionVisual2,
}

impl Sheet {
    /// `drawn` goes between the desktop and the windows, or over everything if `over`. `monitors` in coordinates of the glass, each one with the
    /// pictures of `spaces`.
    pub fn new(gfx: &Gfx, glass: HWND, drawn: &Surface, over: bool, monitors: &[RectF], spaces: usize) -> Result<Self> {
        let maker = Maker::new(gfx, glass)?;
        unsafe {
            let device = maker.device();
            let target = device.CreateTargetForHwnd(glass, true)?;
            let root = device.CreateVisual()?;
            target.SetRoot(&root)?;
            let framed = |r: &RectF| -> Result<IDCompositionVisual2> {
                let visual = device.CreateVisual()?;
                visual.SetClip2(r)?;
                Ok(visual)
            };
            let backs = monitors.iter().map(|m| Ok((framed(m)?, None))).collect::<Result<Vec<_>>>()?;
            let layers = monitors.iter().map(framed).collect::<Result<Vec<_>>>()?;
            let tiles = (0..monitors.len() * spaces).map(|_| device.CreateVisual()).collect::<Result<Vec<_>>>()?;
            let (middle, top) = (device.CreateVisual()?, device.CreateVisual()?);
            middle.SetContent(drawn.content())?;
            let ring = Ring::new(device)?;
            let (below, above) = if over { (None, Some(&middle)) } else { (Some(&middle), None) };
            let world = device.CreateVisual()?;
            // When it is seen in part, it is all of it at once, and not each thing through the others.
            world.SetOpacityMode(DCOMPOSITION_OPACITY_MODE_LAYER)?;
            for visual in backs.iter().map(|b| &b.0).chain(below).chain(&layers) {
                on_top(&world, visual)?;
            }
            for visual in [&world, ring.visual()].into_iter().chain(&tiles).chain([&top]).chain(above) {
                on_top(&root, visual)?;
            }
            Ok(Self { _target: target, root, world, backs, layers, ring, tiles, top, drawn: middle, maker })
        }
    }

    /// Takes every window out.
    pub fn clear(&self) {
        for parent in self.layers.iter().chain(&self.tiles).chain([&self.top]) {
            let _ = unsafe { parent.RemoveAllVisuals() };
        }
    }

    pub fn leave_desktop(&mut self) {
        for (parent, back) in &mut self.backs {
            let _ = unsafe { parent.RemoveAllVisuals() };
            *back = None;
        }
    }

    /// Puts the desktop at the back of every monitor.
    pub fn show_desktop(&mut self, desktop: HWND, monitors: &[RectF]) -> Result<()> {
        self.leave_desktop();
        for (i, monitor) in monitors.iter().enumerate() {
            let make = || -> Result<(IDCompositionVisual2, Picture)> {
                let (turn, picture) = (unsafe { self.maker.device().CreateVisual()? }, self.maker.picture(desktop, None, None)?);
                unsafe { turn.SetClip2(monitor)? };
                on_top(&turn, &picture.visual)?;
                on_top(&self.backs[i].0, &turn)?;
                Ok((turn, picture))
            };
            let ((a, pa), (b, pb)) = (make()?, make()?);
            self.backs[i].1 = Some(Back { turns: [a, b], _pictures: [pa, pb] });
        }
        Ok(())
    }

    /// How far to the side the two desktops of a monitor are. `None` when there is not one there.
    pub fn move_desktop(&self, monitor: usize, at: [Option<f32>; 2]) {
        let Some(Some(back)) = self.backs.get(monitor).map(|b| &b.1) else { return };
        for (turn, at) in back.turns.iter().zip(at) {
            unsafe {
                let _ = turn.SetOffsetX2(at.unwrap_or_default());
                let _ = turn.cast::<IDCompositionVisual3>().and_then(|v| v.SetVisible(at.is_some()));
            }
        }
    }

    /// Puts a window on top of those already on its monitor, or above everything without one. `small` is how large it is
    /// when it will never be seen in its true size.
    pub fn add(&self, source: HWND, part: Option<RECT>, monitor: Option<usize>, small: Option<(f32, f32)>) -> Result<Card> {
        let layer = monitor.map_or(Some(&self.top), |m| self.layers.get(m).or(self.layers.first())).ok_or_else(Error::empty)?.clone();
        let miniature = self.maker.miniature(source, part, small)?;
        let device = self.maker.device();
        unsafe {
            let (holder, own, more, small) = (device.CreateVisual()?, device.CreateVisual()?, device.CreateVisual()?, device.CreateVisual()?);
            let rim = Box::new(Rim::new(device)?);
            for visual in [&own, &more, &small, &miniature.frame, &rim.visual] {
                on_top(&holder, visual)?;
            }
            on_top(&layer, &holder)?;
            let depth = (device.CreateEffectGroup()?, device.CreateMatrixTransform3D()?);
            depth.0.SetTransform3D(&depth.1)?;
            let casts = Cell::new(miniature.full());
            let shadows = Box::new(Shadows { own, casts, more, has_more: Cell::default(), small, small_casts: Cell::default(), shade: Cell::new((1.0, 0.0)) });
            Ok(Card { holder, shadows, miniature, rim, layer, depth, turned: Cell::new(false), badge: None })
        }
    }

    /// For a card that is on its way to the side, or comes from it, where it is of that size.
    pub fn refine(&self, card: &mut Card, source: HWND, part: Option<RECT>, size: (f32, f32)) -> Result<()> {
        self.maker.refine(&mut card.miniature, source, part, size)
    }

    /// Gives a card its icons, or others. They are not seen until [`Card::place_badge`] says where. It has to be raised
    /// after it.
    pub fn dress(&self, gfx: &Gfx, card: &mut Card, icons: &Pixels) -> Result<()> {
        let pixels: Vec<u32> = icons.data.as_chunks().0.iter().map(|p| u32::from_le_bytes(*p)).collect();
        let picture = gfx.still(self.maker.device(), (icons.width, icons.height), &pixels)?;
        let badge = match card.badge.take() {
            Some(badge) => badge,
            None => {
                let badge = unsafe { self.maker.device().CreateVisual()? };
                unsafe { badge.cast::<IDCompositionVisual3>()?.SetVisible(false)? };
                badge
            }
        };
        unsafe { badge.SetContent(&picture)? };
        card.badge = Some(badge);
        Ok(())
    }

    /// Puts a card that [`Sheet::clear`] took out on top of those already on a monitor, with the picture it had.
    pub fn put_back(&self, card: &mut Card, monitor: Option<usize>) {
        card.raise(monitor.map_or(Some(&self.top), |m| self.layers.get(m).or(self.layers.first())));
    }

    /// The same with a small one, on the picture of a space.
    pub fn put_back_small(&self, small: &Small, tile: usize) {
        if let Some(tile) = self.tiles.get(tile) {
            let _ = on_top(tile, &small.holder);
        }
    }

    /// Gives a card its shadow, or another one, made for a window of that size.
    pub fn cast(&self, gfx: &Gfx, card: &Card, size: (f32, f32), shadow: Option<&Cast>) -> Result<()> {
        unsafe {
            card.shadows.own.RemoveAllVisuals()?;
            card.shadows.more.RemoveAllVisuals()?;
        }
        card.shadows.has_more.set(false);
        card.shadows.casts.set(size);
        shadow.map_or(Ok(()), |shadow| self.maker.cast(gfx, &card.shadows.own, size, shadow))
    }

    /// Gives it the shadow it has at the side, where it is of that size, for it to arrive with it.
    pub fn cast_at_side(&self, gfx: &Gfx, card: &Card, size: (f32, f32), shadow: impl FnOnce() -> Cast) -> Result<()> {
        if card.shadows.small_casts.get().is_some() {
            return Ok(());
        }
        card.shadows.small_casts.set(Some(size));
        self.maker.cast(gfx, &card.shadows.small, size, &shadow())
    }

    /// Gives it the line it has at the side, where it is of that size and its corners have that curve.
    pub fn edge(&self, gfx: &Gfx, card: &Card, size: (f32, f32), round: f32, scale: f32) -> Result<()> {
        card.rim.make(gfx, self.maker.device(), size, round, scale)
    }

    /// Gives it what the window in use has over that shadow, or nothing where it is not known. It is not seen until
    /// [`Card::shade`] says so.
    pub fn cast_more(&self, gfx: &Gfx, card: &Card, more: Option<&Cast>) -> Result<()> {
        card.shadows.has_more.set(true);
        more.map_or(Ok(()), |more| self.maker.cast(gfx, &card.shadows.more, card.shadows.casts.get(), more))
    }

    /// Where the user holds it, above everything.
    pub fn lift(&self, card: &mut Card) {
        card.raise(Some(&self.top));
    }

    /// `r` is its place, from the corner of the picture of its space, and `shadow` that of the window in its true size,
    /// which comes with it.
    #[allow(clippy::too_many_arguments)]
    pub fn add_small(&self, gfx: &Gfx, source: HWND, part: Option<RECT>, tile: usize, r: RectF, round: f32, shadow: Option<((f32, f32), &Cast)>) -> Result<Small> {
        let tile = self.tiles.get(tile).ok_or_else(Error::empty)?;
        let miniature = self.maker.miniature(source, part, None)?;
        let holder = unsafe { self.maker.device().CreateVisual()? };
        let under = match shadow {
            Some((size, shadow)) => {
                let under = unsafe { self.maker.device().CreateVisual()? };
                self.maker.cast(gfx, &under, size, shadow)?;
                on_top(&holder, &under)?;
                Some((under, size))
            }
            None => None,
        };
        on_top(&holder, &miniature.frame)?;
        on_top(tile, &holder)?;
        let small = Small { holder, miniature, under };
        small.place(&r, round);
        Ok(small)
    }

    /// Where the picture of a space is, or nowhere, and the corner its windows are counted from.
    pub fn place_tile(&self, tile: usize, place: Option<(RectF, (f32, f32))>) {
        let Some(tile) = self.tiles.get(tile) else { return };
        unsafe {
            if let Some((r, (x, y))) = place {
                let _ = tile.SetClip2(&RectF { left: r.left - x, top: r.top - y, right: r.right - x, bottom: r.bottom - y });
                let _ = tile.SetOffsetX2(x);
                let _ = tile.SetOffsetY2(y);
            }
            let _ = tile.cast::<IDCompositionVisual3>().and_then(|v| v.SetVisible(place.is_some()));
        }
    }

    /// The line around a window that is seen at `r`, or none.
    pub fn surround(&self, gfx: &Gfx, window: Option<(RectF, Look)>, opacity: f32) {
        self.ring.place(gfx, self.maker.device(), window, opacity);
    }

    /// Where what is drawn goes, when it is not as large as all the rest, and how much of it is seen.
    pub fn place_drawn(&self, (x, y): (f32, f32), opacity: f32) {
        let place = || -> Result<()> {
            unsafe {
                self.drawn.SetOffsetX2(x)?;
                self.drawn.SetOffsetY2(y)?;
                self.drawn.cast::<IDCompositionVisual3>()?.SetOpacity2(opacity)
            }
        };
        let _ = place();
    }

    /// Everything as one, to a side.
    pub fn slide(&self, x: f32) {
        let _ = unsafe { self.root.SetOffsetX2(x) };
    }

    /// Puts what is drawn over the windows, as the row of spaces is when they go by under it, or under them as always. It has to
    /// have been made to be under them.
    pub fn draw_over(&self, windows: bool) {
        let Some((back, _)) = self.backs.last() else { return };
        unsafe {
            // It is in one of them.
            let _ = self.root.RemoveVisual(&self.drawn);
            let _ = self.world.RemoveVisual(&self.drawn);
            let _ = if windows { self.root.AddVisual(&self.drawn, true, &self.world) } else { self.world.AddVisual(&self.drawn, true, back) };
        }
    }

    /// The same with the desktop and the windows, and not with the row of spaces.
    pub fn fade_windows(&self, opacity: f32) {
        let _ = unsafe { self.world.cast::<IDCompositionVisual3>().and_then(|v| v.SetOpacity2(opacity)) };
    }

    /// Everything as one, to let what is behind be seen.
    pub fn fade(&self, opacity: f32) {
        let _ = unsafe { self.root.cast::<IDCompositionVisual3>().and_then(|v| v.SetOpacity2(opacity)) };
    }

    pub fn commit(&self) {
        if let Err(e) = unsafe { self.maker.device().Commit() } {
            rustwin_core::log!("sheet: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shadow_of_the_side_comes_at_the_end_of_the_way() {
        // Resting there, and with the mouse over it.
        assert_eq!(share_of_side(1.0, 1.0), 1.0);
        assert!(share_of_side(1.06, 0.5) > 0.999);
        // In its place, and while it is still large.
        assert_eq!((share_of_side(6.0, 0.0), share_of_side(3.0, 0.6), share_of_side(1.0, 0.0)), (0.0, 0.0, 0.0));
        let way: Vec<f32> = (0..=20).map(|i| share_of_side(3.0 - i as f32 * 0.1, 0.6 + i as f32 * 0.02)).collect();
        assert!(way.windows(2).all(|w| w[1] >= w[0] && w[1] - w[0] < 0.12), "{way:?}");
    }

    #[test]
    fn a_turned_picture_is_larger_on_the_side_that_is_near() {
        let r = RectF { left: 100.0, top: 200.0, right: 260.0, bottom: 300.0 };
        let at = |turn: f32, x: f32, y: f32| {
            let m = turned((1600.0, 1000.0), &r, turn);
            let w = x * m.m14 + y * m.m24 + m.m44;
            ((x * m.m11 + y * m.m21 + m.m41) / w, (x * m.m12 + y * m.m22 + m.m42) / w)
        };
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.02 && (a.1 - b.1).abs() < 0.02;
        // Straight, it is where it has to be.
        assert!(near(at(0.0, 0.0, 0.0), (100.0, 200.0)) && near(at(0.0, 1600.0, 1000.0), (260.0, 300.0)));
        // Turned, its middle does not move and its left side is the tall one.
        assert!(near(at(1.0, 800.0, 500.0), (180.0, 250.0)));
        let tall = |x| at(1.0, x, 1000.0).1 - at(1.0, x, 0.0).1;
        assert!(tall(0.0) > 105.0 && tall(1600.0) < 95.0, "{} {}", tall(0.0), tall(1600.0));
        assert!(at(1.0, 1600.0, 0.0).0 < 260.0 && at(1.0, 0.0, 0.0).0 > 95.0);
    }
}
