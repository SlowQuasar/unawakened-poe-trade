//! Win32 side: finds the game window, owns the hotkeys and the tray icon, and moves the overlay.
//! Everything here runs on one thread with a message loop; other threads talk to it by posting messages.

use std::cell::RefCell;
use std::os::windows::process::CommandExt;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use core_types::Game;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, ClientToScreen, CombineRgn, CreateFontW, CreateRectRgn, CreateSolidBrush,
    DEFAULT_CHARSET, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DeleteObject, DrawTextW, EndPaint, FrameRect, InvalidateRect,
    HRGN, OUT_DEFAULT_PRECIS, PAINTSTRUCT, RGN_OR, SelectObject, SetBkMode, SetTextColor, SetWindowRgn, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR, w};

use crate::settings::{self, Hotkey, TOOLS, Tool, Typed, t};

pub const OVERLAY_WIDTH: i32 = 460;

pub enum Event {
    /// The game in front changed. Not sent when focus merely leaves the game.
    GameChanged(Game),
    PriceCheck {
        game: Game,
        /// The key of the hotkey.
        held: u16,
    },
    /// One of the lookups, for the item under the cursor.
    Tool {
        game: Game,
        tool: Tool,
    },
    Hidden,
}

const WM_TRAY: u32 = WM_APP + 1;
const WM_SHOW_OVERLAY: u32 = WM_APP + 2;
const WM_HIDE_OVERLAY: u32 = WM_APP + 3;
const WM_FOCUS_OVERLAY: u32 = WM_APP + 4;

/// The other ids are positions in `Settings::hotkeys`.
const HK_CLOSE: i32 = 1000;
const HK_PRICE: i32 = 0;
const HK_SETTINGS: i32 = 1;
const HK_TOOLS: i32 = 2;
/// The commands, and after them the saved searches.
const HK_TYPED: i32 = HK_RUNES + 1;
const HK_PINNED: i32 = HK_TOOLS + TOOLS.len() as i32;
const HK_RUNES: i32 = HK_PINNED + 1;
/// Faster commands make the game disconnect with "too many actions".
const COMMAND_PAUSE: Duration = Duration::from_millis(300);

const WM_HOTKEYS: u32 = WM_APP + 5;
/// The wheel turned while Ctrl was held.
const WM_WHEEL: u32 = WM_APP + 6;
/// A saved search was clicked.
const WM_TYPE: u32 = WM_APP + 7;
const WM_BOARD: u32 = WM_APP + 8;
/// Leaves the board for the settings.
const WM_SETTINGS: u32 = WM_APP + 9;
/// `LABELS` has changed.
const WM_LABELS: u32 = WM_APP + 10;
/// `MESSAGE` has changed.
const WM_SAY: u32 = WM_APP + 11;

const TIMER_FOREGROUND: usize = 1;
const TIMER_MOUSE: usize = 2;
/// How far the mouse may move before the price window closes, in logical pixels.
const CLOSE_DISTANCE: f32 = 40.0;

const MENU_AUTO: usize = 1;
const MENU_POE1: usize = 2;
const MENU_POE2: usize = 3;
const MENU_SETTINGS: usize = 4;
const MENU_QUIT: usize = 5;

static OVERLAY: AtomicIsize = AtomicIsize::new(0);
static CONTROL: AtomicIsize = AtomicIsize::new(0);
/// The game window that was in front last.
static GAME: AtomicIsize = AtomicIsize::new(0);
static OVERLAY_VISIBLE: AtomicBool = AtomicBool::new(false);
/// The window covers the game and shows the menu and the lists, see board.rs, instead of prices.
static BOARD: AtomicBool = AtomicBool::new(false);
/// The parts of the window that can be seen, in its pixels. None: not known.
static SHAPE: Mutex<Option<Vec<[i32; 4]>>> = Mutex::new(None);
/// Hotkeys that another program already owns.
static TAKEN: Mutex<Vec<Hotkey>> = Mutex::new(Vec::new());
/// What is shown over the game besides the overlay.
static LABELS: Mutex<Option<Labels>> = Mutex::new(None);
/// What the notice says. None: that the program runs.
static MESSAGE: Mutex<Option<String>> = Mutex::new(None);

/// A picture over the game that the mouse goes through.
pub struct Labels {
    /// 0x00RRGGBB.
    pub pixels: Vec<u32>,
    pub width: i32,
    pub height: i32,
    /// On the screen.
    pub x: i32,
    pub y: i32,
    /// The parts of it that can be seen.
    pub parts: Vec<[i32; 4]>,
}

struct State {
    events: Sender<Event>,
    /// Manual choice from the tray, for when the title is not recognised.
    forced: Option<Game>,
    last_game: Option<Game>,
    active: Option<(Game, HWND)>,
    game_window: Option<HWND>,
    cursor_at_press: POINT,
    last_command: Option<Instant>,
    /// Watches the mouse wheel while the game is in front.
    wheel: Option<HHOOK>,
    /// The price window closes by itself. True once the mouse was inside.
    follow: Option<bool>,
    /// The left mouse button was down at the last look.
    button_down: bool,
    /// Tints the game behind the board. A click on it goes back to the game.
    tint: Option<HWND>,
    /// Says for a moment that the program runs.
    notice: Option<HWND>,
    labels: Option<HWND>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    /// The ids of the hotkeys in use.
    static REGISTERED: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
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

pub fn showing_board() -> bool {
    BOARD.load(Ordering::Acquire)
}

/// Shows the menu and the lists over the game and takes the keyboard from it.
pub fn open_board() {
    post(WM_BOARD);
}

/// Closes the board without going back to the game first. `searches`: which page to open.
pub fn open_settings(searches: bool) {
    if let Some(control) = hwnd(&CONTROL) {
        unsafe {
            let _ = PostMessageW(Some(control), WM_SETTINGS, WPARAM(searches as usize), LPARAM(0));
        }
    }
}

/// Cuts the window down to these parts, so that the game is visible and can be clicked around them.
pub fn shape_board(parts: Vec<[i32; 4]>) {
    let Some(overlay) = hwnd(&OVERLAY).filter(|_| showing_board()) else { return };
    if SHAPE.lock().unwrap().as_ref() == Some(&parts) {
        return;
    }
    unsafe {
        // The system owns the region from here on.
        SetWindowRgn(overlay, Some(region(&parts)), true);
    }
    *SHAPE.lock().unwrap() = Some(parts);
}

/// Closes the list and types one of its searches, numbered through all lists.
pub fn search_stash(position: usize) {
    if let Some(control) = hwnd(&CONTROL) {
        unsafe {
            let _ = PostMessageW(Some(control), WM_TYPE, WPARAM(position), LPARAM(0));
        }
    }
}

/// Whether another program owned this key when the game was last in front.
pub fn hotkey_taken(key: Hotkey) -> bool {
    TAKEN.lock().unwrap().contains(&key)
}

/// Uses the hotkeys from the settings. Must follow every change, because a removed command shifts the others.
pub fn reload_hotkeys() {
    post(WM_HOTKEYS);
}

/// As if the system had reported it.
pub fn press_hotkey(id: i32) {
    if let Some(control) = hwnd(&CONTROL) {
        unsafe {
            let _ = PostMessageW(Some(control), WM_HOTKEY, WPARAM(id as usize), LPARAM(0));
        }
    }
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

/// Goes back to the game. Only works while one of our windows is in front.
pub fn focus_game() {
    if let Some(game) = hwnd(&GAME) {
        unsafe {
            let _ = bring_to_front(game);
        }
    }
}

/// The icon of the program file, see build.rs.
fn own_icon() -> HICON {
    unsafe {
        let module = GetModuleHandleW(None).unwrap_or_default();
        LoadIconW(Some(module.into()), PCWSTR(1 as _)).or_else(|_| LoadIconW(None, IDI_APPLICATION)).unwrap_or_default()
    }
}

/// Owns the text we put on the clipboard.
pub fn control_window() -> HWND {
    hwnd(&CONTROL).unwrap_or_default()
}

/// Where the game was last. None: it is closed or minimized.
pub fn game_area() -> Option<RECT> {
    hwnd(&GAME).and_then(client_area)
}

/// Where the left mouse button is held down on the game, and not on one of our windows over it.
pub fn game_pressed() -> Option<POINT> {
    unsafe {
        if GetAsyncKeyState(VK_LBUTTON.0 as i32) >= 0 {
            return None;
        }
        let mut at = POINT::default();
        GetCursorPos(&mut at).ok()?;
        (GetAncestor(WindowFromPoint(at), GA_ROOT) == hwnd(&GAME)?).then_some(at)
    }
}

/// Shows them while the game is in front, or takes them away.
pub fn show_labels(labels: Option<Labels>) {
    *LABELS.lock().unwrap() = labels;
    post(WM_LABELS);
}

/// Says something over the game for a moment.
pub fn say(message: &str) {
    *MESSAGE.lock().unwrap() = Some(message.into());
    post(WM_SAY);
}

/// Ends the whole program the way the tray does.
pub fn quit() {
    post(WM_CLOSE);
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
            wheel: None,
            follow: None,
            button_down: false,
            tint: None,
            notice: None,
            labels: None,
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
        STATE.with_borrow_mut(|s| s.as_mut().map(|state| (state.tint, state.notice, state.labels) = (create_tint(instance), create_notice(instance), create_labels(instance))));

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
        SetTimer(Some(control), TIMER_FOREGROUND, 500, None);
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

/// The background of the Electron version: rgba(129, 139, 149, 0.15).
unsafe fn create_tint(instance: HINSTANCE) -> Option<HWND> {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(tint_proc),
            hInstance: instance,
            lpszClassName: w!("UnawakenedTint"),
            hbrBackground: CreateSolidBrush(COLORREF(0x95_8B_81)),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&class);
        let style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
        let tint = CreateWindowExW(style, class.lpszClassName, None, WS_POPUP, 0, 0, 0, 0, None, None, Some(instance), None).ok()?;
        SetLayeredWindowAttributes(tint, COLORREF(0), 38, LWA_ALPHA).ok()?;
        Some(tint)
    }
}

unsafe extern "system" fn tint_proc(window: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_LBUTTONUP {
            close_overlay();
            return LRESULT(0);
        }
        DefWindowProcW(window, msg, wparam, lparam)
    }
}

const NOTICE_TIME: u32 = 2500;

/// The mouse goes through it to the game.
unsafe fn create_notice(instance: HINSTANCE) -> Option<HWND> {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(notice_proc),
            hInstance: instance,
            lpszClassName: w!("UnawakenedNotice"),
            hbrBackground: CreateSolidBrush(COLORREF(0x48_37_2D)),
            ..Default::default()
        };
        RegisterClassW(&class);
        let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
        let notice = CreateWindowExW(style, class.lpszClassName, None, WS_POPUP, 0, 0, 0, 0, None, None, Some(instance), None).ok()?;
        SetLayeredWindowAttributes(notice, COLORREF(0), 240, LWA_ALPHA).ok()?;
        Some(notice)
    }
}

unsafe fn create_labels(instance: HINSTANCE) -> Option<HWND> {
    unsafe {
        let class = WNDCLASSW { lpfnWndProc: Some(labels_proc), hInstance: instance, lpszClassName: w!("UnawakenedLabels"), ..Default::default() };
        RegisterClassW(&class);
        let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
        let labels = CreateWindowExW(style, class.lpszClassName, None, WS_POPUP, 0, 0, 0, 0, None, None, Some(instance), None).ok()?;
        SetLayeredWindowAttributes(labels, COLORREF(0), 245, LWA_ALPHA).ok()?;
        Some(labels)
    }
}

unsafe fn place_labels(state: &State) {
    unsafe {
        let Some(window) = state.labels else { return };
        // The window may be drawn at once, which needs the labels as well.
        let place = |labels: &Labels| (labels.x, labels.y, labels.width, labels.height, region(&labels.parts));
        let place = if state.active.is_some() { LABELS.lock().unwrap().as_ref().map(place) } else { None };
        let Some((x, y, width, height, parts)) = place else {
            let _ = ShowWindow(window, SW_HIDE);
            return;
        };
        SetWindowRgn(window, Some(parts), false);
        let _ = SetWindowPos(window, Some(HWND_TOPMOST), x, y, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = InvalidateRect(Some(window), None, false);
    }
}

unsafe extern "system" fn labels_proc(window: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if msg != WM_PAINT {
            return DefWindowProcW(window, msg, wparam, lparam);
        }
        let mut paint = PAINTSTRUCT::default();
        let dc = BeginPaint(window, &mut paint);
        if let Some(labels) = &*LABELS.lock().unwrap() {
            crate::window::put_pixels(dc, &labels.pixels, labels.width, labels.height);
        }
        let _ = EndPaint(window, &paint);
        LRESULT(0)
    }
}

/// Belongs to the caller until a window gets it.
unsafe fn region(parts: &[[i32; 4]]) -> HRGN {
    unsafe {
        let whole = CreateRectRgn(0, 0, 0, 0);
        for [left, top, right, bottom] in parts {
            let part = CreateRectRgn(*left, *top, *right, *bottom);
            CombineRgn(Some(whole), Some(whole), Some(part), RGN_OR);
            let _ = DeleteObject(part.into());
        }
        whole
    }
}

/// Where the Electron version had it: in the middle, a fifth above the lower edge.
fn notice_rect(game: RECT, scale: f32) -> (i32, i32, i32, i32) {
    let (width, height) = ((340.0 * scale) as i32, (64.0 * scale) as i32);
    let width = width.min(game.right - game.left);
    let bottom = game.bottom - (game.bottom - game.top) / 5;
    ((game.left + game.right - width) / 2, bottom - height, width, height)
}

unsafe fn show_notice(state: &State, game: HWND) {
    unsafe {
        let (Some(notice), Some(area)) = (state.notice, client_area(game)) else { return };
        // First to the right screen, whose scale counts.
        let _ = SetWindowPos(notice, None, area.left, area.top, 0, 0, SWP_NOACTIVATE | SWP_NOZORDER);
        let (x, y, width, height) = notice_rect(area, notice_scale(notice));
        let _ = SetWindowPos(notice, Some(HWND_TOPMOST), x, y, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = InvalidateRect(Some(notice), None, true);
        SetTimer(Some(notice), 1, NOTICE_TIME, None);
    }
}

fn notice_scale(notice: HWND) -> f32 {
    dpi_scale(notice) * settings::current().zoom as f32 / 100.0
}

unsafe extern "system" fn notice_proc(window: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TIMER => {
                let _ = KillTimer(Some(window), 1);
                let _ = ShowWindow(window, SW_HIDE);
                // Said once; the next game window only hears that the program runs.
                if MESSAGE.lock().unwrap().is_none() {
                    crate::update::UPDATED.store(false, Ordering::Release);
                }
            }
            WM_PAINT => paint_notice(window),
            _ => return DefWindowProcW(window, msg, wparam, lparam),
        }
        LRESULT(0)
    }
}

unsafe fn paint_notice(window: HWND) {
    unsafe {
        let mut paint = PAINTSTRUCT::default();
        let dc = BeginPaint(window, &mut paint);
        let scale = notice_scale(window);
        let size = |value: f32| (value * scale) as i32;
        let mut area = RECT::default();
        let _ = GetClientRect(window, &mut area);
        let edge = CreateSolidBrush(COLORREF(0x68_55_4A));
        FrameRect(dc, &area, edge);
        let _ = DeleteObject(edge.into());
        let icon = size(36.0);
        if let Ok(image) = LoadImageW(GetModuleHandleW(None).ok().map(Into::into), PCWSTR(1 as _), IMAGE_ICON, icon, icon, LR_DEFAULTCOLOR) {
            let _ = DrawIconEx(dc, size(14.0), size(14.0), HICON(image.0), icon, icon, 0, None, DI_NORMAL);
            let _ = DestroyIcon(HICON(image.0));
        }
        SetBkMode(dc, TRANSPARENT);
        let message = MESSAGE.lock().unwrap().clone();
        let text = match crate::update::UPDATED.load(Ordering::Acquire) {
            _ if message.is_some() => message.as_deref().unwrap_or_default(),
            true => t("새 버전을 적용했습니다. 실행 중입니다.", "The new version is ready and running."),
            false => t("적용되었습니다. 실행 중입니다.", "Ready and running."),
        };
        let title = format!("Unawakened PoE Trade {}", crate::update::VERSION);
        for (text, top, height, weight, color) in [(title.as_str(), 11.0, 16.0, 700, 0xFC_FA_F7), (text, 34.0, 14.0, 400, 0xE0_D5_CB)] {
            let font = CreateFontW(-size(height), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Malgun Gothic"));
            let before = SelectObject(dc, font.into());
            SetTextColor(dc, COLORREF(color));
            let mut line = RECT { left: size(62.0), top: size(top), right: area.right - size(8.0), bottom: area.bottom };
            DrawTextW(dc, &mut text.encode_utf16().collect::<Vec<_>>(), &mut line, DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
            SelectObject(dc, before);
            let _ = DeleteObject(font.into());
        }
        let _ = EndPaint(window, &paint);
    }
}

/// On a desktop that is not shown, no window is ever in front. Development builds can be tried there:
/// with this variable set, the window we last put in front counts, and at first the game.
#[cfg(debug_assertions)]
static PRETENDED: std::sync::LazyLock<Option<AtomicIsize>> =
    std::sync::LazyLock::new(|| std::env::var_os("UNAWAKENED_HIDDEN_DESKTOP").map(|_| AtomicIsize::new(0)));

/// Nothing is drawn there either, so the game window has to draw itself: into `dc`, with `corner` at 0, 0.
#[cfg(debug_assertions)]
pub fn print_game(dc: windows::Win32::Graphics::Gdi::HDC, corner: [i32; 2]) -> bool {
    use windows::Win32::Graphics::Gdi::{BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, GetDC, ReleaseDC, SRCCOPY};
    windows::core::link!("user32.dll" "system" fn PrintWindow(window: HWND, dc: windows::Win32::Graphics::Gdi::HDC, flags: u32) -> BOOL);
    let (Some(game), Some(area)) = (hwnd(&GAME).filter(|_| PRETENDED.is_some()), game_area()) else { return false };
    unsafe {
        let screen = GetDC(None);
        let whole = CreateCompatibleDC(Some(screen));
        let (width, height) = (area.right - area.left, area.bottom - area.top);
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let before = SelectObject(whole, bitmap.into());
        // 1: without the title and the borders.
        let _ = PrintWindow(game, whole, 1);
        let _ = BitBlt(dc, 0, 0, width, height, Some(whole), corner[0], corner[1], SRCCOPY);
        SelectObject(whole, before);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(whole);
        ReleaseDC(None, screen);
    }
    true
}

unsafe fn front() -> HWND {
    unsafe {
        #[cfg(debug_assertions)]
        if let Some(pretended) = &*PRETENDED {
            let game = || FindWindowW(None, w!("Path of Exile")).or_else(|_| FindWindowW(None, w!("Path of Exile 2"))).unwrap_or_default();
            return hwnd(pretended).unwrap_or_else(game);
        }
        GetForegroundWindow()
    }
}

unsafe fn bring_to_front(window: HWND) -> BOOL {
    #[cfg(debug_assertions)]
    if let Some(pretended) = &*PRETENDED {
        pretended.store(window.0 as isize, Ordering::Release);
    }
    unsafe { SetForegroundWindow(window) }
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
        let foreground = front();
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
                if state.game_window != Some(window) && settings::with(|settings| settings.ready_notice) {
                    *MESSAGE.lock().unwrap() = None;
                    show_notice(state, window);
                }
                state.game_window = Some(window);
                GAME.store(window.0 as isize, Ordering::Release);
                if state.last_game != Some(game) {
                    state.last_game = Some(game);
                    let _ = state.events.send(Event::GameChanged(game));
                }
            }
            if active != state.active {
                // The player clicked the game or went back to it.
                if active.is_some() && showing_board() {
                    set_visible(state, false);
                }
                state.active = active;
                register_hotkeys(active.is_some());
                watch_wheel(state);
                if active.is_none() {
                    place_labels(state);
                    crate::expedition::send(crate::expedition::Message::Left);
                }
            }
            if active.is_none() && !is_overlay {
                set_visible(state, false);
                if let Some(notice) = state.notice {
                    let _ = ShowWindow(notice, SW_HIDE);
                }
            }
        });
    }
}

/// Hotkeys exist only while the game is in front, so other programs keep their keys.
unsafe fn register_hotkeys(on: bool) {
    unsafe {
        let Some(control) = hwnd(&CONTROL) else { return };
        if on {
            let (mut taken, mut watched) = (Vec::new(), Vec::new());
            for (id, hotkey) in settings::with(|settings| settings.working_hotkeys()).into_iter().enumerate() {
                let Some(hotkey @ Hotkey { ctrl, shift, alt, key }) = hotkey else { continue };
                let mut modifiers = MOD_NOREPEAT;
                for (on, flag) in [(ctrl, MOD_CONTROL), (shift, MOD_SHIFT), (alt, MOD_ALT)] {
                    if on {
                        modifiers |= flag;
                    }
                }
                if RegisterHotKey(Some(control), id as i32, modifiers, key.into()).is_err() {
                    eprintln!("hotkey {id} is already used by another program");
                    taken.push(hotkey);
                } else {
                    REGISTERED.with_borrow_mut(|ids| ids.push(id as i32));
                    // Only a registered hotkey may take the keyboard from the game, which the board needs.
                    if id as i32 != HK_SETTINGS {
                        watched.push((id as i32, hotkey));
                    }
                }
            }
            *TAKEN.lock().unwrap() = taken;
            // They stay registered as well, in case the system skips the hook.
            crate::keys::watch(watched);
        } else {
            crate::keys::watch(Vec::new());
            for id in REGISTERED.take() {
                let _ = UnregisterHotKey(Some(control), id);
            }
        }
    }
}

/// Installed only while it is of use, because the system asks it about every mouse movement.
unsafe fn watch_wheel(state: &mut State) {
    let on = state.active.is_some() && settings::with(|settings| settings.stash_scroll);
    unsafe {
        if on && state.wheel.is_none() {
            state.wheel = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), None, 0).ok();
        } else if !on && let Some(hook) = state.wheel.take() {
            let _ = UnhookWindowsHookEx(hook);
        }
    }
}

unsafe extern "system" fn on_mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 && wparam.0 as u32 == WM_MOUSEWHEEL && GetAsyncKeyState(VK_CONTROL.0 as i32) < 0 {
            let event = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            let down = ((event.mouseData >> 16) as i16) < 0;
            // Nothing slow may happen in here, or the mouse stutters.
            if let Some(control) = hwnd(&CONTROL) {
                let at = LPARAM((event.pt.y as isize) << 32 | event.pt.x as u32 as isize);
                let _ = PostMessageW(Some(control), WM_WHEEL, WPARAM(down as usize), at);
            }
        }
        CallNextHookEx(None, code, wparam, lparam)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Follow {
    Wait,
    /// The mouse is inside, so leaving closes the window.
    Entered,
    Close,
    /// The window is in use and stays until Escape or a click beside it.
    Keep,
}

/// The rules of the Electron version, but a click beside the window closes it and also reaches the game.
/// `entered`: see `State::follow`.
fn follow(entered: Option<bool>, held: bool, inside: bool, far: bool, clicked: bool) -> Follow {
    if clicked {
        return if inside { Follow::Keep } else { Follow::Close };
    }
    let Some(entered) = entered else { return Follow::Keep };
    match () {
        _ if !entered && !held => if far { Follow::Close } else { Follow::Wait },
        _ if inside => Follow::Entered,
        _ if entered => Follow::Close,
        _ => Follow::Wait,
    }
}

unsafe fn follow_mouse() {
    unsafe {
        let stop = || {
            let _ = KillTimer(hwnd(&CONTROL), TIMER_MOUSE);
        };
        let state = STATE.with_borrow(|s| s.as_ref().map(|state| (state.follow, state.button_down, state.cursor_at_press)));
        let (Some((entered, was_down, from)), Some(overlay)) = (state, hwnd(&OVERLAY)) else { return stop() };
        if !overlay_visible() || showing_board() {
            return stop();
        }
        let (mut at, mut area) = (POINT::default(), RECT::default());
        if GetCursorPos(&mut at).is_err() || GetWindowRect(overlay, &mut area).is_err() {
            return;
        }
        let held = crate::keys::holds(&settings::with(|settings| settings.price_key));
        let inside = (area.left..area.right).contains(&at.x) && (area.top..area.bottom).contains(&at.y);
        let far = ((at.x - from.x) as f32).hypot((at.y - from.y) as f32) > CLOSE_DISTANCE * dpi_scale(overlay);
        // Also counts a click that was over between two looks, but not a button that is held while dragging.
        let button = GetAsyncKeyState(VK_LBUTTON.0 as i32);
        let clicked = button & 1 != 0 || button < 0 && !was_down;
        STATE.with_borrow_mut(|s| s.as_mut().map(|state| state.button_down = button < 0));
        let next = follow(entered, held, inside, far, clicked);
        let set = |follow| STATE.with_borrow_mut(|s| s.as_mut().map(|state| state.follow = follow));
        match next {
            Follow::Wait => {}
            Follow::Entered => _ = set(Some(true)),
            Follow::Keep => _ = set(None),
            Follow::Close => {
                stop();
                close_overlay();
            }
        }
    }
}

/// The game itself changes the tab when the cursor is over the stash.
fn over_stash(game: RECT, at: POINT) -> bool {
    let height = game.bottom - game.top;
    let inside = game.top + height * 154 / 1600..game.top + height * 1192 / 1600;
    at.x >= game.left && at.x <= game.left + height * 370 / 600 && inside.contains(&at.y)
}

unsafe fn change_tab(down: bool, at: POINT) {
    let game = STATE.with_borrow(|s| s.as_ref().filter(|state| state.active.is_some())?.game_window);
    let Some(area) = game.and_then(client_area) else { return };
    let inside = |area: &RECT| (area.left..area.right).contains(&at.x) && (area.top..area.bottom).contains(&at.y);
    let mut own = RECT::default();
    let over_us = overlay_visible()
        && hwnd(&OVERLAY).is_some_and(|overlay| unsafe { GetWindowRect(overlay, &mut own) }.is_ok() && inside(&own));
    if inside(&area) && !over_us && !over_stash(area, at) {
        let arrow = if down { VK_RIGHT } else { VK_LEFT };
        crate::clipboard::send(&[crate::clipboard::key(arrow, false), crate::clipboard::key(arrow, true)]);
    }
}

unsafe fn set_visible(state: &State, visible: bool) {
    unsafe {
        let (Some(overlay), Some(control)) = (hwnd(&OVERLAY), hwnd(&CONTROL)) else { return };
        if visible {
            let Some(area) = state.game_window.and_then(client_area) else { return };
            let scale = dpi_scale(overlay) * settings::current().zoom as f32 / 100.0;
            let board = showing_board();
            let (x, y, width, height) = if board {
                (area.left, area.top, area.right - area.left, area.bottom - area.top)
            } else {
                overlay_rect(area, state.cursor_at_press, scale)
            };
            // Nothing of the board can be seen until it is drawn; prices fill their window.
            SetWindowRgn(overlay, board.then(|| CreateRectRgn(0, 0, 0, 0)), false);
            *SHAPE.lock().unwrap() = None;
            let _ = SetWindowPos(
                overlay,
                Some(HWND_TOPMOST),
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            if !board {
                // Windows does not take a shape away from a hidden window, so again now that it is shown.
                SetWindowRgn(overlay, None, false);
            }
            // The size may be the same as before while the content is not.
            crate::window::redraw_overlay();
            if let Some(tint) = state.tint {
                if board {
                    // Right behind the overlay.
                    let _ = SetWindowPos(tint, Some(overlay), x, y, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                } else {
                    let _ = ShowWindow(tint, SW_HIDE);
                }
            }
            // Escape belongs to the overlay only while it is on screen.
            if !OVERLAY_VISIBLE.swap(true, Ordering::AcqRel) {
                let _ = RegisterHotKey(Some(control), HK_CLOSE, MOD_NOREPEAT, VK_ESCAPE.0 as u32);
            }
        } else if OVERLAY_VISIBLE.swap(false, Ordering::AcqRel) {
            let _ = UnregisterHotKey(Some(control), HK_CLOSE);
            set_focusable(overlay, false);
            let _ = ShowWindow(overlay, SW_HIDE);
            if let Some(tint) = state.tint {
                let _ = ShowWindow(tint, SW_HIDE);
            }
            let _ = state.events.send(Event::Hidden);
        }
    }
}

/// Browsers are started with addresses of at most about this much.
pub const LONGEST_ADDRESS: usize = 2000;
/// explorer.exe silently cuts off the rest of a longer address.
const LONGEST_FOR_EXPLORER: usize = 259;

fn redirect(url: &str) -> String {
    // Our addresses are encoded and have none of these, so nothing can end the string early.
    let url: String = url.chars().filter(|c| !matches!(c, '"' | '\\' | '<' | '>' | '\n' | '\r')).collect();
    format!("<!doctype html><meta charset=\"utf-8\"><title>Unawakened PoE Trade</title><script>location.replace(\"{url}\")</script>")
}

/// Asks the desktop, which has no administrator rights, to open something.
fn open_from_desktop(target: &str) -> windows::core::Result<()> {
    use windows::Win32::System::Com::*;
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::{BSTR, Interface};
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        // The interfaces must be gone before COM is closed.
        let opened = (|| {
            let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
            let (nothing, mut window) = (VARIANT::default(), 0);
            let desktop = windows.FindWindowSW(&nothing, &nothing, SWC_DESKTOP, &mut window, SWFO_NEEDDISPATCH)?;
            let browser: IShellBrowser = desktop.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
            let view: IDispatch = browser.QueryActiveShellView()?.GetItemObject(SVGIO_BACKGROUND)?;
            let shell: IShellDispatch2 = view.cast::<IShellFolderViewDual>()?.Application()?.cast()?;
            shell.ShellExecute(&BSTR::from(target), &nothing, &nothing, &nothing, &VARIANT::from(SW_SHOWNORMAL.0))
        })();
        CoUninitialize();
        opened
    }
}

/// Opens the default browser through the desktop, so it does not inherit our administrator rights.
pub fn open_page(url: &str) {
    let url = url.to_owned();
    // COM wants a thread of its own, and the desktop may take a moment.
    std::thread::spawn(move || {
        if url.len() <= LONGEST_ADDRESS {
            match open_from_desktop(&url) {
                Ok(()) => return,
                Err(error) => eprintln!("the desktop did not open the page: {error}"),
            }
        }
        open_with_explorer(&url);
    });
}

fn open_with_explorer(url: &str) {
    // A small page in between has no limit.
    let file = (url.len() > LONGEST_FOR_EXPLORER).then(|| std::env::temp_dir().join("unawakened-poe-trade.html"));
    if let Some(file) = &file
        && let Err(error) = std::fs::write(file, redirect(url))
    {
        eprintln!("cannot write the page: {error}");
        return;
    }
    let target = file.map_or(url.to_owned(), |file| file.display().to_string()).replace('"', "");
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    // Without the quotation marks it does not take an address with a "=".
    if let Err(error) = std::process::Command::new(format!("{root}\\explorer.exe")).raw_arg(format!("\"{target}\"")).spawn() {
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
            let _ = bring_to_front(overlay);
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
            WM_TIMER if wparam.0 == TIMER_MOUSE => follow_mouse(),
            WM_TIMER => update_foreground(),
            WM_HOTKEY => on_hotkey(wparam.0 as i32),
            WM_SHOW_OVERLAY => STATE.with_borrow_mut(|s| {
                // An item pasted into the board is looked up while the game is not in front.
                if let Some(state) = s && (state.active.is_some() || overlay_visible()) {
                    BOARD.store(false, Ordering::Release);
                    set_visible(state, true);
                    // Forgets clicks from before.
                    state.button_down = GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0;
                    SetTimer(Some(window), TIMER_MOUSE, 30, None);
                }
            }),
            WM_HOTKEYS => {
                register_hotkeys(false);
                STATE.with_borrow_mut(|s| s.as_mut().map(|state| watch_wheel(state)));
                if STATE.with_borrow(|s| s.as_ref().is_some_and(|state| state.active.is_some())) {
                    register_hotkeys(true);
                }
            }
            WM_WHEEL => change_tab(wparam.0 != 0, POINT { x: lparam.0 as i32, y: (lparam.0 >> 32) as i32 }),
            WM_TYPE => {
                close_overlay();
                wait_for_game();
                run_typed(settings::with(|settings| settings.commands.len()) + wparam.0);
            }
            WM_BOARD => show_board(),
            WM_LABELS => STATE.with_borrow(|s| s.as_ref().map(|state| place_labels(state)).unwrap_or_default()),
            WM_SAY => STATE.with_borrow(|s| {
                if let Some(state) = s && let Some((_, game)) = state.active {
                    show_notice(state, game);
                }
            }),
            WM_SETTINGS => {
                STATE.with_borrow(|s| s.as_ref().map(|state| set_visible(state, false)));
                crate::window::open_settings(true, wparam.0 != 0);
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
        let overlay_had_focus = hwnd(&OVERLAY) == Some(front());
        let game = STATE.with_borrow(|s| {
            let state = s.as_ref()?;
            set_visible(state, false);
            state.game_window
        });
        if let Some(game) = game && overlay_had_focus {
            let _ = bring_to_front(game);
        }
    }
}

unsafe fn show_board() {
    unsafe {
        STATE.with_borrow_mut(|s| {
            let Some(state) = s else { return };
            // Decides on which side a pasted item is shown.
            let _ = GetCursorPos(&mut state.cursor_at_press);
            state.follow = None;
            BOARD.store(true, Ordering::Release);
            set_visible(state, true);
        });
        if overlay_visible() {
            take_focus();
        }
    }
}

/// Keys go to the window in front, and the game needs a moment to get there.
unsafe fn wait_for_game() {
    for _ in 0..20 {
        unsafe { update_foreground() };
        if STATE.with_borrow(|s| s.as_ref().is_some_and(|state| state.active.is_some())) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn run_typed(position: usize) {
    let ready = STATE.with_borrow_mut(|s| {
        let Some(state) = s else { return false };
        let ready = state.active.is_some() && state.last_command.is_none_or(|last| last.elapsed() > COMMAND_PAUSE);
        if ready {
            state.last_command = Some(Instant::now());
        }
        ready
    });
    if !ready {
        return;
    }
    match settings::with(|settings| settings.typed(position)) {
        Some(Typed::Chat(command)) => crate::chat::run(&command.text, command.send, command.key.unwrap_or_default().key),
        Some(Typed::Stash(search)) => crate::chat::search_stash(&search.text, search.key.unwrap_or_default().key),
        None => {}
    }
}

unsafe fn on_hotkey(id: i32) {
    unsafe {
        match id {
            HK_PRICE | HK_PINNED => STATE.with_borrow_mut(|s| {
                let Some(state) = s else { return };
                let Some((game, _)) = state.active else { return };
                let _ = GetCursorPos(&mut state.cursor_at_press);
                let (auto_close, held) = settings::with(|settings| {
                    let key = if id == HK_PINNED { settings.pinned_key.unwrap_or_default() } else { settings.price_key };
                    (settings.auto_close, key.key)
                });
                state.follow = (auto_close && id == HK_PRICE).then_some(false);
                let _ = state.events.send(Event::PriceCheck { game, held });
            }),
            HK_CLOSE => close_overlay(),
            // Settings that are still open come first, like in the Electron version.
            HK_SETTINGS if crate::window::settings_open() => crate::window::open_settings(true, false),
            HK_SETTINGS if overlay_visible() && showing_board() => close_overlay(),
            HK_SETTINGS => show_board(),
            HK_RUNES => {
                let game = STATE.with_borrow(|s| s.as_ref()?.active.map(|(game, _)| game));
                if let Some(game) = game {
                    crate::expedition::send(crate::expedition::Message::Press(game));
                }
            }
            id if (HK_TOOLS..HK_PINNED).contains(&id) => STATE.with_borrow(|s| {
                let Some(state) = s else { return };
                let Some((game, _)) = state.active else { return };
                let _ = state.events.send(Event::Tool { game, tool: TOOLS[(id - HK_TOOLS) as usize] });
            }),
            id if id >= HK_TYPED => run_typed((id - HK_TYPED) as usize),
            _ => {}
        }
    }
}

fn tray_data(control: HWND) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: control,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: own_icon(),
        ..Default::default()
    };
    for (dst, src) in data.szTip.iter_mut().zip("Unawakened PoE Trade (native)\0".encode_utf16()) {
        *dst = src;
    }
    data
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
        let _ = bring_to_front(window);
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, at.x, at.y, None, window, None);
        let _ = DestroyMenu(menu);

        let forced = match picked.0 as usize {
            MENU_AUTO => None,
            MENU_POE1 => Some(Game::Poe1),
            MENU_POE2 => Some(Game::Poe2),
            MENU_SETTINGS => {
                crate::window::open_settings(false, false);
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
    fn the_notice_is_in_the_middle_of_the_game() {
        let (x, y, width, height) = notice_rect(GAME, 1.0);
        assert_eq!((x + width / 2, y + height), (1060, 1130 - 216));
        let small = RECT { left: 0, top: 0, right: 200, bottom: 400 };
        assert_eq!(notice_rect(small, 2.0).2, 200);
    }

    #[test]
    fn the_game_scrolls_its_own_stash() {
        assert!(over_stash(GAME, POINT { x: 400, y: 500 }));
        assert!(!over_stash(GAME, POINT { x: 900, y: 500 }));
        assert!(!over_stash(GAME, POINT { x: 400, y: 1000 }));
        // What the hook packs is what the handler unpacks, also on a screen to the left.
        let (x, y) = (-1500, 700);
        let packed = (y as isize) << 32 | x as u32 as isize;
        assert_eq!((packed as i32, (packed >> 32) as i32), (x, y));
    }

    #[test]
    fn closes_like_the_electron_version() {
        // Near the item it waits; farther away it closes, unless Ctrl is held on the way to the window.
        assert_eq!(follow(Some(false), false, false, false, false), Follow::Wait);
        assert_eq!(follow(Some(false), false, false, true, false), Follow::Close);
        assert_eq!(follow(Some(false), true, false, true, false), Follow::Wait);
        assert_eq!(follow(Some(false), true, true, true, false), Follow::Entered);
        // Inside, Ctrl can be let go. Leaving closes it, also with Ctrl.
        assert_eq!(follow(Some(true), false, true, true, false), Follow::Entered);
        assert_eq!(follow(Some(true), false, false, true, false), Follow::Close);
        assert_eq!(follow(Some(true), true, false, true, false), Follow::Close);
        // A click in the window keeps it, a click elsewhere does not.
        assert_eq!(follow(Some(true), false, true, true, true), Follow::Keep);
        assert_eq!(follow(Some(false), false, false, true, true), Follow::Close);
        // Close to the item too, and while Ctrl is held.
        assert_eq!(follow(Some(false), true, false, false, true), Follow::Close);
        // A window that stays: the mouse may go anywhere, only a click beside it closes it.
        assert_eq!(follow(None, false, false, true, false), Follow::Keep);
        assert_eq!(follow(None, false, true, true, true), Follow::Keep);
        assert_eq!(follow(None, false, false, true, true), Follow::Close);
    }

    #[test]
    fn long_addresses_go_through_a_page() {
        let page = redirect("https://a.test/x?q=%7B%22a%22%7D");
        assert!(page.contains("location.replace(\"https://a.test/x?q=%7B%22a%22%7D\")"), "{page}");
        assert!(!redirect("https://a.test/\"</script>").contains("test/\"</"));
    }

    /// Opens the addresses in the file PAGES for real, so only by hand.
    #[test]
    #[ignore]
    fn opens_from_desktop() {
        for url in std::fs::read_to_string(std::env::var("PAGES").unwrap()).unwrap().lines() {
            open_from_desktop(url).unwrap();
            std::thread::sleep(Duration::from_millis(700));
        }
    }

    /// Opens two pages in the real browser, so only by hand. PAGE is the start of an address that logs what it is asked for.
    #[test]
    #[ignore]
    fn opens_pages() {
        let page = std::env::var("PAGE").unwrap();
        open_page(&format!("{page}/short?q=%7B%22a%22%3A%5B1%2C2%5D%7D"));
        std::thread::sleep(Duration::from_secs(3));
        open_page(&format!("{page}/long?q=%7B{}end", "%22a%22%2C".repeat(400)));
        std::thread::sleep(Duration::from_secs(3));
    }

    #[test]
    fn overlay_stays_inside_a_narrow_game_window() {
        let game = RECT { left: 0, top: 0, right: 800, bottom: 600 };
        let (x, _, width, _) = overlay_rect(game, POINT { x: 10, y: 10 }, 1.5);
        assert!(x >= 0 && x + width <= 800);
    }
}
