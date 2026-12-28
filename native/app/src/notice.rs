//! Windows notifications with our name and icon. The old kind, a balloon of the tray icon, is signed
//! "Microsoft.Explorer.Notification.{…}" and cannot be given a name.

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
use windows::core::{HSTRING, PCWSTR, Result, h, w};

use crate::settings::{self, t};

const ID: &HSTRING = h!("SlowQuasar.UnawakenedPoETrade");
/// The uninstaller removes it.
const KEY: PCWSTR = w!("Software\\Classes\\AppUserModelId\\SlowQuasar.UnawakenedPoETrade");
const ICON: &[u8] = include_bytes!("../../../renderer/public/images/VaalOrb.png");

fn register(value: PCWSTR, text: &str) {
    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let size = size_of_val(&text[..]) as u32;
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, KEY, value, REG_SZ.0, Some(text.as_ptr().cast()), size);
    }
}

fn introduce() {
    register(w!("DisplayName"), "Unawakened PoE Trade");
    if let Some(file) = settings::folder().map(|folder| folder.join("notice.png"))
        && std::fs::write(&file, ICON).is_ok()
    {
        register(w!("IconUri"), &file.to_string_lossy());
    }
}

fn show(title: &str, text: &str, clicked: fn()) -> Result<ToastNotification> {
    introduce();
    let xml = XmlDocument::new()?;
    xml.LoadXml(h!("<toast><visual><binding template=\"ToastGeneric\"><text/><text/></binding></visual></toast>"))?;
    let lines = xml.GetElementsByTagName(h!("text"))?;
    for (index, line) in [title, text].into_iter().enumerate() {
        lines.Item(index as u32)?.AppendChild(&xml.CreateTextNode(&HSTRING::from(line))?)?;
    }
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    toast.Activated(&TypedEventHandler::new(move |_, _| {
        clicked();
        Ok(())
    }))?;
    ToastNotificationManager::CreateToastNotifierWithId(ID)?.Show(&toast)?;
    Ok(toast)
}

/// Says that a new version is in place. Windows keeps it for later while a game fills the screen, so
/// the overlay menu says it too.
pub fn update_ready(version: &str) {
    let title = format!("{version} {}", t("업데이트 준비 완료", "is ready"));
    match show(&title, t("클릭하면 앱을 다시 시작해 적용합니다.", "Click to restart the app and use it."), crate::update::restart) {
        // It must live as long as it can be clicked. There is one per start of the program.
        Ok(toast) => std::mem::forget(toast),
        Err(error) => eprintln!("cannot show a notification: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shows a real notification.
    #[test]
    #[ignore]
    fn windows_shows_it() {
        let toast = show("2026.12.2 업데이트 준비 완료", "시험 알림입니다. <&>", || println!("clicked")).unwrap();
        toast.Failed(&TypedEventHandler::new(|_, _| { println!("failed"); Ok(()) })).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(8));
    }
}
