//! Shows what the rune combinations of a PoE2 expedition are worth, beside the list in the game.
//!
//! Has a thread of its own, so that no search holds it up. The prices are fetched in advance: the only
//! work after the key is to look at the screen.

use std::sync::OnceLock;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use core_types::Game;
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::coins::{self, unix_time};
use crate::combinations::{self, AREA, Picture, Reader, Row, Seen};
use crate::gems;
use crate::platform::{self, Labels};
use crate::runes::{self, About, Rating, Why};
use crate::settings::{self, t};
use crate::ui::tags::{Brush, Line, Tag, Tags};
use crate::worker;

/// The lists of poe.ninja that have rewards.
const KINDS: [&str; 6] = ["Runes", "Verisium", "Currency", "Expedition", "UncutGems", "Ritual"];
const AGE: u64 = 10 * 60;
/// Without an answer for this long, the user should know.
const LATE: u64 = 90 * 60;
/// How often to look whether the list is still there, while the prices are on the screen.
const LOOK: Duration = Duration::from_millis(300);
/// How often, and how many times, to read a list again that has lines nobody could read.
const AGAIN: (Duration, u32) = (Duration::from_millis(900), 5);
/// How long, and how many times, to wait until a list that changed stays the same.
const SETTLE: (Duration, u32) = (Duration::from_millis(60), 4);
/// How often to look at the mouse meanwhile. A click is longer than that.
const MOUSE: Duration = Duration::from_millis(30);
/// The book that has the list: left, top, right and bottom, like `AREA`.
const BOOK: [f32; 4] = [0.0, 40.0, 780.0, 1030.0];
/// How often to think about new prices.
const REST: Duration = Duration::from_secs(20);

pub enum Message {
    /// The key, with the game in front.
    Press(Game),
    /// Another window is in front now.
    Left,
}

static MESSAGES: OnceLock<Sender<Message>> = OnceLock::new();

pub fn send(message: Message) {
    if let Some(messages) = MESSAGES.get() {
        let _ = messages.send(message);
    }
}

pub fn spawn(view: worker::Shared, prices: coins::Shared) {
    let (sender, messages) = mpsc::channel();
    if MESSAGES.set(sender).is_err() {
        return;
    }
    let work = move || {
        let mut work = Work { view, prices, gems: Default::default(), reader: None, brush: None, shown: None };
        let (mut looked, mut was_down) = (Instant::now(), true);
        loop {
            match messages.recv_timeout(if work.shown.is_some() { MOUSE } else { REST }) {
                Err(RecvTimeoutError::Timeout) if work.shown.is_some() => {
                    let down = platform::game_pressed();
                    // The game gets the click as well.
                    if down.is_some_and(|at| !was_down && work.beside_book(at)) {
                        work.hide();
                    }
                    was_down = down.is_some();
                    if looked.elapsed() < LOOK {
                        continue;
                    }
                    work.look();
                    looked = Instant::now();
                }
                Ok(Message::Press(_)) if work.shown.is_some() => work.hide(),
                Ok(Message::Press(Game::Poe2)) => {
                    work.open();
                    // A button that is held since before is no click.
                    (looked, was_down) = (Instant::now(), true);
                }
                Ok(Message::Press(Game::Poe1)) => platform::say(t("룬형태 조합은 PoE2에만 있습니다.", "Only PoE2 has rune combinations.")),
                Ok(Message::Left) => work.hide(),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            work.keep_fresh();
        }
    };
    std::thread::Builder::new().name("expedition".into()).spawn(work).expect("cannot start the expedition thread");
}

struct Shown {
    game: RECT,
    seen: Seen,
    rows: Vec<Row>,
    /// When it was read, and how often that was tried while it stayed the same.
    read: (Instant, u32),
    /// What is on the screen now.
    tags: Option<Tags>,
}

struct Work {
    view: worker::Shared,
    prices: coins::Shared,
    gems: gems::Shared,
    /// Both are made when they are needed first.
    reader: Option<Reader>,
    brush: Option<Brush>,
    shown: Option<Shown>,
}

impl Work {
    fn open(&mut self) {
        match self.read() {
            Ok(shown) => {
                self.shown = Some(shown);
                self.draw();
            }
            Err(problem) => platform::say(problem),
        }
    }

    fn hide(&mut self) {
        if self.shown.take().is_some() {
            self.gems.lock().unwrap().forget_wanted();
            platform::show_labels(None);
        }
    }

    fn beside_book(&self, at: POINT) -> bool {
        self.shown.as_ref().is_some_and(|shown| beside_book(shown.game, shown.seen.picture.scale, at))
    }

    fn read(&mut self) -> Result<Shown, &'static str> {
        let missing = t("열려 있는 룬형태 조합이 없습니다.", "No rune combinations are open.");
        let game = platform::game_area().ok_or(missing)?;
        let english = settings::with(|settings| settings.english);
        let reader = match self.reader.take() {
            Some(reader) if reader.english() == english => self.reader.insert(reader),
            _ => self.reader.insert(Reader::new(english)),
        };
        let scale = combinations::scale(game.bottom - game.top);
        let picture = look_at(game, area(scale), scale).ok_or(t("게임 화면을 읽지 못했습니다.", "Cannot see the game."))?;
        let rows = reader.read(&picture);
        if rows.iter().all(|row| row.reward.is_none()) {
            return Err(missing);
        }
        Ok(Shown { game, seen: Seen::new(picture), rows, read: (Instant::now(), 1), tags: None })
    }

    /// Follows the list: it can be closed, scrolled, or show other combinations. A box that the game shows over
    /// it is no change.
    fn look(&mut self) {
        let (Some(shown), Some(reader)) = (&mut self.shown, &self.reader) else { return };
        let (game, scale) = (shown.game, shown.seen.picture.scale);
        let see = || look_at(game, area(scale), scale).filter(|_| platform::game_area() == Some(game));
        let Some(mut now) = see() else { return self.read_again() };
        let mut added = shown.seen.add(&now);
        for _ in 0..SETTLE.1 {
            if added.is_some() || !now.has_list() {
                break;
            }
            // Something may be appearing just now.
            std::thread::sleep(SETTLE.0);
            let Some(next) = see() else { break };
            added = shown.seen.add(&next);
            if Seen::new(std::mem::replace(&mut now, next)).add(&now).is_some() {
                break;
            }
        }
        let known = |rows: &[Row]| rows.iter().filter(|row| row.reward.is_some()).count();
        let (time, times) = shown.read;
        match added {
            None => return self.read_again(),
            Some(true) => {
                let rows = reader.read(&shown.seen.picture);
                if known(&rows) >= known(&shown.rows) {
                    shown.rows = rows;
                }
            }
            // It may have been read while the list was still appearing.
            Some(false) if known(&shown.rows) < shown.rows.len() && times < AGAIN.1 && time.elapsed() >= AGAIN.0 => {
                let rows = reader.read(&now);
                if known(&rows) > known(&shown.rows) {
                    (shown.seen, shown.rows) = (Seen::new(now), rows);
                }
                shown.read = (Instant::now(), times + 1);
            }
            Some(false) => {}
        }
        self.draw();
    }

    fn read_again(&mut self) {
        match self.read() {
            Ok(new) => {
                let tags = self.shown.take().and_then(|shown| shown.tags);
                self.shown = Some(Shown { tags, ..new });
                self.draw();
            }
            Err(_) => self.hide(),
        }
    }

    fn draw(&mut self) {
        let Some(shown) = &mut self.shown else { return };
        let league = self.view.lock().unwrap().public_league().filter(|(game, _)| *game == Game::Poe2).map(|(_, league)| league);
        let mut prices = self.prices.lock().unwrap();
        let mut gems = self.gems.lock().unwrap();
        let (mut time, mut gem_time, mut waiting) = (None::<u64>, None::<u64>, false);
        let oldest = |all: &mut Option<u64>, time: u64| *all = Some(all.map_or(time, |known| known.min(time)));
        let host = settings::with(|settings| settings.host());
        let worth: Vec<Worth> = match &league {
            None => vec![Worth::Nothing; shown.rows.len()],
            Some(league) => {
                let failed = prices.failed();
                let known = prices.of(league);
                waiting = !failed && !known.older(&KINDS, 0, u64::MAX).is_empty();
                let worth = |row: &Row| {
                    let Some(reward) = &row.reward else { return Worth::Unread };
                    if let Some(gem) = &reward.gem {
                        let price = gems.price(host, league, gem);
                        // Without the rates of the currencies nobody can say what it costs.
                        let (Some(price), Some(exalted)) = (price, known.worth("exalted")) else {
                            return if failed { Worth::Nothing } else { Worth::Waiting };
                        };
                        oldest(&mut gem_time, price.time);
                        return match price.divine {
                            Some(divine) => Worth::Price { divine, exalted: divine / exalted, count: 1, doubtful: price.doubtful() },
                            None if price.unsold() => Worth::Unsold,
                            None => Worth::Nothing,
                        };
                    }
                    let Some(price) = known.price(&reward.name) else { return if waiting { Worth::Waiting } else { Worth::Nothing } };
                    oldest(&mut time, price.time);
                    let count = f64::from(reward.count);
                    Worth::Price { divine: price.divine * count, exalted: price.exalted * count, count: reward.count, doubtful: price.doubtful() }
                };
                shown.rows.iter().map(worth).collect()
            }
        };
        let problem = gems.failed().filter(|_| worth.contains(&Worth::Waiting)).map(|reason| format!("{} ({reason})", t("젬 시세 실패", "no gem prices")));
        drop((prices, gems));
        if let Some(league) = &league && !waiting {
            let gems = shown.rows.iter().filter_map(|row| row.reward.as_ref()?.gem.as_ref());
            let others = self.reader.iter().flat_map(Reader::gems);
            gems::look_up(&self.gems, &self.prices, league, gems, others);
        }
        let old = |time: Option<u64>| time.map(|time| unix_time().saturating_sub(time));
        let (age, gem_age) = (old(time), old(gem_time));
        let head = match &league {
            None => t("이 리그는 시세가 없습니다", "no prices for this league").to_owned(),
            _ if problem.is_some() => problem.clone().unwrap_or_default(),
            _ if age.is_some() || gem_age.is_some() => head(age, gem_age, local_minutes()),
            _ if waiting || worth.contains(&Worth::Waiting) => t("시세 받는 중…", "getting prices…").to_owned(),
            _ => t("시세를 받지 못했습니다", "no prices").to_owned(),
        };
        let scale = shown.seen.picture.scale;
        let top = (AREA[1] * scale).round();
        let (lines, advice) = lines(&shown.rows, &worth, top, !waiting);
        let tags = Tags { scale, lines, head, advice, late: problem.is_some() || age.is_some_and(|age| age > LATE) };
        if shown.tags.as_ref() == Some(&tags) {
            return;
        }
        let drawn = self.brush.get_or_insert_with(Brush::new).draw(&tags);
        platform::show_labels(Some(Labels {
            pixels: drawn.pixels,
            width: drawn.size[0] as i32,
            height: drawn.size[1] as i32,
            x: shown.game.left + drawn.corner[0],
            y: shown.game.top + drawn.corner[1],
            parts: drawn.parts,
        }));
        shown.tags = Some(tags);
    }

    /// Asks poe.ninja every ten minutes, but only for somebody who plays PoE2 and has the key.
    fn keep_fresh(&self) {
        if settings::with(|settings| settings.runes_key.is_none()) || platform::game_area().is_none() {
            return;
        }
        let Some((Game::Poe2, league)) = self.view.lock().unwrap().public_league() else { return };
        let mut prices = self.prices.lock().unwrap();
        let kinds = prices.of(&league).older(&KINDS, unix_time(), AGE);
        coins::fetch(&self.prices, prices, league, kinds, |_| false);
    }
}

fn beside_book(game: RECT, scale: f32, at: POINT) -> bool {
    let [left, top, right, bottom] = BOOK.map(|side| (side * scale) as i32);
    !(left..right).contains(&(at.x - game.left)) || !(top..bottom).contains(&(at.y - game.top))
}

#[derive(Clone, Debug, PartialEq)]
enum Worth {
    /// All of them together.
    Price { divine: f64, exalted: f64, count: u32, doubtful: bool },
    Nothing,
    /// It can be traded, but nobody does.
    Unsold,
    Waiting,
    Unread,
}

fn tags(worth: &[Worth]) -> Vec<Tag> {
    let sure = |worth: &Worth| match worth {
        Worth::Price { divine, doubtful: false, .. } => Some(*divine),
        _ => None,
    };
    let priced = worth.iter().filter(|worth| matches!(worth, Worth::Price { .. })).count();
    let most = worth.iter().filter_map(sure).fold(0.0, f64::max);
    worth
        .iter()
        .map(|one| match one {
            Worth::Price { divine, exalted, count, doubtful } => {
                let (amount, currency) = if *divine >= 1.0 { (*divine, "divine") } else { (*exalted, "exalted") };
                Tag::Price { amount, currency, count: *count, doubtful: *doubtful, best: priced > 1 && sure(one) == Some(most) }
            }
            Worth::Nothing => Tag::Unpriced,
            Worth::Unsold => Tag::Unsold,
            Worth::Waiting => Tag::Waiting,
            Worth::Unread => Tag::Unread,
        })
        .collect()
}

/// What to write beside each line, and above them which one to choose. `top`: where the picture with the
/// rows starts. `advise`: the prices are known as far as they ever will be.
fn lines(rows: &[Row], worth: &[Worth], top: f32, advise: bool) -> (Vec<Line>, Vec<String>) {
    let english = settings::with(|settings| settings.english);
    let mut about: Vec<Option<About>> = rows.iter().map(|row| runes::about(row.carried?, english)).collect();
    // The rune that was there from the start is in every line, so it makes no difference.
    let same = about.first().cloned().flatten().filter(|first| about.len() > 1 && about.iter().all(|about| about.as_ref() == Some(first)));
    // A doubtful price is better than none, if there are no others.
    let guess = !worth.iter().any(|worth| matches!(worth, Worth::Price { doubtful: false, .. }));
    let price = |worth: &Worth| match worth {
        Worth::Price { divine, doubtful, .. } if guess || !doubtful => Some(*divine),
        _ => None,
    };
    let rating = |about: &About| if same.is_some() { Rating::Plain } else { about.rating };
    let known: Vec<_> = worth.iter().zip(&about).map(|(worth, about)| (price(worth), about.as_ref().map(rating))).collect();
    if same.is_some() {
        about.fill(None);
    }
    let choice = runes::advise(&known).filter(|_| advise);
    let title = |index: usize| rows[index].reward.as_ref().map_or("?", |reward| reward.title.as_str());
    let name = |index: usize| about[index].as_ref().map_or("", |about| about.name.as_str());
    let text = choice.map(|(index, why)| {
        let (title, rune) = (title(index), name(index));
        let doubt = if guess && why != Why::Rune { t(" (시세 불확실)", " (doubtful prices)") } else { "" };
        let why = match (why, &same) {
            (_, Some(same)) => t("어느 줄이든 #이 이어지니 비싼 보상이 낫습니다", "all carry on the #, so the reward decides").replace('#', &same.name),
            (Why::Reward, _) => t("보상이 1 신성한 오브 이상입니다", "worth a divine orb or more").to_owned(),
            (Why::Rune, _) => t("#이 이후 유적에도 이어집니다", "the # is carried on").replace('#', rune),
            (Why::Price, _) => t("이어 갈 만한 룬이 없어 보상이 낫습니다", "no rune is worth carrying on").to_owned(),
        };
        format!("{}: {title} — {why}{doubt}", t("추천", "Choose"))
    });
    let text = text.or_else(|| Some(t("어느 줄이든 #이 이어집니다", "All carry on the #").replace('#', &same.as_ref()?.name)));
    // Nobody can see here which runes are carried on already, and the same one again does nothing.
    let other = choice.filter(|(_, why)| *why == Why::Rune).map(|(index, _)| {
        let rune = name(index);
        let without: Vec<_> = known.iter().enumerate().map(|(line, (worth, rating))| (*worth, if name(line) == rune { rating.map(|_| Rating::Plain) } else { *rating })).collect();
        let text = match runes::advise(&without) {
            None => t("#은 중복 안 됨", "# does not stack").to_owned(),
            Some((other, _)) if other == index => t("#은 중복 안 됨 · 이미 있어도 이 줄이 낫습니다", "# does not stack · this line is still the best").to_owned(),
            Some((other, Why::Rune)) => format!("{} → {} ({})", t("#은 중복 안 됨 · 이미 있으면", "# does not stack · if you have it"), title(other), name(other)),
            // At the end there is nothing to carry it on to.
            Some((other, _)) => format!("{} → {}", t("#은 중복 안 됨 · 이미 있거나 마지막 유적이면", "# does not stack · if you have it, or at the last remnant"), title(other)),
        };
        text.replace('#', rune)
    });
    let text = text.into_iter().chain(other).collect();
    let lines = rows.iter().zip(tags(worth)).zip(about).enumerate().map(|(index, ((row, tag), rune))| {
        let advice = choice.filter(|(chosen, _)| *chosen == index).map(|(_, why)| match why {
            Why::Rune => t("추천", "choose"),
            Why::Reward | Why::Price => t("보상 추천", "take the reward"),
        });
        Line { middle: top + (row.lines.start + row.lines.end) as f32 / 2.0, tag, rune, advice }
    });
    (lines.collect(), text)
}

/// Minutes since midnight.
fn local_minutes() -> u64 {
    let now = unsafe { GetLocalTime() };
    u64::from(now.wHour) * 60 + u64::from(now.wMinute)
}

/// When the prices were fetched, in seconds ago. Those of gems are kept longer.
fn head(age: Option<u64>, gems: Option<u64>, now: u64) -> String {
    let clock = |age: u64| {
        let day = 24 * 60;
        let at = (now + day - age / 60 % day) % day;
        format!("{:02}:{:02}", at / 60, at % 60)
    };
    let korean = t("ko", "en") == "ko";
    let (Some(age), None) = (age.or(gems), gems.filter(|_| age.is_some())) else {
        let gems = clock(gems.unwrap_or_default());
        return format!("{} · {} {gems}", head(age, None, now), t("젬", "gems"));
    };
    let (minutes, clock) = (age / 60, clock(age));
    match (minutes, korean) {
        (0, true) => format!("{clock} 시세 · 방금"),
        (0, false) => format!("{clock} · just now"),
        (1..60, true) => format!("{clock} 시세 · {minutes}분 전"),
        (1..60, false) => format!("{clock} · {minutes} min ago"),
        (_, true) => format!("{clock} 시세 · {}시간 전", minutes / 60),
        (_, false) => format!("{clock} · {} h ago", minutes / 60),
    }
}

/// `AREA` in pixels of the game.
fn area(scale: f32) -> [i32; 4] {
    AREA.map(|side| (side * scale).round() as i32)
}

/// What the screen shows at `part` of the game window: left, top, right and bottom.
fn look_at(game: RECT, part: [i32; 4], scale: f32) -> Option<Picture> {
    let [left, top, right, bottom] = part;
    let (width, height) = (right.min(game.right - game.left) - left, bottom.min(game.bottom - game.top) - top);
    if width <= 0 || height <= 0 {
        return None;
    }
    let mut pixels = vec![0u32; (width * height) as usize];
    let mut info = crate::window::picture_info(width, height);
    let lines = unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let before = SelectObject(memory, bitmap.into());
        let copied = BitBlt(memory, 0, 0, width, height, Some(screen), game.left + left, game.top + top, SRCCOPY);
        #[cfg(debug_assertions)]
        let copied = copied.or_else(|error| if platform::print_game(memory, [left, top]) { Ok(()) } else { Err(error) });
        SelectObject(memory, before);
        let lines = match copied {
            Ok(()) => GetDIBits(memory, bitmap, 0, height as u32, Some(pixels.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS),
            Err(_) => 0,
        };
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        lines
    };
    (lines == height).then_some(Picture { pixels, width: width as usize, height: height as usize, scale })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_the_best_reward() {
        let price = |divine: f64, doubtful| Worth::Price { divine, exalted: divine * 300.0, count: 1, doubtful };
        let best = |worth: &[Worth]| tags(worth).iter().map(|tag| matches!(tag, Tag::Price { best: true, .. })).collect::<Vec<_>>();
        assert_eq!(best(&[price(0.1, false), price(1.2, false), price(9.0, true), Worth::Nothing]), [false, true, false, false]);
        // Nothing to compare it with.
        assert_eq!(best(&[price(0.1, false), Worth::Nothing, Worth::Unread]), [false; 3]);
        assert_eq!(best(&[price(5.0, true), price(4.0, true)]), [false; 2]);
        let shown = tags(&[price(0.1, false), price(1.2, false), Worth::Waiting]);
        assert!(matches!(shown[0], Tag::Price { currency: "exalted", amount, .. } if (amount - 30.0).abs() < 1e-9));
        assert!(matches!(shown[1], Tag::Price { currency: "divine", .. }));
        assert_eq!(shown[2], Tag::Waiting);
    }

    #[test]
    fn says_what_to_choose_instead_of_the_same_rune() {
        // Opulent, Power, Moon
        let (best, good, plain) = (Some(20), Some(32), Some(18));
        let advice = |list: &[(&str, f64, Option<usize>)]| {
            let rows: Vec<Row> = list.iter().map(|(title, _, carried)| {
                let reward = combinations::Reward { name: title.to_string(), title: title.to_string(), count: 1, gem: None };
                Row { lines: 0..50, reward: Some(reward), carried: *carried }
            }).collect();
            let worth: Vec<Worth> = list.iter().map(|(_, divine, _)| Worth::Price { divine: *divine, exalted: divine * 300.0, count: 1, doubtful: false }).collect();
            lines(&rows, &worth, 0.0, true).1
        };
        let second = |list: &[(&str, f64, Option<usize>)]| advice(list).into_iter().nth(1);
        assert_eq!(second(&[("A", 0.1, best), ("B", 0.2, good), ("C", 0.9, plain)]).unwrap(), "풍요 룬은 중복 안 됨 · 이미 있으면 → B (권능 룬)");
        // Another line with the same rune is no way out.
        assert_eq!(second(&[("A", 0.1, best), ("B", 0.05, best), ("C", 0.9, None)]).unwrap(), "풍요 룬은 중복 안 됨 · 이미 있거나 마지막 유적이면 → C");
        assert_eq!(second(&[("A", 0.5, best), ("B", 0.05, plain)]).unwrap(), "풍요 룬은 중복 안 됨 · 이미 있어도 이 줄이 낫습니다");
        // The reward was the reason, or there is nothing to choose.
        assert_eq!(advice(&[("A", 0.1, best), ("B", 1.5, plain)]).len(), 1);
        assert_eq!(advice(&[("A", 0.1, plain), ("B", 0.5, plain)]).len(), 1);
        assert!(advice(&[("A", 0.1, None), ("B", 1.5, None)]).is_empty());
    }

    #[test]
    fn the_same_rune_in_every_line_is_said_once() {
        let row = |title: &str, carried| {
            let reward = combinations::Reward { name: title.into(), title: title.into(), count: 1, gem: None };
            Row { lines: 0..50, reward: Some(reward), carried }
        };
        let price = |divine: f64, doubtful| Worth::Price { divine, exalted: divine * 300.0, count: 1, doubtful };
        // Toxic, Opulent
        let (toxic, best) = (Some(9), Some(20));
        let rows = [row("A", toxic), row("B", toxic), row("C", toxic)];
        let (shown, advice) = lines(&rows, &[price(0.004, true), price(0.02, true), Worth::Nothing], 0.0, true);
        assert_eq!(advice, ["추천: B — 어느 줄이든 맹독성 룬이 이어지니 비싼 보상이 낫습니다 (시세 불확실)"]);
        assert!(shown.iter().all(|line| line.rune.is_none()));
        assert_eq!(shown.iter().map(|line| line.advice).collect::<Vec<_>>(), [None, Some("보상 추천"), None]);
        // A price that is certain is better than a higher one that is not.
        assert_eq!(lines(&rows, &[price(0.004, false), price(0.02, true), Worth::Nothing], 0.0, true).1, ["추천: A — 어느 줄이든 맹독성 룬이 이어지니 비싼 보상이 낫습니다"]);
        assert_eq!(lines(&rows, &[Worth::Nothing, Worth::Nothing, Worth::Unread], 0.0, true).1, ["어느 줄이든 맹독성 룬이 이어집니다"]);
        // Even the best rune is no reason to take one of them.
        let rows = [row("A", best), row("B", best)];
        assert_eq!(lines(&rows, &[price(0.1, false), price(0.2, false)], 0.0, true).1, ["추천: B — 어느 줄이든 풍요 룬이 이어지니 비싼 보상이 낫습니다"]);
        // One that carries nothing on makes a difference.
        let rows = [row("A", best), row("B", None)];
        let (shown, advice) = lines(&rows, &[price(0.1, true), price(0.2, true)], 0.0, true);
        assert!(shown[0].rune.is_some() && shown[0].advice == Some("추천"));
        assert_eq!(advice[0], "추천: A — 풍요 룬이 이후 유적에도 이어집니다");
    }

    #[test]
    fn a_click_in_the_book_keeps_the_prices() {
        let game = RECT { left: 100, top: 50, right: 2660, bottom: 1490 };
        let scale = combinations::scale(1440);
        let beside = |x, y| beside_book(game, scale, POINT { x: 100 + x, y: 50 + y });
        // A line of the list, its scroll bar, and the button that closes it.
        assert!(!beside(400, 300) && !beside(760, 600) && !beside(745, 72));
        // The ground, the inventory, and the life globe below.
        assert!(beside(1300, 700) && beside(2300, 900) && beside(200, 1300));
    }

    #[test]
    fn says_when_the_prices_came() {
        let only = |age, now| head(Some(age), None, now);
        assert_eq!(only(30, 9 * 60 + 45), "09:45 시세 · 방금");
        assert_eq!(only(3 * 60 + 5, 9 * 60 + 45), "09:42 시세 · 3분 전");
        assert_eq!(only(20 * 60, 10), "23:50 시세 · 20분 전");
        assert_eq!(only(50 * 3600, 60), "23:00 시세 · 50시간 전");
        assert_eq!(head(Some(3 * 60), Some(65 * 60), 9 * 60 + 45), "09:42 시세 · 3분 전 · 젬 08:40");
        assert_eq!(head(None, Some(65 * 60), 9 * 60 + 45), "08:40 시세 · 1시간 전");
    }

    /// Everything after the key, with a picture of the game on the screen instead of the game.
    /// Writes the result over the picture if SNAPSHOT_DIR is set.
    #[test]
    fn draws_the_prices_beside_the_list() {
        let Some(dir) = std::env::var_os("SNAPSHOT_DIR") else { return };
        let reader = Reader::new(false);
        let picture = combinations::tests::sample();
        let rows = reader.read(&picture);
        let divine = [0.021, 0.056, 0.0158, 0.0126, 0.0042, 0.02, 0.0713, 0.0252, 0.101];
        let worth: Vec<_> = divine.iter().enumerate().map(|(index, divine)| match index {
            2 => Worth::Nothing,
            3 => Worth::Unread,
            7 => Worth::Price { divine: *divine, exalted: divine * 331.0, count: 1, doubtful: true },
            _ => Worth::Price { divine: *divine, exalted: divine * 331.0, count: rows[index].reward.as_ref().unwrap().count, doubtful: false },
        }).collect();
        let (beside, advice) = lines(&rows, &worth, AREA[1], true);
        let started = std::time::Instant::now();
        let drawn = Brush::new().draw(&Tags { scale: 1.0, lines: beside, head: head(Some(185), Some(3900), 585), advice, late: false });
        println!("first drawing took {:?}", started.elapsed());
        save(&dir, "expedition.png", &picture, &drawn, 900);

        // The same in a larger window, with a rune that is worth more than the rewards.
        let picture = combinations::tests::carried();
        let rows = reader.read(&picture);
        let worth: Vec<_> = [(0.0011, true), (0.029, false), (0.061, false), (0.0515, false), (0.0029, true), (0.0247, false), (0.0084, false)].iter().zip(&rows).map(|((divine, doubtful), row)| {
            Worth::Price { divine: *divine, exalted: divine * 331.0, count: row.reward.as_ref().unwrap().count, doubtful: *doubtful }
        }).collect();
        let (beside, advice) = lines(&rows, &worth, (AREA[1] * picture.scale).round(), true);
        assert_eq!(advice, ["추천: 통제의 고대 룬 — 풍요 룬이 이후 유적에도 이어집니다", "풍요 룬은 중복 안 됨 · 이미 있거나 마지막 유적이면 → 해방의 룬"]);
        assert_eq!(beside.iter().map(|line| line.advice).collect::<Vec<_>>(), [Some("추천"), None, None, None, None, None, None]);
        let drawn = Brush::new().draw(&Tags { scale: picture.scale, lines: beside, head: head(Some(185), None, 585), advice, late: false });
        save(&dir, "expedition-carried.png", &picture, &drawn, 1900);

        // The first slot, which is the same in every line, and rewards that hardly anybody trades.
        let picture = combinations::tests::same();
        let rows = reader.read(&picture);
        let mut worth: Vec<_> = [1.3, 7.3, 2.6, 1.2, 2.3, 2.3].map(|exalted| Worth::Price { divine: exalted / 331.0, exalted, count: 1, doubtful: true }).into();
        worth.push(Worth::Nothing);
        let (beside, advice) = lines(&rows, &worth, (AREA[1] * picture.scale).round(), true);
        assert_eq!(advice, ["추천: 발견의 고대 룬 — 어느 줄이든 맹독성 룬이 이어지니 비싼 보상이 낫습니다 (시세 불확실)"]);
        let drawn = Brush::new().draw(&Tags { scale: picture.scale, lines: beside, head: head(Some(485), None, 1235), advice, late: false });
        save(&dir, "expedition-same.png", &picture, &drawn, 2100);
    }

    /// Writes the tags over the picture, which starts at the top of `AREA`.
    fn save(dir: &std::ffi::OsStr, name: &str, picture: &Picture, drawn: &crate::ui::tags::Drawn, width: usize) {
        // The advice can start above it.
        let above = (40.0 * picture.scale) as usize;
        let (height, start) = (picture.height + above, (AREA[1] * picture.scale).round() as i32 - above as i32);
        let mut bytes = vec![40u8; width * height * 3];
        let mut put = |x: i32, y: i32, pixel: u32| {
            if (0..width as i32).contains(&x) && (0..height as i32).contains(&y) {
                let at = (y as usize * width + x as usize) * 3;
                bytes[at..at + 3].copy_from_slice(&pixel.to_be_bytes()[1..]);
            }
        };
        for (index, pixel) in picture.pixels.iter().enumerate() {
            put((index % picture.width) as i32, (index / picture.width + above) as i32, *pixel);
        }
        for [left, top, right, bottom] in &drawn.parts {
            for y in *top..*bottom {
                for x in *left..*right {
                    put(x + drawn.corner[0], y + drawn.corner[1] - start, drawn.pixels[y as usize * drawn.size[0] + x as usize]);
                }
            }
        }
        let file = std::fs::File::create(std::path::Path::new(dir).join(name)).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width as u32, height as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.write_header().unwrap().write_image_data(&bytes).unwrap();
    }

    /// The tags are on the screen when it is read again. If they covered a line, they would jump about.
    #[test]
    fn the_tags_do_not_disturb_the_reading() {
        let reader = Reader::new(false);
        for mut picture in [combinations::tests::sample(), combinations::tests::two_lines(), combinations::tests::carried(), combinations::tests::same()] {
            let before = reader.read(&picture);
            assert!(before.len() >= 7 && before.iter().all(|row| row.reward.is_some()));
            let scale = picture.scale;
            let top = (AREA[1] * scale).round();
            let price = Tag::Price { amount: 1234.5, currency: "divine", count: 10, doubtful: true, best: true };
            let (mut lines, advice) = lines(&before, &vec![Worth::Nothing; before.len()], top, true);
            lines.iter_mut().for_each(|line| line.tag = price.clone());
            let drawn = Brush::new().draw(&Tags { scale, lines, head: head(Some(185), Some(3900), 585), advice, late: false });
            let first = before[0].lines.start as i32;
            let mut covered = 0;
            for [left, upper, right, bottom] in &drawn.parts {
                for y in *upper..*bottom {
                    for x in *left..*right {
                        let (at_x, at_y) = (x + drawn.corner[0], y + drawn.corner[1] - top as i32);
                        if (0..picture.width as i32).contains(&at_x) && (0..picture.height as i32).contains(&at_y) {
                            assert!(at_y < first, "covers the line at {at_y}");
                            picture.pixels[at_y as usize * picture.width + at_x as usize] = drawn.pixels[y as usize * drawn.size[0] + x as usize];
                            covered += 1;
                        }
                    }
                }
            }
            assert!(covered > 0);
            let read = |rows: Vec<Row>| rows.into_iter().map(|row| (row.lines, row.reward, row.carried)).collect::<Vec<_>>();
            assert_eq!(read(reader.read(&picture)), read(before));
        }
    }

    /// Takes a picture of whatever is on the screen and throws it away.
    #[test]
    #[ignore = "looks at the screen"]
    fn sees_the_screen_fast() {
        let game = RECT { left: 0, top: 0, right: 2000, bottom: 1400 };
        for part in [[0, 148, 712, 890], [514, 200, 693, 750]] {
            let started = std::time::Instant::now();
            for _ in 0..20 {
                assert!(look_at(game, part, 1.0).is_some());
            }
            println!("{part:?}: {:?}", started.elapsed() / 20);
        }
    }
}
