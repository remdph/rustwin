include!("../rustwin-core/build/component.rs");
include!("../rustwin-core/build/beside.rs");

fn main() {
    component("Capture");
    beside("ffmpeg", "rustwin-ffmpeg.exe");
    beside("ffmpeg", "rustwin-ffmpeg-license.txt");
}
