//! Asks the game to copy the hovered item and waits for the text.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const CF_UNICODETEXT: u32 = 13;
const TIMEOUT: Duration = Duration::from_millis(500);
const POLL: Duration = Duration::from_millis(8);

/// Sends Ctrl+C to the game. Both games copy the detailed text since 3.29.
/// `held` is the key of the hotkey.
pub fn copy_item(held: u16) -> Option<String> {
    let kept = crate::settings::with(|settings| settings.restore_clipboard).then(read_text).flatten();
    let copied = copy(held);
    if let (Some(_), Some(kept)) = (&copied, kept) {
        crate::chat::write_text(crate::platform::control_window(), &kept);
    }
    copied
}

fn copy(held: u16) -> Option<String> {
    let before = unsafe { GetClipboardSequenceNumber() };
    let ctrl_held = unsafe { GetAsyncKeyState(VK_CONTROL.0 as i32) } < 0;

    // The game must not see the rest of the hotkey as still held.
    release(held, &[VK_SHIFT, VK_MENU]);
    if ctrl_held {
        send(&[key(VK_C, false), key(VK_C, true)]);
    } else {
        send(&[key(VK_CONTROL, false), key(VK_C, false), key(VK_C, true)]);
        // The game drops releases that come in the same frame.
        std::thread::sleep(Duration::from_millis(10));
        send(&[key(VK_CONTROL, true)]);
    }

    let start = Instant::now();
    let mut seen = before;
    while start.elapsed() < TIMEOUT {
        std::thread::sleep(POLL);
        let now = unsafe { GetClipboardSequenceNumber() };
        if now == seen {
            continue;
        }
        // A failed read means another program holds the clipboard: try again.
        if let Some(text) = read_text() {
            if item::item_language(&text).is_some() {
                return Some(text);
            }
            seen = now;
        }
    }
    None
}

/// Lets go of a hotkey that the user may still hold, so the game does not see it.
pub fn release(hotkey: u16, modifiers: &[VIRTUAL_KEY]) {
    let mut held = Vec::new();
    if hotkey != 0 {
        held.push(key(VIRTUAL_KEY(hotkey), true));
    }
    for modifier in modifiers {
        if unsafe { GetAsyncKeyState(modifier.0 as i32) } < 0 {
            held.push(key(*modifier, true));
        }
    }
    send(&held);
}

pub fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) } as u16;
    let mut flags = KEYEVENTF_SCANCODE;
    // Without this they are the keys of the number pad.
    if matches!(vk, VK_HOME | VK_DELETE | VK_UP | VK_LEFT | VK_RIGHT | VK_INSERT | VK_END | VK_PRIOR | VK_NEXT) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wScan: scan, dwFlags: flags, ..Default::default() },
        },
    }
}

pub fn send(inputs: &[INPUT]) {
    unsafe {
        SendInput(inputs, size_of::<INPUT>() as i32);
    }
}

pub fn read_text() -> Option<String> {
    unsafe {
        OpenClipboard(None).ok()?;
        let text = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
            let memory = HGLOBAL(handle.0);
            let ptr = GlobalLock(memory) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let units = std::slice::from_raw_parts(ptr, GlobalSize(memory) / 2);
            let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
            let text = String::from_utf16_lossy(&units[..end]);
            let _ = GlobalUnlock(memory);
            Some(text)
        })();
        let _ = CloseClipboard();
        text
    }
}
