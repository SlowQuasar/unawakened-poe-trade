use crate::source::{Reader, Text};
use crate::{DataSet, ModifierKind, ParsedItem, Rarity};
use core_types::{Affix, Better, Game, Roll, StatKind, StatLine};
use serde_json::Value;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, BufRead, Seek, SeekFrom},
    path::Path,
};

// Separate arrays avoid four bytes of alignment padding per entry.
pub struct StatData {
    text: Text,
    hashes: Box<[u64]>,
    offsets: Box<[u32]>,
    max_lines: usize,
}

fn hash(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

pub(crate) fn stats(row: &Value) -> &[Value] {
    row["stats"].as_array().map_or(std::slice::from_ref(row), Vec::as_slice)
}

pub(crate) fn matchers(stat: &Value) -> impl Iterator<Item = &Value> {
    stat["matchers"].as_array().into_iter().flatten()
}

fn strings(m: &Value) -> impl Iterator<Item = &str> {
    [m["string"].as_str(), m["advanced"].as_str()].into_iter().flatten()
}

impl StatData {
    pub fn load(dir: &Path) -> io::Result<Self> {
        Self::open(&DataSet::folder(dir))
    }

    pub fn open(set: &DataSet) -> io::Result<Self> {
        let text = set.stats.clone();
        let mut reader = text.open()?;
        let mut index = Vec::new();
        let mut max_lines = 1;
        let mut line = String::new();
        let mut offset = 0u32;
        loop {
            line.clear();
            let len = reader.read_line(&mut line)?;
            if len == 0 {
                break;
            }
            if !line.trim().is_empty() {
                let row: Value = serde_json::from_str(&line)?;
                for s in stats(&row).iter().flat_map(matchers).flat_map(strings) {
                    max_lines = max_lines.max(s.lines().count());
                    index.push((hash(s), offset));
                }
            }
            offset = offset.checked_add(len.try_into().map_err(io::Error::other)?)
                .ok_or_else(|| io::Error::other("stats file exceeds 4 GiB"))?;
        }
        index.sort_unstable();
        index.dedup();
        let (hashes, offsets): (Vec<_>, Vec<_>) = index.into_iter().unzip();
        Ok(Self {
            text,
            hashes: hashes.into_boxed_slice(),
            offsets: offsets.into_boxed_slice(),
            max_lines,
        })
    }

    pub fn heap_bytes(&self) -> usize {
        self.hashes.len() * 12
    }

    fn lookup(&self, file: &mut Reader, item: &ParsedItem, key: &str,
              pattern: &str, roll: Option<Roll>) -> Option<Matched> {
        let h = hash(pattern);
        let start = self.hashes.partition_point(|&x| x < h);
        let mut found = None;
        for i in start..self.hashes.len() {
            if self.hashes[i] != h {
                break;
            }
            file.seek(SeekFrom::Start(self.offsets[i].into())).ok()?;
            let mut line = String::new();
            file.read_line(&mut line).ok()?;
            let row = serde_json::from_str(&line).ok()?;
            if let Some(hit) = resolve(&row, item, key, pattern, roll) {
                if found.as_ref().is_some_and(|prev| prev != &hit) {
                    return None;
                }
                found = Some(hit);
            }
        }
        found
    }
}

fn category(item: &ParsedItem, expected: &str) -> bool {
    let class = item.item_class.as_str();
    let name = match class {
        "갑옷" | "Body Armours" => "Body Armour",
        "장갑" => "Gloves",
        "장화" => "Boots",
        "투구" | "Helmets" => "Helmet",
        "방패" | "Shields" => "Shield",
        "집중구" | "Foci" => "Focus",
        "버클러" | "Bucklers" => "Buckler",
        "셉터" | "Sceptres" => "Sceptre",
        "마법봉" | "Wands" => "Wand",
        "지팡이" | "Staves" => "Staff",
        "양손 철퇴" | "Two Hand Maces" => "Two Hand Mace",
        "허리띠" | "Belts" => "Belt",
        "목걸이" | "Amulets" => "Amulet",
        "성역 유물" | "Sanctum Relics" => "Sanctum Relic",
        "팅크" | "Tinctures" => "Tincture",
        "우상" | "Idols" => "Idol",
        "호신부" | "Charms" => "Charm",
        "주얼" | "Jewels" => "Jewel",
        "플라스크" => "Flask",
        "서판" | "Tablet" | "Tablets" => "TowerAugment",
        _ => class,
    };
    // The data file knows the category in every language; the class text is only a fallback.
    let name = match item.category {
        Some("Relic") => "Sanctum Relic",
        Some(category) => category,
        None => name,
    };
    if let Some(id) = item.trade_category() {
        match expected {
            "ARMOUR" => return id.starts_with("armour.") && id != "armour.quiver",
            "WEAPON" => return id.starts_with("weapon."),
            "SHIELD" => return id == "armour.buckler" || id == "armour.targe" || id.ends_with("shield"),
            "HEIST_EQUIPMENT" => return id.starts_with("heistequipment."),
            _ => {}
        }
    }
    match expected {
        "Unique" => item.rarity == Some(Rarity::Unique),
        "Overseer Tablet" => item.ref_name == expected,
        "ARMOUR" => matches!(name, "Body Armour" | "Gloves" | "Boots" | "Helmet"
            | "Shield" | "Focus" | "Buckler" | "Tower Shields" | "Targes" | "Crest Shields"
            | "대형 방패" | "타지" | "문장 방패"),
        "SHIELD" => matches!(name, "Shield" | "Buckler" | "Tower Shields" | "Targes" | "Crest Shields"
            | "대형 방패" | "타지" | "문장 방패"),
        "WEAPON" => matches!(name, "Staff" | "Wand" | "Sceptre" | "Two Hand Mace"
            | "Claws" | "Daggers" | "Rune Daggers" | "Bows" | "Crossbows" | "Warstaves"
            | "Fishing Rods" | "Spears" | "Flails" | "Traps" | "Quarterstaves"
            | "한손 검" | "양손 검" | "한손 도끼" | "양손 도끼" | "한손 철퇴" | "찌르기 한손 검"
            | "클로" | "단검" | "룬 단검" | "활" | "석궁" | "전쟁지팡이" | "낚싯대"
            | "창" | "철퇴" | "육척봉" | "덫" | "전쟁 지팡이")
            || (item.game == Game::Poe2 && matches!(name, "Talismans" | "부적"))
            || name.ends_with("Hand Swords") || name.ends_with("Hand Axes") || name == "One Hand Maces",
        "HEIST_EQUIPMENT" => matches!(name, "Heist Brooches" | "Heist Cloaks" | "Heist Tools"
            | "Heist Gear" | "강탈 브로치" | "강탈 망토" | "강탈 도구" | "강탈 장비"),
        "Flask" => name == "Flask" || name.ends_with(" Flasks") || name.ends_with(" 플라스크"),
        _ => name == expected,
    }
}

#[derive(PartialEq)]
struct Matched {
    ids: Vec<String>,
    roll: Option<Roll>,
    better: Better,
    inverted: bool,
    negated: bool,
}

fn resolve(row: &Value, item: &ParsedItem, key: &str, pattern: &str, roll: Option<Roll>) -> Option<Matched> {
    let all = stats(row);
    let matcher = |i: usize| matchers(&all[i]).find(|m| strings(m).any(|s| s == pattern));
    // Verify the full text even for a single hash hit.
    let original = (0..all.len()).find_map(matcher)?;
    let ids = |i: usize| all[i]["trade"]["ids"][key].as_array();
    let eligible: Vec<_> = (0..all.len()).filter(|&i| ids(i).is_some()).collect();
    let rule = &row["resolve"];
    let strategy = rule["strat"].as_str().unwrap_or("");
    let position = |kind: &str| rule["kind"].as_array()?.iter().position(|k| k == kind);
    let mut selected = Vec::new();
    if eligible.len() == 1 && (strategy != "select" || item.game == Game::Poe2) {
        selected.push(eligible[0]);
    } else {
        match strategy {
            "select" | "filter" | "only-type" | "with-ref" => {
                let test = &rule["test"];
                let candidates: Vec<_> = (0..all.len())
                    .filter(|i| item.game == Game::Poe1 || eligible.contains(i)).collect();
                let exact = |&i: &usize| match strategy {
                    "with-ref" => test[i] == item.ref_name,
                    "only-type" => test[i][key].as_str().is_some_and(|s| category(item, s)),
                    _ => test[i].as_str().is_some_and(|s| category(item, s)),
                };
                let has_exact = candidates.iter().any(exact);
                if strategy == "with-ref" && !has_exact {
                    // An item the rule does not know: search for either.
                    selected = eligible;
                } else {
                    selected.push(candidates.into_iter().find(|&i| {
                        (if has_exact { exact(&i) } else { test[i].is_null() })
                            && (strategy != "filter" || matcher(i).is_some())
                    })?);
                }
            }
            "trivial-merge" => selected.extend(eligible.into_iter().filter(|&i| matcher(i).is_some())),
            "flag-merge" => {
                let flag = position("flag")?;
                selected.push(position("value")?);
                if matcher(flag).is_some() || roll.is_some_and(|r| Some(r.value) == all[flag]["matchers"][0]["value"].as_f64()) {
                    selected.push(flag);
                }
            }
            "percent-merge" => {
                let pct = position("percent")?;
                if matcher(pct).is_some_and(|m| m["value"] == 100) {
                    selected.extend([pct, position("value")?]);
                } else {
                    selected.push(eligible.into_iter().find(|&i| matcher(i).is_some())?);
                }
            }
            _ => return None,
        }
    }
    let first = *selected.first()?;
    let stat = &all[first];
    let m = matcher(first).unwrap_or(original);
    let mut trade_ids = Vec::new();
    for i in selected {
        for id in ids(i)? {
            let id = id.as_str()?.to_owned();
            if !trade_ids.contains(&id) {
                trade_ids.push(id);
            }
        }
    }
    let mut roll = roll.or_else(|| m["value"].as_f64().map(|value| Roll { value, range: None }));
    if m["negate"] == true && let Some(r) = &mut roll {
        r.value = -r.value;
        r.range = r.range.map(|(a,b)| (-b,-a));
    }
    Some(Matched {
        ids: trade_ids,
        roll,
        better: match stat["better"].as_i64() {
            Some(1) => Better::Higher,
            Some(-1) => Better::Lower,
            _ => Better::Neither,
        },
        inverted: stat["trade"]["inverted"] == true,
        negated: m["negate"] == true,
    })
}

fn number(s: &str) -> Option<(f64, usize)> {
    let bytes = s.as_bytes();
    let mut i = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let start = i;
    while bytes.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    if i == start {
        return None;
    }
    if bytes.get(i) == Some(&b'.') && bytes.get(i+1).is_some_and(u8::is_ascii_digit) {
        i += 1;
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
    }
    Some((s[..i].parse().ok()?, i))
}

fn bounds(s: &str) -> Option<((f64, f64), usize)> {
    let inner = s.strip_prefix('(')?.split_once(')')?.0;
    let (a, n) = number(inner)?;
    let b = if n == inner.len() {
        a
    } else {
        let rest = inner[n..].strip_prefix('-')?;
        let (b, len) = number(rest)?;
        if len != rest.len() {
            return None;
        }
        b
    };
    Some(((a.min(b), a.max(b)), inner.len()+2))
}

struct Translation {
    text: String,
    numbers: Vec<(std::ops::Range<usize>, Roll)>,
}

fn tokenize(raw: &str) -> Translation {
    let mut text = String::new();
    let mut numbers = Vec::new();
    let mut s = raw.trim_end_matches(" — 변경이 불가능한 값").trim_end_matches(" — Unscalable Value");
    while let Some(c) = s.chars().next() {
        if !(matches!(c, '+' | '-') && text.ends_with(|ch: char| ch.is_ascii_digit()))
            && let Some((value, n)) = number(s)
        {
            let start = text.len();
            text.push_str(&s[..n]);
            s = &s[n..];
            let range = bounds(s).map(|(pair, len)| {
                s = &s[len..];
                (pair.0.min(value), pair.1.max(value))
            });
            numbers.push((start..text.len(), Roll { value, range }));
        } else {
            text.push(c);
            s = &s[c.len_utf8()..];
        }
    }
    Translation { text, numbers }
}

fn sum(a: Roll, b: Roll) -> Roll {
    let (lo, hi) = a.range.unwrap_or((a.value, a.value));
    let (min, max) = b.range.unwrap_or((b.value, b.value));
    Roll {
        value: a.value + b.value,
        range: (a.range.is_some() || b.range.is_some()).then_some((lo+min, hi+max)),
    }
}

/// Adds a line of the same stat, also in the text: "+44 to maximum Life" and "+185 to maximum Life".
/// `ours`, `theirs`: which numbers of the texts were rolled.
fn add_up(line: &mut StatLine, ours: &mut Vec<usize>, hit: &Matched, text: String, theirs: Vec<usize>) {
    let (Some(a), Some(b)) = (line.roll, hit.roll) else {
        line.roll = line.roll.or(hit.roll);
        return;
    };
    let total = sum(a, b);
    line.roll = Some(total);
    let (first, second) = (tokenize(&line.text), tokenize(&text));
    if ours.len() == 2 && *ours == theirs {
        for &at in ours.iter().rev() {
            let value = first.numbers[at].1.value + second.numbers[at].1.value;
            replace_number(&mut line.text, first.numbers[at].0.clone(), value);
        }
        return;
    }
    // "10% reduced" and "30% increased" make "20% increased".
    let other = a.value * total.value < 0.;
    let (base, at) = if other { (second, &theirs) } else { (first, &*ours) };
    if let [at] = at[..] {
        line.text = base.text;
        replace_number(&mut line.text, base.numbers[at].0.clone(), total.value);
        if other {
            line.negated = hit.negated;
            *ours = theirs;
        }
    }
}

/// Keeps the way the text writes the sign.
fn replace_number(text: &mut String, span: std::ops::Range<usize>, value: f64) {
    let value = (value * 100.).round() / 100.;
    let new = match text.as_bytes()[span.start] {
        b'+' | b'-' => format!("{value:+}"),
        _ => value.abs().to_string(),
    };
    text.replace_range(span, &new);
}

impl Translation {
    /// Also says which numbers make the roll.
    fn find(&self, mut lookup: impl FnMut(&str, Option<Roll>) -> Option<Matched>) -> Option<(Matched, Vec<usize>)> {
        // Some numbers are literal parts of the stat. Try fixed text, then one
        // variable, then pairs (added damage uses their average).
        let mut attempt = |pattern: &str, roll| {
            lookup(pattern, roll).or_else(|| {
                if pattern.contains("()") || pattern.contains("(...)") {
                    lookup(&pattern.replace("()", "").replace("(...)", ""), roll)
                } else {
                    None
                }
            })
        };
        if let Some(hit) = attempt(&self.text, None) {
            return Some((hit, vec![]));
        }
        for (at, (span, r)) in self.numbers.iter().enumerate().rev() {
            let mut pattern = self.text.clone();
            pattern.replace_range(span.clone(), "#");
            if let Some(hit) = attempt(&pattern, Some(*r)) {
                return Some((hit, vec![at]));
            }
        }
        for (i, (right, b)) in self.numbers.iter().enumerate() {
            for (j, (left, a)) in self.numbers[..i].iter().enumerate() {
                let mut pattern = self.text.clone();
                pattern.replace_range(right.clone(), "#");
                pattern.replace_range(left.clone(), "#");
                let total = sum(*a, *b);
                let avg = Roll {
                    value: total.value / 2.,
                    range: total.range.map(|(l,h)| (l/2., h/2.)),
                };
                if let Some(hit) = attempt(&pattern, Some(avg)) {
                    return Some((hit, vec![j, i]));
                }
            }
        }
        // Some data keeps the sign: "Skills have +# to Limit", "-# seconds to ...".
        let unsigned = |span: &std::ops::Range<usize>| {
            let signed = self.text[span.clone()].starts_with(['+', '-']);
            span.start + usize::from(signed)..span.end
        };
        for (at, (span, r)) in self.numbers.iter().enumerate().rev() {
            let digits = unsigned(span);
            if digits == *span {
                continue;
            }
            let roll = if r.value < 0. {
                Roll { value: -r.value, range: r.range.map(|(lo, hi)| (-hi, -lo)) }
            } else {
                *r
            };
            let mut pattern = self.text.clone();
            pattern.replace_range(digits, "#");
            if let Some(hit) = attempt(&pattern, Some(roll)) {
                return Some((hit, vec![at]));
            }
        }
        // With more numbers there is no single value to compare, but it can still be searched for.
        for keep_sign in [false, true] {
            let mut pattern = self.text.clone();
            for (span, _) in self.numbers.iter().rev() {
                pattern.replace_range(if keep_sign { unsigned(span) } else { span.clone() }, "#");
            }
            if self.numbers.len() > 1 && let Some(hit) = attempt(&pattern, None) {
                return Some((hit, vec![]));
            }
        }
        None
    }
}

fn kind(k: ModifierKind) -> (StatKind, &'static str) {
    match k {
        ModifierKind::Explicit => (StatKind::Explicit, "explicit"),
        ModifierKind::Implicit => (StatKind::Implicit, "implicit"),
        ModifierKind::Fractured => (StatKind::Fractured, "fractured"),
        ModifierKind::Enchant => (StatKind::Enchant, "enchant"),
        ModifierKind::Crafted => (StatKind::Crafted, "crafted"),
        ModifierKind::Desecrated => (StatKind::Desecrated, "desecrated"),
        ModifierKind::Rune => (StatKind::Rune, "rune"),
        ModifierKind::Skill => (StatKind::Skill, "skill"),
        ModifierKind::Veiled => (StatKind::Veiled, "veiled"),
        ModifierKind::Imbued => (StatKind::Imbued, "imbued"),
        ModifierKind::Pseudo => (StatKind::Pseudo, "pseudo"),
    }
}

fn tier(header: &str) -> Option<u32> {
    let (_, tail) = header.split_once("(Tier:").or_else(|| header.split_once("(등급:"))?;
    tail.split_once(')')?.0.trim().parse().ok()
}

pub fn match_stats(item: &ParsedItem, data: &StatData) -> Vec<StatLine> {
    let mut reader = data.text.open().ok();
    let mut result: Vec<StatLine> = Vec::new();
    let mut rolled: Vec<Vec<usize>> = Vec::new();
    for modifier in &item.modifiers {
        let (kind, key) = kind(modifier.kind);
        // The game shows the modifiers of relics like any others, the trade site lists them apart.
        let relic = key == "explicit" && category(item, "Sanctum Relic");
        let tier = modifier.header.as_deref().and_then(tier);
        let affix = modifier.affix();
        let mut lines = modifier.lines.as_slice();
        while !lines.is_empty() {
            for n in (1..=lines.len().min(data.max_lines)).rev() {
                let mut text = lines[..n].join("\n");
                // Broken markup in a translation of the game: "Block막아낼] 시".
                if item.game == Game::Poe2 && !text.contains('[') {
                    text = text.replace(']', "");
                }
                let parsed = tokenize(&text);
                let hit = parsed.find(|s, r| {
                    let reader = reader.as_mut()?;
                    let apart = if relic { data.lookup(reader, item, "sanctum", s, r) } else { None };
                    apart.or_else(|| data.lookup(reader, item, key, s, r))
                });
                if hit.is_none() && n > 1 {
                    continue;
                }
                if hit.is_none() && matches!(kind, StatKind::Imbued | StatKind::Pseudo) {
                    // Descriptions and labels, not modifiers.
                    lines = &lines[n..];
                    break;
                }
                let shown = parsed.text.replace("(...)", "").replace("()", "");
                let (hit, numbers) = hit.unwrap_or_else(|| (Matched {
                    ids: Vec::new(),
                    roll: match parsed.numbers.as_slice() {
                        [(_, r)] => Some(*r),
                        _ => None,
                    },
                    better: Better::Neither,
                    inverted: false,
                    negated: false,
                }, vec![]));
                if !hit.ids.is_empty()
                    && let Some(at) = result.iter().position(|l| l.kind == kind && l.trade_ids == hit.ids)
                {
                    let prev = &mut result[at];
                    add_up(prev, &mut rolled[at], &hit, shown, numbers);
                    if prev.tier != tier {
                        prev.tier = None;
                    }
                    if prev.affix != affix {
                        prev.affix = prev.affix.and(affix).map(|_| Affix::Both);
                    }
                } else {
                    rolled.push(numbers);
                    result.push(StatLine {
                        text: shown,
                        kind, affix, tier, trade_ids: hit.ids, roll: hit.roll,
                        better: hit.better, inverted: hit.inverted, negated: hit.negated,
                    });
                }
                lines = &lines[n..];
                break;
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GameData, parse};

    #[test]
    fn rejects_unrelated_row_at_matching_hash() {
        let dir = Path::new("../../data/poe1/en");
        let data = GameData::load(dir).unwrap();
        let p = parse("Item Class: Rings\nRarity: Rare\nTest\nGold Ring", Game::Poe1, &data).unwrap();
        let row = serde_json::json!({
            "matchers": [{"string": "# to maximum Life"}],
            "trade": {"ids": {"explicit": ["explicit.stat_3299347043"]}}
        });
        assert!(resolve(&row, &p, "explicit", "# to maximum Mana", None).is_none());
    }
}
