include!("../rustwin-core/build/component.rs");

fn main() {
    let more = [("CompanyName", "RustWin"), ("OriginalFilename", "RustWinSetup.exe"), ("LegalCopyright", "GNU General Public License 3.0 or later")];
    resources("RustWin Setup", env!("CARGO_PKG_VERSION"), &more);
}
