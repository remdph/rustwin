//! What tiling mode can be asked for, and with which keys. RustWin Spaces does it, and the keyboard layer brings the keys of
//! a Mac.
//!
//! With the shortcuts of Windows they go with the Windows key, as in Omarchy. With those of macOS they go with Control and
//! Option: Cmd belongs to the applications, and Option alone to the text. Windows cannot tell those two from AltGr, which
//! writes, so they are not registered: the keyboard layer knows which Option it is, and presses a [`secret`] instead.

use crate::shortcuts::{self, ALT, CTRL, Chord, SHIFT, WIN};
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum Way {
    Left,
    Right,
    Up,
    Down,
}

impl Way {
    pub const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Up, Self::Down];
}

/// How far a line goes at once.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Step {
    Little,
    Normal,
    Lot,
}

impl Step {
    /// In device-independent pixels.
    pub fn far(self) -> f32 {
        match self {
            Self::Little => 25.0,
            Self::Normal => 100.0,
            Self::Lot => 300.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TileOrder {
    /// Go to the window beside.
    Focus(Way),
    /// Change places with it.
    Swap(Way),
    /// Join its group.
    Join(Way),
    /// Take the window to the monitor beside.
    ToMonitor(Way),
    /// Take there every window of this one.
    AllToMonitor(Way),
    /// Move the line between two windows.
    Line(Way, Step),
    /// Put those that share a place side by side, or one over the other.
    Turn,
    /// Take a window out of the tiles, or put it back.
    Float,
    Full,
    /// As large as it can be without covering the bar.
    Wide,
    /// Its program fills its tile as if it was the screen.
    Inside,
    /// Small, over all the others and in every desktop.
    Pop,
    Close,
    CloseAll,
    /// Another way to put the windows of this desktop.
    Layout,
    LayoutBack,
    /// Show the windows kept apart, or hide them.
    Drawer,
    ToDrawer,
    /// Make a group of a window, or undo it.
    Group,
    /// Take a window out of its group.
    Leave,
    NextInGroup,
    PreviousInGroup,
    /// The desktop where the user was before.
    Former,
    NextMonitor,
    PreviousMonitor,
    SaveWidth,
    GiveWidth,
    Gaps,
    Square,
    Clear,
    /// Those below count from 0.
    Desktop(u8),
    /// Put the windows of this desktop in tiles, on a tape or free, in that order.
    Put(u8),
    Send(u8),
    /// The same without going there.
    SendQuietly(u8),
    InGroup(u8),
}

use TileOrder::*;

/// Those that the user can change: the name of each one after `shortcuts.tiles_`, and after `shortcuts.mactiles_`.
pub const NAMED: [(&str, TileOrder); 46] = [
    ("focus_left", Focus(Way::Left)),
    ("focus_right", Focus(Way::Right)),
    ("focus_up", Focus(Way::Up)),
    ("focus_down", Focus(Way::Down)),
    ("swap_left", Swap(Way::Left)),
    ("swap_right", Swap(Way::Right)),
    ("swap_up", Swap(Way::Up)),
    ("swap_down", Swap(Way::Down)),
    ("line_left", Line(Way::Left, Step::Normal)),
    ("line_right", Line(Way::Right, Step::Normal)),
    ("line_up", Line(Way::Up, Step::Normal)),
    ("line_down", Line(Way::Down, Step::Normal)),
    ("turn", Turn),
    ("float", Float),
    ("full", Full),
    ("wide", Wide),
    ("inside", Inside),
    ("pop", Pop),
    ("close", Close),
    ("close_all", CloseAll),
    ("layout", Layout),
    ("layout_back", LayoutBack),
    ("drawer", Drawer),
    ("to_drawer", ToDrawer),
    ("group", Group),
    ("leave", Leave),
    ("next_in_group", NextInGroup),
    ("previous_in_group", PreviousInGroup),
    ("join_left", Join(Way::Left)),
    ("join_right", Join(Way::Right)),
    ("join_up", Join(Way::Up)),
    ("join_down", Join(Way::Down)),
    ("former", Former),
    ("next_monitor", NextMonitor),
    ("previous_monitor", PreviousMonitor),
    ("to_monitor_left", ToMonitor(Way::Left)),
    ("to_monitor_right", ToMonitor(Way::Right)),
    ("to_monitor_up", ToMonitor(Way::Up)),
    ("to_monitor_down", ToMonitor(Way::Down)),
    ("all_to_monitor_left", AllToMonitor(Way::Left)),
    ("all_to_monitor_right", AllToMonitor(Way::Right)),
    ("save_width", SaveWidth),
    ("give_width", GiveWidth),
    ("gaps", Gaps),
    ("square", Square),
    ("clear", Clear),
];

/// How many desktops and windows of a group have a number.
const DESKTOPS: u8 = 10;
const IN_GROUP: u8 = 5;

/// Everything there is, always in the same order.
static ALL: LazyLock<Vec<TileOrder>> = LazyLock::new(|| {
    let mut all: Vec<TileOrder> = NAMED.iter().map(|(_, order)| *order).collect();
    for way in Way::ALL {
        all.extend([Line(way, Step::Little), Line(way, Step::Lot)]);
    }
    all.extend((0..DESKTOPS).flat_map(|n| [Desktop(n), Send(n), SendQuietly(n)]));
    all.extend((0..IN_GROUP).map(InGroup));
    all.extend((0..3).map(Put));
    all
});

pub fn all() -> &'static [TileOrder] {
    &ALL
}

impl TileOrder {
    pub fn code(self) -> usize {
        ALL.iter().position(|o| *o == self).expect("every order is in the list")
    }

    pub fn from_code(code: usize) -> Option<Self> {
        ALL.get(code).copied()
    }

    /// Whether holding the keys down goes on doing it.
    pub fn repeats(self) -> bool {
        matches!(self, Focus(_) | Swap(_) | Line(..) | NextInGroup | PreviousInGroup)
    }
}

/// Keys that no keyboard has, for what the keyboard layer asks for. Windows keeps F24 for itself, and some of those with only
/// Ctrl and its own key.
pub fn secret(order: TileOrder) -> Chord {
    const F13: u16 = 0x7C;
    const KEYS: usize = 11;
    const HELD: [u8; 9] = [
        CTRL | ALT,
        CTRL | ALT | SHIFT,
        CTRL | ALT | WIN,
        CTRL | ALT | SHIFT | WIN,
        CTRL | SHIFT,
        ALT | SHIFT,
        ALT | WIN,
        CTRL | SHIFT | WIN,
        ALT | SHIFT | WIN,
    ];
    let code = order.code();
    Chord { mods: HELD[code / KEYS], key: F13 + (code % KEYS) as u16 }
}

/// The number of a desktop or of a window in its group: the tenth is 0.
fn digit(n: u8) -> u16 {
    b'0' as u16 + ((n + 1) % 10) as u16
}

/// Every one with its keys as they are now. `mac`: those for the shortcuts of macOS, where Alt is Option and Win is Cmd.
pub fn keys(mac: bool) -> Vec<(TileOrder, Chord)> {
    let mut all = Vec::new();
    for (name, order) in NAMED {
        for chord in shortcuts::chords(&format!("{}{name}", if mac { "mactiles_" } else { "tiles_" })) {
            all.push((order, chord));
            if let Line(way, _) = order {
                let (little, lot) = if mac { (WIN, None) } else { (ALT, Some(CTRL)) };
                all.extend([(Step::Little, Some(little)), (Step::Lot, lot)].into_iter().filter_map(|(step, held)| {
                    let held = held.filter(|held| chord.mods & held == 0)?;
                    Some((Line(way, step), Chord { mods: chord.mods | held, ..chord }))
                }));
            }
        }
    }
    // The same that is held in all the rest, and what Omarchy calls Alt.
    let (base, second) = if mac { (CTRL | ALT, WIN) } else { (WIN, ALT) };
    for n in 0..DESKTOPS {
        let key = digit(n);
        all.extend([(Desktop(n), base), (Send(n), base | SHIFT), (SendQuietly(n), base | SHIFT | second)].map(|(order, mods)| (order, Chord { mods, key })));
    }
    all.extend((0..IN_GROUP).map(|n| (InGroup(n), Chord { mods: base | second, key: digit(n) })));
    // The user may have given the keys of one to another.
    let mut seen = std::collections::HashSet::new();
    all.retain(|(_, chord)| seen.insert(*chord));
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn each_one_has_a_number_and_a_secret_of_its_own() {
        let secrets: HashSet<Chord> = all().iter().map(|o| secret(*o)).collect();
        assert_eq!(secrets.len(), all().len());
        for (i, order) in all().iter().enumerate() {
            assert_eq!((order.code(), TileOrder::from_code(i)), (i, Some(*order)));
        }
        assert_eq!(TileOrder::from_code(all().len()), None);
    }

    #[test]
    fn they_have_different_keys_at_first() {
        for mac in [false, true] {
            let keys = keys(mac);
            // A name without keys is one that only some keyboards have.
            let without: Vec<&TileOrder> = all().iter().filter(|o| !keys.iter().any(|(k, _)| k == *o)).collect();
            assert!(without.iter().all(|o| mac && matches!(o, Line(_, Step::Lot) | AllToMonitor(_)) || matches!(o, Put(_))), "{mac} {without:?}");
            let named: usize = NAMED.iter().map(|(name, _)| shortcuts::chords(&format!("{}{name}", if mac { "mactiles_" } else { "tiles_" })).len()).sum();
            let lines = Way::ALL.len() * if mac { 1 } else { 2 };
            assert_eq!(keys.len(), named + lines + DESKTOPS as usize * 3 + IN_GROUP as usize, "two of them have the same keys: {mac}");
        }
    }

    /// Windows keeps some for itself, and those of a Mac leave alone what is of the applications and of the text.
    #[test]
    fn nobody_else_has_them() {
        let lock = Chord { mods: WIN, key: b'L' as u16 };
        assert!(keys(false).iter().all(|(_, c)| *c != lock));
        for (order, chord) in keys(true) {
            assert_eq!(chord.mods & (CTRL | ALT), CTRL | ALT, "{order:?}");
        }
        let taken = |mac: bool, own: &[(TileOrder, Chord)]| -> Vec<String> {
            let others = shortcuts::items().map(|i| i.path.trim_start_matches(shortcuts::PREFIX)).filter(|n| !shortcuts::group(n).ends_with("tiles"));
            // Control and Option reach Windows as Ctrl and Alt.
            let others = others.filter(|n| shortcuts::is_everywhere(shortcuts::group(n)) || mac && shortcuts::is_mac(shortcuts::group(n)));
            // Those that put a window in a part of the screen rest while this is on.
            let others = others.filter(|n| !["windows_left", "windows_right", "windows_up", "windows_down", "windows_fill", "windows_restore"].contains(n));
            // No key of a Mac reaches Windows as its own.
            let reaches = |n: &str, c: &Chord| !mac || shortcuts::is_mac(shortcuts::group(n)) || c.mods & WIN == 0;
            others.filter(|n| shortcuts::chords(n).iter().any(|c| reaches(n, c) && own.iter().any(|(_, k)| k == c))).map(String::from).collect()
        };
        assert_eq!((taken(false, &keys(false)), taken(true, &keys(true))), (vec![], vec![]));
    }
}
