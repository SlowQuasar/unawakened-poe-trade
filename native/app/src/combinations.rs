//! Reads the list of rune combinations of an expedition from a picture of the game. The game has no
//! other way to tell what is in it.
//!
//! Three things keep wrong names out: the runes are cut away before the text is read, every reward
//! needs a known number of runes, and a name that fits two rewards equally well counts as unread.

use std::ops::Range;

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

    /// The lines of the list. Each is a bright strip of paper; the page between them is darker.
    fn strips(&self) -> Vec<Range<usize>> {
        let columns = self.x(520.0)..self.x(700.0);
        // Letters never cover nine tenths of it.
        let bright: Vec<u8> = (0..self.height)
            .map(|y| {
                let mut line: Vec<u8> = columns.clone().map(|x| gray(self.at(x, y))).collect();
                let at = line.len() * 9 / 10;
                if line.is_empty() { 0 } else { *line.select_nth_unstable(at).1 }
            })
            .collect();
        let mut strips = Vec::new();
        let mut start = None;
        for y in 0..=self.height {
            match (bright.get(y).is_some_and(|light| *light >= 215), start) {
                (true, None) => start = Some(y),
                (false, Some(from)) => {
                    // One that is half scrolled out cannot be read.
                    if (38.0..58.0).contains(&((y - from) as f32 / self.scale)) {
                        strips.push(from..y);
                    }
                    start = None;
                }
                _ => {}
            }
        }
        strips
    }

    /// How many runes are at the start of a strip. Each has a coloured frame.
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
            framed(left) + framed(left + 44.0) > 1.3
        };
        (0..MOST_RUNES).take_while(is_rune).count()
    }

    /// Whether the text of the list is no longer what it was in `before`. `now` has only the part `names`
    /// of it.
    pub fn changed(&self, now: &Picture, names: &Names) -> bool {
        if (now.width, now.height) != (names.columns.len(), names.lines.len()) {
            return true;
        }
        let (mut seen, mut other) = (0, 0);
        for y in (0..now.height).step_by(2) {
            for x in (0..now.width).step_by(2) {
                let before = gray(self.at(x + names.columns.start, y + names.lines.start));
                seen += 1;
                other += usize::from(before.abs_diff(gray(now.at(x, y))) > 60);
            }
        }
        // A light that moves over the paper is no change.
        other * 100 > seen
    }

    /// The part that shows whether the list is still there.
    pub fn names(&self, rows: &[Row]) -> Names {
        let lines = rows.first().map_or(0, |row| row.lines.start)..rows.last().map_or(0, |row| row.lines.end);
        Names { columns: self.x(520.0)..self.x(700.0), lines }
    }
}

/// In pixels of the picture.
#[derive(Clone, Debug)]
pub struct Names {
    pub columns: Range<usize>,
    pub lines: Range<usize>,
}

/// The names below each other on white, so that there is nothing else to read.
struct Sheet {
    pixels: Vec<u8>,
    width: usize,
    height: usize,
}

const SHEET_WIDTH: usize = 900;
const MARGIN: usize = 16;

fn sheet(picture: &Picture, strips: &[(Range<usize>, usize)], size: usize) -> Sheet {
    let line = size + MARGIN;
    let (width, height) = (SHEET_WIDTH, line * strips.len() + MARGIN);
    let mut pixels = vec![246; width * height];
    for (index, (strip, runes)) in strips.iter().enumerate() {
        let pad = picture.scale * 4.0;
        let lines = strip.start + pad as usize..strip.end - (pad * 0.75) as usize;
        let columns = picture.x(RUNES.0 + RUNES.1 * *runes as f32 - 2.0)..picture.x(TEXT_END);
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
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reward {
    /// In English, as poe.ninja knows it.
    pub name: String,
    pub count: u32,
}

/// A line of the list.
#[derive(Clone, Debug)]
pub struct Row {
    /// In pixels of the picture.
    pub lines: Range<usize>,
    /// None: it could not be read for certain.
    pub reward: Option<Reward>,
}

pub struct Reader {
    engine: OcrEngine,
    english: bool,
    all: Vec<Combination>,
}

impl Reader {
    /// None: Windows cannot read this language.
    pub fn new(english: bool) -> Option<Self> {
        let language = Language::CreateLanguage(&HSTRING::from(if english { "en" } else { "ko" })).ok()?;
        // Every language that Windows reads includes the Latin letters.
        let engine = match OcrEngine::TryCreateFromLanguage(&language) {
            Err(_) if english => OcrEngine::TryCreateFromUserProfileLanguages(),
            engine => engine,
        }
        .ok()?;
        Some(Self { engine, english, all: combinations() })
    }

    pub fn english(&self) -> bool {
        self.english
    }

    /// Empty: the list is not open.
    pub fn read(&self, picture: &Picture) -> Vec<Row> {
        let strips: Vec<_> = picture.strips().into_iter().map(|strip| (picture.runes(&strip), strip)).map(|(runes, strip)| (strip, runes)).collect();
        // Other windows have bright strips too, but no runes on them.
        if !strips.iter().any(|(_, runes)| *runes >= 2) {
            return Vec::new();
        }
        let mut rows: Vec<Row> = strips.iter().map(|(strip, _)| Row { lines: strip.clone(), reward: None }).collect();
        // What cannot be read in one size often can in another.
        for size in [48, 36, 64] {
            let open: Vec<usize> = (0..rows.len()).filter(|index| rows[*index].reward.is_none() && strips[*index].1 > 0).collect();
            if open.is_empty() {
                break;
            }
            let wanted: Vec<_> = open.iter().map(|index| strips[*index].clone()).collect();
            let texts = self.texts(&sheet(picture, &wanted, size), size + MARGIN, open.len());
            for (index, text) in open.into_iter().zip(texts) {
                rows[index].reward = find(&self.all, self.english, &text, strips[index].1);
            }
        }
        rows
    }

    /// What is written in each line of the sheet.
    fn texts(&self, sheet: &Sheet, line: usize, count: usize) -> Vec<String> {
        let mut texts = vec![String::new(); count];
        let read = || -> windows::core::Result<Vec<(f32, String)>> {
            let writer = DataWriter::new()?;
            writer.WriteBytes(&sheet.pixels)?;
            let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&writer.DetachBuffer()?, BitmapPixelFormat::Gray8, sheet.width as i32, sheet.height as i32)?;
            let mut lines = Vec::new();
            for line in self.engine.RecognizeAsync(&bitmap)?.join()?.Lines()? {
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
    // "Chaos Orb" is also the end of "Greater Chaos Orb", whose start may have been lost. So nothing but
    // the count may stand before it.
    let partner = all.iter().filter(|one| one.slots == slots).map(name).any(|other| other != *known && other.ends_with(known.as_str()));
    let before = read.len().saturating_sub(letters(known).len());
    if partner && (count(text).is_none() || !(1..=3).contains(&before)) {
        return None;
    }
    let mut counts: Vec<u32> = all.iter().filter(|one| one.slots == slots && name(one) == *known).map(|one| one.count).collect();
    counts.dedup();
    let count = match counts[..] {
        [only] => only,
        _ => count(text).filter(|count| counts.contains(count))?,
    };
    Some(Reward { name: one.en.clone(), count })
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

    #[test]
    fn finds_the_lines_and_their_runes() {
        let picture = sample();
        let strips = picture.strips();
        assert_eq!(strips.iter().map(|strip| picture.runes(strip)).collect::<Vec<_>>(), [5, 5, 4, 4, 3, 3, 3, 3, 3]);
        let dark = Picture { pixels: vec![0x303030; 720 * 750], width: 720, height: 750, scale: 1.0 };
        assert!(dark.strips().is_empty());
        let white = Picture { pixels: vec![0xFFFFFF; 720 * 750], ..dark };
        assert!(white.strips().is_empty());
    }

    #[test]
    fn sees_when_the_list_changes() {
        let picture = sample();
        let rows: Vec<_> = picture.strips().into_iter().map(|lines| Row { lines, reward: None }).collect();
        let names = picture.names(&rows);
        let part = |from: &Picture, down: usize| {
            let pixels = names.lines.clone().flat_map(|y| names.columns.clone().map(move |x| from.at(x, y + down))).collect();
            Picture { pixels, width: names.columns.len(), height: names.lines.len(), scale: from.scale }
        };
        assert!(!picture.changed(&part(&picture, 0), &names));
        // Scrolled by one line.
        assert!(picture.changed(&part(&picture, 62), &names));
        let lighter = Picture { pixels: picture.pixels.iter().map(|pixel| pixel | 0x0F0F0F).collect(), ..sample() };
        assert!(!picture.changed(&part(&lighter, 0), &names));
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
    }

    #[test]
    fn reads_a_picture_of_the_game() {
        // Only where Windows has Korean.
        let Some(reader) = Reader::new(false) else { return };
        let picture = sample();
        let started = std::time::Instant::now();
        let rows = reader.read(&picture);
        println!("read in {:?}", started.elapsed());
        let rewards: Vec<_> = rows.into_iter().map(|row| row.reward.map(|reward| (reward.name, reward.count))).collect();
        let wanted = ["Mystic Alloy", "Prismatic Alloy", "Swift Alloy", "Cyclonic Alloy", "Orb of Alchemy", "Expansive Alloy", "Protective Alloy", "Adaptive Alloy", "Runic Alloy"];
        let wanted: Vec<_> = wanted.iter().map(|name| Some((name.to_string(), if *name == "Runic Alloy" { 2 } else { 1 }))).collect();
        assert_eq!(rewards, wanted);
    }

    /// Reads made-up lists, see tools: `COMBINATIONS_DIR` has pictures and truth.json.
    #[test]
    #[ignore = "needs pictures"]
    fn reads_many_pictures() {
        let folder = std::path::PathBuf::from(std::env::var_os("COMBINATIONS_DIR").unwrap());
        let truth: std::collections::BTreeMap<String, Vec<(String, u32, usize)>> = serde_json::from_slice(&std::fs::read(folder.join("truth.json")).unwrap()).unwrap();
        let english = std::env::var_os("COMBINATIONS_ENGLISH").is_some();
        let reader = Reader::new(english).unwrap();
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
