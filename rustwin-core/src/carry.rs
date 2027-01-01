//! An application on its way from the launcher to the dock, in the hand of the user.
//!
//! RustWin Search shows it under the pointer and tells the dock where it is; the dock opens a gap for it. When it is let
//! go there, the dock answers where exactly its icon goes, and the picture flies to that place.

use crate::ipc;
use crate::win::{height, lparam_from, point_from, width};
use std::sync::OnceLock;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW;
use windows::core::w;

/// To the dock, from RustWin Search.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// Something has been taken. It is seen in this window.
    Begins(HWND),
    /// Where the pointer is, on screen.
    Moves(POINT),
    /// It has arrived at the place that the dock gave, which now shows the icon itself.
    Lands,
    /// It has been let go somewhere else.
    Ends,
}

pub fn message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RustWin.Dock.Carry")) })
}

impl Step {
    pub fn tell(self) -> bool {
        let (w, l) = self.pack();
        ipc::post(ipc::DOCK_CLASS, message(), w, l)
    }

    fn pack(self) -> (WPARAM, LPARAM) {
        match self {
            Self::Begins(window) => (WPARAM(1), LPARAM(window.0 as isize)),
            Self::Moves(p) => (WPARAM(2), lparam_from(p.x, p.y)),
            Self::Lands => (WPARAM(3), LPARAM(0)),
            Self::Ends => (WPARAM(4), LPARAM(0)),
        }
    }

    pub fn unpack(w: WPARAM, l: LPARAM) -> Option<Self> {
        Some(match w.0 {
            1 => Self::Begins(HWND(l.0 as *mut _)),
            2 => Self::Moves(point_from(l)),
            3 => Self::Lands,
            4 => Self::Ends,
            _ => return None,
        })
    }
}

/// Where the icon goes in the dock: its centre on screen and its side, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub x: i32,
    pub y: i32,
    pub side: u16,
}

impl Slot {
    /// As the answer to a message, where zero is that there is none.
    pub fn pack(self) -> LRESULT {
        LRESULT((self.side as isize) << 32 | (self.y as i16 as u16 as isize) << 16 | self.x as i16 as u16 as isize)
    }

    pub fn unpack(answer: usize) -> Option<Self> {
        let side = (answer >> 32) as u16;
        (side > 0).then_some(Self { x: answer as i16 as i32, y: (answer >> 16) as i16 as i32, side })
    }
}

/// Whether what is held there is for the dock: over it or a little above, and down to the edge of the screen.
pub fn reaches(dock: &RECT, p: POINT) -> bool {
    let (w, h) = (width(dock), height(dock));
    let aside = h.min(w) / 2;
    (dock.left - aside..dock.right + aside).contains(&p.x) && (dock.top - h * 2 / 5..dock.bottom + h).contains(&p.y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_arrives_as_it_was_sent() {
        for step in [Step::Begins(HWND(0x1234 as *mut _)), Step::Moves(POINT { x: -1200, y: 1071 }), Step::Lands, Step::Ends] {
            let (w, l) = step.pack();
            assert_eq!(Step::unpack(w, l), Some(step));
        }
        // On a monitor at the left of the main one, or above it, they are negative.
        for slot in [Slot { x: 900, y: 1040, side: 30 }, Slot { x: -640, y: -12, side: 60 }] {
            assert_eq!(Slot::unpack(slot.pack().0 as usize), Some(slot));
        }
        assert_eq!(Slot::unpack(0), None);
    }

    #[test]
    fn the_dock_takes_what_is_near_it() {
        let dock = RECT { left: 500, top: 1010, right: 1400, bottom: 1070 };
        let at = |x, y| reaches(&dock, POINT { x, y });
        assert!(at(900, 1040) && at(900, 1079) && at(480, 1040) && at(900, 990));
        assert!(!at(900, 900) && !at(300, 1040) && !at(1500, 1040));
    }
}
