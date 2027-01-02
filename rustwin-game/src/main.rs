//! RustWin Game Bar: what a player needs without leaving the game. It goes over it, and shows how the computer is doing, the
//! performance modes, the sound and the captures.

#![windows_subsystem = "windows"]

mod board;
mod card;
mod faces;
mod host;
mod live;
mod meter;
mod pad;
mod seen;
mod small;
mod store;
mod target;

use rustwin_core::ipc::{self, Command, GAME_CLASS, GameOrder};
use rustwin_core::{log, process};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

fn main() {
    log::init("game");
    let mut arguments = std::env::args().skip(1);
    let first = arguments.next().unwrap_or_default();
    if first == "--quit" {
        ipc::send(GAME_CLASS, Command::Quit);
        return;
    }
    // Opened as an application, it shows itself.
    let order = GameOrder::from_argument(&first).unwrap_or(GameOrder::Bar);
    let front = arguments.next().and_then(|n| n.parse::<isize>().ok()).map_or_else(|| unsafe { GetForegroundWindow() }, |n| HWND(n as *mut _));
    if ipc::find(GAME_CLASS).is_some() {
        process::ask_game(order, front);
        return;
    }
    if order == GameOrder::Stop {
        return;
    }
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if let Err(e) = host::start(order, front) {
        return log!("start: {e}");
    }
    rustwin_core::win::run_message_loop();
    rustwin_core::win::end();
}
