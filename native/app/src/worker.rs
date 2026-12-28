//! The slow work: copying, parsing and searching. One thread, so requests never overlap.

use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use core_types::{Game, Lang};
use eframe::egui::Context;
use item::{GameData, ParsedItem, Rarity};
use trade::{Client, Listing, Query};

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
    pub search: Search,
    pub timings: Timings,
    pub notice: Option<String>,
}

pub type Shared = Arc<Mutex<View>>;

pub enum Job {
    Platform(Event),
    /// Search again, for example after another league was picked.
    Search,
}

struct Worker {
    view: Shared,
    ctx: Context,
    client: Client,
    data: Option<(Game, GameData)>,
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
            };
            for job in jobs {
                match job {
                    Job::Platform(Event::GameChanged(game)) => worker.change_game(game),
                    Job::Platform(Event::PriceCheck { game, pressed_at }) => worker.price_check(game, pressed_at),
                    Job::Platform(Event::Hidden) => worker.update(|view| {
                        view.item = None;
                        view.search = Search::Idle;
                    }),
                    Job::Search => worker.search(Instant::now()),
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

fn query_for(item: &ParsedItem) -> Query {
    let unique = item.rarity == Some(Rarity::Unique) && !item.unidentified;
    Query {
        name: unique.then(|| item.name.clone()),
        base_type: Some(item.base_type.clone()).filter(|base| !base.is_empty()),
        discriminator: item.trade_disc.clone(),
        online_only: true,
    }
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

impl Worker {
    fn update(&self, change: impl FnOnce(&mut View)) {
        change(&mut self.view.lock().unwrap());
        self.ctx.request_repaint();
    }

    fn change_game(&mut self, game: Game) {
        // Free the other game's data before loading, so both are never in memory.
        self.data = None;
        self.update(|view| {
            *view = View { game: Some(game), ..Default::default() };
        });
        match GameData::load(&data_dir(game)) {
            Ok(data) => self.data = Some((game, data)),
            Err(error) => {
                let path = data_dir(game);
                self.update(|view| view.notice = Some(format!("데이터를 읽지 못했습니다: {} ({error})", path.display())));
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
        if self.data.as_ref().is_none_or(|(loaded, _)| *loaded != game) {
            return;
        }
        let Some(text) = crate::clipboard::copy_item() else { return };
        let copied = pressed_at.elapsed();
        let Some((_, data)) = &self.data else { return };
        let parsed = item::parse(&text, game, data);
        let ok = parsed.is_ok();
        self.update(|view| {
            view.timings = Timings { copied: Some(copied), ..Default::default() };
            match parsed {
                Ok(item) => {
                    view.item = Some(item);
                    view.notice = None;
                    view.search = Search::Running;
                }
                Err(error) => {
                    view.item = None;
                    view.search = Search::Idle;
                    view.notice = Some(format!("아이템을 해석하지 못했습니다: {error:?}"));
                }
            }
        });
        platform::show_overlay();
        self.update(|view| view.timings.shown = Some(pressed_at.elapsed()));
        if ok {
            self.search(pressed_at);
        }
    }

    fn search(&mut self, started: Instant) {
        let (game, league, query) = {
            let view = self.view.lock().unwrap();
            let (Some(game), Some(item)) = (view.game, &view.item) else { return };
            (game, view.league.clone(), query_for(item))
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
        self.update(|view| view.search = Search::Running);

        let result = self.client.search(game, &league, &query).and_then(|found| {
            let first = &found.ids[..found.ids.len().min(10)];
            let listings =
                if first.is_empty() { Vec::new() } else { self.client.fetch(game, &found.id, first)? };
            Ok((found.total, listings))
        });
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
    use super::default_league;

    fn pick(ids: &[&str]) -> Option<String> {
        default_league(&ids.iter().map(|id| id.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn prefers_the_softcore_challenge_league() {
        assert_eq!(pick(&["Standard", "HC Covens", "Covens", "Hardcore"]).as_deref(), Some("Covens"));
        assert_eq!(pick(&["Standard", "Hardcore"]).as_deref(), Some("Standard"));
        assert_eq!(pick(&[]), None);
    }
}
