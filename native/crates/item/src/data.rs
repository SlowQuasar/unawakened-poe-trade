use serde::Deserialize;
use std::{
    io::{self, BufRead},
    path::Path,
};

use crate::DataSet;

/// An alias, because serde would try to borrow a plain `&'static str` from its input.
type Category = &'static str;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    #[serde(default)]
    pub name: Box<str>,
    #[serde(default)]
    pub ref_name: Box<str>,
    pub namespace: Box<str>,
    pub trade_disc: Option<Box<str>>,
    /// Category in the data file's words, such as "Belt".
    #[serde(default, rename = "craftable", deserialize_with = "crate::category::from_craftable")]
    pub category: Option<Category>,
    unique: Option<Unique>,
    pub(crate) gem: Option<Box<Gem>>,
    /// Lowest and highest value by defence.
    armour: Option<Box<Armour>>,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Gem {
    pub max_level: Option<u32>,
    pub normal_variant: Option<Box<str>>,
}
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Armour {
    ar: Option<(f64, f64)>,
    ev: Option<(f64, f64)>,
    es: Option<(f64, f64)>,
    ward: Option<(f64, f64)>,
}
#[derive(Debug, Deserialize)]
struct Unique {
    base: Option<Box<str>>,
}
impl Record {
    pub fn unique_base(&self) -> Option<&str> {
        self.unique.as_ref()?.base.as_deref()
    }
    pub(crate) fn defences(&self) -> [Option<(f64, f64)>; 4] {
        self.armour.as_ref().map_or([None; 4], |a| [a.ar, a.ev, a.es, a.ward])
    }
}

// The sorted records are also the index. Equal names retain source order.
pub struct GameData {
    records: Box<[Record]>,
    strings: Vec<(Box<str>, Box<str>)>,
}

impl GameData {
    pub fn load(dir: &Path) -> io::Result<Self> {
        Self::open(&DataSet::folder(dir))
    }

    pub fn open(set: &DataSet) -> io::Result<Self> {
        let mut records = Vec::<Record>::new();
        for line in set.items.open()?.lines() {
            let line = line?;
            if !line.trim().is_empty() {
                records.push(serde_json::from_str(&line)?);
            }
        }
        records.retain(|r| !r.name.is_empty() && !r.ref_name.is_empty());
        records.sort_by(|a, b| a.name.cmp(&b.name));
        let mut strings = Vec::new();
        for line in set.strings.open()?.lines() {
            let line = line?;
            if let Some((key, value)) = line.split_once(':') {
                let key = key.trim().trim_matches(['\'', '"']);
                if (matches!(
                    key,
                    "ITEM_CLASS"
                        | "CANNOT_USE_ITEM"
                        | "RARITY"
                        | "ITEM_LEVEL"
                        | "QUALITY"
                        | "STACK_SIZE"
                        | "GEM_LEVEL"
                        | "MAP_TIER"
                        | "WAYSTONE_TIER"
                        | "CORRUPTED"
                        | "TWICE_CORRUPTED"
                        | "DOUBLE_CORRUPTED"
                        | "UNIDENTIFIED"
                        | "MIRRORED"
                        | "IMPLICIT_MODIFIER"
                        | "CORRUPTED_IMPLICIT"
                        | "CRAFTED_PREFIX"
                        | "CRAFTED_SUFFIX"
                        | "CRAFTED_MODIFIER"
                        | "FRACTURED_PREFIX"
                        | "FRACTURED_SUFFIX"
                        | "FRACTURED_MODIFIER"
                        | "DESECRATED_MODIFIER"
                        | "VISCERA_CLASS"
                        | "GRANTS_SKILL"
                        | "PHYSICAL_DAMAGE"
                        | "ELEMENTAL_DAMAGE"
                        | "FIRE_DAMAGE"
                        | "COLD_DAMAGE"
                        | "LIGHTNING_DAMAGE"
                        | "CRIT_CHANCE"
                        | "ATTACK_SPEED"
                        | "ARMOUR"
                        | "EVASION"
                        | "ENERGY_SHIELD"
                        | "TAG_WARD"
                        | "RUNIC_WARD"
                        | "BLOCK_CHANCE"
                        | "SOCKETS"
                        | "MEMORY_STRANDS"
                        | "AREA_LEVEL"
                        | "TALISMAN_TIER"
                        | "SPLIT"
                        | "UNMODIFIABLE"
                        | "FOIL_UNIQUE"
                        | "FOULBORN_NAME"
                        | "VESTIGIAL_NAME"
                        | "SECTION_SYNTHESISED"
                        | "ITEM_FATED"
                        | "ITEM_EATER"
                        | "ITEM_EXARCH"
                        | "VEILED_PREFIX"
                        | "VEILED_SUFFIX"
                        | "CHART_SULPHUR"
                ) || ["RARITY_", "MAP_", "INFLUENCE_", "VISCERA_SLOT_", "HEIST_JOB_", "HEIST_TARGET_", "HEIST_WINGS_", "INCURSION_"]
                    .iter()
                    .any(|group| key.starts_with(group)))
                    && let Some(s) = literal(value.trim_start()).or_else(|| pattern(value.trim_start()))
                {
                    strings.push((key.into(), s.into_boxed_str()));
                }
            }
        }
        let data = Self {
            records: records.into_boxed_slice(),
            strings,
        };
        if data.records.is_empty()
            || data.key("RARITY").is_none()
            || data.key("ITEM_CLASS").is_none()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "incomplete item data",
            ));
        }
        Ok(data)
    }
    pub fn lookup(&self, name: &str) -> impl Iterator<Item = &Record> {
        let i = self.records.partition_point(|r| r.name.as_ref() < name);
        self.records[i..]
            .iter()
            .take_while(move |r| r.name.as_ref() == name)
    }
    /// Every unique with this base, given by its English name.
    pub fn uniques_of(&self, base_ref: &str) -> Vec<&Record> {
        let mut found: Vec<&Record> = Vec::new();
        for record in self.records.iter().filter(|r| r.unique_base() == Some(base_ref) && &*r.namespace == "UNIQUE") {
            // Variants of one unique are listed separately.
            if !found.iter().any(|known| known.ref_name == record.ref_name) {
                found.push(record);
            }
        }
        found
    }
    /// The first record with this English name. Slow, but only a few items need it.
    pub(crate) fn by_ref(&self, namespace: &str, name: &str) -> Option<&Record> {
        self.records.iter().find(|r| *r.ref_name == *name && *r.namespace == *namespace)
    }
    /// What stands for `(.*)` in a text the data file gives as a pattern.
    pub(crate) fn inside<'a>(&self, k: &str, text: &'a str) -> Option<&'a str> {
        let (before, after) = self.key(k)?.split_once('\0')?;
        text.strip_prefix(before)?.strip_suffix(after).filter(|inside| !inside.is_empty())
    }
    pub(crate) fn key(&self, k: &str) -> Option<&str> {
        self.strings
            .iter()
            .find(|(key, _)| key.as_ref() == k)
            .map(|(_, v)| v.as_ref())
    }
    pub fn heap_bytes(&self) -> usize {
        std::mem::size_of_val(&*self.records)
            + self
                .records
                .iter()
                .map(|r| {
                    r.name.len()
                        + r.ref_name.len()
                        + r.namespace.len()
                        + r.trade_disc.as_deref().map_or(0, str::len)
                        + r.unique_base().map_or(0, str::len)
                })
                .sum::<usize>()
            + self.strings.capacity() * size_of::<(Box<str>, Box<str>)>()
            + self
                .strings
                .iter()
                .map(|(k, v)| k.len() + v.len())
                .sum::<usize>()
    }
}

/// `/^Before (.*) after$/` as the two texts, with a zero character between them.
fn pattern(s: &str) -> Option<String> {
    let (before, after) = s.strip_prefix("/^")?.split_once("$/")?.0.split_once("(.*)")?;
    let plain = |s: &str| !s.contains(['(', '[', '\\', '|', '*', '+', '?']);
    (plain(before) && plain(after)).then(|| format!("{before}\0{after}"))
}

fn literal(s: &str) -> Option<String> {
    let mut chars = s.chars();
    let quote = chars.next()?;
    if !matches!(quote, '\'' | '"') {
        return None;
    }
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c == quote {
            return Some(out);
        }
        out.push(if c == '\\' {
            match chars.next()? {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                other => other,
            }
        } else {
            c
        });
    }
    None
}
