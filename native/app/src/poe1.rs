//! Conditions that only PoE1 items have. No I/O and no UI here.

use core_types::{Better, Game, Roll, StatKind, StatLine};
use item::{AreaValue, ParsedItem, Rarity};

use crate::filters::{Flag, Property, PropertyRow, Sends, StatRow, round};
use crate::settings::t;

/// The stat id without its kind: "explicit.stat_1|2" is "1|2".
fn hash(id: &str) -> &str {
    id.split_once(".stat_").map_or("", |(_, hash)| hash)
}

pub fn has(lines: &[StatLine], hashes: &[&str]) -> bool {
    lines.iter().any(|line| line.trade_ids.iter().any(|id| hashes.contains(&hash(id))))
}

fn bracket(value: u32, steps: &[u32]) -> u32 {
    steps.iter().copied().filter(|step| *step <= value).max().unwrap_or(value)
}

/// What a map has inside, unlike the modifiers that only make it harder.
pub fn map_content(line: &StatLine) -> bool {
    const CONTENT: [&str; 9] = [
        "1975119765", "70969043", "2788592463", "2712450522", "260515856", "2896557935", "1290924623", "2436559047",
        "2398157267",
    ];
    line.trade_ids.iter().any(|id| id.starts_with("implicit.stat_2563183002|") || CONTENT.contains(&hash(id)))
}

/// These few are searched by what they contain. `None` when the item is something else.
pub fn chosen(item: &ParsedItem, line: &StatLine) -> Option<bool> {
    const ROOMS: [&str; 5] = ["apex", "sacrifice_room_3", "gem_room_3", "corruption_room_3", "currency_vault_3"];
    const REFLECTIONS: [&str; 4] = ["Kalandra", "the Sun", "Paradise", "Angling"];
    let id = line.trade_ids.first().map_or("", String::as_str);
    match item.ref_name.as_str() {
        "Chronicle of Atzoatl" => Some(id.strip_prefix("pseudo.pseudo_temple_").is_some_and(|room| ROOMS.contains(&room))),
        "Mirrored Tablet" => {
            let known = ["칼란드라의 투영", "태양의 투영", "낙원의 투영", "강태공의 투영"].iter().any(|name| line.text.starts_with(name))
                || REFLECTIONS.iter().any(|name| line.text.starts_with(&format!("Reflection of {name} ")));
            Some(known)
        }
        "Expedition Logbook" => Some(id.starts_with("pseudo.pseudo_logbook_faction_")),
        "Mercenary Warrant" => Some(false),
        _ => None,
    }
}

/// Rooms and reflections that no buyer looks for.
pub fn worthless(item: &ParsedItem, line: &StatLine) -> bool {
    let id = line.trade_ids.first().map_or("", String::as_str);
    match item.ref_name.as_str() {
        "Chronicle of Atzoatl" => id != "pseudo.pseudo_temple_apex" && !id.ends_with("_3"),
        "Mirrored Tablet" => chosen(item, line) != Some(true) && line.roll.is_some_and(|roll| roll.value < 8.0),
        _ => false,
    }
}

/// A larger cluster jewel gets better modifiers from these item levels on.
pub fn cluster_level(level: u32) -> (u32, Option<u32>) {
    let from = bracket(level, &[1, 50, 68, 75, 84]);
    let to = [49, 67, 74].into_iter().find(|to| *to >= level);
    (from, to)
}

fn area_level(item: &ParsedItem) -> Option<(u32, Option<u32>)> {
    let level = item.details.area_level?;
    Some(match (item.ref_name.as_str(), item.category) {
        ("Chronicle of Atzoatl", _) => (bracket(level, &[1, 68, 73, 75, 78, 80]), None),
        ("Expedition Logbook", _) => (bracket(level, &[1, 68, 73, 78, 81, 83]), None),
        ("Forbidden Tome", _) => (level, (level < 83).then_some(level)),
        ("Mirrored Tablet", _) => (level, None),
        (_, Some("Heist Contract" | "Heist Blueprint" | "Chart")) => (level, None),
        _ => return None,
    })
}

/// Prefixes and suffixes, crafted ones apart. Only the detailed copy of an item tells.
fn affixes(item: &ParsedItem) -> (usize, usize) {
    let affix = |header: &str| ["접두어", "접미어", "Prefix", "Suffix"].iter().any(|word| header.contains(word));
    let crafted = |header: &str| ["제작", "Crafted"].iter().any(|word| header.contains(word));
    let headers = || item.modifiers.iter().filter_map(|modifier| modifier.header.as_deref()).filter(|header| affix(header));
    let crafted = headers().filter(|header| crafted(header)).count();
    (headers().count() - crafted, crafted)
}

pub fn properties(item: &ParsedItem, lines: &[StatLine], exact: bool, map: bool, range: f64) -> Vec<PropertyRow> {
    let details = &item.details;
    let unique = item.rarity == Some(Rarity::Unique);
    let mut rows = Vec::new();
    let mut add = |property, value: u32, min: f64, max: Option<u32>, enabled| {
        rows.push(PropertyRow { property, value: value.into(), enabled, min: Some(min), max: max.map(f64::from) });
    };
    let near = |value: u32, range: f64| round(f64::from(value) * (1.0 - range / 100.0), false, false);
    if let Some(links) = details.links {
        add(Property::Links, links, links.into(), None, true);
    }
    if details.white_sockets > 0 {
        add(Property::WhiteSockets, details.white_sockets, details.white_sockets.into(), None, false);
    }
    if let Some((min, max)) = area_level(item) {
        add(Property::AreaLevel, details.area_level.unwrap_or(min), min.into(), max, true);
    }
    // Few listings show a tier, so this alone usually empties the search.
    if let Some(tier) = details.unidentified_tier {
        add(Property::UnidentifiedTier, tier, tier.into(), None, false);
    }
    if !unique && let Some((job, level)) = details.job {
        add(Property::Job(job), level, level.into(), None, true);
    }
    if !unique && let Some((open, all)) = details.wings {
        add(Property::WingsRevealed, open, open.into(), None, true);
        add(Property::WingsTotal, all, all.into(), None, true);
    }
    let small = if exact { range.min(2.0) } else { range };
    if (exact || unique) && let Some(percentile) = item.base_percentile(lines) {
        add(Property::BasePercentile, percentile as u32, near(percentile as u32, small), None, percentile >= 50.0);
    }
    if let Some(strands) = details.memory_strands {
        add(Property::MemoryStrands, strands, near(strands, small), None, exact && strands >= 60);
    }
    if (map || item.category == Some("Chart")) && !unique && details.reward.is_none() {
        let valuable = details.area_values.iter().any(|(kind, _)| {
            matches!(kind, AreaValue::MoreScarabs | AreaValue::MoreCurrency | AreaValue::MoreCards)
        });
        for &(kind, value) in &details.area_values {
            let enabled = match kind {
                // The trade site does not know atlas drops yet.
                AreaValue::AtlasDrops => continue,
                AreaValue::MoreMaps => false,
                AreaValue::Rarity => !valuable,
                _ => true,
            };
            add(Property::Area(kind), value, near(value, range), None, enabled);
        }
        if map && affixes(item).0 == 8 {
            add(Property::Modifiers, 8, 8.0, None, true);
        }
    }
    rows
}

/// Sums over modifiers that do the same, for both games. Resistances have their own.
pub fn totals(game: Game, lines: &[StatLine], unique: bool, tick: bool, range: f64) -> Vec<StatRow> {
    const LIFE: &str = "pseudo_total_life";
    const SPEED: &str = "pseudo_increased_movement_speed";
    // The PoE2 site has few of these. The energy shield of its armour is a property.
    const POE2: [&str; 7] = [
        LIFE, SPEED, "pseudo_total_mana", "pseudo_total_energy_shield",
        "pseudo_total_strength", "pseudo_total_dexterity", "pseudo_total_intelligence",
    ];
    let poe2 = game == Game::Poe2;
    // Life for a point of strength and mana for one of intelligence.
    let each = if poe2 { 2.0 } else { 0.5 };
    const ALL: &str = "1379411836";
    const STR: [&str; 5] = [ALL, "4080418644", "1535626285", "2543977012", "538848803"];
    const DEX: [&str; 4] = [ALL, "3261801346", "538848803", "2300185227"];
    const INT: [&str; 5] = [ALL, "328541901", "1535626285", "2543977012", "2300185227"];
    // Id, text, the modifier it needs, and others with half or full weight.
    type Rule = (&'static str, &'static str, &'static [&'static str], &'static [&'static str], f64);
    let rules: [Rule; 17] = [
        (LIFE, t("생명력 최대치 합계 +#", "Total maximum life +#"), &["3299347043"], &STR, each),
        ("pseudo_total_mana", t("마나 최대치 합계 +#", "Total maximum mana +#"), &["1050105434"], &INT, each),
        ("pseudo_total_energy_shield", t("에너지 보호막 최대치 합계 +#", "Total maximum energy shield +#"), &["3489782002"], &[], 1.0),
        ("pseudo_increased_energy_shield", t("에너지 보호막 최대치 합계 #% 증가", "Total #% increased maximum energy shield"), &["2482852589"], &[], 1.0),
        ("pseudo_total_strength", t("힘 합계 +#", "Total strength +#"), &STR, &[], 1.0),
        ("pseudo_total_dexterity", t("민첩 합계 +#", "Total dexterity +#"), &DEX, &[], 1.0),
        ("pseudo_total_intelligence", t("지능 합계 +#", "Total intelligence +#"), &INT, &[], 1.0),
        (SPEED, t("이동 속도 합계 #% 증가", "Total #% increased movement speed"), &["2250533757"], &[], 1.0),
        ("pseudo_total_attack_speed", t("공격 속도 합계 +#%", "Total attack speed +#%"), &["681332047"], &[], 1.0),
        ("pseudo_total_cast_speed", t("시전 속도 합계 +#%", "Total cast speed +#%"), &["2891184298"], &[], 1.0),
        ("pseudo_increased_physical_damage", t("물리 피해 합계 #% 증가", "Total #% increased physical damage"), &["1310194496"], &[], 1.0),
        ("pseudo_global_critical_strike_multiplier", t("치명타 피해 배율 합계 +#%", "Total critical strike multiplier +#%"), &["3556824919"], &[], 1.0),
        ("pseudo_critical_strike_chance_for_spells", t("주문 치명타 확률 합계 +#%", "Total critical strike chance for spells +#%"), &["737908626"], &["587431675"], 1.0),
        ("pseudo_increased_spell_damage", t("주문 피해 합계 #% 증가", "Total #% increased spell damage"), &["2974417149"], &[], 1.0),
        ("pseudo_increased_lightning_damage", t("번개 피해 합계 #% 증가", "Total #% increased lightning damage"), &["2231156303"], &["3141070085"], 1.0),
        ("pseudo_increased_cold_damage", t("냉기 피해 합계 #% 증가", "Total #% increased cold damage"), &["3291658075"], &["3141070085"], 1.0),
        ("pseudo_increased_fire_damage", t("화염 피해 합계 #% 증가", "Total #% increased fire damage"), &["3962278098"], &["3141070085"], 1.0),
    ];
    let mut rows = Vec::new();
    for (id, text, needed, others, weight) in rules {
        if poe2 && !POE2.contains(&id) {
            continue;
        }
        // They decide the price of most rare items.
        let main = id == LIFE || poe2 && id == SPEED;
        let (mut value, mut sources, mut found, mut other) = (0.0, 0, false, 0.0);
        for line in lines {
            let Some(roll) = line.roll else { continue };
            let is = |hashes: &[&str]| line.trade_ids.iter().any(|id| hashes.contains(&hash(id)));
            if is(needed) {
                (value, sources, found) = (value + roll.value, sources + 1, true);
            } else if is(others) {
                (value, sources, other) = (value + roll.value * weight, sources + 1, other + roll.value * weight);
            }
        }
        // Otherwise one line alone says it already.
        if !found || value <= 0.0 || sources < 2 && (unique || !main) {
            continue;
        }
        let value = round(value, false, false);
        // Nobody sees in the item that strength is life.
        let from = match id {
            LIFE => Some(t("힘으로 #", "# from strength")),
            "pseudo_total_mana" => Some(t("지능으로 #", "# from intelligence")),
            _ => None,
        };
        let note = from.filter(|_| other != 0.0).map(|from| from.replace('#', &format!("{:+}", round(other, false, false))));
        rows.push(StatRow {
            line: StatLine {
                text: text.replace('#', &value.to_string()),
                kind: StatKind::Pseudo,
                affix: None,
                tier: None,
                trade_ids: vec![format!("pseudo.{id}")],
                roll: Some(Roll { value, range: None }),
                better: Better::Higher,
                inverted: false,
                negated: false,
            },
            enabled: tick && main,
            any_kind: None,
            note,
            min: Some(round(value * (1.0 - range / 100.0), false, false)),
            max: None,
        });
    }
    rows
}

/// Yes or no conditions. The hidden ones keep dearer items out of the result.
pub fn flags(item: &ParsedItem, lines: &[StatLine], exact: bool, craftable: bool, english: bool) -> Vec<Flag> {
    let details = &item.details;
    let unique = item.rarity == Some(Rarity::Unique);
    let gear = craftable && item.map_tier.is_none() && item.category != Some("Map");
    let mut flags = Vec::new();
    let misc = |key, value: bool| Sends::Option("misc_filters", key, value.to_string());
    let mut add = |label: &str, enabled: bool, sends: Sends| {
        flags.push(Flag { label: label.into(), enabled, hidden: false, sends });
    };

    if details.influences.len() <= 2 {
        for influence in &details.influences {
            let label = match *influence {
                "shaper" => t("쉐이퍼", "Shaper"),
                "elder" => t("엘더", "Elder"),
                "crusader" => t("십자군", "Crusader"),
                "hunter" => t("사냥꾼", "Hunter"),
                "redeemer" => t("대속자", "Redeemer"),
                _ => t("전쟁군주", "Warlord"),
            };
            add(label, exact, Sends::Stat(format!("pseudo.pseudo_has_{influence}_influence")));
        }
    }
    if details.foil {
        add(t("반짝이", "Foil"), true, Sends::Rarity("uniquefoil"));
    }
    if details.foulborn {
        add(t("삿된", "Foulborn"), true, misc("foulborn_item", true));
    }
    if details.vestigial {
        add(t("흔적", "Vestigial"), true, misc("vestigial", true));
    }
    // No listing has this mark yet, so ticking it would find nothing.
    if details.fated {
        add(t("예견된", "Fated"), false, misc("fated", true));
    }
    if details.synthesised {
        add(t("결합된", "Synthesised"), exact, misc("synthesised_item", true));
    }
    if details.twice_corrupted {
        add(t("두 번 타락", "Twice corrupted"), true, misc("twice_corrupted", true));
    }
    let fractured = lines.iter().any(|line| line.kind == StatKind::Fractured);
    if fractured {
        add(t("분열된", "Fractured"), exact, misc("fractured_item", true));
    }
    if details.split {
        add(t("분할됨", "Split"), false, misc("split", true));
    }
    if let Some(reward) = &details.reward {
        let name = if english { &reward.ref_name } else { &reward.name };
        let label = format!("{}: {}", t("보상", "Reward"), reward.name);
        add(&label, true, Sends::Option("map_filters", "map_completion_reward", name.clone()));
        if !has(lines, &["1095765106"]) {
            add(t("사망 시 소멸 없음", "Not lost on death"), true, Sends::Not("explicit.stat_1095765106".into()));
        }
    }
    if details.priceless && !unique {
        let label = t("환산 불가능한 가치", "Priceless");
        add(label, true, Sends::Option("heist_filters", "heist_objective_value", "priceless".into()));
    }
    let kind = |kind| lines.iter().any(|line| line.kind == kind);
    if item.category == Some("Heist Blueprint") && !unique && !kind(StatKind::Enchant) {
        add(t("인챈트 없음", "No enchantment"), true, Sends::Not("pseudo.pseudo_number_of_enchant_mods".into()));
    }
    // This one always comes together with a weaker effect.
    if item.category == Some("Flask")
        && item.rarity == Some(Rarity::Magic)
        && has(lines, &["3196823591"])
        && !has(lines, &["2448920197", "3529940209"])
    {
        add(t("효과 감소 없음", "No reduced effect"), true, Sends::Not("explicit.stat_2448920197".into()));
    }
    let free = !item.corrupted && !item.mirrored;
    let (own, crafted) = affixes(item);
    if gear && free && item.rarity == Some(Rarity::Rare) && own == 5 {
        let ids = ["empty_affix", "crafted"].map(|kind| format!("pseudo.pseudo_number_of_{kind}_mods"));
        let label = if crafted > 0 { t("제작 속성", "Crafted modifier") } else { t("빈 속성", "Empty modifier") };
        add(label, false, Sends::Any(ids.to_vec()));
    }

    let mut hide = |sends| flags.push(Flag { label: String::new(), enabled: true, hidden: true, sends });
    if unique && craftable {
        for (key, known) in [("foulborn_item", details.foulborn), ("vestigial", details.vestigial)] {
            if !known {
                hide(misc(key, false));
            }
        }
    }
    if !unique && gear && free {
        if !fractured {
            hide(misc("fractured_item", false));
        }
        if exact && !details.split && !details.synthesised && !fractured && details.influences.is_empty() {
            hide(misc("split", false));
        }
    }
    if item.rarity == Some(Rarity::Gem) && item.corrupted && item.gem_level >= Some(20) && !kind(StatKind::Imbued) {
        hide(misc("gem_imbued", false));
    }
    let blight = |key, value: bool| Sends::Option("map_filters", key, value.to_string());
    match item.trade_disc.as_deref() {
        Some("blighted") => hide(blight("map_blighted", true)),
        Some("uberblighted") => hide(blight("map_uberblighted", true)),
        _ if item.ref_name == "Map" => {
            hide(blight("map_blighted", false));
            hide(blight("map_uberblighted", false));
        }
        _ => {}
    }
    flags
}
