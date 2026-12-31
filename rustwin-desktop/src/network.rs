//! The network panel: wireless networks, cards with their addresses, and private networks.

use rustwin_core::adapters::{self, Adapter, Setup};
use crate::links::{Ask, Links, News, Seen, aside};
use crate::panel::{Content, Pass, Sign};
use rustwin_core::hotspot::{self, Hotspot};
use rustwin_core::wifi::{Lock, Network, Trouble};
use std::cell::{Cell, OnceCell, RefCell};
use std::net::Ipv4Addr;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;
use rustwin_core::i18n::tr;
use rustwin_core::process;
use rustwin_core::ui::{Align, id};

/// What the user is doing with something in the list.
#[derive(Clone, Debug, PartialEq)]
enum Open {
    Nothing,
    Network(String),
    Card(u32),
    /// Writing the addresses of a card.
    Setup(u32),
    /// Writing the name and the password of the hotspot.
    Hotspot,
}

pub struct Net {
    links: Links,
    /// `None` until Windows answers.
    seen: RefCell<Option<Seen>>,
    /// How many things were asked for. Until all are done, the switch says what the user wants.
    asked: Cell<u64>,
    on: Cell<bool>,
    /// The connection of this computer for others, if it has a wireless card.
    hotspot: OnceCell<Hotspot>,
    shared: RefCell<Option<hotspot::State>>,
    open: RefCell<Open>,
    /// Network being connected to, and what went wrong with the last one.
    trying: RefCell<Option<String>>,
    complaint: RefCell<String>,
    /// What cannot be of what was written for the hotspot.
    wrong: RefCell<String>,
    /// A private network connecting on another thread.
    dialing: RefCell<Option<(String, Receiver<Option<String>>)>>,
    /// Whether the cards without a connection are listed.
    idle: Cell<bool>,
}

const PASSWORD: &str = "password";

fn amount(bytes: u64) -> String {
    match bytes {
        0..1000 => format!("{bytes} B/s"),
        1000..1_000_000 => format!("{:.0} KB/s", bytes as f64 / 1e3),
        _ => format!("{:.1} MB/s", bytes as f64 / 1e6),
    }
}

fn rate(bits: u64) -> String {
    match bits {
        0 => String::new(),
        1..1_000_000_000 => format!("{:.0} Mb/s", bits as f64 / 1e6),
        _ => format!("{:.1} Gb/s", bits as f64 / 1e9),
    }
}

impl Net {
    pub fn new() -> Self {
        /// The panel opens as it is going to be, if Windows is not busy.
        const PATIENCE: Duration = Duration::from_millis(150);
        let net = Self {
            links: Links::open(),
            seen: RefCell::default(),
            asked: Cell::default(),
            hotspot: OnceCell::new(),
            shared: RefCell::default(),
            on: Cell::default(),
            open: RefCell::new(Open::Nothing),
            trying: RefCell::default(),
            complaint: RefCell::default(),
            wrong: RefCell::default(),
            dialing: RefCell::default(),
            idle: Cell::default(),
        };
        if let Some(news) = net.links.first(PATIENCE) {
            net.hear(news);
        }
        net
    }

    fn ask(&self, what: Ask) {
        self.asked.set(self.asked.get() + 1);
        self.links.ask(what);
    }

    fn turn(&self, on: bool) {
        self.on.set(on);
        self.ask(Ask::Turn(on));
    }

    fn hear(&self, news: News) {
        match news {
            News::Seen(seen) => {
                if seen.done >= self.asked.get() {
                    self.on.set(seen.on);
                }
                if seen.wireless {
                    self.hotspot.get_or_init(Hotspot::open);
                }
                self.seen.replace(Some(seen));
            }
            News::Ended(name, why) if self.trying.borrow().as_ref() == Some(&name) => {
                self.trying.take();
                let Some(why) = why else { return drop(self.open.replace(Open::Nothing)) };
                // What was saved with a wrong password would fail again on its own.
                let known = self.seen.borrow().as_ref().is_some_and(|s| s.networks.as_ref().is_ok_and(|n| n.iter().any(|n| n.name == name && n.known)));
                if !known {
                    self.ask(Ask::Forget(name.clone()));
                }
                self.complaint.replace(format!("{name}: {why}"));
            }
            News::Ended(..) => {}
            News::Complaint(why) => {
                self.trying.take();
                self.complaint.replace(why);
            }
        }
    }

    fn connect(&self, network: &Network, password: Option<&str>) {
        self.complaint.borrow_mut().clear();
        self.trying.replace(Some(network.name.clone()));
        self.ask(Ask::Connect(network.clone(), password.map(str::to_owned)));
    }

    fn wireless(&self, p: &mut Pass, seen: &Seen) {
        if !seen.wireless {
            return;
        }
        if let Some(on) = p.toggle(id("wifi"), "Wi-Fi", "", self.on.get()) {
            self.complaint.borrow_mut().clear();
            self.turn(on);
        }
        let complaint = self.complaint.borrow().clone();
        if !complaint.is_empty() {
            let r = p.row(26.0);
            p.ui.text(&complaint, &p.ui.fonts.small, r, p.ui.t.colors.danger, Align::Left);
        }
        self.share(p);
        if !self.on.get() {
            return;
        }
        let networks = match &seen.networks {
            Ok(networks) => networks,
            Err(Trouble::Missing) => return p.note(tr("Windows does not answer about it.", "Windows no contesta sobre ella.")),
            Err(Trouble::Location) => {
                p.note(tr("Windows hides the networks while location is off.", "Windows esconde las redes con la ubicación apagada."));
                p.note(tr("Turn it on in Settings > Privacy > Location.", "Enciéndela en Configuración > Privacidad > Ubicación."));
                return;
            }
        };
        if self.shared.borrow().is_some() {
            p.line();
        }
        if networks.is_empty() {
            p.note(tr("Looking for networks…", "Buscando redes…"));
        }
        for network in networks.iter().take(14) {
            let trying = self.trying.borrow().as_ref() == Some(&network.name);
            let detail = if trying { tr("Connecting…", "Conectando…").to_owned() } else { network.describe() };
            let (r, clicked) = p.option(id(("net", &network.name)), Sign::Glyph(network.glyph()), &network.name, &detail, network.connected);
            if network.lock != Lock::Open {
                let s = p.s();
                let at = rustwin_core::gfx::RectF { left: r.right - 34.0 * s, right: r.right - 10.0 * s, ..r };
                p.ui.text("\u{E72E}", &p.ui.fonts.small_glyphs, at, p.ui.t.colors.text_disabled, Align::Center);
            }
            let this = Open::Network(network.name.clone());
            let open = *self.open.borrow() == this;
            if clicked {
                self.open.replace(if open { Open::Nothing } else { this });
                self.complaint.borrow_mut().clear();
                p.set_text(id(PASSWORD), "");
                if !open && !network.known && matches!(network.lock, Lock::Password(_)) {
                    p.focus(id(PASSWORD));
                }
                continue;
            }
            if open {
                self.network(p, network);
            }
        }
    }

    /// The connection of this computer for others.
    fn share(&self, p: &mut Pass) {
        let (Some(hotspot), Some(now)) = (self.hotspot.get(), self.shared.borrow().clone()) else { return };
        let detail = match () {
            _ if now.busy => tr("A moment…", "Un momento…"),
            _ if !now.connected => tr("There is no connection to share.", "No hay ninguna conexión que compartir."),
            _ => tr("Shares your connection with other devices", "Comparte tu conexión con otros dispositivos"),
        };
        if let Some(on) = p.toggle(id("hotspot"), tr("Mobile hotspot", "Zona Wi-Fi"), detail, now.on)
            && now.connected
            && !now.busy
        {
            // It needs the card, whatever network it is in.
            if on && !self.on.get() {
                self.turn(true);
            }
            self.close_hotspot();
            hotspot.turn(on);
            return drop(self.shared.replace(hotspot.state()));
        }
        if !now.trouble.is_empty() {
            let r = p.row(26.0);
            p.ui.text(&now.trouble, &p.ui.fonts.small, r, p.ui.t.colors.danger, Align::Left);
        }
        if !now.on {
            return self.close_hotspot();
        }
        if *self.open.borrow() == Open::Hotspot {
            return self.rename_hotspot(p, hotspot);
        }
        fact(p, tr("Name", "Nombre"), &now.name);
        fact(p, tr("Password", "Contraseña"), &now.password);
        fact(p, tr("Devices", "Dispositivos"), &format!("{} / {}", now.devices.0, now.devices.1));
        if p.buttons(id("change hotspot"), &[(tr("Change…", "Cambiar…"), false)]).is_some() && !now.busy {
            p.set_text(id("hotspot name"), &now.name);
            p.set_text(id("hotspot password"), &now.password);
            p.focus(id("hotspot name"));
            self.wrong.borrow_mut().clear();
            self.open.replace(Open::Hotspot);
        }
    }

    fn close_hotspot(&self) {
        let mut open = self.open.borrow_mut();
        if *open == Open::Hotspot {
            *open = Open::Nothing;
        }
    }

    fn rename_hotspot(&self, p: &mut Pass, hotspot: &Hotspot) {
        let mut entered = p.field(id("hotspot name"), tr("Name", "Nombre"), false);
        entered |= p.field(id("hotspot password"), tr("Password", "Contraseña"), false);
        let wrong = self.wrong.borrow().clone();
        if !wrong.is_empty() {
            let r = p.row(26.0);
            p.ui.text(&wrong, &p.ui.fonts.small, r, p.ui.t.colors.danger, Align::Left);
        }
        match p.buttons(id("hotspot setup"), &[(tr("Apply", "Aplicar"), true), (tr("Cancel", "Cancelar"), false)]) {
            Some(1) => self.close_hotspot(),
            clicked if clicked.is_some() || entered => {
                let (name, password) = (p.text_of(id("hotspot name")), p.text_of(id("hotspot password")));
                match hotspot::check(&name, &password) {
                    Ok(()) => {
                        hotspot.rename(name.trim(), &password);
                        self.shared.replace(hotspot.state());
                        self.close_hotspot();
                    }
                    Err(e) => drop(self.wrong.replace(e.to_owned())),
                }
            }
            _ => {}
        }
    }

    /// What can be done with a network.
    fn network(&self, p: &mut Pass, network: &Network) {
        if network.connected {
            let labels = [(tr("Disconnect", "Desconectar"), false), (tr("Forget", "Olvidar"), false)];
            match p.buttons(id("connected"), &labels) {
                Some(0) => self.ask(Ask::Disconnect),
                Some(_) => self.ask(Ask::Forget(network.name.clone())),
                None => {}
            }
            return;
        }
        if network.known {
            let labels = [(tr("Connect", "Conectar"), true), (tr("Forget", "Olvidar"), false)];
            match p.buttons(id("known"), &labels) {
                Some(0) => self.connect(network, None),
                Some(_) => self.ask(Ask::Forget(network.name.clone())),
                None => {}
            }
            return;
        }
        match network.lock {
            Lock::Company => p.note(tr("It needs an account that Windows has to set up.", "Necesita una cuenta que debe preparar Windows.")),
            Lock::Open => {
                if p.buttons(id("open"), &[(tr("Connect", "Conectar"), true)]).is_some() {
                    self.connect(network, None);
                }
            }
            Lock::Password(_) => {
                let entered = p.field(id(PASSWORD), tr("Password", "Contraseña"), true);
                let clicked = p.buttons(id("new"), &[(tr("Connect", "Conectar"), true)]).is_some();
                if entered || clicked {
                    let password = p.text_of(id(PASSWORD));
                    // Shorter ones do not exist.
                    if password.len() >= 8 {
                        self.connect(network, Some(&password));
                    } else {
                        self.complaint.replace(tr("The password has at least 8 characters.", "La contraseña tiene al menos 8 caracteres.").into());
                    }
                }
            }
        }
    }

    fn card(&self, p: &mut Pass, card: &Adapter) {
        let glyph = if card.wireless { '\u{E701}' } else { '\u{E839}' };
        let state = match card.address {
            _ if !card.up => tr("Not connected", "Sin conexión").to_owned(),
            Some((address, _)) => [address.to_string(), rate(card.speed)].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · "),
            None => tr("Without an address", "Sin dirección").to_owned(),
        };
        let (_, clicked) = p.option(id(("card", card.index)), Sign::Glyph(glyph), &card.name, &state, false);
        let open = self.open.borrow().clone();
        let mine = matches!(open, Open::Card(i) | Open::Setup(i) if i == card.index);
        if clicked {
            self.open.replace(if mine { Open::Nothing } else { Open::Card(card.index) });
            return;
        }
        if !mine {
            return;
        }
        if open == Open::Setup(card.index) {
            return self.setup(p, card);
        }
        let given = if card.automatic { tr("Automatic", "Automática") } else { tr("Fixed", "Fija") };
        let facts = [
            (tr("Address", "Dirección"), card.address.map_or(String::new(), |(a, n)| format!("{a} / {n}"))),
            (tr("Assigned", "Asignación"), given.to_owned()),
            (tr("Gateway", "Puerta de enlace"), card.gateway.map_or(String::new(), |g| g.to_string())),
            ("DNS", card.dns.join(", ")),
            ("IPv6", card.address6.clone()),
            ("MAC", card.hardware.clone()),
            (tr("Card", "Tarjeta"), card.model.clone()),
        ];
        for (name, value) in facts.iter().filter(|(_, v)| !v.is_empty()) {
            fact(p, name, value);
        }
        let switch = if card.up { tr("Turn off", "Desactivar") } else { tr("Turn on", "Activar") };
        match p.buttons(id(("do", card.index)), &[(tr("Change…", "Cambiar…"), false), (tr("Renew", "Renovar"), false), (switch, false)]) {
            Some(0) => {
                let text = |a: Option<Ipv4Addr>| a.map_or(String::new(), |a| a.to_string());
                p.set_text(id("ip"), &if card.automatic { String::new() } else { text(card.address.map(|a| a.0)) });
                p.set_text(id("mask"), &text(card.address.map(|a| adapters::mask(a.1))));
                p.set_text(id("gateway"), &text(card.gateway));
                let dns: Vec<&str> = card.dns.iter().map(String::as_str).filter(|d| d.contains('.')).collect();
                p.set_text(id("dns"), &dns.join(", "));
                self.complaint.borrow_mut().clear();
                self.open.replace(Open::Setup(card.index));
            }
            Some(1) => {
                let card = card.clone();
                aside(move || adapters::renew(&card));
            }
            Some(_) => {
                let card = card.clone();
                aside(move || adapters::enable(&card, !card.up));
            }
            None => {}
        }
    }

    fn setup(&self, p: &mut Pass, card: &Adapter) {
        p.note(tr("Address. Empty to let the network give it.", "Dirección. Vacía para que la dé la red."));
        let mut entered = p.field(id("ip"), "192.168.1.20", false);
        if !p.text_of(id("ip")).trim().is_empty() {
            p.note(tr("Mask and gateway", "Máscara y puerta de enlace"));
            entered |= p.field(id("mask"), "255.255.255.0", false);
            entered |= p.field(id("gateway"), "192.168.1.1", false);
        }
        p.note(tr("DNS, separated by commas. Empty for that of the network.", "DNS, separados por comas. Vacío para el de la red."));
        entered |= p.field(id("dns"), "1.1.1.1, 8.8.8.8", false);
        let complaint = self.complaint.borrow().clone();
        if !complaint.is_empty() {
            let r = p.row(26.0);
            p.ui.text(&complaint, &p.ui.fonts.small, r, p.ui.t.colors.danger, Align::Left);
        }
        let labels = [(tr("Apply", "Aplicar"), true), (tr("Cancel", "Cancelar"), false)];
        match p.buttons(id("setup"), &labels) {
            Some(1) => drop(self.open.replace(Open::Card(card.index))),
            clicked if clicked.is_some() || entered => {
                let texts = ["ip", "mask", "gateway", "dns"].map(|k| p.text_of(id(k)));
                match read_setup(&texts) {
                    Ok(setup) => {
                        let index = card.index;
                        aside(move || adapters::apply(index, &setup));
                        self.open.replace(Open::Card(card.index));
                    }
                    Err(e) => drop(self.complaint.replace(e.to_owned())),
                }
            }
            _ => {}
        }
    }

    fn private(&self, p: &mut Pass, tunnels: &[(String, bool)]) {
        if tunnels.is_empty() {
            return;
        }
        p.heading("VPN");
        for (name, on) in tunnels {
            let busy = self.dialing.borrow().as_ref().is_some_and(|(n, _)| n == name);
            let detail = match (busy, on) {
                (true, _) => tr("A moment…", "Un momento…"),
                (_, true) => tr("Connected", "Conectada"),
                _ => "",
            };
            if let Some(on) = p.toggle(id(("vpn", name)), name, detail, *on)
                && self.dialing.borrow().is_none()
            {
                let (sender, receiver) = channel();
                let target = name.clone();
                std::thread::spawn(move || sender.send(adapters::dial(&target, on)));
                self.dialing.replace(Some((name.clone(), receiver)));
            }
        }
    }
}

/// Something that is known of a card, or of the hotspot.
fn fact(p: &mut Pass, name: &str, value: &str) {
    let r = p.row(24.0);
    p.ui.text(name, &p.ui.fonts.small, r, p.ui.t.colors.text_secondary, Align::Left);
    let at = rustwin_core::gfx::RectF { left: r.left + 120.0 * p.s(), ..r };
    p.ui.text(value, &p.ui.fonts.small, at, p.ui.t.colors.text, Align::Left);
}

/// Reads what was written for a card, or says what is wrong with it.
fn read_setup([address, mask, gateway, dns]: &[String; 4]) -> Result<Setup, &'static str> {
    let ip = |text: &str| text.trim().parse::<Ipv4Addr>().ok();
    let dns = dns.split([',', ';', ' ']).filter(|t| !t.is_empty()).map(ip).collect::<Option<Vec<_>>>();
    let dns = dns.ok_or(tr("A DNS address is not right.", "Una dirección DNS no es correcta."))?;
    if address.trim().is_empty() {
        return Ok(Setup { address: None, dns });
    }
    let address = ip(address).ok_or(tr("The address is not right.", "La dirección no es correcta."))?;
    let mask = ip(mask).filter(|m| adapters::prefix(*m).is_some()).ok_or(tr("The mask is not right.", "La máscara no es correcta."))?;
    let gateway = match gateway.trim() {
        "" => None,
        text => Some(ip(text).ok_or(tr("The gateway is not right.", "La puerta de enlace no es correcta."))?),
    };
    Ok(Setup { address: Some((address, mask, gateway)), dns })
}

impl Content for Net {
    fn draw(&self, p: &mut Pass) {
        let r = p.title(tr("Network", "Red"));
        // A copy: a click may change it.
        let seen = self.seen.borrow().clone();
        let Some(seen) = seen else { return p.note(tr("A moment…", "Un momento…")) };
        let (down, up) = seen.speed;
        let text = format!("↓ {}   ↑ {}", amount(down), amount(up));
        p.ui.text(&text, &p.ui.fonts.small, r, p.ui.t.colors.text_secondary, Align::Right);
        self.wireless(p, &seen);
        p.line();
        p.heading(tr("Cards", "Tarjetas"));
        let cards = &seen.cards;
        for card in cards.iter().filter(|c| c.up) {
            self.card(p, card);
        }
        // Most computers have a few that are never used.
        let idle = cards.iter().filter(|c| !c.up).count();
        if idle > 0 {
            let label = format!("{} ({idle})", tr("Not connected", "Sin conexión"));
            if p.opener(id("idle"), Sign::Glyph('\u{E839}'), &label, "", self.idle.get()) {
                self.idle.set(!self.idle.get());
            }
            if self.idle.get() {
                for card in cards.iter().filter(|c| !c.up) {
                    self.card(p, card);
                }
            }
        }
        self.private(p, &seen.tunnels);
        p.space(6.0);
        if p.buttons(id("all"), &[(tr("All the connections of Windows", "Todas las conexiones de Windows"), false)]).is_some() {
            process::open_folder(process::NETWORK_CONNECTIONS);
        }
    }

    fn tick(&self, count: u32) -> bool {
        let mut changed = false;
        let news: Vec<News> = self.links.news().collect();
        for one in news {
            self.hear(one);
            changed = true;
        }
        if let Some(hotspot) = self.hotspot.get() {
            let now = hotspot.state();
            // What is being done says how it is when it ends.
            if count.is_multiple_of(40) && !now.as_ref().is_some_and(|n| n.busy) {
                hotspot.look();
            }
            if *self.shared.borrow() != now {
                self.shared.replace(now);
                changed = true;
            }
        }
        let answer = self.dialing.borrow().as_ref().and_then(|(_, r)| r.try_recv().ok());
        if let Some(complaint) = answer {
            self.dialing.take();
            self.complaint.replace(complaint.unwrap_or_default());
            self.ask(Ask::Tunnels);
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(texts: [&str; 4]) -> Result<Setup, &'static str> {
        read_setup(&texts.map(str::to_owned))
    }

    #[test]
    fn only_addresses_get_through() {
        let ip = |t: &str| t.parse::<Ipv4Addr>().unwrap();
        assert_eq!(setup(["", "x", "y", ""]), Ok(Setup { address: None, dns: vec![] }));
        assert_eq!(setup([" 10.0.0.2 ", "255.0.0.0", "", "1.1.1.1; 8.8.8.8"]).unwrap().dns, [ip("1.1.1.1"), ip("8.8.8.8")]);
        assert!(setup(["10.0.0.2 & calc", "255.0.0.0", "", ""]).is_err());
        assert!(setup(["10.0.0.2", "255.0.255.0", "", ""]).is_err());
        assert!(setup(["10.0.0.2", "255.0.0.0", "nada", ""]).is_err());
        assert!(setup(["", "", "", "1.1.1.1 | dir"]).is_err());
    }

    #[test]
    fn amounts_are_short() {
        assert_eq!((amount(12), amount(45_600), amount(3_210_000)), ("12 B/s".into(), "46 KB/s".into(), "3.2 MB/s".into()));
        assert_eq!((rate(0), rate(866_000_000), rate(2_500_000_000)), (String::new(), "866 Mb/s".into(), "2.5 Gb/s".into()));
    }
}
