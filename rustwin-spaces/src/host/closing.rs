//! Windows that the user closes at the side, without bringing them.
//!
//! Their program may have something to ask first, such as whether to save. Nobody would see the question there, so a window
//! that asks, or that is still open after a while, comes to the middle.

use super::*;
use crate::side::Act;

const LOOKS: u32 = 120;
/// What a program may take to close a window. Most of them do it at once, and some ask inside the window itself, which
/// cannot be known from here.
const PATIENCE: Duration = Duration::from_secs(2);

pub(super) struct Closing {
    id: Id,
    since: Instant,
    /// What it had over it before: some windows always have a palette.
    over: isize,
}

/// How a window is a moment after it was told to close.
struct How {
    open: bool,
    /// It has something new over it, or it waits for a dialog.
    asks: bool,
    /// It does not answer to anybody.
    hung: bool,
    /// The user has brought it, or it is in another space.
    elsewhere: bool,
}

#[derive(Debug, PartialEq)]
enum Next {
    Wait,
    Gone,
    /// It goes on at the side.
    Stays,
    Bring,
}

fn next(how: &How, age: Duration) -> Next {
    match () {
        _ if !how.open => Next::Gone,
        _ if how.elsewhere => Next::Stays,
        _ if how.asks => Next::Bring,
        _ if age < PATIENCE => Next::Wait,
        _ if how.hung => Next::Stays,
        _ => Next::Bring,
    }
}

/// What a window has over it that asks something.
fn over(window: HWND) -> isize {
    let popup = unsafe { GetLastActivePopup(window) };
    if popup != window && unsafe { IsWindowVisible(popup) }.as_bool() { id(popup) } else { 0 }
}

impl Host {
    pub(super) fn close_from_side(&self, own: Id) {
        let window = hwnd(own);
        self.closing.borrow_mut().retain(|c| c.id != own);
        self.closing.borrow_mut().push(Closing { id: own, since: Instant::now(), over: over(window) });
        tasks::ask_to_close(window);
        unsafe { SetTimer(Some(self.hwnd), TIMER_CLOSING, LOOKS, None) };
    }

    pub(super) fn look_at_closing(&self) {
        // While windows change places nobody can be brought.
        if !self.stage.mode.get().takes_turns() {
            unsafe { SetTimer(Some(self.hwnd), TIMER_CLOSING, LOOKS, None) };
            return;
        }
        let mut brought = None;
        for closing in self.closing.take() {
            let window = hwnd(closing.id);
            let over = over(window);
            let how = How {
                // Some go on without a window, in the bar.
                open: unsafe { IsWindow(Some(window)) }.as_bool() && is_application(window),
                asks: !unsafe { IsWindowEnabled(window) }.as_bool() || over != 0 && over != closing.over,
                hung: unsafe { IsHungAppWindow(window) }.as_bool(),
                elsewhere: !self.turns.poses.borrow().contains_key(&closing.id),
            };
            match next(&how, closing.since.elapsed()) {
                Next::Wait => self.closing.borrow_mut().push(closing),
                Next::Gone => self.look_soon(),
                Next::Stays => self.show_at_side(closing.id),
                Next::Bring => {
                    self.show_at_side(closing.id);
                    brought = Some(closing.id);
                }
            }
        }
        if let Some(id) = brought {
            self.act(Act::Bring(id));
        }
        if !self.closing.borrow().is_empty() {
            unsafe { SetTimer(Some(self.hwnd), TIMER_CLOSING, LOOKS, None) };
        }
    }

    fn show_at_side(&self, id: Id) {
        self.turns.sides.borrow().iter().for_each(|side| side.close(id, false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPEN: How = How { open: true, asks: false, hung: false, elsewhere: false };
    const SOON: Duration = Duration::from_millis(150);

    #[test]
    fn a_window_that_closes_is_not_seen_again() {
        assert_eq!(next(&OPEN, SOON), Next::Wait);
        assert_eq!(next(&How { open: false, ..OPEN }, SOON), Next::Gone);
    }

    #[test]
    fn one_that_asks_comes_to_the_middle() {
        assert_eq!(next(&How { asks: true, ..OPEN }, SOON), Next::Bring);
        // It asks inside the window.
        assert_eq!(next(&OPEN, PATIENCE), Next::Bring);
    }

    #[test]
    fn one_that_does_not_answer_or_was_brought_stays_as_it_is() {
        assert_eq!(next(&How { hung: true, ..OPEN }, PATIENCE), Next::Stays);
        assert_eq!(next(&How { elsewhere: true, asks: true, ..OPEN }, SOON), Next::Stays);
    }
}
