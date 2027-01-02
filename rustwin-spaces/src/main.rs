//! RustWin Spaces: several desktops, a view of everything that is open, and places for windows.

#![windows_subsystem = "windows"]

mod arrange;
mod corners;
mod grip;
mod hand;
mod host;
mod marks;
mod model;
mod resting;
mod rim;
mod ring;
mod scene;
mod sheet;
mod side;
mod stage;
mod tiles;
mod tiling;
mod windows_now;
mod zones;

use rustwin_core::ipc::{self, Command, SPACES_CLASS, SpacesOrder};
use rustwin_core::log;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

fn main() {
    log::init("spaces");
    let has = |name: &str| std::env::args().skip(1).any(|a| a == name);
    if has("--quit") {
        ipc::send(SPACES_CLASS, Command::Quit);
        return;
    }
    if has("--rescue") {
        // Another one is on duty.
        if ipc::find(SPACES_CLASS).is_none() {
            host::rescue();
        }
        return;
    }
    let attached = has("--attached");
    if ipc::find(SPACES_CLASS).is_some() {
        // Opened by the user: to see everything.
        if !attached {
            rustwin_core::process::ask_spaces(SpacesOrder::Overview);
        }
        return;
    }
    if !attached {
        // It is a part of the desktop, and it cannot do anything without it.
        return;
    }
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if let Err(e) = host::Host::start() {
        return log!("start: {e}");
    }
    rustwin_core::win::run_message_loop();
    rustwin_core::win::end();
}
