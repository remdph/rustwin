//! RustWin Monitor: what the processor, graphics, memory and disks are doing, and who is using them.

#![windows_subsystem = "windows"]

mod counters;
mod disks;
mod graphics;
mod history;
mod pages;
mod processes;
mod sample;
mod sensors;
mod system;
mod window;
mod words;

fn main() {
    rustwin_core::log::init("monitor");
    rustwin_core::shortcuts::serve("monitor");
    if rustwin_keyboard::layer::is_helper() {
        return;
    }
    // `[summary|cpu|gpu|memory|disk]`
    let wanted = std::env::args().nth(1);
    rustwin_keyboard::layer::serve_administrator();
    window::run(wanted.and_then(|name| pages::Page::ALL.into_iter().find(|p| p.name() == name)));
    rustwin_core::win::end();
}
