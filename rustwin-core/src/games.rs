//! Which programs are games.

use crate::tasks::fills;
use crate::wheel::may_be_game;
use crate::win::{file_description, window_text};
use std::path::Path;
use windows::Win32::Foundation::HWND;

/// Where the stores put the games.
const LIBRARIES: [&str; 12] = [
    r"\steamapps\common\", r"\epic games\", r"\xboxgames\", r"\riot games\", r"\gog galaxy\games\", r"\gog games\", r"\ubisoft game launcher\games\", r"\ea games\",
    r"\origin games\", r"\rockstar games\", r"\battle.net games\", r"\world of warcraft\",
];

/// In those folders, but not games.
const NOT_GAMES: [&str; 9] = [r"\launcher\", r"\riot client\", r"\wallpaper_engine\", r"\steamvr\", r"\directxredist\", r"\soundpad\", r"\borderless", r"\crashreport", r"\redist\"];

/// Whether a program is where a store of games put it. `path` in lower case.
pub fn is_in_a_library(path: &str) -> bool {
    LIBRARIES.iter().any(|l| path.contains(l)) && !NOT_GAMES.iter().any(|n| path.contains(n))
}

/// Whether a window is that of a game: one of a store, or what fills the screen and is not known for something else.
pub fn is_game(window: HWND, program: &Path) -> bool {
    let name = program.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    is_in_a_library(&program.to_string_lossy().to_lowercase()) || fills(window).is_some() && may_be_game(&name) && !name.starts_with("rustwin-")
}

/// What a game is called. The folder that a store gave it says it better than the program, which may be called anything.
pub fn name(window: HWND, program: &Path) -> String {
    let file = || program.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let from_store = in_library(&program.to_string_lossy());
    let said = || file_description(program).filter(|d| !GENERIC.contains(&d.as_str()) && !d.trim().is_empty());
    let title = || Some(window_text(window)).filter(|t| !t.trim().is_empty());
    clean(&from_store.or_else(said).or_else(title).unwrap_or_else(file))
}

/// What those who make games with an engine forget to change.
const GENERIC: [&str; 4] = ["BootstrapPackagedGame", "UnrealGame", "UE4Game", "Unity Playback Engine"];

/// The name of the folder that a store gave to the game of a program.
fn in_library(path: &str) -> Option<String> {
    library_folder(path)?.rsplit_once('\\').map(|(_, name)| name.to_owned())
}

/// That folder, from the beginning.
pub fn library_folder(path: &str) -> Option<String> {
    let low = path.to_lowercase();
    if !is_in_a_library(&low) {
        return None;
    }
    // The last one, for those that are inside another.
    let (at, mark) = LIBRARIES.iter().filter_map(|l| low.rfind(l).map(|at| (at, l))).max_by_key(|(at, l)| at + l.len())?;
    let long = path.get(at + mark.len()..)?.find('\\').filter(|l| *l > 0)?;
    path.get(..at + mark.len() + long).map(str::to_owned)
}

/// Without the marks of who owns the name.
pub fn clean(name: &str) -> String {
    let name = ["(TM)", "(tm)", "(R)", "(r)", "™", "®", "©"].iter().fold(name.to_owned(), |n, mark| n.replace(mark, ""));
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn games_are_called_as_in_their_store() {
        let named = |path: &str| name(HWND::default(), Path::new(path));
        assert_eq!(named(r"D:\SteamLibrary\steamapps\common\Counter-Strike Global Offensive\game\bin\win64\cs2.exe"), "Counter-Strike Global Offensive");
        assert_eq!(named(r"C:\Program Files\Epic Games\Fortnite\FortniteGame\Binaries\Win64\FortniteClient-Win64-Shipping.exe"), "Fortnite");
        assert_eq!(named(r"C:\Riot Games\League of Legends\Game\League of Legends.exe"), "League of Legends");
        // Those of nobody, by their file when it says nothing of itself.
        assert_eq!(named(r"C:\Nowhere\my game.exe"), "my game");
        assert_eq!(clean("League of Legends (TM)  Client®"), "League of Legends Client");
    }

    #[test]
    fn what_comes_with_a_store_is_not_a_game() {
        assert!(is_in_a_library(r"d:\steamlibrary\steamapps\common\hades\hades.exe"));
        assert!(!is_in_a_library(r"c:\riot games\riot client\riotclientservices.exe") && !is_in_a_library(r"c:\windows\notepad.exe"));
    }
}
