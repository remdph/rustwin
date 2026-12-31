//! RustWin Intelligence: runs AI agents in the background, for the conversations of RustWin Search.
//!
//! It is a program of its own so that the agents outlive the search box, a switch to Explorer and an update
//! of everything else. It leaves when there is nothing left to do.

#![windows_subsystem = "windows"]

mod dialect;
mod host;
mod run;

use rustwin_core::{ipc, log, process};
use windows::Win32::System::Ole::OleInitialize;

fn main() {
    log::init("intelligence");
    if ipc::find(ipc::AGENTS_CLASS).is_some() {
        return; // Orders arrive by message.
    }
    // An agent started from the terminal of another one would refuse to work.
    process::adopt_user_environment();
    if let Err(e) = unsafe { OleInitialize(None) }.and_then(|()| host::start()) {
        return log!("start: {e}");
    }
    rustwin_core::win::run_message_loop();
    rustwin_core::win::end();
}
