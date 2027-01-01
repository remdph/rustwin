//! A line around a window, put together by the graphics card.

use rustwin_core::gfx::{Gfx, RectF};
use rustwin_core::miniature::{on_top, placed};
use rustwin_core::theme::Color;
use std::cell::Cell;
use windows::Win32::Graphics::DirectComposition::*;
use windows::core::{Interface, Result};

/// The line around the window that is chosen. It goes over the windows and their shadows, and always has the same
/// thickness: four corners with their curve, and four sides that stretch.
pub struct Ring {
    holder: IDCompositionVisual2,
    corners: [IDCompositionVisual2; 4],
    sides: [IDCompositionVisual2; 4],
    /// What the corners were made for.
    look: Cell<Option<Look>>,
}

/// How the line around a window is.
#[derive(Clone, Copy, PartialEq)]
pub struct Look {
    /// Of the corners of the window, as it is seen.
    pub radius: f32,
    /// In whole pixels.
    pub thick: f32,
    pub color: Color,
}

/// Pixels of the line that are over the window, so that nothing is seen between them.
const OVER: f32 = 2.0;

impl Look {
    fn outer(&self) -> f32 {
        (self.radius - OVER).max(0.0) + self.thick
    }

    /// Side of the squares of the corners.
    fn side(&self) -> u32 {
        self.outer().ceil() as u32
    }

    /// How much of the line there is in a pixel of the top left corner.
    fn covers(&self, x: u32, y: u32) -> f32 {
        let outer = self.outer();
        let away = |at: u32| (outer - at as f32 - 0.5).max(0.0);
        let far = away(x).hypot(away(y));
        let inner = outer - self.thick;
        let inside = if inner > 0.0 { (far - inner + 0.5).clamp(0.0, 1.0) } else { 1.0 };
        (outer - far + 0.5).clamp(0.0, 1.0) * inside
    }

    fn pixel(&self, much: f32) -> u32 {
        let c = self.color;
        let byte = |v: f32| (v * c.a * much * 255.0).round() as u32;
        byte(1.0) << 24 | byte(c.r) << 16 | byte(c.g) << 8 | byte(c.b)
    }

    /// The four corners, from the top left one and clockwise.
    fn corners(&self) -> [Vec<u32>; 4] {
        let side = self.side();
        let last = side - 1;
        [(false, false), (true, false), (true, true), (false, true)].map(|(right, below)| {
            let turned = |at: u32, turn: bool| if turn { last - at } else { at };
            (0..side * side).map(|i| self.pixel(self.covers(turned(i % side, right), turned(i / side, below)))).collect()
        })
    }
}

impl Ring {
    pub fn new(device: &IDCompositionDesktopDevice) -> Result<Self> {
        unsafe {
            let four = || -> Result<[IDCompositionVisual2; 4]> {
                Ok([device.CreateVisual()?, device.CreateVisual()?, device.CreateVisual()?, device.CreateVisual()?])
            };
            let ring = Self { holder: device.CreateVisual()?, corners: four()?, sides: four()?, look: Cell::default() };
            for visual in ring.sides.iter().chain(&ring.corners) {
                on_top(&ring.holder, visual)?;
            }
            Ok(ring)
        }
    }

    pub fn visual(&self) -> &IDCompositionVisual2 {
        &self.holder
    }

    /// Around a window that is seen at `r`, or nowhere.
    pub fn place(&self, gfx: &Gfx, device: &IDCompositionDesktopDevice, window: Option<(RectF, Look)>, opacity: f32) {
        let place = || -> Result<()> {
            let holder: IDCompositionVisual3 = self.holder.cast()?;
            unsafe { holder.SetVisible(window.is_some())? };
            let Some((r, look)) = window else { return Ok(()) };
            let side = look.side();
            if self.look.replace(None) != Some(look) {
                for (visual, pixels) in self.corners.iter().zip(look.corners()) {
                    unsafe { visual.SetContent(&gfx.still(device, (side, side), &pixels)?)? };
                }
                let plain = gfx.still(device, (4, 4), &[look.pixel(1.0); 16])?;
                for visual in &self.sides {
                    unsafe { visual.SetContent(&plain)? };
                }
            }
            self.look.set(Some(look));
            let (thick, out, side) = (look.thick, look.thick - OVER, side as f32);
            let (left, top, right, bottom) = (r.left.round() - out, r.top.round() - out, r.right.round() + out, r.bottom.round() + out);
            unsafe {
                holder.SetOpacity2(opacity)?;
                for (visual, (x, y)) in self.corners.iter().zip([(left, top), (right - side, top), (right - side, bottom - side), (left, bottom - side)]) {
                    visual.SetOffsetX2(x)?;
                    visual.SetOffsetY2(y)?;
                }
                let (across, down) = ((right - left - 2.0 * side).max(0.0), (bottom - top - 2.0 * side).max(0.0));
                for (visual, (x, y, w, h)) in self.sides.iter().zip([
                    (left + side, top, across, thick),
                    (left + side, bottom - thick, across, thick),
                    (left, top + side, thick, down),
                    (right - thick, top + side, thick, down),
                ]) {
                    visual.SetTransform2(&placed(w / 4.0, h / 4.0, (x, y)))?;
                }
            }
            Ok(())
        };
        if let Err(e) = place() {
            rustwin_core::log!("line around a window: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_has_the_same_thickness_everywhere() {
        for radius in [0.0, 3.4, 7.6, 12.0] {
            let look = Look { radius, thick: 4.0, color: Color::rgb(255, 255, 255) };
            let side = look.side();
            // Along the last row and the last column it is a straight line.
            let along: f32 = (0..side).map(|i| look.covers(side - 1, i)).sum();
            let down: f32 = (0..side).map(|i| look.covers(i, side - 1)).sum();
            assert!((along - 4.0).abs() < 0.3 && (along - down).abs() < 0.001, "{radius}: {along} {down}");
            // And across the curve, going from its centre at forty-five degrees.
            let outer = look.outer();
            let steps = 400;
            let across: f32 = (0..steps)
                .map(|i| {
                    let far = i as f32 / steps as f32 * (outer + 2.0);
                    let at = outer - far * std::f32::consts::FRAC_1_SQRT_2;
                    if at < 0.0 { 0.0 } else { look.covers(at as u32, at as u32) * (outer + 2.0) / steps as f32 }
                })
                .sum();
            assert!((across - 4.0).abs() < 0.9, "{radius}: {across}");
            let corners = look.corners();
            assert_eq!(corners[0][1], corners[1][side as usize - 2]);
            assert_eq!(corners[0][side as usize], corners[3][(side * (side - 2)) as usize]);
        }
    }
}
