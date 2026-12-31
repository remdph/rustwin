//! The page of what starts with Windows, with a tab for each way of starting.

use crate::pages::{Action, Builder};
use crate::starters::{Entry, Kind};
use rustwin_core::gfx::{RectF, rect};
use rustwin_core::i18n::{fill, tr};
use rustwin_core::ui::{Align, height, id, inset};
use std::collections::{HashMap, HashSet};

pub struct StartersView {
    pub kind: Kind,
    pub known: HashMap<Kind, Vec<Entry>>,
    /// Those of Windows are not shown.
    pub others_only: bool,
    /// They are changing now.
    pub changing: HashSet<String>,
    pub trouble: String,
    /// The supervisor has permission, so that all of them are seen.
    pub allowed: bool,
}

impl Default for StartersView {
    fn default() -> Self {
        Self { kind: Kind::Programs, known: HashMap::new(), others_only: true, changing: HashSet::new(), trouble: String::new(), allowed: false }
    }
}

impl StartersView {
    /// Those of the tab, as they are asked for.
    pub fn shown(&self, filter: &str) -> Vec<&Entry> {
        let words: Vec<String> = filter.to_lowercase().split_whitespace().map(str::to_owned).collect();
        let fits = |e: &&Entry| {
            // Looking for something is looking everywhere.
            let there = !self.others_only || !words.is_empty() || !e.maker.contains("Microsoft");
            let text = format!("{} {} {}", e.name, e.detail, e.maker).to_lowercase();
            there && words.iter().all(|w| text.contains(w))
        };
        self.known.get(&self.kind).into_iter().flatten().filter(fits).collect()
    }
}

impl Builder<'_, '_> {
    pub fn starters(&mut self) {
        const ROW: f32 = 54.0;
        let s = self.s();
        let view = self.d.starters;
        let shown = view.shown(self.d.filter);
        let state = match view.known.get(&view.kind) {
            Some(all) => fill(tr("{} on of {}", "{} encendidos de {}"), &[&all.iter().filter(|e| e.on).count().to_string(), &all.len().to_string()]),
            None => tr("A moment…", "Un momento…").to_owned(),
        };
        self.heading(tr("Startup", "Inicio de Windows"), &state);
        if !view.allowed {
            self.permission(tr(
                "To see everything, and to change what is for all the users, it needs the permission of an administrator. Windows asks once.",
                "Para verlo todo, y cambiar lo que es de todos los usuarios, necesita permiso de administrador. Windows lo pide una sola vez.",
            ));
        }
        self.trouble(&view.trouble);
        let labels = Kind::ALL.map(|k| (k.title(), k == view.kind));
        if let Some(i) = self.tabs("kind", &labels) {
            self.actions.push(Action::Tab(Kind::ALL[i]));
        }
        self.y += 38.0 * s;
        let about = rect(self.x + 2.0 * s, self.y, self.w, 24.0 * s);
        self.ui.text(view.kind.about(), &self.ui.fonts.small, about, self.ui.t.colors.text_secondary, Align::Left);
        self.y += 32.0 * s;
        self.search(self.x, (self.w * 0.45).min(320.0 * s));
        let right = self.x + self.w;
        if let Some(state) = self.ui.switch(id("others only"), view.others_only, right, self.y + 15.0 * s) {
            self.actions.push(Action::OthersOnly(state));
        }
        let label = tr("Hide those of Microsoft", "Ocultar lo de Microsoft");
        self.ui.text(label, &self.ui.fonts.small, rect(self.x, self.y, self.w - 50.0 * s, 30.0 * s), self.ui.t.colors.text_secondary, Align::Right);
        self.y += 42.0 * s;

        let top = self.y;
        let whole = rect(self.x, top, self.w, (shown.len().max(1) as f32 * ROW + 8.0) * s);
        self.sheet(whole, false);
        for (i, entry) in shown.iter().enumerate() {
            let r = rect(self.x + 4.0 * s, top + 4.0 * s + i as f32 * ROW * s, self.w - 8.0 * s, ROW * s);
            if self.ui.visible(&r) {
                self.starter(r, entry);
            }
        }
        if shown.is_empty() {
            let text = if view.known.contains_key(&view.kind) { tr("There is nothing here.", "Aquí no hay nada.") } else { tr("A moment…", "Un momento…") };
            self.ui.text(text, &self.ui.fonts.text, whole, self.ui.t.colors.text_secondary, Align::Center);
        }
        self.y = whole.bottom;
    }

    fn starter(&mut self, r: RectF, entry: &Entry) {
        let s = self.s();
        let colors = self.ui.t.colors.clone();
        let view = self.d.starters;
        let touch = self.ui.touch(id(("starter", &entry.id)), r);
        if self.d.selected == Some(entry.id.as_str()) {
            self.ui.fill(inset(r, 0.0, s), 5.0, colors.selection);
        } else if touch.hover {
            self.ui.fill(inset(r, 0.0, s), 5.0, self.ui.t.window.item_hover);
        }
        if touch.clicked {
            self.actions.push(Action::Select(entry.id.clone()));
        }
        let icon = rect(r.left + 10.0 * s, r.top + 17.0 * s, 20.0 * s, 20.0 * s);
        let glyph = match entry.kind {
            Kind::Services | Kind::Drivers => Some('\u{E912}'),
            Kind::Tasks => Some('\u{E823}'),
            Kind::Store => Some('\u{E719}'),
            _ if entry.path.is_empty() => Some('\u{E756}'),
            _ => None,
        };
        match glyph {
            Some(glyph) => self.ui.glyph(glyph, icon, colors.text_secondary),
            None => self.icon(&entry.path, icon),
        }
        let middle = (r.top + r.bottom) / 2.0;
        let changing = view.changing.contains(&entry.id);
        let control = match () {
            _ if entry.locked => {
                self.ui.glyph('\u{E72E}', rect(r.right - 44.0 * s, r.top, 32.0 * s, height(&r)), colors.text_disabled);
                48.0 * s
            }
            // They start on their own, when they are asked for, or never.
            _ if entry.kind == Kind::Services => {
                let now = match entry.start.as_str() {
                    "auto" | "later" => 0,
                    "off" => 2,
                    _ => 1,
                };
                let labels = [(tr("Automatic", "Automático"), now == 0), (tr("Manual", "Manual"), now == 1), (tr("Off", "Apagado"), now == 2)];
                if let Some(i) = self.choice(&format!("start {}", entry.id), &labels, r.right - 8.0 * s, middle - 15.0 * s)
                    && !changing
                {
                    self.actions.push(Action::Start(entry.id.clone(), ["auto", "manual", "off"][i]));
                }
                self.choice_width(&labels) + 16.0 * s
            }
            _ => {
                if let Some(state) = self.ui.switch(id(("starts", &entry.id)), entry.on, r.right - 12.0 * s, middle)
                    && !changing
                {
                    self.actions.push(Action::Start(entry.id.clone(), if state { "on" } else { "off" }));
                }
                64.0 * s
            }
        };
        let text = RectF { left: icon.right + 12.0 * s, right: r.right - control - 8.0 * s, ..r };
        let title = RectF { top: r.top + 7.0 * s, bottom: r.top + 29.0 * s, ..text };
        self.ui.text(&entry.name, &self.ui.fonts.text, title, if entry.on { colors.text } else { colors.text_secondary }, Align::Left);
        if entry.running {
            // A dot after the name: it is working now.
            let left = title.left + self.ui.measure(&entry.name, &self.ui.fonts.text) + 9.0 * s;
            if left + 7.0 * s < title.right {
                self.ui.fill(rect(left, r.top + 15.0 * s, 7.0 * s, 7.0 * s), 3.5, colors.accent);
            }
        }
        let when = if changing { tr("A moment…", "Un momento…") } else { &entry.when };
        let detail = [when, &entry.maker, &entry.detail].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · ");
        self.ui.text(&detail, &self.ui.fonts.small, RectF { top: r.top + 27.0 * s, bottom: r.top + 47.0 * s, ..text }, colors.text_secondary, Align::Left);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn those_of_microsoft_only_come_out_when_they_are_looked_for() {
        let entry = |name: &str, maker: &str| Entry { id: name.into(), kind: Kind::Programs, name: name.into(), detail: String::new(), path: String::new(), maker: maker.into(), on: true, when: String::new(), start: String::new(), running: false, locked: false };
        let mut view = StartersView::default();
        view.known.insert(Kind::Programs, vec![entry("Steam", "Valve"), entry("OneDrive", "Microsoft Corporation")]);
        let names = |view: &StartersView, filter: &str| view.shown(filter).iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&view, ""), ["Steam"]);
        assert_eq!(names(&view, "drive"), ["OneDrive"]);
        view.others_only = false;
        assert_eq!(names(&view, "").len(), 2);
        view.kind = Kind::Store;
        assert!(names(&view, "").is_empty());
    }
}
