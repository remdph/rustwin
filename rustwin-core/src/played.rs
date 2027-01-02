//! The games the user has played, the last one first, and how to open each one again.
//!
//! The desktop writes down those it sees. About the ones from before, Steam and the game bar of Windows know.

use crate::games::{self, library_folder};
use crate::i18n::{fill, tr};
use crate::reg::{self, HKCU, HKLM};
use crate::win::{process_path, window_pid};
use crate::{config, dates, log, process, tasks};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{FILETIME, HWND, SYSTEMTIME};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

/// How many are remembered.
const MOST: usize = 40;
/// Between 1601, where Windows begins to count, and 1970, in seconds.
const WINDOWS: u64 = 11_644_473_600;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
struct Seen {
    name: String,
    program: String,
    /// How the Store calls it, if it is from there.
    #[serde(skip_serializing_if = "String::is_empty")]
    app: String,
    /// Seconds since 1970.
    when: u64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
struct Memory {
    games: Vec<Seen>,
    /// Those that the user took out, and when. They come back when they are played again.
    gone: BTreeMap<String, u64>,
}

/// One of them, with what is known of it from everywhere.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Game {
    /// Its folder in lower case, or its program when nobody gave it one.
    pub key: String,
    pub name: String,
    /// What has its icon.
    pub picture: String,
    pub when: u64,
    pub running: bool,
    program: String,
    app: String,
    steam: Option<u32>,
}

fn file() -> PathBuf {
    log::data_dir().join("played.json")
}

fn read() -> Memory {
    std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn write(memory: &Memory) {
    let written = serde_json::to_value(memory).map_err(std::io::Error::from).and_then(|v| config::write_json(&file(), &v));
    if let Err(e) = written {
        log!("played.json: {e}");
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// How a game is known: by its folder, whatever program of it is running.
pub fn key(program: &str) -> String {
    library_folder(program).unwrap_or_else(|| program.to_owned()).to_lowercase()
}

/// Writes down that the game of a window is being played, if it is one. It reads and writes files.
pub fn note(window: HWND) {
    let pid = window_pid(window);
    let Some(program) = process_path(pid).filter(|p| games::is_game(window, p)) else { return };
    let path = program.to_string_lossy().into_owned();
    // What comes with Windows may fill the screen, and is not for playing.
    if std::env::var("SystemRoot").is_ok_and(|w| path.to_lowercase().starts_with(&format!(r"{}\", w.to_lowercase()))) {
        return;
    }
    let app = tasks::package_aumid(pid).unwrap_or_default();
    let mut memory = read();
    let seen = Seen { name: games::name(window, &program), program: path, app, when: now() };
    log!("played: {}", seen.name);
    memory.games.retain(|g| key(&g.program) != key(&seen.program));
    memory.games.insert(0, seen);
    memory.games.truncate(MOST);
    write(&memory);
}

/// Takes one out of the list, until it is played again.
pub fn forget(game: &Game) {
    let mut memory = read();
    memory.games.retain(|g| key(&g.program) != game.key);
    memory.gone.insert(game.key.clone(), now());
    write(&memory);
}

/// The last ones. It reads files, and looks at the windows that are open.
pub fn last(most: usize) -> Vec<Game> {
    let memory = read();
    let own = memory.games.iter().map(|g| Game { key: key(&g.program), name: g.name.clone(), picture: g.program.clone(), when: g.when, program: g.program.clone(), app: g.app.clone(), ..Game::default() });
    let mut all = together(own.chain(of_steam()).chain(of_windows()), &memory.gone);
    all.retain(|g| !g.program.is_empty() && Path::new(&g.program).is_file() || g.steam.is_some() || !g.app.is_empty());
    all.truncate(most);
    let open: Vec<String> = tasks::app_windows().into_iter().filter_map(|w| process_path(window_pid(w))).map(|p| key(&p.to_string_lossy())).collect();
    all.iter_mut().for_each(|g| g.running = open.contains(&g.key));
    all
}

/// One of each, with the best of what each one said, and the last one first.
fn together(all: impl Iterator<Item = Game>, gone: &BTreeMap<String, u64>) -> Vec<Game> {
    let mut out: Vec<Game> = Vec::new();
    for game in all {
        let Some(known) = out.iter_mut().find(|g| g.key == game.key) else {
            out.push(game);
            continue;
        };
        // The first who spoke is the one that saw it.
        if known.program.is_empty() && !game.program.is_empty() {
            (known.program, known.picture) = (game.program, game.picture);
        }
        if game.steam.is_some() {
            (known.steam, known.name) = (game.steam, game.name);
        }
        known.when = known.when.max(game.when);
    }
    out.retain(|g| g.when > gone.get(&g.key).copied().unwrap_or(0));
    out.sort_by(|a, b| b.when.cmp(&a.when).then_with(|| a.name.cmp(&b.name)));
    out
}

/// What a file of Steam says about something: `"name"   "value"`.
fn said<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let mut parts = line.trim().split('"').skip(1).step_by(2);
        (parts.next()? == name).then(|| parts.next()).flatten()
    })
}

/// The folders where Steam puts games, one in each disk.
fn libraries() -> Vec<PathBuf> {
    let Some(steam) = reg::string(HKCU, r"Software\Valve\Steam", "SteamPath").map(|p| PathBuf::from(p.replace('/', r"\"))) else { return Vec::new() };
    let list = std::fs::read_to_string(steam.join(r"steamapps\libraryfolders.vdf")).unwrap_or_default();
    let others = list.lines().filter_map(|l| said(l, "path")).map(|p| PathBuf::from(p.replace(r"\\", r"\")));
    let mut all: Vec<PathBuf> = std::iter::once(steam).chain(others).map(|p| p.join("steamapps")).collect();
    let mut seen = Vec::new();
    all.retain(|p| {
        let low = p.to_string_lossy().to_lowercase();
        let new = !seen.contains(&low);
        seen.push(low);
        new
    });
    all
}

fn of_steam() -> Vec<Game> {
    let files = |folder: &PathBuf| std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "acf")).collect::<Vec<_>>();
    let game = |folder: &Path, text: &str| {
        let number: u32 = said(text, "appid")?.parse().ok()?;
        let when = said(text, "LastPlayed")?.parse().ok().filter(|w| *w > 0)?;
        let inside = folder.join("common").join(said(text, "installdir")?).to_string_lossy().into_owned();
        // With something inside, for it not to be a tool, such as the one that plays games of another system.
        games::is_in_a_library(&format!(r"{}\game.exe", inside.to_lowercase())).then_some(())?;
        let picture = reg::string(HKLM, &format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Steam App {number}"), "DisplayIcon").unwrap_or_default();
        Some(Game { key: inside.to_lowercase(), name: games::clean(said(text, "name")?), picture, when, steam: Some(number), ..Game::default() })
    };
    libraries().iter().flat_map(|folder| files(folder).into_iter().filter_map(|f| game(folder, &std::fs::read_to_string(f).ok()?)).collect::<Vec<_>>()).collect()
}

/// Those that the game bar of Windows saw, when it worked.
fn of_windows() -> Vec<Game> {
    const KEY: &str = r"System\GameConfigStore\Children";
    let game = |name: String| {
        let inside = format!(r"{KEY}\{name}");
        let program = reg::string(HKCU, &inside, "MatchedExeFullPath").filter(|p| !p.is_empty())?;
        let when = (reg::qword(HKCU, &inside, "LastAccessed")? / 10_000_000).checked_sub(WINDOWS)?;
        Some(Game { key: key(&program), name: games::name(HWND::default(), Path::new(&program)), picture: program.clone(), when, program, ..Game::default() })
    };
    reg::keys(HKCU, KEY).into_iter().filter_map(game).collect()
}

// To play again.

impl Game {
    /// A window of it.
    fn window(&self) -> Option<HWND> {
        tasks::app_windows().into_iter().find(|w| process_path(window_pid(*w)).is_some_and(|p| key(&p.to_string_lossy()) == self.key))
    }

    /// Goes to it, or opens it as its store does: many do not work when they are opened on their own. It takes a moment.
    pub fn play(&self) -> bool {
        if let Some(window) = self.window() {
            tasks::focus(window);
            return true;
        }
        let folder = Path::new(&self.key);
        let how = self.steam.map(|n| format!("steam://rungameid/{n}"))
            .or_else(|| (!self.app.is_empty()).then(|| tasks::apps_folder(&self.app)))
            .or_else(|| epic(folder))
            .or_else(|| shortcut(&self.name, &self.key));
        log!("play {} with {}", self.name, how.as_deref().unwrap_or("its program"));
        if let Some(how) = how {
            return process::open(None, &how, "");
        }
        // Those of Xbox have who opens them at their side.
        let program = Path::new(&self.program);
        let helper = program.with_file_name("gamelaunchhelper.exe");
        process::open_at_home(if helper.is_file() { &helper } else { program })
    }

    /// When it was played, in a few words.
    pub fn ago(&self) -> String {
        if self.running {
            return tr("Running", "En marcha").into();
        }
        match day(now()) - day(self.when) {
            ..=0 => tr("Today", "Hoy").into(),
            1 => tr("Yesterday", "Ayer").into(),
            days => fill(tr("{} days ago", "Hace {} días"), &[&days.to_string()]),
        }
    }
}

/// The day of a moment where the user is.
fn day(when: u64) -> dates::Day {
    let ticks = (when + WINDOWS) * 10_000_000;
    let file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut there, mut here) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    let _ = unsafe { FileTimeToSystemTime(&file, &mut there).and_then(|()| SystemTimeToTzSpecificLocalTime(None, &there, &mut here)) };
    dates::day(here.wYear.into(), here.wMonth.into(), here.wDay.into())
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct Item {
    install_location: String,
    catalog_namespace: String,
    catalog_item_id: String,
    app_name: String,
}

/// How Epic opens the game of a folder.
fn epic(folder: &Path) -> Option<String> {
    let list = PathBuf::from(std::env::var_os("ProgramData")?).join(r"Epic\EpicGamesLauncher\Data\Manifests");
    let items = std::fs::read_dir(list).ok()?.flatten().filter(|f| f.path().extension().is_some_and(|e| e == "item"));
    let same = |i: &Item| Path::new(&i.install_location.replace('/', r"\").to_lowercase()) == folder;
    let item = items.filter_map(|f| serde_json::from_str::<Item>(&std::fs::read_to_string(f.path()).ok()?).ok()).find(same)?;
    Some(format!("com.epicgames.launcher://apps/{}%3A{}%3A{}?action=launch&silent=true", item.catalog_namespace, item.catalog_item_id, item.app_name))
}

/// Only letters and numbers, to compare names.
fn bare(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// What a shortcut to an address opens, if it is that of a game: by its name, or by having its icon in the folder.
fn address(file: &str, text: &str, name: &str, folder: &str) -> Option<String> {
    let line = |what: &str| text.lines().find_map(|l| l.trim().strip_prefix(what));
    let same = bare(file) == bare(name) || line("IconFile=").is_some_and(|i| i.to_lowercase().starts_with(&format!(r"{folder}\")));
    // One to a page is not to play.
    line("URL=").filter(|u| same && !u.starts_with("http") && u.contains("://")).map(str::to_owned)
}

/// The shortcut that the store of a game left in the Start menu or on the desktop.
fn shortcut(name: &str, folder: &str) -> Option<String> {
    let at = |variable: &str, rest: &str| std::env::var_os(variable).map(|v| PathBuf::from(v).join(rest));
    const MENU: &str = r"Microsoft\Windows\Start Menu\Programs";
    let places = [at("APPDATA", MENU), at("ProgramData", MENU), at("USERPROFILE", "Desktop"), at("PUBLIC", "Desktop")];
    places.into_iter().flatten().find_map(|p| shortcut_in(&p, name, folder, 3))
}

fn shortcut_in(place: &Path, name: &str, folder: &str, deep: u32) -> Option<String> {
    let all: Vec<PathBuf> = std::fs::read_dir(place).ok()?.flatten().map(|f| f.path()).collect();
    let here = all.iter().find_map(|file| {
        let stem = file.file_stem()?.to_string_lossy();
        match file.extension()?.to_string_lossy().to_lowercase().as_str() {
            "lnk" if bare(&stem) == bare(name) => Some(file.to_string_lossy().into_owned()),
            "url" => address(&stem, &String::from_utf8_lossy(&std::fs::read(file).ok()?), name, folder),
            _ => None,
        }
    });
    here.or_else(|| all.iter().filter(|f| deep > 0 && f.is_dir()).find_map(|f| shortcut_in(f, name, folder, deep - 1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(program: &str, when: u64) -> Game {
        Game { key: key(program), name: "As it was seen".into(), picture: program.into(), when, program: program.into(), ..Game::default() }
    }

    #[test]
    fn each_game_is_once_with_the_best_of_what_is_known() {
        let steam = Game { key: key(r"D:\Steam\steamapps\common\Hades\x64\Hades.exe"), name: "Hades".into(), picture: "icon.ico".into(), when: 900, steam: Some(1145360), ..Game::default() };
        let (client, match_) = (r"C:\Riot Games\League of Legends\LeagueClientUx.exe", r"C:\Riot Games\League of Legends\Game\League of Legends.exe");
        let all = [game(r"D:\Steam\steamapps\common\Hades\x64\Hades.exe", 500), game(client, 300), steam.clone(), game(match_, 700), game(r"C:\Else\old.exe", 100)];
        let found = together(all.into_iter(), &BTreeMap::new());
        assert_eq!(found.iter().map(|g| g.when).collect::<Vec<_>>(), [900, 700, 100]);
        assert_eq!((found[0].name.as_str(), found[0].steam, found[0].picture.as_str()), ("Hades", Some(1145360), r"D:\Steam\steamapps\common\Hades\x64\Hades.exe"));
        assert_eq!(found[1].program, client);
        // Steam alone also knows enough.
        assert_eq!(together([steam].into_iter(), &BTreeMap::new())[0].picture, "icon.ico");
    }

    #[test]
    fn what_was_taken_out_comes_back_when_it_is_played() {
        let program = r"C:\Else\old.exe";
        let gone = BTreeMap::from([(key(program), 200)]);
        assert!(together([game(program, 150)].into_iter(), &gone).is_empty());
        assert_eq!(together([game(program, 250)].into_iter(), &gone).len(), 1);
    }

    #[test]
    fn what_steam_and_shortcuts_say_is_understood() {
        let text = "\"AppState\"\n{\n\t\"appid\"\t\t\"3240220\"\n\t\"name\"\t\t\"Grand Theft Auto V Enhanced\"\n\t\"LastPlayed\"\t\t\"1795976782\"\n}";
        assert_eq!((said(text, "appid"), said(text, "name"), said(text, "LastPlayed"), said(text, "installdir")), (Some("3240220"), Some("Grand Theft Auto V Enhanced"), Some("1795976782"), None));
        let url = "[InternetShortcut]\r\nURL=com.epicgames.launcher://apps/fn?action=launch\r\nIconFile=C:\\Program Files\\Epic Games\\Fortnite\\F.exe\r\n";
        let folder = r"c:\program files\epic games\fortnite";
        assert_eq!(address("Anything", url, "Other name", folder).as_deref(), Some("com.epicgames.launcher://apps/fn?action=launch"));
        assert_eq!(address("ROB RUN", "URL=steam://rungameid/1", "Rob Run", "x").as_deref(), Some("steam://rungameid/1"));
        assert!(address("Hades", "URL=https://hades.com", "Hades", "x").is_none() && address("Other", "URL=steam://rungameid/1", "Hades", "x").is_none());
    }

    #[test]
    fn days_are_those_of_the_user() {
        let today = now();
        let of = |when| Game { when, ..Game::default() }.ago();
        assert_eq!((of(today), of(today - 86_400), of(today - 9 * 86_400)), (tr("Today", "Hoy").to_owned(), tr("Yesterday", "Ayer").to_owned(), fill(tr("{} days ago", "Hace {} días"), &["9"])));
    }

    #[test]
    #[ignore = "looks at the games of this computer"]
    fn those_of_this_computer() {
        for g in last(12) {
            let how = g.steam.map(|n| format!("steam {n}")).or_else(|| epic(Path::new(&g.key))).or_else(|| shortcut(&g.name, &g.key));
            println!("JUEGO {} | {} | {:?} | {}", g.name, g.ago(), how, g.picture);
        }
    }
}
