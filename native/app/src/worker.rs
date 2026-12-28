//! The slow work: copying, parsing and searching. One thread, so requests never overlap.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use core_types::{Game, Lang};
use egui::Context;
use item::{GameData, ParsedItem, StatData};
use trade::{Client, Listing, Offer};

use crate::filters::Filters;
use crate::platform::{self, Event};

#[derive(Default)]
pub enum Search {
    #[default]
    Idle,
    Running,
    Done {
        total: u64,
        listings: Vec<Listing>,
    },
    /// Currency exchange offers, grouped by currency, the best price first.
    Offers(Vec<Offer>),
    Failed(String),
}

#[derive(Default)]
pub struct Timings {
    pub copied: Option<Duration>,
    pub shown: Option<Duration>,
    pub searched: Option<Duration>,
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
    pub timings: Timings,
    pub notice: Option<String>,
}

pub type Shared = Arc<Mutex<View>>;

pub enum Job {
    Platform(Event),
    /// Search again, for example after another league was picked.
    /// Currency goes to the exchange if `exchange` is set, otherwise to the item listings.
    Search { exchange: bool },
}

struct Worker {
    view: Shared,
    ctx: Context,
    client: Client,
    data: Option<(Game, GameData, StatData)>,
    /// Exchange tags by item name, fetched when the first stackable item is checked.
    tags: Option<HashMap<Box<str>, Box<str>>>,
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
                client: Client::new(trade::KAKAO, Lang::Ko).expect("cannot start the trade client"),
                data: None,
                tags: None,
                jobs,
                pending: VecDeque::new(),
            };
            while let Some(job) = worker.next_job() {
                match job {
                    Job::Platform(Event::GameChanged(game)) => worker.change_game(game),
                    Job::Platform(Event::PriceCheck { game, pressed_at }) => worker.price_check(game, pressed_at),
                    Job::Platform(Event::Hidden) => worker.update(|view| {
                        view.item = None;
                        view.filters = None;
                        view.search = Search::Idle;
                        view.revision += 1;
                    }),
                    Job::Search { exchange } => worker.search(Instant::now(), exchange),
                }
            }
        })
        .expect("cannot start the worker thread");
}

fn data_dir(game: Game) -> PathBuf {
    let root = std::env::var_os("UNAWAKENED_DATA").map(PathBuf::from).unwrap_or_else(|| {
        let exe = std::env::current_exe().unwrap_or_default();
        exe.parent().unwrap_or(&exe).join("data")
    });
    root.join(match game {
        Game::Poe1 => "poe1",
        Game::Poe2 => "poe2",
    })
    .join("ko")
}

/// The current challenge league comes before the permanent ones.
fn default_league(leagues: &[String]) -> Option<String> {
    let permanent = |id: &str| {
        id == "Standard" || id == "Hardcore" || id.starts_with("HC ") || id.contains("Ruthless") || id.starts_with("Hardcore ")
    };
    leagues.iter().find(|id| !permanent(id)).or(leagues.first()).cloned()
}

/// Drops queued work that later work makes pointless. Requests are scarce, so only the newest item is priced.
fn drop_stale(pending: &mut VecDeque<Job>) {
    let mut later_game = false;
    let mut later_item = false;
    let mut later_search = false;
    let mut kept = VecDeque::new();
    while let Some(job) = pending.pop_back() {
        let keep = match job {
            Job::Platform(Event::GameChanged(_)) => !std::mem::replace(&mut later_game, true),
            Job::Platform(Event::PriceCheck { .. } | Event::Hidden) => {
                !std::mem::replace(&mut later_item, true) && !later_game
            }
            Job::Search { .. } => !std::mem::replace(&mut later_search, true),
        };
        if keep {
            kept.push_front(job);
        }
    }
    // The button was pressed for the item that is about to be replaced.
    if later_item || later_game {
        kept.retain(|job| !matches!(job, Job::Search { .. }));
    }
    *pending = kept;
}

fn explain(error: &trade::Error) -> String {
    match error {
        trade::Error::RateLimited { wait } => {
            format!("요청 한도에 도달했습니다. {}초 뒤에 다시 시도하세요.", wait.as_secs_f32().ceil())
        }
        trade::Error::Http { status, message } => format!("거래소 오류 {status}: {message}"),
        trade::Error::Network(message) => format!("거래소에 연결하지 못했습니다: {message}"),
        trade::Error::Parse(message) => format!("거래소 응답을 읽지 못했습니다: {message}"),
    }
}

/// What the exchange is asked to be paid in, in the order shown.
fn payments(game: Game, tag: &str) -> Vec<&'static str> {
    let all: &[&str] = match game {
        Game::Poe1 => &["divine", "chaos"],
        Game::Poe2 => &["divine", "exalted", "chaos"],
    };
    all.iter().copied().filter(|have| *have != tag).collect()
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
        !self.pending.is_empty()
    }

    fn update(&self, change: impl FnOnce(&mut View)) {
        change(&mut self.view.lock().unwrap());
        self.ctx.request_repaint();
    }

    fn change_game(&mut self, game: Game) {
        // Free the other game's data before loading, so both are never in memory.
        self.data = None;
        self.tags = None;
        self.update(|view| {
            *view = View { game: Some(game), revision: view.revision + 1, ..Default::default() };
        });
        let dir = data_dir(game);
        match GameData::load(&dir).and_then(|data| Ok((game, data, StatData::load(&dir)?))) {
            Ok(data) => self.data = Some(data),
            Err(error) => {
                self.update(|view| view.notice = Some(format!("데이터를 읽지 못했습니다: {} ({error})", dir.display())));
                return;
            }
        }
        self.load_leagues(game);
    }

    fn load_leagues(&mut self, game: Game) {
        match self.client.leagues(game) {
            Ok(leagues) => {
                let leagues: Vec<String> = leagues.into_iter().map(|league| league.id).collect();
                self.update(|view| {
                    view.league = default_league(&leagues);
                    view.leagues = leagues;
                });
            }
            Err(error) => self.update(|view| view.notice = Some(format!("리그 목록을 받지 못했습니다: {}", explain(&error)))),
        }
    }

    fn price_check(&mut self, game: Game, pressed_at: Instant) {
        if self.data.as_ref().is_none_or(|(loaded, ..)| *loaded != game) {
            return;
        }
        let Some(text) = crate::clipboard::copy_item() else { return };
        let copied = pressed_at.elapsed();
        let Some((_, data, stats)) = &self.data else { return };
        let parsed = item::parse(&text, game, data).map(|item| {
            let filters = Filters::new(&item, item::match_stats(&item, stats));
            (item, filters)
        });
        let search = parsed.as_ref().is_ok_and(|(_, filters)| filters.auto_search());
        self.update(|view| {
            view.timings = Timings { copied: Some(copied), ..Default::default() };
            view.revision += 1;
            view.search = if search { Search::Running } else { Search::Idle };
            match parsed {
                Ok((item, filters)) => {
                    view.item = Some(item);
                    view.filters = Some(filters);
                    view.notice = None;
                }
                Err(error) => {
                    view.item = None;
                    view.filters = None;
                    view.notice = Some(format!("아이템을 해석하지 못했습니다: {error:?}"));
                }
            }
        });
        platform::show_overlay();
        self.update(|view| view.timings.shown = Some(pressed_at.elapsed()));
        if search {
            self.search(pressed_at, true);
        }
    }

    /// The exchange tag of a currency. Any failure means the normal search is used for this item.
    fn tag(&mut self, game: Game, name: &str) -> Option<Box<str>> {
        if self.tags.is_none() {
            let items = self.client.static_items(game).ok()?;
            self.tags = Some(items.into_iter().map(|item| (item.text.into(), item.id.into())).collect());
        }
        self.tags.as_ref()?.get(name).cloned()
    }

    fn search(&mut self, started: Instant, exchange: bool) {
        let (game, league, query, stackable) = {
            let view = self.view.lock().unwrap();
            let (Some(game), Some(filters)) = (view.game, &view.filters) else { return };
            let stackable = view.item.as_ref().is_some_and(|item| item.stack_size.is_some());
            (game, view.league.clone(), filters.query(), stackable)
        };
        let league = match league {
            Some(league) => league,
            // The first attempt may have failed while offline.
            None => {
                self.load_leagues(game);
                match self.view.lock().unwrap().league.clone() {
                    Some(league) => league,
                    None => {
                        self.update(|view| view.search = Search::Idle);
                        return;
                    }
                }
            }
        };
        if self.superseded() {
            self.update(|view| view.search = Search::Idle);
            return;
        }
        self.update(|view| view.search = Search::Running);

        let tag = query.base_type.as_ref().filter(|_| exchange && stackable).and_then(|name| self.tag(game, name));
        if let Some(tag) = tag {
            let search = if self.superseded() {
                Search::Idle
            } else {
                match self.client.exchange(game, &league, &tag, &payments(game, &tag)) {
                    Ok(offers) => Search::Offers(best_offers(offers)),
                    Err(error) => Search::Failed(explain(&error)),
                }
            };
            self.update(|view| {
                view.timings.searched = Some(started.elapsed());
                view.search = search;
            });
            return;
        }

        let result = match self.client.search(game, &league, &query) {
            Ok(_) if self.superseded() => {
                self.update(|view| view.search = Search::Idle);
                return;
            }
            Ok(found) => self
                .client
                .fetch(game, &found.id, &found.ids[..found.ids.len().min(10)])
                .map(|listings| (found.total, listings)),
            Err(error) => Err(error),
        };
        self.update(|view| {
            view.timings.searched = Some(started.elapsed());
            view.search = match result {
                Ok((total, listings)) => Search::Done { total, listings },
                Err(error) => Search::Failed(explain(&error)),
            };
        });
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
    fn only_the_newest_price_check_runs() {
        let check = |game| Job::Platform(Event::PriceCheck { game, pressed_at: Instant::now() });
        let mut jobs = VecDeque::from([
            check(Game::Poe1),
            Job::Search { exchange: true },
            Job::Platform(Event::GameChanged(Game::Poe1)),
            Job::Platform(Event::GameChanged(Game::Poe2)),
            check(Game::Poe2),
            Job::Platform(Event::Hidden),
            check(Game::Poe2),
            Job::Search { exchange: true },
        ]);
        drop_stale(&mut jobs);
        assert!(matches!(
            jobs.make_contiguous(),
            [
                Job::Platform(Event::GameChanged(Game::Poe2)),
                Job::Platform(Event::PriceCheck { .. })
            ]
        ));

        let mut jobs = VecDeque::from([Job::Search { exchange: true }, Job::Search { exchange: false }]);
        drop_stale(&mut jobs);
        assert!(matches!(jobs.make_contiguous(), [Job::Search { exchange: false }]));
    }

    #[test]
    fn exchange_offers() {
        assert_eq!(payments(Game::Poe1, "divine"), ["chaos"]);
        assert_eq!(payments(Game::Poe2, "regal"), ["divine", "exalted", "chaos"]);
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
}
