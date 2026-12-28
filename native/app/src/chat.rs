//! Types a command into the game's chat, the way a player would: open, paste, send.

use std::time::Duration;

use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

use crate::clipboard::{self, CF_UNICODETEXT};

/// Stands for the player who whispered last.
const LAST: &str = "@last";

/// What to paste, and the keys as (key, released).
fn script(text: &str, send: bool) -> (String, Vec<(VIRTUAL_KEY, bool)>) {
    let mut keys = Vec::new();
    let tap = |keys: &mut Vec<_>, key| keys.extend([(key, false), (key, true)]);
    let with_ctrl = |keys: &mut Vec<_>, key| keys.extend([(VK_CONTROL, false), (key, false), (key, true), (VK_CONTROL, true)]);

    let paste = if let Some(message) = text.strip_prefix(LAST) {
        // The game opens the chat with "@name " already written.
        with_ctrl(&mut keys, VK_RETURN);
        message.trim_start()
    } else if let Some(command) = text.strip_suffix(LAST) {
        with_ctrl(&mut keys, VK_RETURN);
        // Twice, because the first one only focuses the field when a controller is in use.
        tap(&mut keys, VK_HOME);
        tap(&mut keys, VK_HOME);
        // Removes the "@" but keeps the name.
        tap(&mut keys, VK_DELETE);
        command
    } else {
        tap(&mut keys, VK_RETURN);
        // These replace what is in the field; other text would be added to it.
        if !text.starts_with(['#', '%', '@', '$', '&', '/']) {
            with_ctrl(&mut keys, VK_A);
        }
        text
    };
    with_ctrl(&mut keys, VK_V);
    if send {
        tap(&mut keys, VK_RETURN);
        // Puts the channel used before back.
        for key in [VK_RETURN, VK_UP, VK_UP, VK_ESCAPE] {
            tap(&mut keys, key);
        }
    }
    (paste.into(), keys)
}

/// `held` is the key of the hotkey.
pub fn run(text: &str, send: bool, held: u16) {
    let (paste, keys) = script(text.trim(), send);
    type_in(paste, keys, held);
}

/// Shows every item with this name in the open stash.
pub fn search_stash(name: &str, held: u16) {
    let ctrl = |key| [(VK_CONTROL, false), (key, false), (key, true), (VK_CONTROL, true)];
    let keys = [&ctrl(VK_F)[..], &ctrl(VK_V), &[(VK_RETURN, false), (VK_RETURN, true)]].concat();
    // Quotes make the game look for the whole name.
    type_in(format!("\"{name}\""), keys, held);
}

fn type_in(paste: String, keys: Vec<(VIRTUAL_KEY, bool)>, held: u16) {
    if paste.is_empty() {
        return;
    }
    let kept = crate::settings::with(|settings| settings.restore_clipboard).then(clipboard::read_text).flatten();
    // Without our text the paste would send whatever the user copied last.
    if !write_text(crate::platform::control_window(), &paste) {
        eprintln!("the clipboard is busy, so the command was not sent");
        return;
    }
    clipboard::release(held, &[VK_SHIFT, VK_MENU, VK_CONTROL]);
    let inputs: Vec<_> = keys.into_iter().map(|(key, up)| clipboard::key(key, up)).collect();
    clipboard::send(&inputs);
    if let Some(kept) = kept {
        std::thread::spawn(move || {
            // The game must have read our text by then, or it would send this instead.
            std::thread::sleep(Duration::from_millis(250));
            // Unless the user copied something in the meantime.
            if clipboard::read_text().as_deref() == Some(paste.as_str()) {
                write_text(crate::platform::control_window(), &kept);
            }
        });
    }
}

pub fn write_text(owner: HWND, text: &str) -> bool {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    for _ in 0..5 {
        unsafe {
            if OpenClipboard(Some(owner)).is_ok() {
                let written = EmptyClipboard().is_ok()
                    && GlobalAlloc(GMEM_MOVEABLE, size_of_val(units.as_slice())).is_ok_and(|memory| {
                        let target = GlobalLock(memory) as *mut u16;
                        if target.is_null() {
                            return false;
                        }
                        target.copy_from_nonoverlapping(units.as_ptr(), units.len());
                        let _ = GlobalUnlock(memory);
                        // The clipboard owns the memory from here on.
                        SetClipboardData(CF_UNICODETEXT, Some(HANDLE(memory.0))).is_ok()
                    });
                let _ = CloseClipboard();
                return written;
            }
        }
        // Another program has it open for a moment.
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pressed(keys: &[(VIRTUAL_KEY, bool)]) -> Vec<VIRTUAL_KEY> {
        keys.iter().filter(|(_, up)| !up).map(|(key, _)| *key).collect()
    }

    #[test]
    fn types_like_a_player() {
        let after = [VK_RETURN, VK_RETURN, VK_UP, VK_UP, VK_ESCAPE];
        let with = |start: &[VIRTUAL_KEY]| [start, &[VK_CONTROL, VK_V], &after].concat();

        let (paste, keys) = script("/hideout", true);
        assert_eq!((paste.as_str(), pressed(&keys)), ("/hideout", with(&[VK_RETURN])));
        let (paste, keys) = script("@last ty", true);
        assert_eq!((paste.as_str(), pressed(&keys)), ("ty", with(&[VK_CONTROL, VK_RETURN])));
        let (paste, keys) = script("/invite @last", true);
        let start = [VK_CONTROL, VK_RETURN, VK_HOME, VK_HOME, VK_DELETE];
        assert_eq!((paste.as_str(), pressed(&keys)), ("/invite ", with(&start)));
        let (_, keys) = script("hello", false);
        assert_eq!(pressed(&keys), [VK_RETURN, VK_CONTROL, VK_A, VK_CONTROL, VK_V]);
        // Nothing may stay held down.
        for text in ["/hideout", "@last ty", "/invite @last", "hello"] {
            let keys = script(text, true).1;
            for key in pressed(&keys) {
                let count = |up| keys.iter().filter(|entry| **entry == (key, up)).count();
                assert_eq!(count(true), count(false));
            }
        }
    }
}
