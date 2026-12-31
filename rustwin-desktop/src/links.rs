//! What Windows says of the networks and the cards, and what is asked of it.
//!
//! All of it is in a thread of its own. While a card changes what it does, as when it begins to share its connection, the
//! services of Windows do not answer for seconds, and who draws cannot wait for them.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use rustwin_core::adapters::{self, Adapter};
use rustwin_core::wifi::{Network, Trouble, Wifi};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

/// How often everything is read again, and new networks are looked for.
const LOOK: Duration = Duration::from_secs(1);
const SCAN: Duration = Duration::from_secs(10);
/// How often it is seen whether an attempt to connect has ended.
const TURN: Duration = Duration::from_millis(100);

pub enum Ask {
    Turn(bool),
    Connect(Network, Option<String>),
    Disconnect,
    Forget(String),
    /// A private network may have changed.
    Tunnels,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    /// Whether there is a wireless card, and whether it is on.
    pub wireless: bool,
    pub on: bool,
    pub networks: Result<Vec<Network>, Trouble>,
    pub cards: Vec<Adapter>,
    /// The private networks, and whether they are connected.
    pub tunnels: Vec<(String, bool)>,
    /// Bytes received and sent per second by the card that leads outside.
    pub speed: (u64, u64),
    /// How many of the things that were asked for are already in all this.
    pub done: u64,
}

pub enum News {
    Seen(Seen),
    /// An attempt to connect to a network has ended, and why it could not be.
    Ended(String, Option<String>),
    /// Something that was asked for could not be done.
    Complaint(String),
}

pub struct Links {
    ask: Sender<Ask>,
    news: Receiver<News>,
}

impl Links {
    pub fn open() -> Self {
        let ((ask, orders), (tell, news)) = (channel(), channel());
        std::thread::spawn(move || work(&orders, &tell));
        Self { ask, news }
    }

    pub fn ask(&self, what: Ask) {
        let _ = self.ask.send(what);
    }

    /// What there is to tell since the last time, without waiting for it.
    pub fn news(&self) -> impl Iterator<Item = News> {
        self.news.try_iter()
    }

    /// The first thing, if it does not take long: nearly always it is there at once.
    pub fn first(&self, wait: Duration) -> Option<News> {
        self.news.recv_timeout(wait).ok()
    }
}

/// For what makes Windows ask for permission, which does not come back until the user has answered.
pub fn aside(what: impl FnOnce() -> bool + Send + 'static) {
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        what();
    });
}

/// Until nobody listens.
fn work(orders: &Receiver<Ask>, tell: &Sender<News>) {
    let wifi = Wifi::open();
    let scan = || wifi.as_ref().map(Wifi::scan);
    scan();
    let mut tunnels = adapters::tunnels();
    let mut done = 0;
    let mut counted: Option<(u32, (u64, u64), Instant)> = None;
    let (mut look, mut again) = (Instant::now(), Instant::now() + SCAN);
    loop {
        let now = Instant::now();
        if now >= again {
            again = now + SCAN;
            scan();
        }
        if now >= look {
            let on = wifi.as_ref().is_some_and(Wifi::is_on);
            let networks = match &wifi {
                Some(wifi) if on => wifi.networks(),
                _ => Ok(Vec::new()),
            };
            let cards = adapters::adapters();
            let speed = if let Some(card) = cards.iter().find(|c| c.up && c.gateway.is_some()) {
                let (total, now) = (adapters::traffic(card.index), Instant::now());
                let before = counted.replace((card.index, total, now)).filter(|(index, ..)| *index == card.index);
                before.map_or((0, 0), |(_, before, then)| rate(before, total, now - then))
            } else {
                counted = None;
                (0, 0)
            };
            if tell.send(News::Seen(Seen { wireless: wifi.is_some(), on, networks, cards, tunnels: tunnels.clone(), speed, done })).is_err() {
                return;
            }
            look = Instant::now() + LOOK;
        }
        let ended = wifi.as_ref().and_then(|w| w.outcome.lock().unwrap().take());
        if let Some((name, why)) = ended {
            let _ = tell.send(News::Ended(name, why));
            look = Instant::now();
        }
        match orders.recv_timeout(TURN) {
            Ok(order) => {
                if let Err(e) = obey(order, wifi.as_ref(), &mut tunnels) {
                    let _ = tell.send(News::Complaint(e));
                }
                done += 1;
                look = Instant::now();
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn obey(order: Ask, wifi: Option<&Wifi>, tunnels: &mut Vec<(String, bool)>) -> Result<(), String> {
    match (order, wifi) {
        (Ask::Tunnels, _) => *tunnels = adapters::tunnels(),
        (_, None) => {}
        (Ask::Turn(on), Some(wifi)) => {
            wifi.turn(on)?;
            wifi.scan();
        }
        (Ask::Connect(network, password), Some(wifi)) => wifi.connect(&network, password.as_deref())?,
        (Ask::Disconnect, Some(wifi)) => wifi.disconnect(),
        (Ask::Forget(name), Some(wifi)) => wifi.forget(&name),
    }
    Ok(())
}

/// Bytes per second between two counts.
fn rate(before: (u64, u64), now: (u64, u64), elapsed: Duration) -> (u64, u64) {
    let each = |a: u64, b: u64| (b.saturating_sub(a) as f64 / elapsed.as_secs_f64().max(0.001)).round() as u64;
    (each(before.0, now.0), each(before.1, now.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_is_by_the_second() {
        assert_eq!(rate((1000, 50), (5000, 50), Duration::from_secs(2)), (2000, 0));
        // A card that starts again counts from zero.
        assert_eq!(rate((5000, 0), (10, 0), Duration::from_secs(1)), (0, 0));
    }

    /// Only reads.
    #[test]
    fn it_tells_how_this_computer_is() {
        let links = Links::open();
        let Some(News::Seen(seen)) = links.first(Duration::from_secs(20)) else { panic!("nothing was told") };
        assert_eq!(seen.done, 0);
        println!("wireless {} on {} cards {}", seen.wireless, seen.on, seen.cards.len());
    }
}
