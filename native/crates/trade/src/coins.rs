//! What PoE2 currency costs on the exchange inside the game, from poe.ninja. The trade site has only
//! the offers that players write down themselves, and most of those are far off.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::client::{Error, encode};
use crate::economy::get;

/// poe.ninja's lists and their pages. The ones that are asked for most often come first.
const KINDS: [(&str, &str); 13] = [
    ("Currency", "currency"),
    ("Ritual", "omens"),
    ("Runes", "runes"),
    ("Essences", "essences"),
    ("SoulCores", "soul-cores"),
    ("Delirium", "liquid-emotions"),
    ("Breach", "breach-catalyst"),
    ("Fragments", "fragments"),
    ("Abyss", "abyssal-bones"),
    ("Expedition", "expedition"),
    ("UncutGems", "uncut-gems"),
    ("Idols", "idols"),
    ("Verisium", "verisium"),
];

/// The prices of a league that are known so far. Small enough to keep on the disk.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Coins {
    league: String,
    lists: BTreeMap<String, List>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct List {
    /// When it was fetched, in seconds since 1970.
    time: u64,
    /// How many buy one divine orb.
    exalted: f64,
    chaos: f64,
    /// By English name.
    coins: BTreeMap<String, Coin>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Coin {
    tag: String,
    /// The name of its page.
    page: String,
    divine: f64,
    graph: Vec<f64>,
    /// Unknown in lists that were kept by 2026.12.12.
    #[serde(default)]
    traded: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CoinPrice {
    /// What the trade site calls it.
    pub tag: String,
    /// What one costs in each of the three.
    pub divine: f64,
    pub exalted: f64,
    pub chaos: f64,
    /// Change in percent on each of the last seven days, as far as it is known.
    pub graph: Vec<f64>,
    /// In seconds since 1970.
    pub time: u64,
    pub page: String,
    /// How many changed hands lately.
    pub traded: Option<f64>,
}

/// A price from fewer pieces than this says little: a single trade moves it.
const FEW: f64 = 30.0;

impl CoinPrice {
    pub fn doubtful(&self) -> bool {
        self.traded.is_some_and(|traded| traded < FEW)
    }

    pub fn within(&self, currency: &str) -> Option<f64> {
        match currency {
            "divine" => Some(self.divine),
            "exalted" => Some(self.exalted),
            "chaos" => Some(self.chaos),
            _ => None,
        }
    }
}

impl Coins {
    pub fn new(league: &str) -> Self {
        Self { league: league.into(), lists: BTreeMap::new() }
    }

    pub fn league(&self) -> &str {
        &self.league
    }

    fn list_of(&self, name: &str) -> Option<(&String, &List)> {
        self.lists.iter().find(|(_, list)| list.coins.contains_key(name))
    }

    pub fn price(&self, name: &str) -> Option<CoinPrice> {
        let (kind, list) = self.list_of(name)?;
        let coin = &list.coins[name];
        Some(CoinPrice {
            tag: coin.tag.clone(),
            divine: coin.divine,
            exalted: coin.divine * list.exalted,
            chaos: coin.divine * list.chaos,
            graph: coin.graph.clone(),
            time: list.time,
            page: page(&self.league, kind, &coin.page),
            traded: coin.traded,
        })
    }

    /// How many divine orbs one of this currency is worth, by the name that the trade site gives it.
    pub fn worth(&self, tag: &str) -> Option<f64> {
        let rates = self.lists.values().filter(|list| list.exalted > 0.0 && list.chaos > 0.0).max_by_key(|list| list.time)?;
        match tag {
            "divine" => Some(1.0),
            "exalted" => Some(1.0 / rates.exalted),
            "chaos" => Some(1.0 / rates.chaos),
            _ => self.lists.values().flat_map(|list| list.coins.values()).find(|coin| coin.tag == tag).map(|coin| coin.divine),
        }
    }

    /// How many divine orbs one of each currency is worth, by the name that the trade site gives it. Leaves out
    /// what is older than `age` seconds, and what hardly anybody trades.
    pub fn values(&self, now: u64, age: u64) -> HashMap<String, f64> {
        let fresh = |list: &&List| now.saturating_sub(list.time) < age && list.exalted > 0.0 && list.chaos > 0.0;
        let mut values = HashMap::new();
        for list in self.lists.values().filter(fresh) {
            let sure = list.coins.values().filter(|coin| coin.traded.is_none_or(|traded| traded >= FEW) && coin.divine > 0.0);
            values.extend(sure.map(|coin| (coin.tag.clone(), coin.divine)));
        }
        if let Some(list) = self.lists.values().filter(fresh).max_by_key(|list| list.time) {
            values.extend([("divine", 1.0), ("exalted", 1.0 / list.exalted), ("chaos", 1.0 / list.chaos)].map(|(tag, worth)| (tag.into(), worth)));
        }
        values
    }

    /// The lists to fetch for this item: its own if that is older than `age` seconds. An unknown item
    /// can be in any of them.
    pub fn outdated(&self, name: &str, now: u64, age: u64) -> Vec<&'static str> {
        let own = self.list_of(name).map(|(kind, _)| kind);
        let old = |kind: &str| self.lists.get(kind).is_none_or(|list| now.saturating_sub(list.time) >= age);
        KINDS.into_iter().map(|(kind, _)| kind).filter(|kind| own.is_none_or(|own| own == kind) && old(kind)).collect()
    }

    /// Which of these lists are missing or older than `age` seconds.
    pub fn older(&self, kinds: &[&'static str], now: u64, age: u64) -> Vec<&'static str> {
        let old = |kind: &&str| self.lists.get(*kind).is_none_or(|list| now.saturating_sub(list.time) >= age);
        kinds.iter().copied().filter(old).collect()
    }

    pub fn put(&mut self, kind: &str, list: List) {
        self.lists.insert(kind.into(), list);
    }
}

impl List {
    pub fn fetch(league: &str, kind: &str, now: u64) -> Result<Self, Error> {
        let url = format!("https://poe.ninja/poe2/api/economy/exchange/current/overview?league={}&type={kind}", encode(league));
        Self::read(&get(&url, 10)?, now)
    }

    fn read(data: &[u8], now: u64) -> Result<Self, Error> {
        #[derive(Deserialize)]
        struct Overview {
            core: Core,
            #[serde(default)]
            lines: Vec<Line>,
            #[serde(default)]
            items: Vec<Item>,
        }
        #[derive(Deserialize)]
        struct Core {
            #[serde(default)]
            primary: String,
            #[serde(default)]
            rates: HashMap<String, f64>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Line {
            id: String,
            primary_value: Option<f64>,
            volume_primary_value: Option<f64>,
            #[serde(default)]
            sparkline: Sparkline,
        }
        #[derive(Default, Deserialize)]
        struct Sparkline {
            #[serde(default)]
            data: Vec<Option<f64>>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Item {
            id: String,
            name: String,
            #[serde(default)]
            details_id: String,
        }
        let overview: Overview = serde_json::from_slice(data).map_err(|error| Error::Parse(error.to_string()))?;
        // The site counts in one of them and says how many of the others that is.
        let rate = |tag: &str| match &overview.core {
            core if core.primary == tag => Some(1.0),
            core => core.rates.get(tag).copied().filter(|rate| *rate > 0.0),
        };
        let (Some(divine), Some(exalted), Some(chaos)) = (rate("divine"), rate("exalted"), rate("chaos")) else {
            // A league that nobody has traded in yet has neither rates nor lines.
            return match overview.lines.is_empty() {
                true => Ok(Self { time: now, exalted: 0.0, chaos: 0.0, coins: BTreeMap::new() }),
                false => Err(Error::Parse("no rates".into())),
            };
        };
        let mut names: HashMap<_, _> = overview.items.into_iter().map(|item| (item.id, (item.name, item.details_id))).collect();
        let coins = overview
            .lines
            .into_iter()
            .filter_map(|line| {
                let value = line.primary_value.filter(|value| *value > 0.0)?;
                let graph = line.sparkline.data.into_iter().flatten().collect();
                let (name, page) = names.remove(&line.id)?;
                Some((name, Coin { tag: line.id, page, divine: value * divine, graph, traded: line.volume_primary_value.map(|volume| volume / value) }))
            })
            .collect();
        Ok(Self { time: now, exalted: exalted / divine, chaos: chaos / divine, coins })
    }
}

/// HC leagues are written the other way round there.
fn page(league: &str, kind: &str, id: &str) -> String {
    let (name, end) = league.strip_prefix("HC ").map_or((league, ""), |name| (name, "hc"));
    let name: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
    let kind = KINDS.iter().find(|(known, _)| *known == kind).map_or("currency", |(_, page)| page);
    format!("https://poe.ninja/poe2/economy/{}{end}/{kind}/{}", name.to_lowercase(), encode(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = r#"{"core":{"primary":"divine","rates":{"exalted":368.0,"chaos":16.0}},
        "items":[{"id":"omen-of-bartering","name":"Omen of Bartering","detailsId":"omen-of-bartering"},{"id":"x","name":"X"}],
        "lines":[{"id":"omen-of-bartering","primaryValue":0.025,"volumePrimaryValue":0.5,"sparkline":{"totalChange":-7,"data":[null,2.5,-7]}},{"id":"x","primaryValue":null}]}"#;

    #[test]
    fn prices_in_every_currency() {
        let mut coins = Coins::new("Test");
        coins.put("Ritual", List::read(LIST.as_bytes(), 1000).unwrap());
        let price = coins.price("Omen of Bartering").unwrap();
        assert_eq!((price.tag.as_str(), price.divine, price.time), ("omen-of-bartering", 0.025, 1000));
        assert!((price.exalted - 9.2).abs() < 1e-9 && (price.chaos - 0.4).abs() < 1e-9);
        assert_eq!(price.graph, [2.5, -7.0]);
        assert!(price.doubtful() && price.traded.is_some_and(|traded| (traded - 20.0).abs() < 1e-9));
        assert!(!CoinPrice { traded: Some(400.0), ..price.clone() }.doubtful() && !CoinPrice { traded: None, ..price }.doubtful());
        assert_eq!(coins.price("X"), None);
        assert_eq!([coins.worth("divine"), coins.worth("omen-of-bartering"), coins.worth("x")], [Some(1.0), Some(0.025), None]);
        assert!((coins.worth("exalted").unwrap() - 1.0 / 368.0).abs() < 1e-9 && (coins.worth("chaos").unwrap() - 0.0625).abs() < 1e-9);
        assert_eq!(Coins::new("Test").worth("divine"), None);
        // The same prices when the site counts in exalted orbs.
        let other = LIST.replace(r#""divine","rates":{"exalted":368.0,"chaos":16.0}"#, r#""exalted","rates":{"divine":0.0027173913,"chaos":0.0434782609}"#);
        let other = other.replace("0.025", "9.2");
        coins.put("Ritual", List::read(other.as_bytes(), 1000).unwrap());
        let price = coins.price("Omen of Bartering").unwrap();
        assert!((price.exalted - 9.2).abs() < 1e-3 && (price.divine - 0.025).abs() < 1e-6 && (price.chaos - 0.4).abs() < 1e-6);
        let again: Coins = serde_json::from_str(&serde_json::to_string(&coins).unwrap()).unwrap();
        let again = again.price("Omen of Bartering").unwrap();
        // Reading may round the last digit.
        assert!((again.exalted - price.exalted).abs() < 1e-9 && (again.tag, again.time) == (price.tag, price.time));
    }

    #[test]
    fn values_what_is_fresh_and_traded() {
        let mut coins = Coins::new("Test");
        assert!(coins.values(1000, 60).is_empty());
        coins.put("Ritual", List::read(LIST.replace("0.5", "500").as_bytes(), 1000).unwrap());
        let values = coins.values(1059, 60);
        assert_eq!((values.len(), values["divine"], values["chaos"], values["omen-of-bartering"]), (4, 1.0, 0.0625, 0.025));
        assert!(coins.values(1060, 60).is_empty());
        // Hardly anybody trades this one.
        coins.put("Ritual", List::read(LIST.as_bytes(), 1000).unwrap());
        assert!(!coins.values(1059, 60).contains_key("omen-of-bartering"));
    }

    #[test]
    fn asks_only_for_what_is_missing_or_old() {
        let mut coins = Coins::new("Test");
        assert_eq!(coins.outdated("Omen of Bartering", 1000, 60).len(), KINDS.len());
        coins.put("Ritual", List::read(LIST.as_bytes(), 1000).unwrap());
        assert!(coins.outdated("Omen of Bartering", 1059, 60).is_empty());
        assert_eq!(coins.outdated("Omen of Bartering", 1060, 60), ["Ritual"]);
        assert_eq!(coins.outdated("X", 1059, 60).len(), KINDS.len() - 1);
        assert_eq!(coins.older(&["Runes", "Ritual"], 1059, 60), ["Runes"]);
        assert_eq!(coins.older(&["Runes", "Ritual"], 1060, 60), ["Runes", "Ritual"]);
        assert!(List::read(br#"{"core":{"rates":{}},"lines":[]}"#, 0).unwrap().coins.is_empty());
    }

    #[test]
    fn pages() {
        let omen = |league| page(league, "Ritual", "omen-of-bartering");
        assert_eq!(omen("Conquerors of Wraeclast"), "https://poe.ninja/poe2/economy/conquerorsofwraeclast/omens/omen-of-bartering");
        assert_eq!(omen("HC Early Access"), "https://poe.ninja/poe2/economy/earlyaccesshc/omens/omen-of-bartering");
    }

    #[test]
    #[ignore = "live requests to poe.ninja"]
    fn live() {
        let mut coins = Coins::new("Conquerors of Wraeclast");
        for (kind, _) in KINDS {
            let list = List::fetch(coins.league(), kind, 1).unwrap();
            println!("{kind} {}", list.coins.len());
            assert!(!list.coins.is_empty());
            coins.put(kind, list);
        }
        println!("{:?} {} bytes", coins.price("Omen of Bartering"), serde_json::to_string(&coins).unwrap().len());
    }
}
