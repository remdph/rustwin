//! Looks at how the computer and the game are doing, in a thread of its own and only while somebody sees it.

use rustwin_core::meters::counters::Counters;
use rustwin_core::meters::frames::{Count, Rate};
use rustwin_core::meters::graphics::Graphics;
use rustwin_core::meters::sensors::Processor;
use rustwin_core::meters::{Memory, Times};
use rustwin_core::modes;
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Samples that are kept: a minute of them.
pub const KEPT: usize = 60;
/// How often the frames are looked at. The rest goes each second time.
const STEP: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sample {
    /// Nothing when Windows does not say, as without a game.
    pub frames: Option<f32>,
    /// From 0 to 1, and degrees.
    pub cpu: f32,
    pub cpu_heat: Option<f32>,
    pub gpu: f32,
    pub gpu_heat: Option<f32>,
    /// Bytes in use, and all there are.
    pub video: (u64, u64),
    pub memory: (u64, u64),
}

#[derive(Default)]
struct Inside {
    /// How many are looking.
    eyes: u32,
    pid: u32,
    samples: VecDeque<Sample>,
    begun: bool,
}

#[derive(Default)]
pub struct Meter(Arc<(Mutex<Inside>, Condvar)>);

/// While it exists, somebody looks.
pub struct Eye(Arc<(Mutex<Inside>, Condvar)>);

impl Drop for Eye {
    fn drop(&mut self) {
        self.0.0.lock().unwrap().eyes -= 1;
    }
}

impl Meter {
    pub fn open(&self) -> Eye {
        let (inside, wake) = &*self.0;
        let mut now = inside.lock().unwrap();
        now.eyes += 1;
        if !std::mem::replace(&mut now.begun, true) {
            let all = self.0.clone();
            std::thread::spawn(move || work(&all));
        }
        wake.notify_all();
        Eye(self.0.clone())
    }

    /// The program whose frames are counted. None is zero.
    pub fn follow(&self, pid: u32) {
        let mut now = self.0.0.lock().unwrap();
        if std::mem::replace(&mut now.pid, pid) != pid {
            now.samples.iter_mut().for_each(|s| s.frames = None);
        }
    }

    pub fn last(&self) -> Option<Sample> {
        self.0.0.lock().unwrap().samples.back().cloned()
    }

    /// One thing of each sample, the newest last.
    pub fn line<T>(&self, of: impl Fn(&Sample) -> T) -> Vec<T> {
        self.0.0.lock().unwrap().samples.iter().map(of).collect()
    }
}

/// Who says how many frames a program has drawn.
enum Teller {
    Windows(Count),
    /// It runs as administrator.
    Supervisor(u32),
}

fn work(all: &(Mutex<Inside>, Condvar)) {
    let (inside, wake) = all;
    let (mut graphics, mut heat, mut times) = (Graphics::new(), Processor::new(), Times::now());
    // That of the cards has nothing to compare with the first time.
    graphics.read();
    let _ = Counters::new();
    let (mut teller, mut rate): (Option<(u32, Teller)>, Rate) = (None, Rate::default());
    let mut drawn: VecDeque<f32> = VecDeque::new();
    let mut turn = 0u32;
    loop {
        let pid = {
            let mut now = inside.lock().unwrap();
            while now.eyes == 0 {
                // What was seen before is of another moment.
                now.samples.clear();
                now = wake.wait(now).unwrap();
            }
            now.pid
        };
        let begun = Instant::now();
        if teller.as_ref().map(|(p, _)| *p) != Some(pid) {
            (teller, rate) = ((pid != 0).then(|| (pid, Count::of(pid).map_or(Teller::Supervisor(pid), Teller::Windows))), Rate::default());
            drawn.clear();
        }
        let count = teller.as_ref().and_then(|(_, t)| match t {
            Teller::Windows(count) => count.now(),
            Teller::Supervisor(pid) => modes::frames(*pid),
        });
        if let Some(now) = count.and_then(|c| rate.since(c, Instant::now())) {
            drawn.push_back(now);
            if drawn.len() > 2 {
                drawn.pop_front();
            }
        }
        if turn.is_multiple_of(2) {
            let now = Times::now();
            let cores = now.since(&times);
            times = now;
            let (cards, _) = graphics.read();
            // The one that works the most, which is where the game is.
            let card = cards.iter().zip(&graphics.cards).max_by(|(a, _), (b, _)| a.busy.total_cmp(&b.busy));
            let memory = Memory::now();
            let sample = Sample {
                frames: (!drawn.is_empty()).then(|| drawn.iter().sum::<f32>() / drawn.len() as f32),
                cpu: cores.iter().sum::<f32>() / cores.len().max(1) as f32,
                cpu_heat: heat.read().map(|(t, _)| t),
                gpu: card.map_or(0.0, |(c, _)| c.busy),
                gpu_heat: card.and_then(|(c, _)| c.temperature),
                video: card.map_or((0, 0), |(c, about)| (c.memory, about.memory)),
                memory: (memory.used, memory.total),
            };
            let mut now = inside.lock().unwrap();
            now.samples.push_back(sample);
            while now.samples.len() > KEPT {
                now.samples.pop_front();
            }
        }
        turn = turn.wrapping_add(1);
        std::thread::sleep(STEP.saturating_sub(begun.elapsed()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_only_looks_while_somebody_does() {
        let meter = Meter::default();
        assert!(meter.last().is_none());
        let eye = meter.open();
        let begun = Instant::now();
        while meter.line(|_| ()).len() < 2 {
            assert!(begun.elapsed() < Duration::from_secs(20), "nothing was seen");
            std::thread::sleep(Duration::from_millis(50));
        }
        let now = meter.last().unwrap();
        println!("{now:?}");
        assert!((0.0..=1.0).contains(&now.cpu) && (0.0..=1.0).contains(&now.gpu) && now.memory.0 > 0 && now.frames.is_none());
        drop(eye);
        std::thread::sleep(STEP * 3);
        assert!(meter.last().is_none());
    }
}
