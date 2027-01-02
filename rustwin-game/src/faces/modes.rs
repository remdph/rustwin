//! The performance modes, those of the Monitor, without leaving the game.

use super::{Big, nth, paragraph, tiles};
use crate::board;
use crate::card::Face;
use crate::host;
use rustwin_core::i18n::{fill, tr};
use rustwin_core::modes::{self, Mode, State};
use rustwin_core::process;
use rustwin_core::rows::Rows;
use rustwin_core::ui::id;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::channel;
use std::time::Duration;

#[derive(Default)]
struct Inside {
    /// Nothing until somebody answers.
    state: RefCell<Option<Option<State>>>,
    /// One that has been asked for, and is on its way.
    wanted: Cell<Option<Mode>>,
    trouble: RefCell<String>,
    asking: Cell<bool>,
}

pub struct Modes(Rc<Inside>);

fn look(inside: &Rc<Inside>) {
    if inside.asking.replace(true) {
        return;
    }
    let inside = inside.clone();
    host::work(modes::state, move |state| {
        inside.asking.set(false);
        // What was known before is not undone by one that does not answer once.
        let known = inside.state.borrow().as_ref().is_some_and(Option::is_some);
        if (state.is_some() || !known) && inside.wanted.get().is_none() {
            inside.state.replace(Some(state));
        }
    });
}

fn switch(inside: &Rc<Inside>, mode: Mode) {
    if inside.wanted.replace(Some(mode)).is_some() {
        return;
    }
    inside.trouble.take();
    let inside = inside.clone();
    host::work(
        move || modes::switch(mode),
        move |done| {
            inside.wanted.set(None);
            match done {
                Ok(state) => drop(inside.state.replace(Some(Some(state)))),
                Err(e) => drop(inside.trouble.replace(e)),
            }
        },
    );
}

/// Windows asks the user, and the bar waits behind.
fn allow(inside: &Rc<Inside>, then: Option<Mode>) {
    let Some(board) = board::current() else { return };
    board.ask(true);
    let inside = inside.clone();
    host::work(modes::ask_permission, move |allowed| {
        if let Some(board) = board::current() {
            board.ask(false);
        }
        if allowed {
            look(&inside);
            if let Some(mode) = then {
                switch(&inside, mode);
            }
        }
    });
}

/// What the mode in use is doing.
fn doing(state: &State) -> String {
    let mut all = Vec::new();
    if state.mode == Mode::Gaming && state.game.is_empty() {
        all.push(tr("Waiting for a game", "Esperando a un juego").to_owned());
    }
    match state.asleep.len() {
        0 => {}
        1 => all.push(tr("1 application asleep", "1 aplicación dormida").to_owned()),
        many => all.push(fill(tr("{} applications asleep", "{} aplicaciones dormidas"), &[&many.to_string()])),
    }
    if state.freed > 100 << 20 {
        all.push(fill(tr("{} free", "{} libres"), &[&host::gigabytes(state.freed)]));
    }
    all.join(" · ")
}

impl Modes {
    pub fn new() -> Self {
        let inside = Rc::<Inside>::default();
        // It nearly always answers at once, and then the card comes as it is.
        let (tell, answer) = channel();
        std::thread::spawn(move || tell.send(modes::state()));
        match answer.recv_timeout(Duration::from_millis(70)) {
            Ok(state) => drop(inside.state.replace(Some(state))),
            Err(_) => look(&inside),
        }
        Self(inside)
    }
}

impl Face for Modes {
    fn draw(&self, p: &mut Rows) {
        let inside = &self.0;
        let known = inside.state.borrow().clone();
        let missing = known == Some(None);
        let state = known.flatten().unwrap_or_default();
        p.title(tr("Performance mode", "Modo de rendimiento"));
        p.space(2.0);
        let now = inside.wanted.get().unwrap_or(state.mode);
        tiles(p, 3, 72.0, |p, i, r| {
            let mode = Mode::ALL[i];
            let big = Big { glyph: mode.glyph(), name: mode.title(), detail: "", chosen: mode == now, color: None, can: true };
            if big.draw(p, nth("mode", i), r).clicked && mode != now {
                if missing { allow(inside, Some(mode)) } else { switch(inside, mode) }
            }
        });
        p.space(8.0);
        paragraph(p, now.about());
        let doing = doing(&state);
        if !doing.is_empty() {
            p.note(&doing);
        }
        let trouble = inside.trouble.borrow().clone();
        if !trouble.is_empty() {
            paragraph(p, &trouble);
        }
        if missing {
            paragraph(p, tr("Changing it needs your permission, only once. Windows will ask for it.", "Para cambiarlo hace falta tu permiso, una sola vez. Windows te lo pedirá."));
            if p.buttons(id("allow"), &[(tr("Allow", "Dar permiso"), true)]).is_some() {
                allow(inside, None);
            }
        } else if p.buttons(id("more"), &[(tr("Choose what each one does", "Elegir qué hace cada uno"), false)]).is_some() {
            host::soon(|| {
                if let Some(board) = board::current() {
                    board.close(false);
                }
                let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(windows::Win32::UI::WindowsAndMessaging::ASFW_ANY) };
                if let Some(monitor) = process::component(process::MONITOR)
                    && let Err(e) = process::spawn(&monitor, "tuning")
                {
                    rustwin_core::log!("monitor: {e}");
                }
            });
        }
    }

    fn tick(&self, count: u32) -> bool {
        if count.is_multiple_of(8) {
            look(&self.0);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_it_does_is_said_in_a_line() {
        assert_eq!(doing(&State::default()), "");
        let gaming = State { mode: Mode::Gaming, asleep: vec!["a".into(), "b".into()], freed: 3 << 30, ..State::default() };
        let text = doing(&gaming);
        assert!(text.contains("2 ") && text.contains("3.0 GB") && text.matches('·').count() == 2, "{text}");
        assert!(!doing(&State { game: "Hades".into(), ..gaming }).contains(tr("Waiting for a game", "Esperando a un juego")));
    }
}
