//! Stand-in for the PoE window: copies an item on Ctrl+C / Ctrl+Alt+C and logs every key.
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::core::{w, Result, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::CreateSolidBrush;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const CF_UNICODETEXT: u32 = 13;
const WM_COPY_READY: u32 = WM_APP + 1;

struct Config {
    item: Vec<u16>,
    delay: Duration,
}
static CONFIG: OnceLock<Config> = OnceLock::new();

/// `rest` is a JSON fragment: either empty or `,"key":value...`.
fn log(event: &str, rest: &str) {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let ms = t.as_micros() as f64 / 1000.0;
    println!("{{\"t_ms\":{ms:.3},\"event\":\"{event}\"{rest}}}");
}

fn held(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(vk.0 as i32) < 0 }
}

fn set_clipboard(hwnd: HWND, text: &[u16]) -> Result<()> {
    unsafe {
        // Another process may hold the clipboard for a moment.
        let mut tries = 0;
        while let Err(e) = OpenClipboard(Some(hwnd)) {
            tries += 1;
            if tries == 20 {
                return Err(e);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let result = (|| {
            EmptyClipboard()?;
            let mem = GlobalAlloc(GMEM_MOVEABLE, size_of_val(text))?;
            let ptr = GlobalLock(mem) as *mut u16;
            if ptr.is_null() {
                return Err(windows::core::Error::from_thread());
            }
            ptr.copy_from_nonoverlapping(text.as_ptr(), text.len());
            let _ = GlobalUnlock(mem);
            SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.0)))?;
            Ok(())
        })();
        let _ = CloseClipboard();
        result
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_SETFOCUS => log("focus_gained", ""),
        WM_KILLFOCUS => log("focus_lost", ""),
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => {
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let (ctrl, alt) = (held(VK_CONTROL), held(VK_MENU));
            let vk = wp.0 as u32;
            let repeat = down && lp.0 & (1 << 30) != 0;
            let name = match u8::try_from(vk) {
                Ok(c) if c.is_ascii_uppercase() || c.is_ascii_digit() => (c as char).to_string(),
                _ => format!("0x{vk:02X}"),
            };
            log(
                if down { "key_down" } else { "key_up" },
                &format!(
                    ",\"key\":\"{name}\",\"scan\":{},\"ctrl\":{ctrl},\"alt\":{alt},\"repeat\":{repeat}",
                    (lp.0 >> 16) & 0xFF
                ),
            );
            if down && !repeat && vk == 'C' as u32 && ctrl {
                log("copy", &format!(",\"ctrl\":{ctrl},\"alt\":{alt}"));
                let target = hwnd.0 as isize;
                std::thread::spawn(move || unsafe {
                    std::thread::sleep(CONFIG.get().unwrap().delay);
                    let _ = PostMessageW(Some(HWND(target as _)), WM_COPY_READY, WPARAM(0), LPARAM(0));
                });
            }
            // Swallow Alt combinations so that no system menu opens, but keep Alt+F4.
            if vk == VK_F4.0 as u32 {
                return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
            }
        }
        WM_COPY_READY => match set_clipboard(hwnd, &CONFIG.get().unwrap().item) {
            Ok(()) => log("clipboard_set", ""),
            Err(e) => log("clipboard_error", &format!(",\"code\":\"{:#010X}\"", e.code().0)),
        },
        WM_TIMER => unsafe {
            let _ = DestroyWindow(hwnd);
        },
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

fn usage(why: &str) -> ! {
    eprintln!("{why}\nusage: fake_game --item FILE [--title T] [--seconds N] [--delay-ms N] [--foreground]");
    std::process::exit(2)
}

fn main() -> Result<()> {
    let (mut title, mut item) = ("Path of Exile 2".to_string(), None);
    let (mut seconds, mut delay, mut foreground) = (30u32, 20u64, false);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--foreground" {
            foreground = true;
            continue;
        }
        let v = args.next().unwrap_or_else(|| usage(&format!("bad argument {a}")));
        match a.as_str() {
            "--title" => title = v,
            "--item" => item = Some(v),
            "--seconds" => seconds = v.parse().unwrap_or_else(|_| usage("bad --seconds")),
            "--delay-ms" => delay = v.parse().unwrap_or_else(|_| usage("bad --delay-ms")),
            _ => usage(&format!("unknown argument {a}")),
        }
    }
    let path = item.unwrap_or_else(|| usage("--item is required"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| usage(&format!("{path}: {e}")));
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\n', "\r\n");
    let item = text.encode_utf16().chain([0]).collect();
    let _ = CONFIG.set(Config { item, delay: Duration::from_millis(delay) });

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: CreateSolidBrush(COLORREF(0x0018_1818)),
            lpszClassName: w!("FakePoeWindow"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let mut r = RECT { left: 0, top: 0, right: 1280, bottom: 720 };
        AdjustWindowRect(&mut r, WS_OVERLAPPEDWINDOW, false)?;
        // Not WS_VISIBLE: that would activate the window.
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class.lpszClassName,
            &HSTRING::from(&title),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            r.right - r.left,
            r.bottom - r.top,
            None,
            None,
            Some(instance),
            None,
        )?;
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        log("ready", &format!(",\"pid\":{},\"hwnd\":{}", std::process::id(), hwnd.0 as isize));
        if foreground {
            // Windows may refuse this; the log tells the test whether it worked.
            let _ = SetForegroundWindow(hwnd);
            log("foreground", &format!(",\"ok\":{}", GetForegroundWindow() == hwnd));
        }
        SetTimer(Some(hwnd), 1, seconds.saturating_mul(1000), None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            DispatchMessageW(&msg);
        }
    }
    log("exit", "");
    Ok(())
}
