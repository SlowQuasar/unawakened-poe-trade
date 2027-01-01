use crate::rate_limit::{Endpoint, Limits, Real};
use core_types::{Game, Lang};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{Condvar, LazyLock, Mutex},
    time::{Duration, Instant},
};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

pub const KAKAO: &str = "poe.kakaogames.com";
pub const GLOBAL: &str = "www.pathofexile.com";
#[derive(Debug)]
pub enum Error {
    RateLimited { wait: Duration },
    Http { status: u16, message: String },
    Network(String),
    Parse(String),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}
#[derive(Default, Debug)]
pub struct Query {
    pub name: Option<String>,
    pub base_type: Option<String>,
    pub discriminator: Option<String>,
    pub status: Status,
    pub stats: Vec<core_types::StatFilter>,
    /// Trade ids of stats a listing must not have.
    pub excluded: Vec<String>,
    pub filters: ItemFilters,
}
/// Item conditions other than stats. `None` leaves a condition out.
#[derive(Default, Debug, Clone, PartialEq)]
pub struct ItemFilters {
    pub item_level: (Option<u32>, Option<u32>),
    pub quality: (Option<u32>, Option<u32>),
    pub gem_level: (Option<u32>, Option<u32>),
    pub map_tier: (Option<u32>, Option<u32>),
    pub corrupted: Option<bool>,
    pub mirrored: Option<bool>,
    pub identified: Option<bool>,
    /// The trade site's category id, such as "accessory.belt".
    pub category: Option<String>,
    /// The trade site's option, such as "nonunique" for pricing a magic or rare item.
    pub rarity: Option<&'static str>,
    /// Weapon and defence totals.
    pub equipment: Vec<EquipmentFilter>,
    /// Everything that only a few items have.
    pub more: Vec<MoreFilter>,
}

/// A condition by the trade site's own names: its group, its key and the value.
#[derive(Clone, Debug, PartialEq)]
pub struct MoreFilter {
    pub group: &'static str,
    pub key: &'static str,
    pub value: FilterValue,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FilterValue {
    Option(String),
    /// Whole numbers: the site refuses 6.0 links.
    Range(Option<f64>, Option<f64>),
    Raw(Value),
}

#[derive(Clone, Debug, PartialEq)]
pub struct EquipmentFilter {
    /// The trade site's name: dps, pdps, edps, aps, crit, ar, ev, es, ward or block.
    pub key: &'static str,
    pub min: Option<f64>,
    pub max: Option<f64>,
}
/// Which sellers count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// Offline sellers too.
    #[default]
    Any,
    /// Online, or selling through a merchant's tab.
    Available,
    /// Can be bought at once from a merchant's tab.
    Merchant,
}

impl Query {
    fn body(&self, game: Game) -> String {
        let mut body = json!({"query":{"status":{"option":match self.status {
            Status::Any => "any",
            Status::Available => "available",
            Status::Merchant => "securable",
        }}},"sort":{"price":"asc"}});
        for (key, value) in [("name", &self.name), ("type", &self.base_type)] {
            if let Some(value) = value {
                body["query"][key] = match &self.discriminator {
                    Some(d) => json!({"option":value,"discriminator":d}),
                    None => json!(value),
                };
            }
        }
        let mut single = Vec::new();
        let mut groups = Vec::new();
        for stat in &self.stats {
            let (min, max) = if stat.inverted {
                (stat.max.map(|x| -x), stat.min.map(|x| -x))
            } else {
                (stat.min, stat.max)
            };
            let mut value = json!({});
            for (key, bound) in [("min", min), ("max", max)] {
                if let Some(n) = bound {
                    value[key] = if n == 0.0 { json!(0) } else { json!(n) };
                }
            }
            let filter = |id: &String| match id.starts_with("pseudo.pseudo_temple_") {
                // 1 is an open room, 2 an obstructed one.
                true => json!({"id":id,"value":{"option":1}}),
                false => json!({"id":id,"value":value}),
            };
            match stat.trade_ids.as_slice() {
                [] => continue,
                [id] => single.push(filter(id)),
                ids => groups.push(json!({
                    "type":"count", "value":{"min":1},
                    "filters":ids.iter().map(filter).collect::<Vec<_>>()
                })),
            }
        }
        if !single.is_empty() {
            groups.insert(0, json!({"type":"and","filters":single}));
        }
        if !self.excluded.is_empty() {
            let filters: Vec<_> = self.excluded.iter().map(|id| json!({"id":id})).collect();
            groups.push(json!({"type":"not","filters":filters}));
        }
        if !groups.is_empty() {
            body["query"]["stats"] = Value::Array(groups);
        }
        self.filters.apply(game, &mut body["query"]);
        body.to_string()
    }
}
impl ItemFilters {
    fn apply(&self, game: Game, query: &mut Value) {
        let base = match game {
            Game::Poe1 => "misc_filters",
            Game::Poe2 => "type_filters",
        };
        for (group, key, (min, max)) in [
            (base, "ilvl", self.item_level),
            (base, "quality", self.quality),
            ("misc_filters", "gem_level", self.gem_level),
            ("map_filters", "map_tier", self.map_tier),
        ] {
            for (bound, n) in [("min", min), ("max", max)] {
                if let Some(n) = n {
                    query["filters"][group]["filters"][key][bound] = json!(n);
                }
            }
        }
        for EquipmentFilter { key, min, max } in &self.equipment {
            let group = match (game, *key) {
                (Game::Poe2, _) => "equipment_filters",
                (Game::Poe1, "ar" | "ev" | "es" | "ward" | "block") => "armour_filters",
                (Game::Poe1, _) => "weapon_filters",
            };
            for (bound, n) in [("min", min), ("max", max)] {
                if let Some(n) = n {
                    query["filters"][group]["filters"][*key][bound] = json!(n);
                }
            }
        }
        for MoreFilter { group, key, value } in &self.more {
            let filter = &mut query["filters"][*group]["filters"][*key];
            match value {
                FilterValue::Raw(value) => *filter = value.clone(),
                FilterValue::Option(option) => *filter = json!({"option":option}),
                FilterValue::Range(min, max) => {
                    for (bound, n) in [("min", min), ("max", max)] {
                        if let Some(n) = n {
                            filter[bound] = json!(n.round() as i64);
                        }
                    }
                }
            }
        }
        for (key, option) in [("category", self.category.as_deref()), ("rarity", self.rarity)] {
            if let Some(option) = option {
                query["filters"]["type_filters"]["filters"][key] = json!({"option":option});
            }
        }
        for (key, flag) in [
            ("corrupted", self.corrupted),
            ("mirrored", self.mirrored),
            ("identified", self.identified),
        ] {
            if let Some(flag) = flag {
                query["filters"]["misc_filters"]["filters"][key] = json!({"option":flag.to_string()});
            }
        }
    }
}
#[derive(Debug, Deserialize)]
pub struct SearchResult {
    pub id: String,
    pub total: u64,
    #[serde(rename = "result")]
    pub ids: Vec<String>,
}
#[derive(Debug, Deserialize)]
pub struct League {
    pub id: String,
    pub text: String,
    pub realm: Option<String>,
}
#[derive(Debug, Deserialize)]
pub struct Price {
    pub amount: f64,
    pub currency: String,
}
#[derive(Debug, Deserialize)]
#[serde(from = "Row")]
pub struct Listing {
    pub price: Option<Price>,
    pub account: String,
    pub indexed: String,
    pub item_level: Option<u32>,
    pub stack: u32,
    pub name: Option<String>,
    pub type_line: Option<String>,
    pub mods: Vec<String>,
    pub online: Option<bool>,
    pub instant_buyout: bool,
}
#[derive(Deserialize)]
struct Row {
    #[serde(default)]
    id: String,
    listing: Info,
    item: Item,
}
#[derive(Deserialize)]
struct Info {
    account: Account,
    fee: Option<f64>,
    indexed: String,
    price: Option<Price>,
}
#[derive(Deserialize)]
struct Account {
    online: Option<Value>,
    name: String,
}
#[derive(Deserialize)]
struct Item {
    name: Option<String>,
    #[serde(rename = "typeLine")]
    type_line: Option<String>,
    #[serde(flatten)]
    fields: serde_json::Map<String, Value>,
    ilvl: Option<u32>,
    #[serde(rename = "stackSize")]
    stack: Option<u32>,
}
impl From<Row> for Listing {
    fn from(row: Row) -> Self {
        let mut mods = Vec::new();
        for key in [
            "enchantMods", "runeMods", "implicitMods", "fracturedMods", "explicitMods",
            "craftedMods", "desecratedMods", "mutatedMods", "pseudoMods", "veiledMods",
            "scourgeMods", "crucibleMods", "utilityMods",
        ] {
            if let Some(Value::Array(lines)) = row.item.fields.get(key) {
                mods.extend(lines.iter().filter_map(|line| {
                    line.as_str().or_else(|| line["description"].as_str()).map(String::from)
                }));
            }
        }
        Self {
            name: row.item.name,
            type_line: row.item.type_line,
            mods,
            instant_buyout: row.listing.fee.is_some(),
            online: row.listing.account.online.map(|v| v.as_bool().unwrap_or(true)),
            price: row.listing.price,
            account: row.listing.account.name,
            indexed: row.listing.indexed,
            item_level: row.item.ilvl,
            stack: row.item.stack.unwrap_or(1),
        }
    }
}
#[derive(Deserialize)]
struct Results<T> {
    result: Vec<T>,
}
pub fn encode(s: &str) -> String {
    use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
    const SET: percent_encoding::AsciiSet = NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~');
    utf8_percent_encode(s, &SET).to_string()
}
fn parse<T: DeserializeOwned>(data: &[u8]) -> Result<T, Error> {
    serde_json::from_slice(data).map_err(|e| Error::Parse(e.to_string()))
}
struct Entry {
    url: String,
    body: Option<String>,
    time: Instant,
    data: Vec<u8>,
}
#[derive(Debug, Deserialize)]
pub struct StaticItem {
    pub id: String,
    pub text: String,
    pub image: Option<String>,
}

#[derive(Debug)]
pub struct Offer {
    pub have_currency: String,
    pub have_amount: f64,
    pub want_amount: f64,
    pub stock: u64,
    pub account: String,
}

#[derive(Deserialize)]
struct ExchangeRow {
    listing: ExchangeListing,
}
#[derive(Deserialize)]
struct ExchangeListing {
    account: Account,
    offers: Vec<Pair>,
}
#[derive(Deserialize)]
struct Pair {
    exchange: Price,
    item: Stock,
}
#[derive(Deserialize)]
struct Stock {
    amount: f64,
    stock: u64,
}

pub struct Client {
    host: &'static str,
    lang: Lang,
    agent: ureq::Agent,
    limits: &'static Limits,
    cache: Mutex<VecDeque<Entry>>,
    asking: Asking,
    session: Mutex<Option<String>>,
}

type Key = (String, Option<String>);

/// The requests that are on their way, by address and body.
#[derive(Default)]
struct Asking(Mutex<Vec<Key>>, Condvar);

impl Asking {
    /// Waits while the same request is on its way, because its answer will be in the cache.
    fn enter(&self, key: Key) -> Asked<'_> {
        let mut all = self.1.wait_while(self.0.lock().unwrap(), |all| all.contains(&key)).unwrap();
        all.push(key.clone());
        Asked(self, key)
    }
}

struct Asked<'a>(&'a Asking, Key);

impl Drop for Asked<'_> {
    fn drop(&mut self) {
        self.0.0.lock().unwrap().retain(|key| *key != self.1);
        self.0.1.notify_all();
    }
}

/// The cookie that carries the session of the trade site.
pub const SESSION: &str = "POESESSID";

/// The name of the account that is logged in with this session, if there is one.
pub fn account(host: &str, session: &str) -> Result<Option<String>, Error> {
    let url = format!("https://{host}/api/profile");
    let response = agent(Duration::from_secs(15)).get(&url).header("Cookie", format!("{SESSION}={session}")).call();
    let mut response = response.map_err(|error| Error::Network(error.to_string()))?;
    let status = response.status();
    if status.as_u16() == 401 {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(Error::Http { status: status.as_u16(), message: status.to_string() });
    }
    let profile: Value = response.body_mut().read_json().map_err(|error| Error::Parse(error.to_string()))?;
    Ok(Some(profile["name"].as_str().unwrap_or_default().to_owned()))
}

/// Gets a file from another site, following its redirects. Never over plain HTTP.
pub fn download(url: &str, limit: u64) -> Result<Vec<u8>, Error> {
    let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(300)))
        .timeout_connect(Some(Duration::from_secs(15)))
        .http_status_as_error(false)
        .https_only(true)
        .max_redirects(5)
        .user_agent("unawakened-poe-trade")
        .tls_config(tls)
        .build()
        .into();
    let mut response = agent.get(url).call().map_err(|error| Error::Network(error.to_string()))?;
    if !response.status().is_success() {
        let status = response.status();
        return Err(Error::Http { status: status.as_u16(), message: status.to_string() });
    }
    response.body_mut().with_config().limit(limit).read_to_vec().map_err(|error| Error::Network(error.to_string()))
}

pub(crate) fn agent(timeout: Duration) -> ureq::Agent {
    let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .max_redirects(0)
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/131.0.0.0 Safari/537.36")
        .tls_config(tls)
        .build()
        .into()
}

impl Client {
    pub fn new(host: &str, lang: Lang) -> Result<Self, Error> {
        static KO: LazyLock<Limits> = LazyLock::new(Limits::default);
        static EN: LazyLock<Limits> = LazyLock::new(Limits::default);
        let (host, limits) = match host {
            KAKAO => (KAKAO, &*KO),
            GLOBAL => (GLOBAL, &*EN),
            _ => return Err(Error::Parse("unsupported trade host".into())),
        };
        let agent = agent(Duration::from_secs(15));
        Ok(Self {
            host,
            lang,
            agent,
            limits,
            cache: Mutex::default(),
            asking: Asking::default(),
            session: Mutex::default(),
        })
    }
    /// Who the next requests come from. Without a session they are those of a visitor.
    pub fn set_session(&self, session: Option<String>) {
        *self.session.lock().unwrap() = session;
    }
    pub fn leagues(&self, game: Game) -> Result<Vec<League>, Error> {
        let mut data: Results<League> =
            self.request(game, Endpoint::Leagues, "data/leagues", None)?;
        if game == Game::Poe1 {
            data.result.retain(|l| l.realm.as_deref() == Some("pc"))
        }
        Ok(data.result)
    }
    pub fn static_items(&self, game: Game) -> Result<Vec<StaticItem>, Error> {
        #[derive(Deserialize)]
        struct Group {
            entries: Vec<StaticItem>,
        }
        let data: Results<Group> = self.request(game, Endpoint::Leagues, "data/static", None)?;
        Ok(data.result.into_iter().flat_map(|g| g.entries).collect())
    }

    pub fn exchange(
        &self,
        game: Game,
        league: &str,
        want_tag: &str,
        have: &[&str],
    ) -> Result<Vec<Offer>, Error> {
        #[derive(Deserialize)]
        struct Exchange {
            result: Rows,
        }
        /// The server writes "no offers" as an empty list instead of an empty object.
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Rows {
            Some(std::collections::BTreeMap<String, ExchangeRow>),
            None([(); 0]),
        }
        let realm = if game == Game::Poe2 { "poe2/" } else { "" };
        let body = json!({
            "engine":"new",
            "query":{"status":{"option":"online"},"have":have,"want":[want_tag]},
            "sort":{"have":"asc"}
        });
        let data: Exchange = self.request(
            game,
            Endpoint::Exchange,
            &format!("exchange/{realm}{}", encode(league)),
            Some(body.to_string()),
        )?;
        let mut offers = Vec::new();
        let rows = match data.result {
            Rows::Some(rows) => rows,
            Rows::None([]) => return Ok(offers),
        };
        for row in rows.into_values() {
            let [pair] = row.listing.offers.as_slice() else { continue };
            if have.contains(&pair.exchange.currency.as_str()) {
                offers.push(Offer {
                    have_currency: pair.exchange.currency.clone(),
                    have_amount: pair.exchange.amount,
                    want_amount: pair.item.amount,
                    stock: pair.item.stock,
                    account: row.listing.account.name,
                });
            }
        }
        let rank = |o: &Offer| have.iter().position(|&tag| tag == o.have_currency);
        offers.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| {
            (a.have_amount / a.want_amount).total_cmp(&(b.have_amount / b.want_amount))
        }));
        Ok(offers)
    }

    /// The bulk exchange in a browser, where the user may be logged in.
    pub fn exchange_page(&self, game: Game, league: &str, want_tag: &str, have: &[&str]) -> String {
        let site = match game {
            Game::Poe1 => "trade/exchange",
            Game::Poe2 => "trade2/exchange/poe2",
        };
        let query = json!({"exchange":{"status":{"option":"online"},"have":have,"want":[want_tag]}});
        format!("https://{}/{site}/{}?q={}", self.host, encode(league), encode(&query.to_string()))
    }

    /// The page that shows a search in a browser. It carries the whole search, because the site only
    /// remembers the ids of searches that were made by somebody who is logged in.
    pub fn search_page(&self, game: Game, league: &str, query: &Query) -> String {
        let site = match game {
            Game::Poe1 => "trade/search",
            Game::Poe2 => "trade2/search/poe2",
        };
        format!("https://{}/{site}/{}?q={}", self.host, encode(league), encode(&query.body(game)))
    }

    /// Whether a search that the user did not start may go now, without using up what the user needs.
    /// `looking`: the user sees that it is missing.
    pub fn has_room(&self, looking: bool) -> bool {
        self.limits.has_room(&Real, looking)
    }

    pub fn search(&self, game: Game, league: &str, query: &Query) -> Result<SearchResult, Error> {
        let realm = if game == Game::Poe2 { "poe2/" } else { "" };
        self.request(
            game,
            Endpoint::Search,
            &format!("search/{realm}{}", encode(league)),
            Some(query.body(game)),
        )
    }
    pub fn fetch(
        &self,
        game: Game,
        search_id: &str,
        ids: &[String],
    ) -> Result<Vec<Listing>, Error> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        if ids.len() > 10 {
            return Err(Error::Parse("fetch accepts at most ten ids".into()));
        }
        let encoded = ids
            .iter()
            .map(|id| encode(id))
            .collect::<Vec<_>>()
            .join(",");
        let data: Results<Option<Row>> = self.request(
            game,
            Endpoint::Fetch,
            &format!("fetch/{encoded}?query={}", encode(search_id)),
            None,
        )?;
        let mut rows: Vec<_> = data.result.into_iter().flatten().collect();
        rows.sort_by_key(|row| ids.iter().position(|id| id == &row.id).unwrap_or(ids.len()));
        Ok(rows.into_iter().map(Listing::from).collect())
    }
    fn request<T: DeserializeOwned>(
        &self,
        game: Game,
        endpoint: Endpoint,
        path: &str,
        body: Option<String>,
    ) -> Result<T, Error> {
        let api = match game {
            Game::Poe1 => "trade",
            Game::Poe2 => "trade2",
        };
        let url = format!("https://{}/api/{api}/{path}", self.host);
        // Somebody may have given up on it, and then asked again.
        let _asked = self.asking.enter((url.clone(), body.clone()));
        // Fetch URLs identify the league through the server's search id.
        if let Some(entry) =
            self.cache.lock().unwrap().iter().find(|e| {
                e.url == url && e.body == body && e.time.elapsed() < Duration::from_secs(300)
            })
        {
            return parse(&entry.data);
        }
        let lang = match self.lang {
            Lang::Ko => "ko-KR",
            Lang::En => "en-US",
        };
        // Redirects are not followed, so it goes to the trade site only.
        let cookie = self.session.lock().unwrap().as_ref().map(|session| format!("{SESSION}={session}"));
        self.limits.reserve(endpoint, &Real)?;
        let mut response = match &body {
            Some(data) => {
                let mut request = self
                    .agent
                    .post(&url)
                    .header("Accept-Language", lang)
                    .header("Content-Type", "application/json");
                if let Some(cookie) = &cookie {
                    request = request.header("Cookie", cookie);
                }
                request.send(data.as_str())
            }
            None => {
                let mut request = self.agent.get(&url).header("Accept-Language", lang);
                if let Some(cookie) = &cookie {
                    request = request.header("Cookie", cookie);
                }
                request.call()
            }
        }
        .map_err(|e| Error::Network(e.to_string()))?;
        let status = response.status().as_u16();
        let wait = self
            .limits
            .update(endpoint, status, response.headers(), &Real);
        if status == 429 {
            return Err(Error::RateLimited { wait });
        }
        if !response.status().is_success() {
            let message = response
                .body_mut()
                .read_json::<Value>()
                .ok()
                .and_then(|v| v["error"]["message"].as_str().map(String::from))
                .unwrap_or_else(|| response.status().to_string());
            return Err(Error::Http { status, message });
        }
        let data = response
            .body_mut()
            .read_to_vec()
            .map_err(|e| Error::Network(e.to_string()))?;
        let parsed = parse(&data)?;
        if path == "data/static" || (endpoint != Endpoint::Leagues && data.len() <= 1024 * 1024) {
            let mut cache = self.cache.lock().unwrap();
            if cache.len() == 64 {
                cache.pop_front();
            }
            cache.push_back(Entry {
                url,
                body,
                time: Instant::now(),
                data,
            });
        }
        Ok(parsed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_same_request_waits_for_the_first() {
        let asking = Asking::default();
        let key = |url: &str| (url.to_owned(), None);
        let first = asking.enter(key("a"));
        drop(asking.enter(key("b")));
        std::thread::scope(|scope| {
            let second = scope.spawn(|| drop(asking.enter(key("a"))));
            std::thread::sleep(Duration::from_millis(50));
            assert!(!second.is_finished());
            drop(first);
            second.join().unwrap();
        });
        assert!(asking.0.lock().unwrap().is_empty());
    }

    /// Asks the real trade sites, so only by hand.
    #[test]
    #[ignore]
    fn an_unknown_session_is_a_visitor() {
        for host in [KAKAO, GLOBAL] {
            println!("{host}: {:?}", account(host, &"0".repeat(32)));
            for session in [None, Some("0".repeat(32))] {
                let client = Client::new(host, Lang::En).unwrap();
                client.set_session(session);
                println!("  leagues: {:?}", client.leagues(Game::Poe2).map(|leagues| leagues.len()));
                std::thread::sleep(Duration::from_secs(6));
            }
        }
    }
    #[test]
    fn query() {
        assert_eq!(encode("A /+"), "A%20%2F%2B");
        let q = Query {
            base_type: Some("Map".into()),
            discriminator: Some("x".into()),
            status: Status::Available,
            ..Default::default()
        };
        assert_eq!(
            parse::<Value>(q.body(Game::Poe1).as_bytes()).unwrap(),
            json!({"query":{"status":{"option":"available"},"type":{"option":"Map","discriminator":"x"}},"sort":{"price":"asc"}})
        );
    }
    #[test]
    fn responses() {
        let s: SearchResult = parse(br#"{"id":"x","total":2,"result":["a"]}"#).unwrap();
        assert_eq!(s.ids, ["a"]);
        let rows:Results<Listing>=parse(br#"{"result":[{"listing":{"account":{"name":"sample"},"indexed":"today","price":{"amount":1.5,"currency":"chaos"}},"item":{"ilvl":84,"stackSize":4}},{"listing":{"account":{"name":"test"},"indexed":"today"},"item":{}}]}"#).unwrap();
        let r = &rows.result[0];
        assert_eq!(
            (r.stack, r.item_level, r.price.as_ref().unwrap().amount),
            (4, Some(84), 1.5)
        );
        assert_eq!(rows.result[1].stack, 1);
        assert!(rows.result[1].price.is_none());
    }
    #[test]
    fn host_scope() {
        let a = Client::new(KAKAO, Lang::Ko).unwrap();
        let b = Client::new(KAKAO, Lang::Ko).unwrap();
        assert!(std::ptr::eq(a.limits, b.limits));
        assert!(!std::ptr::eq(
            a.limits,
            Client::new(GLOBAL, Lang::En).unwrap().limits
        ));
    }
    #[test]
    #[ignore = "one live Kakao request per endpoint"]
    fn kakao_standard() -> Result<(), Error> {
        let c = Client::new(KAKAO, Lang::Ko)?;
        let game = Game::Poe2;
        let leagues = c.leagues(game)?;
        assert!(leagues.iter().any(|l| l.id == "Standard"));
        let s = c.search(
            game,
            "Standard",
            &Query {
                base_type: Some("사파이어 반지".into()),
                stats: vec![core_types::StatFilter {
                    trade_ids: vec!["explicit.stat_3299347043".into()],
                    min: Some(50.0),
                    max: None,
                    inverted: false,
                }],
                filters: ItemFilters {
                    category: Some("accessory.ring".into()),
                    rarity: Some("nonunique"),
                    ..Default::default()
                },
                status: Status::Available,
                ..Default::default()
            },
        )?;
        assert!(!s.ids.is_empty());
        assert!(
            !c.fetch(game, &s.id, &s.ids[..s.ids.len().min(10)])?
                .is_empty()
        );
        let league = &leagues[0].id;
        println!("{league}: {:?}", c.exchange(game, league, "divine", &["exalted"])?.first());
        Ok(())
    }
}

#[cfg(test)]
mod offline {
    use super::*;

    #[test]
    fn search_pages() {
        let c = Client::new(KAKAO, Lang::Ko).unwrap();
        let query = Query { base_type: Some("반지".into()), ..Default::default() };
        for (game, league, start) in [
            (Game::Poe1, "HC Test", "https://poe.kakaogames.com/trade/search/HC%20Test?q=%7B"),
            (Game::Poe2, "Test", "https://poe.kakaogames.com/trade2/search/poe2/Test?q=%7B"),
        ] {
            let page = c.search_page(game, league, &query);
            assert!(page.starts_with(start), "{page}");
            let sent = percent_encoding::percent_decode_str(page.split_once("?q=").unwrap().1).decode_utf8().unwrap();
            assert_eq!(sent, query.body(game));
        }
        let page = c.exchange_page(Game::Poe2, "HC Test", "divine", &["chaos"]);
        let (start, sent) = page.split_once("?q=").unwrap();
        assert_eq!(start, "https://poe.kakaogames.com/trade2/exchange/poe2/HC%20Test");
        let sent: Value = serde_json::from_slice(&percent_encoding::percent_decode_str(sent).collect::<Vec<u8>>()).unwrap();
        assert_eq!(sent, json!({"exchange":{"status":{"option":"online"},"have":["chaos"],"want":["divine"]}}));
    }

    #[test]
    fn games_share_search_capacity_but_not_cached_results() {
        let mut c = Client::new(GLOBAL, Lang::En).unwrap();
        c.limits = Box::leak(Box::default());
        let query = Query::default();
        c.cache.lock().unwrap().push_back(Entry {
            url: format!("https://{GLOBAL}/api/trade/search/Standard"),
            body: Some(query.body(Game::Poe1)),
            time: Instant::now(),
            data: br#"{"id":"cached","result":[],"total":0}"#.to_vec(),
        });
        c.limits.reserve(Endpoint::Search, &Real).unwrap();
        assert_eq!(
            c.search(Game::Poe1, "Standard", &query).unwrap().id,
            "cached"
        );
        for game in [Game::Poe1, Game::Poe2] {
            assert!(matches!(
                c.search(game, "Other", &query),
                Err(Error::RateLimited { .. })
            ));
        }
        assert!(matches!(
            c.search(Game::Poe2, "Standard", &query),
            Err(Error::RateLimited { .. })
        ));
    }

    fn cached(path: &str, body: Option<Value>, data: Value) -> Client {
        let mut c = Client::new(GLOBAL, Lang::En).unwrap();
        c.limits = Box::leak(Box::default());
        for endpoint in [Endpoint::Leagues, Endpoint::Exchange, Endpoint::Fetch] {
            c.limits.reserve(endpoint, &Real).unwrap();
        }
        c.cache.lock().unwrap().push_back(Entry {
            url: format!("https://{GLOBAL}/api/{path}"),
            body: body.map(|v| v.to_string()),
            time: Instant::now(),
            data: data.to_string().into_bytes(),
        });
        c
    }

    #[test]
    fn filters_by_game() {
        let q = Query {
            filters: ItemFilters {
                item_level: (Some(75), Some(85)),
                quality: (None, Some(20)),
                gem_level: (Some(3), None),
                map_tier: (Some(1), Some(1)),
                corrupted: Some(false),
                mirrored: Some(false),
                identified: Some(true),
                category: Some("accessory.belt".into()),
                rarity: Some("nonunique"),
                more: vec![
                    MoreFilter { group: "socket_filters", key: "links", value: FilterValue::Range(Some(6.0), None) },
                    MoreFilter { group: "trade_filters", key: "price", value: FilterValue::Option("divine".into()) },
                ],
                equipment: vec![
                    EquipmentFilter { key: "dps", min: Some(120.5), max: None },
                    EquipmentFilter { key: "ar", min: None, max: Some(300.0) },
                ],
            },
            ..Default::default()
        };
        for game in [Game::Poe1, Game::Poe2] {
            let mut expected = json!({
                "misc_filters":{"filters":{
                    "gem_level":{"min":3}, "corrupted":{"option":"false"},
                    "mirrored":{"option":"false"}, "identified":{"option":"true"}
                }},
                "map_filters":{"filters":{"map_tier":{"min":1,"max":1}}},
                "socket_filters":{"filters":{"links":{"min":6}}},
                "trade_filters":{"filters":{"price":{"option":"divine"}}}
            });
            let group = if game == Game::Poe1 { "misc_filters" } else { "type_filters" };
            expected[group]["filters"]["ilvl"] = json!({"min":75,"max":85});
            expected[group]["filters"]["quality"] = json!({"max":20});
            let body: Value = parse(q.body(game).as_bytes()).unwrap();
            expected["type_filters"]["filters"]["category"] = json!({"option":"accessory.belt"});
            expected["type_filters"]["filters"]["rarity"] = json!({"option":"nonunique"});
            let [weapon, armour] = match game {
                Game::Poe1 => ["weapon_filters", "armour_filters"],
                Game::Poe2 => ["equipment_filters"; 2],
            };
            expected[weapon]["filters"]["dps"] = json!({"min":120.5});
            expected[armour]["filters"]["ar"] = json!({"max":300.0});
            assert_eq!(body["query"]["filters"], expected);
        }
    }

    #[test]
    fn excluded_stats_and_temple_rooms() {
        let room = core_types::StatFilter {
            trade_ids: vec!["pseudo.pseudo_temple_apex".into()],
            min: None,
            max: None,
            inverted: false,
        };
        let q = Query { stats: vec![room], excluded: vec!["x".into()], ..Default::default() };
        let body: Value = parse(q.body(Game::Poe1).as_bytes()).unwrap();
        assert_eq!(
            body["query"]["stats"],
            json!([
                {"type":"and","filters":[{"id":"pseudo.pseudo_temple_apex","value":{"option":1}}]},
                {"type":"not","filters":[{"id":"x"}]}
            ])
        );
    }

    #[test]
    fn stat_groups() {
        use core_types::StatFilter;
        let q = Query {
            stats: vec![
                StatFilter {
                    trade_ids: vec!["a".into()],
                    min: Some(50.0), max: None, inverted: false,
                },
                StatFilter {
                    trade_ids: vec!["b".into(), "c".into()],
                    min: Some(0.0), max: Some(2.5), inverted: true,
                },
            ],
            ..Default::default()
        };
        let raw = q.body(Game::Poe2);
        assert!(!raw.contains("-0"));
        let body: Value = parse(raw.as_bytes()).unwrap();
        assert_eq!(body["query"]["stats"], json!([
            {"type":"and","filters":[{"id":"a","value":{"min":50.0}}]},
            {"type":"count","value":{"min":1},"filters":[
                {"id":"b","value":{"min":-2.5,"max":0}},
                {"id":"c","value":{"min":-2.5,"max":0}}
            ]}
        ]));
    }

    #[test]
    fn ordered_tooltips() {
        let c = cached("trade2/fetch/a,b,c?query=q", None, json!({"result":[
            {"id":"c","listing":{"indexed":"today","account":{"name":"C"}},"item":{}},
            null,
            {"id":"a","listing":{"indexed":"today","account":{"name":"A","online":{}},"fee":0},
             "item":{"name":"Test","typeLine":"Ring","implicitMods":["cold"],
                     "explicitMods":[{"description":"life"}],"craftedMods":["mana"]}}
        ]}));
        let rows = c.fetch(Game::Poe2, "q", &["a".into(),"b".into(),"c".into()]).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].account, "A");
        assert_eq!(rows[0].name.as_deref(), Some("Test"));
        assert_eq!(rows[0].type_line.as_deref(), Some("Ring"));
        assert_eq!(rows[0].mods, ["cold","life","mana"]);
        assert_eq!(rows[0].online, Some(true));
        assert!(rows[0].instant_buyout);
        assert_eq!(rows[1].online, None);
        assert!(!rows[1].instant_buyout);
        assert!(rows[1].mods.is_empty());
    }

    #[test]
    fn static_groups() {
        let c = cached("trade/data/static", None, json!({"result":[
            {"entries":[{"id":"a","text":"A","image":"img"}]},
            {"entries":[{"id":"b","text":"B"}]}
        ]}));
        let items = c.static_items(Game::Poe1).unwrap();
        assert_eq!(items[0].image.as_deref(), Some("img"));
        assert_eq!(items[1].id, "b");
        assert_eq!(items[1].text, "B");
        assert_eq!(items[1].image, None);
        assert!(matches!(c.static_items(Game::Poe2), Err(Error::RateLimited { .. })));
    }

    #[test]
    fn no_bulk_offers_is_not_an_error() {
        let body = json!({
            "engine":"new","sort":{"have":"asc"},
            "query":{"want":["divine"],"have":["chaos"],"status":{"option":"online"}}
        });
        let c = cached("trade/exchange/A", Some(body), json!({"id":"x","result":[],"total":0}));
        assert!(c.exchange(Game::Poe1, "A", "divine", &["chaos"]).unwrap().is_empty());
    }

    #[test]
    fn bulk_offers() {
        for (game, path) in [
            (Game::Poe1, "trade/exchange/A%20B"),
            (Game::Poe2, "trade2/exchange/poe2/A%20B"),
        ] {
            let c = cached(path, Some(json!({
                "engine":"new","sort":{"have":"asc"},
                "query":{"want":["divine"],"have":["chaos"],"status":{"option":"online"}}
            })), json!({"result":{
                "a":{"listing":{"account":{"name":"A"},"offers":[
                    {"exchange":{"currency":"chaos","amount":10},"item":{"amount":1,"stock":1}}
                ]}},
                "b":{"listing":{"account":{"name":"B"},"offers":[
                    {"exchange":{"currency":"chaos","amount":15},"item":{"amount":2,"stock":8}}
                ]}}
            }}));
            let offers = c.exchange(game, "A B", "divine", &["chaos"]).unwrap();
            assert_eq!(offers.len(), 2);
            let o = &offers[0];
            assert_eq!(o.account, "B");
            assert_eq!(o.have_currency, "chaos");
            assert_eq!((o.have_amount, o.want_amount, o.stock), (15.0, 2.0, 8));
        }
    }
}
