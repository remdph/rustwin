include!("../rustwin-core/build/component.rs");
include!("../rustwin-core/build/beside.rs");

fn main() {
    component("Preview");
    beside("pdfium", "rustwin-pdfium.dll");
    beside("pdfium", "rustwin-pdfium-license.txt");
}
