//! The applications of RustWin. Windows does not know about them, because they are not installed anywhere, so
//! everything that lists applications asks here too.

use crate::i18n::tr;
use crate::ipc::SearchMode;
use crate::process;
use std::path::PathBuf;

/// An application of RustWin that the user can open.
#[derive(Clone, Copy, Debug)]
pub struct Component {
    /// Never changes, whatever the language or the folder.
    pub id: &'static str,
    pub name: (&'static str, &'static str),
    pub program: &'static str,
    /// Part of the search box: opened through it, although it has a program and an icon of its own.
    pub mode: Option<SearchMode>,
}

const fn app(id: &'static str, name: (&'static str, &'static str), program: &'static str) -> Component {
    Component { id, name, program, mode: None }
}

/// All of them, also those that are still to come: each one shows as soon as its program is there.
pub const ALL: &[Component] = &[
    app("rustwin:files", ("Files", "Files"), "rustwin-files.exe"),
    app("rustwin:terminal", ("Terminal", "Terminal"), process::TERMINAL),
    Component {
        id: "rustwin:search",
        name: ("Search", "Buscador"),
        program: process::SEARCH,
        mode: Some(SearchMode::Everything),
    },
    Component {
        id: "rustwin:intelligence",
        name: ("Intelligence", "Inteligencia"),
        program: "rustwin-intelligence.exe",
        mode: Some(SearchMode::Ai),
    },
    app("rustwin:capture", ("Capture", "Capturas"), process::CAPTURE),
    app("rustwin:game", ("Game Bar", "Barra de juegos"), process::GAME),
    app("rustwin:monitor", ("Monitor", "Monitor"), process::MONITOR),
    app("rustwin:store", ("Store", "Store"), process::STORE),
    app("rustwin:notes", ("Notes", "Notas"), process::NOTES),
    app("rustwin:calculator", ("Calculator", "Calculadora"), process::CALCULATOR),
    app("rustwin:camera", ("Camera", "Cámara"), process::CAMERA),
    app("rustwin:settings", ("Settings", "Configuración"), "rustwin-settings.exe"),
    app("rustwin:spaces", ("Spaces", "Escritorios"), process::SPACES),
    app("rustwin:control", ("Control", "Control"), "rustwin-control.exe"),
    app("rustwin:preview", ("Preview", "Preview"), "rustwin-preview.exe"),
    app("rustwin:flow", ("Flow", "Flow"), "rustwin-flow.exe"),
];

impl Component {
    pub fn title(&self) -> &'static str {
        tr(self.name.0, self.name.1)
    }

    /// Where its program is, if it is there.
    pub fn path(&self) -> Option<PathBuf> {
        process::component(self.program)
    }

    pub fn open(&self) -> bool {
        match (self.mode, self.path()) {
            (Some(mode), _) => process::open_search(mode),
            (None, Some(path)) => process::open(None, &path.to_string_lossy(), ""),
            _ => false,
        }
    }
}

/// The one of a program, by its file.
pub fn of_program(path: &std::path::Path) -> Option<&'static Component> {
    let name = path.file_name()?.to_string_lossy();
    ALL.iter().find(|c| c.program.eq_ignore_ascii_case(&name))
}

pub fn find(id: &str) -> Option<&'static Component> {
    ALL.iter().find(|c| c.id == id)
}

/// The same program of RustWin in the folder this one runs from. What was written down before RustWin moved, such
/// as when it is installed after trying it, would open the old copy. Anything else stays as it is.
pub fn here(path: &str) -> String {
    let name = path.rsplit('\\').next().unwrap_or_default();
    let own = ALL.iter().find(|c| c.program.eq_ignore_ascii_case(name)).and_then(Component::path);
    own.map_or_else(|| path.to_owned(), |p| p.to_string_lossy().into_owned())
}

/// Whether a program is one of the applications, and not a part of the desktop that works on its own.
pub fn is_application(program: &str) -> bool {
    ALL.iter().any(|c| c.mode.is_none() && c.program.eq_ignore_ascii_case(program))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A component with a program that is not in the list would be missing from the launcher.
    #[test]
    fn every_program_of_the_workspace_is_here() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        // The desktop itself, what is always on it, and what puts it there.
        const PARTS: [&str; 5] = ["rustwin-desktop", "rustwin-dock", "rustwin-keyboard", "rustwin-launcher", "rustwin-setup"];
        // Other folders may live next to them.
        let members = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
        for folder in std::fs::read_dir(root).unwrap().flatten() {
            let name = folder.file_name().to_string_lossy().into_owned();
            let runs = members.contains(&format!("\"{name}\"")) && folder.path().join("src/main.rs").exists();
            if runs && !PARTS.contains(&name.as_str()) {
                assert!(ALL.iter().any(|c| c.program == format!("{name}.exe")), "{name} is not in the launcher");
            }
        }
    }

    #[test]
    fn what_is_not_of_rustwin_stays_where_it_is() {
        for path in [r"C:\Apps\other.exe", "", r"shell:AppsFolder\x!App"] {
            assert_eq!(here(path), path);
        }
    }

    #[test]
    fn only_what_the_user_opens_counts_as_an_application() {
        assert!(is_application("RustWin-Terminal.exe"));
        assert!(!is_application("rustwin-dock.exe") && !is_application("rustwin-search.exe"));
        assert_eq!(find("rustwin:files").map(|c| c.program), Some("rustwin-files.exe"));
    }
}
