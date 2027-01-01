use crate::{Details, Equipment, GameData, details, poe1, poe2};
use core_types::{Affix, Game, Lang};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rarity {
    Normal,
    Magic,
    Rare,
    Unique,
    Gem,
    Currency,
    DivinationCard,
    Quest,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModifierKind {
    Explicit,
    Implicit,
    Enchant,
    Crafted,
    Fractured,
    Desecrated,
    Rune,
    Skill,
    Veiled,
    /// A support that a gem has built in.
    Imbued,
    /// Rooms, factions and skills that the site searches like modifiers.
    Pseudo,
}
#[derive(Debug)]
pub struct Modifier {
    pub header: Option<String>,
    pub lines: Vec<String>,
    pub kind: ModifierKind,
}
impl Modifier {
    pub fn affix(&self) -> Option<Affix> {
        // The name and the tags behind it could hold the same words.
        let header = self.header.as_deref()?.split(['"', '(', '—']).next()?;
        [
            (Affix::Prefix, "접두어", "Prefix"),
            (Affix::Suffix, "접미어", "Suffix"),
            (Affix::Unique, "고유", "Unique"),
        ]
        .into_iter()
        .find_map(|(affix, ko, en)| (header.contains(ko) || header.contains(en)).then_some(affix))
    }
}
#[derive(Debug)]
pub struct ParsedItem {
    pub game: Game,
    pub rarity: Option<Rarity>,
    pub item_class: String,
    pub name: String,
    pub base_type: String,
    /// English identity, or the displayed search term for missing records.
    pub ref_name: String,
    pub trade_disc: Option<String>,
    pub unique_base: Option<String>,
    /// Category of the base in the data file's words, such as "Belt".
    pub category: Option<&'static str>,
    pub item_level: Option<u32>,
    pub quality: Option<u32>,
    pub stack_size: Option<(u32, u32)>,
    pub gem_level: Option<u32>,
    pub map_tier: Option<u32>,
    pub corrupted: bool,
    pub unidentified: bool,
    pub mirrored: bool,
    pub modifiers: Vec<Modifier>,
    pub equipment: Equipment,
    pub details: Details,
}
impl ParsedItem {
    /// Makes an unidentified unique the one the user recognised.
    pub fn name_unique(&mut self, unique: &crate::Record) {
        self.name = unique.name.to_string();
        self.ref_name = unique.ref_name.to_string();
        self.trade_disc = unique.trade_disc.as_deref().map(String::from);
        self.unique_base = unique.unique_base().map(String::from);
    }

    /// The trade site's category id, such as "accessory.belt".
    pub fn trade_category(&self) -> Option<&'static str> {
        crate::category::trade_id(self.game, self.category?)
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    MissingClass,
    InvalidRarity,
    InvalidName,
}
impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Invalid item: {self:?}")
    }
}
impl std::error::Error for ParseError {}

pub fn item_language(text: &str) -> Option<Lang> {
    let first = text.lines().next()?.trim_start_matches('\u{feff}');
    if first.starts_with("아이템 종류: ") {
        Some(Lang::Ko)
    } else if first.starts_with("Item Class: ") {
        Some(Lang::En)
    } else {
        None
    }
}
pub(crate) fn tier(name: &str) -> Option<(&str, u32)> {
    let (base, t) = name.strip_suffix(')')?.rsplit_once(" (")?;
    Some((
        base,
        t.strip_prefix("Tier ")
            .or_else(|| t.strip_suffix("등급"))?
            .parse()
            .ok()?,
    ))
}
fn number(s: &str) -> Option<u32> {
    s.trim_start_matches('+')
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

pub fn parse(text: &str, game: Game, d: &GameData) -> Result<ParsedItem, ParseError> {
    use Rarity::*;
    let lines: Vec<_> = text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.is_empty())
        .collect();
    let mut sections = lines.split(|l| *l == "--------");
    let mut head = sections.next().unwrap_or_default();
    let class = head
        .first()
        .and_then(|l| l.strip_prefix(d.key("ITEM_CLASS")?));
    if class.is_some() {
        head = &head[1..];
    }
    let rarity = if game == Game::Poe1 && poe1::is_viscera(class, d) {
        None
    } else {
        let raw = head
            .first()
            .and_then(|l| l.strip_prefix(d.key("RARITY")?))
            .ok_or(ParseError::InvalidRarity)?;
        head = &head[1..];
        Some(read_rarity(raw, d).ok_or(ParseError::InvalidRarity)?)
    };
    if class.is_none() && rarity != Some(Gem) {
        return Err(ParseError::MissingClass);
    }
    if let [line] = head && Some(*line) == d.key("CANNOT_USE_ITEM") {
        head = sections.next().unwrap_or_default();
    }
    let (name, base) = match head {
        [n] => (*n, *n),
        [n, b] => (*n, *b),
        _ => return Err(ParseError::InvalidName),
    };
    let mut item = ParsedItem {
        game,
        rarity,
        item_class: class.unwrap_or_default().into(),
        name: name.into(),
        base_type: base.into(),
        ref_name: String::new(),
        trade_disc: None,
        unique_base: None,
        category: None,
        item_level: None,
        quality: None,
        stack_size: None,
        gem_level: None,
        map_tier: None,
        corrupted: false,
        unidentified: false,
        mirrored: false,
        modifiers: vec![],
        equipment: Equipment::default(),
        details: Details::default(),
    };
    // The game puts one of these before the base for its quality or sockets. Some currency has them in its own name.
    let praised = ["Superior ", "상급 ", "Exceptional ", "특출난 "].iter().find_map(|word| base.strip_prefix(word));
    if let Some(plain) = praised
        && !d.lookup(base).any(|r| &*r.namespace == "ITEM")
    {
        item.base_type = plain.into();
    }
    match game {
        Game::Poe1 => {
            details::strip_names(&mut item, head.len() == 1, d);
            poe1::normalize(&mut item);
        }
        Game::Poe2 => poe2::normalize(&mut item),
    }
    if rarity == Some(Magic) || rarity.is_none() {
        if let Some(found) = longest_base(base, d) {
            item.base_type = found.into();
        }
    }
    if head.len() == 1 && rarity != Some(Magic) {
        item.name = item.base_type.clone();
    }
    let single = item.base_type.as_str();
    if let Some(record) = d.lookup(single).find(|r| &*r.namespace == "ITEM") {
        (item.ref_name, item.category) = (record.ref_name.to_string(), record.category);
    }
    let heist = matches!(item.category, Some("Heist Contract" | "Heist Blueprint"));
    for section in sections {
        read_section(&mut item, section, heist, d);
    }
    // Nothing can change it any more, and the trade site lists it as corrupted.
    item.corrupted |= item.details.unmodifiable;
    identify(&mut item, d);
    Ok(item)
}

fn read_rarity(text: &str, d: &GameData) -> Option<Rarity> {
    use Rarity::*;
    [
        ("RARITY_NORMAL", Normal),
        ("RARITY_MAGIC", Magic),
        ("RARITY_RARE", Rare),
        ("RARITY_UNIQUE", Unique),
        ("RARITY_GEM", Gem),
        ("RARITY_CURRENCY", Currency),
        ("RARITY_DIVCARD", DivinationCard),
        ("RARITY_QUEST", Quest),
    ]
    .into_iter()
    .find_map(|(key, rarity)| (d.key(key) == Some(text)).then_some(rarity))
}

/// The base in a name with words around it, as magic items have.
fn longest_base<'a>(name: &'a str, d: &GameData) -> Option<&'a str> {
    let mut best = "";
    for i in name.match_indices(' ').map(|(i, _)| i + 1).chain([0]) {
        let tail = &name[i..];
        for end in tail.match_indices(' ').map(|(i, _)| i).chain([tail.len()]) {
            let term = &tail[..end];
            if term.len() > best.len() && d.lookup(term).any(|r| &*r.namespace == "ITEM") {
                best = term;
            }
        }
    }
    (!best.is_empty()).then_some(best)
}

/// Reads one part of the text between two lines of dashes.
fn read_section(item: &mut ParsedItem, section: &[&str], heist: bool, d: &GameData) {
    let (game, rarity) = (item.game, item.rarity);
    // Whether the lines belong to a modifier with a header.
    let mut active = false;
    if game == Game::Poe1 {
        Details::section(item, section, d);
    }
    for &l in section {
        // These two have no section of their own and follow whatever comes last.
        if game == Game::Poe1 && ["ITEM_EATER", "ITEM_EXARCH"].iter().any(|key| d.key(key) == Some(l)) {
            continue;
        }
        let val = |k| d.key(k).and_then(|p| l.strip_prefix(p));
        let eq = |k| d.key(k) == Some(l);
        if l.starts_with('{') && l.ends_with('}') {
            active = true;
            item.modifiers.push(Modifier {
                header: Some(l.into()),
                lines: vec![],
                kind: header_kind(l, d),
            });
            continue;
        }
        let tagged = tag(l);
        if active {
            let m = item.modifiers.last_mut().unwrap();
            if game == Game::Poe1 && ["VEILED_PREFIX", "VEILED_SUFFIX"].iter().any(|key| d.key(key) == Some(l)) {
                // The site searches these by the name in the header.
                m.kind = ModifierKind::Veiled;
                let name = m.header.as_deref().and_then(|header| header.split('"').nth(1)).unwrap_or(l);
                m.lines.push(name.into());
                continue;
            }
            if let Some((line, k)) = tagged {
                m.kind = k;
                m.lines.push(line.into());
            } else if !(l.starts_with('(') && l.ends_with(')')) {
                m.lines.push(l.into());
            }
            continue;
        }
        if let Some((line, kind)) =
            tagged.or_else(|| val("GRANTS_SKILL").map(|_| (l, ModifierKind::Skill)))
        {
            item.modifiers.push(Modifier {
                header: None,
                kind,
                lines: vec![line.into()],
            });
        } else if let Some(s) = val("ITEM_LEVEL") {
            item.item_level = number(s)
        } else if let Some(s) = val("QUALITY") {
            item.quality = number(s)
        } else if let Some(s) = val("STACK_SIZE") {
            item.stack_size = s
                .replace(',', "")
                .split_once('/')
                .and_then(|(a, b)| Some((number(a)?, number(b)?)))
        } else if let Some(s) = val("MAP_TIER").or_else(|| val("WAYSTONE_TIER")) {
            item.map_tier = number(s)
        } else if let Some(s) = val("SOCKETS").filter(|_| game == Game::Poe2) {
            item.details.rune_sockets = s.matches('S').count() as u32;
        } else if rarity == Some(Rarity::Gem) && item.gem_level.is_none() {
            item.gem_level = val("GEM_LEVEL").and_then(number)
        } else if game != Game::Poe1 || !item.details.read(l, heist, d) {
            item.equipment.read(l, d);
        }
        if eq("TWICE_CORRUPTED") {
            item.details.twice_corrupted = true;
        }
        if eq("CORRUPTED") || eq("DOUBLE_CORRUPTED") || eq("TWICE_CORRUPTED") {
            item.corrupted = true;
        }
        if eq("MIRRORED") {
            item.mirrored = true;
        }
        if eq("UNIDENTIFIED") || matches!(l.split(" (").next(), Some("Unidentified" | "미확인"))
        {
            item.unidentified = true;
            if let Some((_, tier)) = l.split_once(" (") {
                item.details.unidentified_tier = tier.find(|c: char| c.is_ascii_digit()).and_then(|at| number(&tier[at..]));
            }
        }
    }
}

/// Looks up what the item is called in English and on the trade site.
fn identify(item: &mut ParsedItem, d: &GameData) {
    use Rarity::*;
    let ns = match item.rarity {
        Some(Unique) if !item.unidentified => "UNIQUE",
        Some(Gem) => "GEM",
        Some(DivinationCard) => "DIVINATION_CARD",
        _ => "ITEM",
    };
    let query = if ns == "UNIQUE" {
        item.name.clone()
    } else {
        item.base_type.clone()
    };
    let base_record = d
        .lookup(&item.base_type)
        .find(|r| &*r.namespace == if item.rarity == Some(Gem) { "GEM" } else { "ITEM" });
    let base_ref = base_record.map(|r| &*r.ref_name);
    item.category = base_record.and_then(|r| r.category);
    if item.game == Game::Poe1 {
        item.details.look_up(base_record, d);
    }
    if let Some(r) = d
        .lookup(&query)
        .filter(|r| &*r.namespace == ns)
        .min_by_key(|r| r.unique_base() != base_ref)
    {
        item.ref_name = r.ref_name.to_string();
        item.trade_disc = r.trade_disc.as_deref().map(String::from);
        item.unique_base = r.unique_base().map(String::from);
    } else {
        item.ref_name = query;
    }
}

fn tag(l: &str) -> Option<(&str, ModifierKind)> {
    use ModifierKind::*;
    let (line, t) = l.strip_suffix(')')?.rsplit_once(" (")?;
    Some((
        line,
        match t {
            "implicit" => Implicit,
            "rune" => Rune,
            "enchant" => Enchant,
            "crafted" => Crafted,
            "fractured" => Fractured,
            "desecrated" => Desecrated,
            _ => return None,
        },
    ))
}
fn header_kind(l: &str, d: &GameData) -> ModifierKind {
    use ModifierKind::*;
    let h = l[1..].trim_start();
    for (key, k) in [
        ("IMPLICIT_MODIFIER", Implicit),
        ("CORRUPTED_IMPLICIT", Implicit),
        ("CRAFTED_PREFIX", Crafted),
        ("CRAFTED_SUFFIX", Crafted),
        ("CRAFTED_MODIFIER", Crafted),
        ("FRACTURED_PREFIX", Fractured),
        ("FRACTURED_SUFFIX", Fractured),
        ("FRACTURED_MODIFIER", Fractured),
        ("DESECRATED_MODIFIER", Desecrated),
    ] {
        if d.key(key).is_some_and(|p| h.starts_with(p)) {
            return k;
        }
    }
    Explicit
}
