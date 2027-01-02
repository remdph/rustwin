//! The window: navigation, scrolling, and carrying out what the pages ask for.

use crate::history::{History, Trail};
use crate::pages::{Action, Builder, Data, Page};
use crate::processes::{self, Ended, Line, Order, Wanted};
use crate::boost::Maker;
use crate::engine::Report;
use crate::sample::{self, Computer, Pace, Sample};
use crate::starters::{self, Entry, Kind};
use crate::starters_page::StartersView;
use crate::probe::Probe;
use crate::supervisor::{self, Request};
use crate::tuning::{Mode, PATIENT, Tuning};
use crate::tuning_page::{self, Part, TuningView, Waiting};
use crate::words::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Instant;
use rustwin_core::anim::{Clock, Glide};
use rustwin_core::backdrop::{Monitor, monitors};
use rustwin_core::config::{self, Config, MonitorOptions};
use rustwin_core::dialog::{self, Question};
use rustwin_core::field::{Field, Look};
use rustwin_core::flyout::Flyout;
use rustwin_core::gfx::{self, Bitmap, Canvas, Font, Gfx, RectF, Surface, rect};
use rustwin_core::i18n::{fill, plural, tr};
use rustwin_core::shell::images::ImageLoader;
use rustwin_core::theme::{self, Theme};
use rustwin_core::ui::{Align, Event, Fonts, Ui, height, id};
use rustwin_core::win::{create_window, cursor, hiword, key_down, point_from, register_class, run_message_loop};
use rustwin_core::{clipboard, frame, ipc, log, material, process};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ScreenToClient, ValidateRect};
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

/// Must not start with "RustWin.", which marks shell surfaces that are not applications.
pub const CLASS: PCWSTR = if cfg!(debug_assertions) { w!("RustWinMonitorDev") } else { w!("RustWinMonitor") };

/// Another start of the program asks this window to show a page.
pub const MSG_PAGE: u32 = WM_APP + 1;
const MSG_READY: u32 = WM_APP + 2;
const MSG_SAMPLE: u32 = WM_APP + 3;
const MSG_IMAGE: u32 = WM_APP + 4;
const MSG_NEWS: u32 = WM_APP + 5;
const MSG_WELCOME: u32 = WM_APP + 6;

const TIMER_REBUILD: usize = 1;
const TIMER_BLINK: usize = 2;

/// Device-independent pixels.
const TITLE: f32 = 44.0;
const SIDE: f32 = 236.0;
const ITEM: f32 = 60.0;

/// What a thread that was asked for something found out.
enum News {
    /// How the supervisor goes, and whether it was asked to change.
    Report(std::result::Result<Report, String>, bool),
    Starters(Kind, Vec<Entry>),
    /// One of those was changed, or not.
    Changed(String, Kind, std::result::Result<(), String>),
    /// The user has given permission, or not.
    Allowed(bool),
    /// The processes that nobody could end.
    Refused(Vec<u32>),
    /// A recording has begun, or not.
    Recording(std::result::Result<Report, String>),
    /// Where it has been left.
    Recorded(std::result::Result<std::path::PathBuf, String>),
}

struct View {
    gfx: Rc<Gfx>,
    surface: Surface,
    theme: Theme,
    fonts: Fonts,
    big: Font,
    note: Font,
    translucent: bool,
    scale: f32,
}

pub struct Window {
    hwnd: HWND,
    buttons: frame::Buttons,
    glide: Glide,
    shifting: Glide,
    view: RefCell<Option<View>>,
    computer: RefCell<Computer>,
    sample: RefCell<Sample>,
    history: RefCell<History>,
    options: RefCell<MonitorOptions>,
    pace: Pace,
    page: Cell<Page>,
    orders: RefCell<HashMap<Page, Order>>,
    open: RefCell<HashSet<String>>,
    lines: RefCell<Vec<Line>>,
    selected: RefCell<Option<String>>,
    filter: RefCell<Field>,
    /// Where it goes, once the page has said so.
    field: Cell<Option<RectF>>,
    typing: Cell<bool>,
    lit: Cell<bool>,
    cores: Cell<bool>,
    images: RefCell<HashMap<String, Bitmap>>,
    requested: RefCell<HashSet<String>>,
    loader: ImageLoader,
    scroll: Cell<f32>,
    scroll_goal: Cell<f32>,
    /// Height of the current page.
    length: Cell<f32>,
    pointer: Cell<(f32, f32)>,
    /// When the pointer last moved over the page.
    moved: Cell<Option<Instant>>,
    active: Cell<Option<u64>>,
    /// Samples the graphs have to slide yet.
    shift: Cell<f32>,
    clock: Clock,
    asking: Cell<bool>,
    tuning: RefCell<TuningView>,
    starters: RefCell<StartersView>,
    /// It was asked how it goes, and has not answered.
    waiting: Cell<bool>,
    /// What this half of a recording measures, while there is one.
    probe: RefCell<Option<Probe>>,
}

/// Hands something to the window from another thread.
fn post<T>(target: isize, message: u32, value: T) {
    let raw = Box::into_raw(Box::new(value));
    let sent = unsafe { PostMessageW(Some(HWND(target as *mut _)), message, WPARAM(0), LPARAM(raw as isize)) };
    if sent.is_err() {
        drop(unsafe { Box::from_raw(raw) });
    }
}

impl Window {
    pub fn open(page: Page) -> Result<Rc<Self>> {
        register_class(CLASS, CS_DBLCLKS, Some(wndproc));
        let area = RECT { left: 100, top: 100, right: 1000, bottom: 700 };
        let hwnd = create_window(CLASS, rustwin_core::i18n::tr("Monitor", "Monitor"), WS_EX_NOREDIRECTIONBITMAP, WS_OVERLAPPEDWINDOW, area, None)?;
        let options = Config::load().monitor;
        let window = Rc::new(Self {
            buttons: frame::Buttons::default(),
            glide: Glide::default(),
            shifting: Glide::default(),
            hwnd,
            view: RefCell::default(),
            computer: RefCell::default(),
            sample: RefCell::default(),
            history: RefCell::default(),
            options: RefCell::new(options),
            pace: Pace::default(),
            page: Cell::new(page),
            orders: RefCell::default(),
            open: RefCell::default(),
            lines: RefCell::default(),
            selected: RefCell::default(),
            filter: RefCell::default(),
            field: Cell::default(),
            typing: Cell::default(),
            lit: Cell::new(true),
            cores: Cell::default(),
            images: RefCell::default(),
            requested: RefCell::default(),
            loader: ImageLoader::new(hwnd, MSG_IMAGE, 2),
            scroll: Cell::default(),
            scroll_goal: Cell::default(),
            length: Cell::default(),
            pointer: Cell::new((-1.0, -1.0)),
            moved: Cell::default(),
            active: Cell::default(),
            shift: Cell::default(),
            clock: Clock::default(),
            asking: Cell::default(),
            tuning: RefCell::default(),
            starters: RefCell::default(),
            waiting: Cell::default(),
            probe: RefCell::default(),
        });
        window.look_at_permission();
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(window.clone()) as isize);
            frame::apply(hwnd);
        }
        window.set_pace();
        window.build()?;
        window.first_size();
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(hwnd);
            SetTimer(Some(hwnd), TIMER_BLINK, 530, None);
        }
        let target = hwnd.0 as isize;
        sample::start(window.pace.clone(), move |c| post(target, MSG_READY, c), move |s| post(target, MSG_SAMPLE, s));
        window.prepare(page);
        std::thread::spawn(supervisor::keep_up);
        let _ = unsafe { PostMessageW(Some(hwnd), MSG_WELCOME, WPARAM(0), LPARAM(0)) };
        Ok(window)
    }

    fn first_size(&self) {
        let monitor = self.monitor();
        let (m, s) = (monitor.rect, monitor.scale);
        let (w, h) = (((1120.0 * s) as i32).min((m.right - m.left) * 9 / 10), ((780.0 * s) as i32).min((m.bottom - m.top) * 8 / 10));
        let (x, y) = (m.left + (m.right - m.left - w) / 2, m.top + (m.bottom - m.top - h) / 2);
        let _ = unsafe { SetWindowPos(self.hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    fn monitor(&self) -> Monitor {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let all = monitors();
        let inside = |m: &&Monitor| x >= m.rect.left && x < m.rect.right && y >= m.rect.top && y < m.rect.bottom;
        all.iter().find(inside).or(all.first()).copied().unwrap_or(Monitor { rect: r, scale: 1.0, primary: true })
    }

    fn set_pace(&self) {
        self.pace.set(self.options.borrow().interval.parse().unwrap_or(1000));
    }

    fn build(&self) -> Result<()> {
        self.view.replace(None);
        self.images.borrow_mut().clear();
        self.requested.borrow_mut().clear();
        let gfx = Rc::new(Gfx::new()?);
        let (w, h) = self.client();
        let surface = Surface::new(&gfx, self.hwnd, w as u32, h as u32, true)?;
        self.dress(gfx, surface)
    }

    fn dress(&self, gfx: Rc<Gfx>, surface: Surface) -> Result<()> {
        let theme = Theme::load(theme::Surface::App);
        let scale = frame::scale(self.hwnd);
        let translucent = material::window(self.hwnd, &theme);
        let fonts = Fonts::new(&gfx, &theme, scale)?;
        let big = gfx.font(&theme.fonts.text, (theme.window.font_size + 14.0) * scale, gfx::SEMIBOLD)?;
        let note = gfx.note_font(&theme.fonts.text, (theme.window.font_size - 0.5) * scale, 18.0 * scale)?;
        self.view.replace(Some(View { gfx, surface, theme, fonts, big, note, translucent, scale }));
        self.invalidate();
        Ok(())
    }

    fn reload(&self) {
        self.options.replace(Config::load().monitor);
        self.set_pace();
        self.arrange();
        let changed = self.view.borrow().as_ref().is_some_and(|v| v.theme != Theme::load(theme::Surface::App));
        if changed
            && let Some(view) = self.view.take()
            && let Err(e) = self.dress(view.gfx, view.surface)
        {
            log!("theme: {e}");
            self.rebuild_in(200);
        }
        self.invalidate();
    }

    fn client(&self) -> (i32, i32) {
        let mut r = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut r) };
        (r.right, r.bottom)
    }

    fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn rebuild_in(&self, ms: u32) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_REBUILD, ms, None) };
    }

    fn content(&self) -> RectF {
        let (w, h) = self.client();
        let s = frame::scale(self.hwnd);
        RectF { left: SIDE * s, top: TITLE * s, right: w as f32, bottom: h as f32 }
    }

    fn order(&self) -> Order {
        let page = self.page.get();
        self.orders.borrow().get(&page).cloned().unwrap_or(page.order())
    }

    fn show(&self, page: Page) {
        if self.page.replace(page) != page {
            self.scroll.set(0.0);
            self.scroll_goal.set(0.0);
        }
        // On the summary there is no list to look for things in.
        self.typing.set(false);
        self.filter.borrow_mut().clear();
        self.lines.borrow_mut().clear();
        self.prepare(page);
        self.arrange();
        self.invalidate();
    }

    /// Asks for what a page needs.
    fn prepare(&self, page: Page) {
        match page {
            Page::Tuning => {
                let mut view = self.tuning.borrow_mut();
                view.tuning = Tuning::load();
                view.trouble.clear();
                view.editing = if view.allowed { view.report.mode } else { view.tuning.mode };
                view.fresh = true;
                drop(view);
                self.look_at_permission();
                self.ask_how_it_goes();
            }
            Page::Startup => {
                self.look_at_permission();
                self.look_at_starters(self.starters.borrow().kind);
            }
            _ => {}
        }
    }

    // What the supervisor does.

    fn look_at_permission(&self) {
        let allowed = supervisor::is_ready() || cfg!(debug_assertions);
        self.tuning.borrow_mut().allowed = allowed;
        self.starters.borrow_mut().allowed = allowed;
    }

    fn in_background(&self, run: impl FnOnce() -> News + Send + 'static) {
        let target = self.hwnd.0 as isize;
        std::thread::spawn(move || post(target, MSG_NEWS, run()));
    }

    fn ask_how_it_goes(&self) {
        if self.tuning.borrow().allowed && !self.waiting.replace(true) {
            self.in_background(|| News::Report(supervisor::ask(&Request::Report).map(|a| a.report.unwrap_or_default()), false));
        }
    }

    /// Changes to a mode, or follows what was just chosen for the one in use.
    fn use_mode(&self, mode: Mode) {
        if !self.tuning.borrow().allowed {
            return self.allow();
        }
        let mut view = self.tuning.borrow_mut();
        view.tuning.mode = mode;
        view.tuning.save();
        view.busy = true;
        view.trouble.clear();
        let tuning = view.tuning.clone();
        drop(view);
        self.in_background(move || News::Report(supervisor::ask(&Request::Mode { tuning }).map(|a| a.report.unwrap_or_default()), true));
    }

    /// Something of a mode was changed by the user.
    fn choose(&self, mode: Mode, change: impl FnOnce(&mut crate::tuning::Chosen)) {
        let in_use = {
            let mut view = self.tuning.borrow_mut();
            change(view.tuning.chosen(mode));
            view.tuning.save();
            let in_use = view.allowed && view.report.mode == mode;
            if view.allowed && !in_use {
                // For who changes to it from somewhere else, such as the game bar.
                let tuning = view.tuning.clone();
                std::thread::spawn(move || supervisor::ask(&Request::Keep { tuning }));
            }
            in_use
        };
        if in_use {
            self.use_mode(mode);
        }
        self.arrange();
    }

    /// Explains it first: for two minutes the mode comes and goes.
    fn record(&self, mode: Mode) {
        let text = tr(
            "Open the game first. Then press Start, go back to it and keep moving the mouse until this ends, in about two and a half minutes: RustWin takes the parts of the mode away one by one, to see which one it is. Do not close Monitor.\n\nThe file says which programs and services there are, what the mode does with each one and how long the mouse takes. It does not have the keys you press, titles of windows or names of files. It is not sent to anybody: you decide who gets it.",
            "Abre antes el juego. Después pulsa Empezar, vuelve a él y no dejes de mover el ratón hasta que termine, en unos dos minutos y medio: RustWin va quitando las partes del modo una a una para ver cuál es. No cierres el Monitor.\n\nEl archivo dice qué programas y servicios hay, qué hace el modo con cada uno y cuánto tarda el ratón. No lleva las teclas que pulsas, títulos de ventanas ni nombres de archivos. No se envía a nadie: tú decides a quién se lo das.",
        );
        if !self.ask_kindly('\u{EBE8}', tr("Record what goes wrong", "Grabar lo que va mal"), text, tr("Start", "Empezar")) {
            return;
        }
        let mut view = self.tuning.borrow_mut();
        view.busy = true;
        view.recorded = None;
        view.trouble.clear();
        let tuning = Tuning { mode, ..view.tuning.clone() };
        drop(view);
        self.in_background(move || News::Recording(supervisor::ask(&Request::Record { tuning: Some(tuning) }).map(|a| a.report.unwrap_or_default())));
    }

    /// The supervisor has ended its half, or is not there any more.
    fn end_recording(&self) {
        let Some(probe) = self.probe.take() else { return };
        self.set_pace();
        self.tuning.borrow_mut().saving = true;
        self.in_background(move || News::Recorded(probe.finish()));
    }

    fn look_at_starters(&self, kind: Kind) {
        let allowed = self.starters.borrow().allowed;
        self.in_background(move || {
            let through = if allowed { supervisor::ask(&Request::Starters { kind }).ok().and_then(|a| a.starters) } else { None };
            // Without permission Windows leaves some of them out.
            News::Starters(kind, through.unwrap_or_else(|| starters::all(kind)))
        });
    }

    fn start_with_windows(&self, id: String, to: &'static str) {
        let path = self.starters.borrow().known.values().flatten().find(|e| e.id == id && e.kind == Kind::Services).map(|e| e.path.clone());
        let others = path.filter(|_| to == "off").map(|p| starters::open_through(&p)).unwrap_or_default();
        if !others.is_empty() {
            let text = fill(
                tr(
                    "It has put other programs to sleep, and they only open through it: {}. Wake them up in it first, or they will not open.",
                    "Ha dormido otros programas, y solo se abren a través de él: {}. Despiértalos antes desde él, o no abrirán.",
                ),
                &[&others.join(", ")],
            );
            if !self.ask('\u{E7BA}', tr("Other programs need this service", "Otros programas necesitan este servicio"), &text, tr("Turn off anyway", "Desactivar igualmente")) {
                return self.invalidate();
            }
        }
        let kind = {
            let mut view = self.starters.borrow_mut();
            view.trouble.clear();
            view.changing.insert(id.clone());
            view.kind
        };
        self.in_background(move || {
            let done = if starters::is_for_everybody(&id) {
                if supervisor::is_ready() || cfg!(debug_assertions) || supervisor::ask_permission() {
                    supervisor::ask(&Request::Set { id: id.clone(), to: to.to_owned() }).map(|_| ())
                } else {
                    Err(tr("It needs your permission.", "Necesita tu permiso.").to_owned())
                }
            } else {
                starters::set(&id, to)
            };
            News::Changed(id, kind, done)
        });
    }

    fn allow(&self) {
        self.tuning.borrow_mut().busy = true;
        self.in_background(|| News::Allowed(supervisor::ask_permission()));
    }

    /// The first time, and only then: what it is for, before Windows asks.
    fn welcome(&self) {
        let told = log::data_dir().join("told-about-supervisor-2");
        if cfg!(debug_assertions) || self.tuning.borrow().allowed || told.exists() || !supervisor::can_ask() {
            return;
        }
        if let Err(e) = std::fs::write(&told, "") {
            return log!("permission: {e}");
        }
        let text = tr(
            "With it, it looks after the performance modes, controls everything that starts with Windows and closes any program. Windows asks only this time.",
            "Con él se encarga de los modos de rendimiento, controla todo lo que inicia con Windows y cierra cualquier programa. Windows lo pide solo esta vez.",
        );
        if self.ask_kindly('\u{E7EF}', tr("Monitor needs the permission of an administrator", "El Monitor necesita permiso de administrador"), text, tr("Continue", "Continuar")) {
            self.allow();
        }
    }

    fn heard(&self, news: News) {
        match news {
            News::Report(answer, asked) => {
                if !asked {
                    self.waiting.set(false);
                }
                let mut view = self.tuning.borrow_mut();
                // An older answer does not undo what was asked for after it.
                if asked {
                    view.busy = false;
                } else if view.busy {
                    return;
                }
                let mut goes_on = false;
                match answer {
                    Ok(report) => {
                        view.trouble.clear();
                        goes_on = report.recording.as_ref().is_some_and(|r| !r.done);
                        // While it records, the mode comes and goes.
                        if !goes_on && std::mem::take(&mut view.fresh) {
                            view.editing = report.mode;
                        }
                        view.report = report;
                    }
                    Err(e) => view.trouble = e,
                }
                drop(view);
                if !goes_on {
                    self.end_recording();
                }
            }
            News::Recording(begun) => {
                let mut view = self.tuning.borrow_mut();
                view.busy = false;
                match begun {
                    Ok(report) => {
                        view.report = report;
                        drop(view);
                        self.probe.replace(Some(Probe::start(&self.computer.borrow())));
                        // Each second counts, however often the user wants to look.
                        self.pace.set(1000);
                    }
                    Err(e) => view.trouble = e,
                }
            }
            News::Recorded(done) => {
                let mut view = self.tuning.borrow_mut();
                view.saving = false;
                match done {
                    Ok(path) => view.recorded = Some(path),
                    Err(e) => view.trouble = e,
                }
            }
            News::Starters(kind, all) => {
                let mut view = self.starters.borrow_mut();
                view.known.insert(kind, all);
                view.changing.clear();
                drop(view);
                self.know_services();
            }
            News::Changed(id, kind, done) => {
                let mut view = self.starters.borrow_mut();
                if let Err(e) = done {
                    view.changing.remove(&id);
                    view.trouble = e;
                }
                drop(view);
                self.look_at_permission();
                self.look_at_starters(kind);
            }
            News::Allowed(yes) => {
                self.tuning.borrow_mut().busy = false;
                self.look_at_permission();
                if yes {
                    self.starters.borrow_mut().known.clear();
                    self.prepare(self.page.get());
                    self.ask_how_it_goes();
                }
            }
            News::Refused(pids) => {
                if !pids.is_empty() {
                    log!("nobody could end {pids:?}");
                }
            }
        }
        self.arrange();
        self.invalidate();
    }

    /// The services that a mode may stop: those of Windows that can wait, and those of other programs.
    fn know_services(&self) {
        let starters = self.starters.borrow();
        let Some(all) = starters.known.get(&Kind::Services) else { return };
        let mut view = self.tuning.borrow_mut();
        let said = view.tuning.modes.get(&view.editing).map(|c| c.services.clone()).unwrap_or_default();
        let words = self.filter.borrow().text().to_lowercase();
        let mut found: Vec<Waiting> = all
            .iter()
            .filter_map(|e| Some((e.id.strip_prefix(r"service\")?, e)))
            .filter(|(name, e)| PATIENT.contains(name) || said.contains_key(*name) || !e.locked && e.running && !e.maker.contains("Microsoft"))
            .filter(|(_, e)| self.page.get() != Page::Tuning || e.name.to_lowercase().contains(&words))
            .map(|(name, e)| Waiting { name: name.to_owned(), title: e.name.clone(), running: e.running })
            .collect();
        found.sort_by_key(|s| s.title.to_lowercase());
        view.services = found;
    }

    // What is seen.

    fn received(&self, sample: Sample) {
        let memory: Vec<u64> = self.computer.borrow().cards.iter().map(|c| c.1).collect();
        self.history.borrow_mut().push(&sample, &memory);
        if let Some(probe) = self.probe.borrow().as_ref() {
            probe.sample(&sample);
        }
        self.sample.replace(sample);
        self.arrange();
        self.ask_how_it_goes();
        if unsafe { IsIconic(self.hwnd) }.as_bool() {
            return;
        }
        self.shift.set(1.0);
        self.clock.wake();
        self.invalidate();
    }

    /// Puts the processes in order. While the pointer is on them they stay where they are.
    fn arrange(&self) {
        if self.page.get() == Page::Tuning {
            self.know_services();
            let windows = rustwin_core::tasks::app_windows().iter().map(|h| rustwin_core::win::window_pid(*h)).collect();
            let mut view = self.tuning.borrow_mut();
            let chosen = view.tuning.modes.get(&view.editing).cloned().unwrap_or_default();
            view.apps = tuning_page::apps(&self.sample.borrow().rows, &chosen, &windows, self.filter.borrow().text());
        }
        if !self.page.get().has_processes() && self.page.get() != Page::Summary {
            return;
        }
        let options = self.options.borrow();
        let (filter, order, open) = (self.filter.borrow(), self.order(), self.open.borrow());
        let summary = self.page.get() == Page::Summary;
        let wanted = Wanted {
            // The summary says who uses the most, whoever it is.
            all: options.all || summary,
            group: options.group || summary,
            filter: filter.text(),
            order: &order,
            open: &open,
        };
        let mut lines = processes::lines(&self.sample.borrow().rows, &wanted);
        let (x, y) = self.pointer.get();
        let content = self.content();
        let pointing = x > content.left && y > content.top && self.moved.get().is_some_and(|t| t.elapsed().as_secs_f32() < 2.5);
        if pointing || self.asking.get() {
            let before: Vec<String> = self.lines.borrow().iter().map(|l| l.key.clone()).collect();
            processes::keep_places(&mut lines, &before);
        }
        self.lines.replace(lines);
    }

    /// Lays everything out once: painting when there is a canvas, reacting to the mouse otherwise.
    fn pass(&self, view: &View, canvas: Option<&Canvas>, event: Event) -> Vec<Action> {
        let (w, h) = self.client();
        let whole = rect(0.0, 0.0, w as f32, h as f32);
        let (s, content) = (view.scale, self.content());
        let mut ui = Ui { gfx: &view.gfx, t: &view.theme, fonts: &view.fonts, s, canvas, pointer: self.pointer.get(), event, active: &self.active, clip: whole };
        let mut actions = self.navigation(&ui);
        if let Some(c) = canvas {
            unsafe {
                c.dc.PushAxisAlignedClip(&content, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED);
            }
            // The content sits on its own sheet, with a rounded corner towards the navigation.
            let sheet = RectF { right: content.right + 20.0 * s, bottom: content.bottom + 20.0 * s, ..content };
            c.fill_round(sheet, 8.0 * s, view.theme.window.body);
            c.stroke_round(sheet, 8.0 * s, s.floor().max(1.0), view.theme.colors.stroke);
        }
        ui.clip = content;
        let margin = 28.0 * s;
        let room = (content.right - content.left - 2.0 * margin).min(1240.0 * s);
        let top = content.top + 14.0 * s - self.scroll.get().round();
        let (computer, sample, history) = (self.computer.borrow(), self.sample.borrow(), self.history.borrow());
        let (options, lines, images) = (self.options.borrow(), self.lines.borrow(), self.images.borrow());
        let (tuning, starters) = (self.tuning.borrow(), self.starters.borrow());
        let (order, selected, filter) = (self.order(), self.selected.borrow().clone(), self.filter.borrow().text().to_owned());
        let data = Data {
            computer: &computer,
            sample: &sample,
            history: &history,
            options: &options,
            lines: &lines,
            order: &order,
            selected: selected.as_deref(),
            filter: &filter,
            images: &images,
            shift: self.shift.get(),
            cores: self.cores.get(),
            tuning: &tuning,
            starters: &starters,
        };
        let mut builder = Builder { ui: &mut ui, d: data, big: &view.big, note: &view.note, actions: Vec::new(), wanted: Vec::new(), x: content.left + margin, w: room, y: top, field: None };
        builder.page(self.page.get());
        let (length, field, wanted) = (builder.y - top + 14.0 * s, builder.field, std::mem::take(&mut builder.wanted));
        actions.append(&mut builder.actions);
        self.length.set(length);
        self.field.set(field);
        if let (Some(c), Some(field)) = (canvas, field) {
            let look = Look {
                font: &view.fonts.text,
                text: view.theme.colors.text,
                hint: view.theme.colors.text_secondary,
                selection: view.theme.colors.selection,
                caret: view.theme.colors.accent,
            };
            let hint = if self.page.get().has_processes() { tr("Find a process", "Buscar un proceso") } else { tr("Find", "Buscar") };
            let _ = self.filter.borrow_mut().draw(c, &view.gfx, field, &look, hint, self.typing.get() && self.lit.get());
        }
        self.scrollbar(&ui, content);
        if let Some(c) = canvas {
            unsafe { c.dc.PopAxisAlignedClip() };
        }
        let size = (20.0 * s).round() as u32;
        for path in wanted.into_iter().rev() {
            if self.requested.borrow_mut().insert(path.clone()) {
                self.loader.request_name(&path, size, true);
            }
        }
        actions
    }

    fn navigation(&self, ui: &Ui) -> Vec<Action> {
        let s = ui.s;
        let colors = &ui.t.colors;
        let mut actions = Vec::new();
        ui.text("Monitor", &ui.fonts.small, rect(18.0 * s, 0.0, 300.0 * s, TITLE * s), colors.text_secondary, Align::Left);
        let (sample, history) = (self.sample.borrow(), self.history.borrow());
        let none = Trail::default();
        let used = sample.memory.used as f32 / sample.memory.total.max(1) as f32;
        let fahrenheit = self.options.borrow().degrees == "fahrenheit";
        let with = |text: String, celsius: Option<f32>| match celsius {
            Some(t) => format!("{text} · {}", degrees(t, fahrenheit)),
            None => text,
        };
        for (i, page) in Page::ALL.into_iter().enumerate() {
            let r = rect(10.0 * s, (TITLE + 4.0 + (ITEM + 4.0) * i as f32) * s, (SIDE - 20.0) * s, ITEM * s);
            let touch = ui.touch(id(("page", i)), r);
            let current = self.page.get() == page;
            if current || touch.hover {
                ui.fill(r, 6.0, ui.t.window.item_hover);
            }
            if current {
                ui.fill(rect(r.left, r.top + 18.0 * s, 3.0 * s, 24.0 * s), 1.5, colors.accent);
            }
            let color = page.color(&ui.t.monitor, colors.accent);
            ui.glyph(page.glyph(), rect(r.left + 10.0 * s, r.top, 30.0 * s, height(&r)), color);
            let card = sample.cards.iter().max_by(|a, b| a.busy.total_cmp(&b.busy));
            let disk = sample.disks.iter().max_by(|a, b| a.activity.busy.total_cmp(&b.activity.busy));
            let (value, trail) = match page {
                Page::Summary => (tr("Everything at a glance", "Todo de un vistazo").to_owned(), &none),
                Page::Cpu => (with(percent(sample.cpu), sample.cpu_temperature.map(|t| t.0)), &history.cpu),
                Page::Gpu => (with(percent(card.map_or(0.0, |c| c.busy)), card.and_then(|c| c.temperature)), history.cards.first().map_or(&none, |c| &c.busy)),
                Page::Memory => (format!("{} · {}", percent(used), bytes(sample.memory.used)), &history.memory),
                Page::Tuning => {
                    let view = self.tuning.borrow();
                    (if view.allowed { view.report.mode.title() } else { tr("Performance modes", "Modos de rendimiento") }.to_owned(), &none)
                }
                Page::Startup => (tr("What opens on its own", "Lo que se abre solo").to_owned(), &none),
                Page::Disk => (with(percent(disk.map_or(0.0, |d| d.activity.busy)), disk.and_then(|d| d.temperature)), history.disks.first().map_or(&none, |d| &d.busy)),
            };
            let text = RectF { left: r.left + 48.0 * s, ..r };
            ui.text(page.title(), &ui.fonts.text, RectF { top: r.top + 9.0 * s, bottom: r.top + 31.0 * s, ..text }, colors.text, Align::Left);
            ui.text(&value, &ui.fonts.small, RectF { top: r.top + 30.0 * s, bottom: r.top + 50.0 * s, ..text }, colors.text_secondary, Align::Left);
            if let (Some(c), true) = (ui.canvas, page.has_processes()) {
                let area = rect(r.right - 62.0 * s, r.top + 14.0 * s, 52.0 * s, 32.0 * s);
                let points = trail.points(area.left, area.top, area.right - area.left, height(&area), 1.0, self.shift.get());
                c.clipped(area, || c.curve(&points, area.bottom, 1.3 * s, color, color.faded(0.3)));
            }
            if touch.clicked {
                actions.push(Action::Go(page));
            }
        }
        actions
    }

    fn scrollbar(&self, ui: &Ui, content: RectF) {
        let s = ui.s;
        let (visible, total) = (height(&content), self.length.get());
        if total <= visible {
            return;
        }
        let track = RectF { left: content.right - 14.0 * s, ..content };
        let touch = ui.touch(id("scrollbar"), track);
        let length = (visible * visible / total).max(36.0 * s);
        if touch.moved {
            let at = ((ui.pointer.1 - content.top - length / 2.0) / (visible - length)).clamp(0.0, 1.0);
            self.scroll_goal.set(at * (total - visible));
            self.scroll.set(self.scroll_goal.get());
        }
        let y = content.top + self.scroll.get() / (total - visible) * (visible - length);
        let thick = if touch.hover || touch.held { 6.0 * s } else { 3.0 * s };
        ui.fill(rect(content.right - 4.0 * s - thick, y, thick, length), 3.0, ui.t.colors.text_disabled);
    }

    fn paint(&self) {
        let elapsed = self.clock.frame();
        self.clamp_scroll();
        self.scroll.set(self.glide.go(self.scroll.get(), self.scroll_goal.get(), elapsed, 30.0, 0.5));
        // Short, and over once less than a pixel is left: every frame paints the whole window, every second.
        self.shift.set(self.shifting.go(self.shift.get(), 0.0, elapsed, 22.0, 0.06));
        let moving = self.scroll.get() != self.scroll_goal.get() || self.shift.get() != 0.0;
        self.clock.keep(moving);
        let result = match &*self.view.borrow() {
            Some(view) => view.surface.draw(|c| {
                if let Some(color) = view.theme.window.backdrop(view.translucent) {
                    let (w, h) = self.client();
                    c.fill(rect(0.0, 0.0, w as f32, h as f32), color);
                }
                self.pass(view, Some(c), Event::None);
                self.buttons.draw(self.hwnd, c, &view.gfx, &view.theme, self.client().0 as f32, view.translucent)
            }),
            None => return,
        };
        if let Err(e) = result {
            log!("paint: {e}");
            self.rebuild_in(200);
        } else if rustwin_core::ui::restless() || moving {
            self.invalidate();
        }
    }

    fn clamp_scroll(&self) {
        let limit = (self.length.get() - height(&self.content())).max(0.0);
        self.scroll_goal.set(self.scroll_goal.get().clamp(0.0, limit));
        self.scroll.set(self.scroll.get().clamp(0.0, limit));
    }

    // Doing things.

    fn react(&self, event: Event) {
        let actions = match &*self.view.borrow() {
            Some(view) => self.pass(view, None, event),
            None => return,
        };
        if event == Event::Release {
            self.active.set(None);
        }
        // By now nothing is borrowed, so menus and dialogs may run their own message loops.
        actions.into_iter().for_each(|a| self.run(a));
        self.invalidate();
    }

    fn run(&self, action: Action) {
        match action {
            Action::Go(page) => self.show(page),
            Action::Sort(column) => {
                let before = self.order();
                let order = if before.column == column { Order { descending: !before.descending, column } } else { Order::by(column) };
                self.orders.borrow_mut().insert(self.page.get(), order);
                self.arrange_now();
            }
            Action::All(all) => config::set("monitor.all", all.into()),
            Action::Group(group) => config::set("monitor.group", group.into()),
            Action::Cores(cores) => self.cores.set(cores),
            Action::Open(key) => {
                {
                    let mut open = self.open.borrow_mut();
                    if !open.remove(&key) {
                        open.insert(key);
                    }
                }
                self.arrange_now();
            }
            Action::Select(key) => drop(self.selected.replace(Some(key))),
            Action::Close(key) => self.close(&key),
            Action::Search => self.typing.set(true),
            Action::ClearSearch => {
                self.filter.borrow_mut().clear();
                self.arrange_now();
            }
            Action::Allow => self.allow(),
            Action::Use(mode) => {
                self.tuning.borrow_mut().editing = mode;
                self.use_mode(mode);
                self.arrange();
            }
            Action::Edit(mode) => {
                let mut view = self.tuning.borrow_mut();
                (view.editing, view.fresh) = (mode, false);
                drop(view);
                self.arrange();
            }
            Action::Part(mode, part, on) => self.choose(mode, |c| match part {
                Part::Plan => c.plan = Some(on),
                Part::Card => c.card = Some(on),
                Part::Memory => c.memory = Some(on),
                Part::Wait => c.wait = Some(on),
            }),
            Action::Treat(mode, key, treatment) => self.choose(mode, |c| _ = c.apps.insert(key, treatment)),
            Action::Stop(mode, name, stops) => self.choose(mode, |c| _ = c.services.insert(name, stops)),
            Action::Restore(mode) => self.choose(mode, |c| *c = Default::default()),
            Action::Record(mode) => self.record(mode),
            Action::StopRecording => {
                self.in_background(|| News::Report(supervisor::ask(&Request::Record { tuning: None }).map(|a| a.report.unwrap_or_default()), false));
            }
            Action::ShowRecording => {
                if let Some(path) = &self.tuning.borrow().recorded {
                    process::reveal(&path.to_string_lossy());
                }
            }
            Action::OfServices(on) => {
                self.tuning.borrow_mut().of_services = on;
                self.filter.borrow_mut().clear();
                if on && !self.starters.borrow().known.contains_key(&Kind::Services) {
                    self.look_at_starters(Kind::Services);
                }
                self.arrange();
            }
            Action::Tab(kind) => {
                {
                    let mut view = self.starters.borrow_mut();
                    view.kind = kind;
                    view.trouble.clear();
                }
                self.scroll_goal.set(0.0);
                self.look_at_starters(kind);
            }
            Action::OthersOnly(on) => self.starters.borrow_mut().others_only = on,
            Action::Start(id, to) => self.start_with_windows(id, to),
            Action::Network => {
                if !ipc::send(ipc::DESKTOP_CLASS, ipc::Command::ShowNetwork) {
                    process::open_folder(process::NETWORK_CONNECTIONS);
                }
            }
        }
    }

    /// In order, although the pointer is on the list: the user has asked for it.
    fn arrange_now(&self) {
        self.moved.set(None);
        self.arrange();
        self.invalidate();
    }

    fn line(&self, key: &str) -> Option<Line> {
        self.lines.borrow().iter().find(|l| l.key == key).cloned()
    }

    fn ask(&self, glyph: char, title: &str, text: &str, accept: &str) -> bool {
        self.ask_about(&Question { glyph, title, text, accept, danger: true })
    }

    fn ask_kindly(&self, glyph: char, title: &str, text: &str, accept: &str) -> bool {
        self.ask_about(&Question { glyph, title, text, accept, danger: false })
    }

    fn ask_about(&self, question: &Question) -> bool {
        if self.asking.replace(true) {
            return false;
        }
        let shown = self.view.borrow().as_ref().map(|v| (v.gfx.clone(), v.theme.clone()));
        let yes = shown.is_some_and(|(gfx, theme)| dialog::ask(question, &gfx, &theme, &self.monitor()));
        self.asking.set(false);
        yes
    }

    /// Asks an application to close, or ends what has no window to ask.
    fn close(&self, key: &str) {
        let Some(line) = self.line(key) else { return };
        if line.critical {
            return;
        }
        if !processes::ask_to_close(&line.pids) {
            self.end(&line, line.pids.clone());
        }
    }

    fn end(&self, line: &Line, pids: Vec<u32>) {
        if line.critical {
            return;
        }
        if self.options.borrow().confirm {
            let title = fill(tr("Force {} to close?", "¿Forzar el cierre de {}?"), &[&line.title]);
            let text = if pids.len() > 1 {
                let many = fill(plural(pids.len() as u64, ("It is {} process.", "Es {} proceso."), ("It is {} processes.", "Son {} procesos.")), &[&pids.len().to_string()]);
                many + " " + tr("What is not saved will be lost.", "Se perderá lo que no esté guardado.")
            } else {
                tr("What is not saved will be lost.", "Se perderá lo que no esté guardado.").to_owned()
            };
            if !self.ask('\u{E7BA}', &title, &text, tr("Force it", "Forzar cierre")) {
                return;
            }
        }
        if let Ended::Refused(pids) = processes::end(&pids) {
            // It has the permission already.
            if supervisor::is_ready() {
                return self.in_background(move || News::Refused(supervisor::ask(&Request::End { pids }).map(|a| a.refused).unwrap_or_default()));
            }
            let title = fill(tr("{} has more rights than you", "{} tiene más permisos que tú"), &[&line.title]);
            let text = tr("Windows can close it as an administrator, once you allow it.", "Windows puede cerrarlo como administrador, si se lo permites.");
            if self.ask('\u{E7EF}', &title, text, tr("Continue", "Continuar")) {
                processes::end_as_administrator(&pids);
            }
        }
    }

    fn menu(&self, key: &str, at: POINT) {
        const CLOSE: u32 = 1;
        const FORCE: u32 = 2;
        const TREE: u32 = 3;
        const PLACE: u32 = 4;
        const COPY: u32 = 5;
        const FIND: u32 = 6;
        if self.page.get() == Page::Startup {
            return self.starter_menu(key, at);
        }
        let Some(line) = self.line(key) else { return };
        self.selected.replace(Some(key.to_owned()));
        self.invalidate();
        let windows = rustwin_core::tasks::app_windows().iter().any(|h| line.pids.contains(&rustwin_core::win::window_pid(*h)));
        let mut menu = Flyout::new();
        menu.item(CLOSE, '\u{E711}', tr("Close", "Cerrar"))
            .when(windows && !line.critical)
            .item(FORCE, '\u{E7BA}', tr("Force to close", "Forzar cierre"))
            .hint(&rustwin_core::shortcuts::now("monitor", "Del"))
            .when(!line.critical)
            .item(TREE, '\u{E8A9}', tr("Force it and all it started", "Forzar el cierre de todo lo que abrió"))
            .when(!line.critical && line.pids.len() == 1)
            .separator()
            .item(PLACE, '\u{E8B7}', tr("Open file location", "Abrir la ubicación del archivo"))
            .when(!line.path.is_empty())
            .item(COPY, '\u{E8C8}', tr("Copy its details", "Copiar sus datos"))
            .item(FIND, '\u{E774}', tr("Find out what it is", "Averiguar qué es"));
        let shown = self.view.borrow().as_ref().map(|v| (v.gfx.clone(), v.theme.clone()));
        self.asking.set(true);
        let chosen = shown.and_then(|(gfx, theme)| menu.show(at, &gfx, &theme, &self.monitor()));
        self.asking.set(false);
        match chosen {
            Some(CLOSE) => self.close(key),
            Some(FORCE) => self.end(&line, line.pids.clone()),
            Some(TREE) => {
                let tree = processes::tree(&self.sample.borrow().rows, line.pids[0]);
                self.end(&line, tree);
            }
            Some(PLACE) => {
                process::reveal(&line.path);
            }
            Some(COPY) => {
                let pids: Vec<String> = line.pids.iter().map(u32::to_string).collect();
                let text = format!("{}\t{}\tPID {}\tCPU {}\t{}\t{}", line.title, line.detail, pids.join(", "), fine_percent(line.cpu), bytes(line.memory), line.path);
                let _ = clipboard::set_text(self.hwnd, &text);
            }
            Some(FIND) => {
                let name = line.path.rsplit('\\').next().filter(|n| !n.is_empty()).unwrap_or(&line.detail);
                look_up(name);
            }
            _ => {}
        }
    }

    fn starter_menu(&self, id: &str, at: POINT) {
        const PLACE: u32 = 1;
        const COPY: u32 = 2;
        const FIND: u32 = 3;
        let entry = self.starters.borrow().known.values().flatten().find(|e| e.id == id).cloned();
        let Some(entry) = entry else { return };
        self.selected.replace(Some(id.to_owned()));
        self.invalidate();
        let mut menu = Flyout::new();
        menu.item(PLACE, '\u{E8B7}', tr("Open file location", "Abrir la ubicación del archivo"))
            .when(std::path::Path::new(&entry.path).exists())
            .item(COPY, '\u{E8C8}', tr("Copy its details", "Copiar sus datos"))
            .item(FIND, '\u{E774}', tr("Find out what it is", "Averiguar qué es"));
        let shown = self.view.borrow().as_ref().map(|v| (v.gfx.clone(), v.theme.clone()));
        self.asking.set(true);
        let chosen = shown.and_then(|(gfx, theme)| menu.show(at, &gfx, &theme, &self.monitor()));
        self.asking.set(false);
        match chosen {
            Some(PLACE) => _ = process::reveal(&entry.path),
            Some(COPY) => _ = clipboard::set_text(self.hwnd, &[entry.name, entry.when, entry.maker, entry.detail, entry.path].join("\t")),
            Some(FIND) => look_up(entry.path.rsplit('\\').next().filter(|n| !n.is_empty()).unwrap_or(&entry.name)),
            _ => {}
        }
    }

    // Input.

    /// The line under a point, asking the page itself.
    fn line_at(&self, p: (f32, f32)) -> Option<String> {
        self.pointer.set(p);
        let view = self.view.borrow();
        let view = view.as_ref()?;
        self.active.set(None);
        self.pass(view, None, Event::Press);
        let actions = self.pass(view, None, Event::Release);
        self.active.set(None);
        actions.into_iter().find_map(|a| match a {
            Action::Select(key) | Action::Open(key) | Action::Close(key) => Some(key),
            _ => None,
        })
    }

    fn on_key(&self, key: VIRTUAL_KEY) -> bool {
        let (ctrl, shift) = (key_down(VK_CONTROL.0), key_down(VK_SHIFT.0));
        self.lit.set(true);
        if ctrl && (VK_1.0..=VK_7.0).contains(&key.0) {
            self.show(Page::ALL[(key.0 - VK_1.0) as usize]);
            return true;
        }
        if ctrl && key == VK_TAB {
            let at = Page::ALL.iter().position(|p| *p == self.page.get()).unwrap_or(0);
            let count = Page::ALL.len();
            self.show(Page::ALL[(at + if shift { count - 1 } else { 1 }) % count]);
            return true;
        }
        if self.page.get() == Page::Summary {
            return false;
        }
        match key {
            VK_F if ctrl => {
                self.typing.set(true);
                self.filter.borrow_mut().select_all();
            }
            VK_ESCAPE => {
                self.filter.borrow_mut().clear();
                self.typing.set(false);
                self.selected.replace(None);
                self.arrange_now();
            }
            VK_UP | VK_DOWN => self.step(if key == VK_UP { -1 } else { 1 }),
            VK_LEFT | VK_RIGHT if !self.typing.get() => {
                let selected = self.selected.borrow().clone().and_then(|k| self.line(&k));
                if let Some(line) = selected.filter(|l| l.pids.len() > 1 && l.open != (key == VK_RIGHT)) {
                    self.run(Action::Open(line.key));
                }
            }
            VK_DELETE if !self.typing.get() => {
                let selected = self.selected.borrow().clone().and_then(|k| self.line(&k));
                if let Some(line) = selected {
                    self.end(&line, line.pids.clone());
                }
            }
            _ => {
                let change = self.filter.borrow_mut().key(key, self.hwnd);
                if change.is_none() {
                    return false;
                }
                self.arrange_now();
            }
        }
        self.invalidate();
        true
    }

    fn step(&self, by: isize) {
        let (count, at) = {
            let lines = self.lines.borrow();
            let selected = self.selected.borrow();
            (lines.len() as isize, lines.iter().position(|l| Some(&l.key) == selected.as_ref()))
        };
        if count == 0 {
            return;
        }
        // From here on the keys are for the list. Writing goes back to the search.
        self.typing.set(false);
        let next = at.map_or(0, |at| (at as isize + by).clamp(0, count - 1)) as usize;
        self.selected.replace(self.lines.borrow().get(next).map(|l| l.key.clone()));
        // Kept in sight. The list is what the page ends with.
        let s = frame::scale(self.hwnd);
        let (row, visible) = (36.0 * s, height(&self.content()));
        let from_end = (count as usize - next) as f32 * row + 44.0 * s;
        let y = self.length.get() - from_end;
        let goal = self.scroll_goal.get();
        if y < goal + 90.0 * s {
            self.scroll_goal.set(y - 90.0 * s);
        } else if y + row > goal + visible - 20.0 * s {
            self.scroll_goal.set(y + row - visible + 20.0 * s);
        }
        self.moved.set(Some(Instant::now()));
        self.clock.wake();
    }

    fn on_char(&self, unit: u16) {
        if self.page.get() == Page::Summary || key_down(VK_CONTROL.0) {
            return;
        }
        // Writing looks for something, wherever the focus is.
        if self.filter.borrow_mut().typed(unit) {
            self.typing.set(true);
            self.arrange_now();
        }
    }

    fn on_wheel(&self, delta: i16) {
        let mut lines = 3u32;
        let none = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
        let _ = unsafe { SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, Some((&raw mut lines).cast()), none) };
        let step = delta as f32 / WHEEL_DELTA as f32 * lines.clamp(1, 20) as f32 * 32.0 * frame::scale(self.hwnd);
        self.scroll_goal.set(self.scroll_goal.get() - step);
        self.clamp_scroll();
        self.clock.wake();
        self.invalidate();
    }

    fn is_caption(&self, p: POINT) -> bool {
        (p.y as f32) < TITLE * frame::scale(self.hwnd)
    }

    #[cfg(debug_assertions)]
    fn log_state(&self) {
        let (sample, lines) = (self.sample.borrow(), self.lines.borrow());
        let first: Vec<String> = lines.iter().take(6).map(|l| format!("{}{}({}) {:.1}", if l.inner { "-" } else { "" }, l.title, l.pids.len(), l.cpu * 100.0)).collect();
        log!(
            "STATE page={} cpu={:.3} rows={} lines={} order={:?} filter={:?} selected={:?} scroll={:.0}/{:.0} samples={} first={first:?}",
            self.page.get().name(), sample.cpu, sample.rows.len(), lines.len(), self.order(), self.filter.borrow().text(),
            self.selected.borrow(), self.scroll.get(), self.length.get(), self.history.borrow().cpu.last(),
        );
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let default = || DefWindowProcW(hwnd, msg, w, l);
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Window;
        if raw.is_null() {
            return default();
        }
        // Keeps the object alive even if a nested message loop destroys the window.
        Rc::increment_strong_count(raw);
        let window = Rc::from_raw(raw);
        if window.buttons.watch(hwnd, msg, w) {
            window.invalidate();
        }
        if let Some(result) = frame::handle(hwnd, msg, w, l, |p| window.is_caption(p)) {
            return result;
        }
        let point = || {
            let p = point_from(l);
            (p.x as f32, p.y as f32)
        };
        match msg {
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
                window.paint();
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                let (w, h) = window.client();
                if w == 0 || h == 0 {
                    return LRESULT(0); // Minimized.
                }
                let failed = match &*window.view.borrow() {
                    Some(view) => view.surface.resize(w as u32, h as u32).is_err(),
                    None => return LRESULT(0),
                };
                if failed { window.rebuild_in(200) } else { window.paint() }
            }
            WM_GETMINMAXINFO => {
                let s = frame::scale(hwnd);
                (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (780.0 * s) as i32, y: (540.0 * s) as i32 };
            }
            WM_DPICHANGED => {
                let r = &*(l.0 as *const RECT);
                let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                window.rebuild_in(10);
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                if w.0 as u32 != SPI_SETWORKAREA.0 {
                    window.rebuild_in(200);
                }
            }
            WM_MOUSEMOVE => {
                let p = point();
                if window.pointer.replace(p) != p {
                    window.moved.set(Some(Instant::now()));
                }
                let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut track);
                if window.active.get().is_some() { window.react(Event::Drag) } else { window.invalidate() }
            }
            WM_MOUSELEAVE => {
                window.pointer.set((-1.0, -1.0));
                window.moved.set(None);
                window.invalidate();
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                window.pointer.set(point());
                window.typing.set(false);
                SetCapture(hwnd);
                window.react(Event::Press);
            }
            WM_LBUTTONUP => {
                window.pointer.set(point());
                let _ = ReleaseCapture();
                window.react(Event::Release);
            }
            WM_RBUTTONUP => {
                if let Some(key) = window.line_at(point()) {
                    window.menu(&key, cursor());
                }
            }
            WM_MOUSEWHEEL => {
                let mut p = point_from(l);
                let _ = ScreenToClient(hwnd, &mut p);
                window.on_wheel(hiword(w));
            }
            WM_KEYDOWN => {
                window.on_key(VIRTUAL_KEY(w.0 as u16));
            }
            WM_CHAR => window.on_char(w.0 as u16),
            WM_TIMER if w.0 == TIMER_REBUILD => {
                let _ = KillTimer(Some(hwnd), TIMER_REBUILD);
                if let Err(e) = window.build() {
                    log!("rebuild: {e}");
                    window.rebuild_in(1000);
                }
            }
            WM_TIMER if w.0 == TIMER_BLINK && window.typing.get() => {
                window.lit.set(!window.lit.get());
                window.invalidate();
            }
            MSG_READY => {
                let computer = *Box::from_raw(l.0 as *mut Computer);
                window.tuning.borrow_mut().maker = computer.cards.iter().find_map(|(name, _)| Maker::of(name));
                window.computer.replace(computer);
                window.invalidate();
            }
            MSG_NEWS => window.heard(*Box::from_raw(l.0 as *mut News)),
            MSG_WELCOME => window.welcome(),
            MSG_SAMPLE => window.received(*Box::from_raw(l.0 as *mut Sample)),
            MSG_IMAGE => {
                let image = ImageLoader::receive(l);
                let bitmap = window.view.borrow().as_ref().and_then(|v| v.gfx.bitmap(&image.pixels).ok());
                if let Some(bitmap) = bitmap {
                    window.images.borrow_mut().insert(image.key, bitmap);
                    window.invalidate();
                }
            }
            MSG_PAGE => {
                if let Some(page) = Page::ALL.get(w.0) {
                    window.show(*page);
                }
            }
            m if m == ipc::config_message() => window.reload(),
            #[cfg(debug_assertions)]
            m if m == RegisterWindowMessageW(w!("RustWin.Monitor.State")) => window.log_state(),
            WM_NCDESTROY => {
                window.pace.stop();
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Rc::from_raw(raw));
                PostQuitMessage(0);
                return default();
            }
            _ => return default(),
        }
        LRESULT(0)
    }
}

/// What other people say about a program.
fn look_up(name: &str) {
    let query: String = format!("{name} windows").chars().map(|c| if c.is_alphanumeric() || c == '.' { c } else { '+' }).collect();
    process::open(None, &format!("https://www.google.com/search?q={query}"), "");
}

/// Opens the window, or brings forward the one there is.
pub fn run(page: Option<Page>) {
    if let Some(hwnd) = ipc::find(CLASS) {
        unsafe {
            if let Some(page) = page.and_then(|p| Page::ALL.iter().position(|q| *q == p)) {
                let _ = PostMessageW(Some(hwnd), MSG_PAGE, WPARAM(page), LPARAM(0));
            }
            let _ = ShowWindowAsync(hwnd, if IsIconic(hwnd).as_bool() { SW_RESTORE } else { SW_SHOW });
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    process::adopt_user_environment();
    if let Err(e) = unsafe { OleInitialize(None) } {
        return log!("OleInitialize: {e}");
    }
    let _window = match Window::open(page.unwrap_or(Page::Summary)) {
        Ok(window) => window,
        Err(e) => return log!("start: {e}"),
    };
    run_message_loop();
}
