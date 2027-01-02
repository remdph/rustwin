//! How many frames a second a program draws.
//!
//! Windows keeps the count of what each program presents, whatever it draws with, and tells it to who may ask about that
//! program. So nothing goes into the game, which those who look after cheats would not like, and nobody has to be an
//! administrator, which is what following each frame takes.
//!
//! About a game that runs as administrator a normal program cannot ask. The supervisor can: see [`crate::modes`].

use super::pieces::{adapters, query};
use crate::win::Handle;
use std::time::Instant;
use windows::Win32::Foundation::LUID;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_INFORMATION};

/// The most screens that a card has.
const SCREENS: u32 = 8;

/// The count of a program that this one may ask about.
pub struct Count {
    program: Handle,
    /// The cards it may draw with.
    cards: Vec<LUID>,
}

impl Count {
    pub fn of(pid: u32) -> Option<Self> {
        let program = unsafe { OpenProcess(PROCESS_QUERY_INFORMATION, false, pid) }.map(Handle).ok()?;
        Some(Self { program, cards: adapters() })
    }

    /// Frames since it began, in every screen. `None` once it has ended.
    pub fn now(&self) -> Option<u64> {
        // The first number is that of the frames, both copied and given to the screen.
        let each = self.cards.iter().flat_map(|card| (0..SCREENS).filter_map(|screen| Some(query(*card, self.program.0, screen)?[0] as u64)));
        each.reduce(|a, b| a + b)
    }
}

/// From a count that only grows, how many a second.
#[derive(Default)]
pub struct Rate(Option<(u64, Instant)>);

impl Rate {
    /// Since the last time. Nothing the first one.
    pub fn since(&mut self, now: u64, at: Instant) -> Option<f32> {
        let (before, since) = self.0.replace((now, at))?;
        let elapsed = at.duration_since(since).as_secs_f32();
        // It counts again from the beginning when the screen changes.
        (elapsed > 0.01 && now >= before).then(|| (now - before) as f32 / elapsed)
    }
}

/// What the frames of a game have been like for a while.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Steady {
    pub average: f32,
    /// What only one of each ten samples is under: what is felt as a stutter.
    pub low: f32,
}

/// From the samples of the last minute, the newest last. Those without any frame are of a game that was waiting.
pub fn steady(samples: &[f32]) -> Option<Steady> {
    let mut drawn: Vec<f32> = samples.iter().copied().filter(|f| *f > 0.5).collect();
    if drawn.len() < 3 {
        return None;
    }
    drawn.sort_by(f32::total_cmp);
    Some(Steady { average: drawn.iter().sum::<f32>() / drawn.len() as f32, low: drawn[drawn.len() / 10] })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_game_that_stutters_is_told_from_one_that_does_not() {
        assert_eq!(steady(&[60.0, 60.0]), None);
        let good = steady(&[60.0; 30]).unwrap();
        assert_eq!((good.average, good.low), (60.0, 60.0));
        let mut samples = vec![120.0; 27];
        samples.extend([20.0, 25.0, 30.0, 30.0, 0.0]);
        let bad = steady(&samples).unwrap();
        assert!(bad.average > 100.0 && bad.low <= 30.0, "{bad:?}");
    }

    #[test]
    fn a_count_becomes_frames_a_second() {
        let (mut rate, start) = (Rate::default(), Instant::now());
        assert_eq!(rate.since(1000, start), None);
        assert_eq!(rate.since(1060, start + Duration::from_millis(500)), Some(120.0));
        assert_eq!(rate.since(5, start + Duration::from_secs(1)), None);
        assert_eq!(rate.since(65, start + Duration::from_secs(2)), Some(60.0));
    }

    #[test]
    fn a_program_that_draws_nothing_has_no_frames() {
        if let Some(own) = Count::of(std::process::id()) {
            assert!(own.now().is_none_or(|frames| frames == 0));
        }
        // That of Windows itself does not let anybody ask.
        assert!(Count::of(4).is_none());
    }

    /// `RUSTWIN_GAME=<pid>`, of something that draws at a rate that is known.
    #[test]
    #[ignore = "needs a game"]
    fn a_game_is_counted() {
        let (count, mut rate) = (Count::of(std::env::var("RUSTWIN_GAME").unwrap().parse().unwrap()).unwrap(), Rate::default());
        for _ in 0..4 {
            println!("{:?}", rate.since(count.now().unwrap(), Instant::now()));
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}
