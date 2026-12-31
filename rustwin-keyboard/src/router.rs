//! Decide de qué teclado viene cada pulsación: solo las del teclado Mac pasan
//! por el motor; las de cualquier otro teclado llegan a Windows sin tocar.
//!
//! El hook de bajo nivel no dice de qué teclado viene una tecla. Raw Input sí,
//! pero llega *después* del hook, y solo si el hook dejó pasar la tecla. Así que:
//!   * Los modificadores siempre pasan tal cual al pulsarse. Cuando llega su
//!     Raw Input ya sabemos de qué teclado son; si son del Mac, el motor los
//!     adopta (p. ej. suelta el Win que pasó y pulsa Ctrl en su lugar).
//!   * El resto de teclas se atribuyen al teclado de los modificadores que haya
//!     pulsados o, si no hay ninguno, al último teclado confirmado por Raw Input.
//!
//! Si el equipo va cargado, Windows no espera al hook y la tecla le llega sin que
//! este la haya visto. Su Raw Input llega igual, y sin nadie que lo espere: así se
//! sabe, y se pone al día lo que haga falta.

use crate::engine::{Engine, Out, Vk, phys_bit, vk};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dev {
    /// Uno al que atiende el motor.
    Mac,
    /// Cualquier otro: no se toca.
    Other,
}

/// Teclas junto a la barra espaciadora que se cambian entre sí. Los teclados de PC las tienen al revés que los
/// de Apple.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Swap {
    #[default]
    None,
    /// Alt y Win de la izquierda. El de la derecha sigue siendo AltGr.
    Left,
    /// Las de los dos lados.
    Both,
}

/// Lo que hay que saber de un teclado para entender sus teclas sin la capa.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Habits {
    pub swap: Swap,
    /// Con los atajos de macOS.
    pub mac: bool,
    /// La capa lo atiende.
    pub served: bool,
}

impl Habits {
    /// Como viaja en la respuesta a un mensaje.
    pub(crate) fn pack(self) -> isize {
        self.swap as isize | (self.mac as isize) << 2 | (self.served as isize) << 3
    }

    pub(crate) fn unpack(bits: usize) -> Self {
        let swap = [Swap::None, Swap::Left, Swap::Both, Swap::None][bits & 3];
        Self { swap, mac: bits & 4 != 0, served: bits & 8 != 0 }
    }
}

/// Lo que es una tecla en un teclado con las de los lados del espacio cambiadas, o no.
pub fn stands_for(swap: Swap, mac: bool, v: Vk) -> Vk {
    match (swap, v) {
        (Swap::Left | Swap::Both, vk::LMENU) => vk::LWIN,
        (Swap::Left | Swap::Both, vk::LWIN) => vk::LMENU,
        (Swap::Both, vk::RMENU) => vk::RWIN,
        // Los teclados de PC no siempre llevan Win a la derecha, pero sí la del menú.
        (Swap::Both, vk::RWIN) => vk::RMENU,
        (Swap::Both, vk::APPS) if mac => vk::RMENU,
        _ => v,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    /// Sin dueño: decide el motor (p. ej. teclas pulsadas estando en pausa).
    None,
    Engine,
    Other,
    /// Modificador que pasó tal cual; aún no sabemos de qué teclado es.
    Pending,
}

/// Estado del Ctrl falso que Windows añade al Option derecho / AltGr.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fake {
    None,
    Pending,
    Mac,
    Other,
}

/// Evento que dejamos pasar y cuyo Raw Input esperamos.
#[derive(Clone, Copy, Debug)]
struct Pend {
    vk: Vk,
    scan: u8,
    ext: bool,
    down: bool,
    time: u32,
    /// Modificador pendiente de decidir de quién es.
    decide: bool,
}

/// Si el Raw Input de una tecla no llega en este tiempo, otro programa se la
/// tragó después de nosotros: la damos por "de otro teclado" (ya pasó).
const PEND_MS: u32 = 1000;
const PEND_MAX: usize = 64;

pub struct Router {
    pub engine: Engine,
    /// Último teclado confirmado por Raw Input.
    pub cur: Dev,
    pub swap: Swap,
    owner: [Owner; 256],
    /// Lo que cada tecla en manos del motor es para él.
    alias: [Vk; 256],
    /// Por dónde llega cada tecla en manos del motor: su código de escaneo, y si es extendida.
    code: [u16; 256],
    /// Modificadores pulsados en otro teclado (bits de `phys_bit`).
    other_mods: u8,
    pending: VecDeque<Pend>,
    fake: Fake,
}

impl Router {
    pub fn new(engine: Engine) -> Self {
        Router {
            engine,
            cur: Dev::Mac,
            swap: Swap::None,
            owner: [Owner::None; 256],
            alias: std::array::from_fn(|i| i as Vk),
            code: [0; 256],
            other_mods: 0,
            pending: VecDeque::with_capacity(PEND_MAX),
            fake: Fake::None,
        }
    }

    pub fn set_paused(&mut self, v: bool, out: &mut Vec<Out>) {
        self.engine.set_paused(v, out);
        if !self.engine.active() {
            self.forget();
        }
    }

    pub fn set_excluded(&mut self, v: bool, out: &mut Vec<Out>) {
        self.engine.set_excluded(v, out);
        if !self.engine.active() {
            self.forget();
        }
    }

    pub fn reset(&mut self, out: &mut Vec<Out>) {
        self.engine.reset(out);
        self.forget();
    }

    fn forget(&mut self) {
        self.owner = [Owner::None; 256];
        self.other_mods = 0;
        // Su Raw Input aún puede llegar, y no es el de una tecla que el gancho no viera.
        self.pending.iter_mut().for_each(|p| p.decide = false);
        self.fake = Fake::None;
    }

    fn predict(&self) -> Dev {
        if self.engine.mods_held() {
            Dev::Mac
        } else if self.other_mods != 0 {
            Dev::Other
        } else {
            self.cur
        }
    }

    fn push(&mut self, v: Vk, scan: u32, ext: bool, down: bool, time: u32, decide: bool) {
        if self.pending.len() >= PEND_MAX
            && let Some(p) = self.pending.pop_front() {
                self.orphan(p);
            }
        self.pending.push_back(Pend { vk: v, scan: scan as u8, ext: ext && !only_in_hook(v), down, time, decide });
    }

    /// Nunca llegó el Raw Input de `p`.
    fn orphan(&mut self, p: Pend) {
        if p.decide && self.owner[p.vk as usize] == Owner::Pending {
            self.resolve(p, Dev::Other, &mut Vec::new());
        }
    }

    fn expire(&mut self, now: u32) {
        while let Some(&p) = self.pending.front() {
            if now.wrapping_sub(p.time) < PEND_MS {
                break;
            }
            self.pending.pop_front();
            self.orphan(p);
        }
    }

    /// Pone las reglas del teclado en el que se escribe. No mientras haya modificadores pulsados: se quedarían
    /// a medias.
    pub fn adapt(&mut self, options: crate::engine::Options, swap: Swap) {
        if !self.engine.mods_held() {
            self.engine.options = options;
            self.swap = swap;
        }
    }

    /// Lo que es una tecla para el motor.
    fn meaning(&self, v: Vk) -> Vk {
        stands_for(self.swap, self.engine.options.mac, v)
    }

    /// AltGr, cuando no tiene que hacer nada más: Windows lo lleva mejor solo, con su Ctrl falso.
    fn plain_altgr(&self, v: Vk) -> bool {
        v == vk::RMENU && self.swap != Swap::Both && !self.engine.options.mac && !self.engine.options.fn_layer
    }

    fn resolve(&mut self, p: Pend, dev: Dev, out: &mut Vec<Out>) {
        let i = p.vk as usize;
        let fake = p.vk == vk::RMENU && self.fake == Fake::Pending;
        if dev != Dev::Other && self.engine.active() && !self.plain_altgr(p.vk) {
            self.owner[i] = Owner::Engine;
            if fake {
                self.fake = Fake::Mac;
            }
            self.alias[i] = self.meaning(p.vk);
            self.code[i] = code(p.scan as u16, p.ext);
            self.engine.adopt_mod(p.vk, self.alias[i], p.time, fake, out);
        } else {
            self.owner[i] = Owner::Other;
            self.other_mods |= phys_bit(p.vk);
            if fake {
                self.fake = Fake::Other;
            }
        }
    }

    /// Evento físico del hook. Devuelve `true` si hay que tragárselo.
    pub fn on_key(&mut self, v: Vk, scan: u32, ext: bool, down: bool, time: u32, out: &mut Vec<Out>) -> bool {
        let v = v & 0xFF;
        if !self.engine.active() {
            // En pausa o en un juego: el motor lo deja pasar todo (y atiende
            // el atajo de pausa, venga del teclado que venga).
            return self.engine.handle(v, scan, ext, down, time, out);
        }
        self.expire(time);

        // Ctrl falso de AltGr: va con el Option derecho que llega justo detrás.
        // No tiene Raw Input propio: se decide cuando se decide ese Option.
        if v == vk::LCONTROL && scan & 0x200 != 0 {
            let mac = self.fake == Fake::Mac;
            if down {
                if self.fake == Fake::None {
                    self.fake = Fake::Pending;
                }
            } else {
                self.fake = Fake::None;
            }
            return mac;
        }

        let i = v as usize;
        let owner = self.owner[i];
        let swallow = if !down {
            self.owner[i] = Owner::None;
            self.other_mods &= !phys_bit(v);
            match owner {
                Owner::Engine | Owner::None => self.engine.handle(self.alias[i], scan, ext, false, time, out),
                Owner::Other | Owner::Pending => false,
            }
        } else {
            match owner {
                // Autorrepetición
                Owner::Engine => self.engine.handle(self.alias[i], scan, ext, true, time, out),
                Owner::Other | Owner::Pending => false,
                Owner::None if phys_bit(v) != 0 => {
                    self.owner[i] = Owner::Pending;
                    self.push(v, scan, ext, true, time, true);
                    return false;
                }
                Owner::None => match self.predict() {
                    Dev::Mac => {
                        self.owner[i] = Owner::Engine;
                        self.alias[i] = self.meaning(v);
                        self.code[i] = code(scan as u16 & 0xFF, ext && !only_in_hook(v));
                        self.engine.handle(self.alias[i], scan, ext, true, time, out)
                    }
                    Dev::Other => {
                        self.owner[i] = Owner::Other;
                        self.engine.foreign_activity();
                        false
                    }
                },
            }
        };
        if !swallow {
            // Pasa a Windows: su Raw Input nos dirá de qué teclado era.
            self.push(v, scan, ext, down, time, false);
        }
        swallow
    }

    /// Raw Input de un teclado físico (llega justo después del hook de la
    /// misma tecla, si el hook la dejó pasar). Devuelve `true` si el hook no la vio.
    pub fn on_raw(&mut self, dev: Dev, make: u16, e0: bool, brk: bool, time: u32, out: &mut Vec<Out>) -> bool {
        self.cur = dev;
        let found = self
            .pending
            .iter()
            .position(|p| p.scan as u16 == make && p.ext == e0 && p.down != brk);
        let Some(n) = found else { return self.engine.active() && self.unheard(dev, make, e0, brk, time, out) };
        // Los anteriores sin Raw Input se los tragó otro programa.
        for _ in 0..n {
            if let Some(p) = self.pending.pop_front() {
                self.orphan(p);
            }
        }
        if let Some(p) = self.pending.pop_front()
            && p.decide
            && self.owner[p.vk as usize] == Owner::Pending
        {
            self.resolve(p, dev, out);
        }
        false
    }

    /// Una tecla que llegó a Windows sin pasar por el hook.
    fn unheard(&mut self, dev: Dev, make: u16, e0: bool, brk: bool, time: u32, out: &mut Vec<Out>) -> bool {
        let modifier = modifier(make, e0);
        // Las de relleno con las que algunos teclados rodean a otras no las ve nunca.
        if modifier.is_none() && matches!((make, e0), (0x2A | 0x36, true) | (0 | 0xFF, _)) {
            return false;
        }
        if brk {
            // Windows la soltó, pero no lo que se puso en su lugar.
            let held = (0..256).find(|i| self.owner[*i] == Owner::Engine && self.code[*i] == code(make, e0));
            if let Some(i) = held {
                self.owner[i] = Owner::None;
                self.engine.handle(self.alias[i], make as u32, e0, false, time, out);
            } else if let Some(v) = modifier {
                self.owner[v as usize] = Owner::None;
                self.other_mods &= !phys_bit(v);
            }
            return true;
        }
        match modifier {
            // Está pulsado en Windows tal cual, también si era una repetición del que ya se había cambiado.
            Some(v) => self.resolve(Pend { vk: v, scan: make as u8, ext: e0, down: true, time, decide: true }, dev, out),
            None => self.engine.foreign_activity(),
        }
        true
    }
}

/// Teclas que el hook da por extendidas, aunque el teclado y su Raw Input no digan que lo sean.
fn only_in_hook(v: Vk) -> bool {
    matches!(v, vk::RSHIFT | vk::NUMLOCK)
}

fn code(scan: u16, ext: bool) -> u16 {
    scan | (ext as u16) << 8
}

/// El modificador que manda un código de escaneo.
fn modifier(make: u16, e0: bool) -> Option<Vk> {
    Some(match (make, e0) {
        (0x1D, false) => vk::LCONTROL,
        (0x1D, true) => vk::RCONTROL,
        (0x2A, false) => vk::LSHIFT,
        (0x36, false) => vk::RSHIFT,
        (0x38, false) => vk::LMENU,
        (0x38, true) => vk::RMENU,
        (0x5B, true) => vk::LWIN,
        (0x5C, true) => vk::RWIN,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Vk = 0x41;
    const C: Vk = 0x43;
    const E: Vk = 0x45;

    /// Código de escaneo y si es extendida, como los manda el teclado.
    fn sc(v: Vk) -> (u32, bool) {
        match v {
            vk::LWIN => (0x5B, true),
            vk::RWIN => (0x5C, true),
            vk::LMENU => (0x38, false),
            vk::RMENU => (0x38, true),
            vk::LCONTROL => (0x1D, false),
            vk::LSHIFT => (0x2A, false),
            vk::RSHIFT => (0x36, false),
            vk::NUMLOCK => (0x45, false),
            vk::LEFT => (0x4B, true),
            vk::F4 => (0x3E, false),
            vk::F5 => (0x3F, false),
            vk::F12 => (0x58, false),
            A => (0x1E, false),
            C => (0x2E, false),
            E => (0x12, false),
            0x50 => (0x19, false),
            _ => (v as u32, false),
        }
    }

    struct T {
        r: Router,
        t: u32,
    }

    impl T {
        fn new() -> Self {
            T { r: Router::new(Engine::new(crate::engine::Options::default())), t: 1000 }
        }
        fn fmt(o: &[Out]) -> Vec<String> {
            o.iter()
                .map(|x| match x {
                    Out::Key { vk, down, .. } => format!("{}{:02X}", if *down { '+' } else { '-' }, vk),
                    Out::Char(c) => c.to_string(),
                    Out::Action(a) => format!("{:?}", a),
                })
                .collect()
        }
        /// Pulsación física de `dev`: hook y, si pasó, su Raw Input.
        fn ev(&mut self, dev: Dev, v: Vk, down: bool) -> (bool, Vec<String>) {
            self.t += 10;
            let (s, e) = sc(v);
            let mut o = vec![];
            let sw = self.r.on_key(v, s, e || only_in_hook(v), down, self.t, &mut o);
            if !sw {
                assert!(!self.r.on_raw(dev, s as u16, e, !down, self.t, &mut o));
            }
            (sw, Self::fmt(&o))
        }
        fn mac(&mut self, v: Vk, down: bool) -> (bool, Vec<String>) {
            self.ev(Dev::Mac, v, down)
        }
        fn oth(&mut self, v: Vk, down: bool) -> (bool, Vec<String>) {
            self.ev(Dev::Other, v, down)
        }
        /// Una pulsación que el hook no llegó a ver: solo su Raw Input.
        fn unheard(&mut self, v: Vk, down: bool) -> Vec<String> {
            self.t += 10;
            let (s, e) = sc(v);
            let mut o = vec![];
            assert!(self.r.on_raw(Dev::Mac, s as u16, e, !down, self.t, &mut o));
            Self::fmt(&o)
        }
        /// Ctrl falso de AltGr (sin Raw Input propio).
        fn fake(&mut self, down: bool) -> bool {
            self.t += 1;
            self.r.on_key(vk::LCONTROL, 0x21D, false, down, self.t, &mut vec![])
        }
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }
    const NONE: (bool, Vec<String>) = (false, vec![]);

    #[test]
    fn mac_cmd_c_becomes_ctrl_c() {
        let mut t = T::new();
        // El Win pasa, y al saber que es del Mac se cambia por Ctrl sin abrir Inicio
        assert_eq!(t.mac(vk::LWIN, true), (false, s(&["+E8", "-E8", "-5B", "+A2"])));
        assert_eq!(t.mac(C, true), NONE);
        assert_eq!(t.mac(C, false), NONE);
        assert_eq!(t.mac(vk::LWIN, false), (true, s(&["-A2"])));
    }

    #[test]
    fn mac_cmd_alone_does_nothing() {
        let mut t = T::new();
        t.mac(vk::LWIN, true);
        assert_eq!(t.mac(vk::LWIN, false), (true, s(&["-A2"])));
    }

    #[test]
    fn option_and_cmd_open_the_applications_on_any_keyboard() {
        for swap in [Swap::None, Swap::Left, Swap::Both] {
            for keys in [[vk::LMENU, vk::LWIN], [vk::LWIN, vk::LMENU]] {
                let mut t = T::new();
                t.r.swap = swap;
                keys.iter().for_each(|k| drop(t.mac(*k, true)));
                let said = keys.map(|k| t.mac(k, false).1).concat();
                assert_eq!(said.iter().filter(|o| *o == "Apps").count(), 1, "{swap:?} {keys:x?} {said:?}");
            }
        }
    }

    /// Secuencia exacta del debug.log (líneas 24846 y 25116): el soltar del
    /// Tab se pierde y el siguiente Cmd+Tab abría Inicio.
    #[test]
    fn mac_cmd_tab_after_lost_tab_up_does_not_open_start() {
        let mut t = T::new();
        t.mac(vk::LWIN, true);
        assert_eq!(t.mac(vk::TAB, true), (true, s(&["-A2", "+A4", "+09"])));
        assert_eq!(t.mac(vk::LWIN, false), (true, s(&["-09", "-A4"])));
        // (el soltar del Tab nunca llega al hook)
        t.mac(vk::RETURN, true);
        t.mac(vk::RETURN, false);
        assert_eq!(t.mac(vk::LWIN, true), (false, s(&["+E8", "-E8", "-5B", "+A2"])));
        assert_eq!(t.mac(vk::TAB, true), (true, s(&["-A2", "+A4", "+09"])));
        assert_eq!(t.mac(vk::LWIN, false), (true, s(&["-09", "-A4"])));
        assert_eq!(t.mac(vk::TAB, false), (true, vec![]));
    }

    /// Cmd mantenido: sus autorrepeticiones (después de adoptarlo) no deben
    /// confundirse con pulsaciones nuevas.
    #[test]
    fn mac_cmd_autorepeat_is_not_a_new_press() {
        let mut t = T::new();
        t.mac(vk::LWIN, true);
        for _ in 0..5 {
            assert_eq!(t.mac(vk::LWIN, true), (true, vec![]));
        }
        assert_eq!(t.mac(vk::TAB, true), (true, s(&["-A2", "+A4", "+09"])));
        assert_eq!(t.mac(vk::TAB, false), (true, s(&["-09"])));
        assert_eq!(t.mac(vk::LWIN, false), (true, s(&["-A4"])));
    }

    #[test]
    fn other_keyboard_win_e_is_untouched() {
        let mut t = T::new();
        t.mac(A, true);
        t.mac(A, false);
        assert_eq!(t.oth(vk::LWIN, true), NONE);
        assert_eq!(t.oth(E, true), NONE);
        assert_eq!(t.oth(E, false), NONE);
        assert_eq!(t.oth(vk::LWIN, false), NONE);
    }

    /// El caso real del log: Alt+F4 en el otro teclado abría la búsqueda.
    #[test]
    fn other_keyboard_alt_f4_closes_window() {
        let mut t = T::new();
        t.mac(A, true);
        t.mac(A, false);
        assert_eq!(t.oth(vk::LMENU, true), NONE);
        assert_eq!(t.oth(vk::F4, true), NONE);
        assert_eq!(t.oth(vk::F4, false), NONE);
        assert_eq!(t.oth(vk::LMENU, false), NONE);
    }

    #[test]
    fn other_keyboard_fkeys_after_typing_there() {
        let mut t = T::new();
        t.oth(A, true);
        t.oth(A, false);
        assert_eq!(t.oth(vk::F5, true), NONE);
        assert_eq!(t.oth(vk::F5, false), NONE);
    }

    #[test]
    fn mac_fkeys_stay_media() {
        let mut t = T::new();
        t.oth(A, true);
        t.oth(A, false);
        t.mac(A, true);
        t.mac(A, false);
        assert_eq!(t.mac(vk::F12, true), (true, s(&["+AF"])));
        assert_eq!(t.mac(vk::F12, false), (true, s(&["-AF"])));
    }

    #[test]
    fn mac_modifier_after_other_typing_routes_next_key_to_mac() {
        let mut t = T::new();
        t.oth(A, true);
        t.oth(A, false);
        // Option del Mac: pasa como Alt, que ya es lo que queremos
        assert_eq!(t.mac(vk::LMENU, true), NONE);
        // Option+Izquierda = saltar palabra (Ctrl+Izquierda)
        assert_eq!(t.mac(vk::LEFT, true), (true, s(&["+E8", "-E8", "-A4", "+A2", "+25"])));
        assert_eq!(t.mac(vk::LEFT, false), (true, s(&["-25"])));
        assert_eq!(t.mac(vk::LMENU, false), (true, s(&["-A2"])));
    }

    #[test]
    fn mac_option_tap_does_not_open_menu() {
        let mut t = T::new();
        t.mac(vk::LMENU, true);
        assert_eq!(t.mac(vk::LMENU, false), (true, s(&["+E8", "-E8", "-A4"])));
    }

    #[test]
    fn other_keyboard_ctrl_arrows_jump_words() {
        let mut t = T::new();
        assert_eq!(t.oth(vk::LCONTROL, true), NONE);
        assert_eq!(t.oth(vk::LEFT, true), NONE);
        assert_eq!(t.oth(vk::LEFT, false), NONE);
        assert_eq!(t.oth(vk::LCONTROL, false), NONE);
    }

    #[test]
    fn mac_right_shift_becomes_left_shift() {
        let mut t = T::new();
        assert_eq!(t.mac(vk::RSHIFT, true), (false, s(&["-A1", "+A0"])));
        assert_eq!(t.mac(A, true), NONE);
        t.mac(A, false);
        assert_eq!(t.mac(vk::RSHIFT, false), (true, s(&["-A0"])));
    }

    /// Con la Mayús derecha, Cmd+Mayús+4 era Cmd+4: iba a otro escritorio.
    #[test]
    fn both_shifts_are_the_same_with_cmd() {
        for shift in [vk::LSHIFT, vk::RSHIFT] {
            let mut t = T::new();
            t.mac(shift, true);
            t.mac(vk::LWIN, true);
            assert_eq!(t.mac(0x34, true), (true, s(&["CaptureArea"])), "{shift:x}");
        }
        // Bloq Num tampoco se da por perdida.
        let mut t = T::new();
        assert_eq!([t.mac(vk::NUMLOCK, true), t.mac(vk::NUMLOCK, false)], [NONE, NONE]);
    }

    #[test]
    fn mac_right_option_is_lazy_altgr() {
        let mut t = T::new();
        assert!(!t.fake(true));
        // Pasa como AltGr; al saber que es del Mac se suelta (Option derecho es perezoso)
        assert_eq!(t.mac(vk::RMENU, true), (false, s(&["+E8", "-E8", "-A5", "-A2"])));
        // Option derecho + E = AltGr+E (é)
        assert_eq!(t.mac(E, true), (true, s(&["+A5", "+45"])));
        t.mac(E, false);
        // El Ctrl falso del soltar no debe llegar a Windows
        assert!(t.fake(false));
        assert_eq!(t.mac(vk::RMENU, false), (true, s(&["-A5"])));
    }

    #[test]
    fn other_keyboard_altgr_is_untouched() {
        let mut t = T::new();
        assert!(!t.fake(true));
        assert_eq!(t.oth(vk::RMENU, true), NONE);
        assert_eq!(t.oth(E, true), NONE);
        t.oth(E, false);
        assert!(!t.fake(false));
        assert_eq!(t.oth(vk::RMENU, false), NONE);
    }

    #[test]
    fn modifier_whose_raw_input_never_arrives_is_left_alone() {
        let mut t = T::new();
        let mut o = vec![];
        // Win pasa pero otro programa se lo traga: no llega Raw Input
        assert!(!t.r.on_key(vk::LWIN, 0x5B, true, true, t.t, &mut o));
        t.t += 2000;
        assert_eq!(t.oth(A, true), NONE);
        assert!(!t.r.on_key(vk::LWIN, 0x5B, true, false, t.t, &mut o));
        assert!(o.is_empty());
    }

    #[test]
    fn paused_passes_everything_and_hotkey_works_from_any_keyboard() {
        let mut t = T::new();
        let mut o = vec![];
        t.r.set_paused(true, &mut o);
        assert_eq!(t.mac(vk::LWIN, true), NONE);
        assert_eq!(t.mac(vk::LWIN, false), NONE);
        t.oth(vk::LCONTROL, true);
        t.oth(vk::LMENU, true);
        t.oth(vk::LWIN, true);
        assert_eq!(t.oth(0x50, true), (true, s(&["TogglePause"])));
    }

    #[test]
    fn excluding_releases_mac_modifiers() {
        let mut t = T::new();
        t.mac(vk::LWIN, true);
        let mut o = vec![];
        t.r.set_excluded(true, &mut o);
        assert_eq!(T::fmt(&o), s(&["-A2"]));
        assert_eq!(t.mac(vk::LWIN, false), NONE);
    }

    #[test]
    fn on_a_pc_keyboard_alt_is_cmd() {
        let mut t = T::new();
        t.r.swap = Swap::Left;
        // Alt pasa a Windows, y al saber de quién es se cambia por Ctrl sin abrir ningún menú
        assert_eq!(t.ev(Dev::Mac, vk::LMENU, true), (false, s(&["+E8", "-E8", "-A4", "+A2"])));
        assert_eq!(t.ev(Dev::Mac, C, true), NONE);
        assert_eq!(t.ev(Dev::Mac, C, false), NONE);
        assert_eq!(t.ev(Dev::Mac, vk::LMENU, false), (true, s(&["-A2"])));
        // Win hace de Option: con flechas salta palabras
        assert_eq!(t.ev(Dev::Mac, vk::LWIN, true), (false, s(&["+E8", "-E8", "-5B", "+A4"])));
        assert_eq!(t.ev(Dev::Mac, vk::LEFT, true).1.last().unwrap(), "+25");
        t.ev(Dev::Mac, vk::LEFT, false);
        assert_eq!(t.ev(Dev::Mac, vk::LWIN, false), (true, s(&["-A2"])));
    }

    #[test]
    fn a_pc_keyboard_can_have_the_keys_of_a_mac_on_both_sides() {
        let mut t = T::new();
        t.r.swap = Swap::Both;
        // Alt+Espacio es Cmd+Espacio, con el Alt de cualquiera de los dos lados.
        for alt in [vk::LMENU, vk::RMENU] {
            t.ev(Dev::Mac, alt, true);
            assert_eq!(t.ev(Dev::Mac, vk::SPACE, true), (true, s(&["Search"])));
            t.ev(Dev::Mac, vk::SPACE, false);
            assert_eq!(t.ev(Dev::Mac, alt, false), (true, s(&["-A2"])));
        }
        // La del menú hace de Option derecha, y no abre ningún menú.
        assert_eq!(t.ev(Dev::Mac, vk::APPS, true), (true, NONE.1));
        assert_eq!(t.ev(Dev::Mac, vk::LEFT, true).1.last().unwrap(), "+24");
        t.ev(Dev::Mac, vk::LEFT, false);
        assert!(t.ev(Dev::Mac, vk::APPS, false).0);
    }

    #[test]
    fn a_pc_keyboard_can_keep_cmd_where_the_logo_is() {
        let mut t = T::new();
        t.r.swap = Swap::None;
        assert_eq!(t.ev(Dev::Mac, vk::LWIN, true), (false, s(&["+E8", "-E8", "-5B", "+A2"])));
        t.ev(Dev::Mac, vk::LWIN, false);
        assert_eq!(t.ev(Dev::Mac, vk::LMENU, true), NONE);
    }

    fn windows() -> crate::engine::Options {
        crate::engine::Options { mac: false, ..Default::default() }
    }

    #[test]
    fn with_windows_shortcuts_an_apple_keyboard_works_as_any_other() {
        let mut t = T::new();
        t.r.adapt(windows(), Swap::None);
        // Win+C, y Win solo: Windows recibe lo mismo que sin nosotros.
        assert_eq!(t.mac(vk::LWIN, true), NONE);
        assert_eq!(t.mac(C, true), NONE);
        assert_eq!(t.mac(C, false), NONE);
        assert_eq!(t.mac(vk::LWIN, false), (true, s(&["-5B"])));
        assert_eq!(t.mac(vk::LMENU, true), NONE);
        assert_eq!(t.mac(vk::LMENU, false), (true, s(&["-A4"])));
        // Alt y Win juntas tampoco son nada nuestro.
        assert_eq!([t.mac(vk::LMENU, true), t.mac(vk::LWIN, true)], [NONE, NONE]);
        assert_eq!([t.mac(vk::LWIN, false), t.mac(vk::LMENU, false)].map(|r| r.1.contains(&"Apps".to_string())), [false, false]);
        assert_eq!(t.mac(vk::LCONTROL, true), NONE);
        assert_eq!(t.mac(C, true), NONE);
    }

    #[test]
    fn with_windows_shortcuts_keys_can_go_by_their_place() {
        let mut t = T::new();
        t.r.adapt(windows(), Swap::Both);
        assert_eq!(t.mac(vk::LWIN, true), (false, s(&["+E8", "-E8", "-5B", "+A4"])));
        assert_eq!(t.mac(vk::F4, true).1, s(&["Search"]));
        t.mac(vk::F4, false);
        assert_eq!(t.mac(vk::LWIN, false), (true, s(&["-A4"])));
        assert_eq!(t.mac(vk::LMENU, true), (false, s(&["+E8", "-E8", "-A4", "+5B"])));
        assert_eq!(t.mac(vk::LMENU, false), (true, s(&["-5B"])));
    }

    #[test]
    fn rules_do_not_change_with_a_key_held() {
        let mut t = T::new();
        t.mac(vk::LWIN, true);
        t.r.adapt(windows(), Swap::Both);
        assert!(t.r.engine.options.mac);
        t.mac(vk::LWIN, false);
        t.r.adapt(windows(), Swap::Both);
        assert!(!t.r.engine.options.mac);
    }

    #[test]
    fn a_modifier_that_the_hook_did_not_see_is_taken_all_the_same() {
        let mut t = T::new();
        t.r.swap = Swap::Both;
        // Alt llegó a Windows tal cual. Sin esto, Alt+C no copiaría.
        assert_eq!(t.unheard(vk::LMENU, true), s(&["+E8", "-E8", "-A4", "+A2"]));
        assert_eq!(t.mac(C, true), NONE);
        assert_eq!(t.mac(C, false), NONE);
        assert_eq!(t.mac(vk::LMENU, false), (true, s(&["-A2"])));
    }

    #[test]
    fn a_modifier_whose_end_the_hook_did_not_see_does_not_stay_held() {
        let mut t = T::new();
        t.mac(vk::LWIN, true);
        t.mac(C, true);
        t.mac(C, false);
        assert_eq!(t.unheard(vk::LWIN, false), s(&["-A2"]));
        assert_eq!(t.mac(C, true), NONE);
        assert!(!t.r.engine.mods_held());
    }

    #[test]
    fn a_repetition_that_the_hook_did_not_see_leaves_nothing_held_in_windows() {
        let mut t = T::new();
        t.mac(vk::LWIN, true);
        // Windows recibió otro Win, además del Ctrl que hay en su lugar.
        assert_eq!(t.unheard(vk::LWIN, true), s(&["+E8", "-E8", "-5B"]));
        assert_eq!(t.mac(vk::TAB, true), (true, s(&["-A2", "+A4", "+09"])));
        t.mac(vk::TAB, false);
        assert_eq!(t.mac(vk::LWIN, false), (true, s(&["-A4"])));
    }

    #[test]
    fn a_key_whose_end_the_hook_did_not_see_is_let_go() {
        let mut t = T::new();
        t.mac(vk::LMENU, true);
        assert_eq!(t.mac(vk::LEFT, true).1.last().unwrap(), "+25");
        assert_eq!(t.unheard(vk::LEFT, false), s(&["-25"]));
        t.mac(vk::LMENU, false);
        // Las que Windows ya tiene como son no necesitan nada.
        assert_eq!([t.unheard(A, true), t.unheard(A, false)], [NONE.1, NONE.1]);
        assert_eq!(t.mac(A, true), NONE);
    }

    #[test]
    fn what_the_hook_never_sees_is_not_missed() {
        let mut t = T::new();
        let mut o = vec![];
        // Las teclas de relleno de Impr Pant.
        assert!(!t.r.on_raw(Dev::Mac, 0x2A, true, false, t.t, &mut o));
        // Una que pasó justo antes de soltarlo todo.
        assert!(!t.r.on_key(vk::LWIN, 0x5B, true, true, t.t, &mut o));
        t.r.reset(&mut o);
        assert!(!t.r.on_raw(Dev::Mac, 0x5B, true, false, t.t, &mut o));
        // En un juego no se toca nada.
        t.r.set_excluded(true, &mut o);
        assert!(!t.r.on_raw(Dev::Mac, 0x5B, true, false, t.t, &mut o));
        assert!(o.is_empty());
    }

    #[test]
    fn altgr_of_a_windows_keyboard_is_left_to_windows() {
        let mut t = T::new();
        t.r.adapt(crate::engine::Options { fn_layer: false, ..windows() }, Swap::None);
        assert_eq!(t.mac(vk::RMENU, true), NONE);
        assert_eq!(t.mac(E, true), NONE);
        assert_eq!(t.mac(E, false), NONE);
        assert_eq!(t.mac(vk::RMENU, false), NONE);
    }
}
