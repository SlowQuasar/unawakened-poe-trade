//! Weapon and defence values, and the totals the trade site compares them by.

use crate::{GameData, ParsedItem};
use core_types::{Game, StatLine};

/// The numbers printed on the item.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Equipment {
    pub physical: Option<(f64, f64)>,
    /// Average hit, all elements together.
    pub elemental: f64,
    /// Average hit.
    pub chaos: f64,
    pub attacks: Option<f64>,
    pub crit: Option<f64>,
    pub armour: Option<f64>,
    pub evasion: Option<f64>,
    pub energy_shield: Option<f64>,
    pub ward: Option<f64>,
    pub block: Option<f64>,
}

/// Damage per second as the trade site counts it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dps {
    /// Physical, elemental and chaos.
    pub total: f64,
    pub physical: f64,
    pub elemental: f64,
}

/// Summed resistances from every modifier of an item.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Resistances {
    /// Fire, cold and lightning added up.
    pub elemental: f64,
    pub chaos: f64,
    /// How many modifiers give any of them.
    pub sources: usize,
}

fn first_number(text: &str) -> Option<f64> {
    let text = text.trim_start_matches('+');
    let end = text.find(|c: char| !c.is_ascii_digit() && c != '.' && c != ',').unwrap_or(text.len());
    text[..end].replace(',', "").parse().ok()
}

/// "21-39 (augmented)"
fn hit(text: &str) -> Option<(f64, f64)> {
    let low = first_number(text)?;
    let high = text.split_once(['-', '–', '~']).and_then(|(_, high)| first_number(high));
    Some((low, high.unwrap_or(low)))
}

/// "6-8 (augmented), 2-4 (augmented)", one hit per element.
fn average_hits(text: &str) -> f64 {
    text.split(", ").filter_map(hit).map(|(low, high)| (low + high) / 2.0).sum()
}

impl Equipment {
    pub(crate) fn read(&mut self, line: &str, d: &GameData) {
        let value = |key| d.key(key).and_then(|label| line.strip_prefix(label));
        // Named differently in PoE1 and PoE2.
        let ward = if d.key("TAG_WARD").is_some() { "TAG_WARD" } else { "RUNIC_WARD" };
        for (key, slot) in [
            ("ATTACK_SPEED", &mut self.attacks),
            ("CRIT_CHANCE", &mut self.crit),
            ("ARMOUR", &mut self.armour),
            ("EVASION", &mut self.evasion),
            ("ENERGY_SHIELD", &mut self.energy_shield),
            (ward, &mut self.ward),
            ("BLOCK_CHANCE", &mut self.block),
        ] {
            if let Some(text) = value(key) {
                *slot = first_number(text);
                return;
            }
        }
        if let Some(text) = value("PHYSICAL_DAMAGE") {
            self.physical = hit(text);
        }
        // PoE2 names the element when there is only one.
        for key in ["ELEMENTAL_DAMAGE", "FIRE_DAMAGE", "COLD_DAMAGE", "LIGHTNING_DAMAGE"] {
            if let Some(text) = value(key) {
                self.elemental += average_hits(text);
            }
        }
        // The data files have no label for this one.
        if let Some(text) = ["카오스 피해: ", "Chaos Damage: "].iter().find_map(|label| line.strip_prefix(label)) {
            self.chaos = average_hits(text);
        }
    }
}

impl ParsedItem {
    /// The trade site compares items as if they had 20% quality.
    /// In PoE2 that leaves out items whose quality can no longer change.
    fn at_max_quality(&self, value: f64) -> f64 {
        let quality = f64::from(self.quality.unwrap_or(0));
        if quality >= 20.0 || self.game == Game::Poe2 && (self.corrupted || self.mirrored) {
            return value;
        }
        (value * 1.2 / (1.0 + quality / 100.0)).round()
    }

    pub fn dps(&self) -> Option<Dps> {
        let weapon = &self.equipment;
        let attacks = weapon.attacks?;
        let physical = weapon.physical.map_or(0.0, |(low, high)| {
            (self.at_max_quality(low) + self.at_max_quality(high)) / 2.0 * attacks
        });
        let elemental = weapon.elemental * attacks;
        Some(Dps { total: physical + elemental + weapon.chaos * attacks, physical, elemental })
    }

    /// Armour, evasion, energy shield and ward, in this order.
    pub fn defences(&self) -> [Option<f64>; 4] {
        let e = &self.equipment;
        [e.armour, e.evasion, e.energy_shield, e.ward].map(|value| value.map(|value| self.at_max_quality(value)))
    }
}

/// Elements counted and whether chaos is included, by stat. The ids are the same in both games.
const RESISTANCES: [(&str, f64, f64); 12] = [
    ("3372524247", 1.0, 0.0), // fire
    ("4220027924", 1.0, 0.0), // cold
    ("1671376347", 1.0, 0.0), // lightning
    ("2901986750", 3.0, 0.0), // all elemental
    ("2915988346", 2.0, 0.0), // fire and cold
    ("3441501978", 2.0, 0.0), // fire and lightning
    ("4277795662", 2.0, 0.0), // cold and lightning
    ("2923486259", 0.0, 1.0), // chaos
    ("378817135", 1.0, 1.0),  // fire and chaos
    ("3393628375", 1.0, 1.0), // cold and chaos
    ("3465022881", 1.0, 1.0), // lightning and chaos
    ("2016723660", 3.0, 1.0), // all
];

pub fn resistances(lines: &[StatLine]) -> Resistances {
    let mut sum = Resistances::default();
    for line in lines {
        let Some(roll) = line.roll else { continue };
        let known = RESISTANCES.iter().find(|(hash, ..)| {
            line.trade_ids.iter().any(|id| id.split_once(".stat_").is_some_and(|(_, stat)| stat == *hash))
        });
        if let Some((_, elements, chaos)) = known {
            sum.elemental += roll.value * elements;
            sum.chaos += roll.value * chaos;
            sum.sources += 1;
        }
    }
    sum
}
