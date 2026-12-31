//! RustWin Camera: photos, videos and codes with the cameras of the computer.

#![windows_subsystem = "windows"]

mod camera;
mod codes;
mod device;
mod picture;

fn main() {
    rustwin_core::log::init("camera");
    rustwin_core::shortcuts::serve("camera");
    camera::run();
    rustwin_core::win::end();
}
