//! What to search for: the editable conditions made from an item. No I/O and no UI here.

use core_types::{Better, Game, Roll, StatFilter, StatKind, StatLine};
use item::{AreaValue, ParsedItem, Rarity};
use trade::{EquipmentFilter, FilterValue, ItemFilters, MoreFilter, Query, Status};

use crate::poe1;
use crate::settings::{self, t};

/// Percent a listing may be worse than the item. The user sets it for everything except items compared almost exactly (white bases, flasks, unidentified items).
const EXACT_RANGE: f64 = 2.0;

pub struct StatRow {
    pub line: StatLine,
    pub enabled: bool,
    /// Whether a crafted, desecrated or fractured modifier may also be an ordinary one. None: there is no choice.
    pub any_kind: Option<bool>,
    /// What a total includes that its name does not say.
    pub note: Option<String>,
    /// As the text shows them: "14% 감소" is edited as 14 although the roll is -14.
    pub min: Option<f64>,
    pub max: Option<f64>,
}

/// Between the item's sign and the shown one; its own inverse.
fn flip(negated: bool, (min, max): (Option<f64>, Option<f64>)) -> (Option<f64>, Option<f64>) {
    let negate = |value: f64| 0.0 - value;
    if negated { (max.map(negate), min.map(negate)) } else { (min, max) }
}

impl StatRow {
    /// The roll as shown, if there is one.
    pub fn value(&self) -> Option<f64> {
        self.line.roll.map(|roll| if self.line.negated { -roll.value } else { roll.value })
    }

    /// The PoE2 site finds every kind under the id of the ordinary modifier.
    fn trade_ids(&self) -> Vec<String> {
        let ids = self.line.trade_ids.iter();
        match self.any_kind {
            Some(true) => ids.map(|id| id.split_once('.').map_or(id.clone(), |(_, stat)| format!("explicit.{stat}"))).collect(),
            _ => ids.cloned().collect(),
        }
    }

    /// Lines the trade site does not know cannot be searched.
    pub fn searchable(&self) -> bool {
        !self.line.trade_ids.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Property {
    ItemLevel,
    Quality,
    GemLevel,
    MapTier,
    Dps,
    PhysicalDps,
    ElementalDps,
    Attacks,
    Crit,
    Armour,
    Evasion,
    EnergyShield,
    Ward,
    Block,
    Links,
    WhiteSockets,
    RuneSockets,
    AreaLevel,
    UnidentifiedTier,
    /// The trade site's name of a heist job.
    Job(&'static str),
    WingsRevealed,
    WingsTotal,
    BasePercentile,
    MemoryStrands,
    Area(AreaValue),
    Modifiers,
}

impl Property {
    pub fn label(self) -> &'static str {
        match self {
            Self::ItemLevel => t("아이템 레벨", "Item level"),
            Self::Quality => t("퀄리티", "Quality"),
            Self::GemLevel => t("젬 레벨", "Gem level"),
            Self::MapTier => t("지도 등급", "Map tier"),
            Self::Dps => t("총 DPS", "Total DPS"),
            Self::PhysicalDps => t("물리 DPS", "Physical DPS"),
            Self::ElementalDps => t("원소 DPS", "Elemental DPS"),
            Self::Attacks => t("초당 공격 횟수", "Attacks per second"),
            Self::Crit => t("치명타 확률", "Critical chance"),
            Self::Armour => t("방어도", "Armour"),
            Self::Evasion => t("회피", "Evasion"),
            Self::EnergyShield => t("에너지 보호막", "Energy shield"),
            Self::Ward => t("수호", "Ward"),
            Self::Block => t("막기 확률", "Block chance"),
            Self::Links => t("연결", "Links"),
            Self::WhiteSockets => t("흰 홈", "White sockets"),
            Self::RuneSockets => t("홈", "Sockets"),
            Self::AreaLevel => t("지역 레벨", "Area level"),
            Self::UnidentifiedTier => t("미확인 등급", "Unidentified tier"),
            Self::Job(job) => match job {
                "heist_lockpicking" => t("자물쇠 따기", "Lockpicking"),
                "heist_brute_force" => t("완력", "Brute force"),
                "heist_perception" => t("통찰력", "Perception"),
                "heist_demolition" => t("파괴 공작", "Demolition"),
                "heist_counter_thaumaturgy" => t("반-마석학", "Counter-thaumaturgy"),
                "heist_trap_disarmament" => t("덫 해제", "Trap disarmament"),
                "heist_agility" => t("민첩함", "Agility"),
                "heist_deception" => t("기만", "Deception"),
                _ => t("공학", "Engineering"),
            },
            Self::WingsRevealed => t("드러난 부속 건물", "Wings revealed"),
            Self::WingsTotal => t("전체 부속 건물", "Total wings"),
            Self::BasePercentile => t("기본 수치 백분위", "Base percentile"),
            Self::MemoryStrands => t("기억 가닥", "Memory strands"),
            Self::Area(value) => match value {
                AreaValue::AtlasDrops => t("아틀라스 획득물", "Atlas drops"),
                AreaValue::Quantity => t("아이템 수량", "Item quantity"),
                AreaValue::Rarity => t("아이템 희귀도", "Item rarity"),
                AreaValue::PackSize => t("무리 규모", "Pack size"),
                AreaValue::MoreMaps => t("지도 더 많음", "More maps"),
                AreaValue::MoreScarabs => t("갑충석 더 많음", "More scarabs"),
                AreaValue::MoreCurrency => t("화폐 더 많음", "More currency"),
                AreaValue::MoreCards => t("점술 카드 더 많음", "More divination cards"),
                AreaValue::Sulphur => t("유황", "Sulphur"),
            },
            Self::Modifiers => t("속성 수", "Modifiers"),
        }
    }

    /// Totals show their value, because the item itself does not.
    pub fn text(self, value: f64) -> String {
        let label = self.label();
        match self {
            _ if self.is_basic() => label.into(),
            Self::Attacks => format!("{label} {value:.2}"),
            Self::Crit => format!("{label} {value:.2}%"),
            Self::Block => format!("{label} {value}%"),
            _ => format!("{label} {value:.0}"),
        }
    }

    /// Shown as a small button above the modifiers; the others are rows of their own.
    pub fn is_basic(self) -> bool {
        self.equipment_key().is_none()
    }

    /// Where the trade site keeps a property that is neither basic nor a total.
    fn site(self) -> Option<(&'static str, &'static str)> {
        Some(match self {
            Self::Links => ("socket_filters", "links"),
            Self::AreaLevel => ("map_filters", "area_level"),
            Self::UnidentifiedTier => ("misc_filters", "unidentified_tier"),
            Self::Job(job) => ("heist_filters", job),
            Self::WingsRevealed => ("heist_filters", "heist_wings"),
            Self::WingsTotal => ("heist_filters", "heist_max_wings"),
            Self::BasePercentile => ("armour_filters", "base_defence_percentile"),
            Self::MemoryStrands => ("misc_filters", "memory_level"),
            Self::Area(AreaValue::Quantity) => ("map_filters", "map_iiq"),
            Self::Area(AreaValue::Rarity) => ("map_filters", "map_iir"),
            Self::Area(AreaValue::PackSize) => ("map_filters", "map_packsize"),
            Self::Area(AreaValue::Sulphur) => ("map_filters", "chart_sulphur"),
            _ => return None,
        })
    }

    /// Some properties are searched like modifiers.
    fn stat_id(self) -> Option<&'static str> {
        Some(match self {
            Self::Area(AreaValue::MoreMaps) => "pseudo.pseudo_map_more_map_drops",
            Self::Area(AreaValue::MoreScarabs) => "pseudo.pseudo_map_more_scarab_drops",
            Self::Area(AreaValue::MoreCurrency) => "pseudo.pseudo_map_more_currency_drops",
            Self::Area(AreaValue::MoreCards) => "pseudo.pseudo_map_more_card_drops",
            Self::Modifiers => "pseudo.pseudo_number_of_affix_mods",
            _ => return None,
        })
    }

    /// The trade site's name of a weapon or defence total.
    fn equipment_key(self) -> Option<&'static str> {
        Some(match self {
            Self::Dps => "dps",
            Self::PhysicalDps => "pdps",
            Self::ElementalDps => "edps",
            Self::Attacks => "aps",
            Self::Crit => "crit",
            Self::Armour => "ar",
            Self::Evasion => "ev",
            Self::EnergyShield => "es",
            Self::Ward => "ward",
            Self::Block => "block",
            _ => return None,
        })
    }
}

pub struct PropertyRow {
    pub property: Property,
    pub value: f64,
    pub enabled: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

/// What a [`Flag`] adds to the search.
#[derive(Clone, Debug, PartialEq)]
pub enum Sends {
    /// Group, key and option of the trade site.
    Option(&'static str, &'static str, String),
    Rarity(&'static str),
    Stat(String),
    /// At least one of these stats, once.
    Any(Vec<String>),
    /// Leave out listings with this stat.
    Not(String),
    /// The map area, by the site's code, with the kind of blight.
    Area(String, String),
}

/// A condition that is on or off.
#[derive(Clone, Debug)]
pub struct Flag {
    pub label: String,
    pub enabled: bool,
    /// Always sent and never shown.
    pub hidden: bool,
    pub sends: Sends,
}

/// Which listings count, whatever the item is. The keys are the trade site's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Market {
    pub status: Status,
    /// Listed within this time.
    pub listed: Option<&'static str>,
    pub currency: Option<&'static str>,
}

impl Market {
    /// Old listings and sellers who do not answer make prices look lower than they are.
    pub const STATUS: Status = Status::Merchant;
    pub const LISTED: Option<&'static str> = Some("3days");

    /// Whether `widen` finds more.
    pub fn narrow(&self) -> bool {
        self.status == Status::Merchant || self.status == Status::Available && self.listed.is_some()
    }

    /// Everything that can be bought now, however old.
    pub fn widen(&mut self) {
        (self.status, self.listed) = (Status::Available, None);
    }
}

pub fn times() -> [(Option<&'static str>, &'static str); 7] {
    [
        (None, t("등록 기간 제한 없음", "Listed any time")),
        (Some("1day"), t("하루 안에 등록", "Listed within a day")),
        (Some("3days"), t("3일 안에 등록", "Within 3 days")),
        (Some("1week"), t("1주 안에 등록", "Within a week")),
        (Some("2weeks"), t("2주 안에 등록", "Within 2 weeks")),
        (Some("1month"), t("한 달 안에 등록", "Within a month")),
        (Some("2months"), t("두 달 안에 등록", "Within 2 months")),
    ]
}

/// What sellers can ask for. The two games price in different orbs.
pub fn currencies(game: Game) -> Vec<(Option<&'static str>, &'static str)> {
    let any = (None, t("모든 화폐", "Any currency"));
    let divine = (Some("divine"), t("신성한 오브만", "Divine orbs only"));
    let chaos = (Some("chaos"), t("카오스 오브만", "Chaos orbs only"));
    match game {
        Game::Poe1 => vec![any, chaos, divine, (Some("chaos_divine"), t("카오스와 신성한 오브", "Chaos and divine"))],
        Game::Poe2 => vec![
            any,
            (Some("exalted"), t("엑잘티드 오브만", "Exalted orbs only")),
            divine,
            chaos,
            (Some("exalted_divine"), t("엑잘티드와 신성한 오브", "Exalted and divine")),
        ],
    }
}

pub struct Toggle {
    pub value: bool,
    pub enabled: bool,
}

pub struct Filters {
    pub game: Game,
    pub market: Market,
    name: Option<String>,
    /// The base as the trade site calls it.
    base_query: Option<String>,
    discriminator: Option<String>,
    pub base_type: Option<String>,
    pub base_enabled: bool,
    /// The user cannot choose between base and category.
    base_fixed: bool,
    /// Searched when the base is left out.
    category: Option<String>,
    rarity: Option<&'static str>,
    pub flags: Vec<Flag>,
    /// Rare and magic equipment has no useful price until a stat is picked.
    needs_stat: bool,
    /// Whether the item is searched as something to craft on. `None` where that is no choice.
    pub base: Option<bool>,
    /// The conditions of a magic or rare item for the opposite of `base`.
    other: Option<Box<Filters>>,
    /// Sums over several modifiers.
    pub totals: Vec<StatRow>,
    pub stats: Vec<StatRow>,
    pub properties: Vec<PropertyRow>,
    /// Search only for items with this corrupted state.
    pub corrupted: Option<Toggle>,
    mirrored: Option<bool>,
    identified: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Gear,
    Jewellery,
    Jewel,
    Flask,
    /// Relics, tablets and idols: every modifier counts.
    Special,
    Viscera,
    Map,
    Gem,
    /// Logbooks, temples and the like, searched by what is in them.
    Area,
    Heist,
    /// Currency, cards, fragments: the name says everything.
    Plain,
}

fn kind(item: &ParsedItem) -> Kind {
    match item.rarity {
        Some(Rarity::Gem) => return Kind::Gem,
        Some(Rarity::Currency | Rarity::DivinationCard | Rarity::Quest) => return Kind::Plain,
        _ => {}
    }
    if ["Chronicle of Atzoatl", "Mirrored Tablet", "Expedition Logbook", "Forbidden Tome", "Mercenary Warrant"]
        .contains(&item.ref_name.as_str())
    {
        return Kind::Area;
    }
    if let Some(category) = item.trade_category() {
        return match category {
            "viscera" => Kind::Viscera,
            "heistmission.contract" | "heistmission.blueprint" => Kind::Heist,
            "map.fragment" => Kind::Plain,
            "map" | "map.waystone" => Kind::Map,
            "flask" | "flask.charm" | "tincture" => Kind::Flask,
            "map.tablet" | "sanctum.relic" | "idol" | "azmeri.charm" => Kind::Special,
            _ if category.starts_with("jewel") => Kind::Jewel,
            _ if category.starts_with("accessory") => Kind::Jewellery,
            _ => Kind::Gear,
        };
    }
    // The data file does not know this item, so its own text has to do.
    let is = |names: &[&str]| names.iter().any(|name| item.item_class.contains(name));
    match item.rarity {
        _ if is(&["살덩이", "Viscera"]) => Kind::Viscera,
        None => Kind::Plain,
        _ if is(&["조각", "Fragment", "중첩", "Stackable"]) => Kind::Plain,
        _ if item.map_tier.is_some() || is(&["지도", "Map", "경로석", "Waystone"]) => Kind::Map,
        _ if is(&["플라스크", "Flask", "호신부", "Charm", "팅크", "Tincture"]) => Kind::Flask,
        _ if is(&["주얼", "Jewel"]) => Kind::Jewel,
        _ if is(&["유물", "Relic", "서판", "Tablet", "우상", "Idol"]) => Kind::Special,
        _ if is(&["목걸이", "Amulet", "반지", "Ring", "허리띠", "Belt"]) => Kind::Jewellery,
        _ => Kind::Gear,
    }
}

fn equipment(kind: Kind) -> bool {
    matches!(kind, Kind::Gear | Kind::Jewellery | Kind::Jewel | Kind::Flask | Kind::Special)
}

/// Compared as a base or a simple item instead of by its rolled stats.
/// Magic and rare items can be too, which is up to the user.
fn exact(item: &ParsedItem, kind: Kind) -> bool {
    item.rarity != Some(Rarity::Unique)
        && (item.unidentified || item.rarity == Some(Rarity::Normal) || matches!(kind, Kind::Flask | Kind::Special))
}

fn variable(line: &StatLine) -> bool {
    line.roll.and_then(|roll| roll.range).is_some_and(|(min, max)| min < max)
}

/// Rounds down or up, keeping decimals only where they matter.
pub fn round(value: f64, fractional: bool, up: bool) -> f64 {
    let scale = match value.abs() {
        size if !fractional || size >= 10.0 => 1.0,
        size if size < 2.3 => 100.0,
        _ => 10.0,
    };
    // The small shift hides binary noise such as 4.999999.
    let scaled = value * scale;
    let rounded = if up { (scaled - 1e-6).ceil() } else { (scaled + 1e-6).floor() };
    rounded / scale + 0.0
}

fn limits(item: &ParsedItem, kind: Kind, exact: bool, line: &StatLine, range: f64) -> (Option<f64>, Option<f64>) {
    let Some(roll) = line.roll else { return (None, None) };
    let (low, high) = roll.range.unwrap_or((roll.value, roll.value));
    let unique = item.rarity == Some(Rarity::Unique);
    if line.better == Better::Neither {
        return (Some(roll.value), Some(roll.value));
    }
    // A fixed value is the same on every copy of the unique.
    if unique && low == high {
        return (None, None);
    }
    let higher = line.better == Better::Higher;
    let perfect = low < high && if higher { roll.value >= high } else { roll.value <= low };
    let magic = item.rarity == Some(Rarity::Magic);
    let percent = if item.ref_name == "Mirrored Tablet" {
        0.0
    } else if magic && (item.corrupted || item.mirrored) || (unique || magic && kind == Kind::Jewel) && perfect {
        0.0
    } else if exact {
        EXACT_RANGE.min(range)
    } else {
        range
    };
    let delta = if unique { high - low } else { roll.value.abs() } * percent / 100.0;
    let fractional = [roll.value, low, high].iter().any(|value| value.fract() != 0.0);
    // Without a range the roll is the only possible value.
    if higher {
        (Some(round(roll.value - delta, fractional, false).max(round(low, fractional, false))), None)
    } else {
        (None, Some(round(roll.value + delta, fractional, true).min(round(high, fractional, true))))
    }
}

/// Uniques start with what tells two copies apart. The same in both games.
fn unique_stats(item: &ParsedItem, kind: Kind, rows: &mut [StatRow]) {
    let base_implicit =
        |line: &StatLine| line.kind == StatKind::Implicit && !item.corrupted && kind != Kind::Jewel;
    let shown = |line: &StatLine| (variable(line) || line.better == Better::Neither) && !base_implicit(line);
    let few = rows.iter().filter(|row| row.searchable() && shown(&row.line)).count() <= 3;
    for row in rows {
        let line = &row.line;
        row.enabled = !base_implicit(line)
            && (line.better == Better::Neither || item.corrupted && line.roll.is_some() || few && shown(line));
    }
}

/// Fixed choices define what an item is, except a passive anointed on jewellery.
fn chosen(kind: Kind, line: &StatLine) -> bool {
    line.better == Better::Neither && !(kind == Kind::Jewellery && line.kind == StatKind::Enchant)
}

/// Tier 1 is the best in both games.
fn top_tier(item: &ParsedItem, line: &StatLine) -> bool {
    line.kind == StatKind::Explicit
        && item.rarity == Some(Rarity::Magic)
        && line.tier.is_some_and(|tier| tier <= 2)
}

fn poe1_stat(item: &ParsedItem, kind: Kind, exact: bool, line: &StatLine) -> bool {
    if let Some(chosen) = poe1::chosen(item, line) {
        return chosen;
    }
    match kind {
        Kind::Gem => line.kind == StatKind::Imbued,
        Kind::Heist => matches!(line.kind, StatKind::Implicit | StatKind::Enchant),
        Kind::Map if item.rarity == Some(Rarity::Rare) && !item.unidentified => match line.kind {
            StatKind::Enchant => true,
            // What the map contains, such as a guardian or citadel.
            _ => poe1::map_content(line),
        },
        Kind::Viscera => line.kind == StatKind::Implicit,
        Kind::Special => true,
        _ if kind == Kind::Map || exact => match line.kind {
            StatKind::Explicit => kind != Kind::Map && top_tier(item, line),
            StatKind::Implicit | StatKind::Enchant | StatKind::Fractured => true,
            _ => false,
        },
        _ => chosen(kind, line),
    }
}

fn poe2_stat(item: &ParsedItem, kind: Kind, exact: bool, line: &StatLine) -> bool {
    match kind {
        Kind::Special => true,
        Kind::Map => false,
        _ if exact => line.kind == StatKind::Fractured || top_tier(item, line) || chosen(kind, line),
        _ => chosen(kind, line),
    }
}

fn poe1_property(item: &ParsedItem, kind: Kind, exact: bool, property: Property, value: u32) -> Option<(u32, bool)> {
    match property {
        Property::ItemLevel => item_level(item, kind, exact, value, 86),
        Property::Quality => quality(item, kind, exact, value),
        Property::GemLevel => {
            Some((value, value >= item.details.max_gem_level.unwrap_or(20)))
        }
        Property::MapTier => Some((value, true)),
        _ => None,
    }
}

fn poe2_property(item: &ParsedItem, kind: Kind, exact: bool, property: Property, value: u32) -> Option<(u32, bool)> {
    match property {
        // Nothing above 82 changes the modifiers an item can get.
        Property::ItemLevel => item_level(item, kind, exact, value, 82),
        Property::Quality => quality(item, kind, exact, value),
        Property::RuneSockets => (exact && value > 0).then_some((value, value > usual_sockets(item)?)),
        Property::GemLevel => Some((value, value >= 20)),
        Property::MapTier => Some((value, true)),
        _ => None,
    }
}

/// The most rune sockets that crafting gives an item. More of them make a base exceptional.
fn usual_sockets(item: &ParsedItem) -> Option<u32> {
    let category = item.trade_category()?;
    Some(match category {
        "armour.chest" | "weapon.twoaxe" | "weapon.twomace" | "weapon.twosword" | "weapon.crossbow" | "weapon.bow"
        | "weapon.warstaff" | "weapon.staff" | "weapon.talisman" | "weapon.trap" => 2,
        _ if category.starts_with("armour.") || category.starts_with("weapon.") => 1,
        _ => return None,
    })
}

/// Whether someone who crafts may want a magic or rare item for its base alone.
fn has_base_value(item: &ParsedItem, kind: Kind, lines: &[StatLine]) -> bool {
    let magic = item.rarity == Some(Rarity::Magic);
    if !(magic || item.rarity == Some(Rarity::Rare)) || item.unidentified || item.corrupted || item.mirrored {
        return false;
    }
    let (gear, magic_jewel) = (matches!(kind, Kind::Gear | Kind::Jewellery), magic && kind == Kind::Jewel);
    if item.game == Game::Poe2 {
        return gear || magic_jewel;
    }
    let (has, details) = (|kind| lines.iter().any(|line| line.kind == kind), &item.details);
    // Bases are sold with a quality above 20, and dropped ones can have less.
    let finished = has(StatKind::Crafted) || item.quality == Some(20) && details.memory_strands.is_none();
    let special = details.synthesised || has(StatKind::Fractured) || !details.influences.is_empty();
    let cluster = item.trade_category() == Some("jewel.cluster");
    !finished && (gear && (special || item.item_level >= Some(82)) || kind == Kind::Jewel && special || cluster || magic_jewel)
}

/// Whether a modifier of a magic or rare item stays when only its base counts.
fn belongs_to_base(item: &ParsedItem, line: &StatLine, fractured: bool) -> bool {
    match line.kind {
        StatKind::Fractured | StatKind::Enchant | StatKind::Imbued => true,
        StatKind::Implicit => item.details.influences.is_empty() && !fractured,
        StatKind::Explicit => item.rarity == Some(Rarity::Magic) && item.trade_category() != Some("jewel.cluster"),
        _ => false,
    }
}

fn item_level(item: &ParsedItem, kind: Kind, exact: bool, value: u32, cap: u32) -> Option<(u32, bool)> {
    match kind {
        _ if item.rarity == Some(Rarity::Unique) => None,
        // Incubators, uncut gems and the like are priced by level.
        Kind::Plain => Some((value, true)),
        Kind::Gear | Kind::Jewellery => Some((value.min(cap), exact)),
        Kind::Flask => Some((value.min(cap), false)),
        _ => None,
    }
}

fn quality(item: &ParsedItem, kind: Kind, exact: bool, value: u32) -> Option<(u32, bool)> {
    match kind {
        Kind::Gem => Some((value, value >= if item.trade_disc.is_some() { 20 } else { 16 })),
        Kind::Flask => (value >= 20).then_some((value, value > 20)),
        // Players reach 20 themselves, so only more than that is worth something on a base.
        Kind::Gear => (value >= 20).then_some((value, value > 20 && exact)),
        _ => None,
    }
}

/// Weapon and defence totals. One that prices the item is ticked for magic and rare equipment.
fn equipment_rows(item: &ParsedItem, tick: bool, range: f64) -> Vec<PropertyRow> {
    let mut rows = Vec::new();
    let mut add = |property, value: f64, enabled: bool| {
        let fractional = matches!(property, Property::Attacks | Property::Crit);
        rows.push(PropertyRow {
            property,
            value,
            enabled: tick && enabled,
            min: Some(round(value * (1.0 - range / 100.0), fractional, false)),
            max: None,
        });
    };
    if let Some(dps) = item.dps() {
        // Other PoE1 weapons are mostly bought for spells or critical strikes.
        let hits = item.game == Game::Poe2
            || matches!(
                item.trade_category(),
                Some("weapon.oneaxe" | "weapon.twoaxe" | "weapon.onesword" | "weapon.twosword" | "weapon.bow" | "weapon.warstaff")
            );
        let physical = hits && dps.physical >= dps.total * 0.67;
        let mixed = dps.total > dps.physical;
        if mixed {
            add(Property::Dps, dps.total, !physical);
        }
        if dps.physical > 0.0 {
            add(Property::PhysicalDps, dps.physical, physical);
        }
        if dps.elemental > 0.0 {
            add(Property::ElementalDps, dps.elemental, false);
        }
    }
    let defences = item.defences();
    let single = defences.iter().flatten().count() == 1;
    let names = [Property::Armour, Property::Evasion, Property::EnergyShield, Property::Ward];
    for (property, value) in names.into_iter().zip(defences) {
        if let Some(value) = value {
            add(property, value, single);
        }
    }
    let shown = &item.equipment;
    for (property, value) in
        [(Property::Block, shown.block), (Property::Attacks, shown.attacks), (Property::Crit, shown.crit)]
    {
        if let Some(value) = value {
            add(property, value, false);
        }
    }
    rows
}

fn resistance_rows(item: &ParsedItem, lines: &[StatLine], tick: bool, range: f64) -> Vec<StatRow> {
    let sum = item::resistances(lines);
    // On a unique a single line already says it.
    if item.rarity == Some(Rarity::Unique) && sum.sources < 2 {
        return Vec::new();
    }
    let row = |text: &str, id: &str, value: f64, enabled| StatRow {
        line: StatLine {
            text: format!("{text} +{value}%"),
            kind: StatKind::Pseudo,
            affix: None,
            tier: None,
            trade_ids: vec![format!("pseudo.pseudo_total_{id}resistance")],
            roll: Some(Roll { value, range: None }),
            better: Better::Higher,
            inverted: false,
            negated: false,
        },
        enabled: tick && enabled,
        any_kind: None,
        note: None,
        min: Some(round(value * (1.0 - range / 100.0), false, false)),
        max: None,
    };
    let (elemental, chaos) = (sum.elemental > 0.0, sum.chaos > 0.0);
    let mut rows = Vec::new();
    if elemental {
        rows.push(row(t("원소 저항 합계", "Total elemental resistance"), "elemental_", sum.elemental, true));
    }
    if chaos {
        rows.push(row(t("카오스 저항 합계", "Total chaos resistance"), "chaos_", sum.chaos, true));
    }
    if elemental && chaos {
        rows.push(row(t("모든 저항 합계", "Total resistance"), "", sum.elemental + sum.chaos, false));
    }
    rows
}

impl Filters {
    pub fn new(item: &ParsedItem, lines: Vec<StatLine>) -> Self {
        let settings = settings::current();
        Self::with(item, lines, settings.range.into(), settings.global())
    }

    /// `english`: the global site knows items only by their English names.
    fn with(item: &ParsedItem, lines: Vec<StatLine>, range: f64, english: bool) -> Self {
        let kind = kind(item);
        if has_base_value(item, kind, &lines) {
            let base = Self::build(item, lines.clone(), range, english, true);
            let mut filters = Self::build(item, lines, range, english, false);
            (filters.base, filters.other) = (Some(false), Some(Box::new(Self { base: Some(true), ..base })));
            return filters;
        }
        let mut filters = Self::build(item, lines, range, english, false);
        // PoE2 has nothing that makes a magic or rare item normal again.
        let normal = item.game == Game::Poe2 && item.rarity == Some(Rarity::Normal);
        filters.base = (normal && matches!(kind, Kind::Gear | Kind::Jewellery)).then_some(true);
        filters
    }

    /// A normal item, which is nothing but a base.
    pub fn normal(&self) -> bool {
        self.base.is_some() && self.other.is_none()
    }

    /// Searches for the base alone or for the whole item. What the user changed in one stays there.
    pub fn switch_base(&mut self) {
        match self.other.take() {
            Some(mut other) => {
                other.market = self.market;
                std::mem::swap(self, &mut *other);
                self.other = Some(other);
            }
            None => self.base = self.base.map(|base| !base),
        }
    }

    /// `bare`: only the base of a magic or rare item counts.
    fn build(item: &ParsedItem, mut lines: Vec<StatLine>, range: f64, english: bool, bare: bool) -> Self {
        let kind = kind(item);
        let exact = bare || exact(item, kind);
        if bare {
            let fractured = lines.iter().any(|line| line.kind == StatKind::Fractured);
            lines.retain(|line| belongs_to_base(item, line, fractured));
        }
        let unique = item.rarity == Some(Rarity::Unique);
        let craftable = equipment(kind) || matches!(kind, Kind::Map | Kind::Heist);
        let rolled = equipment(kind) && matches!(item.rarity, Some(Rarity::Magic | Rarity::Rare));
        let needs_stat = rolled && !bare;
        let category_id = item.trade_category();
        let category = category_id.filter(|_| rolled);
        // These are worth what their base is worth.
        let by_base = matches!(category, None | Some("jewel.cluster" | "graft"));

        let tick = needs_stat && !exact;
        let mut totals = if equipment(kind) && !bare { resistance_rows(item, &lines, tick, range) } else { Vec::new() };
        let base_exact = exact || by_base;
        let poe1 = item.game == Game::Poe1;
        let gear = equipment(kind);
        let mut flags = Vec::new();
        let mut own = Vec::new();
        if poe1 {
            flags = poe1::flags(item, &lines, base_exact, gear || kind == Kind::Map, english);
            own = poe1::properties(item, &lines, base_exact, kind == Kind::Map, range);
        }
        if gear && !bare {
            totals.extend(poe1::totals(item.game, &lines, unique, tick, range));
        }
        // The chosen modifiers are the whole value of an unrevealed item.
        let veiled = lines.iter().any(|line| line.kind == StatKind::Veiled);
        let mut stats: Vec<StatRow> = lines
            .into_iter()
            .filter(|line| !poe1 || !poe1::worthless(item, line))
            .map(|line| {
                let enabled = match item.game {
                    Game::Poe1 => poe1_stat(item, kind, exact, &line),
                    Game::Poe2 => poe2_stat(item, kind, exact, &line),
                };
                let (min, max) = flip(line.negated, limits(item, kind, exact, &line, range));
                // A fractured one is worth more to those who craft.
                let any_kind = match line.kind {
                    StatKind::Crafted | StatKind::Desecrated => Some(true),
                    StatKind::Fractured => Some(false),
                    _ => None,
                };
                let any_kind = any_kind.filter(|_| !poe1 && !line.trade_ids.is_empty());
                StatRow { line, enabled, any_kind, note: None, min, max }
            })
            .collect();
        if unique {
            unique_stats(item, kind, &mut stats);
        }
        for row in &mut stats {
            if veiled {
                row.enabled = row.line.kind == StatKind::Veiled;
            }
            row.enabled &= row.searchable();
        }
        if veiled {
            totals.iter_mut().for_each(|row| row.enabled = false);
        }

        let properties = [
            (Property::ItemLevel, item.item_level),
            (Property::Quality, item.quality),
            (Property::RuneSockets, Some(item.details.rune_sockets)),
            (Property::GemLevel, item.gem_level),
            (Property::MapTier, item.map_tier),
        ]
        .into_iter()
        .filter_map(|(property, value)| {
            let value = value?;
            let (min, enabled) = match item.game {
                Game::Poe1 => poe1_property(item, kind, exact, property, value),
                Game::Poe2 => poe2_property(item, kind, exact, property, value),
            }?;
            let (min, max) = match property {
                Property::MapTier => (min, Some(min)),
                Property::ItemLevel if category_id == Some("jewel.cluster") && poe1 && !unique => poe1::cluster_level(value),
                _ => (min, None),
            };
            Some(PropertyRow {
                property,
                value: value.into(),
                enabled: enabled || veiled && property == Property::ItemLevel,
                min: Some(min.into()),
                max: max.map(f64::from),
            })
        })
        .chain(own)
        .chain(if equipment(kind) && !bare { equipment_rows(item, tick, range) } else { Vec::new() })
        .collect();

        // An unidentified one has a name only after the user picked it.
        let named = unique && (!item.unidentified || item.unique_base.is_some());
        let base_type = Some(item.base_type.clone()).filter(|base| !base.is_empty());
        let details = &item.details;
        // The site lists these gems under another name.
        let gem = details.vaal.as_ref().or(details.plain_gem.as_ref());
        let base_query = match (english, named) {
            _ if gem.is_some() => gem.map(|gem| if english { &gem.ref_name } else { &gem.name }.clone()),
            (false, _) => base_type.clone(),
            (true, true) => item.unique_base.clone(),
            (true, false) => Some(item.ref_name.clone()),
        };
        let mut discriminator = item.trade_disc.clone();
        let mut category = category.map(String::from);
        let mut base_enabled = base_exact;
        let blighted = matches!(discriminator.as_deref(), Some("blighted" | "uberblighted"));
        if blighted {
            // The site knows these maps by their area only.
            (base_enabled, category) = (false, Some("map".into()));
            if let (Some((name, code)), Some(kind)) = (&details.area, discriminator.take()) {
                let sends = Sends::Area(code.clone(), kind);
                flags.insert(0, Flag { label: name.clone(), enabled: true, hidden: false, sends });
            }
        } else if poe1 && item.ref_name == "Map" && !unique {
            discriminator = Some("map".into());
        }

        // The currency chosen last stays, because it is a matter of taste; the rest starts over.
        let currency = settings::with(|settings| settings.currencies.get(item.game.label()).cloned());
        let currency = currencies(item.game).into_iter().find(|(id, _)| *id == currency.as_deref()).and_then(|(id, _)| id);

        Self {
            game: item.game,
            market: Market { status: Market::STATUS, listed: Market::LISTED, currency },
            name: named.then(|| if english { &item.ref_name } else { &item.name }.clone()),
            base_query,
            discriminator,
            base_type,
            base_enabled,
            base_fixed: blighted,
            category,
            rarity: match kind {
                // Their value is in being magic.
                Kind::Jewel if poe1 && item.rarity == Some(Rarity::Magic) => Some("magic"),
                _ => (craftable && !unique).then_some("nonunique"),
            },
            flags,
            needs_stat,
            base: None,
            other: None,
            totals,
            stats,
            properties,
            // An uncorrupted item is worth more, so corrupted listings would mislead.
            corrupted: (craftable || kind == Kind::Gem)
                .then_some(Toggle { value: item.corrupted, enabled: !item.corrupted }),
            mirrored: (craftable && !unique && !item.corrupted && !item.mirrored).then_some(false),
            identified: (unique && item.unidentified).then_some(false),
        }
    }

    /// The base can only be left out when there is a category to search instead.
    pub fn base_optional(&self) -> bool {
        self.category.is_some() && !self.base_fixed
    }

    /// Whether to search without waiting for the user: each search uses up the shared rate limit.
    pub fn auto_search(&self) -> bool {
        self.can_search() && (!self.needs_stat || self.stats.iter().any(|row| row.enabled))
    }

    /// False when nothing narrows the search down.
    pub fn can_search(&self) -> bool {
        self.name.is_some()
            || self.base_enabled && self.base_type.is_some()
            || self.base_fixed
            || self.flags.iter().any(|flag| flag.enabled && !flag.hidden)
            || self.stats.iter().chain(&self.totals).any(|row| row.enabled)
            || self.category.is_some() && self.properties.iter().any(|row| row.enabled)
    }

    pub fn query(&self) -> Query {
        let mut filters = ItemFilters {
            corrupted: self.corrupted.as_ref().filter(|toggle| toggle.enabled).map(|toggle| toggle.value),
            mirrored: self.mirrored,
            identified: self.identified,
            category: self.category.clone().filter(|_| !self.base_enabled),
            rarity: if self.base == Some(true) && self.normal() { Some("normal") } else { self.rarity },
            ..Default::default()
        };
        let stat = |trade_ids, min, max| StatFilter { trade_ids, min, max, inverted: false };
        let mut stats = Vec::new();
        for row in self.properties.iter().filter(|row| row.enabled) {
            let range = (row.min.map(|v| v.round() as u32), row.max.map(|v| v.round() as u32));
            match row.property {
                Property::ItemLevel => filters.item_level = range,
                Property::Quality => filters.quality = range,
                Property::GemLevel => filters.gem_level = range,
                Property::RuneSockets => filters.equipment.push(EquipmentFilter { key: "rune_sockets", min: row.min, max: row.max }),
                Property::MapTier => filters.map_tier = range,
                Property::WhiteSockets => {
                    let white = serde_json::json!({ "w": row.min.map(|count| count.round() as i64) });
                    filters.more.push(MoreFilter { group: "socket_filters", key: "sockets", value: FilterValue::Raw(white) });
                }
                property => {
                    let equipment = |key| EquipmentFilter { key, min: row.min, max: row.max };
                    filters.equipment.extend(property.equipment_key().map(equipment));
                    let range = FilterValue::Range(row.min, row.max);
                    filters.more.extend(property.site().map(|(group, key)| MoreFilter { group, key, value: range }));
                    stats.extend(property.stat_id().map(|id| stat(vec![id.into()], row.min, row.max)));
                }
            }
        }
        for (key, option) in [("indexed", self.market.listed), ("price", self.market.currency)] {
            let value = option.map(|option| FilterValue::Option(option.into()));
            filters.more.extend(value.map(|value| MoreFilter { group: "trade_filters", key, value }));
        }
        let mut base_type = self.base_query.clone().filter(|_| self.base_enabled);
        let mut discriminator = self.discriminator.clone().filter(|_| self.base_enabled);
        let mut excluded = Vec::new();
        for flag in self.flags.iter().filter(|flag| flag.enabled) {
            match flag.sends.clone() {
                Sends::Option(group, key, option) => {
                    filters.more.push(MoreFilter { group, key, value: FilterValue::Option(option) });
                }
                Sends::Rarity(rarity) => filters.rarity = Some(rarity),
                Sends::Stat(id) => stats.push(stat(vec![id], None, None)),
                Sends::Any(ids) => stats.push(stat(ids, Some(1.0), None)),
                Sends::Not(id) => excluded.push(id),
                Sends::Area(code, kind) => (base_type, discriminator) = (Some(code), Some(kind)),
            }
        }
        Query {
            name: self.name.clone(),
            base_type,
            discriminator,
            excluded,
            status: self.market.status,
            stats: self
                .totals
                .iter()
                .chain(&self.stats)
                .filter(|row| row.enabled && row.searchable())
                .map(|row| {
                    let (min, max) = flip(row.line.negated, (row.min, row.max));
                    StatFilter { trade_ids: row.trade_ids(), min, max, inverted: row.line.inverted }
                })
                .chain(stats)
                .collect(),
            filters,
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn prices_come_from_fresh_instant_buyouts() {
        for game in [Game::Poe1, Game::Poe2] {
            let mut filters = Filters::new(&sample(game, Rarity::Rare, "장갑"), vec![]);
            let query = filters.query();
            let listed = |query: &Query| query.filters.more.iter().find(|more| more.key == "indexed").map(|more| more.value.clone());
            assert_eq!((query.status, listed(&query)), (Status::Merchant, Some(FilterValue::Option("3days".into()))));
            assert!(filters.market.narrow());
            filters.market.widen();
            let query = filters.query();
            assert_eq!((query.status, listed(&query)), (Status::Available, None));
            assert!(!filters.market.narrow());
        }
    }

    pub fn sample(game: Game, rarity: Rarity, class: &str) -> ParsedItem {
        ParsedItem {
            game,
            rarity: Some(rarity),
            item_class: class.into(),
            name: "불안의 손길".into(),
            base_type: "주조한 미트".into(),
            ref_name: "Cast Mitts".into(),
            trade_disc: None,
            category: None,
            unique_base: None,
            item_level: Some(38),
            quality: None,
            stack_size: None,
            gem_level: None,
            map_tier: None,
            corrupted: false,
            unidentified: false,
            mirrored: false,
            modifiers: Vec::new(),
            equipment: Default::default(),
            details: Default::default(),
        }
    }

    pub fn line(value: f64, range: Option<(f64, f64)>, better: Better) -> StatLine {
        StatLine {
            text: format!("생명력 최대치 {value:+}"),
            kind: StatKind::Explicit,
            affix: None,
            tier: Some(5),
            trade_ids: vec!["explicit.stat_1".into()],
            roll: Some(Roll { value, range }),
            better,
            inverted: false,
            negated: false,
        }
    }

    fn enabled(filters: &Filters) -> Vec<bool> {
        filters.stats.iter().map(|row| row.enabled).collect()
    }

    fn property(filters: &Filters, property: Property) -> (f64, bool) {
        let row = filters.properties.iter().find(|row| row.property == property).unwrap();
        (row.min.unwrap(), row.enabled)
    }

    #[test]
    fn rare_gear_waits_for_the_user() {
        let mut item = sample(Game::Poe2, Rarity::Rare, "장갑");
        let lines = vec![
            line(73.0, Some((60.0, 79.0)), Better::Higher),
            line(62.0, Some((60.0, 79.0)), Better::Higher),
            StatLine { negated: true, ..line(-14.0, Some((-16.0, -14.0)), Better::Lower) },
            StatLine { trade_ids: vec![], ..line(3.0, None, Better::Neither) },
        ];
        item.category = Some("Gloves");
        for game in [Game::Poe1, Game::Poe2] {
            item.game = game;
            let mut filters = Filters::new(&item, lines.clone());
            assert_eq!(enabled(&filters), [false; 4]);
            assert!(!filters.auto_search() && !filters.can_search());
            let limits: Vec<_> = filters.stats.iter().map(|row| (row.min, row.max)).collect();
            // The bound never leaves the possible rolls.
            assert_eq!(limits[..3], [(Some(65.0), None), (Some(60.0), None), (Some(14.0), None)]);
            assert_eq!(property(&filters, Property::ItemLevel), (38.0, false));

            filters.stats[0].enabled = true;
            filters.stats[2].enabled = true;
            // The UI cannot do this; the query must still ignore it.
            filters.stats[3].enabled = true;
            assert!(filters.auto_search());
            let query = filters.query();
            assert_eq!(query.stats.len(), 2);
            // Shown as "at least 14", sent as "at most -14".
            assert_eq!((query.stats[1].min, query.stats[1].max), (None, Some(-14.0)));
            assert_eq!(query.stats[0].min, Some(65.0));
            assert_eq!(query.name, None);
            assert_eq!((query.base_type, query.filters.category.as_deref()), (None, Some("armour.gloves")));
            assert_eq!(query.filters.rarity, Some("nonunique"));
            assert_eq!((query.filters.corrupted, query.filters.item_level), (Some(false), (None, None)));
            filters.base_enabled = true;
            let query = filters.query();
            assert_eq!((query.base_type.as_deref(), query.filters.category), (Some("주조한 미트"), None));
        }

        // Without a category only the base is left, and the user still picks first.
        item.category = None;
        let filters = Filters::new(&item, lines);
        assert!(filters.base_enabled && !filters.base_optional() && !filters.auto_search());
    }

    #[test]
    fn uniques_use_the_roll_range() {
        let mut item = sample(Game::Poe2, Rarity::Unique, "한손 검");
        let rolled = || line(19.0, Some((10.0, 20.0)), Better::Higher);
        let fixed = line(5.0, Some((5.0, 5.0)), Better::Higher);
        let perfect = line(20.0, Some((10.0, 20.0)), Better::Higher);
        let implicit = StatLine { kind: StatKind::Implicit, ..rolled() };

        let filters = Filters::new(&item, vec![rolled(), fixed.clone(), perfect.clone(), implicit.clone()]);
        assert!(filters.auto_search());
        assert_eq!(enabled(&filters), [true, false, true, false]);
        assert_eq!((filters.stats[0].min, filters.stats[1].min, filters.stats[2].min), (Some(18.0), None, Some(20.0)));
        assert_eq!(filters.query().name.as_deref(), Some("불안의 손길"));

        // With many rolls the user chooses.
        let filters = Filters::new(&item, vec![rolled(), rolled(), rolled(), rolled()]);
        assert_eq!(enabled(&filters), [false; 4]);

        item.corrupted = true;
        let filters = Filters::new(&item, vec![rolled(), rolled(), rolled(), implicit]);
        assert_eq!(enabled(&filters), [true; 4]);
        assert_eq!(filters.query().filters.corrupted, None);

        item.unidentified = true;
        let query = Filters::new(&item, vec![]).query();
        assert_eq!((query.name, query.filters.identified), (None, Some(false)));
    }

    #[test]
    fn gems_currency_and_maps_search_at_once() {
        let mut gem = sample(Game::Poe1, Rarity::Gem, "스킬 젬");
        (gem.item_level, gem.gem_level, gem.quality) = (None, Some(20), Some(15));
        let filters = Filters::new(&gem, vec![]);
        assert!(filters.auto_search());
        assert_eq!(property(&filters, Property::GemLevel), (20.0, true));
        assert_eq!(property(&filters, Property::Quality), (15.0, false));
        gem.gem_level = Some(7);
        assert!(!property(&Filters::new(&gem, vec![]), Property::GemLevel).1);
        gem.details.max_gem_level = Some(3);
        gem.gem_level = Some(3);
        assert!(property(&Filters::new(&gem, vec![]), Property::GemLevel).1);

        let mut orb = sample(Game::Poe2, Rarity::Currency, "중첩 가능 화폐");
        orb.item_level = None;
        let filters = Filters::new(&orb, vec![]);
        assert!(filters.auto_search() && filters.corrupted.is_none() && filters.properties.is_empty());

        let mut map = sample(Game::Poe1, Rarity::Rare, "지도");
        map.map_tier = Some(16);
        let filters = Filters::new(&map, vec![line(30.0, None, Better::Lower)]);
        assert!(filters.auto_search());
        assert_eq!(enabled(&filters), [false]);
        assert_eq!(filters.query().filters.map_tier, (Some(16), Some(16)));
    }

    #[test]
    fn bases_and_tiers() {
        let mut base = sample(Game::Poe1, Rarity::Normal, "갑옷");
        base.item_level = Some(100);
        assert_eq!(property(&Filters::new(&base, vec![]), Property::ItemLevel), (86.0, true));
        base.category = Some("Body Armour");
        let query = Filters::new(&base, vec![]).query();
        assert!(query.base_type.is_some() && query.filters.category.is_none());
        base.game = Game::Poe2;
        assert_eq!(property(&Filters::new(&base, vec![]), Property::ItemLevel), (82.0, true));

        for (rarity, quality, ticked) in [(Rarity::Normal, 20, false), (Rarity::Normal, 23, true), (Rarity::Rare, 23, false)] {
            (base.rarity, base.quality) = (Some(rarity), Some(quality));
            assert_eq!(property(&Filters::new(&base, vec![]), Property::Quality), (quality.into(), ticked));
        }

        let mut flask = sample(Game::Poe1, Rarity::Magic, "플라스크");
        let tier = |tier| StatLine { tier: Some(tier), ..line(50.0, None, Better::Higher) };
        for game in [Game::Poe1, Game::Poe2] {
            flask.game = game;
            let filters = Filters::new(&flask, vec![tier(2), tier(3)]);
            assert_eq!((enabled(&filters), filters.stats[0].min), (vec![true, false], Some(50.0)));
        }
    }

    fn base_item(rarity: Rarity, level: u32, quality: Option<u32>, sockets: u32) -> ParsedItem {
        let mut item = ParsedItem { category: Some("Helmet"), item_level: Some(level), quality, ..sample(Game::Poe2, rarity, "투구") };
        item.details.rune_sockets = sockets;
        item
    }

    #[test]
    fn normal_items_compare_with_normal_ones() {
        let sockets = |query: &Query| query.filters.equipment.iter().find(|filter| filter.key == "rune_sockets").and_then(|filter| filter.min);
        let mut filters = Filters::new(&base_item(Rarity::Normal, 80, Some(23), 2), vec![]);
        assert!(filters.normal() && filters.auto_search());
        let query = filters.query();
        assert_eq!((query.filters.rarity, query.filters.quality.0, sockets(&query)), (Some("normal"), Some(23), Some(2.0)));
        filters.switch_base();
        let query = filters.query();
        assert_eq!((query.filters.rarity, query.filters.quality.0, sockets(&query)), (Some("nonunique"), Some(23), Some(2.0)));
        // Anyone can add the first socket of a helmet and the second one of a body armour.
        let mut usual = base_item(Rarity::Normal, 80, None, 1);
        assert_eq!(property(&Filters::new(&usual, vec![]), Property::RuneSockets), (1.0, false));
        (usual.category, usual.details.rune_sockets) = (Some("Body Armour"), 2);
        assert_eq!(property(&Filters::new(&usual, vec![]), Property::RuneSockets), (2.0, false));
        usual.details.rune_sockets = 3;
        assert_eq!(property(&Filters::new(&usual, vec![]), Property::RuneSockets), (3.0, true));
        // PoE1 items can be made normal again.
        usual.game = Game::Poe1;
        let filters = Filters::new(&usual, vec![]);
        assert_eq!((filters.base, filters.query().filters.rarity), (None, Some("nonunique")));
    }

    #[test]
    fn rare_items_can_be_searched_as_a_base() {
        let rare = base_item(Rarity::Rare, 82, Some(25), 2);
        let fractured = StatLine { kind: StatKind::Fractured, ..line(40.0, None, Better::Higher) };
        let lines = vec![fractured, line(90.0, None, Better::Higher)];
        let mut filters = Filters::new(&rare, lines.clone());
        assert_eq!((filters.base, filters.stats.len(), filters.auto_search()), (Some(false), 2, false));
        filters.stats[1].enabled = true;
        filters.market.widen();
        filters.switch_base();
        // The fractured modifier cannot be taken off.
        assert_eq!((filters.base, enabled(&filters), filters.totals.len(), filters.normal()), (Some(true), vec![true], 0, false));
        let query = filters.query();
        assert!(query.base_type.is_some() && query.filters.category.is_none());
        assert_eq!((query.filters.item_level.0, query.filters.quality.0, query.filters.rarity), (Some(82), Some(25), Some("nonunique")));
        assert_eq!((query.filters.equipment.len(), query.status), (1, Status::Available));
        filters.switch_base();
        assert_eq!((filters.base, enabled(&filters)), (Some(false), vec![false, true]));

        let new = || base_item(Rarity::Rare, 82, Some(25), 2);
        for other in [
            ParsedItem { corrupted: true, ..new() },
            ParsedItem { mirrored: true, ..new() },
            ParsedItem { unidentified: true, ..new() },
        ] {
            assert_eq!(Filters::new(&other, lines.clone()).base, None);
        }
        // The same choice as in the original program.
        let mut old = ParsedItem { game: Game::Poe1, quality: None, ..rare };
        let base = |item: &ParsedItem, lines: &[StatLine]| Filters::new(item, lines.to_vec()).base;
        let plain = [line(90.0, None, Better::Higher)];
        assert_eq!(base(&old, &plain), Some(false));
        old.quality = Some(20);
        assert_eq!(base(&old, &plain), None);
        (old.quality, old.item_level) = (None, Some(70));
        assert_eq!(base(&old, &plain), None);
        assert_eq!(base(&old, &lines), Some(false));
    }

    #[test]
    fn the_global_site_gets_english_names() {
        let mut item = sample(Game::Poe2, Rarity::Unique, "장갑");
        (item.ref_name, item.unique_base) = ("Treefingers".into(), Some("Cast Mitts".into()));
        let query = Filters::with(&item, vec![], 10.0, true).query();
        assert_eq!((query.name.as_deref(), query.base_type.as_deref()), (Some("Treefingers"), Some("Cast Mitts")));
        let mut base = sample(Game::Poe2, Rarity::Normal, "장갑");
        base.ref_name = "Cast Mitts".into();
        let filters = Filters::with(&base, vec![line(50.0, None, Better::Higher)], 0.0, true);
        assert_eq!(filters.query().base_type.as_deref(), Some("Cast Mitts"));
        assert_eq!((filters.base_type.as_deref(), filters.stats[0].min), (Some("주조한 미트"), Some(50.0)));
    }

    /// Sends eight searches to the real site.
    #[test]
    #[ignore = "asks poe.kakaogames.com whether it understands the PoE1 conditions"]
    fn live_poe1_conditions() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let data = root.join("data/poe1/ko");
        let names = item::GameData::load(&data).unwrap();
        let stats = item::StatData::load(&data).unwrap();
        let client = trade::Client::new(trade::KAKAO, core_types::Lang::Ko).unwrap();
        let sample = |file: &str| std::fs::read_to_string(root.join("samples/ko").join(file)).unwrap();
        let head = "아이템 종류: 갑옷\n아이템 희귀도: ";
        let texts = [
            sample("3.30-rare-blighted-map.txt"),
            sample("3.30-rare-map-hunter-citadel.txt"),
            sample("3.30-rare-nightmare-map.txt"),
            sample("unique-synthesised-sceptre-nebulis.txt"),
            format!("{head}일반\n바알 예복\n--------\n홈: B-B-B-B-B-B \n--------\n아이템 레벨: 80\n--------\n쉐이퍼 아이템"),
            "아이템 희귀도: 젬\n격려의 면죄\n--------\n레벨: 1\n--------\n설명".into(),
            "아이템 희귀도: 젬\n은총\n--------\n레벨: 1\n--------\n바알 은총\n--------\n타락".into(),
            "아이템 종류: 계약\n아이템 희귀도: 일반\n계약: 벙커\n--------\n지역 레벨: 70\n민첩함 필요(1레벨)\n--------\n아이템 레벨: 70".into(),
        ];
        // LIVE_FROM=4 leaves the first four out.
        let from = std::env::var("LIVE_FROM").ok().and_then(|from| from.parse().ok()).unwrap_or(0);
        for text in texts.into_iter().skip(from) {
            let item = item::parse(&text, Game::Poe1, &names).unwrap();
            let mut filters = Filters::with(&item, item::match_stats(&item, &stats), 20.0, false);
            filters.market = Market { status: Status::Any, listed: Some("2months"), currency: Some("chaos_divine") };
            let query = filters.query();
            match client.search(Game::Poe1, "Standard", &query) {
                Ok(found) => println!("{} {:?} -> {}", item.ref_name, query.base_type, found.total),
                Err(error) => println!("{} FAILED {error:?} {query:?}", item.ref_name),
            }
            std::thread::sleep(std::time::Duration::from_secs(6));
        }
    }

    /// Sends four searches to the real site.
    #[test]
    #[ignore = "asks pathofexile.com whether it knows our English names"]
    fn live_global_site() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let client = trade::Client::new(trade::GLOBAL, core_types::Lang::Ko).unwrap();
        for (game, data, file) in [
            (Game::Poe1, "data/poe1/ko", "3.30-unique-axe-jack.txt"),
            (Game::Poe1, "data/poe1/ko", "rare-amulet-anointed-crafted.txt"),
            (Game::Poe2, "data/poe2/ko", "poe2/rare-gloves-armour.txt"),
            (Game::Poe2, "data/poe2/ko", "poe2/rare-belt-rawhide.txt"),
        ] {
            let names = item::GameData::load(&root.join(data)).unwrap();
            let stats = item::StatData::load(&root.join(data)).unwrap();
            let text = std::fs::read_to_string(root.join("samples/ko").join(file)).unwrap();
            let item = item::parse(&text, game, &names).unwrap();
            let mut filters = Filters::with(&item, item::match_stats(&item, &stats), 50.0, true);
            filters.base_enabled = true;
            for row in filters.stats.iter_mut().skip(1) {
                row.enabled = false;
            }
            let query = filters.query();
            let found = client.search(game, "Standard", &query).unwrap();
            println!("{file}: {:?} {:?} -> {}", query.name, query.base_type, found.total);
            std::thread::sleep(std::time::Duration::from_secs(5));
        }
    }

    #[test]
    fn an_unidentified_unique_needs_a_pick() {
        let mut item = sample(Game::Poe1, Rarity::Unique, "장갑");
        item.unidentified = true;
        assert_eq!(Filters::with(&item, vec![], 10.0, false).query().name, None);
        item.unique_base = Some("Cast Mitts".into());
        let filters = Filters::with(&item, vec![], 10.0, false);
        assert_eq!(filters.query().name.as_deref(), Some("불안의 손길"));
        assert!(filters.auto_search());
    }

    #[test]
    fn a_crafted_modifier_may_be_any_kind_in_poe2() {
        let kinds = [(StatKind::Desecrated, "desecrated"), (StatKind::Crafted, "crafted"), (StatKind::Fractured, "fractured")];
        let lines = kinds.map(|(kind, id)| StatLine { kind, trade_ids: vec![format!("{id}.stat_1")], ..line(5.0, None, Better::Higher) });
        let sent = |filters: &mut Filters| -> Vec<String> {
            filters.stats.iter_mut().for_each(|row| row.enabled = true);
            filters.query().stats.into_iter().map(|stat| stat.trade_ids[0].clone()).collect()
        };
        let mut filters = Filters::new(&sample(Game::Poe2, Rarity::Rare, "장갑"), lines.to_vec());
        assert_eq!(sent(&mut filters), ["explicit.stat_1", "explicit.stat_1", "fractured.stat_1"]);
        filters.stats.iter_mut().for_each(|row| row.any_kind = row.any_kind.map(|any| !any));
        assert_eq!(sent(&mut filters), ["desecrated.stat_1", "crafted.stat_1", "explicit.stat_1"]);
        // The PoE1 site was not checked, so it stays as it was.
        let mut filters = Filters::new(&sample(Game::Poe1, Rarity::Rare, "장갑"), lines.to_vec());
        assert_eq!(sent(&mut filters), ["desecrated.stat_1", "crafted.stat_1", "fractured.stat_1"]);
    }

    #[test]
    fn totals_price_rare_equipment() {
        let ticked = |filters: &Filters| -> Vec<Property> {
            filters.properties.iter().filter(|row| row.enabled).map(|row| row.property).collect()
        };
        let mut axe = sample(Game::Poe1, Rarity::Rare, "양손 도끼");
        axe.category = Some("Two-Handed Axe");
        axe.quality = Some(20);
        axe.equipment.physical = Some((100.0, 200.0));
        axe.equipment.attacks = Some(1.5);
        let filters = Filters::new(&axe, vec![]);
        // Nothing but physical damage, so no separate total.
        assert!(filters.properties.iter().all(|row| row.property != Property::Dps));
        assert_eq!(ticked(&filters), [Property::PhysicalDps]);
        assert!(filters.can_search() && !filters.auto_search());
        let sent = filters.query().filters.equipment;
        assert_eq!(sent, [EquipmentFilter { key: "pdps", min: Some(202.0), max: None }]);

        axe.equipment.elemental = 200.0;
        let filters = Filters::new(&axe, vec![]);
        assert_eq!(ticked(&filters), [Property::Dps]);
        assert_eq!(property(&filters, Property::ElementalDps), (270.0, false));
        assert_eq!(property(&filters, Property::Attacks), (1.35, false));
        axe.rarity = Some(Rarity::Unique);
        assert_eq!(ticked(&Filters::new(&axe, vec![])), []);

        let mut boots = sample(Game::Poe2, Rarity::Rare, "장화");
        boots.category = Some("Boots");
        boots.quality = Some(20);
        boots.equipment.armour = Some(100.0);
        assert_eq!(ticked(&Filters::new(&boots, vec![])), [Property::Armour]);
        boots.equipment.evasion = Some(100.0);
        assert_eq!(ticked(&Filters::new(&boots, vec![])), []);

        let resistance = |id: &str, value| StatLine { trade_ids: vec![id.into()], ..line(value, None, Better::Higher) };
        let lines = vec![
            resistance("explicit.stat_3372524247", 30.0),
            resistance("implicit.stat_2901986750", 10.0),
            resistance("rune.stat_2923486259", 11.0),
            resistance("explicit.stat_1", 99.0),
        ];
        let filters = Filters::new(&boots, lines.clone());
        assert!(!filters.auto_search() && filters.can_search());
        let sent = filters.query().stats;
        let sent: Vec<_> = sent.iter().map(|stat| (stat.trade_ids[0].as_str(), stat.min)).collect();
        assert_eq!(
            sent,
            [
                ("pseudo.pseudo_total_elemental_resistance", Some(54.0)),
                ("pseudo.pseudo_total_chaos_resistance", Some(9.0)),
            ]
        );
        assert_eq!(filters.totals[2].line.text, "모든 저항 합계 +71%");
        // The site counts two life for a point of strength.
        let lines2 = vec![
            resistance("explicit.stat_3299347043", 100.0),
            resistance("desecrated.stat_4080418644", 20.0),
            resistance("explicit.stat_2250533757", 30.0),
            resistance("explicit.stat_328541901", 10.0),
        ];
        let filters = Filters::new(&boots, lines2);
        let totals: Vec<_> = filters.totals.iter().map(|row| (&*row.line.text, row.enabled, row.min)).collect();
        assert_eq!(totals, [("생명력 최대치 합계 +140", true, Some(126.0)), ("이동 속도 합계 30% 증가", true, Some(27.0))]);
        let notes: Vec<_> = filters.totals.iter().map(|row| row.note.as_deref()).collect();
        assert_eq!(notes, [Some("힘으로 +40"), None]);
        let only_life = Filters::new(&boots, vec![resistance("explicit.stat_3299347043", 100.0)]);
        assert_eq!((only_life.totals.len(), &only_life.totals[0].note), (1, &None));
        boots.rarity = Some(Rarity::Unique);
        assert!(Filters::new(&boots, lines[..1].to_vec()).totals.is_empty());
        assert!(Filters::new(&boots, lines).totals.iter().all(|row| !row.enabled));
    }

    #[test]
    fn poe1_specials() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let data = root.join("data/poe1/ko");
        let names = item::GameData::load(&data).unwrap();
        let stats = item::StatData::load(&data).unwrap();
        let filters = |text: &str| {
            let item = item::parse(text, Game::Poe1, &names).unwrap();
            Filters::with(&item, item::match_stats(&item, &stats), 10.0, false)
        };
        let head = |class: &str, rarity: &str, rest: &str| format!("아이템 종류: {class}\n아이템 희귀도: {rarity}\n{rest}");
        let more = |query: &Query, key: &str| {
            query.filters.more.iter().find(|filter| filter.key == key).map(|filter| match &filter.value {
                FilterValue::Option(option) => option.clone(),
                other => format!("{other:?}"),
            })
        };

        let base = filters(&head("갑옷", "일반", "바알 예복\n--------\n홈: B-B-B-B-B-B \n--------\n아이템 레벨: 86\n--------\n쉐이퍼 아이템"));
        assert_eq!(property(&base, Property::Links), (6.0, true));
        let query = base.query();
        assert!(query.stats.iter().any(|stat| stat.trade_ids == ["pseudo.pseudo_has_shaper_influence"]));
        assert_eq!(more(&query, "links").unwrap(), "Range(Some(6.0), None)");
        assert_eq!(more(&query, "fractured_item").unwrap(), "false");
        assert_eq!(more(&query, "split"), None);

        let sample = |file: &str| {
            std::fs::read_to_string(root.join("samples/ko").join(file)).unwrap()
        };
        let map = filters(&sample("3.30-rare-blighted-map.txt")).query();
        assert_eq!((map.base_type.as_deref(), map.discriminator.as_deref()), (Some("64812"), Some("blighted")));
        assert_eq!(more(&map, "map_blighted").unwrap(), "true");
        assert_eq!(more(&map, "map_iir").unwrap(), "Range(Some(28.0), None)");
        let map = filters(&sample("3.30-rare-nightmare-map.txt"));
        assert_eq!(property(&map, Property::Area(AreaValue::MoreScarabs)), (85.0, true));
        assert!(!property(&map, Property::Area(AreaValue::Rarity)).1);
        let map = filters(&sample("3.30-rare-map-twice-corrupted.txt")).query();
        assert_eq!(more(&map, "twice_corrupted").unwrap(), "true");
        assert_eq!((map.discriminator.as_deref(), more(&map, "map_blighted").as_deref()), (Some("map"), Some("false")));

        let gem = |name: &str, end: &str| {
            filters(&format!("아이템 희귀도: 젬\n{name}\n--------\n레벨: 20 (최대)\n--------\n설명{end}\n--------\n타락"))
        };
        let query = gem("격려의 면죄", "").query();
        assert_eq!((query.base_type.as_deref(), query.discriminator.as_deref()), (Some("면죄"), Some("alt_x")));
        assert_eq!(more(&query, "gem_imbued").unwrap(), "false");
        assert_eq!(gem("은총", "\n--------\n바알 은총").query().base_type.as_deref(), Some("바알 은총"));
        let imbued = gem("은총", "\n--------\n1레벨 카오스 피해 추가 보조 효과 적용").query();
        assert_eq!((imbued.stats.len(), more(&imbued, "gem_imbued")), (1, None));

        let veiled = "반지\n금 반지\n--------\n아이템 레벨: 80\n--------\n{ 접두어 속성 부여 \"카타리나의 장막의\" }\n장막 접두어\n{ 접미어 속성 부여 \"곰의\" (등급: 1) }\n힘 +50";
        let query = filters(&head("반지", "희귀", veiled)).query();
        assert_eq!(query.stats.len(), 1);
        assert!(query.stats[0].trade_ids[0].starts_with("veiled."));
        assert_eq!(query.filters.item_level.0, Some(80));

        let contract = "솜씨\n계약: 벙커\n--------\n지역 레벨: 83\n강탈 대상: 무언가 (환산 불가능한 가치)\n민첩함 필요(5레벨)\n--------\n아이템 레벨: 83";
        let query = filters(&head("계약", "희귀", contract)).query();
        assert_eq!(query.base_type.as_deref(), Some("계약: 벙커"));
        assert_eq!(more(&query, "heist_agility").unwrap(), "Range(Some(5.0), None)");
        assert_eq!(more(&query, "heist_objective_value").unwrap(), "priceless");
        assert_eq!(more(&query, "area_level").unwrap(), "Range(Some(83.0), None)");

        let temple = "앗조아틀의 연대기\n--------\n지역 레벨: 79\n--------\n열린 방:\n승천의 정점 (3등급)\n앗조아틀의 정점\n저장실 (1등급)\n막힌 방:\n타락의 현장 (3등급)";
        let query = filters(&head("지도 조각", "일반", temple)).query();
        assert_eq!(query.stats.len(), 2, "{:?}", query.stats);
        assert_eq!(more(&query, "area_level").unwrap(), "Range(Some(78.0), None)");

        let belt = "사냥꾼의 추적\n삿된 가죽 허리띠\n--------\n아이템 레벨: 80\n--------\n반짝이 버전 고유 아이템";
        let query = filters(&head("허리띠", "고유", &belt.replace("삿된 ", "").replace("사냥꾼", "삿된 사냥꾼"))).query();
        assert_eq!((query.name.as_deref(), query.filters.rarity), (Some("사냥꾼의 추적"), Some("uniquefoil")));
        assert_eq!(more(&query, "foulborn_item").unwrap(), "true");
        assert_eq!(more(&query, "vestigial").unwrap(), "false");
    }

    #[test]
    fn rounding_follows_the_reference() {
        assert_eq!(round(65.7, false, false), 65.0);
        assert_eq!(round(13.05, true, false), 13.0);
        assert_eq!(round(1.35, true, false), 1.35);
        assert_eq!(round(4.95, true, true), 5.0);
        assert_eq!(round(-11.0, false, false), -11.0);
        assert_eq!(round(0.1 + 0.2, true, true), 0.3);
    }

    #[test]
    #[ignore = "prints the starting conditions of every sample"]
    fn samples() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        for (game, data, samples) in [
            (Game::Poe1, "data/poe1/ko", "samples/ko"),
            (Game::Poe2, "data/poe2/ko", "samples/ko/poe2"),
        ] {
            let names = item::GameData::load(&root.join(data)).unwrap();
            let stats = item::StatData::load(&root.join(data)).unwrap();
            for file in std::fs::read_dir(root.join(samples)).unwrap().map(|file| file.unwrap().path()) {
                let Ok(text) = std::fs::read_to_string(&file) else { continue };
                let item = item::parse(&text, game, &names).unwrap();
                let filters = Filters::new(&item, item::match_stats(&item, &stats));
                println!("  flags {:?}", filters.flags);
                println!("\n{} {:?} auto={}", file.file_name().unwrap().display(), kind(&item), filters.auto_search());
                for row in filters.totals.iter().chain(&filters.stats) {
                    let mark = if !row.searchable() { '-' } else if row.enabled { 'x' } else { ' ' };
                    println!("  [{mark}] {:?} {} {:?}..{:?}", row.line.kind, row.line.text, row.min, row.max);
                }
                for row in &filters.properties {
                    println!("  {:?} {} {:?}..{:?}", row.property, row.enabled, row.min, row.max);
                }
            }
        }
    }
}
