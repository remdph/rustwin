//! The fine light line at the edge of the windows that wait at the side. They have nothing behind them, and a dark one
//! over another dark one would be lost.

use rustwin_core::gfx::Gfx;
use rustwin_core::miniature::placed;
use std::cell::Cell;
use windows::Win32::Graphics::DirectComposition::*;
use windows::core::{Interface, Result};

/// In device-independent pixels, and the least of it in those of the screen: with less it would not be seen.
const THICK: f32 = 0.34;
const LEAST: f32 = 0.5;
/// How much of it is seen. What is thinner than a pixel is seen less.
const LIGHT: f32 = 0.55;
/// Clear pixels around the picture, for its edge to be soft when it is turned.
const CLEAR: f32 = 1.0;

/// It goes over the picture of the window, and turns with it.
pub struct Rim {
    pub visual: IDCompositionVisual2,
    /// The size of the picture that it was made for.
    size: Cell<Option<(f32, f32)>>,
}

/// How much of the line there is in a pixel, counted from the corner of a window of that size.
fn covers((x, y): (f32, f32), (w, h): (f32, f32), round: f32, thick: f32) -> f32 {
    let round = round.min(w / 2.0).min(h / 2.0);
    let (across, down) = ((x - w / 2.0).abs() - w / 2.0 + round, (y - h / 2.0).abs() - h / 2.0 + round);
    // How far out of the window it is. Inside, it is less than nothing.
    let out = across.max(0.0).hypot(down.max(0.0)) + across.max(down).min(0.0) - round;
    (0.5 - out).clamp(0.0, 1.0) * (out + thick + 0.5).clamp(0.0, 1.0)
}

/// White, already multiplied by how much of it is seen.
fn pixels((wide, tall): (u32, u32), size: (f32, f32), round: f32, thick: f32) -> Vec<u32> {
    let at = |i: u32| i as f32 + 0.5 - CLEAR;
    let pixel = |i: u32| (covers((at(i % wide), at(i / wide)), size, round, thick) * LIGHT * 255.0).round() as u32 * 0x0101_0101;
    (0..wide * tall).map(pixel).collect()
}

impl Rim {
    pub fn new(device: &IDCompositionDesktopDevice) -> Result<Self> {
        unsafe {
            let visual = device.CreateVisual()?;
            visual.SetBorderMode(DCOMPOSITION_BORDER_MODE_SOFT)?;
            visual.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)?;
            Ok(Self { visual, size: Cell::default() })
        }
    }

    /// Makes it for a picture that is of that size at the side, if it is not made yet.
    pub fn make(&self, gfx: &Gfx, device: &IDCompositionDesktopDevice, size: (f32, f32), round: f32, scale: f32) -> Result<()> {
        if self.size.get().is_some() {
            return Ok(());
        }
        let whole = ((size.0 + 2.0 * CLEAR).ceil() as u32, (size.1 + 2.0 * CLEAR).ceil() as u32);
        let drawn = gfx.still(device, whole, &pixels(whole, size, round, (THICK * scale).max(LEAST)))?;
        unsafe { self.visual.SetContent(&drawn)? };
        self.size.set(Some(size));
        Ok(())
    }

    /// For a picture that is seen of that size now. `share` says how much it is as at the side, from how many times larger
    /// it is.
    pub fn place(&self, now: (f32, f32), share: impl FnOnce(f32) -> f32) -> Result<()> {
        let Some((w, h)) = self.size.get() else { return Ok(()) };
        let (across, down) = (now.0 / w, now.1 / h);
        unsafe {
            self.visual.SetTransform2(&placed(across, down, (-CLEAR * across, -CLEAR * down)))?;
            self.visual.cast::<IDCompositionVisual3>()?.SetOpacity2(share(across))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_is_inside_the_window_and_as_thick_everywhere() {
        let (size, round, thick) = ((200.0, 120.0), 9.0, 1.5);
        let along = |from: (f32, f32), step: (f32, f32)| (0..400).map(|i| covers((from.0 + step.0 * i as f32 * 0.1, from.1 + step.1 * i as f32 * 0.1), size, round, thick) * 0.1).sum::<f32>();
        // From out of it to its middle, by each side.
        for (from, step) in [((-10.0, 60.0), (1.0, 0.0)), ((210.0, 60.0), (-1.0, 0.0)), ((100.0, -10.0), (0.0, 1.0)), ((100.0, 130.0), (0.0, -1.0))] {
            assert!((along(from, step) - thick).abs() < 0.1, "{from:?}: {}", along(from, step));
        }
        // Also when it is thinner than a pixel.
        let fine: f32 = (0..20).map(|i| covers((i as f32 - 4.5, 60.0), size, round, LEAST)).sum();
        assert!((fine - LEAST).abs() < 0.01, "{fine}");
        // By a corner it is the same line, with its curve.
        let d = std::f32::consts::FRAC_1_SQRT_2;
        assert!((along((-5.0, -5.0), (d, d)) - thick).abs() < 0.1);
        assert_eq!((covers((0.5, 0.5), size, round, thick), covers((100.0, 60.0), size, round, thick), covers((-1.5, 60.0), size, round, thick)), (0.0, 0.0, 0.0));
    }

    #[test]
    fn nothing_of_it_touches_the_edge_of_its_picture() {
        let whole = (202u32, 122u32);
        let all = pixels(whole, (200.0, 120.0), 9.0, 1.0);
        let at = |x: u32, y: u32| all[(y * whole.0 + x) as usize];
        assert!((0..whole.0).all(|x| at(x, 0) == 0 && at(x, whole.1 - 1) == 0) && (0..whole.1).all(|y| at(0, y) == 0 && at(whole.0 - 1, y) == 0));
        // Next to it, all of the line.
        assert_eq!(at(100, 1) >> 24, (LIGHT * 255.0).round() as u32);
        assert_eq!(at(100, 1) & 0xff, at(100, 1) >> 24);
    }
}
