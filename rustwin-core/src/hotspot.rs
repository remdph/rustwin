//! The connection of this computer, shared with others over Wi-Fi.
//!
//! Windows does it, and keeps it on when the program that asked for it is gone. It takes its time to answer, so that all
//! of it is asked from a thread of its own.

use crate::i18n::tr;
use crate::log;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::Networking::Connectivity::{ConnectionProfile, NetworkConnectivityLevel, NetworkInformation};
use windows::Networking::NetworkOperators::{NetworkOperatorTetheringManager, TetheringCapability, TetheringOperationStatus, TetheringOperationalState};
use windows::core::{HSTRING, Result};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// Whether this computer has a connection to share.
    pub connected: bool,
    pub on: bool,
    /// It is being turned on or off, or getting another name.
    pub busy: bool,
    pub name: String,
    pub password: String,
    /// How many devices are using it, and how many can.
    pub devices: (u32, u32),
    /// Why the last thing that was asked for could not be.
    pub trouble: String,
}

enum Order {
    Look,
    Turn(bool),
    Rename(String, String),
}

pub struct Hotspot {
    ask: Sender<Order>,
    /// `None` until Windows says it, and in a computer that cannot.
    state: Arc<Mutex<Option<State>>>,
}

impl Hotspot {
    pub fn open() -> Self {
        let (ask, orders) = channel();
        let state: Arc<Mutex<Option<State>>> = Arc::default();
        let known = state.clone();
        std::thread::spawn(move || {
            for order in orders {
                let done = match &order {
                    Order::Look => Ok(String::new()),
                    Order::Turn(on) => turn(*on),
                    Order::Rename(name, password) => rename(name, password).map(|()| String::new()),
                };
                let asked = !matches!(order, Order::Look);
                let trouble = done.unwrap_or_else(|e| {
                    log!("hotspot: {e}");
                    tr("It could not be done.", "No se pudo hacer.").into()
                });
                let now = look().inspect_err(|e| log!("hotspot: {e}")).unwrap_or(None);
                let mut known = known.lock().unwrap();
                let before = known.take().unwrap_or_default();
                *known = now.map(|now| match asked {
                    true => State { trouble, ..now },
                    // Something else that was asked for is still waiting.
                    false if before.busy => State { on: before.on, busy: true, ..now },
                    false => State { trouble: before.trouble, ..now },
                });
            }
        });
        let hotspot = Self { ask, state };
        hotspot.look();
        hotspot
    }

    pub fn state(&self) -> Option<State> {
        self.state.lock().unwrap().clone()
    }

    /// Asks Windows how it is. What it says is in [`Hotspot::state`] a moment later.
    pub fn look(&self) {
        let _ = self.ask.send(Order::Look);
    }

    fn begin(&self, change: impl FnOnce(&mut State)) {
        if let Some(state) = self.state.lock().unwrap().as_mut() {
            state.busy = true;
            state.trouble.clear();
            change(state);
        }
    }

    pub fn turn(&self, on: bool) {
        self.begin(|s| s.on = on);
        let _ = self.ask.send(Order::Turn(on));
    }

    pub fn rename(&self, name: &str, password: &str) {
        self.begin(|_| {});
        let _ = self.ask.send(Order::Rename(name.to_owned(), password.to_owned()));
    }
}

/// Whether a network can have this name and this password. Otherwise, what is wrong.
pub fn check(name: &str, password: &str) -> std::result::Result<(), &'static str> {
    if name.trim().is_empty() || name.len() > 32 {
        return Err(tr("The name has 1 to 32 characters.", "El nombre tiene de 1 a 32 caracteres."));
    }
    if !(8..=63).contains(&password.len()) || !password.bytes().all(|b| (b' '..=b'~').contains(&b)) {
        return Err(tr("The password has 8 to 63 characters, without accents.", "La contraseña tiene de 8 a 63 caracteres, sin acentos."));
    }
    Ok(())
}

/// To see it in a computer in use without touching its network, a file with whether it is on, the name, the password and
/// the devices.
fn pretended() -> Option<std::path::PathBuf> {
    cfg!(debug_assertions).then(|| log::data_dir().join("hotspot.txt")).filter(|p| p.exists())
}

fn pretend(change: impl FnOnce(&mut Vec<String>)) -> Option<State> {
    let file = pretended()?;
    let mut parts: Vec<String> = std::fs::read_to_string(&file).ok()?.trim().split(',').map(str::to_owned).collect();
    let before = parts.clone();
    change(&mut parts);
    if parts != before {
        std::thread::sleep(Duration::from_millis(1500));
        let _ = std::fs::write(file, parts.join(","));
    }
    let [on, name, password, devices] = &parts[..] else { return None };
    Some(State { connected: true, on: on == "1", name: name.clone(), password: password.clone(), devices: (devices.parse().unwrap_or(0), 8), ..State::default() })
}

fn can_share(profile: &ConnectionProfile) -> bool {
    NetworkOperatorTetheringManager::GetTetheringCapabilityFromConnectionProfile(profile).is_ok_and(|c| c == TetheringCapability::Enabled)
}

/// The connection that leads outside or, if it cannot be shared, another one that also does. `Err` with no connection.
fn shared() -> Result<Option<ConnectionProfile>> {
    let first = NetworkInformation::GetInternetConnectionProfile()?;
    if can_share(&first) {
        return Ok(Some(first));
    }
    let leads = |p: &ConnectionProfile| p.GetNetworkConnectivityLevel().is_ok_and(|l| l == NetworkConnectivityLevel::InternetAccess);
    Ok(NetworkInformation::GetConnectionProfiles()?.into_iter().find(|p| leads(p) && can_share(p)))
}

fn manager() -> Result<Option<NetworkOperatorTetheringManager>> {
    shared()?.map(|profile| NetworkOperatorTetheringManager::CreateFromConnectionProfile(&profile)).transpose()
}

fn look() -> Result<Option<State>> {
    if let Some(state) = pretend(|_| {}) {
        return Ok(Some(state));
    }
    // Windows says that there is no connection by not giving any.
    let Ok(manager) = manager() else { return Ok(Some(State::default())) };
    let Some(manager) = manager else { return Ok(None) };
    let access = manager.GetCurrentAccessPointConfiguration()?;
    Ok(Some(State {
        connected: true,
        on: [TetheringOperationalState::On, TetheringOperationalState::InTransition].contains(&manager.TetheringOperationalState()?),
        name: access.Ssid()?.to_string_lossy(),
        password: access.Passphrase()?.to_string_lossy(),
        devices: (manager.ClientCount()?, manager.MaxClientCount()?),
        ..State::default()
    }))
}

/// Returns what went wrong, or nothing.
fn turn(on: bool) -> Result<String> {
    if pretend(|p| p[0] = (on as u8).to_string()).is_some() {
        return Ok(String::new());
    }
    /// A card that has just been turned on takes a moment to be ready.
    const TRIES: usize = 8;
    let Some(manager) = manager()? else { return Ok(tr("It could not be done.", "No se pudo hacer.").into()) };
    for left in (0..TRIES).rev() {
        let result = if on { manager.StartTetheringAsync()? } else { manager.StopTetheringAsync()? }.join()?;
        let status = result.Status()?;
        if [TetheringOperationStatus::Success, TetheringOperationStatus::AlreadyOn].contains(&status) {
            break;
        }
        if left > 0 && [TetheringOperationStatus::WiFiDeviceOff, TetheringOperationStatus::OperationInProgress].contains(&status) {
            std::thread::sleep(Duration::from_millis(500));
            continue;
        }
        let why = result.AdditionalErrorMessage()?.to_string_lossy();
        log!("hotspot: {status:?} {why}");
        return Ok(if why.is_empty() { tr("It could not be done.", "No se pudo hacer.").into() } else { why });
    }
    Ok(String::new())
}

fn rename(name: &str, password: &str) -> Result<()> {
    let written = |p: &mut Vec<String>| {
        p[1] = name.to_owned();
        p[2] = password.to_owned();
    };
    if pretend(written).is_some() {
        return Ok(());
    }
    let Some(manager) = manager()? else { return Ok(()) };
    // The rest of it, such as the band, stays as it was.
    let access = manager.GetCurrentAccessPointConfiguration()?;
    access.SetSsid(&HSTRING::from(name))?;
    access.SetPassphrase(&HSTRING::from(password))?;
    manager.ConfigureAccessPointAsync(&access)?.join()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_and_passwords_that_a_network_can_have() {
        assert!(check("Casa de Ana", "12345678").is_ok());
        assert!(check(" ", "12345678").is_err() && check(&"n".repeat(33), "12345678").is_err());
        assert!(check("Casa", "1234567").is_err() && check("Casa", &"1".repeat(64)).is_err() && check("Casa", "contraseña").is_err());
    }

    /// Only reads, and does not say the name nor the password.
    #[test]
    fn this_computer_says_how_its_hotspot_is() {
        match look() {
            Ok(Some(s)) => println!("connected {} on {} name of {} password of {} devices {:?}", s.connected, s.on, s.name.len(), s.password.len(), s.devices),
            other => println!("{:?}", other.map(|s| s.is_some())),
        }
    }
}
