include!("../rustwin-core/build/component.rs");
include!("../rustwin-core/build/beside.rs");

fn main() {
    component("RustWin");
    // The licence goes with the programs, and those of the libraries they are made with.
    beside_as("..", "LICENSE", "rustwin-desktop-license.txt");
    beside("../rustwin-core/licenses", "rustwin-libraries-license.txt");
    // And what RustWin says in other languages.
    println!("cargo:rerun-if-changed=../rustwin-core/languages");
    for file in std::fs::read_dir("../rustwin-core/languages").unwrap().flatten() {
        beside("../rustwin-core/languages", &file.file_name().to_string_lossy());
    }
}
