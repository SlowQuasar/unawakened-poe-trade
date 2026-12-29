//! Writes the text for the stash search of the game out of chosen modifiers.
//! The lists and the shortest text that finds each modifier are made by `tools/data-generator`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use serde::{Deserialize, Deserializer, Serialize};

use crate::settings::t;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Waystone,
    Tablet,
    Map,
}

pub const KINDS: [Kind; 3] = [Kind::Waystone, Kind::Tablet, Kind::Map];

/// A number in the upper part of the item, which the modifiers add up to.
pub struct Total {
    /// Kept in the saved searches.
    pub id: &'static str,
    name: [&'static str; 2],
    find: [&'static str; 2],
}

impl Total {
    pub fn name(&self) -> &'static str {
        t(self.name[0], self.name[1])
    }
}

const fn total(id: &'static str, name: [&'static str; 2], find: [&'static str; 2]) -> Total {
    Total { id, name, find }
}

const WAYSTONE: &[Total] = &[
    total("rarity", ["희귀도", "Rarity"], ["템 희", "item rar"]),
    total("pack", ["무리 규모", "Pack"], ["무리 규", "pack siz"]),
    total("monster-rarity", ["몬스터 희귀도", "Mon. rarity"], ["터 희", "ter rar"]),
    total("effectiveness", ["효율", "Effect."], ["터 효", "ter eff"]),
    total("waystones", ["경로석", "Waystones"], ["출현", "drop ch"]),
];

const MAP: &[Total] = &[
    total("drops", ["획득물", "Drops"], ["획득물", "atlas dr"]),
    total("rarity", ["희귀도", "Rarity"], ["템 희", "item rar"]),
    total("pack", ["무리 규모", "Pack"], ["무리 규", "pack siz"]),
    total("maps", ["지도", "Maps"], ["도 더", "more map"]),
    total("scarabs", ["실낱", "Threads"], ["낱 더", "more thr"]),
    total("currency", ["화폐", "Currency"], ["폐 더", "more cur"]),
];

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Waystone => t("PoE2 경로석", "PoE2 waystones"),
            Self::Tablet => t("PoE2 서판", "PoE2 tablets"),
            Self::Map => t("PoE1 지도", "PoE1 maps"),
        }
    }

    pub fn totals(self) -> &'static [Total] {
        match self {
            Self::Waystone => WAYSTONE,
            Self::Tablet => &[],
            Self::Map => MAP,
        }
    }

    pub fn modifiers(self) -> impl Iterator<Item = &'static Modifier> {
        MODIFIERS.iter().filter(move |modifier| modifier.kind == self)
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Texts<T> {
    ko: T,
    en: T,
}

impl<T> Texts<T> {
    pub fn get(&self, english: bool) -> &T {
        if english { &self.en } else { &self.ko }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Affix {
    Prefix,
    Suffix,
}

#[derive(Deserialize)]
pub struct Modifier {
    pub id: String,
    kind: Kind,
    pub affix: Affix,
    /// What it belongs to, for example the tablets of one league mechanic.
    pub group: Option<String>,
    /// Its lines, with the range of the values.
    pub text: Texts<Vec<String>>,
    find: Texts<String>,
    /// Other modifiers that cannot be told apart from it.
    #[serde(default)]
    pub also: Texts<Vec<String>>,
}

static MODIFIERS: LazyLock<Vec<Modifier>> = LazyLock::new(|| {
    let read = |text| serde_json::from_str::<Vec<Modifier>>(text).expect("the lists belong to the program");
    let mut all = read(include_str!("../../data/poe2/search-options.json"));
    all.extend(read(include_str!("../../data/poe1/search-options.json")));
    all
});

/// The names of the groups, in the order they are offered.
pub fn groups() -> [(&'static str, &'static str); 9] {
    [
        ("breach", t("균열", "Breach")),
        ("expedition", t("탐험", "Expedition")),
        ("delirium", t("환영", "Delirium")),
        ("ritual", t("의식", "Ritual")),
        ("overseer", t("감독관", "Overseer")),
        ("abyss", t("심연", "Abyss")),
        ("temple", t("사원", "Temple")),
        ("irradiated", t("방사능", "Irradiated")),
        ("desecrated", t("훼손", "Desecrated")),
    ]
}

/// What was chosen, kept with the saved search so that it can be changed later.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recipe {
    pub kind: Kind,
    /// By `Modifier::id`.
    pub exclude: BTreeSet<String>,
    pub want: BTreeSet<String>,
    /// Whether the item needs all of the wanted ones.
    pub all: bool,
    /// The smallest number for each `Total::id`.
    pub least: BTreeMap<String, u32>,
}

/// One that cannot be read must not cost the user the other settings.
pub fn usable<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Recipe>, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(from)?).ok())
}

impl Recipe {
    pub fn is_empty(&self) -> bool {
        self.exclude.is_empty() && self.want.is_empty() && self.least.is_empty()
    }

    /// What goes into the search field of the game: every quoted part must fit.
    pub fn text(&self, english: bool) -> String {
        let find = |ids: &BTreeSet<String>| -> Vec<&str> {
            self.kind.modifiers().filter(|modifier| ids.contains(&modifier.id)).map(|modifier| modifier.find.get(english).as_str()).collect()
        };
        let (exclude, want) = (find(&self.exclude), find(&self.want));
        let mut parts = Vec::new();
        if !exclude.is_empty() {
            parts.push(format!("!{}", exclude.join("|")));
        }
        if self.all {
            parts.extend(want.into_iter().map(String::from));
        } else if !want.is_empty() {
            parts.push(want.join("|"));
        }
        for total in self.kind.totals() {
            if let Some(least) = self.least.get(total.id).filter(|least| **least > 0) {
                parts.push(format!("{}.*({})%", total.find[usize::from(english)], at_least(*least)));
            }
        }
        parts.iter().map(|part| format!("\"{part}\"")).collect::<Vec<_>>().join(" ")
    }
}

/// Finds this number and every larger one up to 999.
fn at_least(number: u32) -> String {
    let digits: Vec<u32> = number.to_string().bytes().map(|digit| u32::from(digit - b'0')).collect();
    let any = |count: usize| "\\d".repeat(count);
    let from = |digit: u32| match digit {
        0 => "\\d".to_owned(),
        9 => "9".to_owned(),
        _ => format!("[{digit}-9]"),
    };
    let mut parts = Vec::new();
    let mut same = String::new();
    for (index, digit) in digits.iter().enumerate() {
        let left = digits.len() - index - 1;
        // The last digit may be equal, the ones before must be larger here.
        let start = if left == 0 { *digit } else { digit + 1 };
        // With only zeros after it the equal ones are included as well.
        if left > 0 && digits[index + 1..].iter().all(|digit| *digit == 0) {
            parts.push(format!("{same}{}{}", from(*digit), any(left)));
            break;
        }
        if start <= 9 {
            parts.push(format!("{same}{}{}", from(start), any(left)));
        }
        same += &digit.to_string();
    }
    if digits.len() < 3 {
        // Two digits are also the end of three.
        parts.push(any(digits.len() + 1));
    }
    parts.join("|")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The part of regular expressions that is used here.
    fn finds(pattern: &str, text: &str) -> bool {
        fn here(pattern: &[char], text: &[char]) -> bool {
            match pattern {
                [] => true,
                ['.', '*', rest @ ..] => (0..=text.len()).any(|skip| here(rest, &text[skip..])),
                ['\\', 'd', rest @ ..] => text.first().is_some_and(char::is_ascii_digit) && here(rest, &text[1..]),
                ['[', low, '-', high, ']', rest @ ..] => text.first().is_some_and(|c| (low..=high).contains(&c)) && here(rest, &text[1..]),
                ['(', rest @ ..] => {
                    let end = rest.iter().position(|c| *c == ')').unwrap();
                    rest[..end].split(|c| *c == '|').any(|part| here(&[part, &rest[end + 1..]].concat(), text))
                }
                [c, rest @ ..] => text.first() == Some(c) && here(rest, &text[1..]),
            }
        }
        let text: Vec<char> = text.to_lowercase().chars().collect();
        let whole = if pattern.contains('(') { vec![pattern] } else { pattern.split('|').collect() };
        whole.iter().any(|part| {
            let part: Vec<char> = part.chars().collect();
            (0..=text.len()).any(|start| here(&part, &text[start..]))
        })
    }

    /// Whether the game would highlight an item with these lines.
    fn found(search: &str, lines: &[String]) -> bool {
        search.split('"').filter(|part| !part.trim().is_empty()).all(|part| match part.strip_prefix('!') {
            Some(part) => !lines.iter().any(|line| finds(part, line)),
            None => lines.iter().any(|line| finds(part, line)),
        })
    }

    #[test]
    fn numbers_from_a_limit_on() {
        for least in 1..=300 {
            let pattern = format!("a.*({})%", at_least(least));
            for value in (0..=320).chain([999]) {
                assert_eq!(finds(&pattern, &format!("a: +{value}%")), value >= least, "{least} {value} {pattern}");
            }
        }
        assert_eq!((at_least(40), at_least(45), at_least(7)), (r"[4-9]\d|\d\d\d".into(), r"[5-9]\d|4[5-9]|\d\d\d".into(), r"[7-9]|\d\d".into()));
    }

    #[test]
    fn each_modifier_is_found_alone() {
        for (kind, least) in [(Kind::Waystone, 45), (Kind::Tablet, 75), (Kind::Map, 100)] {
            assert!(kind.modifiers().count() >= least, "{kind:?}");
            for english in [false, true] {
                for modifier in kind.modifiers() {
                    let recipe = Recipe { kind, want: [modifier.id.clone()].into(), ..Default::default() };
                    let search = recipe.text(english);
                    for other in kind.modifiers() {
                        let expected = std::ptr::eq(other, modifier) || modifier.also.get(english).contains(&other.text.get(english).join(" / "));
                        assert_eq!(found(&search, other.text.get(english)), expected, "{search} {:?}", other.text.get(english));
                    }
                }
                // The totals must not be found in a modifier with a number.
                for total in kind.totals() {
                    let find = total.find[usize::from(english)];
                    assert!(!kind.modifiers().flat_map(|modifier| modifier.text.get(english)).any(|line| finds(find, line)), "{find}");
                }
            }
        }
    }

    #[test]
    fn finds_the_right_waystones() {
        let id = |text: &str| {
            let mut all = Kind::Waystone.modifiers().filter(|modifier| modifier.text.ko[0].contains(text));
            let first = all.next().unwrap_or_else(|| panic!("{text}")).id.clone();
            assert!(all.next().is_none(), "{text}");
            first
        };
        let mut recipe = Recipe { exclude: [id("원소 저항 관통"), id("시간의 사슬")].into(), least: [("rarity".into(), 40)].into(), ..Default::default() };
        let item = |rarity: u32, lines: &[&str]| {
            let top = [format!("아이템 희귀도: +{rarity}%"), "몬스터 희귀도: +90%".into(), "경로석 출현 확률: +95%".into(), "아이템 희귀도: 희귀".into()];
            top.into_iter().chain(lines.iter().map(|line| line.to_string())).collect::<Vec<_>>()
        };
        let (pierce, slow, fire) = ("몬스터 피해가 15%의 원소 저항 관통", "지역이 시간의 사슬 저주에 걸림", "몬스터가 피해의 22%를 추가 화염 피해로 줌");
        assert!(found(&recipe.text(false), &item(41, &[fire])));
        assert!(!found(&recipe.text(false), &item(39, &[fire])));
        assert!(!found(&recipe.text(false), &item(41, &[fire, pierce])));
        assert!(!found(&recipe.text(false), &item(41, &[slow])));
        recipe = Recipe { want: [id("추가 화염 피해"), id("시간의 사슬")].into(), ..Default::default() };
        assert!(found(&recipe.text(false), &item(0, &[fire])) && !found(&recipe.text(false), &item(0, &[pierce])));
        recipe.all = true;
        assert!(!found(&recipe.text(false), &item(0, &[fire])) && found(&recipe.text(false), &item(0, &[fire, slow])));
        assert_eq!((Recipe::default().text(false), Recipe::default().is_empty()), (String::new(), true));
    }

    #[test]
    fn unknown_things_in_a_saved_recipe_do_no_harm() {
        let recipe: Recipe = serde_json::from_str(r#"{"kind":"map","want":["GoneInThePatch"],"least":{"gone":5,"pack":20},"new":1}"#).unwrap();
        assert_eq!(recipe.text(false), r#""무리 규.*([2-9]\d|\d\d\d)%""#);
    }
}
