//! What tiling mode draws beside the windows: the line around the one in use, the names of those in a group, and the veil
//! behind the ones kept apart.

use crate::model::Id;
use crate::ring::{Look, Ring};
use crate::tiles::{Seam, Tabs};
use crate::windows_now::{has_painted, hwnd as window};
use rustwin_core::gfx::{Canvas, Font, Gfx, REGULAR, RectF, Surface, rect};
use rustwin_core::theme::{self, Color, Theme};
use rustwin_core::win::{create_window, height, register_class, width, window_text};
use rustwin_core::{fade, log};
use std::cell::{Cell, RefCell};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::DirectComposition::{IDCompositionDesktopDevice, IDCompositionTarget};
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, CombineRgn, CreateRectRgn, DeleteObject, FillRect, GetStockObject, HBRUSH, HDC, RGN_OR, SetWindowRgn};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const LINE: PCWSTR = w!("RustWin.Spaces.Line");
const TABS: PCWSTR = w!("RustWin.Spaces.Tabs");
const VEIL: PCWSTR = w!("RustWin.Spaces.Veil");
const HOLD: PCWSTR = w!("RustWin.Spaces.Hold");
const SEAMS: PCWSTR = w!("RustWin.Spaces.Seams");

/// To who owns these: a window was chosen by its name (`wParam`), or the veil was clicked.
pub const MSG_CHOSEN: u32 = WM_APP + 20;
pub const MSG_VEIL: u32 = WM_APP + 21;
/// The mouse has taken the space between two tiles.
pub const MSG_SEAM: u32 = WM_APP + 22;

/// Height of the names of a group, in device-independent pixels.
pub const NAMES: f32 = 30.0;

thread_local! {
    static OWNER: Cell<HWND> = Cell::default();
    static BARS: RefCell<Vec<Bar>> = RefCell::default();
    static BETWEEN: RefCell<Vec<Seam>> = RefCell::default();
}

pub fn tell(owner: HWND) {
    OWNER.set(owner);
    for class in [LINE, TABS, VEIL, HOLD, SEAMS] {
        register_class(class, WNDCLASS_STYLES(0), Some(wndproc));
    }
}

fn is_over_all(hwnd: HWND) -> bool {
    WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32).contains(WS_EX_TOPMOST)
}

/// Right over a window, and under whatever was over it.
fn just_over(hwnd: HWND, own: HWND) -> HWND {
    let mut above = unsafe { GetWindow(hwnd, GW_HWNDPREV) }.unwrap_or_default();
    if above == own {
        above = unsafe { GetWindow(own, GW_HWNDPREV) }.unwrap_or_default();
    }
    match () {
        // After one that is over all the others, it would be so too.
        _ if !above.is_invalid() && is_over_all(above) == is_over_all(hwnd) => above,
        _ if is_over_all(hwnd) => HWND_TOPMOST,
        _ => HWND_TOP,
    }
}

/// The line around the window in use. It is out of the window, in the space between them.
pub struct Line {
    hwnd: HWND,
    gfx: Gfx,
    device: IDCompositionDesktopDevice,
    _target: IDCompositionTarget,
    ring: Ring,
    now: Cell<Option<(HWND, RECT, Look)>>,
}

impl Line {
    pub fn new() -> Result<Self> {
        let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT | WS_EX_LAYERED;
        let hwnd = create_window(LINE, "", ex, WS_POPUP, RECT::default(), None)?;
        fade::let_through(hwnd, true);
        let gfx = Gfx::new()?;
        let device = gfx.stage()?;
        let target = unsafe { device.CreateTargetForHwnd(hwnd, true) }?;
        let ring = Ring::new(&device)?;
        unsafe { target.SetRoot(ring.visual())? };
        Ok(Self { hwnd, gfx, device, _target: target, ring, now: Cell::default() })
    }

    /// Around a window that is seen at `r`.
    pub fn show(&self, around: HWND, r: &RECT, look: Look) {
        let out = look.thick as i32 + 1;
        let after = just_over(around, self.hwnd);
        let same = self.now.replace(Some((around, *r, look))) == Some((around, *r, look));
        let right_there = unsafe { GetWindow(around, GW_HWNDPREV) }.is_ok_and(|above| above == self.hwnd);
        if same && right_there {
            return;
        }
        if !same {
            self.ring.place(&self.gfx, &self.device, Some((rect(out as f32, out as f32, width(r) as f32, height(r) as f32), look)), 1.0);
        }
        unsafe {
            let flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW | SWP_NOSENDCHANGING;
            let _ = SetWindowPos(self.hwnd, Some(after), r.left - out, r.top - out, width(r) + 2 * out, height(r) + 2 * out, flags);
            let _ = self.device.Commit();
        }
    }

    pub fn hide(&self) {
        if self.now.take().is_some() {
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        }
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

/// The names of the windows of a group.
struct Bar {
    hwnd: HWND,
    surface: Surface,
    tabs: Tabs,
    titles: Vec<String>,
    scale: f32,
}

pub struct Bars {
    gfx: RefCell<Option<Gfx>>,
}

fn pixels(r: &RectF) -> RECT {
    RECT { left: r.left.round() as i32, top: r.top.round() as i32, right: r.right.round() as i32, bottom: r.bottom.round() as i32 }
}

/// Where each name is in its bar.
fn cells(count: usize, size: (f32, f32), s: f32) -> Vec<RectF> {
    let apart = 5.0 * s;
    let wide = (size.0 - apart * count.saturating_sub(1) as f32) / count.max(1) as f32;
    (0..count).map(|i| rect(i as f32 * (wide + apart), 0.0, wide.max(1.0), size.1 - 4.0 * s)).collect()
}

impl Bar {
    fn draw(&self, gfx: &Gfx) -> Result<()> {
        let (theme, s) = (Theme::load(theme::Surface::System), self.scale);
        let size = (self.tabs.r.right - self.tabs.r.left, self.tabs.r.bottom - self.tabs.r.top);
        let font: Font = gfx.font(&theme.fonts.text, 12.0 * s, REGULAR)?;
        let (plain, ink) = if theme.dark { (Color::rgb(32, 32, 36), Color::rgb(255, 255, 255)) } else { (Color::rgb(246, 246, 248), Color::rgb(20, 20, 24)) };
        self.surface.draw(|c: &Canvas| {
            for (i, r) in cells(self.tabs.windows.len(), size, s).into_iter().enumerate() {
                let shown = i == self.tabs.shown;
                c.fill_round(r, 7.0 * s, plain.alpha(if shown { 0.96 } else { 0.72 }));
                if shown {
                    c.fill_round(rect(r.left + 10.0 * s, r.bottom - 3.0 * s, (r.right - r.left - 20.0 * s).max(0.0), 2.0 * s), s, theme.colors.accent.alpha(1.0));
                }
                let title = self.titles.get(i).map_or("", String::as_str);
                let layout = gfx.kept(title, &font, (r.right - r.left - 20.0 * s).max(1.0), r.bottom - r.top)?;
                let used = rustwin_core::gfx::measure(&layout).0;
                c.text(&layout, (r.left + (r.right - r.left - used) / 2.0).max(r.left + 10.0 * s).round(), r.top, ink.alpha(if shown { 1.0 } else { 0.72 }));
            }
            Ok(())
        })
    }

    fn at(&self, x: i32) -> Option<usize> {
        let size = (self.tabs.r.right - self.tabs.r.left, self.tabs.r.bottom - self.tabs.r.top);
        cells(self.tabs.windows.len(), size, self.scale).iter().position(|r| (r.left..r.right).contains(&(x as f32)))
    }
}

impl Drop for Bar {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

impl Bars {
    pub fn new() -> Self {
        Self { gfx: RefCell::default() }
    }

    /// Shows those there are now, each one with the scale of its monitor.
    pub fn show(&self, all: &[(Tabs, f32)]) {
        // The ones that go are destroyed once nobody is looking at the list: their windows may still have something to say.
        let gone: Vec<Bar> = BARS.with_borrow_mut(|bars| bars.extract_if(.., |b| !all.iter().any(|(t, s)| t.key == b.tabs.key && *s == b.scale)).collect());
        drop(gone);
        if all.is_empty() {
            return;
        }
        if self.gfx.borrow().is_none() {
            match Gfx::new() {
                Ok(gfx) => drop(self.gfx.replace(Some(gfx))),
                Err(e) => return log!("names of a group: {e}"),
            }
        }
        let gfx = self.gfx.borrow();
        let gfx = gfx.as_ref().expect("just made");
        for (tabs, scale) in all {
            if let Err(e) = Self::show_one(gfx, tabs, *scale) {
                log!("names of a group: {e}");
            }
        }
    }

    fn show_one(gfx: &Gfx, tabs: &Tabs, scale: f32) -> Result<()> {
        let titles: Vec<String> = tabs.windows.iter().map(|w| window_text(window(*w))).collect();
        let area = pixels(&tabs.r);
        let found = BARS.with_borrow(|bars| bars.iter().position(|b| b.tabs.key == tabs.key));
        let hwnd = match found {
            Some(i) => BARS.with_borrow(|bars| bars[i].hwnd),
            None => {
                let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
                let hwnd = create_window(TABS, "", ex, WS_POPUP, area, None)?;
                let surface = Surface::new(gfx, hwnd, width(&area).max(1) as u32, height(&area).max(1) as u32, true)?;
                BARS.with_borrow_mut(|bars| bars.push(Bar { hwnd, surface, tabs: Tabs { shown: usize::MAX, ..tabs.clone() }, titles: Vec::new(), scale }));
                hwnd
            }
        };
        BARS.with_borrow_mut(|bars| -> Result<()> {
            let Some(bar) = bars.iter_mut().find(|b| b.hwnd == hwnd) else { return Ok(()) };
            if bar.tabs == *tabs && bar.titles == titles {
                return Ok(());
            }
            bar.surface.resize(width(&area).max(1) as u32, height(&area).max(1) as u32)?;
            (bar.tabs, bar.titles) = (tabs.clone(), titles);
            bar.draw(gfx)
        })?;
        let over = tabs.windows.get(tabs.shown).map_or(HWND_TOP, |w| just_over(window(*w), hwnd));
        let flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW;
        unsafe { SetWindowPos(hwnd, Some(over), area.left, area.top, width(&area), height(&area), flags) }
    }

    /// Their programs may have given them other names.
    pub fn follow_titles(&self) {
        let gfx = self.gfx.borrow();
        let Some(gfx) = gfx.as_ref() else { return };
        BARS.with_borrow_mut(|bars| {
            for bar in bars {
                let titles: Vec<String> = bar.tabs.windows.iter().map(|w| window_text(window(*w))).collect();
                if titles != bar.titles {
                    bar.titles = titles;
                    let _ = bar.draw(gfx);
                }
            }
        });
    }

    pub fn forget_looks(&self) {
        drop(BARS.take());
        self.gfx.replace(None);
    }
}

/// What makes everything else darker while the windows kept apart are on screen. Clicking on it puts them away.
pub struct Veil {
    hwnd: HWND,
}

/// How dark the rest is.
const DARK: u8 = 120;

impl Veil {
    /// Under the lowest of the windows kept apart.
    pub fn new(area: RECT, lowest: Option<HWND>) -> Result<Self> {
        let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED;
        let hwnd = create_window(VEIL, "", ex, WS_POPUP, area, None)?;
        unsafe {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);
            let _ = SetWindowPos(hwnd, Some(lowest.unwrap_or(HWND_TOP)), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        Ok(Self { hwnd })
    }

    /// How much of it there is, from 0 to 1.
    pub fn show(&self, much: f32) {
        let _ = unsafe { SetLayeredWindowAttributes(self.hwnd, COLORREF(0), (DARK as f32 * much.clamp(0.0, 1.0)) as u8, LWA_ALPHA) };
    }

    /// Keeps it under a window.
    pub fn go_under(&self, lowest: HWND) {
        let _ = unsafe { SetWindowPos(self.hwnd, Some(lowest), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }
}

impl Drop for Veil {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

/// The spaces between tiles, where the mouse takes the lines. Most programs have a border there that cannot be seen and does
/// the same, but not all of them, and then the click would be for the desktop.
pub struct Seams {
    hwnd: HWND,
    now: RefCell<Vec<Seam>>,
}

/// The space under a point, and whether it is a line between two at its sides.
pub fn seam_at(x: i32, y: i32) -> Option<Seam> {
    let (x, y) = (x as f32, y as f32);
    BETWEEN.with_borrow(|all| all.iter().find(|s| (s.r.left..s.r.right).contains(&x) && (s.r.top..s.r.bottom).contains(&y)).copied())
}

impl Seams {
    pub fn new() -> Result<Self> {
        let hwnd = create_window(SEAMS, "", WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED, WS_POPUP, RECT::default(), None)?;
        unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), 1, LWA_ALPHA)? };
        Ok(Self { hwnd, now: RefCell::default() })
    }

    /// Puts them under the lowest of the tiles.
    pub fn show(&self, all: Vec<Seam>, screen: RECT, lowest: Option<HWND>) {
        let Some(lowest) = lowest.filter(|_| !all.is_empty()) else {
            self.now.take();
            BETWEEN.take();
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            return;
        };
        let right_there = unsafe { GetWindow(lowest, GW_HWNDNEXT) }.is_ok_and(|under| under == self.hwnd);
        if *self.now.borrow() == all && right_there {
            return;
        }
        unsafe {
            let whole = CreateRectRgn(0, 0, 0, 0);
            for r in all.iter().map(|s| s.r) {
                let part = CreateRectRgn(r.left as i32 - screen.left, r.top as i32 - screen.top, r.right as i32 - screen.left, r.bottom as i32 - screen.top);
                CombineRgn(Some(whole), Some(whole), Some(part), RGN_OR);
                let _ = DeleteObject(part.into());
            }
            // The region is of Windows from now on.
            SetWindowRgn(self.hwnd, Some(whole), false);
            let _ = SetWindowPos(self.hwnd, Some(lowest), screen.left, screen.top, width(&screen), height(&screen), SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        BETWEEN.set(all.clone());
        self.now.replace(all);
    }
}

impl Drop for Seams {
    fn drop(&mut self) {
        BETWEEN.take();
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

thread_local! {
    /// What the mouse looks like over [`Hold`].
    static POINTER: Cell<HCURSOR> = const { Cell::new(HCURSOR(std::ptr::null_mut())) };
}

/// Nearly invisible and over everything while the user changes the size of a tile, so that no program sees the mouse go by
/// with its button down, and it looks the same all the time.
pub struct Hold(HWND);

impl Hold {
    /// `falls`: the corner goes from the top left to the bottom right.
    pub fn new(area: RECT, falls: bool, ways: (bool, bool)) -> Result<Self> {
        let name = match ways {
            (true, false) => IDC_SIZEWE,
            (false, true) => IDC_SIZENS,
            _ if falls => IDC_SIZENWSE,
            _ => IDC_SIZENESW,
        };
        POINTER.set(unsafe { LoadCursorW(None, name) }?);
        let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TOPMOST;
        let hwnd = create_window(HOLD, "", ex, WS_POPUP, area, None)?;
        unsafe {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 1, LWA_ALPHA);
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            SetCursor(Some(POINTER.get()));
        }
        Ok(Self(hwnd))
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    let owner = OWNER.get();
    let is = |class: PCWSTR| rustwin_core::win::class_name(hwnd) == unsafe { class.to_string() }.unwrap_or_default();
    let is_veil = || is(VEIL);
    let post = |msg: u32, id: Id| drop(unsafe { PostMessageW(Some(owner), msg, WPARAM(id as usize), LPARAM(0)) });
    // The window with the number of a name, or that of the one some steps beyond the one that is seen.
    let named = |x: Option<i32>, step: i32| {
        BARS.with_borrow(|bars| {
            let bar = bars.iter().find(|b| b.hwnd == hwnd)?;
            let count = bar.tabs.windows.len() as i32;
            let at = match x {
                Some(x) => bar.at(x)?,
                None => (bar.tabs.shown as i32 + step).rem_euclid(count.max(1)) as usize,
            };
            bar.tabs.windows.get(at).copied()
        })
    };
    unsafe {
        match msg {
            WM_SETCURSOR if is(SEAMS) => {
                let p = rustwin_core::win::cursor();
                let name = if seam_at(p.x, p.y).is_none_or(|s| s.upright) { IDC_SIZEWE } else { IDC_SIZENS };
                SetCursor(LoadCursorW(None, name).ok());
                LRESULT(1)
            }
            WM_SETCURSOR if is(HOLD) => {
                SetCursor(Some(POINTER.get()));
                LRESULT(1)
            }
            WM_ERASEBKGND => {
                if is_veil() || is(HOLD) || is(SEAMS) {
                    let mut r = RECT::default();
                    let _ = GetClientRect(hwnd, &mut r);
                    FillRect(HDC(wp.0 as *mut _), &r, HBRUSH(GetStockObject(BLACK_BRUSH).0));
                }
                LRESULT(1)
            }
            WM_PAINT => {
                has_painted(hwnd);
                LRESULT(0)
            }
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_LBUTTONDOWN => {
                if is(SEAMS) {
                    post(MSG_SEAM, 0);
                } else if is_veil() {
                    post(MSG_VEIL, 0);
                } else if let Some(id) = named(Some(l.0 as i16 as i32), 0) {
                    post(MSG_CHOSEN, id);
                }
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                let step = if ((wp.0 >> 16) as i16) > 0 { -1 } else { 1 };
                named(None, step).into_iter().for_each(|id| post(MSG_CHOSEN, id));
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, l),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_share_their_bar() {
        let all = cells(3, (310.0, 30.0), 1.0);
        assert_eq!((all[0].left, all[0].right, all[1].left, all[2].right), (0.0, 100.0, 105.0, 310.0));
        assert!(cells(0, (100.0, 30.0), 1.0).is_empty());
    }
}
