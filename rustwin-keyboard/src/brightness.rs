//! Brillo de las pantallas, en un hilo aparte: por DDC/CI cada orden tarda decenas de milisegundos y no puede ir dentro
//! del gancho del teclado. La de un portátil no va por ahí: la lleva Windows.

use rustwin_core::power;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{HANDLE, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows::core::BOOL;

/// Lo que se le pide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Light {
    /// Puntos de porcentaje, de más o de menos.
    By(i32),
    /// De 0 a 1.
    To(f32),
}

/// Lo que se recuerda de las pantallas después de la última orden. Mientras se sigue pulsando no hay que preguntarles
/// otra vez; pasado este tiempo, alguien puede haberlas cambiado con sus botones.
const REMEMBERED: Duration = Duration::from_secs(2);

struct Screen {
    /// Sin él, es la de un portátil.
    wire: Option<PHYSICAL_MONITOR>,
    least: u32,
    most: u32,
    /// De 0 a 1.
    at: f32,
}

impl Screen {
    fn set(&mut self, at: f32) {
        if at == self.at {
            return;
        }
        self.at = at;
        match &self.wire {
            Some(wire) => {
                let value = self.least + (at * (self.most - self.least) as f32).round() as u32;
                unsafe { SetMonitorBrightness(wire.hPhysicalMonitor, value) };
            }
            None => _ = power::set_screen_light(at),
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        if let Some(wire) = self.wire.take() {
            let _ = unsafe { DestroyPhysicalMonitors(&[wire]) };
        }
    }
}

/// Cuánto cambia la primera pantalla con unas órdenes seguidas. Las demás cambian lo mismo que ella.
fn change(first: f32, orders: &[Light]) -> f32 {
    let end = orders.iter().fold(first, |at, order| match order {
        Light::By(points) => at + *points as f32 / 100.0,
        Light::To(to) => *to,
    });
    end - first
}

/// `tell` recibe cómo va a quedar la primera pantalla, de 0 a 1, antes de que obedezca, que es cuando se tiene que ver. Si
/// ninguna deja que le cambien el brillo no se entera de nada, ni de lo que se pide con [`Light::To`]: quien lo pide ya
/// sabe cuánto es.
pub fn spawn(tell: impl Fn(f32) + Send + 'static) -> Sender<Light> {
    let (sender, receiver) = channel::<Light>();
    std::thread::spawn(move || {
        let mut screens: Vec<Screen> = Vec::new();
        loop {
            let first = match receiver.recv_timeout(REMEMBERED) {
                Ok(order) => order,
                Err(RecvTimeoutError::Timeout) => {
                    screens.clear();
                    match receiver.recv() {
                        Ok(order) => order,
                        Err(_) => return,
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            };
            if screens.is_empty() {
                screens = open();
            }
            // Agrupa pulsaciones rápidas en un solo cambio.
            let orders: Vec<Light> = std::iter::once(first).chain(receiver.try_iter()).collect();
            let Some(at) = screens.first().map(|s| s.at) else { continue };
            let change = change(at, &orders);
            if orders.iter().any(|o| matches!(o, Light::By(_))) {
                tell((at + change).clamp(0.0, 1.0));
            }
            for screen in &mut screens {
                screen.set((screen.at + change).clamp(0.0, 1.0));
            }
        }
    });
    sender
}

/// Las pantallas que responden por su cable. Si no hay ninguna, la del portátil.
fn open() -> Vec<Screen> {
    let mut found: Vec<Screen> = Vec::new();
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut found as isize)) };
    if found.is_empty() {
        found.extend(power::screen_light().map(|at| Screen { wire: None, least: 0, most: 100, at }));
    }
    found
}

unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, found: LPARAM) -> BOOL {
    unsafe {
        let found = &mut *(found.0 as *mut Vec<Screen>);
        let mut count = 0;
        if GetNumberOfPhysicalMonitorsFromHMONITOR(monitor, &mut count).is_err() || count == 0 {
            return true.into();
        }
        let mut wires = vec![PHYSICAL_MONITOR::default(); count as usize];
        if GetPhysicalMonitorsFromHMONITOR(monitor, &mut wires).is_err() {
            return true.into();
        }
        for wire in wires {
            let handle: HANDLE = wire.hPhysicalMonitor;
            let (mut least, mut now, mut most) = (0, 0, 0);
            let answers = GetMonitorBrightness(handle, &mut least, &mut now, &mut most) != 0 && most > least;
            let at = if answers { (now.clamp(least, most) - least) as f32 / (most - least) as f32 } else { 0.0 };
            // La que no responde se cierra aquí mismo.
            let screen = Screen { wire: Some(wire), least, most, at };
            if answers {
                found.push(screen);
            }
        }
        true.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varias_ordenes_son_un_solo_cambio() {
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-5, "{a} {b}");
        near(change(0.5, &[Light::By(5), Light::By(5), Light::By(-2)]), 0.08);
        near(change(0.5, &[Light::By(5), Light::To(0.2)]), -0.3);
        near(change(0.5, &[Light::To(0.2), Light::By(10)]), -0.2);
        near(change(0.5, &[]), 0.0);
    }
}
