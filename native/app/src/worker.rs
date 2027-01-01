//! The slow work: copying, parsing and searching. One thread, so searches never overlap.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use core_types::Game;
use egui::Context;
use item::{GameData, ParsedItem, Rarity, StatData};
use trade::{Client, CoinPrice, Economy, Listing, Offer};

use crate::coins;
use crate::filters::Filters;
use crate::login;
use crate::platform::{self, Event};
use crate::quotes::{self, LeftOut, Prediction, Prices, Values, Wanted};
use crate::settings::{self, Tool, t};

#[derive(Default)]
pub enum Search {
    #[default]
    Idle,
    /// Since when.
    Running(Instant),
    Done {
        total: u64,
        /// Address of the same search on the trade site.
        page: String,
        listings: Vec<Listing>,
    },
    /// Currency exchange offers, grouped by currency, the best price first.
    Offers {
        offers: Vec<Offer>,
        hidden: LeftOut,
    },
    /// The exchange only answers people who are logged in. `page` shows it in the browser.
    Login { page: String },
    Failed(String),
    /// The trade site takes no more requests before `until`.
    Limited {
        until: Instant,
        /// Searches on its own then, with this `exchange`. Only once, so it cannot go on forever.
        again: Option<bool>,
    },
}

#[derive(Default)]
pub struct View {
    pub game: Option<Game>,
    pub leagues: Vec<String>,
    pub league: Option<String>,
    pub item: Option<ParsedItem>,
    pub filters: Option<Filters>,
    /// Changes with every item, so the UI can drop what belonged to the last one.
    pub revision: u64,
    pub search: Search,
    /// How long searches took lately.
    pub usual: Option<Duration>,
    pub notice: Option<String>,
    /// Uniques an unidentified one could be, by shown and English name.
    pub candidates: Vec<(String, String)>,
    pub rates: Option<Rates>,
    /// What poe.ninja is asked about the item, and what it says.
    pub wanted: Wanted,
    pub prices: Prices,
    pub prediction: Option<Prediction>,
    /// What the prices of the listings come to.
    pub values: Values,
    /// The currency that the user wants to see offers in. None: the one that fits the price.
    pub pay: Option<&'static str>,
}

impl View {
    /// Shows the result, and learns from it how long a search takes.
    fn finish(&mut self, search: Search) {
        if let (Search::Running(since), Search::Done { .. } | Search::Offers { .. }) = (&self.search, &search) {
            let took = since.elapsed();
            // Anything faster is a repeated search, which asks nobody.
            if took >= Duration::from_millis(100) {
                self.usual = Some(self.usual.map_or(took, |usual| usual.mul_f32(0.7) + took.mul_f32(0.3)));
            }
        }
        self.search = search;
    }

    /// Private leagues have no prices on other sites, and their names are nobody else's business.
    pub fn public_league(&self) -> Option<(Game, String)> {
        let (game, league) = (self.game?, self.league.clone()?);
        let private = league.contains("(PL") || settings::with(|settings| settings.private_league == league);
        (!private).then_some((game, league))
    }

    fn forget_prices(&mut self) {
        (self.wanted, self.prices, self.prediction, self.pay) = Default::default();
    }
}

/// Price checks that follow each other faster than this wait for `SETTLE`, because the user is
/// looking through several items, and each request counts: the site takes 30 searches in 5 minutes.
const HURRY: Duration = Duration::from_secs(3);
const SETTLE: Duration = Duration::from_millis(500);

/// How many of each currency buy one divine orb.
pub struct Rates {
    pub league: String,
    pub values: Vec<(&'static str, f64)>,
}

/// poe.ninja updates about this often.
const RATES_AGE: Duration = Duration::from_secs(31 * 60);
const RATES_RETRY: Duration = Duration::from_secs(4 * 60);

/// When each league was last asked for, and what came back.
type RateCache = Arc<Mutex<HashMap<(Game, String), (Instant, Option<Vec<(&'static str, f64)>>)>>>;

/// The price list of the league in use, when it was asked for, and what came back.
type EconomyCache = Arc<Mutex<Option<(String, Instant, Option<Arc<Economy>>)>>>;

/// Currency, and everything else that is sold by the piece.
fn is_coin(item: &ParsedItem) -> bool {
    item.game == Game::Poe2 && (item.stack_size.is_some() || item.rarity == Some(Rarity::Currency))
}

pub type Shared = Arc<Mutex<View>>;

/// The leagues of both games by `Settings::league_key`, for the settings window. None: could not be had.
static LEAGUES: Mutex<BTreeMap<String, Option<Vec<String>>>> = Mutex::new(BTreeMap::new());

pub fn known_leagues(key: &str) -> Option<Option<Vec<String>>> {
    LEAGUES.lock().unwrap().get(key).cloned()
}

pub enum Job {
    /// The settings window wants to offer the leagues of both games.
    Leagues,
    Platform(Event),
    /// Search again, for example after another league was picked.
    /// Currency goes to the exchange if `exchange` is set, otherwise to the item listings.
    /// `again` marks the search that follows the request limit on its own.
    Search { exchange: bool, again: bool },
    /// The language or the trade site was changed in the settings.
    Reload,
    /// The user recognised an unidentified unique, given by its English name.
    Identify(String),
    /// Item text from somewhere else than the game.
    Paste(String),
}

struct Worker {
    view: Shared,
    ctx: Context,
    client: Arc<Client>,
    /// The language and the site that `client` and the data belong to.
    source: (bool, bool, String),
    rates: RateCache,
    economy: EconomyCache,
    coins: coins::Shared,
    data: Option<(Game, GameData, StatData)>,
    /// Exchange tags by item name, fetched when the first stackable item is checked.
    tags: Option<HashMap<Box<str>, Box<str>>>,
    /// The exchange refused us as a visitor, so it is not asked again until there is a login.
    exchange_closed: bool,
    /// Closed when the list of leagues has arrived, or cannot be had.
    leagues: Option<Receiver<()>>,
    /// The arguments of a search that was given up for something newer.
    given_up: Option<(bool, bool)>,
    last_search: Option<Instant>,
    jobs: Receiver<Job>,
    pending: VecDeque<Job>,
}

pub fn spawn(jobs: Receiver<Job>, view: Shared, ctx: Context) {
    std::thread::Builder::new()
        .name("worker".into())
        .spawn(move || {
            let mut worker = Worker {
                view,
                ctx,
                client: client(),
                source: source(),
                rates: RateCache::default(),
                economy: EconomyCache::default(),
                coins: Default::default(),
                data: None,
                tags: None,
                exchange_closed: false,
                leagues: None,
                given_up: None,
                last_search: None,
                jobs,
                pending: VecDeque::new(),
            };
            crate::expedition::spawn(worker.view.clone(), worker.coins.clone());
            while let Some(job) = worker.next_job() {
                match job {
                    Job::Platform(Event::GameChanged(game)) => worker.change_game(game),
                    Job::Platform(Event::PriceCheck { game, held }) => worker.price_check(game, held),
                    Job::Platform(Event::Tool { game, tool }) => worker.look_up(game, tool),
                    Job::Platform(Event::Hidden) => worker.update(|view| {
                        view.forget_prices();
                        view.item = None;
                        view.filters = None;
                        view.candidates.clear();
                        view.search = Search::Idle;
                        view.revision += 1;
                    }),
                    Job::Search { exchange, again } => worker.search(exchange, again),
                    Job::Reload => worker.reload(),
                    Job::Leagues => worker.list_leagues(),
                    Job::Identify(name) => worker.identify(&name),
                    Job::Paste(text) => worker.check_text(text),
                }
            }
        })
        .expect("cannot start the worker thread");
}

fn source() -> (bool, bool, String) {
    let settings = settings::current();
    (settings.english, settings.global(), settings.private_league)
}

fn client() -> Arc<Client> {
    let settings = settings::current();
    Arc::new(Client::new(settings.host(), settings.lang()).expect("cannot start the trade client"))
}

/// For the small lists at the start, which may be asked for right after each other.
fn patiently<T>(ask: impl Fn() -> Result<T, trade::Error>) -> Result<T, trade::Error> {
    match ask() {
        Err(trade::Error::RateLimited { wait }) if wait <= Duration::from_secs(10) => {
            std::thread::sleep(wait);
            ask()
        }
        answer => answer,
    }
}

/// The current challenge league comes before the permanent ones.
pub fn default_league(leagues: &[String]) -> Option<String> {
    let permanent = |id: &str| {
        id == "Standard" || id == "Hardcore" || id.starts_with("HC ") || id.contains("Ruthless") || id.contains("(PL") || id.starts_with("Hardcore ")
    };
    leagues.iter().find(|id| !permanent(id)).or(leagues.first()).cloned()
}

/// Drops queued work that later work makes pointless. Requests are scarce, so only the newest item is priced.
fn drop_stale(pending: &mut VecDeque<Job>) {
    let mut later_game = false;
    let mut later_item = false;
    let mut later_search = false;
    let mut later_reload = false;
    let mut later_tool = false;
    let mut later_leagues = false;
    let mut kept = VecDeque::new();
    while let Some(job) = pending.pop_back() {
        let keep = match job {
            Job::Platform(Event::GameChanged(_)) => !std::mem::replace(&mut later_game, true),
            Job::Platform(Event::PriceCheck { .. } | Event::Hidden) | Job::Paste(_) => {
                !std::mem::replace(&mut later_item, true) && !later_game
            }
            Job::Search { .. } | Job::Identify(_) => !std::mem::replace(&mut later_search, true),
            Job::Platform(Event::Tool { .. }) => !std::mem::replace(&mut later_tool, true),
            Job::Reload => !std::mem::replace(&mut later_reload, true),
            Job::Leagues => !std::mem::replace(&mut later_leagues, true),
        };
        if keep {
            kept.push_front(job);
        }
    }
    // The button was pressed for the item that is about to be replaced.
    if later_item || later_game {
        kept.retain(|job| !matches!(job, Job::Search { .. } | Job::Identify(_)));
    }
    *pending = kept;
}

fn failed(error: &trade::Error, again: Option<bool>) -> Search {
    match error {
        // The limiter answers this without asking the site, so trying again too early does no harm.
        trade::Error::RateLimited { wait } => Search::Limited { until: Instant::now() + *wait, again },
        _ => Search::Failed(explain(error)),
    }
}

fn explain(error: &trade::Error) -> String {
    match error {
        trade::Error::RateLimited { wait } => {
            let seconds = wait.as_secs_f32().ceil();
            match t("ko", "en") {
                "en" => format!("Request limit reached. Try again in {seconds} s."),
                _ => format!("요청 한도에 도달했습니다. {seconds}초 뒤에 다시 시도하세요."),
            }
        }
        trade::Error::Http { status, message } => {
            format!("{} {status}: {message}", t("거래소 오류", "Trade site error"))
        }
        trade::Error::Network(message) => {
            format!("{}: {message}", t("거래소에 연결하지 못했습니다", "Cannot reach the trade site"))
        }
        trade::Error::Parse(message) => {
            format!("{}: {message}", t("거래소 응답을 읽지 못했습니다", "Cannot read the trade site's answer"))
        }
    }
}

/// What the exchange is asked to be paid in. The next one is asked only when the last had no offers.
/// It answers with at most 100 offers and puts one divine orb before two exalted orbs. So with several
/// currencies at once, bait at one divine orb leaves no room for the real offers.
fn payments(game: Game, tag: &str, coin: Option<&CoinPrice>) -> Vec<Vec<&'static str>> {
    let all: &[&str] = match (game, coin) {
        (Game::Poe1, _) => return vec![["divine", "chaos"].into_iter().filter(|have| *have != tag).collect()],
        (Game::Poe2, Some(coin)) => &quotes::likely_paid_in(coin),
        (Game::Poe2, None) => &["exalted", "divine", "chaos"],
    };
    all.iter().filter(|have| **have != tag).take(2).map(|have| vec![*have]).collect()
}

/// The page a lookup opens.
fn page(tool: Tool, game: Game, name: &str, text: &str, english: bool) -> String {
    let poe1 = game == Game::Poe1;
    match tool {
        Tool::Craft => {
            let plain = format!("https://craftofexile.com/?game={}", if poe1 { "poe1" } else { "poe2" });
            let full = format!("{plain}&eimport={}", trade::encode(text));
            // Korean items are too long. The text is on the clipboard and can be pasted there.
            if full.len() > platform::LONGEST_ADDRESS { plain } else { full }
        }
        Tool::Database => {
            let site = if poe1 { "poedb.tw" } else { "poe2db.tw" };
            let slug = trade::encode(&name.replace('\'', "").replace(' ', "_"));
            format!("https://{site}/{}/{slug}", if english { "us" } else { "kr" })
        }
        Tool::Wiki | Tool::Similar => {
            let site = if poe1 { "www.poewiki.net" } else { "www.poe2wiki.net" };
            format!("https://{site}/wiki/{}", trade::encode(&name.replace(' ', "_")))
        }
    }
}

/// Keeps the ten best offers of each currency. They arrive sorted.
fn best_offers(mut offers: Vec<Offer>) -> Vec<Offer> {
    let mut counts = HashMap::new();
    offers.retain(|offer| {
        let count = counts.entry(offer.have_currency.clone()).or_insert(0);
        *count += 1;
        *count <= 10
    });
    offers
}

impl Worker {
    fn next_job(&mut self) -> Option<Job> {
        if self.pending.is_empty() {
            self.pending.push_back(self.jobs.recv().ok()?);
        }
        self.pending.extend(self.jobs.try_iter());
        drop_stale(&mut self.pending);
        self.pending.pop_front()
    }

    /// Whether a job arrived that replaces the current search.
    fn superseded(&mut self) -> bool {
        self.pending.extend(self.jobs.try_iter());
        // Lookups and the settings leave the item as it is, so the search goes on.
        self.pending.iter().any(|job| !matches!(job, Job::Platform(Event::Tool { .. }) | Job::Leagues))
    }

    /// Lets the user skip items without a request for each. False: a newer one came.
    fn settle(&mut self) -> bool {
        let hurry = self.last_search.replace(Instant::now()).is_some_and(|last| last.elapsed() < HURRY);
        let start = Instant::now();
        while hurry && start.elapsed() < SETTLE && !self.superseded() {
            std::thread::sleep(Duration::from_millis(20));
        }
        !self.superseded()
    }

    /// Asks the trade site, but gives up as soon as something newer is to be done. None: given up.
    /// A request cannot be called back, so it ends on its own and counts for the limit.
    fn ask<T: Send + 'static>(&mut self, call: impl FnOnce(&Client) -> T + Send + 'static) -> Option<T> {
        if self.superseded() {
            return None;
        }
        let (done, answer) = std::sync::mpsc::channel();
        let client = self.client.clone();
        std::thread::spawn(move || _ = done.send(call(&client)));
        loop {
            match answer.recv_timeout(Duration::from_millis(20)) {
                Err(RecvTimeoutError::Timeout) if !self.superseded() => {}
                answer => return answer.ok(),
            }
        }
    }

    fn update(&self, change: impl FnOnce(&mut View)) {
        change(&mut self.view.lock().unwrap());
        self.ctx.request_repaint();
    }

    /// Follows the settings. Does nothing, and sends nothing, when they are the same as before.
    fn reload(&mut self) {
        if self.source == source() {
            // Another league may have been picked in the settings.
            let settings = settings::current();
            self.update(|view| {
                let Some(picked) = view.game.and_then(|game| settings.leagues.get(&settings.league_key(game))) else { return };
                if view.leagues.contains(picked) {
                    view.league = Some(picked.clone());
                }
            });
            return;
        }
        self.source = source();
        self.client = client();
        let game = self.view.lock().unwrap().game;
        if let Some(game) = game {
            self.change_game(game);
        }
    }

    fn change_game(&mut self, game: Game) {
        // Free the other game's data before loading, so both are never in memory.
        self.data = None;
        self.tags = None;
        *self.economy.lock().unwrap() = None;
        self.update(|view| {
            *view = View {
                game: Some(game),
                revision: view.revision + 1,
                usual: view.usual,
                ..Default::default()
            };
        });
        let set = crate::data::set(game, settings::current().english);
        match GameData::open(&set).and_then(|data| Ok((game, data, StatData::open(&set)?))) {
            Ok(data) => self.data = Some(data),
            Err(error) => {
                self.update(|view| view.notice = Some(format!("{}: {error}", t("데이터를 읽지 못했습니다", "Cannot read the data"))));
                return;
            }
        }
        self.load_leagues(game);
    }

    /// The site can take ten seconds for this list, and price checks must not wait for it.
    fn list_leagues(&mut self) {
        static ASKING: AtomicBool = AtomicBool::new(false);
        // The client asks the site of the saved settings.
        self.reload();
        if ASKING.swap(true, Ordering::AcqRel) {
            return;
        }
        std::thread::spawn(|| {
            let client = client();
            for game in [Game::Poe1, Game::Poe2] {
                let key = settings::current().league_key(game);
                if known_leagues(&key).flatten().is_none() {
                    let ids = patiently(|| client.leagues(game)).ok().map(|leagues| leagues.into_iter().map(|league| league.id).collect());
                    let mut all = LEAGUES.lock().unwrap();
                    // The other thread may have had more luck.
                    if ids.is_some() || !matches!(all.get(&key), Some(Some(_))) {
                        all.insert(key, ids);
                    }
                    drop(all);
                    crate::window::redraw_settings();
                }
            }
            ASKING.store(false, Ordering::Release);
        });
    }

    /// Also on its own thread. The league that was picked last is used until the list is there.
    fn load_leagues(&mut self, game: Game) {
        let (done, waiting) = std::sync::mpsc::channel();
        self.leagues = Some(waiting);
        self.update(|view| view.league = settings::with(|settings| settings.leagues.get(&settings.league_key(game)).cloned()));
        let (view, ctx, client, asked) = (self.view.clone(), self.ctx.clone(), client(), source());
        std::thread::spawn(move || {
            // Dropped at the end, which tells a search that waits.
            let _done: Sender<()> = done;
            let answer = patiently(|| client.leagues(game));
            let mut view = view.lock().unwrap();
            // Another game or another site by now.
            if view.game != Some(game) || asked != source() {
                return;
            }
            match answer {
                Ok(leagues) => {
                    let settings = settings::current();
                    let mut leagues: Vec<String> = leagues.into_iter().map(|league| league.id).collect();
                    LEAGUES.lock().unwrap().insert(settings.league_key(game), Some(leagues.clone()));
                    if !settings.private_league.is_empty() && !leagues.contains(&settings.private_league) {
                        leagues.push(settings.private_league.clone());
                    }
                    let last = settings.leagues.get(&settings.league_key(game)).filter(|last| leagues.contains(last));
                    view.league = last.cloned().or_else(|| default_league(&leagues));
                    view.leagues = leagues;
                }
                Err(error) => view.notice = Some(format!("{}: {}", t("리그 목록을 받지 못했습니다", "Cannot get the leagues"), explain(&error))),
            }
            ctx.request_repaint();
        });
    }

    /// Waits until a league is known. None: there is none, or something newer is to be done.
    fn wait_for_league(&mut self, game: Game) -> Option<String> {
        let league = |worker: &Self| worker.view.lock().unwrap().league.clone();
        // The last attempt may have failed while offline.
        if self.leagues.as_ref().is_none_or(|waiting| waiting.try_recv() == Err(TryRecvError::Disconnected)) && league(self).is_none() {
            self.load_leagues(game);
        }
        while league(self).is_none() {
            if self.superseded() {
                return None;
            }
            if self.leagues.as_ref()?.recv_timeout(Duration::from_millis(50)) == Err(RecvTimeoutError::Disconnected) {
                break;
            }
        }
        league(self)
    }

    /// `held` is the key of the hotkey.
    fn price_check(&mut self, game: Game, held: u16) {
        self.reload();
        let given_up = self.given_up.take();
        if self.data.as_ref().is_none_or(|(loaded, ..)| *loaded != game) {
            return;
        }
        match crate::clipboard::copy_item(held) {
            Some(text) => self.check_text(text),
            // Nothing was under the cursor, so the last item is still the one to price.
            None => {
                if let Some((exchange, again)) = given_up.filter(|_| platform::overlay_visible()) {
                    self.search(exchange, again);
                }
            }
        }
    }

    fn check_text(&mut self, text: String) {
        if item::item_language(&text) != Some(settings::current().lang()) {
            self.update(|view| {
                (view.item, view.filters, view.search) = (None, None, Search::Idle);
                view.candidates.clear();
                view.forget_prices();
                view.revision += 1;
                view.notice = Some(
                    t(
                        "게임이 영어로 되어 있습니다. 설정에서 언어를 English로 바꾸세요.",
                        "The game is in Korean. Change the language to 한국어 in the settings.",
                    )
                    .into(),
                );
            });
            platform::show_overlay();
            return;
        }
        let Some((game, data, stats)) = &self.data else { return };
        let mut candidates = Vec::new();
        let parsed = item::parse(&text, *game, data).map(|mut item| {
            if item.rarity == Some(Rarity::Unique) && item.unidentified {
                match data.uniques_of(&item.ref_name)[..] {
                    [only] => item.name_unique(only),
                    ref several => candidates = several.iter().map(|r| (r.name.to_string(), r.ref_name.to_string())).collect(),
                }
            }
            // With several, the search waits until the user picks one.
            let filters = candidates.is_empty().then(|| {
                let lines = item::match_stats(&item, stats);
                let wanted = quotes::wanted(&item, &lines, data);
                (Filters::new(&item, lines), wanted)
            });
            (item, filters)
        });
        let search = parsed.as_ref().is_ok_and(|(_, filters)| filters.as_ref().is_some_and(|(filters, _)| filters.auto_search()));
        let estimate = parsed.as_ref().is_ok_and(|(item, _)| quotes::can_estimate(item));
        self.update(|view| {
            view.revision += 1;
            view.search = if search { Search::Running(Instant::now()) } else { Search::Idle };
            view.candidates = candidates;
            view.forget_prices();
            match parsed {
                Ok((item, filters)) => {
                    view.item = Some(item);
                    (view.filters, view.wanted) = filters.map_or_else(Default::default, |(filters, wanted)| (Some(filters), wanted));
                    view.notice = None;
                }
                Err(error) => {
                    view.item = None;
                    view.filters = None;
                    view.notice = Some(format!("{}: {error:?}", t("아이템을 해석하지 못했습니다", "Cannot read the item")));
                }
            }
        });
        platform::show_overlay();
        self.refresh_rates();
        self.refresh_prices();
        if estimate {
            self.estimate(text);
        }
        if search {
            self.search(true, false);
        }
    }

    fn identify(&mut self, name: &str) {
        let Some((_, data, stats)) = &self.data else { return };
        let mut search = false;
        self.update(|view| {
            let Some(item) = &mut view.item else { return };
            let Some(unique) = data.uniques_of(&item.ref_name).into_iter().find(|unique| &*unique.ref_name == name) else {
                return;
            };
            item.name_unique(unique);
            let lines = item::match_stats(item, stats);
            view.wanted = quotes::wanted(item, &lines, data);
            let filters = Filters::new(item, lines);
            search = filters.auto_search();
            view.filters = Some(filters);
            view.candidates.clear();
            view.search = if search { Search::Running(Instant::now()) } else { Search::Idle };
            view.revision += 1;
        });
        self.refresh_prices();
        if search {
            self.search(true, false);
        }
    }

    fn public_league(&self) -> Option<(Game, String)> {
        self.view.lock().unwrap().public_league()
    }

    /// Shows what poe.ninja knows about the item. Works like `refresh_rates`. For PoE2 it knows currency only.
    fn refresh_prices(&self) {
        if self.view.lock().unwrap().item.as_ref().is_some_and(is_coin) {
            return self.refresh_coin();
        }
        let league = match self.public_league() {
            Some((Game::Poe1, league)) if !self.view.lock().unwrap().wanted.is_empty() => league,
            _ => return self.update(|view| view.prices = Prices::default()),
        };
        let (view, ctx) = (self.view.clone(), self.ctx.clone());
        let show = move |league: &str, economy: &Economy| {
            let (wanted, revision) = {
                let view = view.lock().unwrap();
                (view.wanted.clone(), view.revision)
            };
            let (prices, values) = (wanted.prices(economy), Values::poe1(economy));
            let mut view = view.lock().unwrap();
            if view.game == Some(Game::Poe1) && view.league.as_deref() == Some(league) {
                view.values = values;
            }
            if view.revision == revision && view.league.as_deref() == Some(league) {
                view.prices = prices;
                ctx.request_repaint();
            }
        };
        let mut cache = self.economy.lock().unwrap();
        let known = cache.take().filter(|(known, ..)| *known == league);
        let fresh = known.as_ref().is_some_and(|(_, asked, list)| {
            asked.elapsed() < if list.is_some() { RATES_AGE } else { RATES_RETRY }
        });
        let list = known.as_ref().and_then(|(.., list)| list.clone());
        *cache = if fresh { known } else { Some((league.clone(), Instant::now(), list.clone())) };
        drop(cache);
        match list {
            Some(list) => show(&league, &list),
            // Prices of another league would mislead.
            None => self.update(|view| view.prices = Prices::default()),
        }
        if !fresh {
            let cache = self.economy.clone();
            std::thread::spawn(move || match Economy::fetch(&league) {
                Ok(list) => {
                    let list = Arc::new(list);
                    let mut cache = cache.lock().unwrap();
                    // The user may have changed the league or the game meanwhile.
                    if cache.as_ref().is_some_and(|(wanted, ..)| *wanted == league) {
                        *cache = Some((league.clone(), Instant::now(), Some(list.clone())));
                        drop(cache);
                        show(&league, &list);
                    }
                }
                Err(error) => eprintln!("no price list: {error:?}"),
            });
        }
    }

    /// Shows the last known price of PoE2 currency, and asks poe.ninja when that is old.
    fn refresh_coin(&self) {
        let league = self.public_league().map(|(_, league)| league);
        let name = self.view.lock().unwrap().item.as_ref().map(|item| item.ref_name.clone());
        let (Some(league), Some(name)) = (league, name) else {
            return self.update(|view| view.prices = Prices::default());
        };
        let mut cache = self.coins.lock().unwrap();
        let known = cache.of(&league);
        let price = known.price(&name);
        let kinds = known.outdated(&name, coins::unix_time(), RATES_AGE.as_secs());
        // Before the newer price can arrive. Everyone who needs both locks takes the one of the prices first.
        self.update(|view| view.prices = Prices { coin: price, ..Default::default() });
        let (view, ctx, of) = (self.view.clone(), self.ctx.clone(), league.clone());
        coins::fetch(&self.coins, cache, league, kinds, move |coins| {
            let mut view = view.lock().unwrap();
            // Whatever is on the screen by now, which may be another item.
            let shown = view.item.as_ref().filter(|item| is_coin(item)).and_then(|item| coins.price(&item.ref_name));
            if shown.is_some() && view.league.as_deref() == Some(&of) {
                view.prices.coin = shown;
                ctx.request_repaint();
            }
            coins.price(&name).is_some()
        });
    }

    /// Learns what the prices of these listings come to. Only asks poe.ninja if one is in a currency that the
    /// window does not show anyway.
    fn refresh_values(&self, listings: &[Listing]) {
        match self.public_league() {
            None => self.update(|view| view.values = Values::default()),
            Some((Game::Poe1, league)) => {
                let cache = self.economy.lock().unwrap();
                let list = cache.as_ref().filter(|(known, ..)| *known == league).and_then(|(.., list)| list.clone());
                drop(cache);
                let values = list.map_or_else(Values::default, |list| Values::poe1(&list));
                self.update(|view| view.values = values);
            }
            Some((Game::Poe2, league)) => {
                let mut cache = self.coins.lock().unwrap();
                let now = coins::unix_time();
                let known = cache.of(&league);
                let rare = listings.iter().filter_map(|listing| listing.price.as_ref()).any(|price| !Values::common(&price.currency, true));
                let kinds = if rare { known.older(&["Currency"], now, RATES_AGE.as_secs()) } else { vec![] };
                let values = Values::poe2(known, now);
                self.update(|view| view.values = values);
                let (view, ctx, of) = (self.view.clone(), self.ctx.clone(), league.clone());
                coins::fetch(&self.coins, cache, league, kinds, move |coins| {
                    let mut view = view.lock().unwrap();
                    if view.game == Some(Game::Poe2) && view.league.as_deref() == Some(&of) {
                        view.values = Values::poe2(coins, coins::unix_time());
                        ctx.request_repaint();
                    }
                    false
                });
            }
        }
    }

    /// The price of the currency on the screen. Waits a moment for one that is being fetched.
    fn coin_price(&mut self) -> Option<CoinPrice> {
        let start = Instant::now();
        loop {
            let known = || self.view.lock().unwrap().prices.coin.clone();
            let asking = || self.coins.lock().unwrap().asking();
            if known().is_none() && !asking() {
                // Another item may have been asked for until now.
                self.refresh_coin();
            }
            // In this order, because the price is there before the asking ends.
            let waiting = asking();
            let coin = known();
            if coin.is_some() || !waiting || start.elapsed() > Duration::from_secs(4) || self.superseded() {
                return coin;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Asks poeprices.info, if the user wants that. On its own thread as well.
    fn estimate(&self, text: String) {
        let wanted = settings::with(|settings| settings.prediction && settings.english);
        let Some((_, league)) = self.public_league().filter(|_| wanted) else { return };
        let (view, ctx) = (self.view.clone(), self.ctx.clone());
        let revision = self.view.lock().unwrap().revision;
        std::thread::spawn(move || {
            let answer = trade::estimate(&text, &league).map_err(|error| match error {
                trade::Error::Parse(message) if !message.is_empty() => message,
                _ => "poeprices.info does not answer".into(),
            });
            let mut view = view.lock().unwrap();
            if view.revision == revision {
                view.prediction = Some(answer);
                ctx.request_repaint();
            }
        });
    }

    /// Opens a page about the item under the cursor, or finds it in the stash.
    fn look_up(&mut self, game: Game, tool: Tool) {
        self.reload();
        let Some((loaded, data, _)) = &self.data else { return };
        let position = settings::TOOLS.iter().position(|known| *known == tool).unwrap_or_default();
        let held = settings::with(|settings| settings.tool_keys[position]).unwrap_or_default().key;
        let Some(text) = crate::clipboard::copy_item(held).filter(|_| *loaded == game) else { return };
        let Ok(item) = item::parse(&text, game, data) else { return };
        match tool {
            Tool::Similar => {
                let unique = item.rarity == Some(Rarity::Unique) && !item.unidentified;
                let name = if unique { &item.name } else { &item.base_type };
                // Quotes make the game look for the whole name.
                crate::chat::search_stash(&format!("\"{name}\""), held);
            }
            _ => platform::open_page(&page(tool, game, &item.ref_name, &text, settings::current().english)),
        }
    }

    /// Shows what a divine orb is worth. On its own thread, so a slow site never delays a price check.
    fn refresh_rates(&self) {
        let Some((game, league)) = self.public_league() else { return };
        let key = (game, league.clone());
        let fetch = {
            let mut cache = self.rates.lock().unwrap();
            let fresh = cache.get(&key).is_some_and(|(asked, values)| {
                asked.elapsed() < if values.is_some() { RATES_AGE } else { RATES_RETRY }
            });
            if !fresh {
                // Old values stay until the new ones arrive.
                let old = cache.remove(&key).and_then(|(_, values)| values);
                cache.insert(key.clone(), (Instant::now(), old));
            }
            !fresh
        };
        let (view, ctx, cache) = (self.view.clone(), self.ctx.clone(), self.rates.clone());
        let show = move || {
            let Some(values) = cache.lock().unwrap().get(&key).and_then(|(_, values)| values.clone()) else { return };
            let mut view = view.lock().unwrap();
            if view.game == Some(key.0) {
                view.rates = Some(Rates { league: key.1.clone(), values });
                ctx.request_repaint();
            }
        };
        show();
        if fetch {
            let cache = self.rates.clone();
            std::thread::spawn(move || match trade::divine_rates(game, &league) {
                Ok(values) => {
                    cache.lock().unwrap().insert((game, league), (Instant::now(), Some(values)));
                    show();
                }
                Err(error) => eprintln!("no currency rates: {error:?}"),
            });
        }
    }

    /// The exchange tag of a currency. Any failure means the normal search is used for this item.
    fn tag(&mut self, game: Game, name: &str) -> Option<Box<str>> {
        if self.tags.is_none() {
            let items = self.ask(move |client| patiently(|| client.static_items(game)))?.ok()?;
            self.tags = Some(items.into_iter().map(|item| (item.text.into(), item.id.into())).collect());
        }
        self.tags.as_ref()?.get(name).cloned()
    }

    fn search(&mut self, exchange: bool, again: bool) {
        self.given_up = None;
        if self.try_search(exchange, again).is_none() {
            self.given_up = Some((exchange, again));
            self.update(|view| view.search = Search::Idle);
        }
    }

    /// What players offer for a currency. None: given up.
    #[allow(clippy::too_many_arguments)]
    fn exchange(&mut self, game: Game, league: String, tag: &str, coin: Option<CoinPrice>, host: &str, known: bool, again: bool) -> Option<Search> {
        let picked = self.view.lock().unwrap().pay.filter(|_| game == Game::Poe2);
        let ways = picked.map_or_else(|| payments(game, tag, coin.as_ref()), |pay| vec![vec![pay]]);
        let page = self.client.exchange_page(game, &league, tag, &ways[0]);
        if self.exchange_closed && !known {
            return Some(Search::Login { page });
        }
        // An old price is no reason to leave something out.
        let fair = coin.filter(|coin| coins::unix_time().saturating_sub(coin.time) < 24 * 60 * 60);
        for have in ways {
            let (league, tag) = (league.clone(), tag.to_owned());
            match self.ask(move |client| client.exchange(game, &league, &tag, &have))? {
                Ok(offers) => {
                    let (offers, hidden) = quotes::honest(offers, fair.as_ref());
                    if !offers.is_empty() || hidden.count > 0 {
                        return Some(Search::Offers { offers: best_offers(offers), hidden });
                    }
                }
                Err(trade::Error::Http { status: 401, .. }) => {
                    self.exchange_closed = true;
                    if known {
                        // The trade site has ended this session.
                        login::forget(host);
                    }
                    return Some(Search::Login { page });
                }
                Err(error) => return Some(failed(&error, (!again).then_some(true))),
            }
        }
        Some(Search::Offers { offers: vec![], hidden: LeftOut::default() })
    }

    /// None: given up, or there is nothing to search.
    fn try_search(&mut self, exchange: bool, again: bool) -> Option<()> {
        let (game, league, query, stackable) = {
            let view = self.view.lock().unwrap();
            let (game, filters) = (view.game?, view.filters.as_ref()?);
            let stackable = view.item.as_ref().is_some_and(|item| item.stack_size.is_some());
            (game, view.league.clone(), filters.query(), stackable)
        };
        let league = league.or_else(|| self.wait_for_league(game))?;
        if self.superseded() {
            return None;
        }
        let host = settings::with(|settings| settings.host());
        let session = login::session(host);
        let known = session.is_some();
        self.client.set_session(session);
        let started = Instant::now();
        self.update(|view| {
            // Goes on counting from when the item was read.
            if !matches!(view.search, Search::Running(_)) {
                view.search = Search::Running(started);
            }
        });
        // The league may be another one than at the last price check.
        self.refresh_rates();
        self.refresh_prices();
        if !self.settle() {
            return None;
        }

        let name = query.base_type.as_ref().filter(|_| exchange && stackable);
        let coin = if name.is_some() && game == Game::Poe2 { self.coin_price() } else { None };
        let tag = name.and_then(|name| coin.as_ref().map(|coin| coin.tag.as_str().into()).or_else(|| self.tag(game, name)));
        if let Some(tag) = tag {
            let search = self.exchange(game, league, &tag, coin, host, known, again)?;
            self.update(|view| view.finish(search));
            return Some(());
        }

        let page = self.client.search_page(game, &league, &query);
        let result = match self.ask(move |client| client.search(game, &league, &query))? {
            Ok(found) => {
                let total = found.total;
                self.ask(move |client| client.fetch(game, &found.id, &found.ids[..found.ids.len().min(10)]))?
                    .map(|listings| (total, listings))
            }
            Err(error) => Err(error),
        };
        if let Ok((_, listings)) = &result {
            self.refresh_values(listings);
        }
        self.update(|view| {
            view.finish(match result {
                Ok((total, listings)) => Search::Done { total, page, listings },
                Err(error) => failed(&error, (!again).then_some(exchange)),
            });
        });
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(ids: &[&str]) -> Option<String> {
        default_league(&ids.iter().map(|id| id.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn prefers_the_softcore_challenge_league() {
        assert_eq!(pick(&["Standard", "HC Covens", "Covens", "Hardcore"]).as_deref(), Some("Covens"));
        assert_eq!(pick(&["Standard", "Hardcore"]).as_deref(), Some("Standard"));
        assert_eq!(pick(&[]), None);
    }

    #[test]
    fn learns_how_long_a_search_takes() {
        let ago = |ms| Search::Running(Instant::now() - Duration::from_millis(ms));
        let mut view = View { search: ago(1000), ..Default::default() };
        view.finish(Search::Offers { offers: vec![], hidden: LeftOut::default() });
        let near = |view: &View, ms: f32| (view.usual.unwrap().as_secs_f32() * 1000.0 - ms).abs() < 50.0;
        assert!(near(&view, 1000.0));
        view.search = ago(2000);
        view.finish(Search::Offers { offers: vec![], hidden: LeftOut::default() });
        assert!(near(&view, 1300.0));
        // Neither a repeated search nor a failed one says anything about the next one.
        for (ms, end) in [(5, Search::Offers { offers: vec![], hidden: LeftOut::default() }), (9000, Search::Failed(String::new())), (9000, Search::Limited { until: Instant::now(), again: None })] {
            view.search = ago(ms);
            view.finish(end);
            assert!(near(&view, 1300.0));
        }
        let limited = failed(&trade::Error::RateLimited { wait: Duration::from_secs(8) }, Some(true));
        assert!(matches!(limited, Search::Limited { again: Some(true), .. }));
    }

    #[test]
    fn only_the_newest_price_check_runs() {
        let check = |game| Job::Platform(Event::PriceCheck { game, held: 0 });
        let mut jobs = VecDeque::from([
            check(Game::Poe1),
            Job::Search { exchange: true, again: false },
            Job::Platform(Event::GameChanged(Game::Poe1)),
            Job::Platform(Event::GameChanged(Game::Poe2)),
            check(Game::Poe2),
            Job::Platform(Event::Hidden),
            check(Game::Poe2),
            Job::Search { exchange: true, again: false },
        ]);
        drop_stale(&mut jobs);
        assert!(matches!(
            jobs.make_contiguous(),
            [
                Job::Platform(Event::GameChanged(Game::Poe2)),
                Job::Platform(Event::PriceCheck { .. })
            ]
        ));

        let mut jobs = VecDeque::from([Job::Search { exchange: true, again: false }, Job::Search { exchange: false, again: false }]);
        drop_stale(&mut jobs);
        assert!(matches!(jobs.make_contiguous(), [Job::Search { exchange: false, .. }]));
    }

    /// Also shows that no lock is taken twice.
    #[test]
    #[ignore = "one live request to poe.ninja"]
    fn live_prices() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/poe1/ko");
        let data = GameData::load(&folder).unwrap();
        let name = data.by_ref("ITEM", "Sacrifice at Dawn").unwrap().name.to_string();
        let text = format!("아이템 종류: 지도 조각\n아이템 희귀도: 일반\n{name}");
        let item = item::parse(&text, Game::Poe1, &data).unwrap();
        let worker = Worker {
            view: Shared::default(),
            ctx: Context::default(),
            client: client(),
            source: source(),
            rates: RateCache::default(),
            economy: EconomyCache::default(),
            coins: Default::default(),
            data: None,
            tags: None,
            exchange_closed: false,
            leagues: None,
            given_up: None,
            last_search: None,
            jobs: std::sync::mpsc::channel().1,
            pending: VecDeque::new(),
        };
        worker.refresh_prices();
        worker.update(|view| {
            (view.game, view.league) = (Some(Game::Poe1), Some("Standard".into()));
            view.wanted = quotes::wanted(&item, &[], &data);
        });
        worker.refresh_prices();
        let shown = || worker.view.lock().unwrap().prices.related.iter().filter(|related| related.chaos.is_some()).count();
        for _ in 0..200 {
            std::thread::sleep(Duration::from_millis(50));
            if shown() > 0 {
                break;
            }
        }
        // Most of these items have no price in Standard, so any will do.
        assert!(shown() > 0);
        // The next item uses the list that is already here, at once.
        worker.update(|view| view.prices = Prices::default());
        let start = Instant::now();
        worker.refresh_prices();
        println!("{} prices in {:?}", shown(), start.elapsed());
        assert!(shown() > 0);
        // Nothing is asked about a private league, and nothing old stays.
        worker.update(|view| view.league = Some("Mine (PL1)".into()));
        worker.refresh_prices();
        assert_eq!(shown(), 0);
    }

    #[test]
    fn lookups() {
        let open = |tool, game, english| page(tool, game, "Atziri's Foible", "item text", english);
        assert_eq!(open(Tool::Wiki, Game::Poe1, false), "https://www.poewiki.net/wiki/Atziri%27s_Foible");
        assert_eq!(open(Tool::Database, Game::Poe2, false), "https://poe2db.tw/kr/Atziris_Foible");
        assert_eq!(open(Tool::Craft, Game::Poe1, true), "https://craftofexile.com/?game=poe1&eimport=item%20text");
        assert_eq!(page(Tool::Craft, Game::Poe2, "", &"한".repeat(300), false), "https://craftofexile.com/?game=poe2");

        let tool = || Job::Platform(Event::Tool { game: Game::Poe1, tool: Tool::Wiki });
        let mut jobs = VecDeque::from([tool(), Job::Search { exchange: true, again: false }, tool()]);
        drop_stale(&mut jobs);
        assert_eq!(jobs.len(), 2);
    }

    #[test]
    fn listings_get_their_values_from_the_kept_prices() {
        let (_, jobs) = std::sync::mpsc::channel();
        let worker = Worker {
            view: Shared::default(),
            ctx: Context::default(),
            client: client(),
            source: source(),
            rates: RateCache::default(),
            economy: EconomyCache::default(),
            coins: Default::default(),
            data: None,
            tags: None,
            exchange_closed: false,
            leagues: None,
            given_up: None,
            last_search: None,
            jobs,
            pending: VecDeque::new(),
        };
        let list = format!(
            r#"{{"league":"Test","lists":{{"Currency":{{"time":{},"exalted":333.7,"chaos":18.66,"coins":{{"Orb of Chance":{{"tag":"chance","page":"","divine":0.086,"graph":[],"traded":900.0}}}}}}}}}}"#,
            coins::unix_time(),
        );
        *worker.coins.lock().unwrap().of("Test") = serde_json::from_str(&list).unwrap();
        let listing = |currency: &str| Listing {
            price: Some(trade::Price { amount: 3.0, currency: currency.into() }),
            account: String::new(),
            indexed: String::new(),
            item_level: None,
            stack: 1,
            name: None,
            type_line: None,
            mods: vec![],
            online: None,
            instant_buyout: true,
        };
        let listings = [listing("chance"), listing("exalted")];
        let shown = || worker.view.lock().unwrap().values.common_price(listings[0].price.as_ref().unwrap());
        worker.update(|view| (view.game, view.league) = (Some(Game::Poe2), Some("Test".into())));
        worker.refresh_values(&listings);
        assert!(shown().is_some_and(|(amount, currency)| (amount - 86.1).abs() < 0.1 && currency == "exalted"));
        // The prices of the kept list are fresh, so nobody was asked.
        assert!(!worker.coins.lock().unwrap().asking());
        // No values of another league or game.
        worker.update(|view| view.league = Some("Mine (PL1)".into()));
        worker.refresh_values(&listings);
        assert_eq!(shown(), None);
        worker.update(|view| (view.game, view.league) = (Some(Game::Poe1), Some("Standard".into())));
        worker.refresh_values(&listings);
        assert_eq!(shown(), None);
    }

    #[test]
    fn a_new_price_check_ends_the_last_one() {
        let (send, jobs) = std::sync::mpsc::channel();
        let mut worker = Worker {
            view: Shared::default(),
            ctx: Context::default(),
            client: client(),
            source: source(),
            rates: RateCache::default(),
            economy: EconomyCache::default(),
            coins: Default::default(),
            data: None,
            tags: None,
            exchange_closed: false,
            leagues: None,
            given_up: None,
            last_search: None,
            jobs,
            pending: VecDeque::new(),
        };
        assert_eq!(worker.ask(|_| 1), Some(1));
        // The first search starts at once, the next one waits a moment.
        let start = Instant::now();
        assert!(worker.settle() && start.elapsed() < SETTLE);
        assert!(worker.settle() && start.elapsed() >= SETTLE);
        let slow = |_: &Client| std::thread::sleep(Duration::from_secs(3));
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            _ = send.send(Job::Platform(Event::PriceCheck { game: Game::Poe2, held: 0 }));
        });
        let start = Instant::now();
        assert_eq!(worker.ask(slow), None);
        assert!(start.elapsed() < Duration::from_millis(1000));
        // Nothing more is asked for the old item, and the new one is next.
        assert!(!worker.settle());
        assert_eq!(worker.ask(|_| panic!("asked")), None::<()>);
        assert!(matches!(worker.next_job(), Some(Job::Platform(Event::PriceCheck { .. }))));
    }

    #[test]
    fn exchange_offers() {
        assert_eq!(payments(Game::Poe1, "divine", None), [["chaos"]]);
        assert_eq!(payments(Game::Poe1, "regal", None), [["divine", "chaos"]]);
        assert_eq!(payments(Game::Poe2, "regal", None), [["exalted"], ["divine"]]);
        assert_eq!(payments(Game::Poe2, "exalted", None), [["divine"], ["chaos"]]);
        let offer = |have: &str, amount| Offer {
            have_currency: have.into(),
            have_amount: amount,
            want_amount: 1.0,
            stock: 1,
            account: String::new(),
        };
        let offers = (0..12).map(|n| offer("divine", f64::from(n))).chain([offer("chaos", 5.0)]).collect();
        let kept = best_offers(offers);
        assert_eq!((kept.len(), kept[9].have_amount, kept[10].have_amount), (11, 9.0, 5.0));
    }

    /// Asks the real trade site, so only by hand.
    #[test]
    #[ignore]
    fn currency_needs_a_login_or_a_normal_search() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/poe2/ko");
        let (data, stats) = (GameData::load(&folder).unwrap(), StatData::load(&folder).unwrap());
        let text = std::fs::read_to_string(folder.join("../../../samples/ko/poe2/currency-divine-orb.txt")).unwrap();
        let item = item::parse(&text, Game::Poe2, &data).unwrap();
        let filters = Filters::new(&item, item::match_stats(&item, &stats));
        let mut worker = Worker {
            view: Shared::default(),
            ctx: Context::default(),
            client: client(),
            source: source(),
            rates: RateCache::default(),
            economy: EconomyCache::default(),
            coins: Default::default(),
            data: None,
            tags: None,
            exchange_closed: false,
            leagues: None,
            given_up: None,
            last_search: None,
            jobs: std::sync::mpsc::channel().1,
            pending: VecDeque::new(),
        };
        worker.update(|view| {
            (view.game, view.league) = (Some(Game::Poe2), Some("Conquerors of Wraeclast".into()));
            (view.item, view.filters) = (Some(item), Some(filters));
        });
        worker.search(true, false);
        println!("price: {:?}", worker.view.lock().unwrap().prices.coin);
        assert!(worker.view.lock().unwrap().prices.coin.as_ref().is_some_and(|coin| coin.exalted > 1.0));
        let answer = match &worker.view.lock().unwrap().search {
            Search::Login { page } => page.clone(),
            Search::Offers { offers, .. } => format!("open, {} offers", offers.len()),
            _ => panic!("no answer"),
        };
        println!("exchange: {answer}");
        // Hardly anybody sells it like that.
        worker.update(|view| view.filters.as_mut().unwrap().market.widen());
        worker.search(false, false);
        let view = worker.view.lock().unwrap();
        match &view.search {
            Search::Done { total, listings, page } => {
                println!("{total} found, {page}");
                listings.iter().for_each(|listing| println!("{:?} x{}", listing.price, listing.stack));
                assert!(!listings.is_empty());
            }
            _ => panic!("no answer"),
        }
    }
}
