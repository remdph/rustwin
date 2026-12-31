//! RustWin Calculator: standard, scientific, programmer, graphs, dates and conversions.

#![windows_subsystem = "windows"]

mod calculator;
mod engine;
mod graph;
mod keys;
mod money;
mod number;
mod units;

thread_local! {
    /// How the user writes numbers.
    static STYLE: number::Style = calculator::style();
}

/// `[standard|scientific|programmer|graph|dates|money|length|…]`
fn main() {
    rustwin_core::log::init("calculator");
    rustwin_core::shortcuts::serve("calculator");
    calculator::run();
    rustwin_core::win::end();
}
