//! Reads the list of rune combinations of an expedition from a picture of the game. The game has no
//! other way to tell what is in it.
//!
//! The runes of a line say what its reward is, and they always look the same. The name is read too: few
//! runes have several rewards, and after an update of the game they may have another one than this knows.
//! Where both disagree, or a name fits two rewards equally well, the line counts as unread.

use std::ops::Range;
use std::sync::OnceLock;

use serde::Deserialize;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::core::HSTRING;

/// The list is as large as the game window is high. All lengths here are for this height.
const HEIGHT: f32 = 1415.0;
/// What has to be seen of the game window to read the list: left, top, right and bottom.
pub const AREA: [f32; 4] = [0.0, 150.0, 720.0, 900.0];
/// Where the names end.
const TEXT_END: f32 = 706.0;
/// The left edge of the first rune and the distance to the next.
const RUNES: (f32, f32) = (74.0, 53.0);
const MOST_RUNES: usize = 10;
/// From the top of a strip to the frame of its runes, the size of a rune, and what its frame covers.
const RUNE_TOP: f32 = 2.5;
const RUNE_SIZE: f32 = 44.5;
const RUNE_EDGE: f32 = RUNE_SIZE * 7.0 / 68.0;
/// The part of `AREA` that has the lines. Above it is the time of the prices, which this app shows there.
const LIST: [f32; 4] = [70.0, 190.0, 710.0, 890.0];
/// It is compared in squares of this size. Names end in the columns from `NAMES` on.
const SQUARE: f32 = 20.0;
const SQUARES: [usize; 2] = [((LIST[2] - LIST[0]) / SQUARE) as usize, ((LIST[3] - LIST[1]) / SQUARE) as usize];
const NAMES: usize = 22;

pub fn scale(game_height: i32) -> f32 {
    game_height as f32 / HEIGHT
}

/// 0x00RRGGBB pixels of `AREA`.
pub struct Picture {
    pub pixels: Vec<u32>,
    pub width: usize,
    pub height: usize,
    /// See `scale`.
    pub scale: f32,
}

fn channels(pixel: u32) -> [u8; 3] {
    [(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]
}

fn gray(pixel: u32) -> u8 {
    let [r, g, b] = channels(pixel).map(u32::from);
    ((r * 299 + g * 587 + b * 114 + 500) / 1000) as u8
}

impl Picture {
    fn x(&self, at: f32) -> usize {
        (((at - AREA[0]) * self.scale).round().max(0.0) as usize).min(self.width)
    }

    fn at(&self, x: usize, y: usize) -> u32 {
        self.pixels[y * self.width + x]
    }

    /// The combinations of the list, with the number of their runes. Each is a bright strip of paper; the
    /// page between them is darker. From six runes on, the name stands below them.
    fn strips(&self) -> Vec<Strip> {
        let size = |lines: &Range<usize>| lines.len() as f32 / self.scale;
        let mut strips: Vec<Strip> = Vec::new();
        for lines in self.bright() {
            if (38.0..58.0).contains(&size(&lines)) {
                let runes = self.runes(&lines);
                // A line between the two halves can look like the end of the strip.
                let upper = strips.last_mut().filter(|last| {
                    last.runes > 0 && last.name == last.lines && size(&(last.lines.end..lines.start)) < 7.0
                });
                match upper {
                    Some(upper) if runes == 0 => (upper.lines.end, upper.name) = (lines.end, lines),
                    _ => strips.push(Strip { name: lines.clone(), lines, runes }),
                }
            } else if (86.0..106.0).contains(&size(&lines)) {
                let middle = lines.start + lines.len() * 11 / 20;
                strips.push(Strip { runes: self.runes(&(lines.start..middle)), name: middle..lines.end, lines });
            }
        }
        // One that is half scrolled out shows only its name.
        strips.retain(|strip| strip.runes > 0);
        strips
    }

    fn bright(&self) -> Vec<Range<usize>> {
        let columns = self.x(520.0)..self.x(700.0);
        // Letters never cover nine tenths of it.
        let bright: Vec<u8> = (0..self.height)
            .map(|y| {
                let mut line: Vec<u8> = columns.clone().map(|x| gray(self.at(x, y))).collect();
                let at = line.len() * 9 / 10;
                if line.is_empty() { 0 } else { *line.select_nth_unstable(at).1 }
            })
            .collect();
        // Letters can darken a line or two. The page shows much more between two strips.
        let gap = (4.0 * self.scale) as usize;
        let mut strips: Vec<Range<usize>> = Vec::new();
        let mut start = None;
        for y in 0..=self.height {
            match (bright.get(y).is_some_and(|light| *light >= 215), start) {
                (true, None) => start = Some(y),
                (false, Some(from)) => {
                    match strips.last_mut() {
                        Some(last) if from - last.end <= gap => last.end = y,
                        _ => strips.push(from..y),
                    }
                    start = None;
                }
                _ => {}
            }
        }
        strips
    }

    /// How many runes are at the start of a strip. Each has a coloured frame, which some hide.
    fn runes(&self, strip: &Range<usize>) -> usize {
        let edge = (7.0 * self.scale) as usize;
        let lines = strip.start + edge..strip.end - edge;
        let framed = |at: f32| {
            let colored = |x: &usize| {
                let colored = |y: &usize| {
                    let [r, g, b] = channels(self.at(*x, *y));
                    r.max(g).max(b) - r.min(g).min(b) > 55
                };
                lines.clone().filter(colored).count() as f32 / lines.len() as f32
            };
            (self.x(at - 3.0)..self.x(at + 4.0)).map(|x| colored(&x)).fold(0.0, f32::max)
        };
        let is_rune = |index: &usize| {
            let left = RUNES.0 + RUNES.1 * *index as f32;
            framed(left) + framed(left + 44.0) > 1.3 || clearly(&self.rune(strip.start, *index, &mut (0, 0)), 0.6)
        };
        (0..MOST_RUNES).take_while(is_rune).count()
    }

    /// The slot with a golden frame, which is the same in every line that has as many runes. Its sides stand
    /// out beside those of the others.
    fn crowned(&self, strips: &[Strip]) -> Option<usize> {
        let golden = |strip: &Strip, index: usize| {
            let at = |down: f32| (strip.lines.start + (down * self.scale) as usize).min(self.height);
            let lines = at(9.0)..at(41.0);
            let gold = |x: usize| {
                let gold = |y: &usize| {
                    let [r, _, b] = channels(self.at(x, *y));
                    r > 150 && r.saturating_sub(b) > 70
                };
                lines.clone().filter(gold).count() as f32 / lines.len().max(1) as f32
            };
            let side = |from: f32, to: f32| (self.x(from)..self.x(to)).map(gold).fold(0.0, f32::max) > 0.6;
            let left = RUNES.0 + RUNES.1 * index as f32;
            side(left - 4.5, left - 1.0) && side(left + RUNE_SIZE + 1.0, left + RUNE_SIZE + 4.5)
        };
        let slots = |slot: usize| strips.iter().filter(move |strip| strip.runes > slot);
        let crowned = |slot: usize| slots(slot).filter(|strip| golden(strip, slot)).count();
        // Something may cover a line, so most of them are enough.
        (0..MOST_RUNES).find(|slot| crowned(*slot) * 2 > slots(*slot).count())
    }

    /// What the rune at this place of a strip looks like. `off` is where the last one was found, in pixels
    /// beside where it should be.
    fn rune(&self, top: usize, index: usize, off: &mut (i32, i32)) -> Likeness {
        let left = (RUNES.0 + RUNES.1 * index as f32 + RUNE_EDGE - AREA[0]) * self.scale;
        let top = top as f32 + (RUNE_TOP + RUNE_EDGE) * self.scale;
        let size = ((RUNE_SIZE - 2.0 * RUNE_EDGE) * self.scale).round() as usize;
        let look = |(x, y): (i32, i32)| -> Option<Likeness> {
            let start = |at: f32, off: i32| usize::try_from(at.round() as i32 + off).ok();
            let (left, top) = (start(left, x)?, start(top, y)?);
            if size == 0 || left + size > self.width || top + size > self.height {
                return None;
            }
            let here = even(&resize(self, left..left + size, top..top + size, TILE, TILE));
            Some(rune_pictures().iter().map(|rune| rune.iter().zip(&here).map(|(a, b)| a * b).sum()).collect())
        };
        if let Some(likeness) = look(*off).filter(|likeness| clearly(likeness, 0.85)) {
            return likeness;
        }
        let most = |likeness: &Likeness| likeness.iter().copied().fold(-1.0, f32::max);
        let places = (-2..=2).flat_map(|y| (-2..=2).map(move |x| (x, y)));
        let found = places.filter_map(|place| Some((place, look(place)?))).max_by(|a, b| most(&a.1).total_cmp(&most(&b.1)));
        let Some((place, likeness)) = found else { return vec![-1.0; rune_pictures().len()] };
        if clearly(&likeness, 0.85) {
            *off = place;
        }
        likeness
    }

    /// Whether this shows a list. Other windows have bright strips too, but hardly any that look like they had runes.
    pub fn has_list(&self) -> bool {
        self.strips().iter().any(|strip| strip.runes >= 2)
    }

    /// The columns and lines of each square of `LIST`, row by row.
    fn squares(&self) -> impl Iterator<Item = [Range<usize>; 2]> + use<> {
        let (scale, width, height) = (self.scale, self.width, self.height);
        let side = move |from: f32, index: usize, end: usize| {
            let at = |index: usize| (((from + SQUARE * index as f32) * scale).round() as usize).min(end);
            at(index)..at(index + 1)
        };
        (0..SQUARES[1]).flat_map(move |line| (0..SQUARES[0]).map(move |column| [side(LIST[0] - AREA[0], column, width), side(LIST[1] - AREA[1], line, height)]))
    }

    /// The light of each square. Neither letters nor runes cover half of one, so it is that of what is behind them.
    fn light(&self) -> Vec<u8> {
        let light = |[columns, lines]: [Range<usize>; 2]| {
            let mut pixels: Vec<u8> = lines.step_by(2).flat_map(|y| columns.clone().step_by(2).map(move |x| gray(self.at(x, y)))).collect();
            let middle = pixels.len() / 2;
            if pixels.is_empty() { 0 } else { *pixels.select_nth_unstable(middle).1 }
        };
        self.squares().map(light).collect()
    }

    /// Which squares no box hides, nor touches. Paper has a light of 200 or more, below a box it is less than 80.
    fn clear(light: &[u8]) -> Vec<bool> {
        let dark: Vec<bool> = light.iter().map(|light| *light < 90).collect();
        let [columns, lines] = SQUARES;
        let around = |at: usize, end: usize| at.saturating_sub(1)..(at + 2).min(end);
        let touched = |index: usize| around(index / columns, lines).any(|line| around(index % columns, columns).any(|column| dark[line * columns + column]));
        (0..dark.len()).map(|index| !touched(index)).collect()
    }
}

/// The list as far as it was seen. In the game, a dark box describes what the mouse points at, and hides a
/// part of the list. What was seen of that part before still holds.
pub struct Seen {
    pub picture: Picture,
    clear: Vec<bool>,
}

impl Seen {
    pub fn new(picture: Picture) -> Self {
        Self { clear: Picture::clear(&picture.light()), picture }
    }

    /// Adds what is in sight now, and says whether that shows more of the lines. None if this is not the same list.
    pub fn add(&mut self, now: &Picture) -> Option<bool> {
        if (now.width, now.height) != (self.picture.width, self.picture.height) {
            return None;
        }
        let light = now.light();
        let clear = Picture::clear(&light);
        let squares: Vec<_> = now.squares().collect();
        // A light that moves over the paper is no change.
        let changed = |[columns, lines]: &[Range<usize>; 2]| {
            let other = |x: usize, y: usize| gray(self.picture.at(x, y)).abs_diff(gray(now.at(x, y))) > 60;
            lines.clone().step_by(2).map(|y| columns.clone().step_by(2).filter(|x| other(*x, y)).count()).sum::<usize>() * 4
        };
        let area = (SQUARE * now.scale).powi(2);
        // Letters that changed, squares that changed, and those that did not.
        let (mut letters, mut others, mut same) = (0.0, 0, 0);
        for (index, square) in squares.iter().enumerate().filter(|(index, _)| self.clear[*index] && clear[*index]) {
            let part = changed(square) as f32 / area;
            if index % SQUARES[0] >= NAMES {
                letters += part;
            }
            if part > 0.1 { others += 1 } else { same += 1 }
        }
        // Too little in sight to tell, such as when the book is closed. One rune may look different below the mouse.
        let known = self.clear.iter().filter(|clear| **clear).count();
        if same * 10 <= known || letters > 0.25 || others > 16 {
            return None;
        }
        let mut new = false;
        for (index, [columns, lines]) in squares.into_iter().enumerate().filter(|(index, _)| clear[*index]) {
            if !std::mem::replace(&mut self.clear[index], true) {
                new |= light[index] > 190;
                for y in lines {
                    let line = y * now.width;
                    self.picture.pixels[line + columns.start..line + columns.end].copy_from_slice(&now.pixels[line + columns.start..line + columns.end]);
                }
            }
        }
        Some(new)
    }
}

/// In pixels of the picture.
struct Strip {
    lines: Range<usize>,
    /// The part of them that has the name.
    name: Range<usize>,
    runes: usize,
}

impl Strip {
    /// Where nothing but the name can be: how many runes stand before it.
    fn runes_before(&self) -> usize {
        if self.name == self.lines { self.runes } else { 0 }
    }
}

/// The names below each other on white, so that there is nothing else to read.
struct Sheet {
    pixels: Vec<u8>,
    width: usize,
    height: usize,
}

const SHEET_WIDTH: usize = 900;
const MARGIN: usize = 16;

fn sheet(picture: &Picture, strips: &[&Strip], size: usize) -> Sheet {
    let line = size + MARGIN;
    let (width, height) = (SHEET_WIDTH, line * strips.len() + MARGIN);
    let mut pixels = vec![246; width * height];
    for (index, strip) in strips.iter().enumerate() {
        let pad = picture.scale * 4.0;
        let lines = strip.name.start + pad as usize..strip.name.end - (pad * 0.75) as usize;
        let columns = picture.x(RUNES.0 + RUNES.1 * strip.runes_before() as f32 - 2.0)..picture.x(TEXT_END);
        if columns.is_empty() || lines.is_empty() {
            continue;
        }
        let wide = (columns.len() * size / lines.len()).clamp(1, width - 2 * MARGIN);
        // Keeps the shape of the letters when the strip is cut at the left.
        let columns = columns.end - (wide * lines.len() / size).min(columns.len())..columns.end;
        let part = resize(picture, columns, lines, wide, size);
        for (y, row) in part.chunks_exact(wide).enumerate() {
            let start = (MARGIN + line * index + y) * width + width - MARGIN * 2 - wide + MARGIN;
            pixels[start..start + wide].copy_from_slice(row);
        }
    }
    Sheet { pixels, width, height }
}

/// For each new pixel, the old ones that it covers and how much they count.
fn weights(from: usize, to: usize) -> Vec<(usize, Vec<f32>)> {
    let step = from as f32 / to as f32;
    let reach = step.max(1.0);
    (0..to)
        .map(|at| {
            let center = (at as f32 + 0.5) * step;
            let first = (center - reach).floor().max(0.0) as usize;
            let last = ((center + reach).ceil() as usize).min(from);
            let weight = |x: usize| (1.0 - (x as f32 + 0.5 - center).abs() / reach).max(0.0);
            let all: Vec<f32> = (first..last).map(weight).collect();
            let sum: f32 = all.iter().sum();
            (first, all.into_iter().map(|weight| weight / sum).collect())
        })
        .collect()
}

fn resize(picture: &Picture, columns: Range<usize>, lines: Range<usize>, width: usize, height: usize) -> Vec<u8> {
    let across = weights(columns.len(), width);
    let narrow: Vec<Vec<f32>> = lines
        .clone()
        .map(|y| {
            let line: Vec<f32> = columns.clone().map(|x| f32::from(gray(picture.at(x, y)))).collect();
            across.iter().map(|(first, all)| all.iter().zip(&line[*first..]).map(|(weight, light)| weight * light).sum()).collect()
        })
        .collect();
    let down = weights(lines.len(), height);
    let mut pixels = Vec::with_capacity(width * height);
    for (first, all) in down {
        for x in 0..width {
            let light: f32 = all.iter().zip(&narrow[first..]).map(|(weight, line)| weight * line[x]).sum();
            pixels.push(light.round().clamp(0.0, 255.0) as u8);
        }
    }
    pixels
}

/// A reward, as the game writes it.
#[derive(Deserialize)]
struct Combination {
    en: String,
    ko: String,
    slots: usize,
    count: u32,
    /// The level of a skill gem. 0: the game does not name one.
    gem: Option<u32>,
    /// Their places in `runes.png`.
    runes: Vec<usize>,
}

impl Combination {
    fn reward(&self, english: bool) -> Reward {
        let gem = self.gem.map(|level| Gem { en: self.en.clone(), ko: self.ko.clone(), level: (level > 0).then_some(level) });
        let title = if english { &self.en } else { &self.ko }.clone();
        Reward { name: self.en.clone(), title, count: self.count, gem }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reward {
    /// In English, as poe.ninja knows it.
    pub name: String,
    /// In the language of the game.
    pub title: String,
    pub count: u32,
    pub gem: Option<Gem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gem {
    /// The Kakao site only knows the Korean name, the global one only the English one.
    pub en: String,
    pub ko: String,
    pub level: Option<u32>,
}

/// A line of the list.
#[derive(Clone, Debug)]
pub struct Row {
    /// In pixels of the picture.
    pub lines: Range<usize>,
    /// None: it could not be read for certain.
    pub reward: Option<Reward>,
    /// The rune in the crowned slot, by its place in `runes.png`. All monsters after this remnant get it.
    pub carried: Option<usize>,
}

pub struct Reader {
    /// None: Windows cannot read this language. The runes are enough for nearly all.
    engine: Option<OcrEngine>,
    english: bool,
    all: Vec<Combination>,
}

impl Reader {
    pub fn new(english: bool) -> Self {
        let engine = Language::CreateLanguage(&HSTRING::from(if english { "en" } else { "ko" }))
            .and_then(|language| OcrEngine::TryCreateFromLanguage(&language))
            // Every language that Windows reads includes the Latin letters.
            .or_else(|error| if english { OcrEngine::TryCreateFromUserProfileLanguages() } else { Err(error) });
        Self { engine: engine.ok(), english, all: combinations() }
    }

    /// Every skill gem that a combination can give.
    pub fn gems(&self) -> Vec<Gem> {
        let mut gems: Vec<Gem> = Vec::new();
        for gem in self.all.iter().filter_map(|one| one.reward(self.english).gem) {
            if !gems.contains(&gem) {
                gems.push(gem);
            }
        }
        gems
    }

    pub fn english(&self) -> bool {
        self.english
    }

    /// Empty: the list is not open.
    pub fn read(&self, picture: &Picture) -> Vec<Row> {
        if !picture.has_list() {
            return Vec::new();
        }
        let strips = picture.strips();
        let mut rows: Vec<Row> = strips.iter().map(|strip| Row { lines: strip.lines.clone(), reward: None, carried: None }).collect();
        let mut off = (0, 0);
        let mut by_runes: Vec<Vec<Reward>> = Vec::new();
        let crowned = picture.crowned(&strips);
        for (strip, row) in strips.iter().zip(&mut rows) {
            let runes: Vec<Likeness> = (0..strip.runes).map(|index| picture.rune(strip.lines.start, index, &mut off)).collect();
            by_runes.push(with_runes(&self.all, &runes).into_iter().map(|one| one.reward(self.english)).collect());
            let rune = crowned.and_then(|slot| runes.get(slot)).filter(|likeness| clearly(likeness, 0.6));
            row.carried = rune.and_then(|likeness| (0..likeness.len()).max_by(|a, b| likeness[*a].total_cmp(&likeness[*b])));
        }
        // One wrong digit makes another reward of those with a level, so all readings have to agree.
        let mut seen: Vec<Vec<Reward>> = vec![Vec::new(); strips.len()];
        // What cannot be read in one size often can in another. Short names need more tries than others.
        for size in [48, 36, 64, 42, 56] {
            // One look at the name is enough to confirm what the runes say.
            let open = |index: &usize| rows[*index].reward.is_none() && (size == 48 || by_runes[*index].len() != 1);
            let open: Vec<usize> = (0..rows.len()).filter(open).collect();
            if open.is_empty() {
                break;
            }
            let wanted: Vec<_> = open.iter().map(|index| &strips[*index]).collect();
            let texts = self.texts(&sheet(picture, &wanted, size), size + MARGIN, open.len());
            for (index, text) in open.into_iter().zip(texts) {
                match find(&self.all, self.english, &text, strips[index].runes) {
                    Some(reward) if reward.name.ends_with(')') => seen[index].push(reward),
                    found => rows[index].reward = found,
                }
            }
        }
        for (row, seen) in rows.iter_mut().zip(seen) {
            if seen.len() > 1 && seen.iter().all(|reward| *reward == seen[0]) {
                row.reward = seen.into_iter().next();
            }
        }
        for (row, runes) in rows.iter_mut().zip(by_runes) {
            match &row.reward {
                Some(reward) if !runes.is_empty() && !runes.contains(reward) => row.reward = None,
                None if runes.len() == 1 => row.reward = runes.into_iter().next(),
                _ => {}
            }
        }
        rows
    }

    /// What is written in each line of the sheet.
    fn texts(&self, sheet: &Sheet, line: usize, count: usize) -> Vec<String> {
        let mut texts = vec![String::new(); count];
        let Some(engine) = &self.engine else { return texts };
        let read = || -> windows::core::Result<Vec<(f32, String)>> {
            let writer = DataWriter::new()?;
            writer.WriteBytes(&sheet.pixels)?;
            let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&writer.DetachBuffer()?, BitmapPixelFormat::Gray8, sheet.width as i32, sheet.height as i32)?;
            let mut lines = Vec::new();
            for line in engine.RecognizeAsync(&bitmap)?.join()?.Lines()? {
                let place = line.Words()?.GetAt(0)?.BoundingRect()?;
                lines.push((place.Y + place.Height / 2.0, line.Text()?.to_string()));
            }
            Ok(lines)
        };
        match read() {
            Ok(lines) => {
                for (middle, text) in lines {
                    let index = (middle - MARGIN as f32 / 2.0).max(0.0) as usize / line;
                    if let Some(known) = texts.get_mut(index) {
                        known.push_str(&text);
                        known.push(' ');
                    }
                }
            }
            Err(error) => eprintln!("cannot read the screen: {error}"),
        }
        texts
    }
}

fn combinations() -> Vec<Combination> {
    let text = include_str!("../../data/poe2/combinations.ndjson");
    text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect()
}

/// Korean syllables become their letters, so that one wrong stroke is one mistake of many.
fn letters(text: &str) -> Vec<char> {
    let mut all = Vec::with_capacity(text.len());
    for char in text.chars().filter(|char| char.is_alphanumeric()).flat_map(char::to_lowercase) {
        match (char as u32).checked_sub(0xAC00).filter(|index| *index < 11172) {
            Some(index) => {
                let parts = [0x1100 + index / 588, 0x1161 + index % 588 / 28, 0x11A7 + index % 28];
                all.extend(parts.into_iter().filter(|part| *part != 0x11A7).filter_map(char::from_u32));
            }
            None => all.push(char),
        }
    }
    all
}

/// The size of a rune in `runes.png`, which has one below the other.
const TILE: usize = 24;

/// All of them as light as each other and with the same contrast, so that only the shape counts.
fn even(pixels: &[u8]) -> Vec<f32> {
    let middle = pixels.iter().map(|light| f32::from(*light)).sum::<f32>() / pixels.len() as f32;
    let all: Vec<f32> = pixels.iter().map(|light| f32::from(*light) - middle).collect();
    let length = all.iter().map(|light| light * light).sum::<f32>().sqrt().max(1.0);
    all.into_iter().map(|light| light / length).collect()
}

fn rune_pictures() -> &'static [Vec<f32>] {
    static RUNES: OnceLock<Vec<Vec<f32>>> = OnceLock::new();
    RUNES.get_or_init(|| {
        let file = std::io::Cursor::new(include_bytes!("../../data/poe2/runes.png"));
        let mut reader = png::Decoder::new(file).read_info().expect("runes.png");
        let mut pixels = vec![0; reader.output_buffer_size().expect("runes.png")];
        reader.next_frame(&mut pixels).expect("runes.png");
        pixels.chunks_exact(TILE * TILE).map(even).collect()
    })
}

/// How much a place looks like each rune, from -1 to 1.
type Likeness = Vec<f32>;

/// Whether it looks like one of them, and not like another one as well. Runes look at least 0.79 like what
/// they are, and 0.43 less like any other. Paper without a rune looks at most 0.4 like one.
fn clearly(likeness: &Likeness, least: f32) -> bool {
    let best = likeness.iter().copied().fold(-1.0, f32::max);
    best > least && likeness.iter().filter(|other| **other > best - 0.2).count() == 1
}

/// The combinations that have these runes. Several have the same runes only if they have all of them.
fn with_runes<'a>(all: &'a [Combination], runes: &[Likeness]) -> Vec<&'a Combination> {
    let fit = |one: &Combination| one.runes.iter().zip(runes).map(|(rune, likeness)| likeness[*rune]).sum::<f32>();
    let mut fits: Vec<(f32, &Combination)> = all.iter().filter(|one| one.runes.len() == runes.len()).map(|one| (fit(one), one)).collect();
    fits.sort_by(|a, b| b.0.total_cmp(&a.0));
    let Some(&(best, first)) = fits.first() else { return Vec::new() };
    let certain = first.runes.iter().zip(runes).all(|(rune, likeness)| likeness[*rune] > 0.5)
        && fits.iter().all(|(fit, one)| one.runes == first.runes || best - fit > 0.15);
    if certain { all.iter().filter(|one| one.runes == first.runes).collect() } else { Vec::new() }
}

/// How many letters of `name` are wrong at the end of `text`, which starts with the count.
fn mistakes(name: &[char], text: &[char]) -> usize {
    let mut last = vec![0; text.len() + 1];
    for (index, wanted) in name.iter().enumerate() {
        let mut now = vec![index + 1];
        for (at, found) in text.iter().enumerate() {
            now.push((last[at] + usize::from(wanted != found)).min(last[at + 1] + 1).min(now[at] + 1));
        }
        last = now;
    }
    last[text.len()]
}

/// The digits that stand together, in order.
fn numbers(text: &str) -> impl Iterator<Item = &str> {
    text.split(|char: char| !char.is_ascii_digit()).filter(|digits| !digits.is_empty())
}

/// "2x" before the name. The small x is often read as ")(" and the 1 as an l.
fn count(text: &str) -> Option<u32> {
    let text: String = text.chars().filter(|char| !char.is_whitespace()).collect();
    let end = text.find(|char: char| !char.is_ascii_digit() && !matches!(char, 'l' | 'I' | '|'))?;
    let (digits, rest) = text.split_at(end);
    rest.starts_with(['x', 'X', '×', ')', '(', '*']).then(|| digits.replace(['l', 'I', '|'], "1").parse().ok())?
}

fn find(all: &[Combination], english: bool, text: &str, slots: usize) -> Option<Reward> {
    let read = letters(text);
    let name = |one: &Combination| if english { one.en.clone() } else { one.ko.clone() };
    let mut best: Vec<(f32, String, &Combination)> = Vec::new();
    for one in all.iter().filter(|one| one.slots == slots) {
        let name = name(one);
        if best.iter().any(|(_, known, _)| *known == name) {
            continue;
        }
        // Gems differ only in their level, so that has to be right.
        if name.ends_with(')') && numbers(&name).last() != numbers(text).last() {
            continue;
        }
        let wanted = letters(&name);
        best.push((mistakes(&wanted, &read) as f32 / wanted.len() as f32, name, one));
    }
    best.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.len().cmp(&a.1.len())));
    let (wrong, known, one) = best.first()?;
    // The end of a name fits wherever the name does, which says nothing against the name.
    let next = best[1..].iter().find(|(_, other, _)| !known.ends_with(other.as_str())).map_or(1.0, |(wrong, ..)| *wrong);
    let certain = *wrong == 0.0 && next > 0.0 || *wrong <= 0.34 && next - wrong >= 0.1;
    if !certain {
        return None;
    }
    // All of Aldur's rewards end alike. So the mistakes have to be few for the part that is different.
    let wanted = letters(known);
    let allowed = |other: &String| {
        let other = letters(other);
        let same = |pairs: &mut dyn Iterator<Item = (&char, &char)>| pairs.take_while(|(a, b)| a == b).count();
        let alike = same(&mut wanted.iter().zip(&other)).max(same(&mut wanted.iter().rev().zip(other.iter().rev())));
        match wanted.len() - alike.min(wanted.len()) {
            // One syllable has up to three letters, and one stroke changes one of them.
            different @ ..=4 if !english => different.div_ceil(4),
            different @ ..=4 => different / 4,
            different => different / 2,
        }
    };
    let alike = best[1..].iter().filter(|(_, other, _)| !known.ends_with(other.as_str()) && !other.ends_with(known.as_str()));
    if alike.map(|(_, other, _)| allowed(other)).min().is_some_and(|allowed| mistakes(&wanted, &read) > allowed) {
        return None;
    }
    // "Chaos Orb" is also the end of "Greater Chaos Orb", whose start may have been lost. So nothing but
    // the count may stand before it.
    let partner = all.iter().filter(|one| one.slots == slots).map(name).any(|other| other != *known && other.ends_with(known.as_str()));
    let before = read.len().saturating_sub(letters(known).len());
    if partner && (count(text).is_none() || !(1..=3).contains(&before)) {
        return None;
    }
    // Windows leaves out whole words at times: "1x of Aldur" can be anything of Aldur.
    if (read.len() as f32 - 2.0) < letters(known).len() as f32 * 0.8 {
        return None;
    }
    // More than that is the rest of a longer name. Gems have "Skill Level 20:" there.
    if before > if one.gem.is_some() { 14 } else { 5 } {
        return None;
    }
    let mut counts: Vec<u32> = all.iter().filter(|one| one.slots == slots && name(one) == *known).map(|one| one.count).collect();
    counts.dedup();
    let count = match counts[..] {
        [only] => only,
        _ => count(text).filter(|count| counts.contains(count))?,
    };
    Some(Reward { count, ..one.reward(english) })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A picture of `AREA`.
    fn open(file: &std::path::Path) -> Picture {
        let mut reader = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(file).unwrap())).read_info().unwrap();
        let mut bytes = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut bytes).unwrap();
        let (width, height) = (info.width as usize, info.height as usize);
        let pixels = bytes.chunks_exact(3).map(|p| u32::from_be_bytes([0, p[0], p[1], p[2]])).collect();
        Picture { pixels, width, height, scale: height as f32 / (AREA[3] - AREA[1]) }
    }

    pub fn sample() -> Picture {
        open(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/ko/poe2/rune-combinations.png"))
    }

    /// Gems, some with their name below the runes. Taken in a larger window.
    pub fn two_lines() -> Picture {
        open(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/ko/poe2/rune-combinations-gems.png"))
    }

    #[test]
    fn finds_the_lines_and_their_runes() {
        let picture = sample();
        let runes = |picture: &Picture| picture.strips().iter().map(|strip| strip.runes).collect::<Vec<_>>();
        assert_eq!(runes(&picture), [5, 5, 4, 4, 3, 3, 3, 3, 3]);
        assert_eq!(runes(&two_lines()), [6, 6, 6, 6, 6, 4, 4, 4]);
        let dark = Picture { pixels: vec![0x303030; 720 * 750], width: 720, height: 750, scale: 1.0 };
        assert!(dark.strips().is_empty());
        let white = Picture { pixels: vec![0xFFFFFF; 720 * 750], ..dark };
        assert!(white.strips().is_empty());
    }

    /// The box that describes a rune, over some lines. Taken in the game.
    pub fn hidden() -> Picture {
        open(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/ko/poe2/rune-combinations-box.png"))
    }

    fn copy(picture: &Picture) -> Picture {
        Picture { pixels: picture.pixels.clone(), ..*picture }
    }

    /// The same picture with that box at another place.
    fn with_box(picture: &Picture, left: f32, top: f32) -> Picture {
        static FROM: OnceLock<Picture> = OnceLock::new();
        let (from, mut picture) = (FROM.get_or_init(hidden), copy(picture));
        let size = [372.0, 198.0].map(|side: f32| (side * picture.scale) as usize);
        for (y, x) in (0..size[1]).flat_map(|y| (0..size[0]).map(move |x| (y, x))) {
            let [to_x, to_y] = [left * picture.scale + x as f32, top * picture.scale + y as f32].map(|at| at as usize);
            if to_x < picture.width && to_y < picture.height {
                let of = |at: usize, start: f32| (start + at as f32 / picture.scale * from.scale) as usize;
                picture.pixels[to_y * picture.width + to_x] = from.at(of(x, 438.0), of(y, 177.0));
            }
        }
        picture
    }

    const PLACES: [(f32, f32); 7] = [(293.0, 118.0), (80.0, 60.0), (130.0, 180.0), (340.0, 45.0), (340.0, 250.0), (500.0, 100.0), (347.0, 320.0)];

    #[test]
    fn a_box_over_the_list_changes_nothing() {
        for (name, picture) in [("sample", sample()), ("two lines", two_lines()), ("carried", carried()), ("same", same())] {
            let mut seen = Seen::new(copy(&picture));
            assert_eq!(seen.add(&picture), Some(false), "{name}");
            for (left, top) in PLACES {
                assert_eq!(seen.add(&with_box(&picture, left, top)), Some(false), "{name} {left} {top}");
            }
            assert!(seen.picture.pixels == picture.pixels);
            let lighter = Picture { pixels: picture.pixels.iter().map(|pixel| pixel | 0x0F0F0F).collect(), ..picture };
            // A dark corner of the page may pass for a box that is gone.
            assert!(seen.add(&lighter).is_some(), "{name}");
        }
    }

    #[test]
    fn sees_when_the_list_changes() {
        let moved = |picture: &Picture, by: f32| {
            let mut moved = copy(picture);
            let by = (by * moved.scale) as usize * moved.width;
            let end = moved.pixels.len() - by;
            moved.pixels.copy_within(by.., 0);
            moved.pixels[end..].fill(0x00B0A080);
            moved
        };
        // The others are not as large as this one.
        assert_eq!(Seen::new(carried()).add(&sample()), None);
        for (one, other) in [(carried(), same()), (two_lines(), carried())] {
            assert_eq!(Seen::new(copy(&one)).add(&other), None);
            assert_eq!(Seen::new(copy(&other)).add(&one), None);
            for (left, top) in PLACES {
                assert_eq!(Seen::new(copy(&one)).add(&with_box(&other, left, top)), None, "{left} {top}");
                assert_eq!(Seen::new(with_box(&one, left, top)).add(&other), None, "{left} {top}");
            }
            // Scrolled by a line, or a few pixels.
            assert_eq!(Seen::new(copy(&one)).add(&moved(&one, 62.2)), None);
            assert_eq!(Seen::new(copy(&one)).add(&moved(&one, 9.0)), None);
            // The book is closed, in the dark and in the light.
            for color in [0x00101010, 0x00808080, 0x00FFFFFF] {
                let closed = Picture { pixels: vec![color; one.pixels.len()], ..copy(&one) };
                assert_eq!(Seen::new(copy(&one)).add(&closed), None, "{color:x}");
            }
        }
        // Only the last lines are gone.
        let all = same();
        let mut shorter = copy(&all);
        let from = (560.0 * shorter.scale) as usize * shorter.width;
        let count = (190.0 * shorter.scale) as usize * shorter.width;
        let blank = shorter.pixels[from..from + count].to_vec();
        let to = (360.0 * shorter.scale) as usize * shorter.width;
        shorter.pixels[to..to + count].copy_from_slice(&blank);
        assert_eq!(Seen::new(all).add(&shorter), None);
    }

    #[test]
    fn what_the_box_hid_is_read_later() {
        let reader = Reader::new(false);
        let short = |rows: Vec<Row>| rows.into_iter().map(|row| (row.lines, row.reward, row.carried)).collect::<Vec<_>>();
        for picture in [carried(), same()] {
            let all = short(reader.read(&picture));
            for (left, top) in PLACES.into_iter().step_by(2) {
                // Nothing wrong before.
                let mut seen = Seen::new(with_box(&picture, left, top));
                for (lines, reward, _) in short(reader.read(&seen.picture)) {
                    let right = all.iter().find(|(others, ..)| others.contains(&((lines.start + lines.end) / 2)));
                    assert!(reward.is_none() || right.is_some_and(|(_, right, _)| *right == reward), "{left} {top} {reward:?}");
                }
                assert_eq!(seen.add(&picture), Some(true), "{left} {top}");
                assert_eq!(seen.add(&picture), Some(false));
                assert!(short(reader.read(&seen.picture)) == all, "{left} {top}");
            }
            // The box moves, and the list is never seen without it.
            let mut seen = Seen::new(with_box(&picture, 293.0, 60.0));
            assert_eq!(seen.add(&with_box(&picture, 293.0, 330.0)), Some(true));
            assert!(short(reader.read(&seen.picture)) == all);
        }
        // As it was in the game: only what nothing hides is known.
        let titles: Vec<_> = reader.read(&hidden()).into_iter().map(|row| row.reward.map(|reward| reward.title)).collect();
        println!("{titles:?}");
        assert_eq!((titles.len(), titles[0].as_deref(), titles[4].as_deref()), (5, Some("상위 진화의 오브"), Some("미가공 스킬 젬")));
        let right = ["상위 진화의 오브", "미가공 스킬 젬 (19레벨)", "수호 룬", "정신 룬", "미가공 스킬 젬"];
        assert!(titles.iter().zip(right).all(|(title, right)| title.as_deref().is_none_or(|title| title == right)));
    }

    #[test]
    fn names_only_what_is_certain() {
        let all = combinations();
        assert_eq!(all.len(), 324);
        let found = |text: &str, slots| find(&all, false, text, slots).map(|reward| (reward.name, reward.count));
        let some = |name: &str, count| Some((name.to_owned(), count));
        assert_eq!(found("lx 신비한합금 ", 5), some("Mystic Alloy", 1));
        assert_eq!(found("1)( 적용형 합금", 3), some("Adaptive Alloy", 1));
        // The number of runes does not fit.
        assert_eq!(found("lx 신비한합금", 4), None);
        assert_eq!(found("2x 룬 합금", 3), some("Runic Alloy", 2));
        assert_eq!(found("lx 상위 카오스 오브", 4), some("Greater Chaos Orb", 1));
        assert_eq!(found("1x 카오스 오브", 4).map(|found| found.0), Some("Chaos Orb".into()));
        for lost in ["카오스 오브", "뙤뽀 카오스 오브", "lx 샹웨 카오스 오브", "", "1x", "오브"] {
            assert!(!matches!(found(lost, 4), Some((name, _)) if name == "Chaos Orb"), "{lost}");
        }
        assert_eq!(found("1x 마석학 유동제 (19레벨)", 5), some("Thaumaturgic Flux (Level 19)", 1));
        assert_eq!(found("1x 마석학 유동체 (1레벨)", 5), None);
        // The same runes give one or two of these, so the count has to be read.
        assert_eq!(found("2x 확장의 오브", 2), some("Orb of Augmentation", 2));
        assert_eq!(found("확장의 오브", 2), None);
        let english = |text: &str, slots| find(&all, true, text, slots).map(|reward| (reward.name, reward.count));
        assert_eq!(english("2x Runic Alloy", 3), some("Runic Alloy", 2));
        assert_eq!(english("1x Lesser lron Rune", 2), some("Lesser Iron Rune", 1));
        assert_eq!(english("esser Iron Rune", 2), None);
        assert_eq!(english("1x Ire of Aldur", 7), some("Ire of Aldur", 1));
        assert_eq!(english("IX of Aldur ", 7), None);
        assert_eq!(english("IX Bre of Aldur ", 7), None);
        assert!(!matches!(english("1x Bctraya1 of Aldur", 7), Some((name, _)) if name == "Ire of Aldur"));
        assert_eq!(found("스킬 레벨 20: 하늘 붕괴", 6), some("Skyfall", 1));
        assert_eq!(found("보조: 치유 룬", 4), some("Healing Runes", 1));
    }

    pub fn longest_title() -> String {
        combinations().into_iter().map(|one| one.en).max_by_key(String::len).unwrap()
    }

    /// A remnant that carries on the rune in its fourth slot.
    pub fn carried() -> Picture {
        open(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/ko/poe2/rune-combinations-carried.png"))
    }

    /// One that carries on the rune of its first slot, which was there from the start.
    pub fn same() -> Picture {
        open(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/ko/poe2/rune-combinations-same.png"))
    }

    #[test]
    fn sees_which_rune_is_carried_on() {
        let reader = Reader::new(false);
        let rows = reader.read(&carried());
        let name = |row: &Row| row.carried.map(|rune| crate::runes::about(rune, false).unwrap().name);
        assert_eq!(rows.iter().map(name).collect::<Vec<_>>(), [Some("풍요 룬"), Some("달 룬"), Some("생명 룬"), Some("화산의 룬"), None, None, None].map(|name| name.map(String::from)));
        let titles: Vec<_> = rows.into_iter().map(|row| row.reward.map_or(String::new(), |reward| format!("{}x {}", reward.count, reward.title))).collect();
        assert_eq!(titles, ["1x 통제의 고대 룬", "1x 축적의 룬", "1x 해방의 룬", "1x 사냥의 룬", "1x 마석학 유동체 (18레벨)", "1x 적응형 합금", "3x 제왕의 오브"]);
        let rows = reader.read(&same());
        assert_eq!(rows.iter().map(name).collect::<Vec<_>>(), vec![Some("맹독성 룬".to_owned()); 7]);
        let titles: Vec<_> = rows.into_iter().map(|row| row.reward.map_or(String::new(), |reward| reward.title)).collect();
        assert_eq!(titles, ["부패의 고대 룬", "발견의 고대 룬", "산산조각의 고대 룬", "거신의 고대 룬", "기계 장치의 고대 룬", "기폭의 고대 룬", "고유 장신구"]);
        // These have no such slot.
        assert!(reader.read(&two_lines()).iter().all(|row| row.carried.is_none()));
    }

    /// What the runes alone say, as on a computer that cannot read Korean.
    #[test]
    fn the_runes_say_what_it_is() {
        let reader = Reader { engine: None, ..Reader::new(false) };
        let names = |picture: &Picture| -> Vec<String> {
            let name = |row: Row| row.reward.map_or("?".into(), |reward| format!("{} {} {}", reward.count, reward.name, reward.gem.and_then(|gem| gem.level).unwrap_or(0)));
            reader.read(picture).into_iter().map(name).collect()
        };
        let alloys = ["1 Mystic Alloy 0", "1 Prismatic Alloy 0", "1 Swift Alloy 0", "1 Cyclonic Alloy 0", "1 Orb of Alchemy 0", "1 Expansive Alloy 0", "1 Protective Alloy 0", "1 Adaptive Alloy 0", "2 Runic Alloy 0"];
        assert_eq!(names(&sample()), alloys);
        let gems = ["1 Skyfall 20", "1 Triskelion Cascade 20", "1 Runic Reprieve 20", "1 Leylines 20", "1 Animus Exchange 20", "1 Healing Runes 0", "1 Skyfall 0", "1 Triskelion Cascade 0"];
        assert_eq!(names(&two_lines()), gems);
        // Something covers a rune of the first line.
        let mut picture = sample();
        for y in picture.strips()[0].lines.clone() {
            for x in picture.x(RUNES.0 + 4.0)..picture.x(RUNES.0 + RUNE_SIZE - 4.0) {
                picture.pixels[y * picture.width + x] = 0x203040;
            }
        }
        assert_eq!(names(&picture)[..2], ["?", alloys[1]]);
    }

    #[test]
    fn only_certain_runes_count() {
        let all = combinations();
        assert!(all.iter().all(|one| one.runes.len() == one.slots && one.runes.iter().all(|rune| *rune < rune_pictures().len())));
        let like = |runes: &[usize], best: f32| -> Vec<Likeness> {
            runes.iter().map(|rune| (0..rune_pictures().len()).map(|other| if other == *rune { best } else { 0.3 }).collect()).collect()
        };
        let names = |likeness: &[Likeness]| with_runes(&all, likeness).into_iter().map(|one| one.en.as_str()).collect::<Vec<_>>();
        let alloy = &all.iter().find(|one| one.en == "Mystic Alloy").unwrap().runes;
        assert_eq!(names(&like(alloy, 0.9)), ["Mystic Alloy"]);
        // Too little like it, or too much like others.
        assert!(names(&like(alloy, 0.45)).is_empty() && names(&like(alloy, 0.31)).is_empty());
        // Only the name tells these apart.
        let flux = &all.iter().find(|one| one.en == "Thaumaturgic Flux (Level 9)").unwrap().runes;
        assert!(names(&like(flux, 0.9)).len() > 10);
        assert!(names(&[]).is_empty());
    }

    #[test]
    fn reads_a_picture_of_the_game() {
        let reader = Reader::new(false);
        let picture = sample();
        let started = std::time::Instant::now();
        let rows = reader.read(&picture);
        println!("read in {:?}", started.elapsed());
        let rewards: Vec<_> = rows.into_iter().map(|row| row.reward.map(|reward| (reward.name, reward.count))).collect();
        let wanted = ["Mystic Alloy", "Prismatic Alloy", "Swift Alloy", "Cyclonic Alloy", "Orb of Alchemy", "Expansive Alloy", "Protective Alloy", "Adaptive Alloy", "Runic Alloy"];
        let wanted: Vec<_> = wanted.iter().map(|name| Some((name.to_string(), if *name == "Runic Alloy" { 2 } else { 1 }))).collect();
        assert_eq!(rewards, wanted);

        let started = std::time::Instant::now();
        let rows = reader.read(&two_lines());
        println!("gems read in {:?}", started.elapsed());
        let gems: Vec<_> = rows.into_iter().map(|row| row.reward.and_then(|reward| reward.gem.map(|gem| (reward.name, gem.ko, gem.level)))).collect();
        let high = ["Skyfall 하늘 붕괴", "Triskelion Cascade 트리스켈리온의 폭포", "Runic Reprieve 룬의 유예", "Leylines 지맥", "Animus Exchange 아니무스 교환"];
        let low = ["Healing Runes 치유 룬", "Skyfall 하늘 붕괴", "Triskelion Cascade 트리스켈리온의 폭포"];
        let wanted = high.iter().map(|gem| (gem, Some(20))).chain(low.iter().map(|gem| (gem, None)));
        let wanted: Vec<_> = wanted.map(|(gem, level)| {
            let korean = gem.find(|char: char| !char.is_ascii()).unwrap();
            Some((gem[..korean].trim().to_owned(), gem[korean..].to_owned(), level))
        }).collect();
        assert_eq!(gems, wanted);
    }

    /// Reads made-up lists, see tools: `COMBINATIONS_DIR` has pictures and truth.json.
    #[test]
    #[ignore = "needs pictures"]
    fn reads_many_pictures() {
        let folder = std::path::PathBuf::from(std::env::var_os("COMBINATIONS_DIR").unwrap());
        let truth: std::collections::BTreeMap<String, Vec<(String, u32, usize)>> = serde_json::from_slice(&std::fs::read(folder.join("truth.json")).unwrap()).unwrap();
        let english = std::env::var_os("COMBINATIONS_ENGLISH").is_some();
        let reader = Reader::new(english);
        let (mut right, mut unread, mut wrong, mut slowest, mut total) = (0, 0, 0, std::time::Duration::ZERO, std::time::Duration::ZERO);
        for (file, lines) in &truth {
            let picture = open(&folder.join(format!("{file}.png")));
            let started = std::time::Instant::now();
            let rows = reader.read(&picture);
            let took = started.elapsed();
            (slowest, total) = (slowest.max(took), total + took);
            assert_eq!(rows.len(), lines.len(), "{file}");
            for (row, (name, count, slots)) in rows.iter().zip(lines) {
                match &row.reward {
                    Some(reward) if (&reward.name, reward.count) == (name, *count) => right += 1,
                    Some(reward) => { wrong += 1; println!("WRONG {file} {name} {count} ({slots}): {reward:?}") }
                    None => { unread += 1; println!("unread {file} {name} {count} ({slots})") }
                }
            }
        }
        println!("right {right}, unread {unread}, wrong {wrong}, average {:?}, slowest {slowest:?}", total / truth.len() as u32);
        assert_eq!(wrong, 0);
    }
}
