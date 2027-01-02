//! The modes of the computer, for who lets the user choose one: the Monitor and the game bar.
//!
//! Who carries them out is the supervisor of the Monitor, which runs as administrator, and is talked to through a pipe that
//! only this user can open. To the Monitor it listens about everything. To any other program, only about what is here: how
//! it goes, changing to one of the three modes as the user left them in the Monitor, and the frames of a game. Nothing that
//! a program could not do by pressing the buttons of the Monitor.

use crate::i18n::tr;
use crate::process;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use windows::Win32::System::Pipes::WaitNamedPipeW;
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::core::HSTRING;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// As Windows does it.
    #[default]
    Normal,
    Performance,
    Gaming,
}

impl Mode {
    pub const ALL: [Self; 3] = [Self::Normal, Self::Performance, Self::Gaming];

    pub fn title(self) -> &'static str {
        match self {
            Self::Normal => tr("Normal", "Normal"),
            Self::Performance => tr("Performance", "Performance"),
            Self::Gaming => "Ultra Gaming",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Self::Normal => tr("Windows shares the computer out on its own.", "Windows reparte el equipo a su manera."),
            Self::Performance => tr("All the power for what you use. What only waits in the background goes slower.", "Toda la potencia para lo que usas. Lo que solo espera de fondo va más lento."),
            Self::Gaming => tr("The game and the voice chat go first. While you play, the rest sleeps.", "El juego y el chat de voz van primero. Mientras juegas, lo demás duerme."),
        }
    }

    pub fn glyph(self) -> char {
        match self {
            Self::Normal => '\u{E9E9}',
            Self::Performance => '\u{EC4A}',
            Self::Gaming => '\u{E7FC}',
        }
    }
}

/// What of the mode in use is shown to the user.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct State {
    pub mode: Mode,
    /// The game that is being played, if there is one.
    pub game: String,
    /// The applications that sleep.
    pub asleep: Vec<String>,
    /// Bytes that they were using.
    pub freed: u64,
    /// Services that have stopped.
    pub services: Vec<String>,
}

/// What anybody can ask for.
#[derive(Serialize)]
#[serde(rename_all = "lowercase", tag = "do")]
enum Request {
    Report,
    Switch { mode: Mode },
    Frames { pid: u32 },
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Answer {
    trouble: String,
    report: Option<State>,
    frames: Option<u64>,
}

const NAME: &str = if cfg!(debug_assertions) { "RustWin Dev" } else { "RustWin" };

/// Where it listens, in this session.
pub fn pipe() -> HSTRING {
    let mut session = 0;
    let _ = unsafe { ProcessIdToSessionId(std::process::id(), &mut session) };
    HSTRING::from(format!(r"\\.\pipe\{NAME}.Supervisor.{session}"))
}

/// Asks it for something. It may take a while: not for the thread of a window.
pub fn send<A: DeserializeOwned>(request: &impl Serialize) -> std::io::Result<A> {
    let name = pipe();
    // Another may be talking with it.
    let _ = unsafe { WaitNamedPipeW(&name, 500) };
    let mut pipe = std::fs::OpenOptions::new().read(true).write(true).open(name.to_string_lossy())?;
    pipe.write_all((serde_json::to_string(request)? + "\n").as_bytes())?;
    let mut line = String::new();
    BufReader::new(pipe).read_line(&mut line)?;
    Ok(serde_json::from_str(&line)?)
}

/// How it goes. `None` when there is no supervisor, or it is one of before that does not listen to this.
pub fn state() -> Option<State> {
    send::<Answer>(&Request::Report).ok()?.report
}

pub fn switch(mode: Mode) -> Result<State, String> {
    let answer: Answer = send(&Request::Switch { mode }).map_err(|e| e.to_string())?;
    answer.report.filter(|_| answer.trouble.is_empty()).ok_or(answer.trouble)
}

/// The frames of a program that only an administrator can ask about, since it began.
pub fn frames(pid: u32) -> Option<u64> {
    send::<Answer>(&Request::Frames { pid }).ok()?.frames
}

/// Makes the Monitor install its supervisor, once Windows has asked the user.
pub const INSTALL: &str = "--install-supervisor";

/// Asks the user for permission, and waits. Returns whether there is a supervisor that listens after it.
pub fn ask_permission() -> bool {
    let asked = process::component(process::MONITOR).is_some_and(|m| process::run_as_administrator_and_wait(&m.to_string_lossy(), INSTALL));
    // It takes a moment to open its door.
    asked && (0..30).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(100));
        state().is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_asked_for_is_what_the_supervisor_reads() {
        let text = |r: &Request| serde_json::to_string(r).unwrap();
        assert_eq!(text(&Request::Switch { mode: Mode::Gaming }), r#"{"do":"switch","mode":"gaming"}"#);
        assert_eq!((text(&Request::Report), text(&Request::Frames { pid: 7 })), (r#"{"do":"report"}"#.into(), r#"{"do":"frames","pid":7}"#.into()));
        // It says more than what is needed here.
        let answer: Answer = serde_json::from_str(r#"{"trouble":"","report":{"mode":"performance","processes":3,"plan":true,"asleep":["a.exe"]},"starters":null}"#).unwrap();
        assert_eq!(answer.report.unwrap(), State { mode: Mode::Performance, asleep: vec!["a.exe".into()], ..State::default() });
    }
}
