//! What is seen while windows move: live pictures of them over the desktop, instead of the windows themselves.
//!
//! The real ones are put in their place behind, at once, so no program has to redraw or keep up.

use crate::arrange::arrange;
use crate::corners;
use crate::model::{Id, MOST, Model};
use crate::resting;
use crate::ring::Look;
use crate::sheet::{Card, Pose, Poses, Sheet, Small};
use crate::side::{Badge, icon_size, icons_at, shadow_of};
use crate::windows_now::{has_painted, hwnd as window, id, is_pressed, loose, parts_of, rect_of, unpack};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};
use rustwin_core::anim::{Clock, Spring};
use rustwin_core::backdrop::{self, Monitor, bounds, monitors};
use rustwin_core::config::Config;
use rustwin_core::gfx::{Bitmap, Canvas, Font, Gfx, RectF, Surface, contains, rect};
use rustwin_core::i18n::tr;
use rustwin_core::ipc::SpacesOrder;
use rustwin_core::miniature::{self, ROUND, has_dark_title};
use rustwin_core::{fade, ipc, log};
use rustwin_core::shadow::{self, Cast};
use rustwin_core::theme::{self, Color, Theme};
use rustwin_core::thumbnail::Thumbnail;
use rustwin_core::ui::{Fonts, inset};
use rustwin_core::win::*;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, FillRect, HBRUSH, HDC};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, PCWSTR, Result, w};

const BACK: PCWSTR = w!("RustWin.Spaces.Back");
const GLASS: PCWSTR = w!("RustWin.Spaces.Glass");

/// In device-independent pixels.
const TILE: f32 = 92.0;
const LABEL: f32 = 28.0;
const BETWEEN_TILES: f32 = 16.0;
const TOP: f32 = 14.0;
const CAPTION: f32 = 34.0;
/// Between a space and the next one while they slide.
const BETWEEN: f32 = 48.0;
/// How far under the row of spaces a window that is being taken somewhere has to go for the row to leave, and how far it is
/// in its true size again.
const SHELF_LEAVES: f32 = 46.0;
const SHELF_ENDS: f32 = 150.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Hidden,
    /// From one space to another.
    Sliding,
    /// Every window and every space.
    Overview,
    /// Windows go back to their places.
    Leaving,
    /// In stage mode, some go to the side and others come to the middle.
    Shifting,
    /// What to put beside a window that has just taken a side.
    Beside,
    /// Only the row of spaces, for a window that the user takes to the top of the screen.
    Shelf,
}

impl Mode {
    /// It ends by itself, with every window in its place.
    pub fn is_passing(self) -> bool {
        matches!(self, Self::Sliding | Self::Leaving | Self::Shifting)
    }

    /// It moves by itself, and can be asked for something else until the very end.
    pub fn is_open(self) -> bool {
        matches!(self, Self::Sliding | Self::Shifting)
    }

    /// Whether an order has to wait until what is on screen has gone. `ending`: everything is already in its place.
    pub fn makes_wait(self, order: SpacesOrder, ending: bool) -> bool {
        use SpacesOrder::*;
        match order {
            Overview => self.is_passing() || self == Self::Shelf,
            Desktop | Aside | PutAway | Bring | Row => false,
            // The movement goes on to another space.
            _ if self == Self::Sliding && (matches!(order, Previous | Next) || order.space().is_some()) => false,
            // Until the user lets the window go.
            _ if self == Self::Shelf => true,
            _ => self.is_open() && ending,
        }
    }

    /// Sets can change places: nothing moves, or they already do and go on from where they are.
    pub fn takes_turns(self) -> bool {
        matches!(self, Self::Hidden | Self::Shifting)
    }

    /// The user has gone to a window, of this space or not. Whether it can come at once: what moves takes another way if it
    /// is of the same kind, and if not it ends first.
    pub fn lets_come(self, from_this_space: bool) -> bool {
        self.takes_turns() && from_this_space || matches!(self, Self::Hidden | Self::Sliding) && !from_this_space
    }
}

/// The space that comes while the user holds a window over the button to add one. It is only there for them to see it: it
/// stays if they let go of the window in it, and goes back to the button if not.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Guest {
    #[default]
    None,
    Comes,
    Goes,
}

/// Something under the mouse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    Window(Id),
    Space(usize),
    RemoveSpace(usize),
    AddSpace,
}

/// What the user chose, for who put this on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    /// Go to a window.
    Window(Id),
    Space(usize),
    AddSpace,
    RemoveSpace(usize),
    /// Take a window to a space. One past the last asks for a new one.
    Send(Id, usize),
    Close(Id),
    /// Not a choice yet: the user holds a window over a space, or over none of them.
    Over(Id, Option<usize>),
    /// Put a window in the free side.
    Beside(Id),
    Leave,
    /// Not a choice either: another window has come to the front, which may be of another space.
    Lost,
    /// Not a choice: what the mouse had set in motion has stopped, and meanwhile the user may have gone somewhere.
    Still,
}

/// The picture of a window, on the sheet or as a plain thumbnail.
enum Picture {
    Card(Card),
    Plain(Thumbnail),
}

enum SmallPicture {
    /// It only has to last.
    Sheet(Small),
    Plain(Thumbnail),
}

struct Item {
    part: HWND,
    owner: Id,
    /// `None` for those that stay on screen whatever the space.
    space: Option<usize>,
    monitor: usize,
    /// Where the window goes on screen, and where it was the last time it was looked at.
    place: RECT,
    seen: RECT,
    /// It takes another size while everything moves.
    resizes: bool,
    /// The user is holding it, so it is wherever the mouse takes it.
    held: bool,
    /// Place of the picture on the glass when the window is at home.
    home: RectF,
    shown: RectF,
    goal: RectF,
    /// The movement of each side.
    sides: [Spring; 4],
    /// How much it is turned and how much of it is seen, which only changes in stage mode, and where both go.
    pose: [Spring; 2],
    pose_goal: [f32; 2],
    /// How much of the icons of its set is seen, which only goes with the first window of each one, and where it goes.
    icons: Spring,
    icons_goal: f32,
    /// How much it is the window in use, whose shadow is another.
    used: Spring,
    /// Of the picture as Windows gives it, and the part of it that is shown when it is not all.
    size: (i32, i32),
    cut: Option<RECT>,
    picture: Picture,
    /// Scale of its monitor, and whether its title is dark. `None` when it has no frame, and Windows gives it no shadow.
    shadow: Option<(f32, bool)>,
    /// It is maximized: in its place it has neither shadow nor curves. They come as it becomes smaller.
    flat: bool,
    /// The one in the row of spaces.
    small: Option<SmallPicture>,
    /// Where that one is, as if it was as large as the window, and where it goes.
    small_now: RectF,
    small_goal: RectF,
    small_sides: [Spring; 4],
}

struct View {
    gfx: Gfx,
    theme: Theme,
    /// Of each monitor, which may have a scale of its own.
    fonts: Vec<Fonts>,
    /// Before the surface, which it shows.
    sheet: Option<Sheet>,
    surface: Surface,
    /// The wallpaper of each monitor, small.
    papers: Vec<Bitmap>,
}

impl View {
    fn font(&self, monitor: usize, strong: bool) -> &Font {
        // One that has just come has none of its own until the next time.
        let fonts = self.fonts.get(monitor).unwrap_or(&self.fonts[0]);
        if strong { &fonts.strong } else { &fonts.text }
    }
}

#[derive(Clone, Copy)]
struct Drag {
    window: Id,
    from: (f32, f32),
    moved: bool,
    /// Which part of the window is under the mouse, from 0 to 1 across and down.
    grip: (f32, f32),
    /// How large it is now, being 1 its real size, and how large it is among the others.
    size: Spring,
    full: f32,
}

/// How a window is seen at the side at this moment, if it is there or on its way.
type AskSeat = Box<dyn Fn(Id) -> Option<Pose>>;

pub struct Stage {
    back: HWND,
    glass: HWND,
    view: RefCell<Option<View>>,
    monitors: RefCell<Vec<Monitor>>,
    whole: Cell<RECT>,
    /// Two for each monitor, when there is no sheet.
    desktop: RefCell<Vec<Thumbnail>>,
    items: RefCell<Vec<Item>>,
    titles: RefCell<Vec<(Id, String)>>,
    pub mode: Cell<Mode>,
    /// The space in the middle, and the one it goes to.
    at: Cell<Spring>,
    goal: Cell<f32>,
    count: Cell<usize>,
    /// How many of them have their place in the row at the top. It has a fraction while a new one comes.
    grown: Cell<Spring>,
    /// The last of them, when it is not a space yet.
    guest: Cell<Guest>,
    /// How much of the overview is there, from 0 to 1.
    open: Cell<f32>,
    clock: Clock,
    /// Height of the status bar, in device-independent pixels.
    bar: Cell<f32>,
    /// Room that the dock takes at the bottom, in the same.
    dock: Cell<ipc::Room>,
    /// The dock knows that the overview is here.
    told: Cell<bool>,
    running: Cell<bool>,
    pointer: Cell<(f32, f32)>,
    hover: Cell<Option<Spot>>,
    /// Chosen with the keyboard.
    selected: Cell<Option<Id>>,
    /// The glass is being put in its place among the other windows.
    rising: Cell<bool>,
    drag: Cell<Option<Drag>>,
    /// A window on its way into the picture of a space.
    dropped: Cell<Option<(Id, usize)>>,
    /// The picture of a window that has just gone to another space, where it was left. The new one of Windows takes a
    /// moment to have something in it.
    landed: RefCell<Option<(Vec<Item>, Instant, usize)>>,
    opening: Cell<Spring>,
    /// The free side, in `Mode::Beside`.
    free: Cell<RectF>,
    /// In `Mode::Shelf`, the monitor with the row of spaces, and whether the row has to be there.
    shelf_on: Cell<usize>,
    row: Cell<bool>,
    /// Whether the mouse goes through to what is behind.
    lets: Cell<Option<bool>>,
    /// On what of the row the button went down, and what has been clicked and nobody has attended yet.
    press: Cell<Option<Spot>>,
    click: Cell<Option<Spot>>,
    listener: Box<dyn Fn(Choice)>,
    seats: RefCell<Option<AskSeat>>,
    /// How many times something has begun to move, or has taken another way.
    turns: Cell<u32>,
    /// What is behind begins to be seen.
    fading: Cell<bool>,
    /// The sides show again what was on its way to them.
    given: Cell<bool>,
    /// The pictures of the last change in stage mode. Making them again takes longer than anything else, and the user would
    /// wait for it each time.
    rested: RefCell<Vec<Item>>,
    /// The window with a line around it while they change places.
    line: Cell<Option<(Id, Look)>>,
}

impl Stage {
    pub fn new(listener: Box<dyn Fn(Choice)>) -> Result<Rc<Self>> {
        register_class(BACK, WNDCLASS_STYLES(0), Some(back_proc));
        register_class(GLASS, CS_DBLCLKS, Some(glass_proc));
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let back = create_window(BACK, "", ex, WS_POPUP, RECT::default(), None)?;
        let glass = create_window(GLASS, "RustWin Spaces", WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, WS_POPUP, RECT::default(), None)?;
        let stage = Rc::new(Self {
            back,
            glass,
            view: RefCell::default(),
            monitors: RefCell::default(),
            whole: Cell::default(),
            desktop: RefCell::default(),
            items: RefCell::default(),
            titles: RefCell::default(),
            mode: Cell::new(Mode::Hidden),
            at: Cell::default(),
            goal: Cell::default(),
            count: Cell::new(1),
            grown: Cell::new(Spring::at(1.0)),
            guest: Cell::default(),
            open: Cell::default(),
            clock: Clock::default(),
            bar: Cell::default(),
            dock: Cell::default(),
            told: Cell::default(),
            running: Cell::default(),
            pointer: Cell::new((-1.0, -1.0)),
            hover: Cell::default(),
            selected: Cell::default(),
            rising: Cell::default(),
            drag: Cell::default(),
            dropped: Cell::default(),
            landed: RefCell::default(),
            opening: Cell::default(),
            free: Cell::default(),
            shelf_on: Cell::default(),
            row: Cell::default(),
            lets: Cell::default(),
            press: Cell::default(),
            click: Cell::default(),
            listener,
            seats: RefCell::default(),
            turns: Cell::default(),
            fading: Cell::default(),
            given: Cell::default(),
            rested: RefCell::default(),
            line: Cell::default(),
        });
        unsafe { SetWindowLongPtrW(glass, GWLP_USERDATA, Rc::as_ptr(&stage) as isize) };
        Ok(stage)
    }

    /// Gets ready before it is needed, because the first time takes a moment.
    pub fn warm(&self) {
        if self.mode.get() == Mode::Hidden
            && let Err(e) = self.prepare()
        {
            log!("stage: {e}");
        }
    }

    /// Everything that depends on the screen, the theme or the wallpaper is made again the next time.
    pub fn forget_looks(&self) {
        if self.mode.get() == Mode::Hidden {
            self.rested.replace(Vec::new());
            self.view.replace(None);
        }
    }

    fn scale(&self) -> f32 {
        self.scale_of(0)
    }

    fn scale_of(&self, monitor: usize) -> f32 {
        self.monitors.borrow().get(monitor).map_or(1.0, |m| m.scale)
    }

    /// The monitor where a point of the glass is.
    fn monitor_at(&self, x: f32, y: f32) -> usize {
        self.places().iter().position(|r| contains(r, x, y)).unwrap_or(0)
    }

    /// The monitor where the mouse is.
    fn pointed(&self) -> usize {
        self.monitor_at(self.pointer.get().0, self.pointer.get().1)
    }

    /// The dock is on screen while the overview is.
    fn tell_dock(&self, here: bool) {
        if self.told.replace(here) != here {
            let glass = if here { self.glass.0 as usize } else { 0 };
            ipc::post(ipc::DOCK_CLASS, ipc::overview_message(), WPARAM(glass), LPARAM(0));
        }
    }

    /// From screen coordinates to those of the glass.
    fn local(&self, r: &RECT) -> RectF {
        let whole = self.whole.get();
        RectF { left: (r.left - whole.left) as f32, top: (r.top - whole.top) as f32, right: (r.right - whole.left) as f32, bottom: (r.bottom - whole.top) as f32 }
    }

    fn prepare(&self) -> Result<()> {
        let list = monitors();
        let whole = bounds(&list);
        let same = *self.monitors.borrow() == list;
        self.monitors.replace(list);
        self.whole.set(whole);
        // Always: Windows moves windows on its own when a monitor comes or goes.
        for hwnd in [self.back, self.glass].into_iter().filter(|h| rect_of(*h) != whole) {
            unsafe { SetWindowPos(hwnd, None, whole.left, whole.top, width(&whole), height(&whole), SWP_NOZORDER | SWP_NOACTIVATE)? };
        }
        if same && self.view.borrow().is_some() {
            return Ok(());
        }
        let gfx = Gfx::new()?;
        let theme = Theme::load(theme::Surface::System);
        let config = Config::load();
        self.bar.set(theme.bar.height);
        let tall = theme.dock.height + if config.dock.full_width { 0.0 } else { 2.0 * theme.dock.margin };
        // It goes with the pointer from one to another.
        self.dock.set(ipc::Room { tall, everywhere: config.dock.follow_mouse });
        let papers = self.small_wallpapers(&gfx, &config).inspect_err(|e| log!("wallpaper: {e}")).unwrap_or_default();
        let fonts = self.monitors.borrow().iter().map(|m| Fonts::new(&gfx, &theme, m.scale)).collect::<Result<Vec<_>>>()?;
        let (w, h) = (width(&whole) as u32, height(&whole) as u32);
        // The window can only show one tree, so the one before goes first.
        self.rested.replace(Vec::new());
        self.view.replace(None);
        let mut surface = Surface::detached(&gfx, w, h, true)?;
        let made = Sheet::new(&gfx, self.glass, &surface, false, &self.places(), MOST);
        let sheet = match made {
            Ok(sheet) => Some(sheet),
            Err(e) => {
                log!("no sheet, plain thumbnails instead: {e}");
                surface = Surface::new(&gfx, self.glass, w, h, true)?;
                None
            }
        };
        self.view.replace(Some(View {
            sheet,
            surface,
            fonts,
            theme,
            papers,
            gfx,
        }));
        Ok(())
    }

    /// The monitors, in coordinates of the glass.
    fn places(&self) -> Vec<RectF> {
        self.monitors.borrow().iter().map(|m| self.local(&m.rect)).collect()
    }

    fn has_sheet(&self) -> bool {
        self.view.borrow().as_ref().is_some_and(|v| v.sheet.is_some())
    }

    fn small_wallpapers(&self, gfx: &Gfx, config: &Config) -> Result<Vec<Bitmap>> {
        let list = self.monitors.borrow();
        let large = backdrop::compose(gfx, &list, &config.desktop)?;
        let small = |(monitor, large): (&Monitor, Bitmap)| {
            let h = (TILE * monitor.scale * 1.5).round();
            let w = (h * width(&monitor.rect) as f32 / height(&monitor.rect) as f32).round();
            gfx.offscreen(w as u32, h as u32, |c| {
                c.image(&large, rect(0.0, 0.0, w, h), 1.0);
                Ok(())
            })
        };
        list.iter().zip(large).map(small).collect()
    }

    /// Takes a picture of every window of every space. The ones in `before` that are still good stay: Windows takes a
    /// moment to have something in a new one, and what is already on screen would blink.
    ///
    /// Only of those that are `wanted`, by their handle. Returns those that were not needed.
    fn collect(&self, model: &Model, minis: bool, held: Option<Id>, mut before: Vec<Item>, wanted: impl Fn(Id) -> bool) -> Vec<Item> {
        self.items.replace(Vec::new());
        let view = self.view.borrow();
        let sheet = view.as_ref().and_then(|v| v.sheet.as_ref());
        if let Some(sheet) = sheet {
            sheet.clear();
            for item in self.landed.borrow_mut().iter_mut().flat_map(|(there, ..)| there) {
                if let Picture::Card(card) = &mut item.picture {
                    sheet.lift(card);
                }
            }
        }
        let known: Vec<(Id, u32)> = model.windows.iter().map(|(id, w)| (*id, w.pid)).collect();
        let list = self.monitors.borrow();
        let mut items: Vec<Item> = Vec::new();
        // Whether each one still needs its shadow.
        let mut bare: Vec<bool> = Vec::new();
        let parts = parts_of(&known);
        let front = unsafe { GetForegroundWindow() };
        // Those of no space only matter while everything else moves, and only Windows 10 changes to the real windows at
        // once. Here they come little by little with the rest.
        let still = if minis || is_windows_11() { Vec::new() } else { loose(&parts) };
        for (part, owner) in parts.into_iter().chain(still.into_iter().map(|h| (h, id(h)))) {
            let is_held = held == Some(owner);
            let space = model.index_of(owner).filter(|_| !is_held);
            if space.is_none() && !is_held && model.windows.contains_key(&owner) || !wanted(owner) {
                continue;
            }
            let now = rect_of(part);
            let mut place = now;
            if let Some(kept) = model.windows.get(&owner).and_then(|w| w.home.as_ref()) {
                // Out of the screen: the parts are as far from it as the window they belong to.
                let (kept, owner) = (unpack(kept), rect_of(window(owner)));
                let (dx, dy) = (kept.left - owner.left, kept.top - owner.top);
                place = RECT { left: now.left + dx, top: now.top + dy, right: now.right + dx, bottom: now.bottom + dy };
            }
            let middle = ((place.left + place.right) / 2, (place.top + place.bottom) / 2);
            let holds = |m: &Monitor| (m.rect.left..m.rect.right).contains(&middle.0) && (m.rect.top..m.rect.bottom).contains(&middle.1);
            let monitor = list.iter().position(holds).unwrap_or(0);
            let Some((thumbnail, size)) = Thumbnail::new(self.glass, part).and_then(|t| t.size().map(|s| (t, s))) else { continue };
            let (home, cut) = pictured(part, &place, &now, size, sheet.is_some());
            let home = self.local(&home);
            let scale = list.get(monitor).map_or(1.0, |m| m.scale);
            let shadow = has_frame(part).then(|| (scale, has_dark_title(part)));
            let (mut small, mut is_bare) = (None, true);
            let same = |i: &Item| i.part == part && i.size == size && i.cut == cut && matches!(i.picture, Picture::Card(_));
            let picture = match (sheet, before.iter().position(same).map(|at| before.swap_remove(at))) {
                (Some(sheet), Some(Item { picture: Picture::Card(mut card), small: old, home: was, shadow: had, .. })) => {
                    sheet.put_back(&mut card, space.map(|_| monitor));
                    is_bare = was != home || had != shadow;
                    small = old;
                    Some(Picture::Card(card))
                }
                (Some(sheet), _) => sheet.add(part, cut, space.map(|_| monitor), None).ok().map(Picture::Card),
                (None, _) => Some(Picture::Plain(thumbnail)),
            };
            let Some(picture) = picture else { continue };
            bare.push(is_bare);
            items.push(Item {
                part,
                owner,
                space,
                monitor,
                place,
                seen: now,
                // Its picture is of another size once it is not minimized.
                resizes: resting::is_resting(part),
                held: is_held,
                home,
                shown: home,
                goal: home,
                sides: Default::default(),
                pose: [Spring::at(0.0), Spring::at(1.0)],
                pose_goal: [0.0, 1.0],
                icons: Spring::default(),
                icons_goal: 0.0,
                used: Spring::at(if part == front { 1.0 } else { 0.0 }),
                size,
                cut,
                picture,
                shadow,
                flat: resting::is_zoomed(part),
                small,
                small_now: home,
                small_goal: home,
                small_sides: Default::default(),
            });
        }
        #[cfg(debug_assertions)]
        for i in &items {
            log!("PICTURE {:?} {:?} space {:?} shadow {:?} {}", i.part, [i.home.left, i.home.top, i.home.right, i.home.bottom].map(|v| v as i32), i.space, i.shadow, class_name(i.part));
        }
        let mut shadows: Vec<Option<Cast>> = items.iter().zip(&bare).map(|(i, bare)| bare.then(|| i.soft()).flatten()).collect();
        if let Some((view, sheet)) = view.as_ref().zip(sheet) {
            for ((item, soft), _) in items.iter().zip(&shadows).zip(&bare).filter(|(_, bare)| **bare) {
                if let Picture::Card(card) = &item.picture
                    && let Err(e) = sheet.cast(&view.gfx, card, item.size_at_home(), soft.as_ref())
                {
                    log!("shadow of a picture: {e}");
                }
            }
        }
        if minis {
            // After the others, to be on top of them.
            for (item, soft) in items.iter_mut().zip(&mut shadows) {
                let tile = tile_number(item.monitor, item.space.unwrap_or_default());
                if let (Some(sheet), Some(SmallPicture::Sheet(small))) = (sheet, &item.small) {
                    sheet.put_back_small(small, tile);
                    continue;
                }
                item.small = match view.as_ref().zip(sheet) {
                    Some((view, sheet)) => {
                        let r = self.on_tile(item.monitor, &item.home);
                        let soft = soft.take().or_else(|| item.soft());
                        let soft = soft.as_ref().map(|s| (item.size_at_home(), s));
                        sheet.add_small(&view.gfx, item.part, item.cut, tile, r, bend(item, &r), soft).ok().map(SmallPicture::Sheet)
                    }
                    None => Thumbnail::new(self.glass, item.part).map(SmallPicture::Plain),
                };
            }
            self.titles.replace(known.iter().map(|(id, _)| (*id, window_text(window(*id)))).collect());
        }
        self.items.replace(items);
        self.count.set(model.spaces.len() + usize::from(self.guest.get() != Guest::None));
        before
    }

    /// Puts on top of the others the window that will be in use: the one asked for, or the first of a space.
    fn crown(&self, space: usize, wanted: Option<Id>) {
        let mut items = self.items.borrow_mut();
        let chosen = wanted.or_else(|| items.iter().rev().find(|i| i.space == Some(space)).map(|i| i.owner));
        for item in items.iter_mut().filter(|i| i.space.is_some() && Some(i.owner) == chosen) {
            if let Picture::Card(card) = &mut item.picture {
                card.raise(None);
            }
        }
    }

    /// Puts both windows above everything but the bar and the dock.
    fn raise(&self, with_desktop: bool) {
        unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> windows::core::BOOL {
            unsafe {
                if WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32).contains(WS_EX_TOPMOST) && IsWindowVisible(hwnd).as_bool() {
                    (*(list.0 as *mut Vec<HWND>)).push(hwnd);
                }
            }
            true.into()
        }
        let mut top: Vec<HWND> = Vec::new();
        let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut top as isize)) };
        let is_part = |h: &&HWND| {
            let class = class_name(**h);
            ["RustWin.Bar", "RustWin.Dock", "RustWin.Shadow", "RustWin.Side"].iter().any(|own| class.starts_with(own))
        };
        let after = top.iter().rev().find(is_part).copied().unwrap_or(HWND_TOPMOST);
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
        self.rising.set(true);
        unsafe {
            let _ = SetWindowPos(self.glass, Some(after), 0, 0, 0, 0, flags);
            if with_desktop {
                let _ = SetWindowPos(self.back, Some(self.glass), 0, 0, 0, 0, flags);
            }
        }
        self.rising.set(false);
    }

    /// While windows change places by themselves the real ones are already there, behind, and the user does not have to wait
    /// for the end to use them.
    fn let_through(&self, on: bool) {
        if self.lets.replace(Some(on)) == Some(on) {
            return;
        }
        for hwnd in [self.back, self.glass] {
            fade::let_through(hwnd, on);
        }
    }

    /// Covers the screen with a picture of it, so that the real windows can move behind.
    fn cover(&self) {
        self.let_through(self.mode.get().is_open());
        let shell = unsafe { GetShellWindow() };
        if let Some(sheet) = self.view.borrow_mut().as_mut().and_then(|v| v.sheet.as_mut()) {
            if let Err(e) = sheet.show_desktop(shell, &self.places()) {
                log!("desktop on the sheet: {e}");
            }
            sheet.fade(1.0);
        } else {
            let two = self.monitors.borrow().len() * 2;
            self.desktop.replace((0..two).filter_map(|_| Thumbnail::new(self.back, shell)).collect());
        }
        self.place_pictures();
        self.paint();
        self.raise(true);
        // Until it is really on screen.
        unsafe {
            let _ = DwmFlush();
            let _ = DwmFlush();
        }
    }

    // The ways to use it.

    /// Gets ready to go from the current space to another. The caller then moves the real windows, and calls
    /// [`Stage::run`]. `held` is a window that comes along, and `seen` says which ones are not at the side in stage mode.
    pub fn slide(&self, model: &Model, to: usize, held: Option<Id>, seen: impl Fn(Id) -> bool) -> Result<()> {
        if self.mode.get() == Mode::Hidden {
            self.prepare()?;
            self.collect(model, false, held, Vec::new(), seen);
            self.at.set(Spring::at(model.current as f32));
            self.mode.set(Mode::Sliding);
            self.open.set(0.0);
            self.cover();
        } else if self.mode.get() == Mode::Shelf {
            // The row stays over everything while the spaces go by.
            let before = self.items.take();
            self.collect(model, true, None, before, |_| true);
            self.show_those(&seen);
            self.at.set(Spring::at(model.current as f32));
            self.mode.set(Mode::Sliding);
            self.cover();
        }
        self.come_back();
        self.goal.set(to as f32);
        self.clock.wake();
        Ok(())
    }

    /// In stage mode, sets change places: each window goes from its pose in `from`, or from its place if it has none, to
    /// that in `to`. `front` are those that will be over the others, the first one over all, and `places` those that get
    /// another place. `involved` are those that move, and those that are seen in the middle.
    ///
    /// If they were already changing places, each one goes on from where it is and as fast as it was. Returns whether some
    /// have joined then, whose pictures are not there yet.
    pub fn swap(&self, model: &Model, from: &Poses, to: &Poses, front: &[Id], places: &[(Id, RECT)], involved: impl Fn(Id) -> bool) -> Result<bool> {
        let begins = self.mode.get() == Mode::Hidden;
        if !begins && self.mode.get() != Mode::Shifting {
            return Ok(false); // Whatever is on screen ends with every window in its place.
        }
        self.come_back();
        let mut before = self.items.take();
        let kept: Vec<Moving> = before.iter().map(Item::moving).collect();
        if begins {
            self.prepare()?;
        }
        before.extend(self.rested.take());
        let again: Vec<HWND> = before.iter().map(|i| i.part).collect();
        let rest = self.collect(model, false, None, before, |id| involved(id) || kept.iter().any(|k| k.part == window(id)));
        self.rest_for_later(rest);
        self.at.set(Spring::at(model.current as f32));
        self.goal.set(model.current as f32);
        self.open.set(0.0);
        self.rest(from, true);
        for item in self.items.borrow_mut().iter_mut().filter(|i| i.part == window(i.owner)) {
            if let Some((_, place)) = places.iter().find(|(id, _)| *id == item.owner) {
                item.place = *place;
                item.home = self.local(&pictured(item.part, place, &item.seen, item.size, true).0);
            }
        }
        self.rest(to, false);
        // The sides had them already.
        let given = self.given.take();
        let mut joined = given && !begins;
        for item in self.items.borrow_mut().iter_mut() {
            if let (true, Picture::Card(card)) = (again.contains(&item.part), &item.picture) {
                card.show(true);
            }
            match kept.iter().find(|k| k.part == item.part) {
                Some(k) => (item.shown, item.sides, item.pose, item.used) = (k.shown, k.sides, k.pose, k.used),
                None => joined |= !begins,
            }
        }
        front.iter().rev().for_each(|id| self.crown(model.current, Some(*id)));
        self.mode.set(Mode::Shifting);
        if begins {
            self.cover();
        }
        self.clock.wake();
        Ok(joined)
    }

    /// Goes on moving for a moment, until the pictures of those that have just joined are on screen. Who has them somewhere
    /// else keeps them there meanwhile.
    pub fn go_on(&self) {
        for _ in 0..2 {
            self.step();
            self.keep_up();
            self.place_pictures();
            let _ = unsafe { DwmFlush() };
        }
    }

    fn rest_for_later(&self, items: Vec<Item>) {
        let mut rested = self.rested.borrow_mut();
        rested.extend(items);
        rested.retain(|i| unsafe { IsWindow(Some(i.part)) }.as_bool());
    }

    /// Where windows are when nothing else moves them: in their place, or at the side in stage mode. It is where they are
    /// seen from now on if `at_once`, and where they go if not.
    fn rest(&self, poses: &Poses, at_once: bool) {
        let view = self.view.borrow();
        let sheet = view.as_ref().and_then(|v| Some((&v.gfx, v.sheet.as_ref()?)));
        let mut items = self.items.borrow_mut();
        let homes: Vec<(Id, RectF)> = items.iter().filter(|i| i.part == window(i.owner)).map(|i| (i.owner, i.home)).collect();
        for item in items.iter_mut().filter(|i| !i.held) {
            let main = homes.iter().find(|(id, _)| *id == item.owner).map_or(item.home, |(_, home)| *home);
            let (r, turn, seen) = match poses.get(&item.owner) {
                Some(pose) => (self.seated(item, &main, pose), pose.turn, pose.opacity),
                None => (item.home, 0.0, 1.0),
            };
            if let (Some(pose), Picture::Card(card), Some((gfx, sheet))) = (poses.get(&item.owner), &mut item.picture, sheet)
                && item.part == window(item.owner)
            {
                let (size, scale) = ((pose.r.right - pose.r.left, pose.r.bottom - pose.r.top), self.scale_of(item.monitor));
                let made = sheet.refine(card, item.part, item.cut, size).and_then(|()| sheet.cast_at_side(gfx, card, size, || shadow_of(item.part, size, scale)));
                let made = made.and_then(|()| sheet.edge(gfx, card, size, pose.round, scale));
                if let Err(e) = made {
                    log!("small picture: {e}");
                }
            }
            if at_once {
                item.shown = r;
                item.pose = [Spring::at(turn), Spring::at(seen)];
            } else {
                item.goal = r;
                item.pose_goal = [turn, seen];
            }
        }
    }

    /// Who knows how a window that goes to the side is seen there at each moment.
    pub fn follow_seats(&self, ask: AskSeat) {
        self.seats.replace(Some(ask));
    }

    /// The sides have just begun to show those that were on their way to them. Right after it, for both to be in the same
    /// frame of the screen.
    pub fn give_way(&self) {
        let view = self.view.borrow();
        let Some(sheet) = view.as_ref().and_then(|v| v.sheet.as_ref()) else { return };
        for item in self.items.borrow().iter().filter(|i| i.pose_goal[0] > 0.0) {
            if let Picture::Card(card) = &item.picture {
                card.give_way();
            }
        }
        sheet.commit();
        self.given.set(true);
    }

    /// How a window is seen now on screen, while sets change places.
    pub fn pose_of(&self, id: Id) -> Option<Pose> {
        if self.mode.get() != Mode::Shifting {
            return None;
        }
        let items = self.items.borrow();
        let item = items.iter().find(|i| i.owner == id && i.part == window(id))?;
        let (x, y, r) = (self.whole.get().left as f32, self.whole.get().top as f32, &item.shown);
        let [turn, opacity] = item.pose.map(|s| s.value);
        Some(Pose { r: RectF { left: r.left + x, top: r.top + y, right: r.right + x, bottom: r.bottom + y }, turn, opacity, round: 0.0 })
    }

    /// Those that go to the side go to where their place is now, and as it is: the others may be making room, or the mouse
    /// may be over it. So nothing changes when the side begins to show them itself.
    fn aim_at_seats(&self) {
        let seats = self.seats.borrow();
        let Some(ask) = seats.as_ref().filter(|_| matches!(self.mode.get(), Mode::Shifting | Mode::Leaving)) else { return };
        let mut items = self.items.borrow_mut();
        let homes: Vec<(Id, RectF)> = items.iter().filter(|i| i.part == window(i.owner)).map(|i| (i.owner, i.home)).collect();
        for item in items.iter_mut().filter(|i| i.pose_goal[0] > 0.0 && !i.held) {
            let Some(pose) = ask(item.owner) else { continue };
            let main = homes.iter().find(|(id, _)| *id == item.owner).map_or(item.home, |(_, home)| *home);
            item.goal = self.seated(item, &main, &pose);
            item.pose_goal = [pose.turn, pose.opacity];
        }
    }

    /// Where a part of a window is when the window, which is at `main` in its place, is seen like that at the side.
    fn seated(&self, item: &Item, main: &RectF, pose: &Pose) -> RectF {
        let r = self.local_f(&pose.r);
        let size = (r.right - r.left) / (main.right - main.left).max(1.0);
        if item.part == window(item.owner) { r } else { laid(&item.home, main, (r.left, r.top), size) }
    }

    fn local_f(&self, r: &RectF) -> RectF {
        let (x, y) = (self.whole.get().left as f32, self.whole.get().top as f32);
        RectF { left: r.left - x, top: r.top - y, right: r.right - x, bottom: r.bottom - y }
    }

    /// `poses` are those of the windows that are at the side in stage mode, and `badges` the icons of their sets.
    pub fn overview(&self, model: &Model, poses: &Poses, badges: &[Badge]) -> Result<()> {
        self.prepare()?;
        self.guest.set(Guest::None);
        self.collect(model, true, None, Vec::new(), |_| true);
        self.rest(poses, true);
        self.dress(badges, true);
        self.at.set(Spring::at(model.current as f32));
        self.goal.set(model.current as f32);
        self.grown.set(Spring::at(model.spaces.len() as f32));
        self.open.set(0.0);
        self.hover.set(None);
        self.selected.set(None);
        self.drag.set(None);
        self.mode.set(Mode::Overview);
        self.arrange_all();
        self.cover();
        self.tell_dock(true);
        rustwin_core::tasks::take_foreground(self.glass);
        self.clock.wake();
        Ok(())
    }

    /// The other windows, to fill the side that one has left free.
    pub fn beside(&self, model: &Model, taken: Id, free: RECT) -> Result<bool> {
        self.prepare()?;
        self.collect(model, false, None, Vec::new(), |_| true);
        self.items.borrow_mut().retain(|i| i.space == Some(model.current) && i.owner != taken && i.part == window(i.owner));
        if self.items.borrow().is_empty() {
            return Ok(false);
        }
        self.titles.replace(self.items.borrow().iter().map(|i| (i.owner, window_text(i.part))).collect());
        self.at.set(Spring::at(model.current as f32));
        self.goal.set(model.current as f32);
        self.open.set(0.0);
        self.hover.set(None);
        self.selected.set(None);
        self.free.set(self.local(&free));
        self.mode.set(Mode::Beside);
        let s = self.scale_of(self.free_monitor());
        {
            let mut items = self.items.borrow_mut();
            let sizes: Vec<RectF> = items.iter().map(|i| i.home).collect();
            let area = inset(self.free.get(), 28.0 * s, 28.0 * s);
            for (item, r) in items.iter_mut().zip(arrange(&sizes, area, 24.0 * s, CAPTION * s, 0.7)) {
                item.goal = r;
                // They grow where they are: from their places they would cross the whole screen.
                item.shown = inset(r, (r.right - r.left) * 0.06, (r.bottom - r.top) * 0.06);
            }
        }
        self.place_pictures();
        self.paint();
        self.raise(false);
        rustwin_core::tasks::take_foreground(self.glass);
        self.clock.wake();
        Ok(true)
    }

    /// Takes the windows back to their places, in the space where it is going. `front` is the one that will be in use, and
    /// `poses` are those of the windows that go to the side in stage mode, with the icons of their sets.
    pub fn leave(&self, to: usize, front: Option<Id>, poses: &Poses, badges: &[Badge]) {
        if self.guest.get() != Guest::None {
            self.guest.set(Guest::Goes);
        }
        self.dress(badges, false);
        self.crown(to, front);
        self.goal.set(to as f32);
        self.mode.set(Mode::Leaving);
        self.let_through(true);
        self.tell_dock(false);
        self.hover.set(None);
        self.rest(poses, false);
        self.clock.wake();
    }

    /// Gives the sets of the side their icons, which go with their first window. They were there and go away, or come if
    /// it is not `leaving` from there. The windows of each set are one over another in the same order as there.
    fn dress(&self, badges: &[Badge], leaving: bool) {
        let view = self.view.borrow();
        let Some((view, sheet)) = view.as_ref().and_then(|v| Some((v, v.sheet.as_ref()?))) else { return };
        let mut items = self.items.borrow_mut();
        items.iter_mut().for_each(|i| i.icons_goal = 0.0);
        for badge in badges {
            for (deep, id) in badge.windows.iter().enumerate().rev() {
                for item in items.iter_mut().filter(|i| i.owner == *id) {
                    let Picture::Card(card) = &mut item.picture else { continue };
                    if let (0, true, Some(icons)) = (deep, item.part == window(item.owner), &badge.icons) {
                        match sheet.dress(&view.gfx, card, icons) {
                            Ok(()) if leaving => item.icons = Spring::at(badge.much),
                            Ok(()) => item.icons_goal = badge.much,
                            Err(e) => log!("icons of a set: {e}"),
                        }
                    }
                    card.raise(None);
                }
            }
        }
    }

    /// Puts only the row of spaces at the top of the monitor where the mouse is. If the user has a window, a picture of it
    /// takes its place and goes on with the mouse: the real one can go when this returns.
    pub fn shelf(&self, model: &Model, held: Option<Id>, mouse: POINT) -> Result<()> {
        self.prepare()?;
        if !self.has_sheet() {
            return Err(Error::empty());
        }
        self.guest.set(Guest::None);
        self.collect(model, true, None, Vec::new(), |_| true);
        let whole = self.whole.get();
        let (x, y) = ((mouse.x - whole.left) as f32, (mouse.y - whole.top) as f32);
        let part = |at: f32, from: f32, to: f32| ((at - from) / (to - from).max(1.0)).clamp(0.0, 1.0);
        let taken = |held: Id| {
            let home = self.items.borrow().iter().find(|i| i.owner == held && i.part == window(held)).map(|i| i.home)?;
            let grip = (part(x, home.left, home.right), part(y, home.top, home.bottom));
            Some(Drag { window: held, from: (x, y), moved: true, grip, size: Spring::at(1.0), full: 1.0 })
        };
        let drag = held.map(|held| taken(held).ok_or_else(Error::empty)).transpose()?;
        self.at.set(Spring::at(model.current as f32));
        self.goal.set(model.current as f32);
        self.grown.set(Spring::at(model.spaces.len() as f32));
        self.open.set(0.0);
        self.opening.set(Spring::default());
        self.hover.set(None);
        self.selected.set(None);
        self.pointer.set((x, y));
        self.drag.set(drag);
        self.press.take();
        self.click.take();
        self.shelf_on.set(self.monitor_at(x, y));
        self.row.set(true);
        self.mode.set(Mode::Shelf);
        self.draw_over(true);
        self.show_only(held);
        if let Some(drag) = drag {
            self.lift(drag.window);
            self.hold(&drag);
        }
        self.place_pictures();
        self.paint();
        self.let_through(false);
        self.raise(false);
        // Until it is really on screen.
        for _ in 0..2 {
            let _ = unsafe { DwmFlush() };
        }
        self.clock.wake();
        Ok(())
    }

    /// Whether the row of spaces is over the windows that go by, and not under them as in the overview.
    fn draw_over(&self, windows: bool) {
        if let Some(sheet) = self.view.borrow().as_ref().and_then(|v| v.sheet.as_ref()) {
            sheet.draw_over(windows);
        }
    }

    /// Every other window is on screen, and only the small ones of the row are seen here.
    fn show_only(&self, held: Option<Id>) {
        self.show_those(|id| held == Some(id));
    }

    fn show_those(&self, seen: impl Fn(Id) -> bool) {
        for item in self.items.borrow().iter() {
            if let Picture::Card(card) = &item.picture {
                card.show(seen(item.owner));
            }
        }
    }

    /// Whether the row of spaces is still wanted after going from one to another with it.
    pub fn keeps_row(&self) -> bool {
        self.mode.get() == Mode::Sliding && self.row.get()
    }

    /// The real windows of the new space are in their place, and only the row is left of all the rest.
    pub fn leave_only_row(&self) {
        const STEPS: i32 = 6;
        let _ = unsafe { ShowWindow(self.back, SW_HIDE) };
        // Until it has really gone: it is black.
        let _ = unsafe { DwmFlush() };
        let fade = |much: f32| {
            if let Some(sheet) = self.view.borrow().as_ref().and_then(|v| v.sheet.as_ref()) {
                sheet.fade_windows(much);
                sheet.commit();
            }
        };
        // Windows 10 fades each picture on its own, and the desktop would be seen through the windows.
        for step in 1..=if is_windows_11() { STEPS } else { 0 } {
            fade(1.0 - step as f32 / STEPS as f32);
            let _ = unsafe { DwmFlush() };
            if is_pressed() {
                // The user is already going to another one.
                break;
            }
        }
        self.show_only(None);
        if let Some(sheet) = self.view.borrow_mut().as_mut().and_then(|v| v.sheet.as_mut()) {
            sheet.leave_desktop();
        }
        fade(1.0);
        self.mode.set(Mode::Shelf);
        self.place_pictures();
        self.paint();
    }

    /// While the spaces go by under the row, the mouse is still for it, until it leaves.
    fn tend_row(&self) {
        if self.keeps_row() {
            let (_, over) = self.look_at_row(rustwin_core::win::cursor());
            if !over {
                self.row.set(false);
            }
        }
    }

    /// Whether the row of spaces is there with the mouse free.
    fn takes_clicks(&self) -> bool {
        self.mode.get() == Mode::Shelf || self.keeps_row()
    }

    /// What the user has clicked in the row since the last time. It is what Windows says, and not how the button is now: it
    /// may have gone down and up while something else was being done.
    pub fn take_click(&self) -> Option<Spot> {
        self.click.take()
    }

    /// The model has another number of spaces than the row.
    pub fn is_behind(&self, model: &Model) -> bool {
        self.guest.get() == Guest::None && self.count.get() != model.spaces.len()
    }

    /// Goes on while `each`, which is asked before every frame, says so.
    pub fn run_shelf(&self, each: impl Fn() -> bool) {
        if self.running.replace(true) {
            return;
        }
        while each() && self.mode.get() == Mode::Shelf {
            let _ = self.step() | self.deliver() | self.let_go();
            self.keep_up();
            self.place_pictures();
            self.paint();
            if !pump() {
                break;
            }
        }
        self.running.set(false);
    }

    /// The mouse goes on with the window. The row leaves when they go away from it, and comes back with them.
    pub fn take_to(&self, mouse: POINT) {
        let whole = self.whole.get();
        let (x, y) = ((mouse.x - whole.left) as f32, (mouse.y - whole.top) as f32);
        self.pointer.set((x, y));
        let m = self.shelf_on.get();
        let more = if self.row.get() { SHELF_LEAVES } else { 0.0 } * self.scale_of(m);
        self.show_row(self.monitor_at(x, y) == m && y < self.strip_bottom(m) + more);
        if let Some(drag) = self.drag.get() {
            self.hold_over(drag.window, x, y);
        }
    }

    /// The mouse has no window. Returns what it has under it in the row, and whether it is over the row at all: out of it, it is
    /// for the real windows.
    pub fn look_at_row(&self, mouse: POINT) -> (Option<Spot>, bool) {
        let whole = self.whole.get();
        let (x, y) = ((mouse.x - whole.left) as f32, (mouse.y - whole.top) as f32);
        self.pointer.set((x, y));
        let m = self.shelf_on.get();
        let over = self.monitor_at(x, y) == m && y < self.strip_bottom(m);
        let spot = self.hit_row(x, y).filter(|_| over && self.row.get());
        self.hover.set(spot);
        self.let_through(!over);
        (spot, over)
    }

    pub fn show_row(&self, on: bool) {
        self.row.set(on);
        self.clock.wake();
    }

    /// The window is in its true size, and nothing else is seen.
    pub fn is_out_of_shelf(&self) -> bool {
        let whole_size = self.drag.get().is_some_and(|d| (d.size.value - d.full).abs() < 0.004);
        !self.row.get() && self.is_row_away() && whole_size
    }

    pub fn is_row_away(&self) -> bool {
        self.open.get() < 0.01
    }

    /// The space where the window would go if the user let it go now.
    pub fn space_under(&self) -> Option<usize> {
        let (x, y) = self.pointer.get();
        self.space_of(self.hit_space(x, y))
    }

    pub fn drop_from_hand(&self, space: usize) {
        if let Some(drag) = self.drag.take() {
            self.hover.set(None);
            self.drop_in(drag.window, space);
            self.clock.wake();
        }
    }

    /// Nothing is on its way into the row, nor moves in it.
    pub fn is_row_still(&self) -> bool {
        let still = |i: &Item| i.small_now == i.small_goal;
        self.dropped.get().is_none() && self.landed.borrow().is_none() && self.grown.get().value == self.count.get() as f32 && self.items.borrow().iter().all(still)
    }

    /// Where the window would be seen in its true size, on screen.
    pub fn place_in_hand(&self) -> Option<RECT> {
        let (drag, (x, y), whole) = (self.drag.get()?, self.pointer.get(), self.whole.get());
        let home = self.items.borrow().iter().find(|i| i.owner == drag.window && i.part == window(drag.window)).map(|i| i.home)?;
        let (w, h) = (home.right - home.left, home.bottom - home.top);
        let (left, top) = ((x - drag.grip.0 * w).round() as i32 + whole.left, (y - drag.grip.1 * h).round() as i32 + whole.top);
        Some(RECT { left, top, right: left + w.round() as i32, bottom: top + h.round() as i32 })
    }

    /// The window goes back to the screen, where it will be seen at `r`, and the row leaves.
    pub fn take_back(&self, id: Id, r: &RECT) {
        self.drag.set(None);
        self.hover.set(None);
        let r = self.local(r);
        let mut items = self.items.borrow_mut();
        let Some(home) = items.iter().find(|i| i.owner == id && i.part == window(id)).map(|i| i.home) else { return };
        for item in items.iter_mut().filter(|i| i.owner == id) {
            item.goal = laid(&item.home, &home, (r.left, r.top), (r.right - r.left) / (home.right - home.left).max(1.0));
        }
        drop(items);
        self.show_row(false);
    }

    /// Whether it is already there.
    pub fn is_back(&self, id: Id) -> bool {
        self.is_row_away() && self.items.borrow().iter().filter(|i| i.owner == id).all(|i| i.shown == i.goal)
    }

    /// Whether the row of spaces of a monitor is on screen.
    fn has_row(&self, monitor: usize) -> bool {
        match self.mode.get() {
            Mode::Overview | Mode::Leaving => true,
            Mode::Shelf => monitor == self.shelf_on.get(),
            Mode::Sliding => self.open.get() > 0.0 && monitor == self.shelf_on.get(),
            _ => false,
        }
    }

    /// The model changed while the overview is on screen. `places` are those of the windows that have another one because of
    /// it, and the small ones are seen going there.
    pub fn follow(&self, model: &Model, places: &[(Id, RECT)]) {
        let before = self.items.take();
        let kept: Vec<Moving> = before.iter().map(Item::moving).collect();
        self.collect(model, true, None, before, |_| true);
        for item in self.items.borrow_mut().iter_mut() {
            // From where it was seen, if it was, and without stopping.
            if let Some(k) = kept.iter().find(|k| k.part == item.part) {
                (item.shown, item.sides, item.icons) = (k.shown, k.sides, k.icons);
                (item.small_now, item.small_sides) = k.small;
            }
            if let Some((_, place)) = places.iter().find(|(id, _)| item.part == window(*id)) {
                item.place = *place;
                item.home = self.local(&pictured(item.part, place, &item.seen, item.size, true).0);
                item.small_goal = item.home;
            }
        }
        if self.mode.get() == Mode::Shelf {
            self.show_only(None);
        }
        self.goal.set(model.current as f32);
        self.at.set(Spring::at(self.at.get().value.clamp(0.0, model.spaces.len() as f32 - 1.0)));
        self.arrange_all();
        self.clock.wake();
    }

    /// The overview goes to another space without leaving.
    pub fn turn(&self, to: usize) {
        self.goal.set(to as f32);
        self.selected.set(None);
        self.hover.set(None);
        self.clock.wake();
    }

    /// Whether nothing is moving. False from inside the movement.
    pub fn is_still(&self) -> bool {
        !self.running.get()
    }

    pub fn glass(&self) -> HWND {
        self.glass
    }

    /// The side offered in `Mode::Beside`, on screen.
    pub fn free_side(&self) -> RECT {
        let (r, whole) = (self.free.get(), self.whole.get());
        RECT { left: r.left as i32 + whole.left, top: r.top as i32 + whole.top, right: r.right as i32 + whole.left, bottom: r.bottom as i32 + whole.top }
    }

    fn free_monitor(&self) -> usize {
        let r = self.free.get();
        self.monitor_at((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)
    }

    pub fn is_shown(&self) -> bool {
        self.mode.get() != Mode::Hidden
    }

    fn arrange_all(&self) {
        let list = self.monitors.borrow();
        let mut items = self.items.borrow_mut();
        for space in 0..self.count.get() {
            for (m, monitor) in list.iter().enumerate() {
                let (s, whole) = (monitor.scale, self.local(&monitor.rect));
                let room = self.dock.get();
                let dock = if m == 0 || room.everywhere { room.tall + 12.0 } else { 0.0 };
                let area = RectF { left: whole.left + 56.0 * s, top: self.strip_bottom(m) + 20.0 * s, right: whole.right - 56.0 * s, bottom: whole.bottom - dock.max(96.0) * s };
                // Dialogs go with their window.
                let main: Vec<usize> = (0..items.len()).filter(|i| self.dropped.get().is_none_or(|(id, _)| id != items[*i].owner) && items[*i].space == Some(space) && items[*i].monitor == m && items[*i].part == window(items[*i].owner)).collect();
                let sizes: Vec<RectF> = main.iter().map(|i| items[*i].home).collect();
                for (i, r) in main.iter().zip(arrange(&sizes, area, 32.0 * s, CAPTION * s, 0.86)) {
                    let (home, owner) = (items[*i].home, items[*i].owner);
                    let scale = (r.right - r.left) / (home.right - home.left).max(1.0);
                    for item in items.iter_mut().filter(|o| o.owner == owner) {
                        let own = item.home;
                        let goal = rect(r.left + (own.left - home.left) * scale, r.top + (own.top - home.top) * scale, (own.right - own.left) * scale, (own.bottom - own.top) * scale);
                        // In whole pixels, for its edges to be sharp and what goes around them even.
                        item.goal = RectF { left: goal.left.round(), top: goal.top.round(), right: goal.right.round(), bottom: goal.bottom.round() };
                    }
                }
            }
        }
    }

    // Movement.

    /// Moves everything until it stops. Messages are still attended, so that another key can change the way.
    pub fn run(&self) {
        if self.running.replace(true) {
            return;
        }
        let before = MOVING.replace(true);
        let (start, mut frames) = (Instant::now(), 0);
        #[cfg(debug_assertions)]
        let (mut worst, mut last) = (0u128, Instant::now());
        loop {
            frames += 1;
            #[cfg(debug_assertions)]
            {
                worst = worst.max(last.elapsed().as_millis());
                last = Instant::now();
            }
            self.tend_row();
            let moving = self.step() | self.deliver() | self.let_go();
            self.keep_up();
            self.place_pictures();
            // Both wait for the screen, and one is enough.
            if self.open.get() > 0.0 || !matches!(self.mode.get(), Mode::Sliding | Mode::Shifting) {
                self.paint();
            } else {
                let _ = unsafe { DwmFlush() };
            }
            if !moving || self.mode.get() == Mode::Hidden || !pump() {
                break;
            }
        }
        #[cfg(debug_assertions)]
        log!("FRAMES {frames} in {} ms, the longest {worst} ms, {:?}", start.elapsed().as_millis(), self.mode.get());
        miniature::keep_pace(frames, start.elapsed());
        self.running.set(false);
        MOVING.set(before);
    }

    /// For what begins here and not in who owns this. If the user goes to a space before it stops, whoever answers
    /// finds everything already moving and leaves: without this, the picture would stay in front of the real windows.
    fn run_and_tell(&self) {
        let own = self.is_still();
        self.run();
        if own {
            (self.listener)(Choice::Still);
        }
    }

    /// Looks at the windows that have just come to the screen, before anything moves.
    pub fn begin(&self) {
        // Until they are really there for those who draw them.
        let _ = unsafe { DwmFlush() };
        self.keep_up();
        self.place_pictures();
        // The wait does not count as part of the movement.
        self.clock.frame();
    }

    /// The real windows move behind, and Windows does not cut a maximized one in the same way when it is out of the
    /// screen. Its picture has to be made again as soon as it comes or goes, or it would be seen a little off.
    fn keep_up(&self) {
        let view = self.view.borrow();
        let sheet = view.as_ref().and_then(|v| v.sheet.as_ref());
        for item in self.items.borrow_mut().iter_mut() {
            let (now, zoomed) = (rect_of(item.part), resting::is_zoomed(item.part));
            item.resizes |= matches!(self.mode.get(), Mode::Shifting | Mode::Overview | Mode::Shelf) && (width(&now), height(&now)) != (width(&item.seen), height(&item.seen));
            // Windows 11 cuts the others always in the same way.
            if is_windows_11() && !item.held && !zoomed && !item.resizes {
                continue;
            }
            // What Windows says of a maximized one, or of one that takes another size, may come later than its place.
            if now == item.seen && !zoomed && !item.resizes {
                continue;
            }
            item.seen = now;
            if item.held {
                item.place = now;
                item.home = self.local(&pictured(item.part, &now, &now, item.size, false).0);
                (item.shown, item.goal) = (item.home, item.home);
            }
            let Some(size) = Thumbnail::new(self.glass, item.part).and_then(|t| t.size()).filter(|s| *s != item.size) else { continue };
            let (home, cut) = pictured(item.part, &item.place, &now, size, sheet.is_some() && !item.held);
            if let (Picture::Card(card), Some(sheet)) = (&mut item.picture, sheet)
                && let Err(e) = card.renew(sheet, item.part, cut)
            {
                log!("picture: {e}");
                continue;
            }
            if let (Some(SmallPicture::Sheet(small)), Some(sheet)) = (&mut item.small, sheet)
                && let Err(e) = small.renew(sheet, item.part, cut)
            {
                log!("picture in the row: {e}");
            }
            (item.size, item.cut) = (size, cut);
            item.home = self.local(&home);
            match self.mode.get() {
                Mode::Sliding => (item.shown, item.goal) = (item.home, item.home),
                // Those that go to the side do not go to their place.
                Mode::Leaving | Mode::Shifting if item.pose_goal[0] == 0.0 => item.goal = item.home,
                _ => {}
            }
        }
    }

    fn step(&self) -> bool {
        self.aim_at_seats();
        let elapsed = self.clock.frame();
        let mut at = self.at.get();
        at.go(self.goal.get(), elapsed, 14.0, 0.0005);
        self.at.set(at);
        let wanted = if matches!(self.mode.get(), Mode::Overview | Mode::Beside) || matches!(self.mode.get(), Mode::Shelf | Mode::Sliding) && self.row.get() { 1.0 } else { 0.0 };
        let mut opening = self.opening.get().resume(self.open.get());
        opening.go(wanted, elapsed, SOFT, 0.002);
        self.opening.set(opening);
        self.open.set(opening.value);
        let goes = self.guest.get() == Guest::Goes;
        let count = self.count.get() as f32 - if goes { 1.0 } else { 0.0 };
        let mut grown = self.grown.get();
        if grown.value > count && !goes {
            // One has gone.
            grown = Spring::at(count);
        }
        grown.go(count, elapsed, SOFT, 0.002);
        self.grown.set(grown);
        if goes && grown == Spring::at(count) {
            self.forget_guest();
        }
        let mut moving = at != Spring::at(self.goal.get()) || opening != Spring::at(wanted) || grown != Spring::at(count);
        let drag = self.drag.get().filter(|d| d.moved);
        if let Some(mut drag) = drag {
            let size = self.held_size(&drag);
            drag.size.go(size, elapsed, 24.0, 0.0004);
            moving |= drag.size != Spring::at(size);
            self.drag.set(Some(drag));
            self.hold(&drag);
        }
        // Whoever takes the keyboard meanwhile gets its shadow on the way, and is already like the real one at the end.
        let front = unsafe { GetForegroundWindow() };
        for item in self.items.borrow_mut().iter_mut() {
            let used = if item.part == front { 1.0 } else { 0.0 };
            item.used.go(used, elapsed, SOFT, 0.004);
            moving |= item.used != Spring::at(used);
            if drag.is_some_and(|d| d.window == item.owner) {
                // It is not in the row, and will be at once where it is left.
                (item.small_now, item.small_sides) = (item.small_goal, Default::default());
                continue;
            }
            let goal = item.goal;
            moving |= approach(&mut item.shown, &goal, &mut item.sides, elapsed);
            for (pose, goal) in item.pose.iter_mut().zip(item.pose_goal) {
                pose.go(goal, elapsed, SOFT, 0.002);
                moving |= *pose != Spring::at(goal);
            }
            item.icons.go(item.icons_goal, elapsed, SOFT, 0.004);
            moving |= item.icons != Spring::at(item.icons_goal);
            moving |= item.small.is_some() && item.move_small(elapsed);
        }
        self.clock.keep(moving);
        moving
    }

    /// How large a window is while the user holds it: the nearer to the row of spaces the smaller, and over one of them
    /// as it will be in it.
    fn held_size(&self, drag: &Drag) -> f32 {
        let monitor = self.pointed();
        let tile = self.tile_scale(monitor);
        if matches!(self.hover.get(), Some(Spot::Space(_) | Spot::RemoveSpace(_) | Spot::AddSpace)) {
            return tile;
        }
        let near = self.strip_bottom(monitor);
        if self.mode.get() == Mode::Shelf {
            let far = ((self.pointer.get().1 - near) / (SHELF_ENDS * self.scale_of(monitor))).clamp(0.0, 1.0);
            let least = (tile * 1.8).min(drag.full);
            return least + (drag.full - least) * far * far * (3.0 - 2.0 * far);
        }
        let top = self.items.borrow().iter().find(|i| i.owner == drag.window && i.part == window(i.owner)).map_or(near, |i| i.goal.top);
        let far = ((self.pointer.get().1 - near) / (top.max(near + 1.0) - near)).clamp(0.0, 1.0);
        let least = (tile * 1.8).min(drag.full);
        // Slow at both ends.
        least + (drag.full - least) * far * far * (3.0 - 2.0 * far)
    }

    /// Puts what the user holds under the mouse, by the same part all the time.
    fn hold(&self, drag: &Drag) {
        let (x, y) = self.pointer.get();
        let mut items = self.items.borrow_mut();
        let Some(home) = items.iter().find(|i| i.owner == drag.window && i.part == window(drag.window)).map(|i| i.home) else { return };
        let size = drag.size.value;
        // One that comes from the screen is held by its title, and would hang from the mouse when it is small.
        let middle = if self.mode.get() == Mode::Shelf { ((1.0 - size) / 0.7).clamp(0.0, 1.0) } else { 0.0 };
        let grip = |at: f32| at + (0.5 - at) * middle;
        let (left, top) = (x - grip(drag.grip.0) * (home.right - home.left) * size, y - grip(drag.grip.1) * (home.bottom - home.top) * size);
        for item in items.iter_mut().filter(|i| i.owner == drag.window) {
            item.shown = laid(&item.home, &home, (left, top), size);
        }
    }

    /// The window goes into the picture of a space, to the very place it will have there. The others make room.
    ///
    /// It stays on its monitor, so it always goes to the row of that one.
    fn drop_in(&self, id: Id, space: usize) {
        for item in self.items.borrow_mut().iter_mut().filter(|i| i.owner == id) {
            // Where they will be when they stop: a new one may be still growing.
            let (tiles, plus) = self.tiles_when(item.monitor, self.count.get() as f32);
            // A space that does not exist yet begins in the middle of its button.
            let corner = tiles.get(space).map(|t| (t.left, t.top)).unwrap_or_else(|| {
                let wide = tiles.first().map_or(plus.right - plus.left, |t| t.right - t.left);
                ((plus.left + plus.right - wide) / 2.0, plus.top)
            });
            let r = self.on_tile(item.monitor, &item.small_goal);
            item.goal = RectF { left: corner.0 + r.left, top: corner.1 + r.top, right: corner.0 + r.right, bottom: corner.1 + r.bottom };
        }
        self.dropped.set(Some((id, space)));
        self.arrange_all();
    }

    /// The window that is still on its way into a space, and the space. It is not any more.
    pub fn take_dropped(&self) -> Option<(Id, usize)> {
        let dropped = self.dropped.take();
        if dropped.is_some() {
            self.accept_guest();
        }
        dropped
    }

    /// Once the window is in its place, it really goes to that space. Returns whether it has just happened.
    fn deliver(&self) -> bool {
        let Some((id, space)) = self.dropped.get() else { return false };
        let there = |i: &Item| [(i.shown.left, i.goal.left), (i.shown.top, i.goal.top), (i.shown.right, i.goal.right), (i.shown.bottom, i.goal.bottom)].iter().all(|(a, b)| (a - b).abs() < 1.0);
        if !self.items.borrow().iter().filter(|i| i.owner == id).all(there) {
            return false;
        }
        self.dropped.set(None);
        let (there, others) = self.items.take().into_iter().partition(|i| i.owner == id);
        self.items.replace(others);
        self.landed.replace(Some((there, Instant::now(), space)));
        self.accept_guest();
        (self.listener)(Choice::Send(id, space));
        true
    }

    /// Takes out the picture of a window that has just gone, when the new one is there. Whether it is still waiting.
    fn let_go(&self) -> bool {
        const PATIENCE: Duration = Duration::from_millis(260);
        let mut landed = self.landed.borrow_mut();
        let Some((there, since, _)) = &*landed else { return false };
        if since.elapsed() < PATIENCE {
            return true;
        }
        for item in there {
            if let Picture::Card(card) = &item.picture {
                card.take_off();
            }
        }
        *landed = None;
        true
    }

    // Every monitor has its row of spaces, with its own windows in it.

    fn strip_top(&self, monitor: usize) -> f32 {
        let list = self.monitors.borrow();
        let Some(monitor) = list.get(monitor) else { return 0.0 };
        let s = monitor.scale;
        let bar = self.bar.get() * s;
        self.local(&monitor.rect).top + bar + TOP * s
    }

    fn strip_bottom(&self, monitor: usize) -> f32 {
        self.strip_top(monitor) + (TILE + LABEL) * self.scale_of(monitor)
    }

    /// Where the picture of each space goes in the row at the top of a monitor, and the button to add one.
    fn tiles(&self, monitor: usize) -> (Vec<RectF>, RectF) {
        self.tiles_when(monitor, self.grown.get().value)
    }

    /// The same when so many of them have their place.
    fn tiles_when(&self, monitor: usize, grown: f32) -> (Vec<RectF>, RectF) {
        let list = self.monitors.borrow();
        let Some(own) = list.get(monitor) else { return Default::default() };
        let (s, whole) = (own.scale, self.local(&own.rect));
        let (w, h) = tile_size(own, self.count.get());
        let (gap, plus) = (BETWEEN_TILES * s, h * 0.6);
        let top = (self.strip_top(monitor) - (1.0 - self.open.get()) * (TILE + LABEL + TOP + 60.0) * s).round();
        row(self.count.get(), grown, (whole.left + whole.right) / 2.0, top, (w, h), gap, plus)
    }

    /// The corner of the picture of a space as if it had all its size already. What is in it does not grow: the picture
    /// opens around it.
    fn corner(&self, monitor: usize, tile: &RectF) -> (f32, f32) {
        let (w, h) = self.monitors.borrow().get(monitor).map_or((0.0, 0.0), |m| tile_size(m, self.count.get()));
        ((tile.left + tile.right - w) / 2.0, (tile.top + tile.bottom - h) / 2.0)
    }

    /// How much of a space there is in the row at the top, from 0 to 1.
    fn presence(&self, space: usize) -> f32 {
        (self.grown.get().value - space as f32).clamp(0.0, 1.0)
    }

    /// How much smaller the picture of a space is.
    fn tile_scale(&self, monitor: usize) -> f32 {
        let list = self.monitors.borrow();
        list.get(monitor).map_or(0.1, |m| tile_size(m, self.count.get()).1 / height(&m.rect) as f32)
    }

    /// Where something of a monitor is on the picture of its space.
    fn on_tile(&self, monitor: usize, r: &RectF) -> RectF {
        let scale = self.tile_scale(monitor);
        let own = self.monitors.borrow().get(monitor).map_or(RectF::default(), |m| self.local(&m.rect));
        // In whole pixels, for its edges to be sharp.
        let (left, top) = (((r.left - own.left) * scale).round(), ((r.top - own.top) * scale).round());
        RectF { left, top, right: ((r.right - own.left) * scale).round().max(left + 1.0), bottom: ((r.bottom - own.top) * scale).round().max(top + 1.0) }
    }

    /// How far to one side the windows of a space are now, on a monitor.
    fn shift(&self, space: Option<usize>, monitor: &RectF) -> f32 {
        let Some(space) = space else { return 0.0 };
        (space as f32 - self.at.get().value) * (monitor.right - monitor.left + BETWEEN * self.scale())
    }

    fn place_pictures(&self) {
        let list = self.monitors.borrow();
        let rows: Vec<Vec<RectF>> = (0..list.len()).map(|m| self.tiles(m).0).collect();
        let drag = self.drag.get().filter(|d| d.moved);
        let beside = self.mode.get() == Mode::Beside;
        let (whole, open) = (self.local(&self.whole.get()), self.open.get());
        self.place_desktop();
        self.shade_those_in_use();
        for item in self.items.borrow().iter() {
            let Some(monitor) = list.get(item.monitor).map(|m| self.local(&m.rect)) else { continue };
            let held = drag.is_some_and(|d| d.window == item.owner);
            let dx = if held { 0.0 } else { self.shift(item.space, &monitor) };
            let r = RectF { left: item.shown.left + dx, right: item.shown.right + dx, ..item.shown };
            let dropped = self.dropped.get().is_some_and(|(id, _)| id == item.owner);
            if let Some(SmallPicture::Sheet(small)) = &item.small {
                // It is not there while the user has it.
                small.show(!held && !dropped);
                let r = self.on_tile(item.monitor, &item.small_now);
                small.place(&r, bend(item, &r));
            }
            let held = held || dropped;
            let opacity = match () {
                _ if held && !dropped => 0.92,
                _ if beside => open,
                _ => 1.0,
            };
            match &item.picture {
                Picture::Card(card) => {
                    let turn = item.pose[0].value;
                    let (straight, turned) = (bend(item, &r), ROUND * self.scale_of(item.monitor));
                    card.shade(if item.flat { item.smallness(&r) } else { 1.0 }, item.used.value);
                    card.pose(&Pose { r, turn, opacity: opacity * item.pose[1].value, round: straight + (turned - straight) * turn.clamp(0.0, 1.0) });
                    let scale = self.scale_of(item.monitor);
                    card.place_badge(badge_at(&r, scale, item.icons.value), opacity * item.pose[1].value * item.icons.value);
                }
                Picture::Plain(picture) => picture.show_within(r, if held { whole } else { monitor }, item.size, opacity),
            }
            // On the sheet they go with the picture of their space.
            if let (Some(SmallPicture::Plain(small)), Some(tile)) = (&item.small, item.space.and_then(|s| rows[item.monitor].get(s))) {
                let place = self.on_tile(item.monitor, &item.small_now);
                let (x, y) = self.corner(item.monitor, tile);
                let place = RectF { left: place.left + x, top: place.top + y, right: place.right + x, bottom: place.bottom + y };
                small.show_within(place, *tile, item.size, if open > 0.02 { 1.0 } else { 0.0 });
            }
        }
        if let Some(view) = &*self.view.borrow()
            && let Some(sheet) = &view.sheet
        {
            let shown = open > 0.02 && !beside;
            let window = if open > 0.0 { self.chosen(&view.theme, &list) } else { self.underlined() };
            sheet.surround(&view.gfx, window, if open > 0.0 { open } else { 1.0 });
            for (m, tiles) in rows.iter().enumerate() {
                let shown = shown && self.has_row(m);
                (0..MOST).for_each(|i| sheet.place_tile(tile_number(m, i), tiles.get(i).filter(|_| shown).map(|t| (*t, self.corner(m, t)))));
            }
            // A window that has just gone into a space goes with the picture of it, which may still be on its way.
            if let Some((there, _, space)) = &*self.landed.borrow() {
                for item in there {
                    if let (Picture::Card(card), Some(tile)) = (&item.picture, rows.get(item.monitor).and_then(|t| t.get(*space))) {
                        let (x, y) = self.corner(item.monitor, tile);
                        let r = self.on_tile(item.monitor, &item.small_goal);
                        let r = RectF { left: x + r.left, top: y + r.top, right: x + r.right, bottom: y + r.bottom };
                        card.pose(&Pose { r, turn: 0.0, opacity: 1.0, round: bend(item, &r) });
                    }
                }
            }
            sheet.commit();
        }
    }

    /// Makes the shadow of the window in use for those that begin to need it.
    fn shade_those_in_use(&self) {
        let view = self.view.borrow();
        let Some((view, sheet)) = view.as_ref().and_then(|v| Some((v, v.sheet.as_ref()?))) else { return };
        for item in self.items.borrow().iter().filter(|i| i.used.value > 0.0) {
            if let (Picture::Card(card), Some((scale, dark))) = (&item.picture, item.shadow)
                && !card.has_more()
                && let Err(e) = sheet.cast_more(&view.gfx, card, shadow::more_in_use(item.size_at_home(), scale, dark).as_ref())
            {
                log!("shadow of the window in use: {e}");
            }
        }
    }

    fn is_chosen(&self, item: &Item) -> bool {
        self.hover.get() == Some(Spot::Window(item.owner)) || self.selected.get() == Some(item.owner)
    }

    /// Says which window has a line around it while they change places, and how it is.
    pub fn underline(&self, window: Option<(Id, Look)>) {
        self.line.set(window);
    }

    fn underlined(&self) -> Option<(RectF, Look)> {
        let (id, look) = self.line.get().filter(|_| self.mode.get() == Mode::Shifting)?;
        let items = self.items.borrow();
        items.iter().find(|i| i.owner == id && i.part == window(id)).map(|i| (i.shown, look))
    }

    /// Where the window that is chosen is seen, and how the line around it is.
    fn chosen(&self, theme: &Theme, list: &[Monitor]) -> Option<(RectF, Look)> {
        let items = self.items.borrow();
        let item = items.iter().find(|i| i.part == window(i.owner) && self.is_chosen(i))?;
        let monitor = self.local(&list.get(item.monitor)?.rect);
        let dx = self.shift(item.space, &monitor);
        let r = RectF { left: item.shown.left + dx, right: item.shown.right + dx, ..item.shown };
        let look = Look { radius: bend(item, &r), thick: (LINE * self.scale_of(item.monitor)).round().max(2.0), color: theme.colors.accent.alpha(1.0) };
        (dx.abs() < monitor.right - monitor.left).then_some((r, look))
    }

    /// The desktop goes with its space, and the next one comes with its own.
    fn place_desktop(&self) {
        if self.mode.get() == Mode::Beside {
            return;
        }
        let first = self.at.get().value.floor() as i32;
        let view = self.view.borrow();
        let sheet = view.as_ref().and_then(|v| v.sheet.as_ref());
        let plain = self.desktop.borrow();
        let whole = self.whole.get();
        let size = (width(&whole), height(&whole));
        for (m, place) in self.places().iter().enumerate() {
            let at = [first, first + 1].map(|space| {
                let there = (0..self.count.get() as i32).contains(&space);
                there.then(|| self.shift(Some(space as usize), place)).filter(|dx| dx.abs() < place.right - place.left)
            });
            if let Some(sheet) = sheet {
                sheet.move_desktop(m, at);
                continue;
            }
            for (picture, dx) in plain.iter().skip(m * 2).zip(at) {
                let Some(dx) = dx else {
                    picture.hide();
                    continue;
                };
                // Only the part of this monitor, wherever it is now.
                let clip = RectF { left: place.left.max(place.left + dx), right: place.right.min(place.right + dx), ..*place };
                picture.show_within(RectF { left: dx, top: 0.0, right: dx + size.0 as f32, bottom: size.1 as f32 }, clip, size, 1.0);
            }
        }
    }

    // Painting: what is under the pictures.

    fn paint(&self) {
        let mut failed = false;
        if let Some(view) = &*self.view.borrow() {
            let drawn = view.surface.draw(|c| {
                match self.mode.get() {
                    Mode::Beside => self.draw_beside(c, view),
                    Mode::Shelf | Mode::Sliding if self.open.get() > 0.0 => self.draw_shelf(c, view),
                    _ if self.open.get() > 0.0 => self.draw_overview(c, view),
                    _ => {}
                }
                Ok(())
            });
            if let Err(e) = drawn {
                log!("stage: {e}");
                failed = true;
            }
        }
        if failed {
            self.hide();
            self.view.replace(None);
        }
    }

    /// In the middle of a place.
    fn write(&self, c: &Canvas, gfx: &Gfx, font: &Font, text: &str, r: RectF, color: Color) {
        let Ok(layout) = gfx.layout(text, font, (r.right - r.left).max(1.0), r.bottom - r.top) else { return };
        let used = rustwin_core::gfx::measure(&layout).0.min(r.right - r.left);
        c.text(&layout, (r.left + (r.right - r.left - used) / 2.0).round(), r.top, color);
    }

    fn draw_window(&self, c: &Canvas, view: &View, item: &Item, r: RectF) {
        let (s, open) = (self.scale_of(item.monitor), self.open.get());
        let white = Color::rgb(255, 255, 255);
        let chosen = self.is_chosen(item);
        if self.has_sheet() {
            // The line around it goes over the windows.
        } else if chosen {
            let edge = (LINE * s).round();
            c.fill_round(inset(r, -edge, -edge), bend(item, &r) + edge, view.theme.colors.accent.alpha(1.0).faded(open));
        } else {
            // A soft edge, so that dark windows are seen on a dark desktop. On the sheet they have their shadow.
            for (out, much) in [(5.0, 0.05), (3.0, 0.08), (1.0, 0.16)] {
                c.fill_round(inset(r, -out * s, -out * s), (out + 6.0) * s, Color::rgb(0, 0, 0).alpha(much * open));
            }
        }
        if self.drag.get().is_some_and(|d| d.moved && d.window == item.owner) || self.dropped.get().is_some_and(|(id, _)| id == item.owner) {
            return; // It would be read over the name of a space.
        }
        let titles = self.titles.borrow();
        let title = titles.iter().find(|(id, _)| *id == item.owner).map_or("", |(_, t)| t.as_str());
        let line = RectF { left: r.left, right: r.right, top: r.bottom + 6.0 * s, bottom: r.bottom + CAPTION * s };
        self.write(c, &view.gfx, view.font(item.monitor, chosen), title, line, white.faded(open * if chosen { 1.0 } else { 0.78 }));
    }

    fn draw_overview(&self, c: &Canvas, view: &View) {
        let open = self.open.get();
        let whole = self.local(&self.whole.get());
        let white = Color::rgb(255, 255, 255);
        c.fill(whole, Color::rgb(8, 12, 18).alpha(0.58 * open));
        let list = self.monitors.borrow();
        for item in self.items.borrow().iter().filter(|i| i.part == window(i.owner)) {
            let Some(monitor) = list.get(item.monitor).map(|m| self.local(&m.rect)) else { continue };
            let dx = if self.drag.get().is_some_and(|d| d.moved && d.window == item.owner) { 0.0 } else { self.shift(item.space, &monitor) };
            if dx.abs() < monitor.right - monitor.left {
                self.draw_window(c, view, item, RectF { left: item.shown.left + dx, right: item.shown.right + dx, ..item.shown });
            }
        }
        (0..list.len()).for_each(|m| self.draw_row(c, view, m));
        let current = self.goal.get().round() as usize;
        for (m, monitor) in list.iter().enumerate() {
            if !self.items.borrow().iter().any(|i| i.space == Some(current) && i.monitor == m) {
                self.write(c, &view.gfx, view.font(m, false), tr("Nothing is open here", "Aquí no hay nada abierto"), self.local(&monitor.rect), white.faded(0.7 * open));
            }
        }
    }

    /// Only the row of spaces. It is darker behind, for it to be seen over any window.
    fn draw_shelf(&self, c: &Canvas, view: &View) {
        let (m, open) = (self.shelf_on.get(), self.open.get());
        let Some(monitor) = self.monitors.borrow().get(m).map(|m| self.local(&m.rect)) else { return };
        let s = self.scale_of(m);
        let bottom = monitor.top + (self.strip_bottom(m) - monitor.top + 10.0 * s) * open;
        let dark = Color::rgb(8, 12, 18);
        c.fill(RectF { bottom, ..monitor }, dark.alpha(0.72 * open));
        // Its end is soft.
        const STEPS: i32 = 14;
        let step = 3.0 * s;
        for i in 0..STEPS {
            let (top, left) = ((bottom + i as f32 * step).round(), 1.0 - (i as f32 + 0.5) / STEPS as f32);
            c.fill(RectF { top, bottom: (bottom + (i + 1) as f32 * step).round(), ..monitor }, dark.alpha(0.72 * open * left * left));
        }
        self.draw_row(c, view, m);
    }

    /// The spaces, at the top of a monitor.
    fn draw_row(&self, c: &Canvas, view: &View, m: usize) {
        let Some(fonts) = view.fonts.get(m) else { return };
        let (s, white) = (self.scale_of(m), Color::rgb(255, 255, 255));
        // The others show the same spaces, but the mouse is only on one.
        let hover = self.hover.get().filter(|_| self.pointed() == m);
        let (tiles, plus) = self.tiles(m);
        let current = self.goal.get().round() as usize;
        for (i, tile) in tiles.iter().enumerate() {
            let hot = matches!(hover, Some(Spot::Space(n) | Spot::RemoveSpace(n)) if n == i);
            let edge = (if i == current || hot { 3.0 * s } else { s }).round();
            let there = self.presence(i);
            let color = if i == current { view.theme.colors.accent.alpha(1.0) } else { white.faded(if hot { 0.9 } else { 0.35 }) };
            c.fill(inset(*tile, -edge, -edge), color.faded(there));
            match view.papers.get(m) {
                Some(paper) => c.image(paper, *tile, there),
                None => c.fill(*tile, Color::rgb(24, 32, 44).faded(there)),
            }
            let name = format!("{} {}", tr("Desktop", "Escritorio"), i + 1);
            let line = RectF { left: tile.left, right: tile.right, top: tile.bottom + 5.0 * s, bottom: tile.bottom + LABEL * s };
            self.write(c, &view.gfx, view.font(m, i == current), &name, line, white.faded(there * if i == current || hot { 1.0 } else { 0.75 }));
            // With a window in the hand it is only a place to leave it.
            if hot && tiles.len() > 1 && self.offers_to_remove() && self.drag.get().is_none() && self.dropped.get().is_none() {
                let r = remove_button(tile, s);
                if hover == Some(Spot::RemoveSpace(i)) {
                    c.fill_round(r, 4.0 * s, white.faded(0.22));
                }
                c.text_centred(&view.gfx, "\u{E711}", &fonts.small_glyphs, r, white);
            }
        }
        if tiles.len() < MOST {
            let hot = hover == Some(Spot::AddSpace);
            c.fill(plus, white.faded(if hot { 0.26 } else { 0.12 }));
            c.text_centred(&view.gfx, "\u{E710}", &fonts.glyphs, plus, white);
        }
    }

    fn draw_beside(&self, c: &Canvas, view: &View) {
        let monitor = self.free_monitor();
        let (s, open, t) = (self.scale_of(monitor), self.open.get(), &view.theme);
        let back = if t.dark { Color::rgb(28, 30, 34) } else { Color::rgb(238, 240, 243) };
        c.fill_round(self.free.get(), 10.0 * s, back.alpha(0.82 * open));
        c.stroke_round(self.free.get(), 10.0 * s, s.round().max(1.0), t.colors.text.alpha(0.14 * open));
        for item in self.items.borrow().iter() {
            let chosen = self.is_chosen(item);
            if chosen && !self.has_sheet() {
                let edge = (LINE * s).round();
                c.fill_round(inset(item.shown, -edge, -edge), bend(item, &item.shown) + edge, t.colors.accent.alpha(1.0).faded(open));
            }
            let titles = self.titles.borrow();
            let title = titles.iter().find(|(id, _)| *id == item.owner).map_or("", |(_, t)| t.as_str());
            let line = RectF { left: item.shown.left, right: item.shown.right, top: item.shown.bottom + 6.0 * s, bottom: item.shown.bottom + CAPTION * s };
            self.write(c, &view.gfx, view.font(monitor, chosen), title, line, t.colors.text.faded(open));
        }
    }

    /// Attends what has come while what moved is already in its place. Returns false if something has moved again since then:
    /// whoever began it has ended it too, and there is nothing left to do.
    pub fn attend(&self) -> bool {
        let before = self.turns.get();
        pump() && self.turns.get() == before && self.is_shown()
    }

    /// Something moves, or goes another way. If the stage was already leaving, it is all there again.
    fn come_back(&self) {
        self.turns.set(self.turns.get().wrapping_add(1));
        if self.fading.take() {
            self.fade(1.0);
            // The one behind is black.
            let _ = unsafe { DwmFlush() };
            self.raise(true);
        }
    }

    fn fade(&self, much: f32) {
        if let Some(sheet) = self.view.borrow().as_ref().and_then(|v| v.sheet.as_ref()) {
            sheet.fade(much);
            sheet.commit();
        }
    }

    pub fn hide(&self) {
        self.leave_screen(false);
    }

    /// The same once everything is in its place. The user may already want something else, and does not have to wait.
    pub fn end(&self) {
        self.leave_screen(true);
    }

    fn leave_screen(&self, attends: bool) {
        // Whether to go on.
        let wait = || {
            let _ = unsafe { DwmFlush() };
            !attends || self.attend()
        };
        let mode = self.mode.get();
        self.drag.set(None);
        // One that the user is holding goes on moving, and its picture would be left behind.
        let at_once = !is_windows_11() || self.items.borrow().iter().any(|i| i.held);
        if mode.is_passing() && at_once {
            // Windows 10 fades each picture on its own, and the desktop would be seen through every window. So they give
            // way at once, when what is behind is exactly the same.
            self.keep_up();
            self.place_pictures();
            for _ in 0..2 {
                if !wait() {
                    return;
                }
            }
        }
        if !attends {
            self.mode.set(Mode::Hidden);
        }
        if mode.is_passing() && !at_once && self.has_sheet() {
            // The real windows are already behind, in the same place. What little is different, such as a shadow that
            // Windows draws in its own way, comes little by little.
            const STEPS: i32 = 6;
            self.fading.set(true);
            let _ = unsafe { ShowWindow(self.back, SW_HIDE) };
            // Until it has really gone: it is black, and the whole screen would be darker for a moment.
            if !wait() {
                return;
            }
            for step in 1..=STEPS {
                self.fade(1.0 - step as f32 / STEPS as f32);
                if !wait() {
                    return;
                }
            }
            self.fading.set(false);
        }
        self.dropped.set(None);
        self.row.set(false);
        self.draw_over(false);
        self.forget_guest();
        self.given.set(false);
        self.mode.set(Mode::Hidden);
        self.tell_dock(false);
        unsafe {
            let _ = ShowWindow(self.glass, SW_HIDE);
            let _ = ShowWindow(self.back, SW_HIDE);
        }
        let items = self.items.take();
        if mode == Mode::Shifting && self.has_sheet() {
            self.rest_for_later(items);
        }
        self.landed.replace(None);
        self.desktop.replace(Vec::new());
        self.open.set(0.0);
        if let Some(sheet) = self.view.borrow_mut().as_mut().and_then(|v| v.sheet.as_mut()) {
            sheet.clear();
            sheet.leave_desktop();
            sheet.fade(1.0);
            sheet.commit();
        }
    }

    // The mouse and the keyboard.

    fn hit(&self, x: f32, y: f32) -> Option<Spot> {
        if self.has_row(self.monitor_at(x, y)) {
            let monitor = self.monitor_at(x, y);
            let (tiles, plus) = self.tiles(monitor);
            let s = self.scale_of(monitor);
            for (i, tile) in tiles.iter().enumerate() {
                if tiles.len() > 1 && self.offers_to_remove() && contains(&remove_button(tile, s), x, y) {
                    return Some(Spot::RemoveSpace(i));
                }
                if contains(&RectF { bottom: tile.bottom + LABEL * s, ..*tile }, x, y) {
                    return Some(Spot::Space(i));
                }
            }
            if contains(&plus, x, y) && tiles.len() < MOST {
                return Some(Spot::AddSpace);
            }
        }
        let current = self.goal.get().round() as usize;
        let items = self.items.borrow();
        let found = items.iter().rev().find(|i| i.space == Some(current) && contains(&i.shown, x, y));
        found.map(|i| Spot::Window(i.owner))
    }

    fn on_move(&self, x: f32, y: f32) {
        self.pointer.set((x, y));
        if let Some(mut drag) = self.drag.get() {
            let s = self.scale();
            if !drag.moved && (x - drag.from.0).hypot(y - drag.from.1) > 6.0 * s {
                drag.moved = true;
                let main = self.items.borrow().iter().find(|i| i.owner == drag.window && i.part == window(i.owner)).map(|i| (i.shown, i.home));
                let Some((r, home)) = main else { return self.drag.set(None) };
                let part = |at: f32, from: f32, to: f32| ((at - from) / (to - from).max(1.0)).clamp(0.0, 1.0);
                drag.grip = (part(drag.from.0, r.left, r.right), part(drag.from.1, r.top, r.bottom));
                drag.full = (r.right - r.left) / (home.right - home.left).max(1.0);
                drag.size = Spring::at(drag.full);
                self.lift(drag.window);
            }
            self.drag.set(Some(drag));
            if drag.moved {
                self.hold_over(drag.window, x, y);
                self.clock.wake();
                self.run_and_tell();
            }
            return;
        }
        let hover = self.hit(x, y);
        if self.hover.replace(hover) != hover {
            self.selected.set(None);
            self.refresh();
        }
    }

    /// The user holds a window there. Those of the space under it make room for it, and over the button to add one, the new
    /// one comes.
    fn hold_over(&self, id: Id, x: f32, y: f32) {
        let mut over = self.hit_space(x, y);
        let guest = self.guest.get();
        // One that is going back can be stopped on its way.
        let wanted = over == Some(Spot::AddSpace) || guest != Guest::None && over == Some(Spot::Space(self.count.get() - 1));
        match (guest, wanted) {
            (Guest::None, true) => {
                over = Some(Spot::Space(self.count.get()));
                self.count.set(self.count.get() + 1);
                self.guest.set(Guest::Comes);
            }
            (Guest::Goes, true) => {
                over = Some(Spot::Space(self.count.get() - 1));
                self.guest.set(Guest::Comes);
            }
            (Guest::Comes, false) => self.guest.set(Guest::Goes),
            _ => {}
        }
        if self.hover.replace(over) != over {
            (self.listener)(Choice::Over(id, self.space_of(over)));
        }
    }

    /// The space that something is for. One past the last is a new one.
    fn space_of(&self, spot: Option<Spot>) -> Option<usize> {
        match spot? {
            Spot::Space(i) | Spot::RemoveSpace(i) => Some(i),
            Spot::AddSpace => Some(self.count.get()),
            Spot::Window(_) => None,
        }
    }

    /// Where some windows would be if the user let go of the one in their hand. Only the small ones go there.
    pub fn foresee(&self, places: &[(Id, RECT)]) {
        for item in self.items.borrow_mut().iter_mut() {
            if let Some((_, place)) = places.iter().find(|(id, _)| item.part == window(*id)) {
                // It may have gone out of the screen since it was looked at.
                item.small_goal = self.local(&pictured(item.part, place, &rect_of(item.part), item.size, true).0);
            }
        }
        self.clock.wake();
    }

    /// The new space is one more, because the window is in it.
    fn accept_guest(&self) {
        self.guest.set(Guest::None);
    }

    /// There is no new space any more.
    fn forget_guest(&self) {
        if self.guest.replace(Guest::None) != Guest::None {
            self.count.set(self.count.get() - 1);
        }
    }

    /// Whether a point is on the new space, or on the button that it has pushed aside. Where they will be when they stop: on
    /// its way it would slip from under the mouse.
    fn is_on_guest(&self, x: f32, y: f32) -> bool {
        let monitor = self.monitor_at(x, y);
        let (tiles, plus) = self.tiles_when(monitor, self.count.get() as f32);
        let (gap, label) = (BETWEEN_TILES * self.scale_of(monitor), LABEL * self.scale_of(monitor));
        let Some(tile) = tiles.last().filter(|_| self.guest.get() == Guest::Comes && self.has_row(monitor)) else { return false };
        contains(&RectF { left: tile.left - gap / 2.0, top: tile.top, right: plus.right, bottom: tile.bottom + label }, x, y)
    }

    /// Whether the spaces of the row can be closed. Not the one that only comes if a window is left in it.
    fn offers_to_remove(&self) -> bool {
        match self.mode.get() {
            Mode::Overview => true,
            Mode::Shelf => self.guest.get() == Guest::None,
            _ => false,
        }
    }

    /// The space of the row under the wheel of the mouse, which closes it when it is pressed. There is always one left.
    fn space_to_remove(&self, x: f32, y: f32) -> Option<usize> {
        let free = self.offers_to_remove() && self.drag.get().is_none() && self.dropped.get().is_none() && self.count.get() > 1;
        match self.hit(x, y).filter(|_| free) {
            Some(Spot::Space(i) | Spot::RemoveSpace(i)) => Some(i),
            _ => None,
        }
    }

    /// What there is in the row for a click. With a window in the hand, a space is only a place to leave it.
    fn hit_row(&self, x: f32, y: f32) -> Option<Spot> {
        let removes = || self.hit(x, y).filter(|s| matches!(s, Spot::RemoveSpace(_)));
        let free = self.mode.get() == Mode::Shelf && self.drag.get().is_none() && self.dropped.get().is_none();
        free.then(removes).flatten().or_else(|| self.hit_space(x, y))
    }

    fn hit_space(&self, x: f32, y: f32) -> Option<Spot> {
        if self.is_on_guest(x, y) {
            return Some(Spot::Space(self.count.get() - 1));
        }
        self.hit(x, y).and_then(|spot| match spot {
            Spot::RemoveSpace(i) => Some(Spot::Space(i)),
            Spot::Window(_) => None,
            other => Some(other),
        })
    }

    /// Its picture has to be above the others and the row of spaces.
    fn lift(&self, id: Id) {
        let view = self.view.borrow();
        for item in self.items.borrow_mut().iter_mut().filter(|i| i.owner == id) {
            match (&mut item.picture, view.as_ref().and_then(|v| v.sheet.as_ref())) {
                (Picture::Card(card), Some(sheet)) => sheet.lift(card),
                (picture, _) => {
                    if let Some(new) = Thumbnail::new(self.glass, item.part) {
                        *picture = Picture::Plain(new);
                    }
                }
            }
        }
    }

    fn on_press(&self, x: f32, y: f32) {
        self.pointer.set((x, y));
        if self.mode.get() == Mode::Overview
            && let Some(Spot::Window(id)) = self.hit(x, y)
        {
            self.drag.set(Some(Drag { window: id, from: (x, y), moved: false, grip: (0.5, 0.5), size: Spring::at(1.0), full: 1.0 }));
        }
    }

    fn on_release(&self, x: f32, y: f32) {
        if let Some(drag) = self.drag.take().filter(|d| d.moved) {
            match self.hit_space(x, y) {
                Some(Spot::Space(i)) => self.drop_in(drag.window, i),
                Some(Spot::AddSpace) => self.drop_in(drag.window, self.count.get()),
                _ => {}
            }
            self.clock.wake();
            return self.run_and_tell();
        }
        let choice = match (self.hit(x, y), self.mode.get()) {
            (Some(Spot::Window(id)), Mode::Beside) => Choice::Beside(id),
            (Some(Spot::Window(id)), _) => Choice::Window(id),
            (Some(Spot::Space(i)), _) => Choice::Space(i),
            (Some(Spot::RemoveSpace(i)), _) => Choice::RemoveSpace(i),
            (Some(Spot::AddSpace), _) => Choice::AddSpace,
            (None, _) => Choice::Leave,
        };
        (self.listener)(choice);
    }

    fn refresh(&self) {
        if !self.running.get() {
            self.place_pictures();
            self.paint();
        }
    }

    fn on_key(&self, key: VIRTUAL_KEY) {
        match key {
            VK_ESCAPE => (self.listener)(Choice::Leave),
            VK_RETURN | VK_SPACE => {
                let beside = self.mode.get() == Mode::Beside;
                match self.selected.get() {
                    Some(id) if beside => (self.listener)(Choice::Beside(id)),
                    Some(id) => (self.listener)(Choice::Window(id)),
                    None => (self.listener)(Choice::Leave),
                }
            }
            VK_DELETE => {
                if let Some(id) = self.selected.get() {
                    (self.listener)(Choice::Close(id));
                }
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_TAB => self.select(key),
            VIRTUAL_KEY(n @ 0x31..=0x39) if self.mode.get() == Mode::Overview => {
                let i = (n - 0x31) as usize;
                if i < self.count.get() {
                    (self.listener)(Choice::Space(i));
                }
            }
            _ => {}
        }
    }

    /// The nearest window in a direction.
    fn select(&self, key: VIRTUAL_KEY) {
        let current = self.goal.get().round() as usize;
        let list: Vec<(Id, (f32, f32))> = {
            let items = self.items.borrow();
            let mine = items.iter().filter(|i| i.space == Some(current) && i.part == window(i.owner));
            mine.map(|i| (i.owner, ((i.goal.left + i.goal.right) / 2.0, (i.goal.top + i.goal.bottom) / 2.0))).collect()
        };
        let mut order = list.clone();
        order.sort_by_key(|(_, (x, y))| (*y as i32 / 40, *x as i32));
        let now = self.selected.get().and_then(|id| list.iter().find(|(i, _)| *i == id)).copied();
        let next = match now {
            None => order.first().map(|(id, _)| *id),
            Some((id, _)) if key == VK_TAB => {
                let at = order.iter().position(|(i, _)| *i == id).unwrap_or(0);
                order.get((at + 1) % order.len()).map(|(id, _)| *id)
            }
            Some((id, (x, y))) => {
                let ahead = |(px, py): (f32, f32)| match key {
                    VK_LEFT => (x - px, (y - py).abs()),
                    VK_RIGHT => (px - x, (y - py).abs()),
                    VK_UP => (y - py, (x - px).abs()),
                    _ => (py - y, (x - px).abs()),
                };
                let far = |p: (f32, f32)| ahead(p).0 + 2.0 * ahead(p).1;
                let best = list.iter().filter(|(i, p)| *i != id && ahead(*p).0 > 1.0).min_by(|a, b| far(a.1).total_cmp(&far(b.1)));
                best.map(|(i, _)| *i).or(Some(id))
            }
        };
        self.selected.set(next);
        self.hover.set(None);
        self.refresh();
    }

    #[cfg(debug_assertions)]
    pub fn describe(&self) -> String {
        let items: Vec<String> = self.items.borrow().iter().map(|i| format!("{}@{:?}{:?}", i.owner, i.space, crate::windows_now::pack(&RECT { left: i.shown.left as i32, top: i.shown.top as i32, right: i.shown.right as i32, bottom: i.shown.bottom as i32 }))).collect();
        format!("mode={:?} at={:.2} open={:.2} items={items:?}", self.mode.get(), self.at.get().value, self.open.get())
    }
}

/// How fast everything goes to its place: it starts slowly, and arrives slowly.
const SOFT: f32 = 17.0;

/// Thickness of the line around the window that is chosen, in device-independent pixels.
const LINE: f32 = 2.5;

/// Where a window was on its way, for it to go on from there.
struct Moving {
    part: HWND,
    shown: RectF,
    sides: [Spring; 4],
    pose: [Spring; 2],
    used: Spring,
    icons: Spring,
    small: (RectF, [Spring; 4]),
}

/// Takes the sides of something a little nearer to where they go. Whether they are still on their way.
fn approach(now: &mut RectF, goal: &RectF, sides: &mut [Spring; 4], elapsed: f32) -> bool {
    let all = [(&mut now.left, goal.left), (&mut now.top, goal.top), (&mut now.right, goal.right), (&mut now.bottom, goal.bottom)];
    let mut moving = false;
    for ((now, goal), side) in all.into_iter().zip(sides) {
        *side = side.resume(*now);
        side.go(goal, elapsed, SOFT, 0.3);
        *now = side.value;
        moving |= *side != Spring::at(goal);
    }
    moving
}

impl Item {
    fn moving(&self) -> Moving {
        Moving { part: self.part, shown: self.shown, sides: self.sides, pose: self.pose, used: self.used, icons: self.icons, small: (self.small_now, self.small_sides) }
    }

    fn move_small(&mut self, elapsed: f32) -> bool {
        approach(&mut self.small_now, &self.small_goal, &mut self.small_sides, elapsed)
    }

    fn size_at_home(&self) -> (f32, f32) {
        (self.home.right - self.home.left, self.home.bottom - self.home.top)
    }

    fn soft(&self) -> Option<Cast> {
        self.shadow.map(|(scale, dark)| shadow::of_window(self.size_at_home(), scale, dark))
    }

    fn zoom(&self, r: &RectF) -> f32 {
        (r.right - r.left) / (self.home.right - self.home.left).max(1.0)
    }

    /// From 0, in its true size, to 1, when it is clearly a miniature. One that is only narrower is not.
    fn smallness(&self, r: &RectF) -> f32 {
        let down = (r.bottom - r.top) / (self.home.bottom - self.home.top).max(1.0);
        ((1.0 - self.zoom(r).max(down)) / 0.2).clamp(0.0, 1.0)
    }
}

/// Where the icons of a set go with its first window. In whole pixels at the side, as they are drawn there, and on the
/// way wherever the window is, or they would tremble beside it.
fn badge_at(r: &RectF, scale: f32, much: f32) -> (f32, f32) {
    let (x, y) = icons_at(r, scale);
    let (left, top) = (r.left - 5.0 * scale, r.bottom - icon_size(scale) * 0.6);
    (left + (x - left) * much, top + (y - top) * much)
}

/// The curve of the corners of a window that is seen at `r`: as large as they are seen, but never so small that they
/// would look like broken ones.
fn bend(item: &Item, r: &RectF) -> f32 {
    match item.shadow {
        Some((scale, _)) => corners::curve() * scale * item.zoom(r).max(0.25) * if item.flat { item.smallness(r) } else { 1.0 },
        None => 0.0,
    }
}

/// The picture of a space among all those of the sheet.
fn tile_number(monitor: usize, space: usize) -> usize {
    monitor * MOST + space
}

/// How large the picture of a space is in the row at the top.
///
/// They are smaller when there are so many that they would not fit.
fn tile_size(monitor: &Monitor, count: usize) -> (f32, f32) {
    let shape = width(&monitor.rect) as f32 / height(&monitor.rect) as f32;
    let room = width(&monitor.rect) as f32 - (40.0 + BETWEEN_TILES * count as f32) * monitor.scale;
    let h = (TILE * monitor.scale).min(room / (count as f32 * shape + 0.6)).round();
    ((h * shape).round(), h)
}

/// The row of spaces around `middle`, and the button at its end. `grown` is how many of the `count` have their place:
/// the last one begins as large as half of it, where the button was, and the others make room for it.
fn row(count: usize, grown: f32, middle: f32, top: f32, (w, h): (f32, f32), gap: f32, plus: f32) -> (Vec<RectF>, RectF) {
    let left = (middle - (grown * (w + gap) + plus) / 2.0).round();
    let place = |i: usize| {
        let there = (grown - i as f32).clamp(0.0, 1.0);
        let x = left + i as f32 * (w + gap);
        if there == 1.0 {
            return rect(x, top, w, h);
        }
        // From the middle of the button to the middle of its place.
        let (x, size) = (x + (plus + (w - plus) * there) / 2.0, 0.5 + 0.5 * there);
        rect(x - w * size / 2.0, top + h * (1.0 - size) / 2.0, w * size, h * size)
    };
    ((0..count).map(place).collect(), rect(left + grown * (w + gap), top, plus, h))
}

/// Where a part of a window goes when the window, which is at `home`, has its corner at a point and another size.
fn laid(part: &RectF, home: &RectF, (left, top): (f32, f32), size: f32) -> RectF {
    rect(left + (part.left - home.left) * size, top + (part.top - home.top) * size, (part.right - part.left) * size, (part.bottom - part.top) * size)
}

/// How much of a window its picture leaves out at the beginning and at the end, in one direction. It is as long as `all`,
/// with a border of `first` and `last` that is not always seen, and its picture as `picture`.
///
/// Most windows go without both. A maximized one that draws its own frame keeps the first one where it has something in
/// it: at the top, and at the left once it does not touch the edge of the screen.
fn left_out(all: i32, picture: i32, first: i32, last: i32) -> (i32, i32) {
    match all - picture {
        0 => (0, 0),
        less if less == last && first != 0 => (0, last),
        _ => (first, last),
    }
}

/// What the picture of a window that goes to `place` covers there. `now` is where it is, and `size` that of the picture.
///
/// A maximized window is larger than its place, with its border out of it. Windows cuts some of it while it is on
/// screen, and nothing when it is away, so the picture has to be cut here if `cuts`: that is the second result.
pub fn pictured(part: HWND, place: &RECT, now: &RECT, size: (i32, i32), cuts: bool) -> (RECT, Option<RECT>) {
    let frame = resting::frame_of(part).unwrap_or(*now);
    if resting::is_resting(part) && size == (width(now), height(now)) && frame != *now {
        // Windows 10 gives all of it then, with the borders that are not seen.
        let cut = RECT { left: frame.left - now.left, top: frame.top - now.top, right: frame.right - now.left, bottom: frame.bottom - now.top };
        let seen = RECT { left: place.left + cut.left, top: place.top + cut.top, right: place.left + cut.right, bottom: place.top + cut.bottom };
        return if cuts { (seen, Some(cut)) } else { (*place, None) };
    }
    let (left, right) = left_out(width(now), size.0, frame.left - now.left, now.right - frame.right);
    let (top, bottom) = left_out(height(now), size.1, frame.top - now.top, now.bottom - frame.bottom);
    let whole = RECT { left: place.left + left, top: place.top + top, right: place.right - right, bottom: place.bottom - bottom };
    if !cuts || !resting::is_zoomed(part) {
        return (whole, None);
    }
    let list = monitors();
    let most = list.iter().max_by_key(|m| shared(&m.rect, &whole).map_or(0, |s| width(&s) as i64 * height(&s) as i64));
    // Some fill the monitor, and not only its part for windows.
    let areas = most.map(|m| [crate::tiling::work_area(m), m.rect]).into_iter().flatten();
    let (seen, cut) = areas.map(|area| cut_to(&whole, size, &area)).find(|(_, cut)| cut.is_some()).unwrap_or((whole, None));
    // Windows counts it from the corner of the window, and not from that of what it shows.
    (seen, cut.map(|c| RECT { left: c.left + left, top: c.top + top, right: c.right + left, bottom: c.bottom + top }))
}

fn shared(a: &RECT, b: &RECT) -> Option<RECT> {
    overlap(a, b).then(|| RECT { left: a.left.max(b.left), top: a.top.max(b.top), right: a.right.min(b.right), bottom: a.bottom.min(b.bottom) })
}

/// The part of a picture at `whole` that is inside `area`: where it goes, and what it is in the pixels of the picture.
fn cut_to(whole: &RECT, size: (i32, i32), area: &RECT) -> (RECT, Option<RECT>) {
    const BORDER: i32 = 40;
    let Some(seen) = shared(whole, area).filter(|s| s != whole) else { return (*whole, None) };
    let near = [seen.left - whole.left, seen.top - whole.top, whole.right - seen.right, whole.bottom - seen.bottom];
    // More than a border is not one: the bar or the dock have just changed, and the window will follow.
    if near.iter().any(|n| *n > BORDER) || size != (width(whole), height(whole)) {
        return (*whole, None);
    }
    let cut = RECT { left: near[0], top: near[1], right: size.0 - near[2], bottom: size.1 - near[3] };
    (seen, Some(cut))
}

/// Windows with a frame have a shadow, unless they fill the screen.
pub fn has_frame(hwnd: HWND) -> bool {
    let style = WINDOW_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32);
    style.contains(WS_THICKFRAME) || style.contains(WS_CAPTION)
}

/// Beside the name of a space.
fn remove_button(tile: &RectF, s: f32) -> RectF {
    rect(tile.right - 24.0 * s, tile.bottom + 4.0 * s, 22.0 * s, 22.0 * s)
}

thread_local! {
    /// The stage is moving, or the user has a window in the hand, and that sets the pace of whatever moves with it.
    static MOVING: Cell<bool> = const { Cell::new(false) };
}

pub fn sets_the_pace() -> bool {
    MOVING.get()
}

pub fn set_the_pace(on: bool) -> bool {
    MOVING.replace(on)
}

/// Attends what is waiting. Returns false when the program has to end.
///
/// Windows that are moving ask to be painted again as soon as they have been, so after one of them the stage goes on:
/// otherwise it would be still until the other stopped.
pub fn pump() -> bool {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                PostQuitMessage(msg.wParam.0 as i32);
                return false;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
            if msg.message == WM_PAINT {
                break;
            }
        }
    }
    true
}

unsafe extern "system" fn back_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_DPICHANGED {
            return LRESULT(0);
        }
        if msg == WM_ERASEBKGND {
            let mut r = RECT::default();
            let _ = GetClientRect(hwnd, &mut r);
            FillRect(HDC(w.0 as *mut _), &r, HBRUSH(GetStockObject(BLACK_BRUSH).0));
            return LRESULT(1);
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}

unsafe extern "system" fn glass_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Stage;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        let stage = &*raw;
        let point = || {
            let p = point_from(l);
            (p.x as f32, p.y as f32)
        };
        let listens = matches!(stage.mode.get(), Mode::Overview | Mode::Beside);
        match msg {
            WM_PAINT => {
                has_painted(hwnd);
            }
            WM_ERASEBKGND => return LRESULT(1),
            // Windows brings to the top the window in use, and this one would hide the bar and the dock.
            WM_WINDOWPOSCHANGING if !stage.rising.get() => (*(l.0 as *mut WINDOWPOS)).flags |= SWP_NOZORDER,
            // The row of spaces alone does not take the keyboard from anybody.
            WM_MOUSEACTIVATE if matches!(stage.mode.get(), Mode::Shelf | Mode::Sliding) => return LRESULT(MA_NOACTIVATE as isize),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if stage.takes_clicks() => stage.press.set(stage.hit_row(point().0, point().1)),
            WM_LBUTTONUP if stage.takes_clicks() => {
                let spot = stage.hit_row(point().0, point().1);
                match stage.press.take().filter(|was| spot == Some(*was)) {
                    // Another one before the last has come.
                    Some(Spot::Space(i)) if stage.keeps_row() => (stage.listener)(Choice::Space(i)),
                    Some(spot) => stage.click.set(Some(spot)),
                    None => {}
                }
            }
            WM_MBUTTONUP if stage.takes_clicks() => {
                if let Some(i) = stage.space_to_remove(point().0, point().1) {
                    stage.click.set(Some(Spot::RemoveSpace(i)));
                }
            }
            WM_MOUSEMOVE if listens => stage.on_move(point().0, point().1),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if listens => {
                SetCapture(hwnd);
                stage.on_press(point().0, point().1);
            }
            WM_LBUTTONUP if listens => {
                let _ = ReleaseCapture();
                stage.on_release(point().0, point().1);
            }
            WM_MBUTTONUP if listens => {
                if let Some(Spot::Window(id)) = stage.hit(point().0, point().1) {
                    (stage.listener)(Choice::Close(id));
                } else if let Some(i) = stage.space_to_remove(point().0, point().1) {
                    (stage.listener)(Choice::RemoveSpace(i));
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN if listens => stage.on_key(VIRTUAL_KEY(w.0 as u16)),
            // Something else took the place in front.
            WM_ACTIVATE if w.0 & 0xFFFF == 0 && listens => (stage.listener)(Choice::Lost),
            // It covers monitors of different scales, and keeps its size on all of them.
            WM_DPICHANGED => {}
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As Windows 11 gives them at 150 %.
    #[test]
    fn a_picture_leaves_out_what_is_not_seen_of_its_window() {
        // Any window: its border at the sides and below. One with a frame of Windows, maximized: nothing.
        assert_eq!((left_out(1622, 1600, 11, 11), left_out(1011, 1000, 0, 11)), ((11, 11), (0, 11)));
        assert_eq!((left_out(3864, 3864, 12, 12), left_out(2136, 2136, 12, 12)), ((0, 0), (0, 0)));
        // One that draws its own, maximized, and then narrower at the left.
        assert_eq!((left_out(3862, 3840, 11, 11), left_out(2182, 2171, 11, 11)), ((11, 11), (0, 11)));
        assert_eq!(left_out(3538, 3527, 11, 11), (0, 11));
        // A picture that is still of another size.
        assert_eq!(left_out(3538, 3840, 11, 11), (11, 11));
    }

    #[test]
    fn a_maximized_window_is_cut_and_not_squeezed() {
        let screen = RECT { left: 0, top: 0, right: 3840, bottom: 2160 };
        // What covers the picture of a maximized one, and of one that has given room at its left.
        let (whole, narrow) = (RECT { left: 0, top: -11, right: 3840, bottom: 2160 }, RECT { left: 313, top: -11, right: 3840, bottom: 2160 });
        assert_eq!(cut_to(&whole, (3840, 2171), &screen), (screen, Some(RECT { left: 0, top: 11, right: 3840, bottom: 2171 })));
        assert_eq!(cut_to(&narrow, (3527, 2171), &screen), (RECT { left: 313, ..screen }, Some(RECT { left: 0, top: 11, right: 3527, bottom: 2171 })));
    }

    #[test]
    fn ten_desktops_fit_in_any_screen() {
        for (w, h, scale) in [(1920, 1080, 1.0), (1920, 1080, 1.5), (3840, 2160, 1.5), (1366, 768, 1.0), (3440, 1440, 1.0)] {
            let m = Monitor { rect: r(0, 0, w, h), scale, primary: true };
            for count in 1..=MOST {
                let (wide, tall) = tile_size(&m, count);
                let (all, plus) = row(count, count as f32, w as f32 / 2.0, 0.0, (wide, tall), BETWEEN_TILES * scale, tall * 0.6);
                assert!(all[0].left > 0.0 && plus.right < w as f32, "{w} {scale} {count}: {} {}", all[0].left, plus.right);
            }
            // With a few, they are as large as always.
            assert_eq!(tile_size(&m, 3).1, (TILE * scale).round());
        }
    }

    #[test]
    fn a_new_space_comes_under_the_mouse_that_was_on_the_button() {
        for count in 1..8 {
            let at = |count: usize| row(count, count as f32, 800.0, 40.0, (164.0, 92.0), 16.0, 55.0);
            let (button, (tiles, pushed)) = (at(count).1, at(count + 1));
            let new = tiles[count];
            // Wherever it was on it, and the button goes to its right.
            assert!(new.left <= button.left && new.right >= button.right && pushed.left > new.right, "{count}: {button:?} {new:?}");
        }
    }

    #[test]
    fn a_new_space_comes_from_the_button_and_the_others_make_room() {
        let at = |count, grown| row(count, grown, 1000.0, 50.0, (160.0, 90.0), 16.0, 54.0);
        let middle = |r: &RectF| (r.left + r.right) / 2.0;
        let (before, button) = at(2, 2.0);
        // It begins where the button was, and nothing else moves yet.
        let (first, _) = at(3, 2.0);
        assert_eq!((first[0].left, first[1].left), (before[0].left, before[1].left));
        assert!((middle(&first[2]) - middle(&button)).abs() < 1.0 && first[2].right - first[2].left == 80.0);
        // On the way everything goes to one side only, and it grows.
        let mut last = first;
        for i in 1..=20 {
            let (now, _) = at(3, 2.0 + i as f32 / 20.0);
            assert!(now[0].left <= last[0].left && now[1].left <= last[1].left);
            assert!(now[2].right - now[2].left > last[2].right - last[2].left);
            last = now;
        }
        // And it ends as if it had always been there.
        let (after, end) = at(3, 3.0);
        assert_eq!(last[2].left, after[2].left);
        assert_eq!((after[2].right - after[2].left, after[2].left - after[1].left, end.left - after[2].left), (160.0, 176.0, 176.0));
    }

    #[test]
    fn the_icons_of_a_set_leave_the_side_without_a_jump() {
        let r = RectF { left: 30.4, top: 200.3, right: 190.4, bottom: 302.7 };
        // There, exactly where the side draws them.
        assert_eq!(badge_at(&r, 1.5, 1.0), icons_at(&r, 1.5));
        // And on the way, less than a pixel from there.
        for i in 0..=10 {
            let (now, there) = (badge_at(&r, 1.5, i as f32 / 10.0), icons_at(&r, 1.5));
            assert!((now.0 - there.0).abs() <= 0.5 && (now.1 - there.1).abs() <= 0.5);
        }
    }

    #[test]
    fn dialogs_go_with_the_window_that_is_held() {
        let home = rect(100.0, 50.0, 800.0, 600.0);
        let held = laid(&rect(300.0, 250.0, 200.0, 100.0), &home, (1000.0, 10.0), 0.5);
        assert_eq!((held.left, held.top, held.right, held.bottom), (1100.0, 110.0, 1200.0, 160.0));
        let whole = laid(&home, &home, (0.0, 0.0), 0.25);
        assert_eq!((whole.right, whole.bottom), (200.0, 150.0));
    }

    fn r(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    /// With the measures of a real maximized window, which goes out of the screen by its border.
    #[test]
    fn a_maximized_picture_shows_only_what_is_seen() {
        let area = r(0, 48, 3840, 2160);
        // Windows 11, away: the whole window. Then on screen, already cut.
        assert_eq!(cut_to(&r(-11, 37, 3851, 2171), (3862, 2134), &area), (area, Some(r(11, 11, 3851, 2123))));
        assert_eq!(cut_to(&area, (3840, 2112), &area), (area, None));
        // Windows 10, away: without most of the border, but not at the top.
        let area = r(0, 0, 1920, 1040);
        assert_eq!(cut_to(&r(-1, -8, 1921, 1041), (1922, 1049), &area), (area, Some(r(1, 8, 1921, 1048))));
    }

    #[test]
    fn what_is_not_a_border_is_not_cut() {
        let whole = r(0, 0, 1920, 1080);
        // A dock that has just taken its place, a window of another monitor and a picture of another size.
        for (area, size) in [(r(0, 0, 1920, 900), (1920, 1080)), (r(1920, 0, 3840, 1080), (1920, 1080)), (r(0, 32, 1920, 1080), (1900, 1080))] {
            assert_eq!(cut_to(&whole, size, &area), (whole, None));
        }
    }

    #[test]
    fn nothing_else_begins_while_a_window_is_taken_to_a_desktop() {
        use SpacesOrder::*;
        assert!([Overview, Previous, Next, New].iter().all(|order| Mode::Shelf.makes_wait(*order, false) && Mode::Shelf.makes_wait(*order, true)));
        assert!(!Mode::Shelf.takes_turns() && !Mode::Shelf.is_passing() && !Mode::Shelf.lets_come(true));
    }

    #[test]
    fn going_to_another_window_does_not_wait_for_the_same_kind_of_movement() {
        use Mode::*;
        let of = |here| [Hidden, Shifting, Sliding, Leaving].map(|m| m.lets_come(here));
        assert_eq!(of(true), [true, true, false, false]);
        assert_eq!(of(false), [true, false, true, false]);
        // At the very end the rest waits for the screen to be free, and does not get lost.
        let waits = |order| [(Hidden, true), (Shifting, false), (Shifting, true), (Sliding, false), (Sliding, true)].map(|(m, ending)| m.makes_wait(order, ending));
        assert_eq!(waits(SpacesOrder::Overview), [false, true, true, true, true]);
        assert_eq!(waits(SpacesOrder::Next), [false, false, true, false, false]);
        assert_eq!(waits(SpacesOrder::TileLeft), [false, false, true, false, true]);
        assert_eq!(waits(SpacesOrder::Aside), [false; 5]);
        // Those stay until the user leaves them.
        assert!([Overview, Beside].iter().all(|m| !m.lets_come(true) && !m.lets_come(false) && !m.takes_turns()));
    }
}
