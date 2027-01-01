//! RustWin Monitor: what the processor, graphics, memory and disks are doing, and who is using them.

#![windows_subsystem = "windows"]

mod boost;
mod counters;
mod disks;
mod engine;
mod graphics;
mod history;
mod pace;
mod pages;
mod probe;
mod processes;
mod record;
mod sample;
mod sensors;
mod services;
mod starters;
mod starters_page;
mod supervisor;
mod system;
mod trust;
mod tuning;
mod tuning_page;
mod watch;
mod window;
mod words;

fn main() {
    // As administrator, before anything that writes in the folders of the user.
    let done = match std::env::args().nth(1).as_deref() {
        Some(supervisor::RUN) => {
            supervisor::run();
            Some(Ok(()))
        }
        Some(supervisor::INSTALL) => Some(supervisor::install()),
        Some(supervisor::REMOVE) => Some(supervisor::remove()),
        _ => None,
    };
    if let Some(done) = done {
        rustwin_core::win::end_with(done.is_err() as u32);
    }
    rustwin_core::log::init("monitor");
    rustwin_core::shortcuts::serve("monitor");
    if rustwin_keyboard::layer::is_helper() {
        return;
    }
    // `[summary|cpu|gpu|memory|disk|tuning|startup]`
    let wanted = std::env::args().nth(1);
    rustwin_keyboard::layer::serve_administrator();
    window::run(wanted.and_then(|name| pages::Page::ALL.into_iter().find(|p| p.name() == name)));
    rustwin_core::win::end();
}
