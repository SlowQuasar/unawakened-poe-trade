//! Keeps the keys of our hotkeys from the game. A registered hotkey is not enough: the game reads the
//! keyboard itself, so Ctrl+D also walks and Alt+E also casts, which closes the window of a ritual.
//!
//! Looks at keys only while the game is in front, and keeps none of them.

use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};
use std::sync::{Mutex, Once};

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{GetCurrentThreadId, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::settings::Hotkey;

const CTRL: u8 = 1;
const SHIFT: u8 = 2;
const ALT: u8 = 4;
const WM_WATCH: u32 = WM_APP + 1;

/// The hotkeys to look for, with their ids.
static HOTKEYS: Mutex<Vec<(i32, Hotkey)>> = Mutex::new(Vec::new());
static THREAD: AtomicU32 = AtomicU32::new(0);
/// Modifiers that we told the game are up while the user still holds them.
static LIFTED: AtomicU8 = AtomicU8::new(0);
/// Modifiers that a program pressed, such as the Ctrl of our Ctrl+V. Letting go of those lifts nothing.
static TYPED: AtomicU8 = AtomicU8::new(0);

#[derive(Debug, PartialEq)]
enum Verdict {
    Pass,
    Swallow,
    Fire(i32),
}

/// The keys that the game does not know are down.
#[derive(Default)]
struct Watcher(Vec<u16>);

impl Watcher {
    /// `was_down`: the key was down before, for everyone. `held`: the modifiers.
    fn judge(&mut self, key: u16, up: bool, was_down: bool, held: u8, hotkeys: &[(i32, Hotkey)]) -> Verdict {
        let kept = self.0.iter().position(|known| *known == key);
        if up {
            return kept.map_or(Verdict::Pass, |at| {
                self.0.swap_remove(at);
                Verdict::Swallow
            });
        }
        // It repeats until it is let go, also after the modifier.
        if kept.is_some() {
            return Verdict::Swallow;
        }
        // The user was walking before Ctrl went down.
        if was_down {
            return Verdict::Pass;
        }
        match hotkeys.iter().find(|(_, hotkey)| hotkey.key == key && modifiers(hotkey) == held) {
            Some((id, _)) => {
                self.0.push(key);
                Verdict::Fire(*id)
            }
            None => Verdict::Pass,
        }
    }
}

fn modifiers(hotkey: &Hotkey) -> u8 {
    u8::from(hotkey.ctrl) * CTRL | u8::from(hotkey.shift) * SHIFT | u8::from(hotkey.alt) * ALT
}

fn modifier(key: VIRTUAL_KEY) -> u8 {
    match key {
        VK_CONTROL | VK_LCONTROL | VK_RCONTROL => CTRL,
        VK_SHIFT | VK_LSHIFT | VK_RSHIFT => SHIFT,
        VK_MENU | VK_LMENU | VK_RMENU => ALT,
        _ => 0,
    }
}

/// What `LIFTED` and `TYPED` become when the modifier `part` moves. `was_down`: before that, for everyone.
fn track(part: u8, injected: bool, up: bool, was_down: bool, lifted: u8, typed: u8) -> (u8, u8) {
    match (injected, up) {
        // The user moved it, so the keyboard state is right again.
        (false, _) => (lifted & !part, typed & !part),
        (true, false) if !was_down => (lifted, typed | part),
        (true, true) if typed & part != 0 => (lifted, typed & !part),
        (true, true) if was_down => (lifted | part, typed),
        _ => (lifted, typed),
    }
}

fn down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(key.0.into()) < 0 }
}

/// The modifiers that the user holds.
fn held() -> u8 {
    [VK_CONTROL, VK_SHIFT, VK_MENU].into_iter().filter(|key| down(*key)).fold(LIFTED.load(Ordering::Acquire), |all, key| all | modifier(key))
}

/// Whether the user still holds one of the modifiers of a hotkey.
pub fn holds(hotkey: &Hotkey) -> bool {
    held() & modifiers(hotkey) != 0
}

/// Looks for these hotkeys from now on. None: not at all.
pub fn watch(hotkeys: Vec<(i32, Hotkey)>) {
    static START: Once = Once::new();
    let any = !hotkeys.is_empty();
    *HOTKEYS.lock().unwrap() = hotkeys;
    if any {
        START.call_once(|| _ = std::thread::spawn(run));
    }
    // Until the thread is there it looks by itself.
    let thread = THREAD.load(Ordering::Acquire);
    if thread != 0 {
        unsafe {
            let _ = PostThreadMessageW(thread, WM_WATCH, WPARAM(0), LPARAM(0));
        }
    }
}

thread_local! {
    static WATCHER: std::cell::RefCell<Watcher> = const { std::cell::RefCell::new(Watcher(Vec::new())) };
}

/// All typing waits for the hook, so it has a thread that does nothing else.
fn run() {
    unsafe {
        let mut message = MSG::default();
        // Makes the queue, so that nothing sent from here on is lost.
        let _ = PeekMessageW(&mut message, None, WM_USER, WM_USER, PM_NOREMOVE);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        THREAD.store(GetCurrentThreadId(), Ordering::Release);
        let mut hook: Option<HHOOK> = None;
        loop {
            let wanted = !HOTKEYS.lock().unwrap().is_empty();
            // A key that is still held must not turn up in the next window.
            let busy = WATCHER.with_borrow(|watcher| !watcher.0.is_empty());
            if wanted && hook.is_none() {
                LIFTED.store(0, Ordering::Release);
                TYPED.store(0, Ordering::Release);
                hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0).inspect_err(|error| eprintln!("cannot watch the keys: {error}")).ok();
            } else if !wanted && !busy && let Some(hook) = hook.take() {
                let _ = UnhookWindowsHookEx(hook);
                LIFTED.store(0, Ordering::Release);
            }
            if GetMessageW(&mut message, None, 0, 0).0 <= 0 {
                return;
            }
        }
    }
}

unsafe extern "system" fn on_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 && swallows(&*(lparam.0 as *const KBDLLHOOKSTRUCT)) {
            return LRESULT(1);
        }
        CallNextHookEx(None, code, wparam, lparam)
    }
}

/// Nothing slow may happen in here.
fn swallows(event: &KBDLLHOOKSTRUCT) -> bool {
    let key = VIRTUAL_KEY(event.vkCode as u16);
    let up = event.flags.contains(LLKHF_UP);
    let part = modifier(key);
    let injected = event.flags.contains(LLKHF_INJECTED);
    if part != 0 {
        // Only this thread changes them.
        let (lifted, typed) = track(part, injected, up, down(key), LIFTED.load(Ordering::Acquire), TYPED.load(Ordering::Acquire));
        LIFTED.store(lifted, Ordering::Release);
        TYPED.store(typed, Ordering::Release);
    }
    // Injected keys are ours, or those of a mouse program, which the registered hotkeys handle.
    if part != 0 || injected {
        return false;
    }
    let held = held();
    let windows = down(VK_LWIN) || down(VK_RWIN);
    let hotkeys = HOTKEYS.lock().unwrap();
    let hotkeys: &[_] = if windows { &[] } else { &hotkeys };
    let verdict = WATCHER.with_borrow_mut(|watcher| watcher.judge(key.0, up, down(key), held, hotkeys));
    match verdict {
        Verdict::Pass => return false,
        Verdict::Fire(id) => crate::platform::press_hotkey(id),
        // Perhaps the last one that kept the hook.
        Verdict::Swallow if up => unsafe {
            let _ = PostThreadMessageW(GetCurrentThreadId(), WM_WATCH, WPARAM(0), LPARAM(0));
        },
        Verdict::Swallow => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const D: u16 = 0x44;

    fn hotkeys() -> Vec<(i32, Hotkey)> {
        ["Ctrl + D", "Alt + E", "F5"].iter().enumerate().map(|(id, text)| (id as i32, text.parse().unwrap())).collect()
    }

    #[test]
    fn the_game_never_sees_the_key_of_a_hotkey() {
        let (mut watcher, all) = (Watcher::default(), hotkeys());
        assert_eq!(watcher.judge(D, false, false, CTRL, &all), Verdict::Fire(0));
        assert_eq!(watcher.judge(D, false, false, CTRL, &all), Verdict::Swallow);
        // Ctrl is let go first. Now it would walk.
        assert_eq!(watcher.judge(D, false, false, 0, &all), Verdict::Swallow);
        // The game is not in front any more.
        assert_eq!(watcher.judge(D, false, false, 0, &[]), Verdict::Swallow);
        assert_eq!(watcher.judge(D, true, false, 0, &[]), Verdict::Swallow);
        assert!(watcher.0.is_empty());
        assert_eq!(watcher.judge(0x45, false, false, ALT, &all), Verdict::Fire(1));
        assert_eq!(watcher.judge(0x74, false, false, 0, &all), Verdict::Fire(2));
    }

    #[test]
    fn everything_else_reaches_the_game() {
        let (mut watcher, all) = (Watcher::default(), hotkeys());
        for held in [0, SHIFT, CTRL | SHIFT, CTRL | ALT] {
            assert_eq!(watcher.judge(D, false, false, held, &all), Verdict::Pass);
            assert_eq!(watcher.judge(D, true, true, held, &all), Verdict::Pass);
        }
        // Walking with D when Ctrl goes down: the game must also see D go up.
        assert_eq!(watcher.judge(D, false, true, CTRL, &all), Verdict::Pass);
        assert_eq!(watcher.judge(D, true, true, CTRL, &all), Verdict::Pass);
        assert_eq!(watcher.judge(0x57, false, false, CTRL, &all), Verdict::Pass);
    }

    /// Goes through typed keys like the hook does. `state`: the modifiers that are down for everyone.
    fn type_keys(keys: &[(VIRTUAL_KEY, bool)], state: &mut u8) -> (u8, u8) {
        let mut tracked = (0, 0);
        for (key, up) in keys {
            let part = modifier(*key);
            if part != 0 {
                tracked = track(part, true, *up, *state & part != 0, tracked.0, tracked.1);
                *state = if *up { *state & !part } else { *state | part };
            }
        }
        tracked
    }

    #[test]
    fn a_typed_command_leaves_no_modifier_behind() {
        let release = [(VK_SHIFT, true), (VK_MENU, true), (VK_CONTROL, true)];
        for text in ["/hideout", "@last ty", "/invite @last", "hello"] {
            for send in [true, false] {
                let keys = crate::chat::script(text, send).1;
                // After F5, D must walk again.
                let mut state = 0;
                assert_eq!(type_keys(&keys, &mut state), (0, 0), "{text}");
                assert_eq!(state, 0);
                // After Ctrl+F5, Ctrl is still held until the user lets go of it.
                let keys = [&release[..], &keys].concat();
                let (lifted, typed) = type_keys(&keys, &mut { CTRL });
                assert_eq!((lifted, typed), (CTRL, 0), "{text}");
                assert_eq!(track(CTRL, false, true, false, lifted, typed), (0, 0));
            }
        }
        // The Ctrl+C of a price check with Alt+E: only Alt is lifted.
        let copy = [(VK_MENU, true), (VK_CONTROL, false), (VK_C, false), (VK_C, true), (VK_CONTROL, true)];
        assert_eq!(type_keys(&copy, &mut { ALT }), (ALT, 0));
    }

    #[test]
    fn watching_starts_and_stops() {
        watch(hotkeys());
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_ne!(THREAD.load(Ordering::Acquire), 0);
        watch(vec![]);
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
