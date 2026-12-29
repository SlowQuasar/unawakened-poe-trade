//! The login on the trade site. The site's own pages do it, wherever they lead, in a browser window
//! of a second process without administrator rights. We never see a password, only the session that
//! the trade site hands out at the end. It is kept encrypted for this Windows user.

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, GetShellWindow, GetWindowThreadProcessId};
use windows::core::{PCWSTR, PWSTR};

use crate::settings::{self, t};

/// Starts the program as the login window, followed by the host.
pub const ARGUMENT: &str = "--login";

const HOSTS: [&str; 2] = [trade::KAKAO, trade::GLOBAL];

#[derive(Clone, Serialize, Deserialize)]
pub struct Login {
    session: String,
    /// The name of the account, to show it.
    pub account: String,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Window {
    #[default]
    Closed,
    Open,
    /// It could not be shown.
    Failed,
}

#[derive(Default)]
struct State {
    logins: [Option<Login>; 2],
    window: Window,
}

static STATE: Mutex<State> = Mutex::new(State { logins: [None, None], window: Window::Closed });

fn index(host: &str) -> usize {
    usize::from(host == trade::GLOBAL)
}

fn file(folder: &Path, host: &str) -> PathBuf {
    folder.join(["login-kakao.bin", "login-global.bin"][index(host)])
}

/// It becomes part of a header, so nothing else may be in it.
fn plain(session: &str) -> bool {
    (1..=256).contains(&session.len()) && session.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
}

fn crypt(data: &[u8], protect: bool) -> windows::core::Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if protect {
            CryptProtectData(&input, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)?;
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)?;
        }
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(output.pbData.cast())));
        Ok(result)
    }
}

fn read(folder: &Path, host: &str) -> Option<Login> {
    let data = crypt(&std::fs::read(file(folder, host)).ok()?, false).ok()?;
    serde_json::from_slice(&data).ok().filter(|login: &Login| plain(&login.session))
}

fn write(folder: &Path, host: &str, login: &Login) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let temporary = file(folder, host).with_extension("tmp");
    std::fs::write(&temporary, crypt(&serde_json::to_vec(login)?, true)?)?;
    std::fs::rename(temporary, file(folder, host))
}

/// Reads what the last login left.
pub fn load() {
    let Some(folder) = settings::folder() else { return };
    STATE.lock().unwrap().logins = HOSTS.map(|host| read(&folder, host));
}

pub fn get(host: &str) -> Option<Login> {
    STATE.lock().unwrap().logins[index(host)].clone()
}

pub fn session(host: &str) -> Option<String> {
    get(host).map(|login| login.session)
}

pub fn window() -> Window {
    STATE.lock().unwrap().window
}

pub fn failed() -> &'static str {
    t(
        "로그인 창을 열지 못했습니다. Microsoft Edge WebView2 런타임이 설치되어 있는지 확인하세요.",
        "The login window could not be opened. Check that the Microsoft Edge WebView2 runtime is installed.",
    )
}

pub fn forget(host: &str) {
    STATE.lock().unwrap().logins[index(host)] = None;
    if let Some(folder) = settings::folder() {
        let _ = std::fs::remove_file(file(&folder, host));
    }
    crate::window::redraw_settings();
}

/// Opens the login window unless it is open already.
pub fn open(host: &'static str) {
    if std::mem::replace(&mut STATE.lock().unwrap().window, Window::Open) == Window::Open {
        return;
    }
    // Here, because only the thread that was clicked may pass on the right to come to the front.
    let started = start(host).map(|process| process.0 as isize);
    std::thread::spawn(move || {
        let closed = started.is_ok_and(|process| unsafe {
            let process = HANDLE(process as _);
            WaitForSingleObject(process, INFINITE);
            let mut code = 1;
            let known = GetExitCodeProcess(process, &mut code);
            let _ = CloseHandle(process);
            known.is_ok() && code == 0
        });
        load();
        STATE.lock().unwrap().window = if closed { Window::Closed } else { Window::Failed };
        crate::window::redraw_settings();
        crate::window::redraw_overlay();
    });
}

fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

/// Starts the login window as a child of the desktop, so web pages do not get our administrator rights.
fn start(host: &str) -> windows::core::Result<HANDLE> {
    let program = std::env::current_exe().map_err(windows::core::Error::from)?;
    let mut command = wide(format!("\"{}\" {ARGUMENT} {host}", program.display()).as_ref());
    // Our manifest asks for administrator rights. This tells Windows not to.
    let mut environment: Vec<u16> = Vec::new();
    for (name, value) in std::env::vars_os().filter(|(name, _)| name != "__COMPAT_LAYER") {
        environment.extend(name.encode_wide().chain(['=' as u16]).chain(value.encode_wide()).chain([0]));
    }
    environment.extend("__COMPAT_LAYER=RunAsInvoker\0\0".encode_utf16());
    unsafe {
        let mut id = 0;
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut id));
        let desktop = OpenProcess(PROCESS_CREATE_PROCESS, false, id)?;
        let mut size = 0;
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut size);
        let mut memory = vec![0usize; size.div_ceil(size_of::<usize>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(memory.as_mut_ptr().cast());
        let mut process = PROCESS_INFORMATION::default();
        let started = InitializeProcThreadAttributeList(Some(list), 1, None, &mut size).and_then(|()| {
            let parent = Some((&raw const desktop).cast());
            let result = UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS as usize, parent, size_of::<HANDLE>(), None, None)
                .and_then(|()| {
                    let mut startup = STARTUPINFOEXW { lpAttributeList: list, ..Default::default() };
                    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
                    CreateProcessW(
                        PCWSTR::null(),
                        Some(PWSTR(command.as_mut_ptr())),
                        None,
                        None,
                        false,
                        // The desktop has no console to share.
                        EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | DETACHED_PROCESS,
                        Some(environment.as_ptr().cast()),
                        PCWSTR::null(),
                        &startup.StartupInfo,
                        &mut process,
                    )
                });
            DeleteProcThreadAttributeList(list);
            result
        });
        let _ = CloseHandle(desktop);
        started?;
        let _ = CloseHandle(process.hThread);
        let _ = AllowSetForegroundWindow(process.dwProcessId);
        Ok(process.hProcess)
    }
}

/// The second process: shows the login, and leaves the session in a file when it is done.
pub mod browser {
    use std::cell::RefCell;
    use std::sync::mpsc;

    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use webview2_com::{
        CoTaskMemPWSTR, CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler, GetCookiesCompletedHandler,
        NavigationCompletedEventHandler, SourceChangedEventHandler,
    };
    use windows::Win32::Foundation::{E_POINTER, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, SetProcessDpiAwarenessContext};
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{HSTRING, Interface, PWSTR, w};

    use super::*;

    /// The answer of the trade site to a session is there.
    const WM_CHECKED: u32 = WM_APP + 1;

    thread_local! {
        static CONTROLLER: RefCell<Option<ICoreWebView2Controller>> = const { RefCell::new(None) };
    }

    /// Whether the window could be shown. The user may have closed it without a login.
    pub fn run(host: &str) -> bool {
        let Some(host) = HOSTS.into_iter().find(|known| *known == host) else { return false };
        // Only for the time of the login. Nothing of it is meant to stay on the disk.
        let folder = std::env::temp_dir().join(format!("unawakened-poe-trade-login-{}", std::process::id()));
        let result = show(host, &folder);
        CONTROLLER.with_borrow_mut(|controller| {
            if let Some(controller) = controller.take() {
                let _ = unsafe { controller.Close() };
            }
        });
        // The browser needs a moment to let go of its files.
        for _ in 0..30 {
            if std::fs::remove_dir_all(&folder).is_ok() || !folder.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        if let Err(error) = &result {
            eprintln!("cannot show the login: {error:?}");
        }
        result.is_ok()
    }

    /// Where the login starts. It comes back to a page of the trade site.
    fn first_page(host: &str) -> String {
        let login = if host == trade::KAKAO { "login/kakao" } else { "login" };
        format!("https://{host}/{login}?redir=%2Fmy-account")
    }

    /// The site that an address belongs to.
    fn site(address: &str) -> &str {
        address.strip_prefix("https://").and_then(|rest| rest.split(['/', '?', '#']).next()).unwrap_or("")
    }

    unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            match message {
                WM_SIZE => {
                    fit(window);
                    LRESULT(0)
                }
                WM_SETFOCUS => {
                    give_keyboard();
                    LRESULT(0)
                }
                WM_CHECKED => {
                    let _ = DestroyWindow(window);
                    LRESULT(0)
                }
                WM_DESTROY => {
                    PostQuitMessage(0);
                    LRESULT(0)
                }
                _ => DefWindowProcW(window, message, w, l),
            }
        }
    }

    fn give_keyboard() {
        // Not borrowed during the call, which may send messages to our window.
        if let Some(controller) = CONTROLLER.with_borrow(Clone::clone) {
            let _ = unsafe { controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
        }
    }

    fn fit(window: HWND) {
        CONTROLLER.with_borrow(|controller| {
            let mut area = RECT::default();
            if let Some(controller) = controller
                && unsafe { GetClientRect(window, &mut area) }.is_ok()
            {
                let _ = unsafe { controller.SetBounds(area) };
            }
        });
    }

    fn create_window() -> windows::core::Result<HWND> {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let module = GetModuleHandleW(None)?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: module.into(),
                hIcon: LoadIconW(Some(module.into()), PCWSTR(1 as _)).unwrap_or_default(),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: w!("UnawakenedLogin"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let scale = |length: i32| length * GetDpiForSystem() as i32 / 96;
            let screen = [GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)];
            let [width, height] = [scale(1000).min(screen[0] * 9 / 10), scale(800).min(screen[1] * 9 / 10)];
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class.lpszClassName,
                &HSTRING::from(t("거래소 로그인", "Trade site login")),
                WS_OVERLAPPEDWINDOW,
                (screen[0] - width) / 2,
                (screen[1] - height) / 2,
                width,
                height,
                None,
                None,
                Some(module.into()),
                None,
            )
        }
    }

    fn show(host: &'static str, folder: &Path) -> webview2_com::Result<()> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let window = create_window()?;
            // Before the browser is made, which stays hidden in a window that is.
            let _ = ShowWindow(window, SW_SHOWNORMAL);
            // Above the game, but not for good: the pages may open more windows.
            for place in [HWND_TOPMOST, HWND_NOTOPMOST] {
                let _ = SetWindowPos(window, Some(place), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            }
            let _ = SetForegroundWindow(window);
            let web = create_browser(window, folder)?;
            let settings = web.Settings()?;
            settings.SetAreDevToolsEnabled(false)?;
            settings.SetIsWebMessageEnabled(false)?;
            settings.SetAreHostObjectsAllowed(false)?;
            let mut token = 0;
            // There is no address bar, so the title says whose page this is.
            let changed = move |web: Option<ICoreWebView2>, _| {
                if let Some(web) = web {
                    let title = format!("{} - {}", t("거래소 로그인", "Trade site login"), site(&address(&web)));
                    SetWindowTextW(window, &HSTRING::from(title))?;
                }
                Ok(())
            };
            web.add_SourceChanged(&SourceChangedEventHandler::create(Box::new(changed)), &mut token)?;
            let loaded = move |web: Option<ICoreWebView2>, _| {
                match web {
                    Some(web) if site(&address(&web)) == host => look_for_session(&web, host, window),
                    _ => Ok(()),
                }
            };
            web.add_NavigationCompleted(&NavigationCompletedEventHandler::create(Box::new(loaded)), &mut token)?;
            web.Navigate(&HSTRING::from(first_page(host)))?;
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        Ok(())
    }

    fn create_browser(window: HWND, folder: &Path) -> webview2_com::Result<ICoreWebView2> {
        let folder = HSTRING::from(folder);
        let (sender, receiver) = mpsc::channel();
        CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| unsafe {
                CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &folder, None, &handler).map_err(webview2_com::Error::WindowsError)
            }),
            Box::new(move |result, environment| {
                result?;
                let _ = sender.send(environment);
                Ok(())
            }),
        )?;
        let missing = || windows::core::Error::from(E_POINTER);
        let environment: ICoreWebView2Environment10 = receiver.try_recv().ok().flatten().ok_or_else(missing)?.cast()?;
        let options = unsafe { environment.CreateCoreWebView2ControllerOptions()? };
        unsafe { options.SetIsInPrivateModeEnabled(true)? };
        let (sender, receiver) = mpsc::channel();
        CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| unsafe {
                environment.CreateCoreWebView2ControllerWithOptions(window, &options, &handler).map_err(webview2_com::Error::WindowsError)
            }),
            Box::new(move |result, controller| {
                result?;
                let _ = sender.send(controller);
                Ok(())
            }),
        )?;
        let controller = receiver.try_recv().ok().flatten().ok_or_else(missing)?;
        let web = unsafe { controller.CoreWebView2()? };
        unsafe { controller.SetIsVisible(true)? };
        CONTROLLER.set(Some(controller));
        fit(window);
        give_keyboard();
        Ok(web)
    }

    fn address(web: &ICoreWebView2) -> String {
        let mut text = PWSTR::null();
        match unsafe { web.Source(&mut text) } {
            Ok(()) => CoTaskMemPWSTR::from(text).to_string(),
            Err(_) => String::new(),
        }
    }

    /// Every visitor gets a session, so the trade site is asked whether this one is logged in.
    fn look_for_session(web: &ICoreWebView2, host: &'static str, window: HWND) -> windows::core::Result<()> {
        let window = window.0 as isize;
        let received = move |result: windows::core::Result<()>, cookies: Option<ICoreWebView2CookieList>| {
            result?;
            let Some(session) = cookies.and_then(|cookies| find_session(&cookies)) else { return Ok(()) };
            std::thread::spawn(move || {
                let account = match trade::account(host, &session) {
                    Ok(Some(account)) => account,
                    Ok(None) => return,
                    Err(error) => return eprintln!("cannot check the login: {error:?}"),
                };
                let saved = settings::folder().is_some_and(|folder| write(&folder, host, &Login { session, account }).is_ok());
                if saved {
                    let _ = unsafe { PostMessageW(Some(HWND(window as _)), WM_CHECKED, WPARAM(0), LPARAM(0)) };
                }
            });
            Ok(())
        };
        unsafe {
            let manager = web.cast::<ICoreWebView2_2>()?.CookieManager()?;
            manager.GetCookies(&HSTRING::from(format!("https://{host}/")), &GetCookiesCompletedHandler::create(Box::new(received)))
        }
    }

    fn find_session(cookies: &ICoreWebView2CookieList) -> Option<String> {
        let read = |text: windows::core::Result<PWSTR>| text.ok().map(|text| CoTaskMemPWSTR::from(text).to_string());
        unsafe {
            let mut count = 0;
            cookies.Count(&mut count).ok()?;
            (0..count).filter_map(|index| cookies.GetValueAtIndex(index).ok()).find_map(|cookie| {
                let (mut name, mut value) = (PWSTR::null(), PWSTR::null());
                let name = read(cookie.Name(&mut name).map(|()| name))?;
                let value = read(cookie.Value(&mut value).map(|()| value))?;
                (name == trade::SESSION && plain(&value)).then_some(value)
            })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn only_the_trade_site_counts() {
            assert_eq!(site("https://poe.kakaogames.com/my-account"), trade::KAKAO);
            for other in ["http://poe.kakaogames.com/", "https://poe.kakaogames.com.example/", "https://a@poe.kakaogames.com/", "https://poe.kakaogames.com:1/", "about:blank"] {
                assert_ne!(site(other), trade::KAKAO, "{other}");
            }
            assert_eq!(HOSTS.map(|host| site(&first_page(host)).to_owned()), HOSTS.map(str::to_owned));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Starts this test program again, which does not know the argument and ends at once.
    #[test]
    #[ignore]
    fn starts_from_the_desktop() {
        let process = start(trade::KAKAO).unwrap();
        let mut code = 0;
        unsafe {
            WaitForSingleObject(process, 10_000);
            GetExitCodeProcess(process, &mut code).unwrap();
        }
        assert_eq!(code, 101);
    }

    #[test]
    fn keeps_a_login() {
        let folder = std::env::temp_dir().join(format!("unawakened-login-{}", std::process::id()));
        let login = Login { session: "0123456789abcdef".into(), account: "이름#1234".into() };
        write(&folder, trade::KAKAO, &login).unwrap();
        let stored = std::fs::read(file(&folder, trade::KAKAO)).unwrap();
        assert!(!stored.windows(8).any(|part| part == b"01234567"), "must be encrypted");
        let read_back = read(&folder, trade::KAKAO).unwrap();
        assert_eq!((read_back.session, read_back.account), (login.session, login.account));
        assert!(read(&folder, trade::GLOBAL).is_none());
        // Nothing may add a header of its own.
        write(&folder, trade::KAKAO, &Login { session: "a\r\nX: b".into(), account: String::new() }).unwrap();
        assert!(read(&folder, trade::KAKAO).is_none());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
