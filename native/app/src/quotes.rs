//! Which poe.ninja price belongs to an item, and which other items are worth showing with it.

use std::collections::HashMap;

use core_types::StatLine;
use item::{GameData, ParsedItem, Rarity};
use trade::{CoinPrice, Coins, Economy, Estimate, Offer, Price, PriceKey, Quote};

use crate::poe1::has;

/// What to look up once the price list is there.
#[derive(Clone, Default)]
pub struct Wanted {
    own: Option<PriceKey>,
    /// Name in the user's language, and the item itself.
    related: Vec<(String, PriceKey)>,
    /// Prices of bases that hardly anybody sells are far off.
    base: bool,
}

pub struct Related {
    pub name: String,
    pub chaos: Option<f64>,
    /// The checked item itself.
    pub own: bool,
}

#[derive(Default)]
pub struct Prices {
    pub quote: Option<Quote>,
    pub related: Vec<Related>,
    /// Chaos orbs for one divine orb.
    pub divine: Option<f64>,
    /// What PoE2 currency costs.
    pub coin: Option<CoinPrice>,
}

/// What poeprices.info said, or why it did not.
pub type Prediction = Result<Estimate, String>;

/// Uniques that come in kinds with very different prices: name, modifier, and the kind it shows.
const KINDS: [(&str, &str, &str); 21] = [
    ("Volkuur's Guidance", "1662717006", "Cold"),
    ("Volkuur's Guidance", "3964634628", "Fire"),
    ("Volkuur's Guidance", "2885144362", "Lightning"),
    ("Yriel's Fostering", "1753916791", "Maim"),
    ("Yriel's Fostering", "1114411822", "Poison"),
    ("Yriel's Fostering", "4058504226", "Bleeding"),
    ("Doryani's Invitation", "1310194496", "Physical"),
    ("Doryani's Invitation", "3962278098", "Fire"),
    ("Doryani's Invitation", "3291658075", "Cold"),
    ("Doryani's Invitation", "2231156303", "Lightning"),
    ("Impresence", "2387423236", "Cold"),
    ("Impresence", "3531280422", "Chaos"),
    ("Impresence", "321077055", "Fire"),
    ("Impresence", "1334060246", "Lightning"),
    ("Impresence", "960081730", "Physical"),
    ("Bubonic Trail", "3527617737", "Jewels"),
    ("Lightpoacher", "3527617737", "Jewels"),
    ("Shroud of the Lightless", "3527617737", "Jewels"),
    ("Tombfist", "3527617737", "Jewels"),
    ("Voices", "1085446536", "passives"),
    // Its kinds need several modifiers at once, so it has no price here.
    ("Atziri's Splendour", "", ""),
];

fn unique_kind(item: &ParsedItem, lines: &[StatLine]) -> Option<String> {
    let mut kinds = KINDS.iter().filter(|(name, ..)| *name == item.ref_name);
    let (_, hash, kind) = kinds.find(|(_, hash, _)| has(lines, &[hash]))?;
    let count = lines.iter().find(|line| has(std::slice::from_ref(line), &[hash])).and_then(|line| line.roll);
    Some(match (*kind, count.map(|roll| roll.value)) {
        ("Jewels", Some(1.0)) => "1 Jewel".into(),
        ("Jewels" | "passives", Some(count)) => format!("{count} {kind}"),
        _ => (*kind).into(),
    })
}

fn gem_variant(item: &ParsedItem) -> String {
    let level = item.gem_level.unwrap_or(1);
    let special = item.details.max_gem_level.is_some_and(|max| max < 20);
    let odd = ["Portal", "Brand Recall", "Blood and Sand"].contains(&item.ref_name.as_str());
    let mut variant = if special || odd || level >= 20 { level } else { 1 }.to_string();
    if let Some(quality) = item.quality
        && !(special && !item.ref_name.starts_with("Awakened "))
        && !(item.ref_name == "Brand Recall" && item.corrupted)
    {
        // A few orbs away from 20 is as good as 20.
        variant += &format!("/{}", if (16..=20).contains(&quality) { 20 } else { quality });
    }
    if item.corrupted && item.ref_name != "Portal" {
        variant.push('c');
    }
    variant
}

fn is_base(item: &ParsedItem) -> bool {
    matches!(item.rarity, Some(Rarity::Normal | Rarity::Magic | Rarity::Rare))
        && item.trade_category().is_some_and(|category| {
            ["accessory.", "armour.", "weapon."].iter().any(|group| category.starts_with(group))
        })
}

fn own_key(item: &ParsedItem, lines: &[StatLine]) -> Option<PriceKey> {
    let details = &item.details;
    let key = |namespace: &str, name: &str, variant: Option<String>| PriceKey {
        namespace: namespace.into(),
        name: name.into(),
        variant,
    };
    let influence = |name: &str| name[..1].to_uppercase() + &name[1..];
    match item.rarity {
        // A gem with a built-in support has its own, very different price.
        Some(Rarity::Gem) if lines.is_empty() => {
            let name = details.vaal.as_ref().map_or(&item.ref_name, |gem| &gem.ref_name);
            Some(key("GEM", name, Some(gem_variant(item))))
        }
        Some(Rarity::Gem) => None,
        Some(Rarity::DivinationCard) => Some(key("DIVINATION_CARD", &item.ref_name, None)),
        Some(Rarity::Unique) => {
            let base = item.unique_base.clone()?;
            let kind = unique_kind(item, lines);
            if details.foulborn || kind.is_none() && KINDS.iter().any(|(name, ..)| *name == item.ref_name) {
                return None;
            }
            if item.category == Some("Map") {
                return Some(key("UNIQUE", &item.ref_name, Some("T0".into())));
            }
            let base = match item.category {
                // Only this one comes on two bases.
                Some("Flask") => Some(base).filter(|_| item.ref_name == "Stormblood"),
                Some("Sanctum Relic") => Some("Relic".into()),
                _ => Some(base),
            };
            let parts: Vec<_> = [kind, base, details.links.map(|links| format!("{links}L"))].into_iter().flatten().collect();
            Some(key("UNIQUE", &item.ref_name, (!parts.is_empty()).then(|| parts.join(", "))))
        }
        _ if is_base(item) => {
            let level = item.item_level?;
            let level = if level >= 86 { "86+".into() } else { level.to_string() };
            let variant = match details.influences[..] {
                [] => level,
                [one] => format!("{level}, {}", influence(one)),
                _ => return None,
            };
            Some(key("ITEM", &item.ref_name, Some(variant)))
        }
        // The name with its tier marks a map, see `prices`.
        _ if item.category == Some("Map") => {
            Some(key("ITEM", &format!("{} (Tier {})", item.ref_name, item.map_tier?), Some("Map".into())))
        }
        _ => Some(key("ITEM", &item.ref_name, None)),
    }
}

/// "UNIQUE::Doryani's Catalyst // Vaal Sceptre"
fn read_key(text: &str) -> Option<PriceKey> {
    let (namespace, rest) = text.split_once("::")?;
    let (name, variant) = rest.split_once(" // ").map_or((rest, None), |(name, variant)| (name, Some(variant)));
    Some(PriceKey { namespace: namespace.into(), name: name.into(), variant: variant.map(String::from) })
}

/// Items that drop from the same place or come out of this one.
fn related(own: &PriceKey, data: &GameData) -> Vec<(String, PriceKey)> {
    #[derive(serde::Deserialize)]
    struct Entry {
        query: Vec<String>,
        items: Vec<String>,
    }
    let entries: Vec<Entry> =
        serde_json::from_str(include_str!("../../data/poe1/item-drop.json")).unwrap_or_default();
    let is_own = |text: &String| read_key(text).as_ref() == Some(own);
    let Some(entry) = entries.into_iter().find(|entry| entry.query.iter().any(is_own)) else { return Vec::new() };
    entry
        .query
        .iter()
        .chain(&entry.items)
        .filter_map(|text| {
            let key = read_key(text)?;
            let name = data.by_ref(&key.namespace, &key.name).map_or(key.name.clone(), |record| record.name.to_string());
            Some((name, key))
        })
        .collect()
}

pub fn wanted(item: &ParsedItem, lines: &[StatLine], data: &GameData) -> Wanted {
    let own = own_key(item, lines);
    let related = own.as_ref().map(|own| related(own, data)).unwrap_or_default();
    Wanted { own, related, base: is_base(item) }
}

impl Wanted {
    pub fn is_empty(&self) -> bool {
        self.own.is_none()
    }

    pub fn prices(&self, economy: &Economy) -> Prices {
        let find = |key: &PriceKey| match key.variant.as_deref() {
            Some("Map") => economy.find_map(&key.name),
            _ => economy.find(key),
        };
        let quote = self.own.as_ref().and_then(find).filter(|quote| !self.base || !quote.graph.is_empty());
        let related = self
            .related
            .iter()
            .map(|(name, key)| Related {
                name: name.clone(),
                chaos: find(key).map(|quote| quote.chaos),
                own: Some(key) == self.own.as_ref(),
            })
            .collect();
        Prices { quote, related, divine: economy.divine(), coin: None }
    }
}

/// Whether the last week went up (1), down (-1) or neither, and by how much in percent.
pub fn trend(graph: &[f64]) -> Option<(i8, f64)> {
    if graph.len() < 2 {
        return None;
    }
    let mostly = |good: fn(&f64) -> bool| {
        graph.len() == 7 && (graph.iter().filter(|day| good(day)).count() >= 4 || graph[4..].iter().all(good))
    };
    let direction = i8::from(mostly(|day| *day > 0.0));
    let direction = if direction == 0 { -i8::from(mostly(|day| *day < 0.0)) } else { direction };
    let mean = graph.iter().sum::<f64>() / graph.len() as f64;
    let spread = graph.iter().map(|day| (day - mean).powi(2)).sum::<f64>() / (graph.len() - 1) as f64;
    Some((direction, (spread.sqrt() * 2.0).round()))
}

/// Divine orbs once it is about as much as one, chaos orbs below.
pub fn in_best_currency(chaos: f64, divine: Option<f64>) -> (f64, &'static str) {
    match divine {
        Some(divine) if chaos > divine * 0.94 => (chaos / divine, "divine"),
        _ => (chaos, "chaos"),
    }
}

/// What prices in other currencies come to, so that they can be compared.
#[derive(Clone, Debug, Default)]
pub struct Values {
    /// In divine orbs, by the name that the trade site uses.
    divine: HashMap<String, f64>,
    poe2: bool,
}

/// What a seller can ask for on the PoE1 trade site, and its English name.
const PAID_IN: [(&str, &str); 15] = [
    ("mirror", "Mirror of Kalandra"),
    ("exalted", "Exalted Orb"),
    ("annul", "Orb of Annulment"),
    ("vaal", "Vaal Orb"),
    ("regal", "Regal Orb"),
    ("gcp", "Gemcutter's Prism"),
    ("regret", "Orb of Regret"),
    ("blessed", "Blessed Orb"),
    ("scour", "Orb of Scouring"),
    ("alch", "Orb of Alchemy"),
    ("chance", "Orb of Chance"),
    ("fusing", "Orb of Fusing"),
    ("alt", "Orb of Alteration"),
    ("chrome", "Chromatic Orb"),
    ("jewellers", "Jeweller's Orb"),
];

impl Values {
    pub fn poe1(economy: &Economy) -> Self {
        let Some(divine) = economy.divine() else { return Self::default() };
        let chaos = |name: &str| economy.find(&PriceKey { namespace: "ITEM".into(), name: name.into(), variant: None }).map(|quote| quote.chaos);
        let others = PAID_IN.into_iter().filter_map(|(tag, name)| Some((tag.into(), chaos(name)? / divine)));
        Self { divine: others.chain([("divine".into(), 1.0), ("chaos".into(), 1.0 / divine)]).collect(), poe2: false }
    }

    pub fn poe2(coins: &Coins, now: u64) -> Self {
        Self { divine: coins.values(now, 24 * 60 * 60), poe2: true }
    }

    #[cfg(test)]
    pub fn of(poe2: bool, divine: &[(&str, f64)]) -> Self {
        Self { divine: divine.iter().map(|(tag, worth)| (tag.to_string(), *worth)).collect(), poe2 }
    }

    /// The window always shows what these cost.
    pub fn common(currency: &str, poe2: bool) -> bool {
        matches!(currency, "divine" | "chaos") || poe2 && currency == "exalted"
    }

    pub fn in_divine(&self, price: &Price) -> Option<f64> {
        Some(self.divine.get(&price.currency)? * price.amount)
    }

    /// The same price in a common currency. None if it is in one already, or nobody knows.
    pub fn common_price(&self, price: &Price) -> Option<(f64, &'static str)> {
        if Self::common(&price.currency, self.poe2) {
            return None;
        }
        let divine = self.in_divine(price)?;
        let small = if self.poe2 { "exalted" } else { "chaos" };
        Some(if divine > 0.94 { (divine, "divine") } else { (divine / self.divine.get(small)?, small) })
    }
}

/// What this currency is paid with, in the order shown.
pub fn paid_in(coin: &CoinPrice) -> Vec<&'static str> {
    // It is not paid with itself.
    ["divine", "exalted", "chaos"].into_iter().filter(|currency| *currency != coin.tag).collect()
}

/// The same, but the one that real offers are most likely in comes first.
pub fn likely_paid_in(coin: &CoinPrice) -> Vec<&'static str> {
    let mut all = paid_in(coin);
    if coin.divine <= 0.94 {
        all.sort_by_key(|currency| *currency != "exalted");
    }
    all
}

/// The offers that are left out, because they are far off the price.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LeftOut {
    pub count: usize,
    /// How many times the price the nearest one asks for.
    pub nearest: Option<f64>,
}

/// How many times more or less than the price an offer may ask for. Many players just write down
/// "1 divine" for something that costs a thousandth of that. A doubtful price is no strict judge.
pub fn tolerance(coin: &CoinPrice) -> f64 {
    if coin.doubtful() { 5.0 } else { 2.0 }
}

/// Leaves out the offers that have nothing to do with the price.
pub fn honest(offers: Vec<Offer>, coin: Option<&CoinPrice>) -> (Vec<Offer>, LeftOut) {
    let Some(coin) = coin else { return (offers, LeftOut::default()) };
    let limit = tolerance(coin);
    let mut left_out = LeftOut::default();
    let kept = offers
        .into_iter()
        .filter(|offer| {
            let Some(fair) = coin.within(&offer.have_currency).filter(|fair| *fair > 0.0) else { return true };
            let times = offer.have_amount / offer.want_amount / fair;
            if (1.0 / limit..=limit).contains(&times) {
                return true;
            }
            left_out.count += 1;
            if left_out.nearest.is_none_or(|nearest| times.ln().abs() < nearest.ln().abs()) {
                left_out.nearest = Some(times);
            }
            false
        })
        .collect();
    (kept, left_out)
}

/// How far the price has moved in the last week, in percent.
pub fn moved(graph: &[f64]) -> Option<f64> {
    graph.last().copied().filter(|_| graph.len() > 1)
}

/// Rare gear is what poeprices.info can judge. It reads English only.
pub fn can_estimate(item: &ParsedItem) -> bool {
    item.game == core_types::Game::Poe1
        && item.rarity == Some(Rarity::Rare)
        && !item.unidentified
        && item.trade_category().is_some_and(|category| {
            ["accessory.", "armour.", "weapon.", "jewel"].iter().any(|group| category.starts_with(group))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_types::Game;

    #[test]
    fn names_items_like_the_price_site() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let folder = root.join("data/poe1/ko");
        let data = GameData::load(&folder).unwrap();
        let stats = item::StatData::load(&folder).unwrap();
        let wanted = |text: &str| {
            let item = item::parse(text, Game::Poe1, &data).unwrap();
            wanted(&item, &item::match_stats(&item, &stats), &data)
        };
        let named = |text: &str| wanted(text).own.map(|key| (key.name, key.variant.unwrap_or_default()));
        let is = |name: &str, variant: &str| Some((name.to_string(), variant.to_string()));
        let sample = |file: &str| std::fs::read_to_string(root.join("samples/ko").join(file)).unwrap();

        assert_eq!(named(&sample("3.30-unique-axe-jack.txt")), is("Jack, the Axe", "Vaal Hatchet"));
        assert_eq!(named(&sample("3.30-thread-expedition.txt")), is("Expedition Thread", ""));
        assert_eq!(named(&sample("3.30-rare-map-atlas-drops.txt")), is("Map (Tier 16)", "Map"));
        assert_eq!(named("아이템 희귀도: 젬\n은총\n--------\n레벨: 20 (최대)\n퀄리티: +19%\n--------\n타락"), is("Grace", "20/20c"));
        let base = "아이템 종류: 갑옷\n아이템 희귀도: 일반\n바알 예복\n--------\n아이템 레벨: 87\n--------\n쉐이퍼 아이템";
        assert_eq!(named(base), is("Vaal Regalia", "86+, Shaper"));

        let fragment = "아이템 종류: 지도 조각\n아이템 희귀도: 일반\n여명의 희생\n--------\n지도 장치에서 사용";
        let fragment = data.by_ref("ITEM", "Sacrifice at Dawn").map(|record| fragment.replace("여명의 희생", &record.name));
        let found = wanted(&fragment.unwrap());
        assert!(found.related.len() > 8 && found.related.iter().any(|(name, _)| name == "앗지리의 약속"), "{:?}", found.related);
        assert!(!found.is_empty());
    }

    #[test]
    fn rare_currencies_get_a_common_price() {
        let price = |amount, currency: &str| Price { amount, currency: currency.into() };
        let text = r#"{"league":"Test","lists":{"Currency":{"time":1000,"exalted":333.7,"chaos":18.66,"coins":{
            "Orb of Chance":{"tag":"chance","page":"","divine":0.086,"graph":[],"traded":41976.0},
            "Mirror of Kalandra":{"tag":"mirror","page":"","divine":2000.0,"graph":[],"traded":3.0}}}}}"#;
        let coins: Coins = serde_json::from_str(text).unwrap();
        let poe2 = Values::poe2(&coins, 1000);
        let (amount, currency) = poe2.common_price(&price(3.0, "chance")).unwrap();
        assert!((amount - 86.1).abs() < 0.1 && currency == "exalted", "{amount} {currency}");
        let (amount, currency) = poe2.common_price(&price(20.0, "chance")).unwrap();
        assert!((amount - 1.72).abs() < 0.01 && currency == "divine");
        // Common ones say enough, and nobody knows the others.
        for (amount, currency) in [(3.0, "divine"), (70.0, "exalted"), (4.0, "chaos"), (1.0, "mirror"), (1.0, "unknown")] {
            assert_eq!(poe2.common_price(&price(amount, currency)), None, "{currency}");
        }
        assert!(poe2.in_divine(&price(70.0, "exalted")).unwrap() < poe2.in_divine(&price(3.0, "chance")).unwrap());
        // A day later it says nothing any more.
        assert_eq!(Values::poe2(&coins, 1000 + 24 * 60 * 60).common_price(&price(3.0, "chance")), None);
        let poe1 = Values::of(false, &[("divine", 1.0), ("chaos", 0.005), ("exalted", 0.1)]);
        let (amount, currency) = poe1.common_price(&price(2.0, "exalted")).unwrap();
        assert!((amount - 40.0).abs() < 1e-6 && currency == "chaos");
        assert_eq!(Values::default().common_price(&price(3.0, "chance")), None);
    }

    #[test]
    #[ignore = "one live request to poe.ninja"]
    fn live_poe1_currencies() {
        let values = Values::poe1(&Economy::fetch("Standard").unwrap());
        for (tag, name) in PAID_IN {
            println!("{name}: {:?}", values.common_price(&Price { amount: 1.0, currency: tag.into() }));
        }
        // The site leaves out some that are worth next to nothing.
        let missing: Vec<_> = PAID_IN.iter().filter(|(tag, _)| !values.divine.contains_key(*tag)).collect();
        assert!(missing.len() < 4, "{missing:?}");
    }

    #[test]
    fn currency_has_a_fair_price() {
        let coin = |tag: &str, divine: f64| CoinPrice {
            tag: tag.into(),
            divine,
            exalted: divine * 368.0,
            chaos: divine * 16.0,
            graph: vec![],
            time: 0,
            page: String::new(),
            traded: Some(1000.0),
        };
        let omen = coin("omen-of-bartering", 0.025);
        assert_eq!(paid_in(&omen), ["divine", "exalted", "chaos"]);
        assert_eq!(likely_paid_in(&omen), ["exalted", "divine", "chaos"]);
        assert_eq!(likely_paid_in(&coin("mirror", 900.0)), ["divine", "exalted", "chaos"]);
        assert_eq!(likely_paid_in(&coin("divine", 1.0)), ["exalted", "chaos"]);
        assert_eq!(likely_paid_in(&coin("exalted", 1.0 / 368.0)), ["divine", "chaos"]);
        assert_eq!(likely_paid_in(&coin("chaos", 1.0 / 16.0)), ["exalted", "divine"]);
        let offer = |have: &str, have_amount, want_amount| Offer {
            have_currency: have.into(),
            have_amount,
            want_amount,
            stock: 1,
            account: String::new(),
        };
        let offers = || vec![offer("exalted", 1.0, 1.0), offer("exalted", 45.0, 5.0), offer("exalted", 10.0, 1.0), offer("divine", 1.0, 1.0)];
        let (kept, hidden) = honest(offers(), Some(&omen));
        // Bait at a ninth of the price, and one divine orb for what costs a fortieth of it.
        assert_eq!((kept.len(), kept[0].have_amount, hidden.count), (2, 45.0, 2));
        assert!(hidden.nearest.is_some_and(|times| (times - 1.0 / 9.2).abs() < 1e-9));
        let (kept, hidden) = honest(offers(), None);
        assert_eq!((kept.len(), hidden), (4, LeftOut::default()));
        // With few trades the price itself may be wrong.
        let rune = CoinPrice { traded: Some(15.0), ..coin("ancient-rune-of-prowess", 0.00085) };
        let (kept, hidden) = honest(vec![offer("exalted", 1.0, 1.0), offer("divine", 1.0, 1.0)], Some(&rune));
        assert_eq!((kept.len(), hidden.count), (1, 1));
        assert_eq!((moved(&[1.0, -7.0]), moved(&[1.0])), (Some(-7.0), None));
    }

    #[test]
    fn reads_the_last_week() {
        assert_eq!(trend(&[1.0]), None);
        assert_eq!(trend(&[-1.0, 1.0, 2.0, 3.0, 4.0, -5.0, 6.0]).unwrap().0, 1);
        assert_eq!(trend(&[1.0, 1.0, 1.0, 0.0, -4.0, -5.0, -6.0]).unwrap().0, -1);
        assert_eq!(trend(&[0.0; 7]), Some((0, 0.0)));
        assert_eq!(in_best_currency(400.0, Some(200.0)), (2.0, "divine"));
        assert_eq!(in_best_currency(100.0, Some(200.0)), (100.0, "chaos"));
    }
}
