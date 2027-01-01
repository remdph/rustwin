//! Whether the mouse and the keys still answer while others sleep.
//!
//! Some programs listen to the mouse or to the keyboard: those that come with a mouse, those that change keys, those that
//! take pictures of the screen… Windows asks each of them before it goes on, and waits a third of a second for one that
//! sleeps. So with a single one of them asleep the pointer drags behind the hand. Nobody knows which ones they are: Windows
//! does not tell, and a list of names is never complete. Here it is measured with what the user does anyway.

use rustwin_core::log;
use rustwin_core::reg::{self, HKCU};
use std::cell::Cell;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Who is looked for among those that have fallen asleep: each one is an application, by its key.
#[derive(Debug, Default, PartialEq)]
pub struct Doubt {
    /// The only ones that may sleep now. `None` when nobody is being looked for.
    group: Option<Vec<String>>,
    /// Those that will be tried afterwards, the next ones at the end.
    later: Vec<Vec<String>>,
    /// Those that have fallen asleep since the last time that everything answered well.
    since: BTreeSet<String>,
}

impl Doubt {
    pub fn allows(&self, key: &str) -> bool {
        self.group.as_ref().is_none_or(|g| g.iter().any(|k| k == key))
    }

    pub fn falls_asleep(&mut self, key: &str) {
        self.since.insert(key.to_owned());
    }

    /// Whether it can only be one: then it has to be sure.
    pub fn is_about_one(&self) -> bool {
        self.since.len() == 1
    }

    /// The mouse and the keys answer with all of them asleep.
    pub fn fine(&mut self) {
        self.since.clear();
        self.group = self.later.pop();
    }

    /// None of those that could sleep does, because the user is with them. It is the turn of others.
    pub fn skip(&mut self) {
        if self.group.is_some() && self.since.is_empty() {
            self.group = self.later.pop();
        }
    }

    /// Somebody makes them wait. Returns who has to wake up, and the one that it is once it is known.
    pub fn late(&mut self) -> (Vec<String>, Option<String>) {
        let all: Vec<String> = std::mem::take(&mut self.since).into_iter().collect();
        let found = match &all[..] {
            [] => return Default::default(),
            [one] => {
                self.group = self.later.pop();
                Some(one.clone())
            }
            _ => {
                let (some, others) = all.split_at(all.len().div_ceil(2));
                self.later.push(others.to_vec());
                self.group = Some(some.to_vec());
                None
            }
        };
        (all, found)
    }
}

/// What came of looking: of which time, and whether somebody makes them wait.
pub type Tell = fn(u64, bool);

/// So many of each have to go well.
const ENOUGH: u32 = 4;

const AGAIN: u32 = WM_APP + 1;
const LATE: u32 = WM_APP + 2;
const DONE: u32 = WM_APP + 3;

static TIME: AtomicU64 = AtomicU64::new(0);
static THREAD: AtomicU32 = AtomicU32::new(0);
/// One late answer is not enough to say who it is.
static STRICT: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// How many have gone well, of the mouse and of the keys, and how many late.
    static WELL: [Cell<u32>; 2] = const { [Cell::new(0), Cell::new(0)] };
    static LATES: Cell<u32> = const { Cell::new(0) };
    /// The least that it takes when somebody sleeps.
    static LIMIT: Cell<Duration> = const { Cell::new(Duration::from_millis(240)) };
}

/// Somebody has just fallen asleep: looks at the mouse and the keys again. Returns the number of this time.
pub fn begin(strict: bool, tell: Tell) -> u64 {
    let time = TIME.fetch_add(1, SeqCst) + 1;
    STRICT.store(strict, SeqCst);
    let thread = THREAD.load(SeqCst);
    if thread == 0 || unsafe { PostThreadMessageW(thread, AGAIN, WPARAM(0), LPARAM(0)) }.is_err() {
        std::thread::spawn(move || look(tell));
    }
    time
}

/// What Windows waits for each one. It can be changed, up to a second.
fn patience() -> Duration {
    let set = reg::string(HKCU, r"Control Panel\Desktop", "LowLevelHooksTimeout").and_then(|t| t.parse().ok()).or(reg::dword(HKCU, r"Control Panel\Desktop", "LowLevelHooksTimeout"));
    Duration::from_millis(set.filter(|ms| *ms > 0).unwrap_or(300).clamp(20, 1000) as u64)
}

unsafe fn hear(which: usize, code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code != HC_ACTION as i32 {
            return CallNextHookEx(None, code, w, l);
        }
        let begun = Instant::now();
        // All the others that listen, one after the other.
        let answer = CallNextHookEx(None, code, w, l);
        let me = GetCurrentThreadId();
        if begun.elapsed() >= LIMIT.get() {
            LATES.set(LATES.get() + 1);
            if LATES.get() > STRICT.load(SeqCst) as u32 {
                let _ = PostThreadMessageW(me, LATE, WPARAM(0), LPARAM(0));
            }
        } else {
            WELL.with(|well| well[which].set(well[which].get() + 1));
            if WELL.with(|well| well[which].get()) == ENOUGH {
                let _ = PostThreadMessageW(me, DONE, WPARAM(which), LPARAM(0));
            }
        }
        answer
    }
}

unsafe extern "system" fn on_mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { hear(0, code, w, l) }
}

unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { hear(1, code, w, l) }
}

/// Listens too, before all the others, until it is known.
fn look(tell: Tell) {
    unsafe {
        let mut msg = MSG::default();
        // So that it has a queue before anybody writes to it.
        let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);
        let me = GetCurrentThreadId();
        if THREAD.compare_exchange(0, me, SeqCst, SeqCst).is_err() {
            return;
        }
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        LIMIT.set(patience().mul_f32(0.8));
        let mut hooks: [Option<HHOOK>; 2] = [None, None];
        // The last one to come is asked first, and it has to be before all those that have come meanwhile.
        let listen = |hooks: &mut [Option<HHOOK>; 2]| {
            let all: [(WINDOWS_HOOK_ID, HOOKPROC); 2] = [(WH_MOUSE_LL, Some(on_mouse)), (WH_KEYBOARD_LL, Some(on_key))];
            for (hook, (kind, answer)) in hooks.iter_mut().zip(all) {
                if let Some(old) = hook.take() {
                    let _ = UnhookWindowsHookEx(old);
                }
                *hook = SetWindowsHookExW(kind, answer, None, 0).inspect_err(|e| log!("listening: {e}")).ok();
            }
            LATES.set(0);
            WELL.with(|well| well.iter().for_each(|w| w.set(0)));
            TIME.load(SeqCst)
        };
        let mut time = listen(&mut hooks);
        let mut late = None;
        while late.is_none() && GetMessageW(&mut msg, None, 0, 0).as_bool() {
            match msg.message {
                AGAIN => time = listen(&mut hooks),
                LATE => late = Some(true),
                DONE => {
                    if let Some(hook) = hooks[msg.wParam.0].take() {
                        let _ = UnhookWindowsHookEx(hook);
                    }
                    if WELL.with(|well| well.iter().all(|w| w.get() >= ENOUGH)) {
                        late = Some(false);
                    }
                }
                _ => _ = DispatchMessageW(&msg),
            }
        }
        for hook in hooks.into_iter().flatten() {
            let _ = UnhookWindowsHookEx(hook);
        }
        THREAD.store(0, SeqCst);
        // Somebody else fell asleep while this one was leaving.
        if TIME.load(SeqCst) != time && late == Some(false) {
            return look(tell);
        }
        tell(time, late == Some(true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doubt(names: &[&str]) -> Doubt {
        let mut doubt = Doubt::default();
        names.iter().for_each(|n| doubt.falls_asleep(n));
        doubt
    }

    /// Goes on until nobody is looked for, as if these ones listened. Returns who was found, and how many times it was late.
    fn look_for(listeners: &[&str], all: &[&str]) -> (Vec<String>, u32) {
        let (mut doubt, mut found, mut lates) = (doubt(all), Vec::new(), 0);
        for _ in 0..200 {
            let asleep: Vec<String> = doubt.since.iter().cloned().collect();
            if asleep.iter().any(|a| listeners.contains(&a.as_str())) {
                lates += 1;
                found.extend(doubt.late().1);
            } else {
                doubt.fine();
            }
            if doubt == Doubt::default() {
                let left: Vec<&&str> = all.iter().filter(|a| !found.iter().any(|f| f == **a)).collect();
                assert!(left.iter().all(|a| doubt.allows(a)));
                return (found, lates);
            }
            // The next ones fall asleep.
            for name in all {
                if doubt.allows(name) && !found.iter().any(|f| f == name) {
                    doubt.falls_asleep(name);
                }
            }
        }
        panic!("it never ends: {doubt:?}");
    }

    #[test]
    fn whoever_listens_is_found_and_the_others_sleep() {
        let names: Vec<String> = (0..40).map(|i| format!("app{i}.exe")).collect();
        let all: Vec<&str> = names.iter().map(String::as_str).collect();
        assert_eq!(look_for(&[], &all).0, Vec::<String>::new());
        let (found, lates) = look_for(&["app17.exe"], &all);
        assert_eq!(found, ["app17.exe"]);
        assert!(lates <= 7, "{lates}");
        let (mut found, _) = look_for(&["app3.exe", "app4.exe", "app39.exe"], &all);
        found.sort();
        assert_eq!(found, ["app3.exe", "app39.exe", "app4.exe"]);
        assert_eq!(look_for(&["app0.exe"], &all[..1]).0, ["app0.exe"]);
    }

    #[test]
    fn only_those_being_tried_sleep_meanwhile() {
        let mut doubt = doubt(&["a", "b", "c"]);
        assert!(doubt.allows("d"));
        assert_eq!(doubt.late(), (vec!["a".into(), "b".into(), "c".into()], None));
        assert!(doubt.allows("a") && doubt.allows("b") && !doubt.allows("c") && !doubt.allows("d"));
        // The user is with both of them: it is the turn of the other.
        doubt.skip();
        assert!(!doubt.allows("a") && doubt.allows("c"));
        doubt.falls_asleep("c");
        doubt.skip();
        assert!(doubt.is_about_one() && !doubt.allows("a"));
        doubt.fine();
        assert!(doubt.allows("a") && doubt.allows("d"));
        // Nobody had fallen asleep.
        assert_eq!(doubt.late(), (Vec::new(), None));
    }
}
