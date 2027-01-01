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
use crate::combinations::{self, AREA, Names, Picture, Reader, Row};
use crate::platform::{self, Labels};
use crate::settings::{self, t};
use crate::ui::tags::{Brush, Tag, Tags};
use crate::worker;

/// The lists of poe.ninja that have rewards.
const KINDS: [&str; 6] = ["Runes", "Verisium", "Currency", "Expedition", "UncutGems", "Ritual"];
const AGE: u64 = 10 * 60;
/// Without an answer for this long, the user should know.
const LATE: u64 = 90 * 60;
/// How often to look whether the list is still there, while the prices are on the screen.
const LOOK: Duration = Duration::from_millis(300);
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
        let mut work = Work { view, prices, reader: None, brush: None, shown: None };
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
    picture: Picture,
    rows: Vec<Row>,
    names: Names,
    /// What is on the screen now.
    tags: Option<Tags>,
}

struct Work {
    view: worker::Shared,
    prices: coins::Shared,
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
            platform::show_labels(None);
        }
    }

    fn beside_book(&self, at: POINT) -> bool {
        self.shown.as_ref().is_some_and(|shown| beside_book(shown.game, shown.picture.scale, at))
    }

    fn read(&mut self) -> Result<Shown, &'static str> {
        let missing = t("열려 있는 룬형태 조합이 없습니다.", "No rune combinations are open.");
        let game = platform::game_area().ok_or(missing)?;
        let english = settings::with(|settings| settings.english);
        if self.reader.as_ref().is_none_or(|reader| reader.english() != english) {
            self.reader = Reader::new(english);
        }
        let reader = self.reader.as_ref().ok_or(t("Windows에 한국어 글자 인식 기능이 없습니다.", "Windows cannot read text on the screen."))?;
        let scale = combinations::scale(game.bottom - game.top);
        let [left, top, right, bottom] = AREA.map(|side| (side * scale).round() as i32);
        let picture = look_at(game, [left, top, right, bottom], scale).ok_or(t("게임 화면을 읽지 못했습니다.", "Cannot see the game."))?;
        let rows = reader.read(&picture);
        if rows.iter().all(|row| row.reward.is_none()) {
            return Err(missing);
        }
        let names = picture.names(&rows);
        Ok(Shown { game, picture, rows, names, tags: None })
    }

    /// Follows the list: it can be closed, scrolled, or show other combinations.
    fn look(&mut self) {
        let Some(shown) = &self.shown else { return };
        let same = platform::game_area() == Some(shown.game) && {
            let top = (AREA[1] * shown.picture.scale).round() as i32;
            let Names { columns, lines } = &shown.names;
            let part = [columns.start as i32, top + lines.start as i32, columns.end as i32, top + lines.end as i32];
            look_at(shown.game, part, shown.picture.scale).is_some_and(|now| !shown.picture.changed(&now, &shown.names))
        };
        if !same {
            match self.read() {
                Ok(new) => {
                    let tags = self.shown.take().and_then(|shown| shown.tags);
                    self.shown = Some(Shown { tags, ..new });
                }
                Err(_) => return self.hide(),
            }
        }
        self.draw();
    }

    fn draw(&mut self) {
        let Some(shown) = &mut self.shown else { return };
        let league = self.view.lock().unwrap().public_league().filter(|(game, _)| *game == Game::Poe2).map(|(_, league)| league);
        let mut prices = self.prices.lock().unwrap();
        let (mut time, mut waiting) = (None::<u64>, false);
        let worth: Vec<Worth> = match &league {
            None => vec![Worth::Nothing; shown.rows.len()],
            Some(league) => {
                let failed = prices.failed();
                let known = prices.of(league);
                waiting = !failed && !known.older(&KINDS, 0, u64::MAX).is_empty();
                let worth = |row: &Row| {
                    let Some(reward) = &row.reward else { return Worth::Unread };
                    let Some(price) = known.price(&reward.name) else { return if waiting { Worth::Waiting } else { Worth::Nothing } };
                    time = Some(time.map_or(price.time, |time| time.min(price.time)));
                    let count = f64::from(reward.count);
                    Worth::Price { divine: price.divine * count, exalted: price.exalted * count, count: reward.count, doubtful: price.doubtful() }
                };
                shown.rows.iter().map(worth).collect()
            }
        };
        drop(prices);
        let age = time.map(|time| unix_time().saturating_sub(time));
        let head = match (&league, age) {
            (None, _) => t("이 리그는 시세가 없습니다", "no prices for this league").to_owned(),
            (_, Some(age)) => head(age, local_minutes()),
            _ if waiting => t("시세 받는 중…", "getting prices…").to_owned(),
            _ => t("시세를 받지 못했습니다", "no prices").to_owned(),
        };
        let scale = shown.picture.scale;
        let top = (AREA[1] * scale).round();
        let middles = shown.rows.iter().map(|row| top + (row.lines.start + row.lines.end) as f32 / 2.0);
        let tags = Tags { scale, lines: middles.zip(tags(&worth)).collect(), head, late: age.is_some_and(|age| age > LATE) };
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
            Worth::Waiting => Tag::Waiting,
            Worth::Unread => Tag::Unread,
        })
        .collect()
}

/// Minutes since midnight.
fn local_minutes() -> u64 {
    let now = unsafe { GetLocalTime() };
    u64::from(now.wHour) * 60 + u64::from(now.wMinute)
}

/// When the prices were fetched, `age` seconds ago.
fn head(age: u64, now: u64) -> String {
    let minutes = age / 60;
    let day = 24 * 60;
    let at = (now + day - minutes % day) % day;
    let clock = format!("{:02}:{:02}", at / 60, at % 60);
    let korean = t("ko", "en") == "ko";
    match (minutes, korean) {
        (0, true) => format!("{clock} 시세 · 방금"),
        (0, false) => format!("{clock} · just now"),
        (1..60, true) => format!("{clock} 시세 · {minutes}분 전"),
        (1..60, false) => format!("{clock} · {minutes} min ago"),
        (_, true) => format!("{clock} 시세 · {}시간 전", minutes / 60),
        (_, false) => format!("{clock} · {} h ago", minutes / 60),
    }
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
        assert_eq!(head(30, 9 * 60 + 45), "09:45 시세 · 방금");
        assert_eq!(head(3 * 60 + 5, 9 * 60 + 45), "09:42 시세 · 3분 전");
        assert_eq!(head(20 * 60, 10), "23:50 시세 · 20분 전");
        assert_eq!(head(50 * 3600, 60), "23:00 시세 · 50시간 전");
    }

    /// Everything after the key, with a picture of the game on the screen instead of the game.
    /// Writes the result over the picture if SNAPSHOT_DIR is set.
    #[test]
    fn draws_the_prices_beside_the_list() {
        let Some(dir) = std::env::var_os("SNAPSHOT_DIR") else { return };
        let Some(reader) = Reader::new(false) else { return };
        let picture = combinations::tests::sample();
        let rows = reader.read(&picture);
        let divine = [0.021, 0.056, 0.0158, 0.0126, 0.0042, 0.02, 0.0713, 0.0252, 0.101];
        let worth: Vec<_> = divine.iter().enumerate().map(|(index, divine)| match index {
            2 => Worth::Nothing,
            3 => Worth::Unread,
            7 => Worth::Price { divine: *divine, exalted: divine * 331.0, count: 1, doubtful: true },
            _ => Worth::Price { divine: *divine, exalted: divine * 331.0, count: rows[index].reward.as_ref().unwrap().count, doubtful: false },
        }).collect();
        let lines = rows.iter().map(|row| AREA[1] + (row.lines.start + row.lines.end) as f32 / 2.0).zip(tags(&worth)).collect();
        let started = std::time::Instant::now();
        let drawn = Brush::new().draw(&Tags { scale: 1.0, lines, head: head(185, 585), late: false });
        println!("first drawing took {:?}", started.elapsed());
        let (width, height) = (900, 750);
        let mut bytes = vec![40u8; width * height * 3];
        let mut put = |x: i32, y: i32, pixel: u32| {
            if (0..width as i32).contains(&x) && (0..height as i32).contains(&y) {
                let at = (y as usize * width + x as usize) * 3;
                bytes[at..at + 3].copy_from_slice(&pixel.to_be_bytes()[1..]);
            }
        };
        for (index, pixel) in picture.pixels.iter().enumerate() {
            put((index % picture.width) as i32, (index / picture.width) as i32, *pixel);
        }
        for [left, top, right, bottom] in &drawn.parts {
            for y in *top..*bottom {
                for x in *left..*right {
                    put(x + drawn.corner[0], y + drawn.corner[1] - AREA[1] as i32, drawn.pixels[y as usize * drawn.size[0] + x as usize]);
                }
            }
        }
        let file = std::fs::File::create(std::path::Path::new(&dir).join("expedition.png")).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width as u32, height as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.write_header().unwrap().write_image_data(&bytes).unwrap();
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
