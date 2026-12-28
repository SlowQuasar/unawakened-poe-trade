//! What the user can change, kept in one small file and readable from every thread.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{LazyLock, RwLock};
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

/// What else can be done with the item under the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Wiki,
    Database,
    Craft,
    /// Types the name of the item into the stash search.
    Similar,
}

pub const TOOLS: [Tool; 4] = [Tool::Wiki, Tool::Database, Tool::Craft, Tool::Similar];

/// More would not fit the hotkey ids.
pub const COMMANDS: usize = 30;

/// A line for the chat, such as "/hideout" or "@last ty".
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Command {
    pub text: String,
    #[serde(deserialize_with = "usable_key")]
    pub key: Option<Hotkey>,
    /// Off: the text waits in the chat for the user to finish it.
    pub send: bool,
}

impl Command {
    fn new(text: &str, key: &str) -> Self {
        Self { text: text.into(), key: key.parse().ok(), send: true }
    }
}

/// How many searches can be saved, in all lists together.
pub const SEARCHES: usize = 100;
/// The search field of the game takes no more.
pub const LONGEST_SEARCH: usize = 250;

/// Words or a regular expression for the stash search.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Search {
    /// Shown instead of the text, when there is one.
    pub name: String,
    pub text: String,
    #[serde(deserialize_with = "usable_key")]
    pub key: Option<Hotkey>,
}

impl Search {
    pub fn label(&self) -> &str {
        if self.name.trim().is_empty() { &self.text } else { &self.name }
    }
}

/// The corner of a widget that stays in place when its size changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Corner {
    #[default]
    Tl,
    Tr,
    Br,
    Bl,
}

/// Where a widget is over the game, in percent of the game window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Anchor {
    pub pos: Corner,
    pub x: f32,
    pub y: f32,
}

impl Anchor {
    fn repaired(self) -> Self {
        let inside = |part: f32| if part.is_finite() { part.clamp(0.0, 100.0) } else { 0.0 };
        Self { x: inside(self.x), y: inside(self.y), ..self }
    }

    fn from_electron(old: &serde_json::Value) -> Option<Self> {
        let pos = Corner::deserialize(&old["pos"]).unwrap_or_default();
        Some(Self { pos, x: old["x"].as_f64()? as f32, y: old["y"].as_f64()? as f32 })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchList {
    pub title: String,
    pub entries: Vec<Search>,
    pub anchor: Anchor,
    /// Hidden ones are only a name in the menu.
    pub shown: bool,
    /// Whether the keys of its searches work.
    pub keys: bool,
}

impl Default for SearchList {
    fn default() -> Self {
        let anchor = Anchor { pos: Corner::Tl, x: 35.0, y: 46.0 };
        Self { title: String::new(), entries: Vec::new(), anchor, shown: true, keys: true }
    }
}

impl SearchList {
    /// A new list, beside the ones before it.
    pub fn example(before: usize) -> Self {
        let step = (before % 5) as f32 * 5.0;
        let search = Search { text: t("화폐", "Currency").into(), ..Default::default() };
        Self { entries: vec![search], anchor: Anchor { pos: Corner::Tl, x: 25.0 + step, y: 20.0 + step }, ..Default::default() }
    }
}

/// What a hotkey or a click types into the game.
#[derive(Clone, Debug, PartialEq)]
pub enum Typed {
    Chat(Command),
    Stash(Search),
}

/// A key that cannot be used must not cost the user all other settings.
fn usable_key<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Hotkey>, D::Error> {
    Ok(Option::<String>::deserialize(from)?.and_then(|text| text.parse().ok()))
}

fn usable_keys<'de, D: Deserializer<'de>>(from: D) -> Result<[Option<Hotkey>; TOOLS.len()], D::Error> {
    let texts = Vec::<Option<String>>::deserialize(from)?;
    Ok(std::array::from_fn(|index| texts.get(index)?.as_ref()?.parse().ok()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mark {
    Danger,
    Warning,
    Good,
}

impl Mark {
    /// Clicking goes through all of them and back to none.
    pub fn next(mark: Option<Self>) -> Option<Self> {
        match mark {
            None => Some(Self::Danger),
            Some(Self::Danger) => Some(Self::Warning),
            Some(Self::Warning) => Some(Self::Good),
            Some(Self::Good) => None,
        }
    }
}

/// The text of a modifier without its numbers, so every roll has the same mark.
pub fn mark_key(text: &str) -> String {
    let mut key = String::new();
    let mut number = false;
    for c in text.chars() {
        let part = c.is_ascii_digit() || c == '#' || number && c == '.';
        if part && !number {
            if key.ends_with(['+', '-']) {
                key.pop();
            }
            key.push('#');
        } else if !part {
            key.push(c);
        }
        number = part;
    }
    key
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub english: bool,
    /// Korean game text, but prices from pathofexile.com.
    pub global_site: bool,
    pub price_key: Hotkey,
    pub toggle_key: Hotkey,
    /// Keys of the lookups, in the order of [`TOOLS`].
    #[serde(deserialize_with = "usable_keys")]
    pub tool_keys: [Option<Hotkey>; TOOLS.len()],
    /// The price window closes when the mouse moves away, like in the Electron version.
    pub auto_close: bool,
    /// Checks the price in a window that stays all the same.
    #[serde(deserialize_with = "usable_key")]
    pub pinned_key: Option<Hotkey>,
    pub searches: Vec<SearchList>,
    pub menu: Anchor,
    /// The menu also names what is on the screen already.
    pub menu_all: bool,
    /// Ctrl and the mouse wheel change the stash tab, wherever the cursor is.
    pub stash_scroll: bool,
    /// Asks poeprices.info about rare items, which sends them the item text.
    pub prediction: bool,
    /// The currency listings must ask for, by game.
    pub currencies: BTreeMap<String, String>,
    /// Percent a listing may be worse than the item.
    pub range: u32,
    /// Size of the window in percent.
    pub zoom: u32,
    /// A private league, offered next to the public ones.
    pub private_league: String,
    pub show_seller: bool,
    /// Puts back what was on the clipboard before we used it.
    pub restore_clipboard: bool,
    /// Says for a moment over the game that the program runs.
    pub ready_notice: bool,
    pub auto_update: bool,
    pub commands: Vec<Command>,
    /// How dangerous the user finds a map modifier, by `mark_key`.
    pub map_marks: BTreeMap<String, Mark>,
    /// The league picked last, by site and game.
    pub leagues: BTreeMap<String, String>,
}

impl Settings {
    fn new() -> Self {
        Self {
            english: false,
            global_site: false,
            price_key: Hotkey { ctrl: true, shift: false, alt: false, key: 0x44 },
            toggle_key: Hotkey { ctrl: false, shift: true, alt: false, key: 0x20 },
            tool_keys: [None; TOOLS.len()],
            auto_close: false,
            pinned_key: None,
            searches: Vec::new(),
            menu: Anchor { pos: Corner::Tl, x: 5.0, y: 5.0 },
            menu_all: false,
            stash_scroll: true,
            prediction: false,
            currencies: BTreeMap::new(),
            range: 10,
            zoom: 100,
            private_league: String::new(),
            show_seller: true,
            restore_clipboard: false,
            ready_notice: true,
            auto_update: true,
            commands: vec![Command::new("/hideout", "F5"), Command::new("/exit", "F9")],
            map_marks: BTreeMap::new(),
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
        self.private_league = self.private_league.trim().into();
        self.commands.truncate(COMMANDS);
        self.menu = self.menu.repaired();
        let mut room = SEARCHES;
        for list in &mut self.searches {
            list.entries.truncate(room);
            room -= list.entries.len();
            list.anchor = list.anchor.repaired();
        }
        if self.price_key == self.toggle_key {
            (self.price_key, self.toggle_key) = (Self::new().price_key, Self::new().toggle_key);
        }
        // One key can only do one thing.
        let mut used = vec![self.price_key, self.toggle_key];
        let commands = self.commands.iter_mut().map(|command| &mut command.key);
        let searches = self.searches.iter_mut().flat_map(|list| &mut list.entries).map(|search| &mut search.key);
        for own in self.tool_keys.iter_mut().chain([&mut self.pinned_key]).chain(commands).chain(searches) {
            match *own {
                Some(key) if used.contains(&key) => *own = None,
                Some(key) => used.push(key),
                None => {}
            }
        }
        self
    }

    /// Every hotkey in the order the platform numbers them: price, toggle, the tools, pinned,
    /// the commands, then the searches.
    pub fn hotkeys(&self) -> Vec<Option<Hotkey>> {
        let own = [Some(self.price_key), Some(self.toggle_key)];
        let commands = self.commands.iter().map(|command| command.key);
        let searches = self.searches.iter().flat_map(|list| &list.entries).map(|search| search.key);
        own.into_iter().chain(self.tool_keys).chain([self.pinned_key]).chain(commands).chain(searches).collect()
    }

    /// Like `hotkeys`, without the keys of the lists where they are turned off.
    pub fn working_hotkeys(&self) -> Vec<Option<Hotkey>> {
        let mut keys = self.hotkeys();
        let off = self.searches.iter().flat_map(|list| list.entries.iter().map(|_| !list.keys));
        let first = keys.len() - self.searches.iter().map(|list| list.entries.len()).sum::<usize>();
        for (key, off) in keys[first..].iter_mut().zip(off) {
            key.take_if(|_| off);
        }
        keys
    }

    /// The commands and after them the searches, numbered like in `hotkeys`.
    pub fn typed(&self, position: usize) -> Option<Typed> {
        match self.commands.get(position) {
            Some(command) => Some(Typed::Chat(command.clone())),
            None => {
                let mut searches = self.searches.iter().flat_map(|list| &list.entries);
                searches.nth(position - self.commands.len()).cloned().map(Typed::Stash)
            }
        }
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
    new.restore_clipboard = old["restoreClipboard"] == true;
    new.ready_notice = old["showAttachNotification"] != false;
    if let Some(key) = old["overlayKey"].as_str().and_then(|key| key.parse().ok()) {
        new.toggle_key = key;
    }
    // Its normal size is 16.
    if let Some(size) = old["fontSize"].as_f64() {
        new.zoom = (size / 16.0 * 10.0).round() as u32 * 10;
    }
    if let Some(league) = old["leagueId"].as_str() {
        new.leagues.insert(new.league_key(Game::Poe1), league.into());
        if league.contains("(PL") {
            new.private_league = league.into();
        }
    }
    if let Some(commands) = old["commands"].as_array() {
        new.commands = commands
            .iter()
            .filter_map(|command| {
                Some(Command {
                    text: command["text"].as_str()?.into(),
                    key: command["hotkey"].as_str().and_then(|key| key.parse().ok()),
                    send: command["send"] != false,
                })
            })
            .collect();
    }
    new.stash_scroll = old["stashScroll"] != false;
    let widgets = old["widgets"].as_array()?;
    if let Some(check) = widgets.iter().find(|widget| widget["wmType"] == "item-check") {
        for (own, name) in new.tool_keys.iter_mut().zip(["wikiKey", "poedbKey", "craftOfExileKey", "stashSearchKey"]) {
            *own = check[name].as_str().and_then(|key| key.parse().ok());
        }
    }
    if let Some(menu) = widgets.iter().find(|widget| widget["wmType"] == "menu") {
        new.menu = Anchor::from_electron(&menu["anchor"]).unwrap_or(new.menu);
        new.menu_all = menu["alwaysShow"] == true;
    }
    for widget in widgets.iter().filter(|widget| widget["wmType"] == "stash-search") {
        let text = |value: &serde_json::Value| value.as_str().unwrap_or_default().to_owned();
        let entries = widget["entries"].as_array().into_iter().flatten().map(|entry| Search {
            name: text(&entry["name"]),
            text: text(&entry["text"]),
            key: entry["hotkey"].as_str().and_then(|key| key.parse().ok()),
        });
        let entries: Vec<_> = entries.filter(|search| !search.text.is_empty()).collect();
        if !entries.is_empty() {
            new.searches.push(SearchList {
                title: text(&widget["wmTitle"]),
                entries,
                anchor: Anchor::from_electron(&widget["anchor"]).unwrap_or(SearchList::default().anchor),
                shown: widget["wmWants"] == "show",
                keys: widget["enableHotkeys"] != false,
            });
        }
    }
    if let Some(maps) = widgets.iter().find(|widget| widget["wmType"] == "item-check").map(|widget| &widget["maps"]) {
        // It has three sets of marks, written as three letters; the one in use counts.
        let profile = maps["profile"].as_u64().unwrap_or(1).saturating_sub(1) as usize;
        for stat in maps["selectedStats"].as_array().into_iter().flatten() {
            let mark = match stat["decision"].as_str().and_then(|marks| marks.as_bytes().get(profile)) {
                Some(b'd') => Mark::Danger,
                Some(b'w') => Mark::Warning,
                Some(b'g') => Mark::Good,
                _ => continue,
            };
            if let Some(text) = stat["matcher"].as_str() {
                new.map_marks.insert(mark_key(text), mark);
            }
        }
    }
    let price = widgets.iter().find(|widget| widget["wmType"] == "price-check")?;
    if let (Some(hold), Some(key)) = (price["hotkeyHold"].as_str(), price["hotkey"].as_str())
        && let Ok(key) = format!("{hold} + {key}").parse()
    {
        new.price_key = key;
    }
    new.pinned_key = price["hotkeyLocked"].as_str().and_then(|key| key.parse().ok());
    new.prediction = price["requestPricePrediction"] == true;
    if let Some(currency) = price["defaultCurrency"].as_str() {
        new.currencies.insert(Game::Poe1.label().into(), currency.into());
    }
    new.show_seller = price["showSeller"] != false;
    if let Some(range) = price["searchStatRange"].as_u64() {
        new.range = range.min(50) as u32;
    }
    Some(new.repaired())
}

static CURRENT: LazyLock<RwLock<Settings>> = LazyLock::new(RwLock::default);
/// Read for every label, so it is kept apart from the lock.
static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn current() -> Settings {
    CURRENT.read().unwrap().clone()
}

/// Looks at the settings without copying them.
pub fn with<R>(look: impl FnOnce(&Settings) -> R) -> R {
    look(&CURRENT.read().unwrap())
}

/// The text in the language of the user.
pub fn t(korean: &'static str, english: &'static str) -> &'static str {
    if ENGLISH.load(Ordering::Relaxed) { english } else { korean }
}

pub fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("unawakened-poe-trade"))
}

/// Holds a file open that no other copy of the program can open. Waits a little, because after an
/// update the old copy may still be closing.
pub fn only_one() -> Option<Option<std::fs::File>> {
    use std::os::windows::fs::OpenOptionsExt;
    const SHARING_VIOLATION: i32 = 32;
    let Some(folder) = folder() else { return Some(None) };
    let _ = std::fs::create_dir_all(&folder);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(false).share_mode(0);
    for _ in 0..30 {
        match options.open(folder.join("native.lock")) {
            Ok(file) => return Some(Some(file)),
            Err(error) if error.raw_os_error() == Some(SHARING_VIOLATION) => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            // A folder that cannot be written must not keep the program from starting.
            Err(_) => return Some(None),
        }
    }
    None
}

fn store(settings: Settings) {
    ENGLISH.store(settings.english, Ordering::Relaxed);
    *CURRENT.write().unwrap() = settings;
}

fn read(folder: &Path) -> Settings {
    let file = folder.join("native-settings.json");
    let electron = || from_electron(&std::fs::read_to_string(folder.join("apt-data/config.json")).ok()?);
    match std::fs::read_to_string(&file) {
        Ok(text) => match complete(&text, electron) {
            Ok(settings) => settings.repaired(),
            Err(error) => {
                eprintln!("settings are unreadable, using the defaults: {error}");
                // Kept, because the next change overwrites the file.
                let _ = std::fs::rename(&file, file.with_extension("broken.json"));
                Settings::new()
            }
        },
        Err(_) => electron().unwrap_or_default(),
    }
}

/// What an older version did not know yet still comes from the Electron version.
fn complete(text: &str, electron: impl FnOnce() -> Option<Settings>) -> serde_json::Result<Settings> {
    let own: serde_json::Map<String, serde_json::Value> = serde_json::from_str(text)?;
    if own.contains_key("searches") {
        return serde_json::from_str(text);
    }
    let mut all = serde_json::to_value(electron().unwrap_or_default())?;
    for (key, value) in own {
        all[key] = value;
    }
    serde_json::from_value(all)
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
        let old = r#"{"language":"ko","useIntlSite":true,"overlayKey":"Alt + F2","fontSize":22,"restoreClipboard":true,"showAttachNotification":false,"leagueId":"Covens (PL123)",
            "commands":[{"text":"/hideout","hotkey":"F5","send":true},{"text":"@last ty","hotkey":null,"send":false},{"text":"/a","hotkey":"F5"}],
            "widgets":[{"wmType":"menu","anchor":{"pos":"tl","x":2.5,"y":9}},{"wmType":"stash-search","wmTitle":"Map rolling","wmWants":"show","anchor":{"pos":"br","x":43.5,"y":12.75},"enableHotkeys":true,"entries":[
                {"id":1,"name":"RF","text":"\"!및.*감|력의 4\\d%\"","hotkey":"F3"},{"id":2,"name":"","text":"","hotkey":null}]},
              {"wmType":"stash-search","wmTitle":"Off","enableHotkeys":false,"entries":[{"id":1,"name":"","text":"Fossil","hotkey":"F4"}]},{"wmType":"item-check","maps":{"profile":2,"selectedStats":[
                {"matcher":"플레이어의 방어도 #% 감폭","decision":"dw-"},{"matcher":"지역에 고유 보스 2마리 등장","decision":"-s-"}]}},{"wmType":"price-check","hotkey":"E","hotkeyHold":"Alt","hotkeyLocked":"Ctrl + Alt + D","searchStatRange":0,"showSeller":false}]}"#;
        let new = from_electron(old).unwrap();
        assert_eq!((new.english, new.global_site, new.range, new.zoom), (false, true, 0, 140));
        assert_eq!((new.price_key.to_string(), new.toggle_key.to_string()), ("Alt + E".into(), "Alt + F2".into()));
        assert_eq!((new.leagues["global PoE1"].as_str(), new.private_league.as_str()), ("Covens (PL123)", "Covens (PL123)"));
        assert_eq!((new.auto_close, new.pinned_key), (false, "Ctrl + Alt + D".parse().ok()));
        assert!(!new.ready_notice && Settings::default().ready_notice);
        assert_eq!((new.show_seller, new.restore_clipboard, new.auto_update), (false, true, true));
        let commands: Vec<_> = new.commands.iter().map(|c| (c.text.as_str(), c.key.is_some(), c.send)).collect();
        assert_eq!(commands, [("/hideout", true, true), ("@last ty", false, false), ("/a", false, true)]);
        assert_eq!(new.map_marks, BTreeMap::from([(mark_key("플레이어의 방어도 30% 감폭"), Mark::Warning)]));
        assert!(from_electron("{}").is_none());

        let rf = Search { name: "RF".into(), text: r#""!및.*감|력의 4\d%""#.into(), key: "F3".parse().ok() };
        let fossil = Search { text: "Fossil".into(), key: "F4".parse().ok(), ..Default::default() };
        let anchor = Anchor { pos: Corner::Br, x: 43.5, y: 12.75 };
        let maps = SearchList { title: "Map rolling".into(), entries: vec![rf.clone()], anchor, ..Default::default() };
        let off = SearchList { title: "Off".into(), entries: vec![fossil.clone()], shown: false, keys: false, ..Default::default() };
        assert_eq!(new.searches, [maps, off]);
        assert_eq!(new.menu, Anchor { pos: Corner::Tl, x: 2.5, y: 9.0 });
        // The key of the second list is kept, but does nothing.
        assert_eq!(new.hotkeys().last(), Some(&"F4".parse().ok()));
        assert_eq!(new.working_hotkeys().iter().rev().take(2).collect::<Vec<_>>(), [&None, &"F3".parse().ok()]);
        assert_eq!((rf.label(), fossil.label()), ("RF", "Fossil"));

        // Somebody who already used a version without the searches gets them too, and keeps the rest.
        let updated = complete(r#"{"range":15}"#, || Some(new.clone())).unwrap();
        assert_eq!(updated, Settings { range: 15, ..new.clone() });
        let emptied = complete(r#"{"range":15,"searches":[]}"#, || panic!("not asked")).unwrap();
        assert_eq!(emptied, Settings { range: 15, ..Settings::new() });
    }

    #[test]
    #[ignore = "reads the settings of the person running it, changes nothing"]
    fn live_import() {
        for list in read(&folder().unwrap()).searches {
            println!("{list:?}");
        }
    }

    #[test]
    fn numbers_the_hotkeys() {
        let search = |text: &str, key: &str| Search { text: text.into(), key: key.parse().ok(), ..Default::default() };
        let list = |entries| SearchList { entries, ..Default::default() };
        let searches = vec![list(vec![search("a", "F3")]), list(vec![search("b", "F5"), search("c", "Alt + F")])];
        let settings = Settings { searches, ..Settings::new() }.repaired();
        // F5 belongs to a command already.
        let keys: Vec<_> = settings.hotkeys().into_iter().map(|key| key.map_or(String::new(), |key| key.to_string())).collect();
        assert_eq!(keys, ["Ctrl + D", "Shift + Space", "", "", "", "", "", "F5", "F9", "F3", "", "Alt + F"]);
        assert_eq!(settings.typed(1), Some(Typed::Chat(Command::new("/exit", "F9"))));
        assert_eq!(settings.typed(4), Some(Typed::Stash(search("c", "Alt + F"))));
        assert_eq!(settings.typed(5), None);
        let many = Settings { searches: vec![list(vec![Search::default(); 70]); 3], ..Settings::new() }.repaired();
        assert_eq!(many.searches.iter().map(|list| list.entries.len()).collect::<Vec<_>>(), [70, 30, 0]);
    }

    #[test]
    fn marks_ignore_the_roll() {
        assert_eq!(mark_key("Players have -12% to all maximum Resistances"), "Players have #% to all maximum Resistances");
        assert_eq!(mark_key("+0.5 to 10 x-ray."), "# to # x-ray.");
        assert_eq!(mark_key("피해 +#%"), mark_key("피해 25%"));
        assert_eq!(mark_key(""), "");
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
        std::fs::write(&file, r#"{"zoom":9999,"future":1,"commands":[{"text":"/a","key":"Banana"}]}"#).unwrap();
        assert_eq!(read(&folder), Settings { zoom: 200, commands: vec![Command { text: "/a".into(), ..Default::default() }], ..Settings::new() });
        std::fs::write(&file, "nonsense").unwrap();
        assert_eq!(read(&folder), Settings::new());
        assert!(folder.join("native-settings.broken.json").exists());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
