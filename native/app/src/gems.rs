//! What the skill gems of rune combinations cost. poe.ninja has no prices for them, so the trade site is
//! asked, but only while the user looks at combinations, and only with requests that are left over. Those
//! on the screen come first. The others follow slowly, so that the next list has its prices at once.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use core_types::Game;
use serde::{Deserialize, Serialize};
use trade::{Client, Coins, FilterValue, ItemFilters, MoreFilter, Query};

use crate::coins::{self, unix_time};
use crate::combinations::Gem;
use crate::filters::Market;
use crate::login;
use crate::settings::{self, t};

/// Each of them costs a search, so they are kept longer than the other prices.
const AGE: u64 = 2 * 60 * 60;
/// The same for gems that are not on the screen, how often to ask for one of them, and for how long after
/// the user last saw a list.
const LATER_AGE: u64 = 12 * 60 * 60;
const LATER_PAUSE: Duration = Duration::from_secs(30);
const LATER_END: Duration = Duration::from_secs(30 * 60);
/// After a request failed.
const RETRY: Duration = Duration::from_secs(30);
/// The cheapest offer can be bait, so the middle one of this many counts.
const OFFERS: usize = 5;
/// Less offers than this say little.
const FEW: u64 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Price {
    /// None: nobody sells it, or only for things that have no price themselves.
    pub divine: Option<f64>,
    offers: u64,
    /// In seconds since 1970.
    pub time: u64,
}

impl Price {
    pub fn unsold(&self) -> bool {
        self.offers == 0
    }

    pub fn doubtful(&self) -> bool {
        self.offers < FEW
    }
}

/// The prices of a league that are known so far.
#[derive(Default, Serialize, Deserialize)]
struct Known {
    /// Each site has its own offers.
    #[serde(default)]
    host: String,
    league: String,
    gems: BTreeMap<String, Price>,
    /// Why the last request failed, to find out more about it.
    #[serde(default)]
    problem: Option<String>,
}

#[derive(Default)]
pub struct Cache {
    /// None: not read from the disk yet.
    known: Option<Known>,
    /// What the user looks at and has no price, or an old one.
    wanted: VecDeque<Gem>,
    /// What else may come up.
    later: VecDeque<Gem>,
    /// When the user last saw a list, and when one of the others was asked for.
    seen: Option<Instant>,
    asked_later: Option<Instant>,
    asking: bool,
    /// When a request failed, and the reason in a word.
    failed: Option<(Instant, String)>,
}

pub type Shared = Arc<Mutex<Cache>>;

fn file() -> Option<std::path::PathBuf> {
    settings::folder().filter(|_| !cfg!(test)).map(|folder| folder.join("poe2-gem-prices.json"))
}

fn key(gem: &Gem) -> String {
    format!("{} {}", gem.en, gem.level.unwrap_or(0))
}

impl Cache {
    fn of(&mut self, host: &str, league: &str) -> &mut Known {
        if self.known.is_none() {
            self.known = file().and_then(|file| serde_json::from_slice(&std::fs::read(file).ok()?).ok());
        }
        if !self.is_for(host, league) {
            self.known = Some(Known { host: host.into(), league: league.into(), ..Default::default() });
            self.wanted.clear();
            self.later.clear();
            self.failed = None;
        }
        self.known.as_mut().unwrap()
    }

    pub fn price(&mut self, host: &str, league: &str, gem: &Gem) -> Option<Price> {
        self.of(host, league).gems.get(&key(gem)).copied()
    }

    /// The reason, until a request succeeds.
    pub fn failed(&self) -> Option<&str> {
        self.failed.as_ref().map(|(_, reason)| reason.as_str())
    }

    /// Nobody looks at them any more.
    pub fn forget_wanted(&mut self) {
        self.wanted.clear();
    }

    /// Takes what has to be asked for from `gems`, which are on the screen, and from all `others`. True:
    /// somebody has to start with it.
    fn want<'a>(&mut self, host: &str, league: &str, gems: impl Iterator<Item = &'a Gem>, others: impl Iterator<Item = Gem>, now: u64) -> bool {
        self.of(host, league);
        let mut old = |gem: &Gem, age| self.price(host, league, gem).is_none_or(|price| now.saturating_sub(price.time) >= age);
        let wanted = gems.filter(|gem| old(gem, AGE)).cloned().collect();
        let later = others.filter(|gem| old(gem, LATER_AGE)).collect();
        (self.wanted, self.later, self.seen) = (wanted, later, Some(Instant::now()));
        (!self.wanted.is_empty() || !self.later.is_empty()) && !self.asking && self.failed.as_ref().is_none_or(|(failed, _)| failed.elapsed() >= RETRY)
    }
}

enum Next {
    /// True: the user is looking at it.
    Ask(Gem, bool),
    Wait,
    End,
}

impl Cache {
    /// The user can choose another site or league at any time.
    fn is_for(&self, host: &str, league: &str) -> bool {
        self.known.as_ref().is_some_and(|known| known.host == host && known.league == league)
    }

    fn next(&mut self, host: &str, league: &str) -> Next {
        if !self.is_for(host, league) {
            return Next::End;
        }
        if let Some(gem) = self.wanted.front() {
            return Next::Ask(gem.clone(), true);
        }
        let Some(gem) = self.later.front().filter(|_| self.seen.is_some_and(|seen| seen.elapsed() < LATER_END)) else { return Next::End };
        if self.asked_later.is_some_and(|asked| asked.elapsed() < LATER_PAUSE) { Next::Wait } else { Next::Ask(gem.clone(), false) }
    }

    fn done(&mut self, gem: &Gem) {
        if self.wanted.is_empty() {
            self.asked_later = Some(Instant::now());
        }
        self.wanted.retain(|wanted| wanted != gem);
        self.later.retain(|later| later != gem);
    }

    fn keep(&self) {
        if let (Some(file), Some(known)) = (file(), &self.known)
            && let Ok(text) = serde_json::to_string(known)
            && let Err(error) = std::fs::write(file, text)
        {
            eprintln!("cannot keep the prices of gems: {error}");
        }
    }
}

fn query(host: &str, gem: &Gem) -> Query {
    let name = if host == trade::KAKAO { &gem.ko } else { &gem.en };
    let mut more = Vec::new();
    if let Some(listed) = Market::LISTED {
        more.push(MoreFilter { group: "trade_filters", key: "indexed", value: FilterValue::Option(listed.into()) });
    }
    let filters = ItemFilters { gem_level: (gem.level, None), more, ..Default::default() };
    Query { base_type: Some(name.clone()), status: Market::STATUS, filters, ..Default::default() }
}

/// From the prices of the cheapest offers.
fn middle(mut divine: Vec<f64>) -> Option<f64> {
    divine.sort_by(f64::total_cmp);
    divine.truncate(OFFERS);
    divine.get(divine.len() / 2).copied()
}

fn ask(client: &Client, host: &str, league: &str, gem: &Gem, coins: &Coins) -> Result<Price, trade::Error> {
    let found = client.search(Game::Poe2, league, &query(host, gem))?;
    let offers = client.fetch(Game::Poe2, &found.id, &found.ids[..found.ids.len().min(10)])?;
    let worth = offers.into_iter().filter_map(|offer| offer.price).filter_map(|price| Some(price.amount * coins.worth(&price.currency)?));
    Ok(Price { divine: middle(worth.collect()), offers: found.total, time: unix_time() })
}

fn reason(error: &trade::Error) -> String {
    match error {
        trade::Error::Http { status, .. } => status.to_string(),
        trade::Error::Network(_) => t("연결", "connection").into(),
        _ => t("응답", "answer").into(),
    }
}

/// Gets the prices of these gems one after the other, as long as they are wanted, and then of the others.
pub fn look_up<'a>(shared: &Shared, prices: &coins::Shared, league: &str, gems: impl Iterator<Item = &'a Gem>, others: impl Iterator<Item = Gem>) {
    // Offers are in any currency.
    if prices.lock().unwrap().of(league).worth("exalted").is_none() {
        return;
    }
    let (host, lang) = settings::with(|settings| (settings.host(), settings.lang()));
    let mut cache = shared.lock().unwrap();
    if !cache.want(host, league, gems, others, unix_time()) {
        return;
    }
    let Ok(client) = Client::new(host, lang) else { return };
    cache.asking = true;
    drop(cache);
    let (shared, prices, league) = (shared.clone(), prices.clone(), league.to_owned());
    std::thread::spawn(move || {
        // Everybody may search, but an old login can be in the way.
        let mut refused = false;
        loop {
            let next = shared.lock().unwrap().next(host, &league);
            let gem = match next {
                // The user's own searches come first.
                Next::Ask(gem, looking) if client.has_room(looking) => gem,
                Next::Ask(..) | Next::Wait => {
                    std::thread::sleep(Duration::from_millis(250));
                    continue;
                }
                Next::End => break,
            };
            let session = login::session(host).filter(|_| !refused);
            let logged_in = session.is_some();
            client.set_session(session);
            let coins = prices.lock().unwrap().of(&league).clone();
            let answer = ask(&client, host, &league, &gem, &coins);
            let mut cache = shared.lock().unwrap();
            if !cache.is_for(host, &league) {
                break;
            }
            match answer {
                Ok(price) => {
                    let known = cache.of(host, &league);
                    known.gems.insert(key(&gem), price);
                    known.problem = None;
                    cache.failed = None;
                    cache.done(&gem);
                    cache.keep();
                }
                Err(trade::Error::RateLimited { .. }) => {}
                Err(trade::Error::Http { status: 401 | 403, .. }) if logged_in => refused = true,
                Err(error) => {
                    cache.of(host, &league).problem = Some(format!("{}: {error:?}", key(&gem)));
                    cache.failed = Some((Instant::now(), reason(&error)));
                    break;
                }
            }
        }
        let mut cache = shared.lock().unwrap();
        cache.asking = false;
        cache.keep();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skyfall(level: Option<u32>) -> Gem {
        Gem { en: "Skyfall".into(), ko: "하늘 붕괴".into(), level }
    }

    fn none() -> std::iter::Empty<Gem> {
        std::iter::empty()
    }

    #[test]
    fn one_bait_does_not_make_the_price() {
        assert_eq!(middle(vec![2.0, 0.01, 1.9, 2.1, 50.0, 60.0]), Some(2.0));
        assert_eq!(middle(vec![3.0]), Some(3.0));
        assert_eq!(middle(vec![]), None);
    }

    #[test]
    fn asks_for_each_gem_once() {
        let mut cache = Cache::default();
        let (high, low) = (skyfall(Some(20)), skyfall(None));
        let all = [high.clone(), low.clone()];
        assert!(cache.want("site", "A", all.iter(), none(), 10_000));
        assert_eq!(cache.wanted.len(), 2);
        cache.of("site", "A").gems.insert(key(&high), Price { divine: Some(0.5), offers: 9, time: 10_000 });
        assert!(cache.want("site", "A", all.iter(), none(), 10_000 + AGE - 1));
        assert_eq!(cache.wanted, [low.clone()]);
        assert_eq!(cache.price("site", "A", &high).and_then(|price| price.divine), Some(0.5));
        // An old price is shown until the new one is there.
        assert!(cache.want("site", "A", [high.clone()].iter(), none(), 10_000 + AGE) && cache.price("site", "A", &high).is_some());
        cache.asking = true;
        assert!(!cache.want("site", "A", all.iter(), none(), 20_000));
        (cache.asking, cache.failed) = (false, Some((Instant::now(), "500".into())));
        assert!(!cache.want("site", "A", all.iter(), none(), 20_000));
        cache.failed = Instant::now().checked_sub(RETRY).map(|then| (then, "500".into()));
        assert!(cache.want("site", "A", all.iter(), none(), 20_000) && cache.failed() == Some("500"));
        // Another league or site has other prices.
        assert!(cache.want("site", "B", all.iter(), none(), 10_000) && cache.price("site", "B", &high).is_none());
        cache.of("site", "B").gems.insert(key(&high), Price { divine: Some(0.5), offers: 9, time: 10_000 });
        assert!(cache.price("site", "B", &high).is_some() && cache.price("other", "B", &high).is_none());
    }

    #[test]
    fn the_others_come_later() {
        let mut cache = Cache::default();
        let (shown, other) = (skyfall(Some(20)), skyfall(None));
        let price = |time| Price { divine: Some(0.5), offers: 9, time };
        let asks = |cache: &mut Cache| match cache.next("site", "A") {
            Next::Ask(gem, _) => Some(gem),
            _ => None,
        };
        assert!(cache.want("site", "A", [shown.clone()].iter(), [shown.clone(), other.clone()].into_iter(), 100_000));
        assert_eq!(asks(&mut cache), Some(shown.clone()));
        cache.of("site", "A").gems.insert(key(&shown), price(100_000));
        cache.done(&shown);
        // Nobody waits for this one, so the next has a pause before it.
        assert_eq!(asks(&mut cache), Some(other.clone()));
        cache.done(&other);
        assert!(asks(&mut cache).is_none() && cache.later.is_empty());
        // What is on the screen does not wait.
        assert!(cache.want("site", "A", [other.clone()].iter(), none(), 100_000) && asks(&mut cache) == Some(other.clone()));
        cache.forget_wanted();
        cache.later = [other.clone()].into();
        assert!(matches!(cache.next("site", "A"), Next::Wait));
        cache.asked_later = Instant::now().checked_sub(LATER_PAUSE);
        assert_eq!(asks(&mut cache), Some(other.clone()));
        // The user stopped looking at lists, or chose another league.
        cache.seen = Instant::now().checked_sub(LATER_END);
        assert!(matches!(cache.next("site", "A"), Next::End));
        cache.seen = Some(Instant::now());
        assert!(matches!(cache.next("site", "B"), Next::End));
        // It is kept longer than one on the screen.
        cache.of("site", "A").gems.insert(key(&other), price(100_000));
        let now = 100_000 + LATER_AGE - 1;
        assert!(!cache.want("site", "A", [].iter(), [other.clone()].into_iter(), now));
        assert!(cache.want("site", "A", [].iter(), [other].into_iter(), now + 1));
    }

    #[test]
    fn asks_like_a_price_check() {
        let query = |host| super::query(host, &skyfall(Some(20)));
        // "Unknown item base type" is the answer to a name in the other language.
        assert_eq!(query(trade::GLOBAL).base_type.as_deref(), Some("Skyfall"));
        let query = query(trade::KAKAO);
        assert_eq!((query.base_type.as_deref(), query.filters.gem_level, query.status), (Some("하늘 붕괴"), (Some(20), None), Market::STATUS));
        assert_eq!(query.filters.more.len(), 1);
    }
}
