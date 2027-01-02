//! Where captures go, and which ones there are.

use crate::target::Target;
use rustwin_core::config::GameOptions;
use rustwin_core::i18n::tr;
use rustwin_core::places::{free, known, named, now, written};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use windows::Win32::UI::Shell::FOLDERID_Videos;

/// The one of a game, with its pictures and its videos.
pub fn folder(options: &GameOptions, game: &str) -> PathBuf {
    let usual = || known(&FOLDERID_Videos).map(|f| f.join(tr("Games", "Juegos")));
    let all = written(&options.folder).or_else(usual).unwrap_or_else(std::env::temp_dir);
    all.join(as_name(game))
}

/// What a folder can be called.
fn as_name(name: &str) -> String {
    let clean: String = name.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { ' ' } else { c }).collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean: String = clean.chars().take(80).collect();
    let clean = clean.trim_end_matches(['.', ' ']);
    if clean.is_empty() { tr("Game", "Juego").into() } else { clean.into() }
}

/// For a capture of now.
pub fn file(options: &GameOptions, target: &Target, extension: &str) -> std::io::Result<PathBuf> {
    let folder = folder(options, &target.name);
    std::fs::create_dir_all(&folder)?;
    // The percent sign is for the date.
    let name = named(&format!("{} %F %H%M%S", as_name(&target.name).replace('%', "%%")), &now());
    Ok(free(&folder, &name, extension))
}

/// The last ones, the newest first.
pub fn last(folder: &Path, most: usize) -> Vec<PathBuf> {
    let is_one = |p: &PathBuf| {
        let name = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        (name.ends_with(".png") || name.ends_with(".mp4")) && !name.ends_with(".recording.mp4")
    };
    let when = |p: &PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
    let mut all: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(is_one).map(|p| (when(&p), p)).collect();
    all.sort_by(|a, b| b.cmp(a));
    all.into_iter().take(most).map(|(_, p)| p).collect()
}

pub fn is_video(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4"))
}

/// Minutes and seconds, and hours when there are any.
pub fn length(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_game_can_have_a_folder() {
        assert_eq!(as_name("NieR: Automata"), "NieR Automata");
        assert_eq!((as_name("What?.. "), as_name(r"\/:*")), ("What".into(), tr("Game", "Juego").into()));
        assert_eq!(as_name(&"a".repeat(300)).len(), 80);
    }

    #[test]
    fn only_what_is_finished_is_shown_and_the_newest_first() {
        let folder = std::env::temp_dir().join(format!("rustwin-game-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["a.png", "b.mp4", "c.recording.mp4", "d.txt"] {
            std::fs::write(folder.join(name), "x").unwrap();
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        let names: Vec<String> = last(&folder, 5).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!((names, last(&folder, 1).len()), (vec!["b.mp4".to_owned(), "a.png".into()], 1));
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(last(&folder, 5).is_empty() && is_video(Path::new("a.MP4")));
    }
}
