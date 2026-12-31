//! Clipboard helpers.

use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT, DROPEFFECT_COPY, DROPEFFECT_MOVE};
use windows::Win32::UI::Shell::{CFSTR_PREFERREDDROPEFFECT, DragQueryFileW, HDROP};
use windows::core::Result;

/// The clipboard while it is open: nobody changes it meanwhile.
pub struct Open(());

impl Open {
    pub fn new(owner: HWND) -> Result<Self> {
        unsafe { OpenClipboard(Some(owner)) }.map(|()| Self(()))
    }

    /// For who can wait: another program may have it for a moment.
    pub fn insist(owner: HWND) -> Result<Self> {
        let mut open = Self::new(owner);
        for _ in 0..12 {
            if open.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
            open = Self::new(owner);
        }
        open
    }

    pub fn has(&self, format: u32) -> bool {
        unsafe { IsClipboardFormatAvailable(format) }.is_ok()
    }

    /// Looks at what there is of one kind, without copying it.
    fn with<R>(&self, format: u32, look: impl FnOnce(&[u8]) -> R) -> Option<R> {
        if !self.has(format) {
            return None;
        }
        unsafe {
            let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
            let start = GlobalLock(memory) as *const u8;
            if start.is_null() {
                return None;
            }
            let result = look(std::slice::from_raw_parts(start, GlobalSize(memory)));
            let _ = GlobalUnlock(memory);
            Some(result)
        }
    }

    /// How many bytes there are of one kind.
    pub fn size(&self, format: u32) -> usize {
        self.with(format, <[u8]>::len).unwrap_or(0)
    }

    pub fn read(&self, format: u32) -> Option<Vec<u8>> {
        self.with(format, <[u8]>::to_vec).filter(|d| !d.is_empty())
    }

    pub fn text(&self) -> Option<String> {
        let text = self.with(CF_UNICODETEXT.0 as u32, |data| {
            let wide: Vec<u16> = data.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|c| *c != 0).collect();
            String::from_utf16_lossy(&wide)
        });
        text.filter(|t| !t.is_empty())
    }

    /// The files that were copied, if there are any.
    pub fn files(&self) -> Vec<String> {
        let mut found = Vec::new();
        unsafe {
            if let Ok(data) = GetClipboardData(CF_HDROP.0 as u32) {
                let list = HDROP(data.0);
                for i in 0..DragQueryFileW(list, u32::MAX, None) {
                    let mut name = vec![0u16; DragQueryFileW(list, i, None) as usize + 1];
                    DragQueryFileW(list, i, Some(&mut name));
                    found.push(crate::win::from_wide(&name));
                }
            }
        }
        found
    }

    /// A picture as the bytes of a file, whatever the program that copied it.
    pub fn picture(&self) -> Option<Vec<u8>> {
        if let Some(png) = self.read(format("PNG")).filter(|d| d.starts_with(b"\x89PNG")) {
            return Some(png);
        }
        // One without its header, which is what files begin with.
        let bitmap = self.read(CF_DIB.0 as u32)?;
        let number = |at: usize| Some(u32::from_le_bytes(bitmap.get(at..at + 4)?.try_into().ok()?));
        let (header, bits, squeezed, used) = (number(0)?, number(12)? >> 16, number(16)?, number(32)?);
        let colors = if used > 0 { used } else if bits <= 8 { 1 << bits } else { 0 };
        let masks = if squeezed == 3 && header == 40 { 12 } else { 0 };
        let start = 14 + header + masks + colors * 4;
        let mut file = Vec::with_capacity(bitmap.len() + 14);
        file.extend_from_slice(b"BM");
        for part in [bitmap.len() as u32 + 14, 0, start] {
            file.extend_from_slice(&part.to_le_bytes());
        }
        file.extend_from_slice(&bitmap);
        Some(file)
    }

    pub fn clear(&self) -> Result<()> {
        unsafe { EmptyClipboard() }
    }

    /// Puts the same thing in several kinds, for each program to take the one it knows.
    pub fn put(&self, all: &[(u32, Vec<u8>)]) -> Result<()> {
        self.clear()?;
        all.iter().try_for_each(|(format, data)| unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1))?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), GlobalLock(memory).cast(), data.len());
            let _ = GlobalUnlock(memory);
            // The clipboard owns the memory from here on.
            SetClipboardData(*format, Some(HANDLE(memory.0))).map(|_| ())
        })
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

pub fn set_text(owner: HWND, text: &str) -> Result<()> {
    set(owner, &[as_text(text)])
}

/// Text as the clipboard wants it.
pub fn as_text(text: &str) -> (u32, Vec<u8>) {
    (CF_UNICODETEXT.0 as u32, text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect())
}

/// Files as the clipboard wants them. They are copied, and not moved.
pub fn as_files(files: &[String]) -> [(u32, Vec<u8>); 2] {
    // Where the names begin, a place that nobody uses, and that they are in UTF-16.
    let mut list: Vec<u8> = [20u32, 0, 0, 0, 1].into_iter().flat_map(u32::to_le_bytes).collect();
    list.extend(files.iter().flat_map(|f| f.encode_utf16().chain([0])).chain([0]).flat_map(u16::to_le_bytes));
    let effect = unsafe { RegisterClipboardFormatW(CFSTR_PREFERREDDROPEFFECT) };
    [(CF_HDROP.0 as u32, list), (effect, DROPEFFECT_COPY.0.to_le_bytes().to_vec())]
}

/// Puts an image in the clipboard: as a bitmap, which everything reads, and as the PNG file it was saved to.
/// `pixels` go from top to bottom, in BGRA.
pub fn set_image(owner: HWND, width: u32, height: u32, pixels: &[u8], png: &[u8]) -> Result<()> {
    set(owner, &as_image(width, height, pixels, png))
}

/// An image as the clipboard wants it. See [`set_image`].
pub fn as_image(width: u32, height: u32, pixels: &[u8], png: &[u8]) -> [(u32, Vec<u8>); 2] {
    const HEADER: usize = 40;
    let stride = width as usize * 4;
    let mut bitmap = Vec::with_capacity(HEADER + pixels.len());
    for part in [HEADER as u32, width, height, 1 | 32 << 16, 0, pixels.len() as u32, 0, 0, 0, 0] {
        bitmap.extend(part.to_le_bytes());
    }
    // This format goes from bottom to top.
    pixels.chunks_exact(stride).rev().for_each(|row| bitmap.extend_from_slice(row));
    [(format("PNG"), png.to_vec()), (CF_DIB.0 as u32, bitmap)]
}

/// The number of a kind of data by its name.
pub fn format(name: &str) -> u32 {
    unsafe { RegisterClipboardFormatW(&windows::core::HSTRING::from(name)) }
}

/// Puts the same thing in several kinds, for each program to take the one it knows.
pub fn set(owner: HWND, all: &[(u32, Vec<u8>)]) -> Result<()> {
    Open::new(owner)?.put(all)
}

/// What there is of one kind.
pub fn read(owner: HWND, format: u32) -> Option<Vec<u8>> {
    Open::new(owner).ok()?.read(format)
}

/// A picture as the bytes of a file, whatever the program that copied it.
pub fn picture(owner: HWND) -> Option<Vec<u8>> {
    Open::new(owner).ok()?.picture()
}

/// The files that were copied, if there are any.
pub fn files(owner: HWND) -> Vec<String> {
    Open::new(owner).map(|open| open.files()).unwrap_or_default()
}

/// The text in the clipboard, if there is any.
pub fn text(owner: HWND) -> Option<String> {
    Open::new(owner).ok()?.text()
}

/// Whether the clipboard holds files that were cut, rather than copied.
pub fn is_move() -> bool {
    let effect = Open::new(HWND::default()).ok().and_then(|open| open.read(unsafe { RegisterClipboardFormatW(CFSTR_PREFERREDDROPEFFECT) }));
    effect.is_some_and(|e| e.first().is_some_and(|e| *e as u32 & DROPEFFECT_MOVE.0 != 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_written_as_windows_reads_them() {
        let [(kind, list), (_, effect)] = as_files(&["C:\\a.txt".into(), "D:\\ñ".into()]);
        assert_eq!((kind, list[0], list[16], &effect[..]), (15, 20, 1, &[1, 0, 0, 0][..]));
        let names: Vec<u16> = list[20..].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        assert_eq!(String::from_utf16_lossy(&names), "C:\\a.txt\0D:\\ñ\0\0");
    }

    #[test]
    fn a_picture_goes_from_bottom_to_top() {
        let [_, (kind, bitmap)] = as_image(1, 2, &[1, 1, 1, 1, 2, 2, 2, 2], b"");
        assert_eq!((kind, bitmap[0], bitmap[4], bitmap[8], &bitmap[40..]), (8, 40, 1, 2, &[2, 2, 2, 2, 1, 1, 1, 1][..]));
    }
}
