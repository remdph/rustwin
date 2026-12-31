//! What makes the graphics card and the processor give their best, and how to leave them as they were.

use rustwin_core::log;
use rustwin_core::power;
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{GUID, PCSTR, PCWSTR, s, w};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Maker {
    Nvidia,
    Amd,
}

impl Maker {
    /// By the name of the card.
    pub fn of(name: &str) -> Option<Self> {
        let name = name.to_lowercase();
        match () {
            _ if name.contains("nvidia") || name.contains("geforce") => Some(Self::Nvidia),
            _ if name.contains("radeon") || name.starts_with("amd ") => Some(Self::Amd),
            _ => None,
        }
    }
}

/// The way of saving of the driver of NVIDIA.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
struct Saving {
    /// `None` when the user had not chosen any, and it is that of the driver.
    chosen: Option<u32>,
}

/// How the cards were before.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Before {
    nvidia: Option<Saving>,
    /// The preset of each card of AMD, by its place.
    amd: Vec<(u32, usize)>,
}

impl Before {
    pub fn is_empty(&self) -> bool {
        self.nvidia.is_none() && self.amd.is_empty()
    }
}

/// Puts the cards at their best. What is returned takes them back.
pub fn raise_cards() -> Before {
    let nvidia = nvidia::raise().inspect_err(|e| log!("NVIDIA: {e}")).ok().map(|chosen| Saving { chosen });
    let amd = amd::raise().inspect_err(|e| log!("AMD: {e}")).unwrap_or_default();
    Before { nvidia, amd }
}

pub fn lower_cards(before: &Before) {
    if let Some(saving) = before.nvidia
        && let Err(e) = nvidia::set(saving.chosen)
    {
        log!("NVIDIA: {e}");
    }
    if !before.amd.is_empty()
        && let Err(e) = amd::restore(&before.amd)
    {
        log!("AMD: {e}");
    }
}

unsafe fn find<T: Copy>(library: HMODULE, name: PCSTR) -> Option<T> {
    // SAFETY: who calls says the type of the function.
    unsafe { GetProcAddress(library, name).map(|f| std::mem::transmute_copy(&f)) }
}

fn library(name: PCWSTR) -> Result<HMODULE, String> {
    // Only that of the driver, whatever there is in other folders.
    unsafe { LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.map_err(|_| "there is no driver".into())
}

/// The settings of the driver of NVIDIA: the same as "Prefer maximum performance" in its panel, for every program.
mod nvidia {
    use super::*;

    type Session = *mut c_void;
    type Profile = *mut c_void;

    const POWER_MODE: u32 = 0x1057_EB71;
    const BEST: u32 = 1;
    const NOT_FOUND: i32 = -160;

    /// As its driver lays it out: 12320 bytes.
    #[repr(C)]
    struct Setting {
        version: u32,
        name: [u16; 2048],
        id: u32,
        kind: u32,
        place: u32,
        is_usual: u32,
        has_usual: u32,
        usual: [u32; 1025],
        value: [u32; 1025],
    }

    struct Driver {
        session: Session,
        profile: Profile,
        close: unsafe extern "C" fn(Session) -> i32,
        save: unsafe extern "C" fn(Session) -> i32,
        get: unsafe extern "C" fn(Session, Profile, u32, *mut Setting) -> i32,
        set: unsafe extern "C" fn(Session, Profile, *const Setting) -> i32,
        delete: unsafe extern "C" fn(Session, Profile, u32) -> i32,
    }

    fn well(code: i32, what: &str) -> Result<(), String> {
        if code == 0 { Ok(()) } else { Err(format!("{what}: {code}")) }
    }

    fn setting() -> Box<Setting> {
        // SAFETY: it is all numbers. In the heap because of its size.
        let mut setting: Box<Setting> = unsafe { Box::new(std::mem::zeroed()) };
        setting.version = size_of::<Setting>() as u32 | 1 << 16;
        setting
    }

    impl Driver {
        fn open() -> Result<Self, String> {
            unsafe {
                let library = library(w!("nvapi64.dll"))?;
                let ask: unsafe extern "C" fn(u32) -> *const c_void = find(library, s!("nvapi_QueryInterface")).ok_or("it is not as expected")?;
                /// # Safety: the type has to be that of the function.
                unsafe fn get<T: Copy>(ask: unsafe extern "C" fn(u32) -> *const c_void, id: u32) -> Result<T, String> {
                    let raw = unsafe { ask(id) };
                    if raw.is_null() { Err(format!("it does not have {id:08X}")) } else { Ok(unsafe { std::mem::transmute_copy(&raw) }) }
                }
                let start: unsafe extern "C" fn() -> i32 = get(ask, 0x0150_E828)?;
                let create: unsafe extern "C" fn(*mut Session) -> i32 = get(ask, 0x0694_D52E)?;
                let load: unsafe extern "C" fn(Session) -> i32 = get(ask, 0x375D_BD6B)?;
                let base: unsafe extern "C" fn(Session, *mut Profile) -> i32 = get(ask, 0xDA84_66A0)?;
                well(start(), "start")?;
                let mut session = std::ptr::null_mut();
                well(create(&mut session), "session")?;
                let mut driver = Self {
                    session,
                    profile: std::ptr::null_mut(),
                    close: get(ask, 0xDAD9_CFF8)?,
                    save: get(ask, 0xFCBC_7E14)?,
                    get: get(ask, 0x73BF_8338)?,
                    set: get(ask, 0x577D_D202)?,
                    delete: get(ask, 0xE4A2_6362)?,
                };
                well(load(session), "load")?;
                well(base(session, &mut driver.profile), "profile")?;
                Ok(driver)
            }
        }

        /// `None` when the user has not chosen any.
        fn value(&self) -> Result<Option<u32>, String> {
            let mut setting = setting();
            match unsafe { (self.get)(self.session, self.profile, POWER_MODE, &mut *setting) } {
                NOT_FOUND => Ok(None),
                code => well(code, "read").map(|()| (setting.is_usual == 0).then_some(setting.value[0])),
            }
        }

        fn put(&self, value: Option<u32>) -> Result<(), String> {
            unsafe {
                match value {
                    Some(value) => {
                        let mut setting = setting();
                        (setting.id, setting.value[0]) = (POWER_MODE, value);
                        well((self.set)(self.session, self.profile, &*setting), "write")?;
                    }
                    None => match (self.delete)(self.session, self.profile, POWER_MODE) {
                        NOT_FOUND => {}
                        code => well(code, "take out")?,
                    },
                }
                well((self.save)(self.session), "save")
            }
        }
    }

    impl Drop for Driver {
        fn drop(&mut self) {
            unsafe { (self.close)(self.session) };
        }
    }

    /// Returns what there was.
    pub fn raise() -> Result<Option<u32>, String> {
        let driver = Driver::open()?;
        let before = driver.value()?;
        if before != Some(BEST) {
            driver.put(Some(BEST))?;
        }
        Ok(before)
    }

    pub fn set(value: Option<u32>) -> Result<(), String> {
        Driver::open()?.put(value)
    }

    #[cfg(test)]
    #[test]
    fn only_reads_the_setting() {
        assert_eq!(size_of::<Setting>(), 12320);
        match Driver::open() {
            Ok(driver) => println!("NVIDIA: {:?}", driver.value()),
            Err(e) => println!("NVIDIA: {e}"),
        }
    }
}

/// The presets of the driver of AMD, through the library it comes with (ADLX). In its order, from the one that saves the
/// most to the fastest.
mod amd {
    use super::*;

    type Object = *mut *const Table;
    /// The functions of an object, one after another.
    type Table = [*const c_void; 18];

    // Places in the tables, as its public headers have them.
    const RELEASE: usize = 1;
    const QUERY: usize = 2;
    const SYSTEM_CARDS: usize = 1;
    const SYSTEM_TUNING: usize = 8;
    const LIST_SIZE: usize = 3;
    const LIST_CARD: usize = 11;
    const TUNING_HAS_PRESETS: usize = 7;
    const TUNING_PRESETS: usize = 13;
    const PRESETS: usize = 5;
    const IS_POSSIBLE: usize = 3;
    const IS_CURRENT: usize = 8;
    const CHOOSE: usize = 13;

    /// # Safety: the object has to be one, with a function of that type in that place.
    unsafe fn at<T: Copy>(object: Object, place: usize) -> T {
        unsafe { std::mem::transmute_copy(&*(&raw const (**object)).cast::<*const c_void>().add(place)) }
    }

    /// An object that is let go of at the end.
    struct Kept(Object);

    impl Drop for Kept {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { at::<unsafe extern "system" fn(Object) -> i32>(self.0, RELEASE)(self.0) };
            }
        }
    }

    type Give = unsafe extern "system" fn(Object, *mut Object) -> i32;
    type GiveFor = unsafe extern "system" fn(Object, Object, *mut Object) -> i32;
    type Say = unsafe extern "system" fn(Object, *mut u8) -> i32;

    /// Zero, or that it already was.
    fn well(code: i32, what: &str) -> Result<(), String> {
        if (0..=2).contains(&code) { Ok(()) } else { Err(format!("{what}: {code}")) }
    }

    fn give(object: Object, place: usize, what: &str) -> Result<Kept, String> {
        let mut raw = std::ptr::null_mut();
        well(unsafe { at::<Give>(object, place)(object, &mut raw) }, what)?;
        if raw.is_null() { Err(format!("{what}: nothing")) } else { Ok(Kept(raw)) }
    }

    fn says(object: Object, place: usize) -> bool {
        let mut yes = 0;
        unsafe { at::<Say>(object, place)(object, &mut yes) == 0 && yes != 0 }
    }

    struct Library(unsafe extern "C" fn() -> i32);

    impl Drop for Library {
        fn drop(&mut self) {
            unsafe { (self.0)() };
        }
    }

    /// Does something with the presets of each card that has them.
    fn each(mut run: impl FnMut(u32, Object) -> Result<(), String>) -> Result<(), String> {
        unsafe {
            let library = library(w!("amdadlx64.dll"))?;
            let version: unsafe extern "C" fn(*mut u64) -> i32 = find(library, s!("ADLXQueryFullVersion")).ok_or("it is not as expected")?;
            let start: unsafe extern "C" fn(u64, *mut Object) -> i32 = find(library, s!("ADLXInitialize")).ok_or("it is not as expected")?;
            let end: unsafe extern "C" fn() -> i32 = find(library, s!("ADLXTerminate")).ok_or("it is not as expected")?;
            let (mut number, mut system) = (0, std::ptr::null_mut());
            well(version(&mut number), "version")?;
            well(start(number, &mut system), "start")?;
            let _open = Library(end);
            // The system is not let go of: it goes with the library.
            let (tuning, cards) = (give(system, SYSTEM_TUNING, "tuning")?, give(system, SYSTEM_CARDS, "cards")?);
            let count = at::<unsafe extern "system" fn(Object) -> u32>(cards.0, LIST_SIZE)(cards.0);
            for i in 0..count.min(16) {
                let mut raw = std::ptr::null_mut();
                well(at::<unsafe extern "system" fn(Object, u32, *mut Object) -> i32>(cards.0, LIST_CARD)(cards.0, i, &mut raw), "card")?;
                let card = Kept(raw);
                let mut has = 0;
                let asked = at::<unsafe extern "system" fn(Object, Object, *mut u8) -> i32>(tuning.0, TUNING_HAS_PRESETS)(tuning.0, card.0, &mut has);
                if card.0.is_null() || asked != 0 || has == 0 {
                    continue;
                }
                let mut raw = std::ptr::null_mut();
                well(at::<GiveFor>(tuning.0, TUNING_PRESETS)(tuning.0, card.0, &mut raw), "presets")?;
                let any = Kept(raw);
                if any.0.is_null() {
                    continue;
                }
                let mut raw = std::ptr::null_mut();
                let query: unsafe extern "system" fn(Object, PCWSTR, *mut Object) -> i32 = at(any.0, QUERY);
                well(query(any.0, w!("IADLXGPUPresetTuning"), &mut raw), "kind of presets")?;
                let presets = Kept(raw);
                if !presets.0.is_null() {
                    run(i, presets.0)?;
                }
            }
            Ok(())
        }
    }

    fn choose(presets: Object, preset: usize) -> Result<(), String> {
        well(unsafe { at::<unsafe extern "system" fn(Object) -> i32>(presets, CHOOSE + preset)(presets) }, "choose")
    }

    /// Returns which one each card had.
    pub fn raise() -> Result<Vec<(u32, usize)>, String> {
        let mut before = Vec::new();
        each(|card, presets| {
            let now = (0..PRESETS).find(|p| says(presets, IS_CURRENT + p));
            let best = (0..PRESETS).rev().find(|p| says(presets, IS_POSSIBLE + p));
            // With settings made by hand there is none: the user knows better.
            if let (Some(now), Some(best)) = (now, best)
                && now != best
            {
                choose(presets, best)?;
                before.push((card, now));
            }
            Ok(())
        })?;
        Ok(before)
    }

    pub fn restore(before: &[(u32, usize)]) -> Result<(), String> {
        each(|card, presets| match before.iter().find(|(c, preset)| *c == card && *preset < PRESETS) {
            Some((_, preset)) => choose(presets, *preset),
            None => Ok(()),
        })
    }
}

/// How the plan of Windows was before.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Plan {
    plan: u128,
    /// The mode inside the plan, for those that have them: from 0, the one that saves the most.
    mode: Option<usize>,
}

const ULTIMATE: GUID = GUID::from_u128(0xe9a42b02_d5df_448d_aa00_03f14749eb61);
const HIGH: GUID = GUID::from_u128(0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c);

/// The fastest plan there is. `None` if nothing had to change.
pub fn raise_plan() -> Option<Plan> {
    let (now, mode) = (power::active()?, power::mode());
    let before = Plan { plan: now.to_u128(), mode: mode.and_then(|m| power::Mode::ALL.iter().position(|o| *o == m)) };
    let there = power::schemes();
    let best = [ULTIMATE, HIGH].into_iter().find(|plan| there.iter().any(|(id, _)| id == plan));
    let changed = match best {
        Some(best) if best == now => false,
        Some(best) => power::set_active(&best),
        // Many portable computers only have the usual one, which has a fast mode.
        None => mode.is_some_and(|m| m != power::Mode::Fast) && power::set_mode(power::Mode::Fast),
    };
    changed.then_some(before)
}

pub fn lower_plan(before: &Plan) {
    let plan = GUID::from_u128(before.plan);
    if power::active() != Some(plan) {
        power::set_active(&plan);
    }
    if let Some(mode) = before.mode.and_then(|m| power::Mode::ALL.get(m)) {
        power::set_mode(*mode);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makers_are_known_by_the_name_of_the_card() {
        assert_eq!(Maker::of("NVIDIA GeForce RTX 3090"), Some(Maker::Nvidia));
        assert_eq!(Maker::of("AMD Radeon RX 7900 XTX"), Some(Maker::Amd));
        assert_eq!(Maker::of("Radeon RX 580 Series"), Some(Maker::Amd));
        assert_eq!(Maker::of("Intel(R) UHD Graphics 770"), None);
    }

    #[test]
    fn what_there_was_can_be_written_down() {
        let before = Before { nvidia: Some(Saving { chosen: None }), amd: vec![(0, 2)] };
        let text = serde_json::to_string(&before).unwrap();
        assert_eq!(serde_json::from_str::<Before>(&text).unwrap(), before, "{text}");
        let plan = Plan { plan: HIGH.to_u128(), mode: Some(1) };
        assert_eq!(serde_json::from_str::<Plan>(&serde_json::to_string(&plan).unwrap()).unwrap(), plan);
    }
}
