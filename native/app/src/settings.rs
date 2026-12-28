//! What the user can change, kept in one small file and readable from every thread.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};

use core_types::{Game, Lang};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub const RANGES: std::ops::RangeInclusive<u32> = 0..=50;
pub const ZOOMS: std::ops::RangeInclusive<u32> = 80..=200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hotkey {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// Windows virtual key code.
    pub key: u16,
}

const NAMED: [(&str, u16); 8] = [
    ("Space", 0x20),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("End", 0x23),
    ("Home", 0x24),
    ("Insert", 0x2D),
    ("Delete", 0x2E),
    ("Backtick", 0xC0),
];

fn key_code(name: &str) -> Option<u16> {
    let numbered = |prefix, first: u16, range: std::ops::RangeInclusive<u16>| {
        let number: u16 = name.strip_prefix(prefix)?.parse().ok()?;
        range.contains(&number).then(|| first + number)
    };
    match name.as_bytes() {
        [c @ (b'A'..=b'Z' | b'0'..=b'9')] => return Some(u16::from(*c)),
        _ => {}
    }
    numbered("F", 0x6F, 1..=24)
        .or_else(|| numbered("Numpad", 0x60, 0..=9))
        .or_else(|| NAMED.iter().find(|(known, _)| *known == name).map(|(_, code)| *code))
}

fn key_name(code: u16) -> String {
    match code {
        0x30..=0x39 | 0x41..=0x5A => char::from(code as u8).to_string(),
        0x60..=0x69 => format!("Numpad{}", code - 0x60),
        0x70..=0x87 => format!("F{}", code - 0x6F),
        _ => NAMED.iter().find(|(_, known)| *known == code).map_or("?", |(name, _)| *name).into(),
    }
}

impl Hotkey {
    /// None when the combination would get in the way of typing or playing.
    pub fn new(ctrl: bool, shift: bool, alt: bool, name: &str) -> Option<Self> {
        let key = key_code(name)?;
        let function = (0x70..=0x87).contains(&key);
        let types_text = matches!(key, 0x30..=0x39 | 0x41..=0x5A | 0xC0);
        let usable = function || ctrl || alt || shift && !types_text;
        // Ctrl+C is what we send to the game ourselves.
        let ours = ctrl && !shift && !alt && key == u16::from(b'C');
        (usable && !ours).then_some(Self { ctrl, shift, alt, key })
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for (on, name) in [(self.ctrl, "Ctrl"), (self.shift, "Shift"), (self.alt, "Alt")] {
            if on {
                write!(f, "{name} + ")?;
            }
        }
        f.write_str(&key_name(self.key))
    }
}

impl FromStr for Hotkey {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let mut parts: Vec<_> = text.split('+').map(str::trim).collect();
        let key = parts.pop().unwrap_or_default();
        let has = |name| parts.contains(&name);
        Self::new(has("Ctrl"), has("Shift"), has("Alt"), key).ok_or_else(|| format!("unusable hotkey: {text}"))
    }
}

impl Serialize for Hotkey {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Hotkey {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        String::deserialize(from)?.parse().map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub english: bool,
    /// Korean game text, but prices from pathofexile.com.
    pub global_site: bool,
    pub price_key: Hotkey,
    pub toggle_key: Hotkey,
    /// Percent a listing may be worse than the item.
    pub range: u32,
    /// Size of the window in percent.
    pub zoom: u32,
    /// The league picked last, by site and game.
    pub leagues: BTreeMap<String, String>,
}

impl Settings {
    const fn new() -> Self {
        Self {
            english: false,
            global_site: false,
            price_key: Hotkey { ctrl: true, shift: false, alt: false, key: 0x44 },
            toggle_key: Hotkey { ctrl: false, shift: true, alt: false, key: 0x20 },
            range: 10,
            zoom: 100,
            leagues: BTreeMap::new(),
        }
    }

    pub fn lang(&self) -> Lang {
        if self.english { Lang::En } else { Lang::Ko }
    }

    /// The Kakao site only knows Korean names.
    pub fn global(&self) -> bool {
        self.english || self.global_site
    }

    pub fn host(&self) -> &'static str {
        if self.global() { trade::GLOBAL } else { trade::KAKAO }
    }

    pub fn league_key(&self, game: Game) -> String {
        format!("{} {}", if self.global() { "global" } else { "kakao" }, game.label())
    }

    fn repaired(mut self) -> Self {
        self.range = self.range.clamp(*RANGES.start(), *RANGES.end());
        self.zoom = self.zoom.clamp(*ZOOMS.start(), *ZOOMS.end());
        if self.price_key == self.toggle_key {
            (self.price_key, self.toggle_key) = (Self::new().price_key, Self::new().toggle_key);
        }
        self
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self::new()
    }
}

/// Takes over what the Electron version was set to.
fn from_electron(text: &str) -> Option<Settings> {
    let old: serde_json::Value = serde_json::from_str(text).ok()?;
    let mut new = Settings::new();
    new.english = old["language"] == "en";
    new.global_site = old["useIntlSite"] == true;
    if let Some(key) = old["overlayKey"].as_str().and_then(|key| key.parse().ok()) {
        new.toggle_key = key;
    }
    // Its normal size is 16.
    if let Some(size) = old["fontSize"].as_f64() {
        new.zoom = (size / 16.0 * 10.0).round() as u32 * 10;
    }
    if let Some(league) = old["leagueId"].as_str() {
        new.leagues.insert(new.league_key(Game::Poe1), league.into());
    }
    let price = old["widgets"].as_array()?.iter().find(|widget| widget["wmType"] == "price-check")?;
    if let (Some(hold), Some(key)) = (price["hotkeyHold"].as_str(), price["hotkey"].as_str())
        && let Ok(key) = format!("{hold} + {key}").parse()
    {
        new.price_key = key;
    }
    if let Some(range) = price["searchStatRange"].as_u64() {
        new.range = range.min(50) as u32;
    }
    Some(new.repaired())
}

static CURRENT: RwLock<Settings> = RwLock::new(Settings::new());
/// Read for every label, so it is kept apart from the lock.
static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn current() -> Settings {
    CURRENT.read().unwrap().clone()
}

/// The text in the language of the user.
pub fn t(korean: &'static str, english: &'static str) -> &'static str {
    if ENGLISH.load(Ordering::Relaxed) { english } else { korean }
}

fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("unawakened-poe-trade"))
}

fn store(settings: Settings) {
    ENGLISH.store(settings.english, Ordering::Relaxed);
    *CURRENT.write().unwrap() = settings;
}

fn read(folder: &Path) -> Settings {
    let file = folder.join("native-settings.json");
    match std::fs::read_to_string(&file) {
        Ok(text) => match serde_json::from_str::<Settings>(&text) {
            Ok(settings) => settings.repaired(),
            Err(error) => {
                eprintln!("settings are unreadable, using the defaults: {error}");
                // Kept, because the next change overwrites the file.
                let _ = std::fs::rename(&file, file.with_extension("broken.json"));
                Settings::new()
            }
        },
        Err(_) => std::fs::read_to_string(folder.join("apt-data/config.json"))
            .ok()
            .and_then(|text| from_electron(&text))
            .unwrap_or_default(),
    }
}

fn write(folder: &Path, settings: &Settings) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    // A crash in the middle must not leave half a file.
    let temporary = folder.join("native-settings.tmp");
    std::fs::write(&temporary, serde_json::to_vec_pretty(settings)?)?;
    std::fs::rename(temporary, folder.join("native-settings.json"))
}

pub fn load() {
    if let Some(folder) = folder() {
        store(read(&folder));
    }
}

pub fn change(change: impl FnOnce(&mut Settings)) {
    let mut settings = current();
    change(&mut settings);
    let settings = settings.repaired();
    // Tests must not touch the files of the person running them.
    if !cfg!(test)
        && let Some(folder) = folder()
        && let Err(error) = write(&folder, &settings)
    {
        eprintln!("cannot save the settings: {error}");
    }
    store(settings);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkeys_read_and_write() {
        for text in ["Ctrl + D", "Shift + Space", "F5", "Ctrl + Shift + Alt + F12", "Alt + Numpad3", "Ctrl + Backtick"] {
            assert_eq!(text.parse::<Hotkey>().unwrap().to_string(), text);
        }
        assert_eq!("Ctrl + D".parse(), Ok(Settings::new().price_key));
        for text in ["D", "Shift + D", "Space", "Ctrl + C", "Ctrl + Banana", "F25", "F0", ""] {
            assert!(text.parse::<Hotkey>().is_err(), "{text}");
        }
    }

    #[test]
    fn takes_over_the_old_settings() {
        let old = r#"{"language":"ko","useIntlSite":true,"overlayKey":"Alt + F2","fontSize":22,"leagueId":"Covens",
            "widgets":[{"wmType":"menu"},{"wmType":"price-check","hotkey":"E","hotkeyHold":"Alt","searchStatRange":0}]}"#;
        let new = from_electron(old).unwrap();
        assert_eq!((new.english, new.global_site, new.range, new.zoom), (false, true, 0, 140));
        assert_eq!((new.price_key.to_string(), new.toggle_key.to_string()), ("Alt + E".into(), "Alt + F2".into()));
        assert_eq!(new.leagues["global PoE1"], "Covens");
        assert!(from_electron("{}").is_none());
    }

    #[test]
    fn survives_the_disk() {
        let folder = std::env::temp_dir().join(format!("unawakened-settings-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(read(&folder), Settings::new());
        let changed = Settings { english: true, range: 25, ..Settings::new() };
        write(&folder, &changed).unwrap();
        assert_eq!(read(&folder), changed);

        let file = folder.join("native-settings.json");
        // Settings from an older or newer version, and values out of range.
        std::fs::write(&file, r#"{"zoom":9999,"future":1}"#).unwrap();
        assert_eq!(read(&folder), Settings { zoom: 200, ..Settings::new() });
        std::fs::write(&file, "nonsense").unwrap();
        assert_eq!(read(&folder), Settings::new());
        assert!(folder.join("native-settings.broken.json").exists());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
