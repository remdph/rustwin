//! The page of the modes: which one is in use, and what each one does with every application.

use crate::boost::Maker;
use crate::engine::Report;
use crate::pages::{Action, Builder};
use crate::processes::Row;
use crate::record::Part as Tried;
use crate::tuning::{self, Chosen, Mode, Nature, Options, PATIENT, Treatment, Tuning};
use crate::words::bytes;
use rustwin_core::gfx::{RectF, rect};
use rustwin_core::i18n::{fill, tr};
use rustwin_core::ui::{Align, height, id, width};
use std::collections::{BTreeMap, HashSet};

/// Something of a mode that is on or off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Plan,
    Card,
    Memory,
    Wait,
}

/// An application, for choosing what to do with it.
#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub key: String,
    pub title: String,
    pub path: String,
    pub nature: Nature,
    pub memory: u64,
    pub has_window: bool,
}

/// A service that a mode can stop.
#[derive(Clone, Debug, PartialEq)]
pub struct Waiting {
    pub name: String,
    pub title: String,
    pub running: bool,
}

#[derive(Default)]
pub struct TuningView {
    /// The supervisor has permission.
    pub allowed: bool,
    pub tuning: Tuning,
    pub report: Report,
    /// The mode whose details are seen.
    pub editing: Mode,
    /// Its services instead of its applications.
    pub of_services: bool,
    pub apps: Vec<App>,
    pub services: Vec<Waiting>,
    pub maker: Option<Maker>,
    /// The page has just been opened, and shows the mode in use as soon as it is known.
    pub fresh: bool,
    /// Something was asked for, and it is on its way.
    pub busy: bool,
    pub trouble: String,
    /// Where the last recording was left.
    pub recorded: Option<std::path::PathBuf>,
    /// It has ended, and it is being written.
    pub saving: bool,
}

/// The applications of the user that a mode can do something with, and those of which something was said.
pub fn apps(rows: &[Row], chosen: &Chosen, windows: &HashSet<u32>, filter: &str) -> Vec<App> {
    let mut all: BTreeMap<String, App> = BTreeMap::new();
    for row in rows.iter().filter(|r| r.about.mine) {
        let key = tuning::key(&row.name);
        let nature = tuning::nature(&key, &row.about.path);
        if nature == Nature::Needed {
            continue;
        }
        let app = all.entry(key.clone()).or_insert_with(|| App { key, title: row.about.title.clone(), path: row.about.path.clone(), nature, memory: 0, has_window: false });
        app.memory += row.memory;
        app.has_window |= windows.contains(&row.pid);
    }
    for key in chosen.apps.keys() {
        all.entry(key.clone()).or_insert_with(|| App { key: key.clone(), title: key.trim_end_matches(".exe").to_owned(), path: String::new(), nature: Nature::Other, memory: 0, has_window: false });
    }
    let words: Vec<String> = filter.to_lowercase().split_whitespace().map(str::to_owned).collect();
    let mut all: Vec<App> = all.into_values().filter(|a| { let text = format!("{} {}", a.title.to_lowercase(), a.key); words.iter().all(|w| text.contains(w)) }).collect();
    all.sort_by_key(|a| (a.title.to_lowercase(), a.key.clone()));
    all
}

impl Builder<'_, '_> {
    /// A text of several lines.
    pub fn paragraph(&self, text: &str, r: RectF, color: rustwin_core::theme::Color) {
        if let Some(c) = self.ui.canvas.filter(|_| self.ui.visible(&r))
            && let Ok(layout) = self.ui.gfx.kept(text, self.note, width(&r), height(&r))
        {
            c.clipped(r, || c.text(&layout, r.left, r.top, color));
        }
    }

    /// What the supervisor needs, with the button that asks for it.
    pub fn permission(&mut self, text: &str) {
        let s = self.s();
        let r = self.card(64.0);
        let colors = &self.ui.t.colors;
        self.ui.glyph('\u{E7EF}', rect(r.left + 12.0 * s, r.top, 28.0 * s, height(&r)), colors.accent);
        let label = tr("Allow", "Permitir");
        let wide = self.ui.button_width(label).max(96.0 * s);
        let button = rect(r.right - wide - 14.0 * s, r.top + 16.0 * s, wide, 32.0 * s);
        self.paragraph(text, RectF { left: r.left + 50.0 * s, right: button.left - 14.0 * s, top: r.top + 12.0 * s, bottom: r.bottom - 8.0 * s }, colors.text);
        if self.ui.button(id("allow"), label, button, true) {
            self.actions.push(Action::Allow);
        }
    }

    pub fn trouble(&mut self, text: &str) {
        if !text.is_empty() {
            self.note('\u{E783}', text, self.style().hot);
        }
    }

    /// A row with a switch. Returns the new state when it changes.
    fn option(&mut self, name: &str, glyph: char, title: &str, detail: &str, state: bool) -> Option<bool> {
        let s = self.s();
        let r = self.card(52.0);
        let colors = &self.ui.t.colors;
        self.ui.glyph(glyph, rect(r.left + 12.0 * s, r.top, 28.0 * s, height(&r)), if state { colors.accent } else { colors.text_secondary });
        let text = RectF { left: r.left + 50.0 * s, right: r.right - 70.0 * s, ..r };
        self.ui.text(title, &self.ui.fonts.text, RectF { top: r.top + 6.0 * s, bottom: r.top + 28.0 * s, ..text }, colors.text, Align::Left);
        self.ui.text(detail, &self.ui.fonts.small, RectF { top: r.top + 26.0 * s, bottom: r.top + 46.0 * s, ..text }, colors.text_secondary, Align::Left);
        self.ui.switch(id(("option", name)), state, r.right - 16.0 * s, (r.top + r.bottom) / 2.0)
    }

    pub fn tuning(&mut self) {
        let s = self.s();
        let view = self.d.tuning;
        let report = &view.report;
        let state = match () {
            _ if !view.allowed => String::new(),
            _ if view.busy => tr("A moment…", "Un momento…").to_owned(),
            _ if !report.asleep.is_empty() => {
                let much = fill(tr("{} asleep · {} freed", "{} dormidos · {} liberados"), &[&report.asleep.len().to_string(), &bytes(report.freed)]);
                if report.game.is_empty() { much } else { format!("{} · {much}", report.game) }
            }
            _ if !report.game.is_empty() => report.game.clone(),
            _ if report.mode == Mode::Gaming && view.tuning.options(Mode::Gaming).wait => tr("Waiting for a game", "Esperando un juego").to_owned(),
            _ => report.mode.title().to_owned(),
        };
        self.heading(tr("Tuning", "Tuning"), &state);
        if !view.allowed {
            self.permission(tr(
                "The modes need the permission of an administrator. Windows asks once: from then on RustWin looks after them on its own.",
                "Los modos necesitan permiso de administrador. Windows lo pide una sola vez: a partir de ahí se encarga RustWin.",
            ));
        }
        self.trouble(&view.trouble);
        self.modes();
        self.y += 10.0 * s;

        let mode = view.editing;
        let options = view.tuning.options(mode);
        let line = rect(self.x + 2.0 * s, self.y, self.w, 32.0 * s);
        self.ui.text(&fill(tr("What {} does", "Qué hace {}"), &[mode.title()]), &self.ui.fonts.strong, line, self.ui.t.colors.text, Align::Left);
        if view.tuning.modes.get(&mode).is_some_and(|c| *c != Chosen::default()) {
            let label = tr("Defaults", "Como viene");
            let wide = self.ui.button_width(label);
            if self.ui.button(id("as it comes"), label, rect(self.x + self.w - wide, self.y, wide, 30.0 * s), false) {
                self.actions.push(Action::Restore(mode));
            }
        }
        self.y += 40.0 * s;
        self.parts(&options);
        self.recording(mode);
        self.y += 8.0 * s;
        self.who(&options);
    }

    fn modes(&mut self) {
        let s = self.s();
        let view = self.d.tuning;
        let gap = 12.0 * s;
        let columns = if self.w > 560.0 * s { 3 } else { 1 };
        let wide = (self.w - gap * (columns - 1) as f32) / columns as f32;
        let tall = if columns == 3 { 176.0 } else { 132.0 } * s;
        let top = self.y;
        for (i, mode) in Mode::ALL.into_iter().enumerate() {
            let r = rect(self.x + (i % columns) as f32 * (wide + gap), top + (i / columns) as f32 * (tall + gap), wide, tall);
            let touch = self.ui.touch(id(("mode", i)), r);
            self.sheet(r, touch.hover);
            let colors = self.ui.t.colors.clone();
            let active = view.allowed && view.report.mode == mode;
            if view.editing == mode {
                self.ui.stroke(r, 8.0, colors.accent);
            }
            self.ui.glyph(mode.glyph(), rect(r.left + 14.0 * s, r.top + 14.0 * s, 26.0 * s, 26.0 * s), if active { colors.accent } else { colors.text });
            self.ui.text(mode.title(), &self.ui.fonts.strong, rect(r.left + 48.0 * s, r.top + 14.0 * s, wide - 60.0 * s, 26.0 * s), colors.text, Align::Left);
            self.paragraph(mode.about(), RectF { left: r.left + 16.0 * s, right: r.right - 14.0 * s, top: r.top + 50.0 * s, bottom: r.bottom - 48.0 * s }, colors.text_secondary);
            let below = rect(r.left + 14.0 * s, r.bottom - 44.0 * s, wide - 28.0 * s, 32.0 * s);
            if active {
                self.ui.fill(below, self.ui.t.shape.radius, colors.accent.faded(0.16));
                self.ui.text(tr("In use", "En uso"), &self.ui.fonts.text, below, colors.accent, Align::Center);
            } else if self.ui.button(id(("use", i)), tr("Use it", "Usar"), below, view.editing == mode) {
                self.actions.push(Action::Use(mode));
            }
            if touch.clicked {
                self.actions.push(Action::Edit(mode));
            }
        }
        self.y = top + Mode::ALL.len().div_ceil(columns) as f32 * (tall + gap);
    }

    /// For when something goes wrong with a mode: a file with all that it does, for whoever can find out why.
    fn recording(&mut self, mode: Mode) {
        let s = self.s();
        let view = self.d.tuning;
        let going = view.report.recording.as_ref().filter(|r| !r.done);
        if !view.allowed || mode == Mode::Normal && going.is_none() && view.recorded.is_none() {
            return;
        }
        let (title, detail, label, action) = match (going, &view.recorded) {
            _ if view.saving => (tr("Saving the recording…", "Guardando la grabación…").to_owned(), String::new(), None, Action::ShowRecording),
            (Some(now), _) => {
                let left = format!("{}:{:02}", now.left / 60, now.left % 60);
                let what = match now.part {
                    Tried::Ready => tr("Go back to the game and keep moving the mouse", "Vuelve al juego y no dejes de mover el ratón"),
                    Tried::Nothing => tr("Without the mode, to compare", "Sin el modo, para comparar"),
                    Tried::Whole => tr("With the whole mode", "Con el modo completo"),
                    Tried::Awake => tr("Without putting anything to sleep", "Sin dormir nada"),
                    Tried::Even => tr("Without giving priority to anything", "Sin dar prioridad a nada"),
                    Tried::Plan => tr("Without its power plan", "Sin su plan de energía"),
                    Tried::Card => tr("Without touching the graphics card", "Sin tocar la gráfica"),
                    Tried::Services => tr("With the services running", "Con los servicios en marcha"),
                };
                (fill(tr("Recording · {} left", "Grabando · quedan {}"), &[&left]), what.to_owned(), Some(tr("Stop", "Parar")), Action::StopRecording)
            }
            (None, Some(path)) => (
                tr("The recording is on the desktop", "La grabación está en el escritorio").to_owned(),
                path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                Some(tr("Show it", "Mostrarla")),
                Action::ShowRecording,
            ),
            (None, None) => (
                tr("Does something go wrong with this mode?", "¿Algo va mal con este modo?").to_owned(),
                tr("It records what the mode does in a file that you can send.", "Graba lo que hace el modo en un archivo que puedes enviar.").to_owned(),
                Some(tr("Record", "Grabar")),
                Action::Record(mode),
            ),
        };
        let r = self.card(52.0);
        let colors = self.ui.t.colors.clone();
        self.ui.glyph('\u{EBE8}', rect(r.left + 12.0 * s, r.top, 28.0 * s, height(&r)), if going.is_some() { colors.accent } else { colors.text_secondary });
        let wide = label.map_or(0.0, |l| self.ui.button_width(l).max(88.0 * s));
        let button = rect(r.right - wide - 12.0 * s, r.top + 11.0 * s, wide, 30.0 * s);
        let text = RectF { left: r.left + 50.0 * s, right: button.left - 12.0 * s, ..r };
        self.ui.text(&title, &self.ui.fonts.text, RectF { top: r.top + 6.0 * s, bottom: r.top + 28.0 * s, ..text }, colors.text, Align::Left);
        self.ui.text(&detail, &self.ui.fonts.small, RectF { top: r.top + 26.0 * s, bottom: r.top + 46.0 * s, ..text }, colors.text_secondary, Align::Left);
        if let Some(label) = label
            && self.ui.button(id("recording"), label, button, false)
        {
            self.actions.push(action);
        }
    }

    fn parts(&mut self, options: &Options) {
        let view = self.d.tuning;
        let mut all = vec![(Part::Plan, '\u{E945}', tr("Power plan without savings", "Plan de energía sin ahorro"), tr("The processor does not slow down to save.", "El procesador no baja el ritmo para ahorrar."), options.plan)];
        match view.maker {
            Some(Maker::Nvidia) => all.push((Part::Card, '\u{E7F4}', tr("NVIDIA at maximum performance", "NVIDIA al máximo rendimiento"), tr("The same as in its control panel, while this mode is in use.", "Lo mismo que en su panel de control, mientras dure el modo."), options.card)),
            Some(Maker::Amd) => all.push((Part::Card, '\u{E7F4}', tr("AMD at maximum performance", "AMD al máximo rendimiento"), tr("The fastest preset of its driver, while this mode is in use.", "El ajuste más rápido de su controlador, mientras dure el modo."), options.card)),
            None => {}
        }
        if options.looks_after_processes() {
            all.push((Part::Memory, '\u{E964}', tr("Free the memory of what sleeps", "Liberar la memoria de lo que duerme"), tr("It comes back when each one wakes up.", "Vuelve cuando cada uno despierta."), options.memory));
            all.push((Part::Wait, '\u{E7FC}', tr("Only sleep while there is a game", "Dormir solo mientras haya un juego"), tr("When you close it, everything wakes up.", "Al cerrarlo, todo despierta."), options.wait));
        }
        for (part, glyph, title, detail, state) in all {
            if let Some(state) = self.option(&format!("{part:?}"), glyph, title, detail, state) {
                self.actions.push(Action::Part(options.mode, part, state));
            }
        }
    }

    /// The applications, or the services, each one with what is done with it.
    fn who(&mut self, options: &Options) {
        let s = self.s();
        let view = self.d.tuning;
        let labels = [(tr("Applications", "Aplicaciones"), !view.of_services), (tr("Services", "Servicios"), view.of_services)];
        if let Some(i) = self.tabs("who", &labels) {
            self.actions.push(Action::OfServices(i == 1));
        }
        self.search(self.x + self.w - 260.0 * s, 260.0 * s);
        self.y += 40.0 * s;
        let text = if view.of_services {
            tr("Those that are on stop with this mode, and start again when it ends.", "Los que estén encendidos se paran con este modo, y vuelven cuando acaba.")
        } else {
            tr("What Windows and the desktop need is not here: nothing touches it. Whatever you use wakes up at once.", "Lo que Windows y el escritorio necesitan no sale aquí: no se toca. Lo que uses despierta al momento.")
        };
        self.ui.text(text, &self.ui.fonts.small, rect(self.x + 2.0 * s, self.y, self.w, 24.0 * s), self.ui.t.colors.text_secondary, Align::Left);
        self.y += 30.0 * s;
        if view.of_services { self.patient(options) } else { self.applications(options) }
    }

    fn applications(&mut self, options: &Options) {
        const ROW: f32 = 44.0;
        let s = self.s();
        let view = self.d.tuning;
        let top = self.y;
        let whole = rect(self.x, top, self.w, (view.apps.len().max(1) as f32 * ROW + 8.0) * s);
        self.sheet(whole, false);
        let colors = self.ui.t.colors.clone();
        for (i, app) in view.apps.iter().enumerate() {
            let r = rect(self.x + 4.0 * s, top + 4.0 * s + i as f32 * ROW * s, self.w - 8.0 * s, ROW * s);
            if !self.ui.visible(&r) {
                continue;
            }
            let icon = rect(r.left + 10.0 * s, r.top + 12.0 * s, 20.0 * s, 20.0 * s);
            self.icon(&app.path, icon);
            let now = options.treatment(&app.key, app.nature, app.has_window);
            let labels = Treatment::ALL.map(|t| (t.title(), t == now));
            let used = self.choice_width(&labels);
            if let Some(i) = self.choice(&format!("treat {}", app.key), &labels, r.right - 8.0 * s, r.top + 7.0 * s) {
                self.actions.push(Action::Treat(options.mode, app.key.clone(), Treatment::ALL[i]));
            }
            let text = RectF { left: icon.right + 12.0 * s, right: r.right - used - 20.0 * s, ..r };
            self.ui.text(&app.title, &self.ui.fonts.text, RectF { top: r.top + 3.0 * s, bottom: r.top + 25.0 * s, ..text }, colors.text, Align::Left);
            let kind = match app.nature {
                Nature::Game => tr("Game", "Juego"),
                Nature::Voice => tr("Voice chat", "Chat de voz"),
                Nature::Helper => tr("It helps the games or the devices", "Ayuda a los juegos o a los dispositivos"),
                _ => "",
            };
            let asleep = view.report.mode == options.mode && view.report.asleep.contains(&app.key);
            let much = if app.memory > 0 { bytes(app.memory) } else { tr("It is not open", "No está abierta").to_owned() };
            let detail = [if asleep { tr("Asleep", "Dormida") } else { "" }, kind, &much].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · ");
            self.ui.text(&detail, &self.ui.fonts.small, RectF { top: r.top + 22.0 * s, bottom: r.top + 41.0 * s, ..text }, if asleep { colors.accent } else { colors.text_secondary }, Align::Left);
        }
        if view.apps.is_empty() {
            self.ui.text(tr("Nothing matches.", "Nada coincide."), &self.ui.fonts.text, whole, colors.text_secondary, Align::Center);
        }
        self.y = whole.bottom;
    }

    fn patient(&mut self, options: &Options) {
        const ROW: f32 = 44.0;
        let s = self.s();
        let view = self.d.tuning;
        let top = self.y;
        let whole = rect(self.x, top, self.w, (view.services.len().max(1) as f32 * ROW + 8.0) * s);
        self.sheet(whole, false);
        let colors = self.ui.t.colors.clone();
        for (i, service) in view.services.iter().enumerate() {
            let r = rect(self.x + 4.0 * s, top + 4.0 * s + i as f32 * ROW * s, self.w - 8.0 * s, ROW * s);
            if !self.ui.visible(&r) {
                continue;
            }
            self.ui.glyph('\u{E912}', rect(r.left + 6.0 * s, r.top, 28.0 * s, height(&r)), colors.text_secondary);
            let text = RectF { left: r.left + 42.0 * s, right: r.right - 70.0 * s, ..r };
            self.ui.text(&service.title, &self.ui.fonts.text, RectF { top: r.top + 3.0 * s, bottom: r.top + 25.0 * s, ..text }, colors.text, Align::Left);
            let stopped = view.report.mode == options.mode && view.report.services.contains(&service.name);
            let state = match () {
                _ if stopped => tr("Stopped by this mode", "Parado por este modo"),
                _ if service.running => tr("Running", "En marcha"),
                _ => tr("Stopped", "Parado"),
            };
            let detail = if PATIENT.contains(&service.name.as_str()) { format!("{state} · Windows") } else { state.to_owned() };
            self.ui.text(&detail, &self.ui.fonts.small, RectF { top: r.top + 22.0 * s, bottom: r.top + 41.0 * s, ..text }, if stopped { colors.accent } else { colors.text_secondary }, Align::Left);
            let state = options.services.contains(&service.name);
            if let Some(state) = self.ui.switch(id(("stop", &service.name)), state, r.right - 12.0 * s, (r.top + r.bottom) / 2.0) {
                self.actions.push(Action::Stop(options.mode, service.name.clone(), state));
            }
        }
        if view.services.is_empty() {
            self.ui.text(tr("A moment…", "Un momento…"), &self.ui.fonts.text, whole, colors.text_secondary, Align::Center);
        }
        self.y = whole.bottom;
    }

    /// Options side by side, from the left. Returns the one clicked.
    pub fn tabs(&self, name: &str, labels: &[(&str, bool)]) -> Option<usize> {
        self.choice(name, labels, self.x + self.choice_width(labels), self.y)
    }

    pub fn choice_width(&self, labels: &[(&str, bool)]) -> f32 {
        let s = self.s();
        labels.iter().map(|(l, _)| self.ui.measure(l, &self.ui.fonts.small) + 24.0 * s).sum::<f32>() + 4.0 * s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processes::About;

    #[test]
    fn applications_are_together_and_what_windows_needs_is_not_there() {
        let row = |pid: u32, name: &str, path: &str, memory: u64| Row { pid, name: name.into(), memory, about: About { path: path.into(), title: name.trim_end_matches(".exe").into(), mine: true, critical: false }, ..Default::default() };
        let rows = [row(1, "chrome.exe", r"C:\a\chrome.exe", 10), row(2, "Chrome.exe", r"C:\a\chrome.exe", 5), row(3, "dwm.exe", r"C:\Windows\System32\dwm.exe", 9), row(4, "Discord.exe", r"C:\d\Discord.exe", 7)];
        let mut chosen = Chosen::default();
        chosen.apps.insert("odd.exe".into(), Treatment::Runs);
        let all = apps(&rows, &chosen, &[2].into(), "");
        assert_eq!(all.iter().map(|a| (a.key.as_str(), a.memory, a.has_window)).collect::<Vec<_>>(), [("chrome.exe", 15, true), ("discord.exe", 7, false), ("odd.exe", 0, false)]);
        assert_eq!(apps(&rows, &chosen, &HashSet::new(), "disc").len(), 1);
    }
}
