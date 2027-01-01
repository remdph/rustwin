//! The modes of the computer: who goes first in each one, who waits and who sleeps.
//!
//! Here is only what each mode is. Who carries it out is the [`crate::supervisor`], which has the permission for it.

use rustwin_core::i18n::tr;
use rustwin_core::log;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// As Windows does it.
    #[default]
    Normal,
    Performance,
    Gaming,
}

impl Mode {
    pub const ALL: [Self; 3] = [Self::Normal, Self::Performance, Self::Gaming];

    pub fn title(self) -> &'static str {
        match self {
            Self::Normal => tr("Normal", "Normal"),
            Self::Performance => tr("Performance", "Performance"),
            Self::Gaming => "Ultra Gaming",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Self::Normal => tr("Windows shares the computer out on its own.", "Windows reparte el equipo a su manera."),
            Self::Performance => tr("All the power for what you use. What only waits in the background goes slower.", "Toda la potencia para lo que usas. Lo que solo espera de fondo va más lento."),
            Self::Gaming => tr("The game and the voice chat go first. While you play, the rest sleeps.", "El juego y el chat de voz van primero. Mientras juegas, lo demás duerme."),
        }
    }

    pub fn glyph(self) -> char {
        match self {
            Self::Normal => '\u{E9E9}',
            Self::Performance => '\u{EC4A}',
            Self::Gaming => '\u{E7FC}',
        }
    }
}

/// What is done with an application.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Treatment {
    First,
    Runs,
    Slow,
    Sleeps,
}

impl Treatment {
    pub const ALL: [Self; 4] = [Self::First, Self::Runs, Self::Slow, Self::Sleeps];

    pub fn title(self) -> &'static str {
        match self {
            Self::First => tr("First", "Primero"),
            Self::Runs => tr("Normal", "Normal"),
            Self::Slow => tr("Slow", "Lento"),
            Self::Sleeps => tr("Sleeps", "Duerme"),
        }
    }
}

/// What an application is for the modes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Nature {
    /// The desktop or Windows would stop without it. Nothing touches it.
    Needed,
    /// It serves the game or the devices: keyboards, sound, stores of games…
    Helper,
    Game,
    Voice,
    Other,
}

/// By the beginning of their name.
const VOICE: [&str; 6] = ["discord", "vesktop", "ts3client", "teamspeak", "mumble", "guilded"];

/// By the beginning of their name. Those that listen to the keyboard or the mouse would make them stutter if they slept. The
/// ones that are not here are found out: see `watch.rs`.
const HELPERS: [&str; 121] = [
    // Stores of games, which the games ask for things.
    "steam", "epicgameslauncher", "epicwebhelper", "epiconlineservices", "eosoverlay", "riotclient", "battle.net", "agent.exe", "eadesktop", "eabackground", "ealauncher", "origin", "upc.exe",
    "ubisoft", "uplay", "galaxyclient", "gog", "rockstar", "socialclub", "xboxpcapp", "gamingservices", "gamebar", "playnite", "minecraftlauncher",
    // Against cheats.
    "easyanticheat", "beservice", "vgtray", "vgc", "faceit",
    // Keyboards, mice and controllers.
    "lghub", "logi", "razer", "rzsd", "synapse", "steelseries", "icue", "corsair", "autohotkey", "powertoys", "wooting", "ds4windows", "x360ce", "joytokey", "hyperx", "magickey",
    "setpoint", "khal", "lcore", "xmousebutton", "mousewithoutborders", "glorious", "redragon", "bloody", "armoury", "asus_frame", "msi.centralserver", "dragoncenter", "alienware", "awcc", "nzxt", "roccat",
    "swarm", "turtlebeach", "coolermaster", "masterplus", "ngenuity", "pulsar", "viaapp", "vial", "wacom", "wtablet", "huion", "xppen", "pentablet", "opentabletdriver", "rewasd", "kanata",
    // They wait for a key, or for the mouse, to do something.
    "ditto", "sharex", "lightshot", "greenshot", "snagit", "flameshot", "espanso", "textexpander", "raycast", "flow.launcher", "listary", "wgestures", "strokesplus", "displayfusion", "actualwindow", "komorebi",
    // Sound, graphics cards and what looks after the temperature.
    "nvcontainer", "nvidia", "radeon", "amdrs", "amdow", "voicemeeter", "nahimic", "sonar", "equalizerapo", "msiafterburner", "rtss", "hwinfo", "fancontrol",
    // Recording the game, and private networks.
    "obs64", "streamlabs", "wireguard", "openvpn", "tailscale", "nordvpn", "expressvpn", "protonvpn", "cyberghost", "surfshark",
    // What joins a virtual machine, or a remote desktop, with its other side.
    "vmtoolsd", "vboxtray", "prl_", "parsec", "sunshine",
];

/// Where the stores put the games.
const LIBRARIES: [&str; 12] = [
    r"\steamapps\common\", r"\epic games\", r"\xboxgames\", r"\riot games\", r"\gog galaxy\games\", r"\gog games\", r"\ubisoft game launcher\games\", r"\ea games\",
    r"\origin games\", r"\rockstar games\", r"\battle.net games\", r"\world of warcraft\",
];

/// In those folders, but not games.
const NOT_GAMES: [&str; 9] = [r"\launcher\", r"\riot client\", r"\wallpaper_engine\", r"\steamvr\", r"\directxredist\", r"\soundpad\", r"\borderless", r"\crashreport", r"\redist\"];

/// They fill the screen with something that is not a game.
const PLAYERS: [&str; 18] = [
    "chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "opera.exe", "vivaldi.exe", "zen.exe", "arc.exe", "vlc.exe", "mpc-hc64.exe", "mpv.exe", "potplayermini64.exe", "powerpnt.exe",
    "netflix.exe", "spotify.exe", "code.exe", "mstsc.exe", "vmware.exe",
];

pub fn may_be_game(key: &str) -> bool {
    !PLAYERS.contains(&key)
}

/// The name an application is known by, whatever the version and the folder it is in.
pub fn key(name: &str) -> String {
    name.to_lowercase()
}

pub fn nature(key: &str, path: &str) -> Nature {
    let path = path.to_lowercase();
    let windows = std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into()).to_lowercase();
    if path.is_empty() || key.starts_with("rustwin-") || path.starts_with(&format!(r"{windows}\")) || path.contains(r"\windows defender") {
        return Nature::Needed;
    }
    if VOICE.iter().any(|v| key.starts_with(v)) {
        return Nature::Voice;
    }
    if LIBRARIES.iter().any(|l| path.contains(l)) && !NOT_GAMES.iter().any(|n| path.contains(n)) && !HELPERS.iter().any(|h| key.starts_with(h)) {
        return Nature::Game;
    }
    if HELPERS.iter().any(|h| key.starts_with(h)) || [r"\nvidia corporation\", r"\amd\", r"\realtek\", r"\intel\"].iter().any(|m| path.contains(m)) {
        return Nature::Helper;
    }
    Nature::Other
}

/// What a mode does with an application of which the user has said nothing.
pub fn usual(mode: Mode, nature: Nature, has_window: bool) -> Treatment {
    match (mode, nature) {
        (Mode::Normal, _) | (_, Nature::Needed | Nature::Helper) => Treatment::Runs,
        (_, Nature::Game | Nature::Voice) => Treatment::First,
        (Mode::Performance, Nature::Other) => if has_window { Treatment::Runs } else { Treatment::Slow },
        (Mode::Gaming, Nature::Other) => Treatment::Sleeps,
    }
}

/// Services of Windows that can wait while someone plays.
pub const PATIENT: [&str; 8] = ["WSearch", "SysMain", "DiagTrack", "DoSvc", "BITS", "wuauserv", "PcaSvc", "MapsBroker"];

/// What the user has chosen for a mode. What is missing is as it comes.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Chosen {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait: Option<bool>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub apps: BTreeMap<String, Treatment>,
    /// Whether each service stops.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub services: BTreeMap<String, bool>,
}

/// What a mode does, once everything is decided.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    pub mode: Mode,
    /// The plan of Windows that saves nothing.
    pub plan: bool,
    /// The graphics card always at its best.
    pub card: bool,
    /// What sleeps gives its memory back.
    pub memory: bool,
    /// Nobody sleeps until there is a game.
    pub wait: bool,
    pub apps: BTreeMap<String, Treatment>,
    /// Those that stop.
    pub services: Vec<String>,
    /// Nobody is treated like this, to see whether that is what goes wrong.
    pub without: Option<Treatment>,
}

impl Options {
    pub fn of(mode: Mode, chosen: &Chosen) -> Self {
        let (some, all) = (mode != Mode::Normal, mode == Mode::Gaming);
        let stops = |name: &str| chosen.services.get(name).copied().unwrap_or(all && PATIENT.contains(&name));
        let mut services: Vec<String> = PATIENT.iter().map(|s| s.to_string()).chain(chosen.services.keys().cloned()).filter(|s| stops(s)).collect();
        services.sort();
        services.dedup();
        Self {
            mode,
            plan: chosen.plan.unwrap_or(some),
            card: chosen.card.unwrap_or(all),
            memory: chosen.memory.unwrap_or(all),
            wait: chosen.wait.unwrap_or(all),
            apps: chosen.apps.clone(),
            services,
            without: None,
        }
    }

    pub fn treatment(&self, key: &str, nature: Nature, has_window: bool) -> Treatment {
        if nature == Nature::Needed {
            return Treatment::Runs;
        }
        self.apps.get(key).copied().unwrap_or_else(|| usual(self.mode, nature, has_window))
    }

    /// Whether it has something to do with the processes.
    pub fn looks_after_processes(&self) -> bool {
        self.mode != Mode::Normal || self.apps.values().any(|t| *t != Treatment::Runs)
    }
}

/// All of it, as it is kept.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Tuning {
    pub mode: Mode,
    pub modes: BTreeMap<Mode, Chosen>,
}

fn file() -> PathBuf {
    log::data_dir().join("tuning.json")
}

impl Tuning {
    pub fn load() -> Self {
        let text = std::fs::read_to_string(file()).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    pub fn save(&self) {
        let written = serde_json::to_value(self).map_err(|e| e.to_string()).and_then(|v| rustwin_core::config::write_json(&file(), &v).map_err(|e| e.to_string()));
        if let Err(e) = written {
            log!("tuning: {e}");
        }
    }

    pub fn options(&self, mode: Mode) -> Options {
        Options::of(mode, self.modes.get(&mode).unwrap_or(&Chosen::default()))
    }

    pub fn chosen(&mut self, mode: Mode) -> &mut Chosen {
        self.modes.entry(mode).or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_who() {
        let of = |name: &str, path: &str| nature(&key(name), path);
        assert_eq!(of("Discord.exe", r"C:\Users\a\AppData\Local\Discord\app-1.0.9\Discord.exe"), Nature::Voice);
        assert_eq!(of("DiscordSystemHelper.exe", r"C:\Users\a\AppData\Local\Discord\app-1.0.9\DiscordSystemHelper.exe"), Nature::Voice);
        assert_eq!(of("vmtoolsd.exe", r"C:\Program Files\VMware\VMware Tools\vmtoolsd.exe"), Nature::Helper);
        assert_eq!(of("cs2.exe", r"D:\SteamLibrary\steamapps\common\Counter-Strike Global Offensive\game\bin\win64\cs2.exe"), Nature::Game);
        assert_eq!(of("wallpaper64.exe", r"D:\SteamLibrary\steamapps\common\wallpaper_engine\wallpaper64.exe"), Nature::Other);
        assert_eq!(of("steamwebhelper.exe", r"C:\Program Files (x86)\Steam\bin\cef\steamwebhelper.exe"), Nature::Helper);
        assert_eq!(of("EpicGamesLauncher.exe", r"C:\Program Files (x86)\Epic Games\Launcher\Portal\EpicGamesLauncher.exe"), Nature::Helper);
        // They are next to the games, and go on when none is open.
        assert_eq!(of("EpicOnlineServicesUserHelper.exe", r"C:\Program Files (x86)\Epic Games\Epic Online Services\service\EpicOnlineServicesUserHelper.exe"), Nature::Helper);
        assert_eq!(of("EOSOverlayRenderer-Win64-Shipping.exe", r"C:\Program Files (x86)\Epic Games\Epic Online Services\managedArtifacts\a\EOSOverlayRenderer-Win64-Shipping.exe"), Nature::Helper);
        assert_eq!(of("FortniteClient-Win64-Shipping.exe", r"C:\Program Files\Epic Games\Fortnite\FortniteGame\Binaries\Win64\FortniteClient-Win64-Shipping.exe"), Nature::Game);
        assert_eq!(of("RiotClientServices.exe", r"C:\Riot Games\Riot Client\RiotClientServices.exe"), Nature::Helper);
        assert_eq!(of("dwm.exe", r"C:\Windows\System32\dwm.exe"), Nature::Needed);
        assert_eq!(of("rustwin-dock.exe", r"C:\Users\a\AppData\Local\Programs\RustWin\rustwin-dock.exe"), Nature::Needed);
        assert_eq!(of("lsass.exe", ""), Nature::Needed);
        assert_eq!(of("lghub_agent.exe", r"C:\Program Files\LGHUB\lghub_agent.exe"), Nature::Helper);
        assert_eq!(of("chrome.exe", r"C:\Program Files\Google\Chrome\Application\chrome.exe"), Nature::Other);
        assert!(!may_be_game("chrome.exe") && may_be_game("minecraft.exe"));
    }

    #[test]
    fn each_mode_does_its_own_unless_told_otherwise() {
        let mut tuning = Tuning::default();
        let normal = tuning.options(Mode::Normal);
        assert!(!normal.plan && !normal.card && normal.services.is_empty() && !normal.looks_after_processes());
        let gaming = tuning.options(Mode::Gaming);
        assert!(gaming.plan && gaming.card && gaming.memory && gaming.wait && gaming.services.len() == PATIENT.len());
        assert_eq!(gaming.treatment("chrome.exe", Nature::Other, true), Treatment::Sleeps);
        assert_eq!(gaming.treatment("discord.exe", Nature::Voice, true), Treatment::First);
        // What is needed never changes, whatever the file says.
        tuning.chosen(Mode::Gaming).apps.insert("dwm.exe".into(), Treatment::Sleeps);
        tuning.chosen(Mode::Gaming).apps.insert("spotify.exe".into(), Treatment::Runs);
        tuning.chosen(Mode::Gaming).services.insert("WSearch".into(), false);
        tuning.chosen(Mode::Gaming).services.insert("MySQL80".into(), true);
        let gaming = tuning.options(Mode::Gaming);
        assert_eq!(gaming.treatment("dwm.exe", Nature::Needed, false), Treatment::Runs);
        assert_eq!(gaming.treatment("spotify.exe", Nature::Other, true), Treatment::Runs);
        assert!(!gaming.services.contains(&"WSearch".into()) && gaming.services.contains(&"MySQL80".into()));
        let performance = tuning.options(Mode::Performance);
        assert_eq!(performance.treatment("updater.exe", Nature::Other, false), Treatment::Slow);
        assert_eq!(performance.treatment("code.exe", Nature::Other, true), Treatment::Runs);
    }

    #[test]
    fn only_what_was_chosen_is_kept() {
        let mut tuning = Tuning { mode: Mode::Gaming, ..Default::default() };
        tuning.chosen(Mode::Gaming).card = Some(false);
        let text = serde_json::to_string(&tuning).unwrap();
        assert_eq!(text, r#"{"mode":"gaming","modes":{"gaming":{"card":false}}}"#);
        assert_eq!(serde_json::from_str::<Tuning>(&text).unwrap(), tuning);
        // A file from the future, or by hand, does not break it.
        assert_eq!(serde_json::from_str::<Tuning>(r#"{"other":1}"#).unwrap(), Tuning::default());
    }
}
