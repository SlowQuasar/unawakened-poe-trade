//! What is searched for: the name of the item, its properties and its modifiers.

use std::collections::HashMap;
use std::sync::Arc;
use egui::{Align, Color32, CornerRadius, FontId, Frame, Galley, Id, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, Ui, Vec2, pos2, vec2};
use egui::text::{LayoutJob, TextFormat};
use core_types::{Affix, StatKind, StatLine};
use item::{ParsedItem, Rarity};
use crate::filters::{Filters, Property, PropertyRow, StatRow};
use crate::font::bold;
use crate::pictures;
use crate::platform;
use crate::settings::t;
use super::style::{BAR, CHOSEN, CORRUPTED, FAINT, MUTED, PANEL, PREFIX, SUFFIX, TEXT, UNIQUE, WARNING, heading, muted};

const NUMBER_WIDTH: f32 = 48.0;
/// State of the number inputs.
#[derive(Default)]
pub(super) struct Fields {
    /// The text being typed, which may not be a number yet.
    pub(super) editing: Option<(Id, String)>,
    /// Where the pointer was when the wheel last scrolled the page. A field that
    /// slides under a resting pointer must not take the wheel.
    pub(super) scrolled_at: Option<Pos2>,
    pub(super) submit: bool,
    /// The modifiers are folded away.
    pub(super) collapsed: bool,
}

impl Fields {
    /// Returns true when the value changed.
    pub(super) fn number(&mut self, ui: &mut Ui, id: Id, hint: &str, value: &mut Option<f64>, start: f64) -> bool {
        let shown = value.map(|value| value.to_string()).unwrap_or_default();
        let mut text = match &self.editing {
            Some((editing, text)) if *editing == id && ui.memory(|m| m.has_focus(id)) => text.clone(),
            _ => shown,
        };
        let field = egui::TextEdit::singleline(&mut text)
            .id(id)
            .hint_text(hint)
            .align(egui::Align2::CENTER_CENTER)
            .desired_width(NUMBER_WIDTH - 8.0);
        let response = ui.add_sized([NUMBER_WIDTH, 22.0], field);
        if response.clicked() || response.gained_focus() {
            platform::focus_overlay();
        }
        let mut changed = false;
        if response.changed() {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                (*value, changed) = (None, true);
            } else if let Some(number) = trimmed.parse().ok().filter(|number: &f64| number.is_finite()) {
                (*value, changed) = (Some(number), true);
            }
        }
        if response.has_focus() {
            self.editing = Some((id, text));
        } else if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.submit = true;
        }

        let pointer = ui.input(|i| i.pointer.hover_pos());
        if response.contains_pointer() && pointer != self.scrolled_at {
            let notches = wheel(ui);
            if notches != 0.0 {
                let old = value.unwrap_or(start);
                let step = if old.fract() != 0.0 && old.abs() < 10.0 { 0.1 } else { (old.abs() / 50.0).round().max(1.0) };
                *value = Some(((old + notches * step) * 100.0).round() / 100.0);
                self.editing = None;
                changed = true;
            }
            // Keep the page still, including the rest of a smooth scroll.
            ui.input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
        }
        changed
    }
}

/// Wheel notches this frame, up is positive.
fn wheel(ui: &Ui) -> f64 {
    ui.input(|i| {
        i.events
            .iter()
            .map(|event| match event {
                egui::Event::MouseWheel { delta, .. } if delta.y != 0.0 => f64::from(delta.y.signum()),
                _ => 0.0,
            })
            .sum()
    })
}

/// What is searched for, and whether corrupted items count.
pub(super) fn name_bar(ui: &mut Ui, item: &ParsedItem, filters: &mut Filters) {
    let color = match item.rarity {
        Some(Rarity::Unique) => UNIQUE,
        Some(Rarity::Gem) => Color32::from_rgb(79, 209, 197),
        _ => TEXT,
    };
    let unique = item.rarity == Some(Rarity::Unique);
    let exact = filters.base_enabled || !filters.base_optional();
    let label = match exact {
        _ if unique => &item.name,
        true => &item.base_type,
        // Every base of this kind.
        false => &item.item_class,
    };
    Frame::new().fill(BAR).corner_radius(4).inner_margin(Margin::symmetric(4, 3)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let edge = if exact { MUTED } else { BAR };
            let text = RichText::new(label).font(bold(15.0)).color(color);
            let button = egui::Button::new(text).fill(BAR).stroke(Stroke::new(1.0, edge)).truncate();
            let width = ui.available_width() - 120.0;
            let clicked = ui
                .scope(|ui| {
                    ui.set_max_width(width);
                    ui.add(button).clicked()
                })
                .inner;
            if clicked && filters.base_optional() {
                filters.base_enabled = !filters.base_enabled;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(corrupted) = &mut filters.corrupted {
                    let (text, color) = match (corrupted.enabled, corrupted.value) {
                        (true, true) => (t("타락", "Corrupted"), CORRUPTED),
                        (true, false) => (t("타락되지 않은", "Not corrupted"), FAINT),
                        (false, _) => (t("타락 무관", "Corrupted or not"), FAINT),
                    };
                    let button = egui::Button::new(RichText::new(text).color(color)).fill(BAR).stroke(Stroke::NONE);
                    if ui.add(button).clicked() {
                        corrupted.enabled = !corrupted.enabled;
                    }
                }
            });
        });
    });
}

/// A small button for a basic property; its number can be edited in place.
fn chip(ui: &mut Ui, fields: &mut Fields, id: Id, row: &mut PropertyRow) {
    let ranged = row.max.is_some() || row.property == Property::MapTier;
    let font = egui::TextStyle::Button.resolve(ui.style());
    let label = ui.painter().layout_no_wrap(row.property.label().into(), font, TEXT).size().x;
    // The frame would break between its text and its number instead of moving to the next line.
    if ui.available_size_before_wrap().x < label + 24.0 + NUMBER_WIDTH * if ranged { 2.3 } else { 1.0 } {
        ui.end_row();
    }
    let edge = if row.enabled { MUTED } else { BAR };
    Frame::new().fill(BAR).corner_radius(4).stroke(Stroke::new(1.0, edge)).inner_margin(Margin { left: 8, right: 2, top: 0, bottom: 0 }).show(
        ui,
        |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.set_min_height(24.0);
            let color = if row.enabled { TEXT } else { MUTED };
            let text = egui::Button::new(RichText::new(row.property.label()).color(color)).frame(false).min_size(vec2(0.0, 24.0));
            if ui.add(text).clicked() {
                row.enabled = !row.enabled;
            }
            let mut changed = fields.number(ui, id.with("min"), t("최소", "min"), &mut row.min, row.value);
            if ranged {
                ui.label(muted("-"));
                changed |= fields.number(ui, id.with("max"), t("최대", "max"), &mut row.max, row.value);
            }
            row.enabled |= changed;
        },
    );
}

pub(super) fn chips(ui: &mut Ui, filters: &mut Filters, fields: &mut Fields) {
    if filters.properties.is_empty() && filters.flags.iter().all(|flag| flag.hidden) && filters.totals.is_empty() && filters.stats.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for (index, row) in filters.properties.iter_mut().enumerate().filter(|(_, row)| row.property.is_basic()) {
            chip(ui, fields, Id::unique(("property", index)), row);
        }
        let switch = |ui: &mut Ui, label: &str, on: bool| {
            let (edge, color) = if on { (MUTED, TEXT) } else { (BAR, MUTED) };
            let button = egui::Button::new(RichText::new(label).color(color)).fill(BAR).stroke(Stroke::new(1.0, edge));
            ui.add(button.min_size(vec2(0.0, 24.0)))
        };
        if let Some(on) = filters.base {
            let hint = match filters.normal() {
                true => t("일반 등급 매물끼리만 비교합니다", "Compares only normal items"),
                false => t("옵션은 빼고 베이스의 값만 찾습니다", "Leaves the modifiers out and prices the base"),
            };
            if switch(ui, t("베이스", "Base"), on).on_hover_text(hint).clicked() {
                filters.switch_base();
                // The fields belong to other conditions now.
                fields.editing = None;
            }
        }
        for flag in filters.flags.iter_mut().filter(|flag| !flag.hidden) {
            if switch(ui, &flag.label, flag.enabled).clicked() {
                flag.enabled = !flag.enabled;
            }
        }
        let own = filters.properties.iter().filter(|row| !row.property.is_basic()).map(|row| row.enabled);
        let rows: Vec<bool> = own.chain(filters.totals.iter().chain(&filters.stats).map(|row| row.enabled)).collect();
        if rows.is_empty() {
            return;
        }
        let selected = rows.iter().filter(|enabled| **enabled).count();
        let text = match (selected, t("ko", "en")) {
            (0, _) => t("옵션 미선택", "No modifiers chosen").to_owned(),
            (_, "en") => format!("{selected} of {} modifiers", rows.len()),
            _ => format!("옵션 {}개 중 {selected}개 선택", rows.len()),
        };
        let edge = if selected > 0 { MUTED } else { BAR };
        let arrow = if fields.collapsed { "▼" } else { "▲" };
        let button = egui::Button::new(format!("{text}  {arrow}")).fill(BAR).stroke(Stroke::new(1.0, edge));
        if ui.add(button.min_size(vec2(0.0, 24.0))).clicked() {
            fields.collapsed = !fields.collapsed;
        }
    });
}

/// A checkbox whose whole label can be clicked. Ticked rows stand out. The note follows the text, smaller.
pub(super) fn check(ui: &mut Ui, enabled: &mut bool, usable: bool, text: String, note: Option<&str>) {
    const BOX: f32 = 15.0;
    const GAP: f32 = 8.0;
    let width = ui.available_width();
    let color = match (*enabled, usable) {
        (true, _) => TEXT,
        (false, true) => MUTED,
        (false, false) => FAINT,
    };
    let mut job = LayoutJob::simple(text, FontId::proportional(14.0), color, width - BOX - GAP);
    if let Some(note) = note {
        let format = TextFormat { font_id: FontId::proportional(12.0), color: MUTED, valign: Align::Center, ..Default::default() };
        job.append(&format!("({note})"), 6.0, format);
    }
    let galley = ui.painter().layout_job(job);
    let size = vec2(width, galley.size().y.max(24.0));
    let sense = if usable { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    if response.clicked() {
        *enabled = !*enabled;
    }
    let mark = Rect::from_center_size(pos2(rect.left() + BOX / 2.0, rect.center().y), vec2(BOX, BOX));
    let radius = CornerRadius::same(2);
    if *enabled {
        ui.painter().rect_filled(mark, radius, CHOSEN);
        let at = |x: f32, y: f32| mark.min + vec2(x, y);
        let stroke = Stroke::new(2.0, PANEL);
        ui.painter().line_segment([at(3.5, 7.5), at(6.5, 10.5)], stroke);
        ui.painter().line_segment([at(6.5, 10.5), at(11.5, 4.5)], stroke);
    } else {
        let edge = if usable && response.hovered() { CHOSEN } else { FAINT };
        ui.painter().rect_stroke(mark, radius, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    }
    let text_at = pos2(rect.left() + BOX + GAP, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(text_at, galley, color);
}

fn property_row(ui: &mut Ui, fields: &mut Fields, index: usize, row: &mut PropertyRow) {
    let numbers = Some((&mut row.min, &mut row.max, row.value));
    let id = Id::unique(("property", index));
    filter_row(ui, fields, id, row.property.text(row.value), &mut row.enabled, true, numbers, Labels::none());
}

/// The pictures on the screen, by address.
pub(super) type Pictures = HashMap<&'static str, TextureHandle>;

/// Returns the English name of the unique that was clicked.
pub(super) fn unique_picker(ui: &mut Ui, item: &ParsedItem, candidates: &[(String, String)], pictures: &mut Pictures) -> Option<String> {
    let mut picked = None;
    Frame::new().fill(BAR).corner_radius(4).inner_margin(8).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(match t("ko", "en") {
            "en" => format!("Unidentified {}. Which one is it?", item.base_type),
            _ => format!("미확인 {}입니다. 어떤 아이템인가요?", item.base_type),
        });
    });
    let addresses: Vec<_> = candidates.iter().map(|(_, ref_name)| pictures::address(item.game, ref_name)).collect();
    pictures::fetch(ui.ctx(), addresses.iter().copied().flatten());
    let mut rows = candidates.iter().zip(addresses);
    egui::ScrollArea::vertical().id_salt("uniques").auto_shrink([false, true]).show(ui, |ui| {
        for _ in 0..candidates.len().div_ceil(2) {
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 14.0) / 2.0;
                for ((name, ref_name), address) in rows.by_ref().take(2) {
                    let button = ui.add_sized([width, 60.0], egui::Button::new(""));
                    let inside = button.rect.shrink(6.0);
                    let place = Rect::from_min_size(inside.min, Vec2::splat(inside.height()));
                    if let Some(address) = address {
                        if !pictures.contains_key(address)
                            && let Some(picture) = pictures::get(address)
                        {
                            pictures.insert(address, ui.ctx().load_texture(address, picture, egui::TextureOptions::LINEAR));
                        }
                        if let Some(picture) = pictures.get(address) {
                            let size = picture.resolution_vec2();
                            let size = size * (place.width() / size.max_elem());
                            egui::Image::new((picture.id(), size)).paint_at(ui, Rect::from_center_size(place.center(), size));
                        }
                    }
                    let left = place.right() + 10.0;
                    let text = ui.painter().layout(name.clone(), FontId::proportional(14.0), TEXT, inside.right() - left);
                    ui.painter().galley(pos2(left, inside.center().y - text.size().y / 2.0), text, TEXT);
                    if button.clicked() {
                        picked = Some(ref_name.clone());
                    }
                }
            });
        }
    });
    picked
}

/// The headings of the modifiers, in the order they are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    Total,
    Pseudo,
    Enchant,
    Rune,
    Skill,
    Imbued,
    Implicit,
    Unique,
    Prefix,
    Suffix,
    Both,
    /// The game did not say what it is.
    Explicit,
}

impl Group {
    fn of(line: &StatLine) -> Self {
        match (line.kind, line.affix) {
            (StatKind::Pseudo, _) => Self::Pseudo,
            (StatKind::Enchant, _) => Self::Enchant,
            (StatKind::Rune, _) => Self::Rune,
            (StatKind::Skill, _) => Self::Skill,
            (StatKind::Imbued, _) => Self::Imbued,
            (StatKind::Implicit, _) => Self::Implicit,
            (_, Some(Affix::Unique)) => Self::Unique,
            (_, Some(Affix::Prefix)) => Self::Prefix,
            (_, Some(Affix::Suffix)) => Self::Suffix,
            (_, Some(Affix::Both)) => Self::Both,
            (_, None) => Self::Explicit,
        }
    }

    fn style(self) -> (&'static str, Color32) {
        match self {
            Self::Total => (t("유사 (합계)", "Pseudo (totals)"), TEXT),
            Self::Pseudo => (t("유사 속성", "Pseudo"), TEXT),
            Self::Enchant => (t("인챈트", "Enchant"), Color32::from_rgb(195, 218, 254)),
            Self::Rune => (t("룬", "Rune"), Color32::from_rgb(129, 230, 217)),
            Self::Skill => (t("스킬", "Skill"), MUTED),
            Self::Imbued => (t("각인된", "Imbued"), MUTED),
            Self::Implicit => (t("고정", "Implicit"), MUTED),
            Self::Unique => (t("고유", "Unique"), UNIQUE),
            Self::Prefix => (t("접두어", "Prefix"), PREFIX),
            Self::Suffix => (t("접미어", "Suffix"), SUFFIX),
            Self::Both => (t("접두어 + 접미어", "Prefix + suffix"), MUTED),
            Self::Explicit => (t("부여된 속성", "Explicit"), MUTED),
        }
    }

    /// How many modifiers there are, which may have several lines each.
    fn count(self, item: &ParsedItem) -> Option<usize> {
        let affix = match self {
            Self::Prefix => Affix::Prefix,
            Self::Suffix => Affix::Suffix,
            _ => return None,
        };
        Some(item.modifiers.iter().filter(|modifier| modifier.affix() == Some(affix)).count())
    }
}

/// What a modifier is besides its group, as a small label.
fn special(kind: StatKind) -> Option<(&'static str, Color32, Color32)> {
    Some(match kind {
        StatKind::Fractured => (t("분열된", "fractured"), Color32::from_rgb(251, 211, 141), Color32::BLACK),
        StatKind::Crafted => (t("제작된", "crafted"), Color32::from_rgb(49, 130, 206), Color32::WHITE),
        StatKind::Desecrated => (t("훼손된", "desecrated"), Color32::from_rgb(47, 133, 90), Color32::WHITE),
        StatKind::Veiled => (t("장막", "veiled"), Color32::from_rgb(85, 60, 154), Color32::WHITE),
        _ => return None,
    })
}

/// The label of a kind that can be left open: any, or only this one.
fn choice(kind: StatKind) -> Option<(&'static str, &'static str)> {
    Some(match kind {
        StatKind::Fractured => (t("분열 무관", "fractured or not"), t("분열만", "fractured only")),
        StatKind::Crafted => (t("제작 무관", "crafted or not"), t("제작만", "crafted only")),
        StatKind::Desecrated => (t("훼손 무관", "desecrated or not"), t("훼손만", "desecrated only")),
        _ => return None,
    })
}

/// The labels between a modifier and its numbers.
struct Labels {
    /// Its text, the width kept for it, color, and whether it is filled.
    special: Option<(Arc<Galley>, f32, Color32, bool)>,
    /// The special label is a button. What it does.
    hint: Option<&'static str>,
    tier: Option<Arc<Galley>>,
    /// Stands behind the text instead.
    note: Option<String>,
}

impl Labels {
    fn new(ui: &Ui, row: &StatRow) -> Self {
        let line = &row.line;
        let layout = |text: String, color| ui.painter().layout_no_wrap(text, FontId::proportional(12.0), color);
        Self {
            special: special(line.kind).map(|(text, fill, color)| match row.any_kind.zip(choice(line.kind)) {
                Some((is_any, (any, only))) => {
                    let (any, only) = (layout(any.into(), TEXT), layout(only.into(), color));
                    // Switching must not move or resize anything.
                    let width = any.size().x.max(only.size().x);
                    (if is_any { any } else { only }, width, fill, !is_any)
                }
                None => {
                    let text = layout(text.into(), color);
                    let width = text.size().x;
                    (text, width, fill, true)
                }
            }),
            hint: row.any_kind.map(|any| match any {
                true if !row.enabled => t("같은 옵션이면 종류와 상관없이 찾습니다. 누르면 이 조건을 켭니다.", "Finds this modifier of any kind. Click to use this condition."),
                false if !row.enabled => t("이 종류로 붙은 옵션만 찾습니다. 누르면 이 조건을 켭니다.", "Finds only this kind. Click to use this condition."),
                true => t("같은 옵션이면 종류와 상관없이 찾습니다. 누르면 이 종류만 찾습니다.", "Finds this modifier of any kind. Click to find only this kind."),
                false => t("이 종류로 붙은 옵션만 찾습니다. 누르면 종류와 상관없이 찾습니다.", "Finds only this kind. Click to find the modifier of any kind."),
            }),
            tier: line.tier.map(|tier| layout(format!("T{tier}"), if tier == 1 { WARNING } else { MUTED })),
            note: row.note.clone(),
        }
    }

    fn none() -> Self {
        Self { special: None, hint: None, tier: None, note: None }
    }

    fn width(&self) -> f32 {
        let special = self.special.as_ref().map_or(0.0, |(_, width, ..)| width + 14.0);
        special + self.tier.as_ref().map_or(0.0, |text| text.size().x + 6.0)
    }

    /// Whether the special label was clicked.
    fn show(self, ui: &mut Ui, id: Id) -> bool {
        let mut clicked = false;
        let (rect, _) = ui.allocate_exact_size(vec2(self.width(), 24.0), Sense::hover());
        let mut x = rect.left();
        let at = |x: f32, text: &Galley| pos2(x, rect.center().y - text.size().y / 2.0);
        if let Some((text, width, color, filled)) = self.special {
            let size = vec2(width + 8.0, text.size().y + 2.0);
            let place = Rect::from_min_size(at(x, &text) - vec2(0.0, 1.0), size);
            let hovered = self.hint.is_some_and(|hint| {
                let area = Rect::from_x_y_ranges(place.x_range(), rect.y_range());
                let button = ui.interact(area, id, Sense::click()).on_hover_text(hint);
                clicked = button.clicked();
                button.hovered()
            });
            if filled {
                ui.painter().rect_filled(place, CornerRadius::same(3), color);
            }
            if !filled || hovered {
                let edge = if hovered { CHOSEN } else { color };
                ui.painter().rect_stroke(place, CornerRadius::same(3), Stroke::new(1.0, edge), egui::StrokeKind::Inside);
            }
            x += size.x + 6.0;
            ui.painter().galley(at(place.center().x - text.size().x / 2.0, &text), text, TEXT);
        }
        if let Some(text) = self.tier {
            ui.painter().galley(at(x, &text), text, TEXT);
        }
        clicked
    }
}

/// A click on the label of a modifier's kind: the first one ticks the condition, as the label
/// means nothing without it. Later ones switch between any kind and only this one.
pub(super) fn press_kind(row: &mut StatRow) {
    if !std::mem::replace(&mut row.enabled, true) {
        return;
    }
    row.any_kind = row.any_kind.map(|any| !any);
}

fn stat_row(ui: &mut Ui, fields: &mut Fields, id: Id, row: &mut StatRow) {
    let searchable = row.searchable();
    let labels = Labels::new(ui, row);
    let numbers = row.value().filter(|_| searchable).map(|value| (&mut row.min, &mut row.max, value));
    if filter_row(ui, fields, id, row.line.text.clone(), &mut row.enabled, searchable, numbers, labels) {
        press_kind(row);
    }
}

pub(super) fn filter_rows(ui: &mut Ui, item: &ParsedItem, filters: &mut Filters, fields: &mut Fields) {
    ui.spacing_mut().item_spacing.y = 0.0;
    // Keeps the numbers clear of the scroll bar.
    ui.set_max_width(ui.available_width() - 8.0);
    for (index, row) in filters.properties.iter_mut().enumerate().filter(|(_, row)| !row.property.is_basic()) {
        property_row(ui, fields, index, row);
    }
    let totals = filters.totals.iter_mut().enumerate().map(|(index, row)| (Group::Total, ("total", index), row));
    let stats = filters.stats.iter_mut().enumerate().map(|(index, row)| (Group::of(&row.line), ("stat", index), row));
    let mut rows: Vec<_> = totals.chain(stats).collect();
    rows.sort_by_key(|(group, ..)| *group);
    let mut last = None;
    for (group, id, row) in rows {
        if last.replace(group) != Some(group) {
            ui.add_space(7.0);
            heading(ui, group.style(), group.count(item));
        }
        stat_row(ui, fields, Id::unique(id), row);
    }
}

/// Whether the label of its kind was clicked.
#[allow(clippy::too_many_arguments)]
fn filter_row(
    ui: &mut Ui,
    fields: &mut Fields,
    id: Id,
    label: String,
    enabled: &mut bool,
    searchable: bool,
    numbers: Option<(&mut Option<f64>, &mut Option<f64>, f64)>,
    labels: Labels,
) -> bool {
    let mut clicked = false;
    ui.add_space(3.0);
    // The numbers stand beside the first line of the text.
    ui.horizontal_top(|ui| {
        let gap = ui.spacing().item_spacing.x;
        let labels_width = if labels.width() > 0.0 { labels.width() + gap } else { 0.0 };
        let width = ui.available_width() - 2.0 * NUMBER_WIDTH - 1.0 - labels_width - gap;
        ui.allocate_ui_with_layout(vec2(width, 24.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(width);
            check(ui, enabled, searchable, label, labels.note.as_deref());
        });
        if labels_width > 0.0 {
            clicked = labels.show(ui, id.with("kind"));
        }
        if let Some((min, max, value)) = numbers {
            if !*enabled {
                ui.visuals_mut().override_text_color = Some(MUTED);
            }
            ui.spacing_mut().item_spacing.x = 1.0;
            let changed = fields.number(ui, id.with("min"), t("최소", "min"), min, value);
            // Editing a number means the user wants the condition.
            if fields.number(ui, id.with("max"), t("최대", "max"), max, value) || changed {
                *enabled = true;
            }
        }
    });
    ui.add_space(3.0);
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filters::tests::{line, sample};
    use core_types::{Better, Game};

    #[test]
    fn modifiers_are_grouped_by_what_the_game_calls_them() {
        let group = |kind, affix| Group::of(&StatLine { kind, affix, ..line(3.0, None, Better::Higher) });
        // A crafted suffix is still a suffix, and an implicit modifier of a unique is not a unique one.
        assert_eq!(group(StatKind::Crafted, Some(Affix::Suffix)), Group::Suffix);
        assert_eq!(group(StatKind::Implicit, None), Group::Implicit);
        assert_eq!(group(StatKind::Explicit, None), Group::Explicit);
        let mut groups = [Group::Suffix, Group::Implicit, Group::Prefix, Group::Unique, Group::Total];
        groups.sort();
        assert_eq!(groups, [Group::Total, Group::Implicit, Group::Unique, Group::Prefix, Group::Suffix]);

        let mut item = sample(Game::Poe1, Rarity::Rare, "반지");
        for header in ["{ Prefix Modifier }", "{ 접두어 속성 부여 }", "{ Suffix Modifier }"] {
            // Two lines of one modifier count once.
            let lines = vec![String::new(); 2];
            item.modifiers.push(item::Modifier { header: Some(header.into()), kind: item::ModifierKind::Explicit, lines });
        }
        assert_eq!((Group::Prefix.count(&item), Group::Suffix.count(&item), Group::Unique.count(&item)), (Some(2), Some(1), None));
    }
}
