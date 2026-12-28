//! Win32 side: finds the game window, owns the hotkeys and the tray icon, and moves the overlay.
//! Everything here runs on one thread with a message loop; other threads talk to it by posting messages.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use core_types::Game;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PWSTR, w};

use crate::settings::{self, COMMANDS, Hotkey, t};

pub const OVERLAY_WIDTH: i32 = 460;

pub enum Event {
    /// The game in front changed. Not sent when focus merely leaves the game.
    GameChanged(Game),
    PriceCheck {
        game: Game,
    },
    Hidden,
}

const WM_TRAY: u32 = WM_APP + 1;
const WM_SHOW_OVERLAY: u32 = WM_APP + 2;
const WM_HIDE_OVERLAY: u32 = WM_APP + 3;
const WM_FOCUS_OVERLAY: u32 = WM_APP + 4;

/// The ids up to here are positions in `Settings::hotkeys`.
const HK_CLOSE: i32 = 60;
const HK_PRICE: i32 = 0;
const HK_TOGGLE: i32 = 1;
const HK_COMMANDS: i32 = 2;
/// Faster commands make the game disconnect with "too many actions".
const COMMAND_PAUSE: Duration = Duration::from_millis(300);

const WM_RESIZE_OVERLAY: u32 = WM_APP + 5;
const WM_HOTKEYS: u32 = WM_APP + 6;

const MENU_AUTO: usize = 1;
const MENU_POE1: usize = 2;
const MENU_POE2: usize = 3;
const MENU_SETTINGS: usize = 4;
const MENU_QUIT: usize = 5;

static OVERLAY: AtomicIsize = AtomicIsize::new(0);
static CONTROL: AtomicIsize = AtomicIsize::new(0);
static OVERLAY_VISIBLE: AtomicBool = AtomicBool::new(false);
static SETTINGS_WANTED: AtomicBool = AtomicBool::new(false);
/// One bit per hotkey that another program already owns.
static TAKEN: AtomicU64 = AtomicU64::new(0);

struct State {
    events: Sender<Event>,
    /// Manual choice from the tray, for when the title is not recognised.
    forced: Option<Game>,
    last_game: Option<Game>,
    active: Option<(Game, HWND)>,
    game_window: Option<HWND>,
    cursor_at_press: POINT,
    last_command: Option<Instant>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn hwnd(raw: &AtomicIsize) -> Option<HWND> {
    match raw.load(Ordering::Acquire) {
        0 => None,
        v => Some(HWND(v as *mut _)),
    }
}

pub fn set_overlay_window(raw: isize) {
    OVERLAY.store(raw, Ordering::Release);
    let window = HWND(raw as *mut _);
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        SetWindowLongPtrW(window, GWL_EXSTYLE, style | (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 as isize);
    }
}

pub fn overlay_visible() -> bool {
    OVERLAY_VISIBLE.load(Ordering::Acquire)
}

/// Whether the tray asked for the settings since the last call.
pub fn take_settings_request() -> bool {
    SETTINGS_WANTED.swap(false, Ordering::AcqRel)
}

/// Whether another program owned this position of `Settings::hotkeys` when the game was last in front.
pub fn hotkey_taken(position: usize) -> bool {
    TAKEN.load(Ordering::Acquire) & 1 << position != 0
}

/// Uses the hotkeys from the settings. Must follow every change, because a removed command shifts the others.
pub fn reload_hotkeys() {
    post(WM_HOTKEYS);
}

fn post(message: u32) {
    if let Some(control) = hwnd(&CONTROL) {
        unsafe {
            let _ = PostMessageW(Some(control), message, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn show_overlay() {
    post(WM_SHOW_OVERLAY);
}

pub fn hide_overlay() {
    post(WM_HIDE_OVERLAY);
}

/// Takes the keyboard from the game, for typing into a field.
pub fn focus_overlay() {
    post(WM_FOCUS_OVERLAY);
}

/// Applies a new window size from the settings.
pub fn resize_overlay() {
    post(WM_RESIZE_OVERLAY);
}

pub fn spawn(events: Sender<Event>) {
    std::thread::Builder::new()
        .name("platform".into())
        .spawn(move || unsafe { run(events) })
        .expect("cannot start the platform thread");
}

unsafe fn run(events: Sender<Event>) {
    unsafe {
        STATE.set(Some(State {
            events,
            forced: None,
            last_game: None,
            active: None,
            game_window: None,
            cursor_at_press: POINT::default(),
            last_command: None,
        }));

        let instance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: w!("UnawakenedControl"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let control = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class.lpszClassName,
            w!("Unawakened control"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
        .expect("cannot create the control window");
        CONTROL.store(control.0 as isize, Ordering::Release);

        let mut tray = tray_data(control);
        let _ = Shell_NotifyIconW(NIM_ADD, &tray);

        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(on_foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        // The hook misses a title that is set after the window comes to the front.
        SetTimer(Some(control), 1, 500, None);
        update_foreground();

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }

        let _ = UnhookWinEvent(hook);
        tray.uFlags = NOTIFY_ICON_DATA_FLAGS(0);
        let _ = Shell_NotifyIconW(NIM_DELETE, &tray);
        std::process::exit(0);
    }
}

unsafe extern "system" fn on_foreground(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    unsafe { update_foreground() }
}

fn window_title(window: HWND) -> String {
    let mut buf = [0u16; 64];
    let len = unsafe { GetWindowTextW(window, &mut buf) };
    String::from_utf16_lossy(&buf[..len as usize])
}

fn is_poe_process(window: HWND) -> bool {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(window, Some(&mut pid));
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        ok.is_ok()
            && String::from_utf16_lossy(&buf[..len as usize])
                .rsplit('\\')
                .next()
                .is_some_and(|name| name.starts_with("PathOfExile"))
    }
}

unsafe fn update_foreground() {
    unsafe {
        let foreground = GetForegroundWindow();
        // Between two windows there is none for a moment.
        if foreground.is_invalid() {
            return;
        }
        let is_overlay = hwnd(&OVERLAY) == Some(foreground);

        STATE.with_borrow_mut(|state| {
            let Some(state) = state.as_mut() else { return };
            let detected = match state.forced {
                Some(game) if is_poe_process(foreground) => Some(game),
                _ => Game::from_window_title(&window_title(foreground)),
            };
            let active = detected.map(|game| (game, foreground));

            if let Some((game, window)) = active {
                state.game_window = Some(window);
                if state.last_game != Some(game) {
                    state.last_game = Some(game);
                    let _ = state.events.send(Event::GameChanged(game));
                }
            }
            if active != state.active {
                state.active = active;
                register_hotkeys(active.is_some());
            }
            if active.is_none() && !is_overlay {
                set_visible(state, false);
            }
        });
    }
}

/// Hotkeys exist only while the game is in front, so other programs keep their keys.
unsafe fn register_hotkeys(on: bool) {
    unsafe {
        let Some(control) = hwnd(&CONTROL) else { return };
        if on {
            let mut taken = 0;
            for (id, hotkey) in settings::with(|settings| settings.hotkeys()).into_iter().enumerate() {
                let Some(Hotkey { ctrl, shift, alt, key }) = hotkey else { continue };
                let mut modifiers = MOD_NOREPEAT;
                for (on, flag) in [(ctrl, MOD_CONTROL), (shift, MOD_SHIFT), (alt, MOD_ALT)] {
                    if on {
                        modifiers |= flag;
                    }
                }
                if RegisterHotKey(Some(control), id as i32, modifiers, key.into()).is_err() {
                    eprintln!("hotkey {id} is already used by another program");
                    taken |= 1 << id;
                }
            }
            TAKEN.store(taken, Ordering::Release);
        } else {
            for id in 0..HK_COMMANDS + COMMANDS as i32 {
                let _ = UnregisterHotKey(Some(control), id);
            }
        }
    }
}

unsafe fn set_visible(state: &State, visible: bool) {
    unsafe {
        let (Some(overlay), Some(control)) = (hwnd(&OVERLAY), hwnd(&CONTROL)) else { return };
        if visible {
            // Without a game only the settings can be opened, from the tray.
            let Some(area) = state.game_window.and_then(client_area).or_else(work_area) else { return };
            let scale = dpi_scale(overlay) * settings::current().zoom as f32 / 100.0;
            let (x, y, width, height) = overlay_rect(area, state.cursor_at_press, scale);
            let _ = SetWindowPos(
                overlay,
                Some(HWND_TOPMOST),
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            // Escape belongs to the overlay only while it is on screen.
            if !OVERLAY_VISIBLE.swap(true, Ordering::AcqRel) {
                let _ = RegisterHotKey(Some(control), HK_CLOSE, MOD_NOREPEAT, VK_ESCAPE.0 as u32);
            }
        } else if OVERLAY_VISIBLE.swap(false, Ordering::AcqRel) {
            let _ = UnregisterHotKey(Some(control), HK_CLOSE);
            set_focusable(overlay, false);
            let _ = ShowWindow(overlay, SW_HIDE);
            let _ = state.events.send(Event::Hidden);
        }
    }
}

/// Opens the default browser through the desktop, so it does not inherit our administrator rights.
pub fn open_page(url: &str) {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    if let Err(error) = std::process::Command::new(format!("{root}\\explorer.exe")).arg(url).spawn() {
        eprintln!("cannot open the browser: {error}");
    }
}

/// Clicks work without focus. Typing needs it, so focus is taken only on request.
unsafe fn set_focusable(overlay: HWND, on: bool) {
    unsafe {
        let style = GetWindowLongPtrW(overlay, GWL_EXSTYLE);
        let flag = WS_EX_NOACTIVATE.0 as isize;
        SetWindowLongPtrW(overlay, GWL_EXSTYLE, if on { style & !flag } else { style | flag });
    }
}

unsafe fn take_focus() {
    unsafe {
        if let Some(overlay) = hwnd(&OVERLAY) {
            set_focusable(overlay, true);
            let _ = SetForegroundWindow(overlay);
        }
    }
}

fn dpi_scale(window: HWND) -> f32 {
    unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(window).max(96) as f32 / 96.0 }
}

fn client_area(window: HWND) -> Option<RECT> {
    unsafe {
        let mut rect = RECT::default();
        GetClientRect(window, &mut rect).ok()?;
        let mut origin = POINT::default();
        ClientToScreen(window, &mut origin).ok().ok()?;
        (rect.right > 0 && rect.bottom > 0).then_some(RECT {
            left: origin.x,
            top: origin.y,
            right: origin.x + rect.right,
            bottom: origin.y + rect.bottom,
        })
    }
}

fn work_area() -> Option<RECT> {
    unsafe {
        let mut rect = RECT::default();
        let out = Some(&raw mut rect as *mut _);
        SystemParametersInfoW(SPI_GETWORKAREA, 0, out, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).ok()?;
        Some(rect)
    }
}

/// Beside the stash when the cursor was on the left half, beside the inventory otherwise.
fn overlay_rect(game: RECT, cursor: POINT, scale: f32) -> (i32, i32, i32, i32) {
    let game_width = game.right - game.left;
    let height = game.bottom - game.top;
    let width = ((OVERLAY_WIDTH as f32 * scale) as i32).min(game_width);
    // The game's side panels are 370 px wide at 800x600.
    let sidebar = height * 370 / 600;
    let x = if cursor.x < game.left + game_width / 2 {
        game.left + sidebar
    } else {
        game.right - sidebar - width
    };
    (x.clamp(game.left, game.right - width), game.top, width, height)
}

unsafe extern "system" fn window_proc(window: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TIMER => update_foreground(),
            WM_HOTKEY => on_hotkey(wparam.0 as i32),
            WM_SHOW_OVERLAY => STATE.with_borrow(|s| {
                if let Some(state) = s && state.active.is_some() {
                    set_visible(state, true);
                }
            }),
            WM_RESIZE_OVERLAY if overlay_visible() => STATE.with_borrow(|s| {
                if let Some(state) = s {
                    set_visible(state, true);
                }
            }),
            WM_HOTKEYS => {
                TAKEN.store(0, Ordering::Release);
                register_hotkeys(false);
                if STATE.with_borrow(|s| s.as_ref().is_some_and(|state| state.active.is_some())) {
                    register_hotkeys(true);
                }
            }
            WM_HIDE_OVERLAY => close_overlay(),
            WM_FOCUS_OVERLAY if overlay_visible() => take_focus(),
            WM_TRAY if matches!(lparam.0 as u32, WM_RBUTTONUP | WM_LBUTTONUP) => tray_menu(window),
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(window, msg, wparam, lparam),
        }
        LRESULT(0)
    }
}

unsafe fn close_overlay() {
    unsafe {
        let overlay_had_focus = hwnd(&OVERLAY) == Some(GetForegroundWindow());
        let game = STATE.with_borrow(|s| {
            let state = s.as_ref()?;
            set_visible(state, false);
            state.game_window
        });
        if let Some(game) = game && overlay_had_focus {
            let _ = SetForegroundWindow(game);
        }
    }
}

unsafe fn open_overlay() {
    unsafe {
        STATE.with_borrow_mut(|s| {
            if let Some(state) = s {
                let _ = GetCursorPos(&mut state.cursor_at_press);
                set_visible(state, true);
            }
        });
        take_focus();
    }
}

fn run_command(position: usize) {
    let ready = STATE.with_borrow_mut(|s| {
        let Some(state) = s else { return false };
        let ready = state.active.is_some() && state.last_command.is_none_or(|last| last.elapsed() > COMMAND_PAUSE);
        if ready {
            state.last_command = Some(Instant::now());
        }
        ready
    });
    let command = settings::with(|settings| settings.commands.get(position).cloned());
    if let (true, Some(command), Some(control)) = (ready, command, hwnd(&CONTROL)) {
        crate::chat::run(&command.text, command.send, command.key.unwrap_or_default().key, control);
    }
}

unsafe fn on_hotkey(id: i32) {
    unsafe {
        match id {
            HK_PRICE => STATE.with_borrow_mut(|s| {
                let Some(state) = s else { return };
                let Some((game, _)) = state.active else { return };
                let _ = GetCursorPos(&mut state.cursor_at_press);
                let _ = state.events.send(Event::PriceCheck { game });
            }),
            HK_CLOSE => close_overlay(),
            HK_TOGGLE => {
                if overlay_visible() {
                    close_overlay();
                    return;
                }
                open_overlay();
            }
            id if id >= HK_COMMANDS => run_command((id - HK_COMMANDS) as usize),
            _ => {}
        }
    }
}

unsafe fn tray_data(control: HWND) -> NOTIFYICONDATAW {
    unsafe {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: control,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
            ..Default::default()
        };
        for (dst, src) in data.szTip.iter_mut().zip("Unawakened PoE Trade (native)\0".encode_utf16()) {
            *dst = src;
        }
        data
    }
}

unsafe fn tray_menu(window: HWND) {
    unsafe {
        let forced = STATE.with_borrow(|s| s.as_ref().and_then(|s| s.forced));
        let Ok(menu) = CreatePopupMenu() else { return };
        let mark = |on| if on { MF_CHECKED } else { MF_UNCHECKED };
        let entries = [
            (MENU_AUTO, t("게임 자동 인식", "Detect the game"), forced.is_none()),
            (MENU_POE1, t("PoE1로 고정", "Always PoE1"), forced == Some(Game::Poe1)),
            (MENU_POE2, t("PoE2로 고정", "Always PoE2"), forced == Some(Game::Poe2)),
            (MENU_SETTINGS, t("설정", "Settings"), false),
            (MENU_QUIT, t("종료", "Quit"), false),
        ];
        for (id, label, checked) in entries {
            let _ = AppendMenuW(menu, MF_STRING | mark(checked), id, &HSTRING::from(label));
        }
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Without this the menu stays open when the user clicks elsewhere.
        let _ = SetForegroundWindow(window);
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, at.x, at.y, None, window, None);
        let _ = DestroyMenu(menu);

        let forced = match picked.0 as usize {
            MENU_AUTO => None,
            MENU_POE1 => Some(Game::Poe1),
            MENU_POE2 => Some(Game::Poe2),
            MENU_SETTINGS => {
                SETTINGS_WANTED.store(true, Ordering::Release);
                open_overlay();
                return;
            }
            MENU_QUIT => {
                let _ = DestroyWindow(window);
                return;
            }
            _ => return,
        };
        STATE.with_borrow_mut(|s| {
            if let Some(state) = s {
                state.forced = forced;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAME: RECT = RECT { left: 100, top: 50, right: 2020, bottom: 1130 };

    #[test]
    fn overlay_sits_beside_the_panel_under_the_cursor() {
        let (left, ..) = overlay_rect(GAME, POINT { x: 200, y: 500 }, 1.0);
        assert_eq!(left, 100 + 666);
        let (right, _, width, height) = overlay_rect(GAME, POINT { x: 1900, y: 500 }, 1.0);
        assert_eq!((right, width, height), (2020 - 666 - 460, 460, 1080));
    }

    #[test]
    fn overlay_stays_inside_a_narrow_game_window() {
        let game = RECT { left: 0, top: 0, right: 800, bottom: 600 };
        let (x, _, width, _) = overlay_rect(game, POINT { x: 10, y: 10 }, 1.5);
        assert!(x >= 0 && x + width <= 800);
    }
}
