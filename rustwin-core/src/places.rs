//! Folders for what the user makes, and names that are not taken.

use crate::i18n::tr;
use crate::win::take_pwstr;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Shell::{KF_FLAG_CREATE, SHGetKnownFolderPath};
use windows::core::GUID;

/// A folder of the user that Windows knows, wherever it was moved.
pub fn known(id: &GUID) -> Option<PathBuf> {
    unsafe { SHGetKnownFolderPath(id, KF_FLAG_CREATE, None).ok().map(|p| PathBuf::from(take_pwstr(p))) }
}

/// A folder the user wrote, with the variables of Windows in it.
pub fn written(text: &str) -> Option<PathBuf> {
    let text = text.trim().trim_matches('"');
    let mut out = String::new();
    let mut parts = text.split('%');
    out.push_str(parts.next()?);
    while let Some(name) = parts.next() {
        match (std::env::var(name), parts.next()) {
            (Ok(value), Some(rest)) => out += &(value + rest),
            (_, rest) => out += &format!("%{name}{}", rest.map_or(String::new(), |r| format!("%{r}"))),
        }
    }
    let path = PathBuf::from(out);
    path.is_absolute().then_some(path)
}

/// A file that is not there yet.
pub fn free(folder: &Path, name: &str, extension: &str) -> PathBuf {
    let name = if name.is_empty() { tr("Capture", "Captura") } else { name };
    let numbered = |n: u32| folder.join(if n == 1 { format!("{name}.{extension}") } else { format!("{name} ({n}).{extension}") });
    (1..10_000).map(numbered).find(|p| !p.exists()).unwrap_or_else(|| numbered(10_000))
}

/// A name with the codes of `strftime`: those that make sense in a name.
pub fn named(pattern: &str, t: &SYSTEMTIME) -> String {
    let mut out = String::new();
    let mut letters = pattern.chars();
    while let Some(c) = letters.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match letters.next() {
            Some('Y') => out += &format!("{:04}", t.wYear),
            Some('y') => out += &format!("{:02}", t.wYear % 100),
            Some('m') => out += &format!("{:02}", t.wMonth),
            Some('d') => out += &format!("{:02}", t.wDay),
            Some('H') => out += &format!("{:02}", t.wHour),
            Some('I') => out += &format!("{:02}", (t.wHour + 11) % 12 + 1),
            Some('p') => out += if t.wHour < 12 { "AM" } else { "PM" },
            Some('M') => out += &format!("{:02}", t.wMinute),
            Some('S') => out += &format!("{:02}", t.wSecond),
            Some('F') => out += &format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay),
            Some('T') => out += &format!("{:02}-{:02}-{:02}", t.wHour, t.wMinute, t.wSecond),
            Some('%') => out.push('%'),
            Some(other) => out.extend(['%', other]),
            None => out.push('%'),
        }
    }
    let clean: String = out.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '-' } else { c }).collect();
    clean.trim().trim_end_matches('.').to_owned()
}

/// The time of now, for a name.
pub fn now() -> SYSTEMTIME {
    unsafe { GetLocalTime() }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NIGHT: SYSTEMTIME = SYSTEMTIME { wYear: 2026, wMonth: 3, wDayOfWeek: 0, wDay: 9, wHour: 0, wMinute: 5, wSecond: 7, wMilliseconds: 0 };

    #[test]
    fn names_follow_their_codes_and_are_always_valid() {
        assert_eq!(named("Captura %F %H%M%S", &NIGHT), "Captura 2026-03-09 000507");
        assert_eq!(named("%d/%m/%y %I:%M %p", &NIGHT), "09-03-26 12-05 AM");
        assert_eq!(named("100%% %q %", &NIGHT), "100% %q %");
        assert_eq!(named("  hola?. ", &NIGHT), "hola-");
    }
}
