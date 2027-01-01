//! What only some PoE1 items have: links, influences, map properties, heist jobs and the like.

use crate::{GameData, ModifierKind, ParsedItem, Rarity};
use core_types::StatLine;

/// A name as shown, and in English.
#[derive(Debug, Clone, PartialEq)]
pub struct Named {
    pub name: String,
    pub ref_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AreaValue {
    AtlasDrops,
    Quantity,
    Rarity,
    PackSize,
    MoreMaps,
    MoreScarabs,
    MoreCurrency,
    MoreCards,
    Sulphur,
}

const AREA_VALUES: [(&str, AreaValue); 10] = [
    ("MAP_ATLAS_DROPS", AreaValue::AtlasDrops),
    ("MAP_ITEM_QUANTITY", AreaValue::Quantity),
    ("MAP_ITEM_RARITY", AreaValue::Rarity),
    ("MAP_MONSTER_PACK_SIZE", AreaValue::PackSize),
    ("MAP_MORE_MAPS", AreaValue::MoreMaps),
    // Since 3.30 the site counts threads as scarabs.
    ("MAP_MORE_THREADS", AreaValue::MoreScarabs),
    ("MAP_MORE_SCARABS", AreaValue::MoreScarabs),
    ("MAP_MORE_CURRENCY", AreaValue::MoreCurrency),
    ("MAP_MORE_DIVINATION_CARDS", AreaValue::MoreCards),
    ("CHART_SULPHUR", AreaValue::Sulphur),
];
/// Named as the trade site does.
const INFLUENCES: [(&str, &str); 6] = [
    ("INFLUENCE_SHAPER", "shaper"),
    ("INFLUENCE_ELDER", "elder"),
    ("INFLUENCE_CRUSADER", "crusader"),
    ("INFLUENCE_HUNTER", "hunter"),
    ("INFLUENCE_REDEEMER", "redeemer"),
    ("INFLUENCE_WARLORD", "warlord"),
];
const SLOTS: [(&str, &str); 4] = [
    ("VISCERA_SLOT_HEAD", "viscera.head"),
    ("VISCERA_SLOT_ARM", "viscera.arm"),
    ("VISCERA_SLOT_BODY", "viscera.body"),
    ("VISCERA_SLOT_LEG", "viscera.leg"),
];
const JOBS: [(&str, &str); 9] = [
    ("HEIST_JOB_LOCKPICKING", "heist_lockpicking"),
    ("HEIST_JOB_BRUTEFORCE", "heist_brute_force"),
    ("HEIST_JOB_PERCEPTION", "heist_perception"),
    ("HEIST_JOB_DEMOLITION", "heist_demolition"),
    ("HEIST_JOB_COUNTERTHAUMATURGY", "heist_counter_thaumaturgy"),
    ("HEIST_JOB_TRAPDISARMAMENT", "heist_trap_disarmament"),
    ("HEIST_JOB_AGILITY", "heist_agility"),
    ("HEIST_JOB_DECEPTION", "heist_deception"),
    ("HEIST_JOB_ENGINEERING", "heist_engineering"),
];

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Details {
    /// Only 5 and 6 matter.
    pub links: Option<u32>,
    pub white_sockets: u32,
    /// Sockets for runes, filled or not. PoE2 only.
    pub rune_sockets: u32,
    pub influences: Vec<&'static str>,
    pub synthesised: bool,
    pub split: bool,
    pub foil: bool,
    pub foulborn: bool,
    pub vestigial: bool,
    pub fated: bool,
    pub unmodifiable: bool,
    pub twice_corrupted: bool,
    pub unidentified_tier: Option<u32>,
    pub memory_strands: Option<u32>,
    pub talisman: bool,
    pub area_level: Option<u32>,
    /// The trade site's category for a body part.
    pub viscera_slot: Option<&'static str>,
    /// The map area, with the trade site's code for it.
    pub area: Option<(String, String)>,
    pub area_values: Vec<(AreaValue, u32)>,
    pub reward: Option<Named>,
    pub vaal: Option<Named>,
    /// The plain gem of a transfigured one.
    pub plain_gem: Option<Named>,
    pub max_gem_level: Option<u32>,
    /// The trade site's name of the job, and its level.
    pub job: Option<(&'static str, u32)>,
    pub priceless: bool,
    /// Revealed and all wings.
    pub wings: Option<(u32, u32)>,
    /// Lowest and highest base value: armour, evasion, energy shield, ward.
    pub base_defences: [Option<(f64, f64)>; 4],
}

/// The number at the start of a value such as "+52% (augmented)".
fn number(text: &str) -> Option<u32> {
    let text = text.trim_start_matches('+');
    text[..text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len())].parse().ok()
}

fn named(record: &crate::Record) -> Named {
    Named { name: record.name.to_string(), ref_name: record.ref_name.to_string() }
}

/// Prefixes that are not part of the name the trade site knows.
pub(crate) fn strip_names(item: &mut ParsedItem, single: bool, d: &GameData) {
    let known = |name: &str| d.lookup(name).any(|r| &*r.namespace == "ITEM");
    let unique = item.rarity == Some(Rarity::Unique);
    if unique
        && !single
        && let Some(name) = d.inside("FOULBORN_NAME", &item.name)
    {
        item.name = name.into();
        item.details.foulborn = true;
    }
    if unique
        && !single
        && let Some(base) = d.inside("VESTIGIAL_NAME", &item.base_type)
    {
        item.base_type = base.into();
        item.details.vestigial = true;
    }
    // "Fated End" is a unique with that very name.
    if matches!(item.rarity, Some(Rarity::Normal | Rarity::Magic | Rarity::Rare | Rarity::Unique))
        && !known(&item.base_type)
        && let Some(base) = d.inside("ITEM_FATED", &item.base_type)
        && (!unique || !single || known(base))
    {
        item.base_type = base.into();
        item.details.fated = true;
    }
}

impl Details {
    /// Reads a line outside the modifiers. True when it means something here.
    pub(crate) fn read(&mut self, line: &str, class_is_heist: bool, d: &GameData) -> bool {
        let value = |key| d.key(key).and_then(|label| line.strip_prefix(label));
        let is = |key| d.key(key) == Some(line);
        if let Some((_, kind)) = AREA_VALUES.iter().find(|(key, _)| value(key).is_some()) {
            let label = AREA_VALUES.iter().find_map(|(key, _)| value(key));
            self.area_values.extend(label.and_then(number).map(|n| (*kind, n)));
        } else if let Some((_, influence)) = INFLUENCES.iter().find(|(key, _)| is(key)) {
            self.influences.push(influence);
        } else if let Some((_, slot)) = SLOTS.iter().find(|(key, _)| is(key)) {
            self.viscera_slot = Some(slot);
        } else if let Some(sockets) = value("SOCKETS") {
            self.white_sockets = sockets.matches('W').count() as u32;
            self.links = sockets.split_whitespace().map(|group| group.split('-').count() as u32).max().filter(|n| *n >= 5);
        } else if let Some(text) = value("MEMORY_STRANDS") {
            self.memory_strands = number(text);
        } else if let Some(text) = value("AREA_LEVEL") {
            self.area_level = number(text);
        } else if value("TALISMAN_TIER").is_some() {
            self.talisman = true;
        } else if let Some(name) = value("MAP_AREA") {
            self.set_area(name, d);
        } else if let Some(name) = d.inside("MAP_COMPLETION_REWARD", line) {
            self.reward = d.lookup(name).find(|r| &*r.namespace == "UNIQUE").map(named);
        } else if let Some(text) = value("HEIST_WINGS_REVEALED") {
            self.wings = text.split_once('/').and_then(|(open, all)| Some((number(open)?, number(all)?)));
        } else if is("SECTION_SYNTHESISED") {
            self.synthesised = true;
        } else if is("SPLIT") {
            self.split = true;
        } else if is("FOIL_UNIQUE") {
            self.foil = true;
        } else if is("UNMODIFIABLE") {
            self.unmodifiable = true;
        } else if class_is_heist && d.key("HEIST_TARGET_PRICELESS").is_some_and(|text| line.ends_with(&format!("({text})"))) {
            self.priceless = true;
        } else if class_is_heist && let Some((name, job)) = JOBS.iter().find_map(|(key, job)| Some((d.key(key)?, *job)).filter(|(name, _)| line.contains(name))) {
            // "Requires Agility (Level 5)", in Korean "민첩함 필요(5레벨)".
            let Some((_, rest)) = line.split_once(name) else { return false };
            let digits = rest.find(|c: char| c.is_ascii_digit()).and_then(|at| number(&rest[at..]));
            self.job = digits.map(|level| (job, level));
        } else {
            return false;
        }
        true
    }

    fn set_area(&mut self, name: &str, d: &GameData) {
        self.area = d
            .lookup(name)
            .find(|r| &*r.namespace == "AREA")
            .and_then(|r| Some((r.name.to_string(), r.trade_disc.as_deref()?.to_string())));
    }

    /// Whole sections that have no label of their own.
    pub(crate) fn section(item: &mut ParsedItem, section: &[&str], d: &GameData) {
        let Some(first) = section.first() else { return };
        let add = |item: &mut ParsedItem, kind, lines: &[&str]| {
            for line in lines {
                let line = line.strip_suffix(" (implicit)").unwrap_or(line);
                item.modifiers.push(crate::Modifier { header: None, kind, lines: vec![line.into()] });
            }
        };
        if item.rarity == Some(Rarity::Gem) {
            if section.len() == 1 {
                let gem = d.lookup(first).find(|r| &*r.namespace == "GEM");
                match gem {
                    Some(gem) if *gem.name != *item.base_type => item.details.vaal = Some(named(gem)),
                    // Most of these are descriptions; only known modifiers are kept later.
                    _ => add(item, ModifierKind::Imbued, section),
                }
            }
            return;
        }
        match item.ref_name.as_str() {
            "Chronicle of Atzoatl" if d.key("INCURSION_OPEN") == Some(first) => {
                let open = section[1..].split(|line| d.key("INCURSION_OBSTRUCTED") == Some(line)).next().unwrap_or_default();
                add(item, ModifierKind::Pseudo, open);
            }
            "Mirrored Tablet" if section.len() >= 8 => add(item, ModifierKind::Pseudo, section),
            // The name of the area comes first.
            "Expedition Logbook" if section.len() >= 3 => add(item, ModifierKind::Pseudo, &section[1..2]),
            "Mercenary Warrant" => add(item, ModifierKind::Pseudo, section),
            _ if item.category == Some("Chart") && section.iter().any(|line| d.key("AREA_LEVEL").is_some_and(|label| line.starts_with(label))) => {
                item.details.set_area(first, d);
            }
            _ => {}
        }
    }

    /// Adds what the data file knows about the base or the gem.
    pub(crate) fn look_up(&mut self, base: Option<&crate::Record>, d: &GameData) {
        let Some(base) = base else { return };
        self.base_defences = base.defences();
        if let Some(gem) = &base.gem {
            self.max_gem_level = gem.max_level;
            self.plain_gem = gem.normal_variant.as_deref().and_then(|name| d.by_ref("GEM", name)).map(named);
        }
    }
}

/// The local modifiers behind each defence: added numbers and percentages.
const DEFENCES: [(&[&str], &[&str]); 4] = [
    (&["3484657501", "809229260"], &["1062208444", "2866361420", "3321629045", "2451402625", "3523867985"]),
    (&["53045048", "2144192055"], &["124859000", "2106365538", "2451402625", "1999113824", "3523867985"]),
    (&["4052037485", "3489782002"], &["4015621042", "3321629045", "1999113824", "3523867985"]),
    (&["774059442"], &["830161081"]),
];

impl ParsedItem {
    /// How well the base itself rolled, from 0 to 100. The same for all its defences.
    pub fn base_percentile(&self, lines: &[StatLine]) -> Option<f64> {
        let e = &self.equipment;
        let shown = [e.armour, e.evasion, e.energy_shield, e.ward];
        let has = |line: &StatLine, ids: &[&str]| {
            line.trade_ids.iter().any(|id| id.split_once(".stat_").is_some_and(|(_, stat)| ids.contains(&stat)))
        };
        let sum = |ids: &[&str]| -> f64 { lines.iter().filter(|line| has(line, ids)).filter_map(|line| Some(line.roll?.value)).sum() };
        (0..4).find_map(|i| {
            let (total, (low, high)) = (shown[i]?, self.details.base_defences[i]?);
            // "Quality does not increase Defences"
            let quality = if lines.iter().any(|line| has(line, &["2677401098"])) { 0.0 } else { f64::from(self.quality.unwrap_or(0)) };
            let (flat, percent) = DEFENCES[i];
            let base = total / (1.0 + quality / 100.0) / (1.0 + sum(percent) / 100.0) - sum(flat);
            (high > low && base.is_finite()).then(|| ((base - low) / (high - low) * 100.0).round().clamp(0.0, 100.0))
        })
    }
}
