//! The prices beside the rune combinations of an expedition.

use egui::{Align2, Color32, CornerRadius, Event, FontId, Painter, Rect, Stroke, StrokeKind, Ui, pos2, vec2};

use super::style::{BAR, BUTTON, ERROR, INSTANT, Icons, MUTED, TEXT, WARNING};
use crate::font::{self, bold};
use crate::raster::{Canvas, Raster};
use crate::runes::{About, Rating};
use crate::settings::t;

#[derive(Clone, Debug, PartialEq)]
pub enum Tag {
    Price {
        amount: f64,
        currency: &'static str,
        /// How many the amount is for.
        count: u32,
        /// Few were traded, so it may be far off.
        doubtful: bool,
        /// Worth more than the others in the list.
        best: bool,
    },
    /// Nobody can tell what this is worth, such as a random unique.
    Unpriced,
    /// The trade site has no offers.
    Unsold,
    Waiting,
    /// The name could not be read for certain.
    Unread,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Where its middle is.
    pub middle: f32,
    pub tag: Tag,
    /// The rune that this line carries on to the next remnants.
    pub rune: Option<About>,
    /// Says that this line should be chosen.
    pub advice: Option<&'static str>,
}

/// Lengths are pixels from the corner of the game window.
#[derive(Clone, Debug, PartialEq)]
pub struct Tags {
    /// See `combinations::scale`.
    pub scale: f32,
    pub lines: Vec<Line>,
    pub head: String,
    /// Which line to choose and why, and below it when to choose another one.
    pub advice: Vec<String>,
    /// The prices are older than they should be.
    pub late: bool,
}

/// Pixels of the part of the game window that has the tags.
pub struct Drawn {
    pub pixels: Vec<u32>,
    pub size: [usize; 2],
    /// From the corner of the game window.
    pub corner: [i32; 2],
    pub parts: Vec<[i32; 4]>,
}

/// Right of the lines and of the scroll bar that a long list has, and how far the tags may reach.
const LEFT: f32 = 736.0;
const WIDEST: f32 = 240.0;
/// Where the runes are that are carried on, and how far these tags may reach.
const RUNE: f32 = 898.0;
const WIDEST_RUNE: f32 = 900.0;
/// The head stands to the right of the title of the list, which never moves. It must not touch the lines:
/// they are read from the screen again and again.
const HEAD: f32 = 294.0;
const HEAD_MIDDLE: f32 = 172.0;
/// The advice grows upwards from there by this much for each further line.
const ADVICE: f32 = 25.0;

fn amount_text(amount: f64) -> String {
    match amount {
        ..0.005 => "<0.01".into(),
        100.0.. => format!("{amount:.0}"),
        1.0.. => format!("{amount:.1}"),
        _ => format!("{amount:.2}"),
    }
}

impl Tags {
    fn area(&self) -> Rect {
        let last = self.lines.last().map_or(0.0, |line| line.middle);
        let runes = !self.advice.is_empty() || self.lines.iter().any(|line| line.rune.is_some());
        let widest = if runes { WIDEST_RUNE } else { WIDEST };
        let at = |x: f32, y: f32| pos2((x * self.scale).round(), y.round());
        let above = self.advice.len().saturating_sub(1) as f32 * ADVICE;
        Rect::from_min_max(at(LEFT - HEAD, (HEAD_MIDDLE - 20.0 - above) * self.scale), at(LEFT + widest, last + 26.0 * self.scale))
    }

    /// Returns where something can be seen.
    fn show(&self, painter: &Painter, icons: &Icons) -> Vec<Rect> {
        let (scale, corner) = (self.scale, self.area().min);
        let size = |length: f32| (length * scale).round();
        let edge = CornerRadius::same(size(4.0) as u8);
        let mut parts = Vec::new();
        for Line { middle, tag, rune, advice } in &self.lines {
            let (text, font, color, currency) = match tag {
                Tag::Price { amount, currency, doubtful, best, .. } => {
                    let color = if *best { WARNING } else if *doubtful { MUTED } else { TEXT };
                    (amount_text(*amount), bold(size(24.0)), color, Some(*currency))
                }
                Tag::Unpriced => (t("시세 없음", "no price").into(), FontId::proportional(size(17.0)), MUTED, None),
                Tag::Unsold => (t("매물 없음", "none sold").into(), FontId::proportional(size(17.0)), MUTED, None),
                Tag::Waiting => ("…".into(), FontId::proportional(size(20.0)), MUTED, None),
                Tag::Unread => ("?".into(), FontId::proportional(size(20.0)), MUTED, None),
            };
            let galley = painter.layout_no_wrap(text, font, color);
            let question = matches!(tag, Tag::Price { doubtful: true, .. }).then(|| painter.layout_no_wrap("?".into(), bold(size(20.0)), MUTED));
            // "33.4 x2" alone would look as if it still had to be doubled.
            let included = match tag {
                Tag::Price { count: count @ 2.., .. } => {
                    let text = t("x# 포함", "for x#").replace('#', &count.to_string());
                    Some(painter.layout_no_wrap(text, FontId::proportional(size(16.0)), TEXT))
                }
                _ => None,
            };
            let icon = if currency.is_some() { size(30.0) } else { 0.0 };
            let after: f32 = [&question, &included].into_iter().flatten().map(|galley| galley.size().x + size(3.0)).sum();
            let width = size(8.0) + galley.size().x + icon + after + size(8.0);
            let top = (middle - corner.y - size(41.0) / 2.0).round();
            let place = Rect::from_min_size(pos2(size(LEFT) - corner.x, top), vec2(width.ceil(), size(41.0)));
            let best = matches!(tag, Tag::Price { best: true, .. });
            painter.rect_filled(place, edge, BAR);
            let line = if best { Stroke::new(size(2.0).max(1.0), WARNING) } else { Stroke::new(1.0, BUTTON) };
            painter.rect_stroke(place, edge, line, StrokeKind::Inside);
            let middle = place.center().y;
            let (wide, high) = (galley.size().x, galley.size().y);
            let mut x = place.left() + size(8.0);
            painter.galley(pos2(x, (middle - high / 2.0).round()), galley, color);
            x += wide + size(3.0);
            if let Some(currency) = currency {
                let side = size(27.0);
                icons.paint(painter, Rect::from_min_size(pos2(x.round(), (middle - side / 2.0).round()), vec2(side, side)), currency);
                x += side + size(2.0);
            }
            for galley in [question, included].into_iter().flatten() {
                let wide = galley.size().x;
                painter.galley(pos2(x.round(), (middle - galley.size().y / 2.0).round()), galley, MUTED);
                x += wide + size(3.0);
            }
            parts.push(place);
            let small = |text: &str, color| painter.layout_no_wrap(text.into(), FontId::proportional(size(15.0)), color);
            let strong = |text: &str, length, color| painter.layout_no_wrap(text.into(), bold(size(length)), color);
            let mut texts = Vec::new();
            if let Some(rune) = rune {
                let color = match rune.rating {
                    Rating::Best => WARNING,
                    Rating::Good | Rating::Fair => INSTANT,
                    Rating::Plain => MUTED,
                    Rating::Bad => ERROR,
                };
                texts.push(strong(&format!("→ {}", rune.name), 19.0, color));
                texts.push(small(rune.effect, if rune.rating > Rating::Plain { TEXT } else { MUTED }));
            }
            if let Some(advice) = advice {
                texts.push(strong(advice, 15.0, WARNING));
            }
            if texts.is_empty() {
                continue;
            }
            let wide: f32 = texts.iter().map(|text| text.size().x + size(9.0)).sum();
            let left = if rune.is_some() { size(RUNE) - corner.x } else { place.right() + size(8.0) };
            let place = Rect::from_min_size(pos2(left, top), vec2((wide + size(9.0)).ceil(), size(41.0)));
            painter.rect_filled(place, edge, BAR);
            let line = if advice.is_some() { Stroke::new(size(2.0).max(1.0), WARNING) } else { Stroke::new(1.0, BUTTON) };
            painter.rect_stroke(place, edge, line, StrokeKind::Inside);
            let mut x = place.left() + size(9.0);
            for text in texts {
                let wide = text.size();
                painter.galley(pos2(x.round(), (place.center().y - wide.y / 2.0).round()), text, TEXT);
                x += wide.x + size(9.0);
            }
            parts.push(place);
        }
        if !self.advice.is_empty() {
            let galleys = self.advice.iter().enumerate().map(|(index, text)| match index {
                0 => painter.layout_no_wrap(text.clone(), bold(size(16.0)), WARNING),
                _ => painter.layout_no_wrap(text.clone(), FontId::proportional(size(15.0)), TEXT),
            });
            let galleys: Vec<_> = galleys.collect();
            let wide = galleys.iter().map(|galley| galley.size().x).fold(0.0, f32::max) + size(18.0);
            let high = size(30.0) + size(ADVICE) * (galleys.len() - 1) as f32;
            let bottom = ((HEAD_MIDDLE + 15.0) * scale - corner.y).round();
            let place = Rect::from_min_size(pos2(size(LEFT) - corner.x, bottom - high), vec2(wide.ceil(), high));
            painter.rect_filled(place, edge, BAR);
            for (index, galley) in galleys.into_iter().enumerate() {
                let middle = place.top() + size(15.0) + size(ADVICE) * index as f32;
                painter.galley(pos2(place.left() + size(9.0), (middle - galley.size().y / 2.0).round()), galley, TEXT);
            }
            parts.push(place);
        }
        {
            let middle = HEAD_MIDDLE * scale - corner.y;
            let color = if self.late { WARNING } else { MUTED };
            let galley = painter.layout_no_wrap(self.head.clone(), FontId::proportional(size(17.0)), color);
            let wide = vec2(galley.size().x + size(16.0), size(30.0));
            let place = Align2::RIGHT_CENTER.anchor_size(pos2(size(LEFT - 26.0) - corner.x, middle.round()), wide);
            let place = Rect::from_min_size(place.min.round(), wide.ceil());
            painter.rect_filled(place, edge, BAR);
            painter.galley((place.center() - galley.size() / 2.0).round(), galley, color);
            parts.push(place);
        }
        parts
    }
}

/// Draws them without a window of egui.
pub struct Brush {
    egui: egui::Context,
    raster: Raster,
    icons: Icons,
}

impl Brush {
    pub fn new() -> Self {
        let egui = egui::Context::default();
        font::install(&egui);
        egui.set_visuals(egui::Visuals::dark());
        let icons = Icons::load(&egui, Some(core_types::Game::Poe2));
        Self { egui, raster: Raster::default(), icons }
    }

    pub fn draw(&mut self, tags: &Tags) -> Drawn {
        let area = tags.area();
        let [width, height] = [area.width() as usize, area.height() as usize];
        let (mut pixels, mut parts) = (vec![0; width * height], Vec::new());
        let screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), area.size()));
        let mut input = egui::RawInput { screen_rect, events: Vec::<Event>::new(), ..Default::default() };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(1.0);
        let mut output = self.egui.run_ui(input, |ui: &mut Ui| parts = tags.show(ui.painter(), &self.icons));
        let shapes = self.egui.tessellate(output.shapes, output.pixels_per_point);
        self.raster.update_textures(&mut output.textures_delta);
        let mut canvas = Canvas { pixels: &mut pixels, width, height };
        self.raster.paint(&mut canvas, &shapes, output.pixels_per_point, Color32::BLACK);
        self.raster.free_textures(&mut output.textures_delta);
        let whole = |part: &Rect| [part.left(), part.top(), part.right(), part.bottom()].map(|at| at.round() as i32);
        Drawn { pixels, size: [width, height], corner: [area.left() as i32, area.top() as i32], parts: parts.iter().map(whole).collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_every_digit_that_matters() {
        assert_eq!([0.001, 0.046, 1.0, 33.42, 331.4].map(amount_text), ["<0.01", "0.05", "1.0", "33.4", "331"]);
    }

    #[test]
    fn stay_inside_their_picture() {
        let price = |amount, currency| Tag::Price { amount, currency, count: 1, doubtful: false, best: false };
        let tags = |scale: f32| Tags {
            scale,
            lines: [price(6.9, "exalted"), price(1.3, "divine"), Tag::Unpriced, Tag::Unread, Tag::Waiting, price(1234.0, "exalted"),
                Tag::Price { amount: 8.3, currency: "exalted", count: 10, doubtful: true, best: false },
                Tag::Price { amount: 18.5, currency: "divine", count: 2, doubtful: false, best: true }]
                .into_iter().enumerate().map(|(index, tag)| Line { middle: (226.0 + 62.1 * index as f32) * scale, tag, rune: None, advice: None }).collect(),
            head: "09:42 시세 · 3분 전".into(),
            advice: Vec::new(),
            late: false,
        };
        let mut brush = Brush::new();
        for scale in [0.6, 1.0, 1.5] {
            let drawn = brush.draw(&tags(scale));
            assert_eq!(drawn.pixels.len(), drawn.size[0] * drawn.size[1]);
            assert_eq!(drawn.parts.len(), 9);
            for [left, top, right, bottom] in &drawn.parts {
                assert!(*left >= 0 && *top >= 0 && *right <= drawn.size[0] as i32 && *bottom <= drawn.size[1] as i32, "{left} {top} {right} {bottom}");
            }
            // The tags must not cover the names, which are looked at again and again.
            let names_end = (700.0 * scale) as i32 - drawn.corner[0];
            assert!(drawn.parts[..8].iter().all(|part| part[0] > names_end));
            // The longest texts that there are.
            let mut tags = tags(scale);
            for (index, line) in tags.lines.iter_mut().enumerate() {
                line.rune = crate::runes::about(13 + index, true);
                line.rune.as_mut().unwrap().effect = "reflects curses, shock and chill";
                line.advice = Some("take the reward");
            }
            let title = crate::combinations::tests::longest_title();
            tags.advice = vec![
                format!("Choose: {title} — no rune is worth carrying on"),
                format!("Opulent Rune does not stack · if you have it, or at the last remnant → {title}"),
            ];
            let drawn = brush.draw(&tags);
            assert_eq!(drawn.parts.len(), 18);
            for [left, top, right, bottom] in &drawn.parts {
                assert!(*left >= 0 && *top >= 0 && *right <= drawn.size[0] as i32 && *bottom <= drawn.size[1] as i32, "{left} {top} {right} {bottom} {:?}", drawn.size);
            }
            // The runes must not cover the prices.
            assert!(drawn.parts[..16].chunks_exact(2).all(|parts| parts[0][2] <= parts[1][0]), "{:?}", drawn.parts);
        }
    }
}
