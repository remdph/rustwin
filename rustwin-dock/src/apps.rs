//! What the dock shows: pinned applications, running ones and the windows of each.

use std::path::{Path, PathBuf};
use rustwin_core::shell::Pidl;
use rustwin_core::{components, log, process, resolver};
use rustwin_core::reg::{self, HKCU};
use rustwin_core::i18n::tr;
use rustwin_core::tasks::{FILES, Identifier, Identity, app_windows, apps_folder, real_program, string_property};
use rustwin_core::win::from_wide;
use windows::Win32::Foundation::{E_INVALIDARG, HWND};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ};
use windows::Win32::UI::Shell::{FOLDERID_Downloads, IShellLinkW, ShellLink};
use windows::core::{HSTRING, Interface, Result};

#[derive(Clone, Debug, PartialEq)]
pub struct App {
    /// Stable for the lifetime of the entry; animations refer to it.
    pub id: u32,
    pub name: String,
    pub identity: Identity,
    /// What to open: a program, a shortcut or `shell:AppsFolder\<AUMID>`.
    pub launch: String,
    pub arguments: String,
    pub pinned: bool,
    /// In the order they were first seen.
    pub windows: Vec<HWND>,
}

impl App {
    pub fn is_files(&self) -> bool {
        self.identity.is_files()
    }

    /// The button that shows every application.
    pub fn is_launcher(&self) -> bool {
        self.identity.exe.to_lowercase().ends_with(process::SEARCH)
    }

    /// Name to load the icon from.
    pub fn icon_source(&self) -> String {
        self.identity.icon_source(&self.launch)
    }
}

/// A folder on the right side, whose contents open in a panel.
#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub id: u32,
    pub name: String,
    pub path: String,
}

impl Folder {
    /// Whether this is the user's Downloads, wherever it was moved to.
    pub fn is_downloads(&self) -> bool {
        downloads().is_some_and(|path| path.eq_ignore_ascii_case(&self.path))
    }
}

fn downloads() -> Option<String> {
    Pidl::known(&FOLDERID_Downloads).ok()?.path()
}

pub struct Apps {
    pub list: Vec<App>,
    pub folders: Vec<Folder>,
    /// Whether Downloads was already offered; after that the user decides.
    downloads_added: bool,
    /// Whether RustWin Files already took the place of File Explorer.
    files_adopted: bool,
    /// Whether the button with every application was already offered.
    launcher_added: bool,
    /// The same, with the terminal.
    terminal_added: bool,
    next_id: u32,
    names: Identifier,
}

fn pins_file() -> PathBuf {
    log::data_dir().join("dock.tsv")
}

/// Identifier Windows gives to what a shortcut opens, if it is more than its path.
fn shortcut_id(path: &str) -> String {
    let link = path.to_lowercase().ends_with(".lnk").then(|| resolver::of_shortcut(path)).flatten();
    link.filter(|id| !id.contains('\\')).unwrap_or_default()
}

/// Copies a shortcut to RustWin's own folder and returns the copy. It keeps the icon, working directory and
/// options of the original, which the user may delete.
fn keep_shortcut(path: &Path) -> Result<String> {
    let dir = log::data_dir().join("dock-shortcuts");
    std::fs::create_dir_all(&dir)?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let free = (1..)
        .map(|n| dir.join(if n == 1 { format!("{stem}.lnk") } else { format!("{stem} ({n}).lnk") }))
        .find(|p| !p.exists())
        .unwrap();
    std::fs::copy(path, &free)?;
    Ok(free.to_string_lossy().into_owned())
}

/// Deletes a copy made by [`keep_shortcut`]; any other path is left alone.
fn forget_shortcut(launch: &str) {
    let path = Path::new(launch);
    if path.parent() == Some(log::data_dir().join("dock-shortcuts").as_path()) {
        let _ = std::fs::remove_file(path);
    }
}

impl Apps {
    pub fn load() -> Self {
        let mut apps =
            Self {
                list: Vec::new(),
                folders: Vec::new(),
                downloads_added: false,
                files_adopted: false,
                launcher_added: false,
                terminal_added: false,
                next_id: 1,
                names: Identifier::default(),
            };
        match std::fs::read_to_string(pins_file()) {
            Ok(text) => {
                for line in text.lines() {
                    let fields: Vec<&str> = line.split('\t').collect();
                    match fields[..] {
                        ["downloads", value] => apps.downloads_added = value == "1",
                        ["folder", name, path] => apps.push_folder(name.into(), path.into()),
                        ["files", value] => apps.files_adopted = value == "1",
                        ["launcher", value] => apps.launcher_added = value == "1",
                        ["terminal", value] => apps.terminal_added = value == "1",
                        ["pin", name, aumid, exe, launch, arguments] => {
                            // Older versions of RustWin did not ask Windows for it.
                            let aumid = if aumid.is_empty() { shortcut_id(launch) } else { aumid.into() };
                            let listed = apps.names.is_listed(&aumid);
                            let identity = Identity { aumid, exe: components::here(&real_program(exe, arguments)), listed };
                            apps.push(name.into(), identity, components::here(launch), arguments.into(), true);
                        }
                        _ => {}
                    }
                }
            }
            // First run: start from what the user already pinned to the Windows taskbar.
            Err(_) => {
                for link in taskbar_pins() {
                    let count = apps.list.len();
                    if let Err(e) = apps.pin_file(&link, count) {
                        log!("import {}: {e}", link.display());
                    }
                }
            }
        }
        apps.adopt_files();
        apps.add_launcher();
        apps.add_terminal();
        if !apps.downloads_added {
            apps.downloads_added = true;
            apps.add_folder(&downloads().unwrap_or_default());
        }
        apps.save();
        apps
    }

    /// Gives RustWin Files the place of File Explorer, once. After that the user decides.
    fn adopt_files(&mut self) {
        let Some(files) = process::component(FILES).map(|p| p.to_string_lossy().into_owned()) else { return };
        // The dock may have been started from another folder since the pin was made.
        for app in self.list.iter_mut().filter(|a| a.is_files()) {
            (app.identity.exe, app.launch) = (files.clone(), files.clone());
            app.name = "Files".into();
        }
        if self.files_adopted {
            return;
        }
        self.files_adopted = true;
        if self.list.iter().any(App::is_files) {
            return;
        }
        let explorer = self.list.iter().position(|a| a.identity.exe.to_lowercase().ends_with(r"\explorer.exe")
            || a.identity.aumid == "Microsoft.Windows.Explorer");
        if let Some(index) = explorer {
            let old = self.list.remove(index);
            forget_shortcut(&old.launch);
        }
        if let Err(e) = self.pin_file(Path::new(&files), explorer.unwrap_or(0)) {
            log!("pin files: {e}");
        }
        if let Some(app) = self.list.iter_mut().find(|a| a.is_files()) {
            app.name = "Files".into();
        }
    }

    /// Puts the button with every application first, once.
    fn add_launcher(&mut self) {
        let Some(search) = process::component(process::SEARCH).map(|p| p.to_string_lossy().into_owned()) else { return };
        if !self.launcher_added && !self.list.iter().any(App::is_launcher) {
            let identity = Identity { exe: search.clone(), ..Default::default() };
            self.push(String::new(), identity, search.clone(), "--apps".into(), true);
            let button = self.list.pop().unwrap();
            self.list.insert(0, button);
        }
        self.launcher_added = true;
        for app in self.list.iter_mut().filter(|a| a.is_launcher()) {
            app.name = tr("Applications", "Aplicaciones").into();
            (app.identity.exe, app.launch) = (search.clone(), search.clone());
        }
    }

    /// Offers the terminal next to Files, once.
    fn add_terminal(&mut self) {
        let Some(terminal) = process::component(process::TERMINAL).map(|p| p.to_string_lossy().into_owned()) else { return };
        let is_terminal = |a: &App| a.identity.exe.to_lowercase().ends_with(process::TERMINAL);
        if !self.terminal_added && !self.list.iter().any(is_terminal) {
            let identity = Identity { exe: terminal.clone(), ..Default::default() };
            self.push(String::new(), identity, terminal.clone(), String::new(), true);
            let app = self.list.pop().unwrap();
            let after = self.list.iter().position(App::is_files).map_or(self.list.len(), |i| i + 1);
            self.list.insert(after, app);
        }
        self.terminal_added = true;
        for app in self.list.iter_mut().filter(|a| is_terminal(a)) {
            app.name = "Terminal".into();
            (app.identity.exe, app.launch) = (terminal.clone(), terminal.clone());
        }
    }

    /// Keeps an application chosen in RustWin Search, before the one that is now at `gap` or after all that are kept.
    /// Returns which one it is.
    pub fn pin_app(&mut self, name: &str, id: &str, program: &str, gap: Option<usize>) -> Option<u32> {
        // One that has just been installed comes with its shortcut.
        if id.to_lowercase().ends_with(".lnk") && Path::new(id).is_file() {
            let last = self.list.iter().filter(|a| a.pinned).count();
            let pinned = self.pin_file(Path::new(id), gap.unwrap_or(last)).inspect_err(|e| log!("pin {id}: {e}")).ok()?;
            self.save();
            return Some(pinned);
        }
        // Windows does not know the programs of RustWin.
        let own = components::find(id).is_some();
        let aumid = if own { String::new() } else { id.to_owned() };
        let identity = Identity { aumid, exe: program.to_owned(), listed: !own };
        let known = self.list.iter().find(|a| a.identity.owns(&identity)).map(|a| a.id);
        let app = known.unwrap_or_else(|| {
            let launch = if own { program.to_owned() } else { apps_folder(id) };
            self.push(name.to_owned(), identity, launch, String::new(), true)
        });
        if let Some(gap) = gap {
            self.move_before(app, gap);
        }
        self.set_pinned(app, true);
        Some(app)
    }

    pub fn save(&self) {
        let flag = |on: bool| if on { "1" } else { "0" };
        let mut text = format!(
            "files\t{}\ndownloads\t{}\nlauncher\t{}\nterminal\t{}\n",
            flag(self.files_adopted),
            flag(self.downloads_added),
            flag(self.launcher_added),
            flag(self.terminal_added)
        );
        for folder in &self.folders {
            text += &format!("folder\t{}\t{}\n", folder.name, folder.path);
        }
        for app in self.list.iter().filter(|a| a.pinned) {
            let Identity { aumid, exe, .. } = &app.identity;
            text += &format!("pin\t{}\t{aumid}\t{exe}\t{}\t{}\n", app.name, app.launch, app.arguments);
        }
        if let Err(e) = std::fs::write(pins_file(), text) {
            log!("save pins: {e}");
        }
    }

    fn push(&mut self, name: String, identity: Identity, launch: String, arguments: String, pinned: bool) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.list.push(App { id, name, identity, launch, arguments, pinned, windows: Vec::new() });
        id
    }

    fn push_folder(&mut self, name: String, path: String) {
        let id = self.next_id;
        self.next_id += 1;
        self.folders.push(Folder { id, name, path });
    }

    /// Adds a folder to the right side, unless it is already there.
    pub fn add_folder(&mut self, path: &str) {
        if path.is_empty() || self.folders.iter().any(|f| f.path.eq_ignore_ascii_case(path)) {
            return;
        }
        // Known folders have a translated name.
        let name = Pidl::parse(path).map(|p| p.display_name()).unwrap_or_default();
        self.push_folder(name, path.to_owned());
        self.save();
    }

    pub fn remove_folder(&mut self, id: u32) {
        self.folders.retain(|f| f.id != id);
        self.save();
    }

    pub fn folder(&self, id: u32) -> Option<&Folder> {
        self.folders.iter().find(|f| f.id == id)
    }

    /// Pins a program or shortcut before the one that is now at `index`. Returns which one it is.
    pub fn pin_file(&mut self, path: &Path, index: usize) -> Result<u32> {
        let is = |ext: &str| path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext));
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let file = path.to_string_lossy().into_owned();
        let (mut identity, mut launch, mut arguments) = (Identity::default(), file.clone(), String::new());
        if is("exe") {
            identity.exe = file;
        } else if is("lnk") {
            unsafe {
                let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                link.cast::<IPersistFile>()?.Load(&HSTRING::from(path), STGM_READ)?;
                let mut buf = [0u16; 1024];
                if link.GetPath(&mut buf, std::ptr::null_mut(), 0).is_ok() {
                    identity.exe = from_wide(&buf);
                }
                buf[0] = 0;
                if link.GetArguments(&mut buf).is_ok() {
                    arguments = from_wide(&buf);
                }
                identity.aumid = string_property(&link.cast()?).unwrap_or_else(|| shortcut_id(&file));
                identity.exe = real_program(&identity.exe, &arguments);
                identity.listed = self.names.is_listed(&identity.aumid);
            }
        } else {
            return Err(E_INVALIDARG.into());
        }
        if let Some(existing) = self.list.iter_mut().find(|a| a.identity == identity && a.arguments == arguments) {
            existing.pinned = true;
            let id = existing.id;
            self.move_before(id, index);
            return Ok(id);
        }
        if is("lnk") {
            launch = keep_shortcut(path)?;
        }
        let id = self.push(name, identity, launch, arguments, true);
        self.move_before(id, index);
        Ok(id)
    }

    /// Matches the open windows with applications. Returns whether anything visible changed.
    pub fn refresh(&mut self) -> bool {
        let before = self.list.clone();
        let open = app_windows();
        self.names.forget_closed(&open);
        for app in &mut self.list {
            app.windows.retain(|h| open.contains(h));
        }
        // Bottom to top, so that programs started earlier usually come first.
        for hwnd in open.into_iter().rev() {
            if self.list.iter().any(|a| a.windows.contains(&hwnd)) {
                continue;
            }
            let identity = self.names.identify(hwnd);
            if let Some(app) = self.list.iter_mut().find(|a| a.identity.owns(&identity)) {
                app.windows.push(hwnd);
                continue;
            }
            let (name, launch) = self.names.describe(&identity, hwnd);
            self.push(name, identity, launch, String::new(), false);
            self.list.last_mut().unwrap().windows.push(hwnd);
        }
        self.list.retain(|a| a.pinned || !a.windows.is_empty());
        // Pinned applications stay together on the left.
        self.list.sort_by_key(|a| !a.pinned);
        self.list != before
    }

    pub fn by_id(&self, id: u32) -> Option<&App> {
        self.list.iter().find(|a| a.id == id)
    }

    /// Pins or unpins, and persists the result.
    pub fn set_pinned(&mut self, id: u32, pinned: bool) {
        if let Some(app) = self.list.iter_mut().find(|a| a.id == id) {
            app.pinned = pinned;
            if !pinned {
                forget_shortcut(&app.launch);
                // Still running: from now on it is the plain program.
                if !Path::new(&app.launch).exists() && !app.launch.starts_with("shell:") {
                    app.launch = app.identity.exe.clone();
                    app.arguments.clear();
                }
            }
        }
        self.list.retain(|a| a.pinned || !a.windows.is_empty());
        self.list.sort_by_key(|a| !a.pinned);
        self.save();
    }

    /// Moves an application to the gap before the one that is now at `gap`.
    fn move_before(&mut self, id: u32, gap: usize) {
        // It leaves its own place, and what was after it comes nearer.
        let from = self.list.iter().position(|a| a.id == id);
        self.move_to(id, if from.is_some_and(|from| from < gap) { gap - 1 } else { gap });
    }

    /// Moves an application to `index` while it is being dragged.
    pub fn move_to(&mut self, id: u32, index: usize) {
        if let Some(from) = self.list.iter().position(|a| a.id == id) {
            let app = self.list.remove(from);
            self.list.insert(index.min(self.list.len()), app);
        }
    }
}

/// Shortcuts pinned to the Windows taskbar, in the user's order.
fn taskbar_pins() -> Vec<PathBuf> {
    let Some(roaming) = std::env::var_os("APPDATA") else { return Vec::new() };
    let dir = PathBuf::from(roaming).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
    let mut links: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "lnk")).collect())
        .unwrap_or_default();
    // The order is only recorded inside an opaque value that mentions each shortcut by name.
    let key = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband";
    let order = reg::binary(HKCU, key, "Favorites").unwrap_or_default();
    links.sort_by_key(|link| {
        let name = link.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let wide: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        order.windows(wide.len().max(1)).position(|w| w == wide).unwrap_or(usize::MAX)
    });
    links
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps(names: &[(&str, bool)]) -> Apps {
        let mut apps = Apps {
            list: Vec::new(),
            folders: Vec::new(),
            downloads_added: true,
            files_adopted: true,
            launcher_added: true,
            terminal_added: true,
            next_id: 1,
            names: Identifier::default(),
        };
        for (name, pinned) in names {
            apps.push(name.to_string(), Identity { aumid: name.to_string(), ..Default::default() }, String::new(), String::new(), *pinned);
        }
        apps
    }

    #[test]
    fn it_goes_to_the_gap_that_was_open_for_it() {
        let order = |from: &str, gap: usize| {
            let mut apps = apps(&[("a", true), ("b", true), ("c", true), ("d", true)]);
            let id = apps.list.iter().find(|a| a.name == from).unwrap().id;
            apps.move_before(id, gap);
            apps.list.iter().map(|a| a.name.as_str()).collect::<String>()
        };
        // To the left, to the right, to the end, and to either side of itself.
        assert_eq!([order("c", 0), order("a", 3), order("a", 4), order("b", 1), order("b", 2)], ["cabd", "bcad", "bcda", "abcd", "abcd"]);
    }
}
