use crate::rate_limit::{Endpoint, Limits, Real};
use core_types::{Game, Lang};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{LazyLock, Mutex},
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
    pub online_only: bool,
}
impl Query {
    fn body(&self) -> String {
        let mut body = json!({"query":{"status":{"option":if self.online_only{"available"}else{"any"}}},"sort":{"price":"asc"}});
        for (key, value) in [("name", &self.name), ("type", &self.base_type)] {
            if let Some(value) = value {
                body["query"][key] = match &self.discriminator {
                    Some(d) => json!({"option":value,"discriminator":d}),
                    None => json!(value),
                };
            }
        }
        body.to_string()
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
}
#[derive(Deserialize)]
struct Row {
    listing: Info,
    item: Item,
}
#[derive(Deserialize)]
struct Info {
    account: Account,
    indexed: String,
    price: Option<Price>,
}
#[derive(Deserialize)]
struct Account {
    name: String,
}
#[derive(Deserialize)]
struct Item {
    ilvl: Option<u32>,
    #[serde(rename = "stackSize")]
    stack: Option<u32>,
}
impl From<Row> for Listing {
    fn from(row: Row) -> Self {
        Self {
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
fn encode(s: &str) -> String {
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
pub struct Client {
    host: &'static str,
    lang: Lang,
    agent: ureq::Agent,
    limits: &'static Limits,
    cache: Mutex<VecDeque<Entry>>,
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
        let agent=ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(15))).http_status_as_error(false).max_redirects(0)
 .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/131.0.0.0 Safari/537.36")
 .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build()).build().into();
        Ok(Self {
            host,
            lang,
            agent,
            limits,
            cache: Mutex::default(),
        })
    }
    pub fn leagues(&self, game: Game) -> Result<Vec<League>, Error> {
        let mut data: Results<League> =
            self.request(game, Endpoint::Leagues, "data/leagues", None)?;
        if game == Game::Poe1 {
            data.result.retain(|l| l.realm.as_deref() == Some("pc"))
        }
        Ok(data.result)
    }
    pub fn search(&self, game: Game, league: &str, query: &Query) -> Result<SearchResult, Error> {
        let realm = if game == Game::Poe2 { "poe2/" } else { "" };
        self.request(
            game,
            Endpoint::Search,
            &format!("search/{realm}{}", encode(league)),
            Some(query.body()),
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
        let ids = ids
            .iter()
            .map(|id| encode(id))
            .collect::<Vec<_>>()
            .join(",");
        let data: Results<Option<Listing>> = self.request(
            game,
            Endpoint::Fetch,
            &format!("fetch/{ids}?query={}", encode(search_id)),
            None,
        )?;
        Ok(data.result.into_iter().flatten().collect())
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
        self.limits.reserve(endpoint, &Real)?;
        let mut response = match &body {
            Some(data) => self
                .agent
                .post(&url)
                .header("Accept-Language", lang)
                .header("Content-Type", "application/json")
                .send(data.as_str()),
            None => self.agent.get(&url).header("Accept-Language", lang).call(),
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
        if endpoint != Endpoint::Leagues && data.len() <= 1024 * 1024 {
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
    fn query() {
        assert_eq!(encode("A /+"), "A%20%2F%2B");
        let q = Query {
            base_type: Some("Map".into()),
            discriminator: Some("x".into()),
            online_only: true,
            ..Default::default()
        };
        assert_eq!(
            parse::<Value>(q.body().as_bytes()).unwrap(),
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
        assert!(c.leagues(game)?.iter().any(|l| l.id == "Standard"));
        let s = c.search(
            game,
            "Standard",
            &Query {
                online_only: true,
                ..Default::default()
            },
        )?;
        assert!(!s.ids.is_empty());
        assert!(
            !c.fetch(game, &s.id, &s.ids[..s.ids.len().min(10)])?
                .is_empty()
        );
        Ok(())
    }
}

#[cfg(test)]
mod offline {
    use super::*;

    #[test]
    fn games_share_search_capacity_but_not_cached_results() {
        let mut c = Client::new(GLOBAL, Lang::En).unwrap();
        c.limits = Box::leak(Box::default());
        let query = Query::default();
        c.cache.lock().unwrap().push_back(Entry {
            url: format!("https://{GLOBAL}/api/trade/search/Standard"),
            body: Some(query.body()),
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
}
