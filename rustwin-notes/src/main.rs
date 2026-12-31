//! RustWin Notes: notes with styles, lists, tables, pictures, folders and tags.

#![windows_subsystem = "windows"]

mod document;
mod library;
mod notes;
mod paper;
mod safe;

/// `[--new | <a text to bring in>]`
fn main() {
    rustwin_core::log::init("notes");
    rustwin_core::shortcuts::serve("notes");
    notes::run();
    rustwin_core::win::end();
}
