//! Prices from other sites: the poe.ninja price list of a PoE1 league and the estimate of
//! poeprices.info. Neither counts against the trade site's limit.

use std::time::Duration;

use serde::Deserialize;

use crate::client::{Error, encode};

/// poe.ninja's kind of item, the page of it, and our namespace.
const KINDS: [(&str, &str, &str); 37] = [
    ("Currency", "currency", "ITEM"),
    ("Fragment", "fragments", "ITEM"),
    ("DeliriumOrb", "delirium-orbs", "ITEM"),
    ("Scarab", "scarabs", "ITEM"),
    ("Artifact", "artifacts", "ITEM"),
    ("BaseType", "base-types", "ITEM"),
    ("Fossil", "fossils", "ITEM"),
    ("Resonator", "resonators", "ITEM"),
    ("Incubator", "incubators", "ITEM"),
    ("Oil", "oils", "ITEM"),
    ("Vial", "vials", "ITEM"),
    ("Invitation", "invitations", "ITEM"),
    ("BlightedMap", "blighted-maps", "ITEM"),
    ("BlightRavagedMap", "blight-ravaged-maps", "ITEM"),
    ("Essence", "essences", "ITEM"),
    ("Map", "maps", "ITEM"),
    ("Tattoo", "tattoos", "ITEM"),
    ("Omen", "omens", "ITEM"),
    ("AllflameEmber", "allflame-embers", "ITEM"),
    ("DjinnCoin", "djinn-coins", "ITEM"),
    ("Astrolabe", "astrolabes", "ITEM"),
    ("Runegraft", "runegrafts", "ITEM"),
    ("Ducat", "ducats", "ITEM"),
    ("EnshroudingCrystal", "enshrouding-crystals", "ITEM"),
    ("Corpse", "corpses", "ITEM"),
    ("Thread", "threads", "ITEM"),
    ("DivinationCard", "divination-cards", "DIVINATION_CARD"),
    ("Beast", "beasts", "CAPTURED_BEAST"),
    ("UniqueJewel", "unique-jewels", "UNIQUE"),
    ("UniqueFlask", "unique-flasks", "UNIQUE"),
    ("UniqueWeapon", "unique-weapons", "UNIQUE"),
    ("UniqueArmour", "unique-armours", "UNIQUE"),
    ("UniqueAccessory", "unique-accessories", "UNIQUE"),
    ("UniqueMap", "unique-maps", "UNIQUE"),
    ("UniqueRelic", "unique-relics", "UNIQUE"),
    ("UniqueTincture", "unique-tinctures", "UNIQUE"),
    ("SkillGem", "skill-gems", "GEM"),
];

/// How poe.ninja calls an item, always in English.
#[derive(Clone, Debug, PartialEq)]
pub struct PriceKey {
    pub namespace: String,
    pub name: String,
    pub variant: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Quote {
    pub chaos: f64,
    /// Change in percent on each of the last seven days, as far as it is known.
    pub graph: Vec<f64>,
    pub page: String,
}

/// The whole price list of a league. Kept as text, because only a few of the 20 000 lines are ever read.
pub struct Economy {
    league: String,
    /// Position in `KINDS` and the lines of that kind.
    lists: Vec<(usize, Box<str>)>,
}

#[derive(Deserialize)]
struct Line {
    name: String,
    variant: Option<String>,
    chaos: Option<f64>,
    #[serde(default)]
    graph: Vec<Option<f64>>,
}

pub(crate) fn get(url: &str, timeout: u64) -> Result<Vec<u8>, Error> {
    let agent = crate::client::agent(Duration::from_secs(timeout));
    let mut response = agent.get(url).call().map_err(|error| Error::Network(error.to_string()))?;
    if !response.status().is_success() {
        let status = response.status();
        return Err(Error::Http { status: status.as_u16(), message: status.to_string() });
    }
    response.body_mut().read_to_vec().map_err(|error| Error::Network(error.to_string()))
}

impl Economy {
    pub fn fetch(league: &str) -> Result<Self, Error> {
        let league_code = encode(league);
        let url = format!("https://poe.ninja/poe1/api/economy/current/dense/overviews?league={league_code}&language=en");
        let text = String::from_utf8(get(&url, 30)?).map_err(|error| Error::Parse(error.to_string()))?;
        Ok(Self::read(league, &text))
    }

    fn read(league: &str, text: &str) -> Self {
        const START: &str = "{\"type\":\"";
        let lists = text
            .split(START)
            .skip(1)
            .filter_map(|part| {
                let (kind, lines) = part.split_once('"')?;
                Some((KINDS.iter().position(|(known, ..)| *known == kind)?, lines.into()))
            })
            .collect();
        Self { league: league.into(), lists }
    }

    /// Every line that starts with this text, with the position of its kind.
    fn lines<'a>(&'a self, namespace: &'a str, start: &'a str) -> impl Iterator<Item = (usize, Line)> + 'a {
        self.lists.iter().filter(move |(kind, _)| KINDS[*kind].2 == namespace).flat_map(move |(kind, text)| {
            text.match_indices(start).filter_map(move |(at, _)| {
                let end = at + text[at..].find('}')? + 1;
                Some((*kind, serde_json::from_str(&text[at..end]).ok()?))
            })
        })
    }

    pub fn find(&self, key: &PriceKey) -> Option<Quote> {
        let name = serde_json::to_string(&key.name).ok()?;
        let variant = key.variant.as_ref().and_then(|variant| serde_json::to_string(variant).ok());
        let start = match variant {
            Some(variant) => format!("{{\"name\":{name},\"variant\":{variant},\"chaos\":"),
            None => format!("{{\"name\":{name},\"chaos\":"),
        };
        let (kind, line) = self.lines(&key.namespace, &start).next()?;
        self.quote(kind, line)
    }

    /// Maps are listed once for every league that changed them. The newest counts.
    pub fn find_map(&self, name: &str) -> Option<Quote> {
        let start = format!("{{\"name\":{},\"variant\":\"T0, Gen-", serde_json::to_string(name).ok()?);
        let generation = |line: &Line| line.variant.as_ref()?.rsplit('-').next()?.parse::<u32>().ok();
        let (kind, line) = self.lines("ITEM", &start).max_by_key(|(_, line)| generation(line))?;
        self.quote(kind, line)
    }

    fn quote(&self, kind: usize, line: Line) -> Option<Quote> {
        let league = match self.league.strip_prefix("Hardcore ") {
            Some(rest) => format!("{}hc", rest.to_lowercase()),
            None => self.league.to_lowercase(),
        };
        let full = line.variant.map_or(line.name.clone(), |variant| format!("{}, {variant}", line.name));
        // Accents become plain letters on the site; dropping them only loses the direct link.
        let id: String = full
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | ' '))
            .map(|c| if c == ' ' { '-' } else { c.to_ascii_lowercase() })
            .collect();
        Some(Quote {
            chaos: line.chaos?,
            graph: line.graph.into_iter().flatten().collect(),
            page: format!("https://poe.ninja/poe1/economy/{}/{}/{id}", encode(&league), KINDS[kind].1),
        })
    }

    /// Chaos orbs for one divine orb.
    pub fn divine(&self) -> Option<f64> {
        let key = PriceKey { namespace: "ITEM".into(), name: "Divine Orb".into(), variant: None };
        self.find(&key).map(|quote| quote.chaos).filter(|chaos| *chaos >= 1.0)
    }
}

/// What poeprices.info thinks a rare item is worth.
#[derive(Clone, Debug, PartialEq)]
pub struct Estimate {
    pub min: f64,
    pub max: f64,
    pub currency: String,
    /// In percent.
    pub confidence: f64,
    /// Modifier and its share in the price, from -1 to 1.
    pub reasons: Vec<(String, f64)>,
    pub page: String,
}

fn base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in data.chunks(3) {
        let bits = chunk.iter().enumerate().fold(0u32, |bits, (i, byte)| bits | u32::from(*byte) << (16 - 8 * i));
        for i in 0..4 {
            text.push(if i <= chunk.len() { LETTERS[(bits >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    text
}

/// The site does not read the detailed text, so this leaves the roll ranges and headers out.
fn plain_text(item: &str) -> String {
    let mut text = String::new();
    for line in item.lines().filter(|line| !(line.starts_with('{') && line.ends_with('}'))) {
        let mut rest = line;
        while let Some(at) = rest.find('(') {
            let (before, after) = rest.split_at(at);
            text.push_str(before);
            let end = after.find(')').map(|end| end + 1).filter(|_| before.ends_with(|c: char| c.is_ascii_digit()));
            let end = end.unwrap_or_else(|| {
                text.push('(');
                1
            });
            rest = &after[end..];
        }
        text.push_str(rest);
        text.push('\n');
    }
    text
}

fn read_estimate(data: &[u8], page: String) -> Result<Estimate, Error> {
    #[derive(Deserialize)]
    struct Answer {
        #[serde(default)]
        error: i64,
        #[serde(default)]
        error_msg: String,
        min: Option<f64>,
        max: Option<f64>,
        currency: Option<String>,
        pred_confidence_score: Option<f64>,
        #[serde(default)]
        pred_explanation: Vec<(String, f64)>,
    }
    let answer: Answer = serde_json::from_slice(data).map_err(|error| Error::Parse(error.to_string()))?;
    let (Some(min), Some(max), Some(currency), 0) = (answer.min, answer.max, answer.currency, answer.error) else {
        return Err(Error::Parse(answer.error_msg));
    };
    Ok(Estimate {
        min,
        max,
        currency: if currency == "exalt" { "exalted".into() } else { currency },
        confidence: answer.pred_confidence_score.unwrap_or_default().round(),
        reasons: answer.pred_explanation,
        page,
    })
}

/// Sends the text of the item to poeprices.info. Only when the user turned it on.
pub fn estimate(item: &str, league: &str) -> Result<Estimate, Error> {
    let url = format!(
        "https://www.poeprices.info/api?i={}&l={}&s=awakened-poe-trade",
        encode(&base64(plain_text(item).as_bytes())),
        encode(league)
    );
    read_estimate(&get(&url, 15)?, format!("{url}&w=1"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_prices_in_the_list() {
        let text = r#"{"currencyOverviews":[{"type":"Currency","lines":[{"name":"Divine Orb","chaos":782.5,"graph":[null,1.5,-2]}]}],
            "itemOverviews":[{"type":"Unknown","lines":[{"name":"X","chaos":1,"graph":[]}]},
            {"type":"UniqueArmour","lines":[{"name":"Atziri's Foible","variant":"Paua, 6L","chaos":9,"graph":[]},{"name":"Atziri's Foible","variant":"Paua","chaos":2,"graph":[]}]},
            {"type":"Map","lines":[{"name":"Map (Tier 16)","variant":"T0, Gen-9","chaos":90,"graph":[]},{"name":"Map (Tier 16)","variant":"T0, Gen-24","chaos":3,"graph":[]}]}]}"#;
        let list = Economy::read("Hardcore Covens", text);
        assert_eq!((list.divine(), list.lists.len()), (Some(782.5), 3));
        let key = |name: &str, variant: Option<&str>| PriceKey {
            namespace: "UNIQUE".into(),
            name: name.into(),
            variant: variant.map(String::from),
        };
        let found = list.find(&key("Atziri's Foible", Some("Paua"))).unwrap();
        assert_eq!(found.chaos, 2.0);
        assert_eq!(found.page, "https://poe.ninja/poe1/economy/covenshc/unique-armours/atziris-foible-paua");
        assert_eq!(list.find(&key("Atziri's Foible", None)), None);
        assert_eq!(list.find_map("Map (Tier 16)").unwrap().chaos, 3.0);
        let orb = PriceKey { namespace: "ITEM".into(), name: "Divine Orb".into(), variant: None };
        assert_eq!(list.find(&orb).unwrap().graph, [1.5, -2.0]);
    }

    #[test]
    fn asks_for_an_estimate() {
        assert_eq!((base64(b"Man"), base64(b"Ma"), base64(b"M")), ("TWFu".into(), "TWE=".into(), "TQ==".into()));
        let text = "Rarity: Rare\n{ Prefix Modifier \"Hale\" (Tier: 1) }\n+75(70-79) to maximum Life (crafted)\n";
        assert_eq!(plain_text(text), "Rarity: Rare\n+75 to maximum Life (crafted)\n");
        let answer = br#"{"min":1.5,"max":2,"currency":"exalt","error":0,"error_msg":"","pred_confidence_score":81.4,"pred_explanation":[["life",0.4]]}"#;
        let estimate = read_estimate(answer, String::new()).unwrap();
        assert_eq!((estimate.currency.as_str(), estimate.confidence, estimate.reasons.len()), ("exalted", 81.0, 1));
        assert!(read_estimate(br#"{"error":1,"error_msg":"bad"}"#, String::new()).is_err());
    }

    #[test]
    #[ignore = "one live request to poe.ninja"]
    fn live() {
        let list = Economy::fetch("Standard").unwrap();
        println!("{:?} {:?}", list.divine(), list.find_map("Map (Tier 16)"));
        assert!(list.divine().is_some_and(|chaos| chaos > 1.0));
    }
}
