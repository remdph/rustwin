use super::*;
use crate::config::Config;

fn plan(name: &str, change: impl FnOnce(&mut RecordOptions)) -> Plan {
    let mut options = Config::default().record;
    options.sound = false;
    change(&mut options);
    let file = std::env::temp_dir().join(format!("rustwin-test-{}-{name}.mp4", std::process::id()));
    Plan { area: RECT { left: 0, top: 0, right: 641, bottom: 361 }, file, options, engine: Engine::Processor }
}

#[test]
fn a_plan_follows_the_options() {
    let p = plan("a", |o| (o.fps, o.size) = ("60".into(), "720".into()));
    assert_eq!((p.fps(), p.size()), (60, (640, 360)));
    assert!(p.is_live());
    assert_eq!(Plan { area: RECT { left: 0, top: 0, right: 3840, bottom: 2160 }, ..p.clone() }.size(), (1280, 720));
    assert!(p.draft().to_string_lossy().ends_with("-a.recording.mp4"));
}

/// Frames that arrive late are made up for, so that the video lasts what it has to.
#[test]
fn what_is_written_lasts_what_it_should() {
    let (send, orders) = sync_channel(8);
    let (free, spare) = std::sync::mpsc::channel();
    send.send(Order::Frame(vec![1, 2], 1)).unwrap();
    send.send(Order::Same(2)).unwrap();
    send.send(Order::Frame(vec![3, 4], 2)).unwrap();
    drop(send);
    let mut out = Vec::new();
    write(&mut out, orders, free, &Shared::default());
    assert_eq!(out, [1, 2, 1, 2, 1, 2, 3, 4, 3, 4]);
    assert_eq!(spare.iter().last(), Some(vec![1, 2]));
}

#[test]
#[ignore = "needs the graphics card"]
fn some_engine_works() {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    for engine in [Engine::Processor, Engine::Nvidia, Engine::Amd, Engine::Windows] {
        for codec in [encoder::Codec::H264, encoder::Codec::H265] {
            let start = Instant::now();
            println!("{engine:?} {codec:?}: {} in {} ms", encoder::works(engine, codec), start.elapsed().as_millis());
        }
    }
}

#[test]
fn videos_have_even_sides() {
    let r = even(&RECT { left: 5, top: 7, right: 106, bottom: 58 });
    assert_eq!((width(&r), height(&r), r.left), (100, 50, 5));
    assert_eq!(width(&even(&RECT { left: 0, top: 0, right: 1, bottom: 9 })), 2);
    assert_eq!(reduced((3840, 2160), Some(1080)), (1920, 1080));
    // One that is taller than wide.
    assert_eq!(reduced((1080, 1920), Some(720)), (720, 1280));
    assert_eq!(reduced((1366, 768), Some(1080)), (1366, 768));
    assert_eq!(reduced((1366, 768), Some(720)), (1280, 720));
    assert_eq!(reduced((3441, 1441), None), (3441, 1441));
}

#[test]
fn frames_have_the_bytes_ffmpeg_expects() {
    assert_eq!(Layout::Nv12.bytes((1920, 1080)), 3_110_400);
    assert_eq!(Layout::Bgra.bytes((10, 4)), 160);
}

/// Each frame is another grey.
struct Grey(u8);

impl Frames for Grey {
    fn layout(&self) -> Layout {
        Layout::Bgra
    }
    fn next(&mut self, frame: &mut Vec<u8>, _: f32) -> Result<bool, String> {
        self.0 = self.0.wrapping_add(5);
        *frame = vec![self.0; Layout::Bgra.bytes((640, 360))];
        Ok(true)
    }
}

/// How long a video says that it is, in seconds.
fn length(file: &std::path::Path) -> f64 {
    let data = std::fs::read(file).unwrap();
    // The first one is from when it was being written.
    let at = data.windows(4).rposition(|w| w == b"mvhd").unwrap() + 4;
    assert_eq!(data[at], 0, "the long way of counting");
    let word = |at: usize| u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as f64;
    word(at + 16) / word(at + 12)
}

/// Of a recording that does not end, the last seconds and a part of it, without stopping it.
#[test]
fn the_last_seconds_are_a_video_too() {
    let plan = plan("tape", |o| o.fps = "30".into());
    let (kept, whole) = (plan.file.with_extension("kept.mp4"), plan.file.with_extension("whole.mp4"));
    let tape = Tape::new(1);
    let recorder = Recorder::start_with(plan, More { tape: Some(tape.clone()), only: None }, |_| Ok(Box::new(Grey(0))), || {});
    let start = Instant::now();
    while !tape.is_ready() {
        assert!(start.elapsed() < Duration::from_secs(10), "it does not start");
        std::thread::sleep(Duration::from_millis(5));
    }
    tape.begin(&whole).unwrap();
    std::thread::sleep(Duration::from_millis(3200));
    tape.keep(&kept).unwrap();
    assert!(tape.writing().is_some_and(|t| t.as_secs() >= 3));
    recorder.finish().unwrap();
    tape.end(&whole).unwrap();
    let (short, long) = (length(&kept), length(&whole));
    assert!((1.0..2.6).contains(&short) && (2.8..5.0).contains(&long), "{short} {long}");
    for file in [kept, whole] {
        assert!(!file.with_extension("recording.mp4").exists());
        std::fs::remove_file(file).unwrap();
    }
}

/// Plays a tone that nobody notices, and hears it among what this program plays.
#[test]
#[ignore = "plays a sound"]
fn only_one_program_is_heard() {
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let loud = |pid: u32| {
        let plan = plan(&format!("only-{pid}"), |o| o.sound = true);
        let file = plan.file.clone();
        let recorder = Recorder::start_with(plan, More { only: Some(pid), tape: None }, |_| Ok(Box::new(Grey(0))), || {});
        unsafe {
            let system: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
            let client: IAudioClient = system.GetDefaultAudioEndpoint(eRender, eConsole).unwrap().Activate(CLSCTX_ALL, None).unwrap();
            let format = WAVEFORMATEX { wFormatTag: 3, nChannels: 2, nSamplesPerSec: 48_000, nAvgBytesPerSec: 384_000, nBlockAlign: 8, wBitsPerSample: 32, cbSize: 0 };
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, SECOND, 0, &format, None).unwrap();
            let render: IAudioRenderClient = client.GetService().unwrap();
            let count = client.GetBufferSize().unwrap();
            let data = std::slice::from_raw_parts_mut(render.GetBuffer(count).unwrap() as *mut f32, count as usize * 2);
            data.iter_mut().enumerate().for_each(|(i, v)| *v = ((i / 2) as f32 * 0.058).sin() * 0.003);
            render.ReleaseBuffer(count, 0).unwrap();
            std::thread::sleep(Duration::from_millis(400));
            client.Start().unwrap();
            std::thread::sleep(Duration::from_millis(1100));
        }
        recorder.finish().unwrap();
        // What is silent takes almost nothing.
        let size = std::fs::metadata(&file).unwrap().len();
        std::fs::remove_file(file).unwrap();
        size
    };
    let (own, other) = (loud(std::process::id()), loud(unsafe { windows::Win32::System::Threading::GetProcessId(windows::Win32::System::Threading::GetCurrentProcess()) } ^ 4));
    println!("own {own}, other {other}");
    assert!(own > other + 4000, "{own} {other}");
}

/// Frames of any origin make a video, with a pause in the middle that is not in it.
#[test]
fn frames_from_anywhere_are_a_video() {
    let plan = plan("any", |_| {});
    let file = plan.file.clone();
    let recorder = Recorder::start(plan, |_| Ok(Box::new(Grey(0))), || {});
    let start = Instant::now();
    while recorder.seconds() < 0.4 {
        assert!(start.elapsed() < Duration::from_secs(10), "it does not start");
        std::thread::sleep(Duration::from_millis(5));
    }
    recorder.pause(true);
    std::thread::sleep(Duration::from_millis(300));
    recorder.pause(false);
    let length = recorder.finish().unwrap();
    assert!((0.4..0.65).contains(&length), "{length}");
    assert_eq!(&std::fs::read(&file).unwrap()[4..8], b"ftyp");
    std::fs::remove_file(file).unwrap();
}
