use std::sync::{Arc, mpsc::Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use egui::{self, Align, Color32, CornerRadius, FontId, Frame, Galley, Id, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, Ui, pos2, vec2};
use core_types::{Affix, StatKind, StatLine};
use item::{ParsedItem, Rarity};
use trade::{Listing, Offer, Status};

use crate::board::{Action, Board};
use crate::filters::{Filters, Property, PropertyRow, StatRow, currencies, times};
use crate::font::bold;
use crate::login;
use crate::platform;
use crate::quotes;
use crate::settings::{self, Mark, mark_key, t};
use crate::worker::{Job, Rates, Search, Shared, View};

// The colours of the Electron version.
pub const PANEL: Color32 = Color32::from_rgb(45, 55, 72);
pub const BAR: Color32 = Color32::from_rgb(26, 32, 44);
const INPUT: Color32 = BAR;
pub const BUTTON: Color32 = Color32::from_rgb(74, 85, 104);
const LINE: Color32 = BUTTON;
const STRIPE: Color32 = Color32::from_rgb(55, 65, 83);
const BORDER: Color32 = BAR;
pub const TEXT: Color32 = Color32::from_rgb(237, 242, 247);
pub const MUTED: Color32 = Color32::from_rgb(160, 174, 192);
const FAINT: Color32 = Color32::from_rgb(113, 128, 150);
/// Marks what is chosen.
pub const GOLD: Color32 = Color32::from_rgb(203, 213, 224);
pub const ERROR: Color32 = Color32::from_rgb(240, 130, 115);
const INSTANT: Color32 = Color32::from_rgb(127, 196, 138);
const CORRUPTED: Color32 = Color32::from_rgb(245, 101, 101);
const UNIQUE: Color32 = Color32::from_rgb(224, 138, 78);
const PREFIX: Color32 = Color32::from_rgb(144, 205, 244);
const SUFFIX: Color32 = Color32::from_rgb(246, 178, 132);
const SIDE: i8 = 14;
const NUMBER_WIDTH: f32 = 48.0;
const MARK_WIDTH: f32 = 44.0;
const WARNING: Color32 = Color32::from_rgb(232, 184, 74);

pub struct Overlay {
    view: Shared,
    jobs: Sender<Job>,
    /// Of the game they were loaded for.
    icons: Option<(Option<core_types::Game>, Icons)>,
    styled: bool,
    revision: u64,
    /// A new version that waits for a restart. Only looked up with a new item, so that the line of it
    /// does not push the window down under the mouse.
    update: Option<String>,
    /// The version the user does not want to hear about again.
    later: Option<String>,
    fields: Fields,
    board: Board,
    toggle: crate::settings_ui::ToggleKey,
}

/// State of the number inputs.
#[derive(Default)]
struct Fields {
    /// The text being typed, which may not be a number yet.
    editing: Option<(Id, String)>,
    /// Where the pointer was when the wheel last scrolled the page. A field that
    /// slides under a resting pointer must not take the wheel.
    scrolled_at: Option<Pos2>,
    submit: bool,
    /// The modifiers are folded away.
    collapsed: bool,
}

impl Fields {
    /// Returns true when the value changed.
    fn number(&mut self, ui: &mut Ui, id: Id, hint: &str, value: &mut Option<f64>, start: f64) -> bool {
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

/// The icons and names of all currency of one game, made by tools/currency-icons.py.
struct Icons {
    sheet: TextureHandle,
    /// Id and Korean name, in the order of the sheet.
    names: &'static str,
}

impl Icons {
    const COLUMNS: usize = 16;
    const SIZE: usize = 40;

    fn load(ctx: &egui::Context, game: Option<core_types::Game>) -> Self {
        let (bytes, names): (&[u8], _) = match game {
            Some(core_types::Game::Poe2) => (include_bytes!("../assets/currency-poe2.png"), include_str!("../assets/currency-poe2.txt")),
            _ => (include_bytes!("../assets/currency-poe1.png"), include_str!("../assets/currency-poe1.txt")),
        };
        // The files are embedded 8-bit RGBA, checked by the tests.
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().expect("embedded icons");
        let mut pixels = vec![0; reader.output_buffer_size().expect("embedded icons")];
        let info = reader.next_frame(&mut pixels).expect("embedded icons");
        let size = [info.width as usize, info.height as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, &pixels[..info.buffer_size()]);
        Self { sheet: ctx.load_texture("currency", image, egui::TextureOptions::LINEAR), names }
    }

    /// Where it is on the sheet, and its name.
    fn find(&self, currency: &str) -> Option<(Rect, &'static str)> {
        let (index, name) = self.names.lines().enumerate().find_map(|(index, line)| {
            let (id, name) = line.split_once('\t')?;
            (id == currency).then_some((index, name))
        })?;
        let at = vec2((index % Self::COLUMNS) as f32, (index / Self::COLUMNS) as f32) * Self::SIZE as f32;
        let sheet = self.sheet.resolution_vec2();
        Some((Rect::from_min_size((at / sheet).to_pos2(), egui::Vec2::splat(Self::SIZE as f32) / sheet), name))
    }

    fn name<'a>(&self, currency: &'a str) -> &'a str {
        match self.find(currency) {
            Some((_, name)) if t("ko", "en") == "ko" => name,
            _ => currency,
        }
    }
}

/// Set once: nothing that blurs, fades or blinks, because every repaint is drawn by the CPU.
pub fn install_style(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| {
        style.animation_time = 0.0;
        style.spacing.item_spacing = vec2(6.0, 4.0);
        style.spacing.button_padding = vec2(6.0, 2.0);
        style.interaction.selectable_labels = false;
        // Always show that there is more to scroll to.
        style.spacing.scroll.dormant_handle_opacity = 0.5;
        for (_, font) in &mut style.text_styles {
            font.size = 14.0;
        }
        style.text_styles.insert(egui::TextStyle::Small, FontId::proportional(12.0));
        let visuals = &mut style.visuals;
        visuals.popup_shadow = egui::Shadow::NONE;
        visuals.window_shadow = egui::Shadow::NONE;
        visuals.text_cursor.blink = false;
        visuals.override_text_color = Some(TEXT);
        visuals.weak_text_color = Some(FAINT);
        visuals.extreme_bg_color = INPUT;
        visuals.window_fill = BAR;
        visuals.window_stroke = Stroke::new(1.0, BORDER);
        visuals.selection.bg_fill = Color32::from_rgb(43, 108, 176);
        visuals.selection.stroke = Stroke::new(1.0, GOLD);
        let widgets = &mut visuals.widgets;
        for (state, fill, edge) in [
            (&mut widgets.noninteractive, PANEL, LINE),
            (&mut widgets.inactive, BUTTON, BUTTON),
            (&mut widgets.hovered, STRIPE, FAINT),
            (&mut widgets.active, STRIPE, GOLD),
            (&mut widgets.open, STRIPE, FAINT),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::new(1.0, edge);
            state.fg_stroke = Stroke::new(1.0, MUTED);
            state.corner_radius = CornerRadius::same(4);
            state.expansion = 0.0;
        }
        // Empty check boxes are dark, unlike buttons.
        visuals.widgets.inactive.bg_fill = BAR;
    });
}

pub fn muted(text: impl Into<String>) -> RichText {
    RichText::new(text).color(MUTED)
}

/// One table cell of a fixed width; long text is cut off.
fn cell(ui: &mut Ui, width: f32, layout: Layout, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(vec2(width, 22.0), layout, |ui| {
        ui.set_min_width(width);
        add(ui);
    });
}

pub fn title(ui: &mut Ui, text: &str) {
    ui.label(muted(text).small());
}

pub fn close_button(ui: &mut Ui) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    let stroke = Stroke::new(1.5, if response.hovered() { TEXT } else { MUTED });
    let cross = rect.shrink(8.0);
    ui.painter().line_segment([cross.left_top(), cross.right_bottom()], stroke);
    ui.painter().line_segment([cross.right_top(), cross.left_bottom()], stroke);
    response.clicked()
}

/// What a divine orb is worth, with smaller parts of it on hover.
fn rate(ui: &mut Ui, rates: &Rates, icons: &Icons) {
    let row = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.label(muted("1").small());
        coin(ui, "divine", 18.0, icons);
        for (currency, value) in &rates.values {
            ui.label(muted(format!("= {}", short(*value))).small());
            coin(ui, currency, 15.0, icons);
        }
    });
    row.response.on_hover_ui(|ui| {
        for tenth in 1..=10 {
            ui.horizontal(|ui| {
                ui.label(format!("{}", f64::from(tenth) / 10.0));
                coin(ui, "divine", 16.0, icons);
                for (currency, value) in &rates.values {
                    ui.label(format!("= {}", short(value * f64::from(tenth) / 10.0)));
                    coin(ui, currency, 16.0, icons);
                }
            });
        }
    });
}

/// Rate at the left, league in the middle, buttons at the right.
fn header(ui: &mut Ui, view: &View, icons: &Icons, picked: &mut Option<String>) {
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    ui.painter().rect_filled(bar, 0.0, BAR);
    let part = |left: f32, right: f32| Rect::from_min_max(pos2(left, bar.top()), pos2(right, bar.bottom()));
    // PoE2 shows two currencies.
    let rate_width = if view.rates.as_ref().is_some_and(|rates| rates.values.len() > 1) { 164.0 } else { 128.0 };
    let middle = part(bar.left() + rate_width, bar.right() - 92.0);
    let scope = |rect: Rect, layout| egui::UiBuilder::new().max_rect(rect).layout(layout);

    if let Some(rates) = view.rates.as_ref().filter(|rates| Some(&rates.league) == view.league.as_ref()) {
        let left = Layout::left_to_right(Align::Center);
        ui.scope_builder(scope(part(bar.left() + 8.0, middle.left()), left), |ui| rate(ui, rates, icons));
    }
    ui.scope_builder(scope(middle, Layout::top_down(Align::Center)), |ui| {
        ui.add_space(4.0);
        let game = view.game.map_or(t("게임 대기 중", "Waiting for the game"), |game| game.label());
        let Some(league) = &view.league else {
            ui.label(muted(game));
            return;
        };
        ui.visuals_mut().widgets.inactive.weak_bg_fill = BAR;
        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::NONE;
        let shown = muted(format!("{game} · {league}"));
        egui::ComboBox::from_id_salt("league").width(middle.width() - 12.0).selected_text(shown).truncate().show_ui(ui, |ui| {
            for id in &view.leagues {
                if ui.selectable_label(id == league, id).clicked() && id != league {
                    *picked = Some(id.clone());
                }
            }
        });
    });
    let right = Layout::right_to_left(Align::Center);
    ui.scope_builder(scope(part(middle.right(), bar.right() - 4.0), right), |ui| {
        if close_button(ui) {
            platform::hide_overlay();
        }
        let text = muted(t("설정", "Settings"));
        if ui.add(egui::Button::new(text).fill(BAR).stroke(Stroke::NONE)).clicked() {
            crate::window::open_settings(true, false);
        }
    });
}

/// Says under the header that a new version waits for a restart. Returns true when that can wait.
fn update_line(ui: &mut Ui, version: &str) -> bool {
    const FILL: Color32 = Color32::from_rgb(38, 84, 66);
    const RESTART: Color32 = Color32::from_rgb(56, 120, 94);
    const QUIET: Color32 = Color32::from_rgb(190, 220, 205);
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(bar, 0.0, FILL);
    // Down into a tray: it is already fetched.
    let at = |x: f32, y: f32| bar.left_center() + vec2(20.0 + x, y);
    for line in [[at(0.0, -6.0), at(0.0, 2.5)], [at(-3.5, -1.0), at(0.0, 2.5)], [at(3.5, -1.0), at(0.0, 2.5)], [at(-5.5, 6.0), at(5.5, 6.0)]] {
        painter.line_segment(line, Stroke::new(1.8, INSTANT));
    }
    let text = match t("ko", "en") {
        "en" => format!("{version} is ready"),
        _ => format!("새 버전 {version} 준비됨"),
    };
    painter.text(at(16.0, 0.0), egui::Align2::LEFT_CENTER, text, FontId::proportional(13.0), TEXT);

    let button = |ui: &mut Ui, text: &str, color, fill| {
        let text = RichText::new(text).size(12.5).color(color);
        ui.add(egui::Button::new(text).fill(fill).stroke(Stroke::NONE).min_size(vec2(0.0, 20.0))).clicked()
    };
    let area = egui::UiBuilder::new().max_rect(bar.with_max_x(bar.right() - 8.0)).layout(Layout::right_to_left(Align::Center));
    ui.scope_builder(area, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        // Not a cross: it would be right under the one that closes the window.
        let later = button(ui, t("나중에", "Later"), QUIET, FILL);
        if button(ui, t("다시 시작", "Restart"), TEXT, RESTART) {
            crate::update::restart();
        }
        if button(ui, t("변경 내용", "What's new"), QUIET, FILL) {
            platform::open_page(&format!("{}/releases/tag/v{version}", crate::update::REPOSITORY));
        }
        later
    })
    .inner
}

/// What is searched for, and whether corrupted items count.
fn name_bar(ui: &mut Ui, item: &ParsedItem, filters: &mut Filters) {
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

fn chips(ui: &mut Ui, filters: &mut Filters, fields: &mut Fields) {
    if filters.properties.is_empty() && filters.flags.iter().all(|flag| flag.hidden) && filters.totals.is_empty() && filters.stats.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for (index, row) in filters.properties.iter_mut().enumerate().filter(|(_, row)| row.property.is_basic()) {
            chip(ui, fields, Id::unique(("property", index)), row);
        }
        for flag in filters.flags.iter_mut().filter(|flag| !flag.hidden) {
            let (edge, color) = if flag.enabled { (MUTED, TEXT) } else { (BAR, MUTED) };
            let text = RichText::new(&flag.label).color(color);
            let button = egui::Button::new(text).fill(BAR).stroke(Stroke::new(1.0, edge));
            if ui.add(button.min_size(vec2(0.0, 24.0))).clicked() {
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

/// A checkbox whose whole label can be clicked. Ticked rows stand out.
fn check(ui: &mut Ui, enabled: &mut bool, usable: bool, text: String, tint: Option<Color32>) {
    const BOX: f32 = 15.0;
    const GAP: f32 = 8.0;
    let width = ui.available_width();
    let color = tint.unwrap_or(match (*enabled, usable) {
        (true, _) => TEXT,
        (false, true) => MUTED,
        (false, false) => FAINT,
    });
    let galley = ui.painter().layout(text, FontId::proportional(14.0), color, width - BOX - GAP);
    let size = vec2(width, galley.size().y.max(24.0));
    let sense = if usable { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    if response.clicked() {
        *enabled = !*enabled;
    }
    let mark = Rect::from_center_size(pos2(rect.left() + BOX / 2.0, rect.center().y), vec2(BOX, BOX));
    let radius = CornerRadius::same(2);
    if *enabled {
        ui.painter().rect_filled(mark, radius, GOLD);
        let at = |x: f32, y: f32| mark.min + vec2(x, y);
        let stroke = Stroke::new(2.0, PANEL);
        ui.painter().line_segment([at(3.5, 7.5), at(6.5, 10.5)], stroke);
        ui.painter().line_segment([at(6.5, 10.5), at(11.5, 4.5)], stroke);
    } else {
        let edge = if usable && response.hovered() { GOLD } else { FAINT };
        ui.painter().rect_stroke(mark, radius, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    }
    let text_at = pos2(rect.left() + BOX + GAP, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(text_at, galley, color);
}

fn property_row(ui: &mut Ui, fields: &mut Fields, index: usize, row: &mut PropertyRow) {
    let numbers = Some((&mut row.min, &mut row.max, row.value));
    let id = Id::unique(("property", index));
    filter_row(ui, fields, id, row.property.text(row.value), None, &mut row.enabled, true, numbers, Labels::none());
}

fn mark_style(mark: Mark) -> (Color32, &'static str) {
    match mark {
        Mark::Danger => (ERROR, t("위험", "danger")),
        Mark::Warning => (WARNING, t("주의", "caution")),
        Mark::Good => (INSTANT, t("좋음", "good")),
    }
}

/// Shows how the user rated a map modifier. Returns true when clicked.
pub fn mark_button(ui: &mut Ui, mark: Option<Mark>) -> bool {
    let (color, text) = mark.map_or((FAINT, t("표시", "mark")), mark_style);
    let (rect, response) = ui.allocate_exact_size(vec2(MARK_WIDTH, 20.0), Sense::click());
    let edge = if response.hovered() { GOLD } else { color };
    ui.painter().rect_stroke(rect, CornerRadius::same(2), Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, FontId::proportional(12.0), color);
    response.clicked()
}

/// The verdict on a map, before any price: what the user marked before.
fn map_summary(ui: &mut Ui, filters: &Filters) {
    let marks: Vec<Mark> = settings::with(|settings| {
        filters.stats.iter().filter_map(|row| settings.map_marks.get(&mark_key(&row.line.text)).copied()).collect()
    });
    if marks.is_empty() {
        let hint = t("표시한 옵션 없음 · 옵션 옆 버튼이나 설정에서 위험을 표시하세요", "No marked modifiers · mark them with the buttons below");
        ui.label(muted(hint).small());
        return;
    }
    ui.horizontal(|ui| {
        for mark in [Mark::Danger, Mark::Warning, Mark::Good] {
            let count = marks.iter().filter(|other| **other == mark).count();
            if count > 0 {
                let (color, text) = mark_style(mark);
                ui.label(RichText::new(format!("{text} {count}")).font(bold(16.0)).color(color));
                ui.add_space(6.0);
            }
        }
    });
}

/// Returns the English name of the unique that was clicked.
fn unique_picker(ui: &mut Ui, item: &ParsedItem, candidates: &[(String, String)]) -> Option<String> {
    let mut picked = None;
    Frame::new().fill(BAR).corner_radius(4).inner_margin(8).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(match t("ko", "en") {
            "en" => format!("Unidentified {}. Which one is it?", item.base_type),
            _ => format!("미확인 {}입니다. 어떤 아이템인가요?", item.base_type),
        });
    });
    egui::ScrollArea::vertical().id_salt("uniques").auto_shrink([false, true]).show(ui, |ui| {
        for pair in candidates.chunks(2) {
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 14.0) / 2.0;
                for (name, ref_name) in pair {
                    if ui.add_sized([width, 40.0], egui::Button::new(name)).clicked() {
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
            Self::Total => (t("합계", "Totals"), TEXT),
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

fn heading(ui: &mut Ui, group: Group, item: &ParsedItem) {
    let (name, color) = group.style();
    ui.add_space(7.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(Rect::from_min_size(rect.min + vec2(0.0, 3.0), vec2(3.0, 14.0)), CornerRadius::same(1), color);
    let write = |x: f32, text: &str, size: f32, color: Color32| {
        painter.text(pos2(x, rect.center().y), egui::Align2::LEFT_CENTER, text, FontId::proportional(size), color).right()
    };
    let mut end = write(rect.left() + 10.0, name, 13.0, color);
    if let Some(count) = group.count(item) {
        end = write(end + 6.0, &count.to_string(), 12.0, MUTED);
    }
    painter.hline(end + 8.0..=rect.right(), rect.center().y, Stroke::new(1.0, LINE));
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

/// The labels between a modifier and its numbers.
struct Labels {
    special: Option<(Arc<Galley>, Color32)>,
    tier: Option<Arc<Galley>>,
}

impl Labels {
    fn new(ui: &Ui, line: &StatLine) -> Self {
        let layout = |text: String, color| ui.painter().layout_no_wrap(text, FontId::proportional(12.0), color);
        Self {
            special: special(line.kind).map(|(text, fill, color)| (layout(text.into(), color), fill)),
            tier: line.tier.map(|tier| layout(format!("T{tier}"), if tier == 1 { WARNING } else { MUTED })),
        }
    }

    fn none() -> Self {
        Self { special: None, tier: None }
    }

    fn width(&self) -> f32 {
        let special = self.special.as_ref().map_or(0.0, |(text, _)| text.size().x + 14.0);
        special + self.tier.as_ref().map_or(0.0, |text| text.size().x + 6.0)
    }

    fn show(self, ui: &mut Ui) {
        let (rect, _) = ui.allocate_exact_size(vec2(self.width(), 24.0), Sense::hover());
        let mut x = rect.left();
        let at = |x: f32, text: &Galley| pos2(x, rect.center().y - text.size().y / 2.0);
        if let Some((text, fill)) = self.special {
            let size = text.size() + vec2(8.0, 2.0);
            ui.painter().rect_filled(Rect::from_min_size(at(x, &text) - vec2(0.0, 1.0), size), CornerRadius::same(3), fill);
            x += size.x + 6.0;
            ui.painter().galley(at(x - size.x - 2.0, &text), text, TEXT);
        }
        if let Some(text) = self.tier {
            ui.painter().galley(at(x, &text), text, TEXT);
        }
    }
}

fn stat_row(ui: &mut Ui, fields: &mut Fields, id: Id, row: &mut StatRow, map: bool) {
    let searchable = row.searchable();
    let numbers = row.value().filter(|_| searchable).map(|value| (&mut row.min, &mut row.max, value));
    let labels = Labels::new(ui, &row.line);
    let key = map.then(|| mark_key(&row.line.text));
    filter_row(ui, fields, id, row.line.text.clone(), key, &mut row.enabled, searchable, numbers, labels);
}

fn filter_rows(ui: &mut Ui, item: &ParsedItem, filters: &mut Filters, fields: &mut Fields) {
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
            heading(ui, group, item);
        }
        stat_row(ui, fields, Id::unique(id), row, filters.map && group != Group::Total);
    }
}

/// `mark` is the key of a map modifier, which the user can rate.
#[allow(clippy::too_many_arguments)]
fn filter_row(
    ui: &mut Ui,
    fields: &mut Fields,
    id: Id,
    label: String,
    mark: Option<String>,
    enabled: &mut bool,
    searchable: bool,
    numbers: Option<(&mut Option<f64>, &mut Option<f64>, f64)>,
    labels: Labels,
) {
    ui.add_space(3.0);
    // The numbers stand beside the first line of the text.
    ui.horizontal_top(|ui| {
        let gap = ui.spacing().item_spacing.x;
        let rating = mark.as_ref().and_then(|key| settings::with(|settings| settings.map_marks.get(key).copied()));
        let mark_width = if mark.is_some() { MARK_WIDTH + gap } else { 0.0 };
        let labels_width = if labels.width() > 0.0 { labels.width() + gap } else { 0.0 };
        let width = ui.available_width() - 2.0 * NUMBER_WIDTH - 1.0 - mark_width - labels_width - gap;
        ui.allocate_ui_with_layout(vec2(width, 24.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(width);
            check(ui, enabled, searchable, label, rating.map(|mark| mark_style(mark).0));
        });
        if labels_width > 0.0 {
            labels.show(ui);
        }
        if let Some(key) = mark
            && mark_button(ui, rating)
        {
            settings::change(|settings| match Mark::next(rating) {
                Some(mark) => _ = settings.map_marks.insert(key, mark),
                None => _ = settings.map_marks.remove(&key),
            });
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
}

/// Listings of one seller at one price count once, so nobody can fill the list.
fn grouped(listings: &[Listing]) -> Vec<(&Listing, usize)> {
    let mut groups: Vec<(&Listing, usize)> = Vec::new();
    for listing in listings {
        let same = |other: &Listing| {
            let price = |l: &Listing| l.price.as_ref().map(|price| (price.amount, price.currency.clone()));
            other.account == listing.account && price(other) == price(listing)
        };
        match groups.iter_mut().find(|(other, _)| same(other)) {
            Some((_, count)) => *count += 1,
            None => groups.push((listing, 1)),
        }
    }
    groups
}

/// The cheapest and the middle price stay visible while the list scrolls. The site sorts by value,
/// so the middle row is right even when the currencies differ.
fn summary(ui: &mut Ui, groups: &[(&Listing, usize)], icons: &Icons) {
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        let prices: Vec<_> = groups.iter().filter_map(|(listing, _)| listing.price.as_ref()).collect();
        if let Some(lowest) = prices.first() {
            ui.label(muted(t("최저", "lowest")).small());
            price(ui, 18.0, lowest.amount, &lowest.currency, icons);
        }
        if prices.len() >= 3 {
            let middle = prices[(prices.len() - 1) / 2];
            ui.add_space(12.0);
            ui.label(muted(match t("ko", "en") {
                "en" => format!("median of {}", prices.len()),
                _ => format!("{}개 중간값", prices.len()),
            }).small());
            price(ui, 18.0, middle.amount, &middle.currency, icons);
        }
    });
}

/// The columns that a list of results needs.
#[derive(Clone, Copy)]
struct Columns {
    stock: bool,
    level: bool,
    seller: bool,
}

const PRICE_WIDTH: f32 = 142.0;
const STOCK_WIDTH: f32 = 48.0;
const LEVEL_WIDTH: f32 = 80.0;
const AGE_WIDTH: f32 = 92.0;

fn table_head(ui: &mut Ui, columns: Columns) {
    let left = Layout::left_to_right(Align::Center);
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        let mut head = |width, text: &str| cell(ui, width, left, |ui| _ = ui.label(muted(text).small()));
        head(PRICE_WIDTH, t("가격", "Price"));
        if columns.stock {
            head(STOCK_WIDTH, t("재고", "Stock"));
        }
        if columns.level {
            head(LEVEL_WIDTH, t("아이템 레벨", "Item level"));
        }
        head(AGE_WIDTH, t("등록 시간", "Listed"));
        if columns.seller {
            head(60.0, t("판매자", "Seller"));
        }
    });
}

/// Every second row has a lighter background.
fn striped(ui: &mut Ui, index: usize, add: impl FnOnce(&mut Ui)) -> egui::Response {
    let behind = ui.painter().add(egui::Shape::Noop);
    let row = ui.horizontal(|ui| {
        ui.set_min_width(ui.available_width());
        ui.add_space(6.0);
        add(ui);
    });
    if index % 2 == 0 {
        ui.painter().set(behind, egui::Shape::rect_filled(row.response.rect, CornerRadius::ZERO, STRIPE));
    }
    row.response
}

/// The last week as a small line.
fn sparkline(ui: &mut Ui, graph: &[f64]) {
    let (rect, _) = ui.allocate_exact_size(vec2(54.0, 20.0), Sense::hover());
    let low = graph.iter().copied().fold(f64::INFINITY, f64::min);
    let high = graph.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let height = (high - low).max(1.0);
    let step = rect.width() / (graph.len() - 1) as f32;
    let points = graph.iter().enumerate().map(|(day, value)| {
        pos2(rect.left() + step * day as f32, rect.bottom() - 2.0 - ((value - low) / height) as f32 * (rect.height() - 4.0))
    });
    ui.painter().add(egui::Shape::line(points.collect(), Stroke::new(1.5, MUTED)));
}

/// What other sites say about the price, before anything is searched.
fn quote_row(ui: &mut Ui, view: &View, icons: &Icons) {
    let prices = &view.prices;
    if prices.quote.is_none() && prices.related.is_empty() && view.prediction.is_none() {
        return;
    }
    let worth = |ui: &mut Ui, size: f32, chaos: f64| {
        let (amount, currency) = quotes::in_best_currency(chaos, prices.divine);
        price(ui, size, amount, currency, icons);
    };
    ui.horizontal(|ui| {
        ui.set_min_height(26.0);
        if let Some(quote) = &prices.quote {
            ui.label(muted(t("시세", "worth")).small());
            worth(ui, 18.0, quote.chaos);
            if let Some((direction, percent)) = quotes::trend(&quote.graph) {
                ui.add_space(6.0);
                sparkline(ui, &quote.graph);
                let (sign, color) = match direction {
                    1 => ("▲", INSTANT),
                    -1 => ("▼", ERROR),
                    _ => ("±", MUTED),
                };
                let label = format!("{sign} {percent}% · {}", t("7일", "7 days"));
                ui.label(RichText::new(label).small().color(color));
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(quote) = &prices.quote
                && ui.button(muted("poe.ninja").small()).clicked()
            {
                platform::open_page(&quote.page);
            }
            if !prices.related.is_empty() {
                ui.menu_button(RichText::new(t("관련 아이템", "Related items")).small(), |ui| {
                    egui::Grid::new("related").num_columns(2).striped(true).show(ui, |ui| {
                        for related in &prices.related {
                            ui.label(RichText::new(&related.name).color(if related.own { GOLD } else { TEXT }));
                            ui.horizontal(|ui| match related.chaos {
                                Some(chaos) => worth(ui, 14.0, chaos),
                                None => _ = ui.label(muted("-")),
                            });
                            ui.end_row();
                        }
                    });
                });
            }
        });
    });
    match &view.prediction {
        Some(Ok(estimate)) => {
            let row = ui.horizontal(|ui| {
                ui.label(muted("poeprices.info").small());
                ui.label(RichText::new(format!("{} ~", short(estimate.min))).font(bold(16.0)));
                price(ui, 16.0, estimate.max, &estimate.currency, icons);
                ui.label(muted(format!("{} {}%", t("신뢰도", "confidence"), estimate.confidence)).small());
                if ui.button(muted(t("열기", "Open")).small()).clicked() {
                    platform::open_page(&estimate.page);
                }
            });
            row.response.on_hover_ui(|ui| {
                for (name, share) in &estimate.reasons {
                    ui.label(format!("{:+.0}%  {name}", share * 100.0));
                }
            });
        }
        Some(Err(error)) => _ = ui.label(muted(format!("poeprices.info: {error}")).small()),
        None => {}
    }
}

/// Which listings count. Lists everything with a mark at the chosen ones.
fn market_menu(ui: &mut Ui, filters: &mut Filters) {
    let market = filters.market;
    let mut parts = vec![match market.status {
        Status::Any => t("오프라인 포함", "With offline"),
        Status::Available => t("구매 가능", "Available"),
        Status::Merchant => t("즉시 구매만", "Instant buyout"),
    }];
    let times = times();
    let currencies = currencies(filters.game);
    let chosen = |list: &[(Option<&'static str>, &'static str)], id: Option<&str>| {
        id.and_then(|id| list.iter().find(|(known, _)| *known == Some(id))).map(|(_, name)| *name)
    };
    parts.extend(chosen(&times, market.listed));
    parts.extend(chosen(&currencies, market.currency));
    let color = if parts.len() > 1 || market.status != Status::Available { WARNING } else { MUTED };
    ui.menu_button(RichText::new(format!("{} ▼", parts.join(" · "))).color(color).small(), |ui| {
        ui.set_min_width(190.0);
        for (status, name) in [
            (Status::Available, t("구매 가능한 매물", "Available listings")),
            (Status::Merchant, t("즉시 구매만", "Instant buyout only")),
            (Status::Any, t("오프라인 판매자도", "Offline sellers too")),
        ] {
            if ui.selectable_label(market.status == status, name).clicked() {
                filters.market.status = status;
                // Without a limit most offline listings are forgotten ones.
                filters.market.listed = (status == Status::Any).then_some("2months");
            }
        }
        ui.separator();
        for (id, name) in times {
            if ui.selectable_label(market.listed == id, name).clicked() {
                filters.market.listed = id;
            }
        }
        ui.separator();
        for (id, name) in currencies {
            if ui.selectable_label(market.currency == id, name).clicked() {
                filters.market.currency = id;
                let game = filters.game.label();
                settings::change(|settings| match id {
                    Some(id) => _ = settings.currencies.insert(game.into(), id.into()),
                    None => _ = settings.currencies.remove(game),
                });
            }
        }
    });
}

fn progress(elapsed: Duration, usual: Option<Duration>) -> String {
    let mut text = format!("{} {:.1}{}", t("검색 중…", "Searching…"), elapsed.as_secs_f32(), t("초", " s"));
    if let Some(usual) = usual {
        text += &format!(" ({} {:.1}{})", t("보통", "usually"), usual.as_secs_f32(), t("초", " s"));
    }
    text
}

fn countdown(left: Duration, again: bool) -> String {
    let seconds = left.as_secs_f32().ceil();
    match (t("ko", "en"), again) {
        ("en", true) => format!("Request limit of the trade site reached. Searches again in {seconds} s."),
        ("en", false) => format!("Request limit of the trade site reached. You can search again in {seconds} s."),
        (_, true) => format!("거래소 요청 한도에 도달했습니다. {seconds}초 뒤에 자동으로 다시 검색합니다."),
        (_, false) => format!("거래소 요청 한도에 도달했습니다. {seconds}초 뒤에 다시 검색할 수 있습니다."),
    }
}

/// Returns true when the user asks for the item listings instead of the exchange.
fn results(ui: &mut Ui, view: &View, icons: &Icons) -> bool {
    match &view.search {
        Search::Idle => {
            if view.filters.as_ref().is_some_and(|filters| !filters.auto_search()) {
                ui.label(muted(t("비교할 조건을 고르고 검색을 누르세요.", "Choose what to compare, then press Search.")));
            }
        }
        Search::Running(since) => {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            ui.label(muted(progress(since.elapsed(), view.usual)));
        }
        Search::Limited { until, again } => {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                ui.label(muted(t("이제 다시 검색할 수 있습니다.", "You can search again now.")));
            } else {
                // Again when the number changes.
                ui.ctx().request_repaint_after(Duration::from_nanos(left.subsec_nanos().max(1_000_000).into()));
                ui.colored_label(WARNING, countdown(left, again.is_some()));
            }
        }
        Search::Failed(error) => {
            ui.colored_label(ERROR, error);
        }
        Search::Login { page } => {
            ui.label(t("재화 교환 시세를 보려면 거래소 로그인이 필요합니다.", "The currency exchange needs a login on the trade site."));
            ui.label(muted(t(
                "로그인한 뒤 다시 가격을 확인하세요. 일반 검색은 로그인 없이 되지만 실제 시세와 많이 다를 수 있습니다.",
                "Log in, then check the price again. The listings need no login, but their prices may be far off.",
            )));
            if login::window() == login::Window::Failed {
                ui.colored_label(ERROR, login::failed());
            }
            return ui
                .horizontal(|ui| {
                    if ui.button(t("로그인", "Log in")).clicked() {
                        login::open(settings::with(|settings| settings.host()));
                        platform::hide_overlay();
                    }
                    if ui.button(t("브라우저에서 교환 보기", "Open the exchange")).clicked() {
                        platform::open_page(page);
                    }
                    ui.button(t("일반 검색으로 찾기", "Search the listings instead")).clicked()
                })
                .inner;
        }
        Search::Offers(offers) if offers.is_empty() => {
            ui.label(muted(t("교환소에 매물이 없습니다.", "The exchange has no offers.")));
            return ui.button(t("일반 검색으로 찾기", "Search the listings instead")).clicked();
        }
        Search::Offers(offers) => {
            scroll(ui, |ui| {
                let mut index = 0;
                for group in offers.chunk_by(|a, b| a.have_currency == b.have_currency) {
                    title(ui, &format!("{} {}", icons.name(&group[0].have_currency), t("교환", "offers")));
                    for offer in group {
                        offer_row(ui, index, offer, icons);
                        index += 1;
                    }
                }
            });
        }
        Search::Done { total: 0, .. } => {
            ui.label(muted(t("조건에 맞는 매물이 없습니다.", "Nothing matches these conditions.")));
        }
        Search::Done { listings, .. } => {
            let groups = grouped(listings);
            summary(ui, &groups, icons);
            let by_level = |row: &PropertyRow| row.property == Property::ItemLevel;
            let columns = Columns {
                stock: listings.iter().any(|listing| listing.stack > 1),
                level: view.filters.as_ref().is_some_and(|filters| filters.properties.iter().any(by_level)),
                seller: settings::with(|settings| settings.show_seller),
            };
            table_head(ui, columns);
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs() as i64);
            scroll(ui, |ui| {
                for (index, (listing, count)) in groups.into_iter().enumerate() {
                    listing_row(ui, index, listing, count, columns, icons, now);
                }
            });
        }
    }
    false
}

fn scroll(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical().id_salt("results").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        add(ui);
    });
}

fn price(ui: &mut Ui, size: f32, amount: f64, currency: &str, icons: &Icons) {
    ui.label(RichText::new(short(amount)).font(bold(size)).color(Color32::WHITE));
    coin(ui, currency, 20.0, icons);
}

fn coin(ui: &mut Ui, currency: &str, size: f32, icons: &Icons) {
    match icons.find(currency) {
        Some((part, _)) => ui.add(egui::Image::new((icons.sheet.id(), vec2(size, size))).uv(part)).on_hover_text(icons.name(currency)),
        None => ui.add(egui::Label::new(currency).truncate()),
    };
}

/// Enough digits to compare prices, also far below 1.
fn short(amount: f64) -> String {
    let digits = match amount.abs() {
        100.0.. => 0,
        1.0.. => 2,
        0.01.. => 3,
        _ => 5,
    };
    let scale = 10f64.powi(digits);
    ((amount * scale).round() / scale).to_string()
}

fn offer_row(ui: &mut Ui, index: usize, offer: &Offer, icons: &Icons) {
    let left = Layout::left_to_right(Align::Center);
    striped(ui, index, |ui| {
        cell(ui, 110.0, left, |ui| price(ui, 15.0, offer.have_amount / offer.want_amount, &offer.have_currency, icons));
        cell(ui, 90.0, left, |ui| {
            let ratio = format!("{} : {}", short(offer.have_amount), short(offer.want_amount));
            ui.add(egui::Label::new(muted(ratio)).truncate());
        });
        cell(ui, 90.0, left, |ui| {
            ui.add(egui::Label::new(format!("{} {}", t("재고", "stock"), offer.stock)).truncate());
        });
        if settings::with(|settings| settings.show_seller) {
            cell(ui, ui.available_width(), left, |ui| {
                ui.add(egui::Label::new(muted(&offer.account).small()).truncate());
            });
        }
    });
}

fn listing_row(
    ui: &mut Ui,
    index: usize,
    listing: &Listing,
    count: usize,
    columns: Columns,
    icons: &Icons,
    now: i64,
) {
    let left = Layout::left_to_right(Align::Center);
    let row = striped(ui, index, |ui| {
        cell(ui, PRICE_WIDTH, left, |ui| {
            match &listing.price {
                None => _ = ui.label(muted(t("가격 없음", "no price"))),
                Some(listed) => price(ui, 15.0, listed.amount, &listed.currency, icons),
            }
            if count > 1 {
                let text = RichText::new(format!("×{count}")).small().color(BAR);
                Frame::new().fill(MUTED).corner_radius(3).inner_margin(Margin::symmetric(4, 0)).show(ui, |ui| ui.label(text));
            }
            if listing.instant_buyout {
                ui.label(RichText::new(t("즉시", "buy")).small().color(INSTANT));
            }
        });
        if columns.stock {
            cell(ui, STOCK_WIDTH, left, |ui| _ = ui.label(listing.stack.to_string()));
        }
        if columns.level {
            cell(ui, LEVEL_WIDTH, left, |ui| {
                _ = ui.label(listing.item_level.filter(|level| *level > 0).map(|level| level.to_string()).unwrap_or_default());
            });
        }
        cell(ui, AGE_WIDTH, left, |ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.0, if listing.online.is_some() { INSTANT } else { CORRUPTED });
            ui.label(RichText::new(ago(&listing.indexed, now).unwrap_or_default()).small());
        });
        if columns.seller {
            cell(ui, ui.available_width(), left, |ui| {
                ui.add(egui::Label::new(RichText::new(&listing.account).small()).truncate());
            });
        }
    });
    if !listing.mods.is_empty() {
        row.on_hover_ui(|ui| {
            for name in [&listing.name, &listing.type_line].into_iter().flatten().filter(|name| !name.is_empty()) {
                ui.label(RichText::new(name).font(bold(14.0)));
            }
            if let Some(level) = listing.item_level.filter(|level| *level > 0) {
                ui.label(muted(format!("{} {level}", t("아이템 레벨", "Item level"))));
            }
            for line in &listing.mods {
                ui.label(line);
            }
        });
    }
}

/// Age of an ISO 8601 UTC time such as "2026-01-31T05:06:07Z".
fn ago(time: &str, now: i64) -> Option<String> {
    let part = |range: std::ops::Range<usize>| time.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (part(0..4)?, part(5..7)?, part(8..10)?);
    // Days since 1970, counting years from March so the leap day comes last.
    let (year, month) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = year * 365 + year / 4 - year / 100 + year / 400 + (month * 153 + 2) / 5 + day - 719_469;
    let then = ((days * 24 + part(11..13)?) * 60 + part(14..16)?) * 60 + part(17..19)?;
    let minutes = (now - then) / 60;
    Some(match minutes {
        ..1 => t("방금 전", "now").into(),
        1..60 => format!("{minutes}{}", t("분 전", "m ago")),
        60..1440 => format!("{}{}", minutes / 60, t("시간 전", "h ago")),
        _ => format!("{}{}", minutes / 1440, t("일 전", "d ago")),
    })
}

/// Search button, number of results and the link to the site. Returns true when a search was asked for.
fn search_row(ui: &mut Ui, filters: &mut Filters, search: &Search, fields: &mut Fields) -> bool {
    let ready = filters.can_search() && !matches!(search, Search::Running(_));
    ui.horizontal(|ui| {
        let button = egui::Button::new(t("검색", "Search")).min_size(vec2(80.0, 28.0));
        let clicked = ui.add_enabled(ready, button).clicked();
        market_menu(ui, filters);
        if let Search::Done { total, page, .. } = search {
            ui.label(muted(format!("{}: {total}", t("검색 결과", "Results"))));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(t("거래소", "Trade site")).clicked() {
                    platform::open_page(page);
                }
            });
        }
        let submitted = std::mem::take(&mut fields.submit);
        ready && (clicked || submitted)
    })
    .inner
}

impl Overlay {
    pub fn new(view: Shared, jobs: Sender<Job>) -> Self {
        Self { view, jobs, icons: None, styled: false, revision: 0, update: None, later: None, fields: Fields::default(), board: Board::default(), toggle: Default::default() }
    }

    /// The parts of the board that were drawn last.
    pub fn board_shape(&self) -> &[Rect] {
        self.board.shape()
    }

    fn show_board(&mut self, ui: &mut Ui) {
        if self.toggle.pressed(ui, settings::with(|settings| settings.toggle_key)) {
            platform::hide_overlay();
        }
        let before = settings::current();
        let mut now = before.clone();
        self.board.update = crate::update::ready();
        let action = self.board.ui(ui.ctx(), &mut now);
        if now != before {
            let keys = now.working_hotkeys() != before.working_hotkeys();
            settings::change(|settings| *settings = now);
            if keys {
                platform::reload_hotkeys();
            }
            ui.ctx().request_repaint();
        }
        match action {
            Some(Action::Search(number)) => platform::search_stash(number),
            Some(Action::Settings(searches)) => platform::open_settings(searches),
            Some(Action::Restart) => crate::update::restart(),
            Some(Action::Paste(text)) => _ = self.jobs.send(Job::Paste(text)),
            None => {}
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        if !std::mem::replace(&mut self.styled, true) {
            install_style(ui.ctx());
        }
        let fields = &mut self.fields;
        // Only acts when the value is new.
        ui.ctx().set_zoom_factor(settings::current().zoom as f32 / 100.0);
        if platform::showing_board() {
            self.show_board(ui);
            return;
        }
        let mut picked = None;
        let mut search = false;
        let mut exchange = true;
        let mut identified = None;
        let mut guard = self.view.lock().unwrap();
        let view = &mut *guard;
        if self.icons.as_ref().is_none_or(|(game, _)| *game != view.game) {
            self.icons = Some((view.game, Icons::load(ui.ctx(), view.game)));
        }
        let Some((_, icons)) = &self.icons else { return };

        let new_item = std::mem::replace(&mut self.revision, view.revision) != view.revision;
        if new_item {
            fields.editing = None;
            fields.collapsed = false;
            self.update = crate::update::ready().filter(|version| self.later.as_ref() != Some(version));
            ui.memory_mut(|m| m.stop_text_input());
        }

        let frame = Frame::new().fill(PANEL).stroke(Stroke::new(1.0, BORDER)).inner_margin(1.0);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            header(ui, view, icons, &mut picked);
            if let Some(version) = &self.update
                && update_line(ui, version)
            {
                self.later = self.update.take();
            }
            Frame::new().inner_margin(SIDE).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 8.0;
                let height = ui.available_height();
                if let Some(notice) = &view.notice {
                    ui.colored_label(ERROR, notice);
                }
                let Some(item) = &view.item else {
                    if view.notice.is_none() {
                        let key = settings::with(|settings| settings.price_key);
                        ui.label(muted(match t("ko", "en") {
                            "en" => format!("Point at an item in the game and press {key}."),
                            _ => format!("게임에서 아이템에 마우스를 올리고 {key} 키를 누르세요."),
                        }));
                    }
                    return;
                };
                if !view.candidates.is_empty() {
                    identified = unique_picker(ui, item, &view.candidates);
                }
                let Some(filters) = &mut view.filters else { return };
                name_bar(ui, item, filters);
                if filters.map {
                    map_summary(ui, filters);
                }
                quote_row(ui, view, icons);
                let Some(filters) = &mut view.filters else { return };
                chips(ui, filters, fields);
                if !fields.collapsed {
                    // The rest of the window belongs to the prices, however many conditions there are.
                    let mut area = egui::ScrollArea::vertical().id_salt("conditions").max_height(height * 0.52);
                    if new_item {
                        area = area.vertical_scroll_offset(0.0);
                    }
                    area.auto_shrink([false, true]).show(ui, |ui| filter_rows(ui, item, filters, fields));
                }
                search = search_row(ui, filters, &view.search, fields);
                if results(ui, view, icons) {
                    (search, exchange) = (true, false);
                }
            });
        });

        // A field that used the wheel clears the scroll; anything left moved the page.
        let (pointer, scroll) = ui.input(|i| (i.pointer.hover_pos(), i.smooth_scroll_delta.y));
        if scroll != 0.0 {
            fields.scrolled_at = pointer;
        }

        if let Some(name) = identified {
            // Cleared at once, so a second click cannot pick another one.
            view.candidates.clear();
            view.search = Search::Running(Instant::now());
            let _ = self.jobs.send(Job::Identify(name));
        }
        if let Some(league) = picked {
            if let Some(game) = view.game {
                settings::change(|settings| {
                    settings.leagues.insert(settings.league_key(game), league.clone());
                });
            }
            view.league = Some(league);
            search = view.filters.as_ref().is_some_and(Filters::auto_search);
        }
        // Closing the window forgets the search, so this only happens while the item is on the screen.
        let mut again = false;
        if let Search::Limited { until, again: wanted } = &mut view.search
            && !search
            && Instant::now() >= *until
            && let Some(wanted) = wanted.take()
            && view.filters.as_ref().is_some_and(Filters::can_search)
        {
            (search, exchange, again) = (true, wanted, true);
        }
        if search {
            // Shown at once, so a second click cannot queue the same search.
            view.search = Search::Running(Instant::now());
            let _ = self.jobs.send(Job::Search { exchange, again });
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filters::tests::{line, sample};
    use core_types::{Better, Game, StatLine};
    use egui::{Event, RawInput};
    use std::sync::mpsc;
    use trade::Price;

    const SCREEN: Rect = Rect { min: Pos2::ZERO, max: pos2(460.0, 1080.0) };

    fn frame(ctx: &egui::Context, events: Vec<Event>, run: impl FnMut(&mut Ui)) {
        // Like the real overlay, the window has no focus.
        let input = RawInput { screen_rect: Some(SCREEN), focused: false, events, ..Default::default() };
        let mut output = ctx.run_ui(input, run);
        output.textures_delta.clear();
        ctx.tessellate(output.shapes, output.pixels_per_point);
    }

    fn loaded(search: Search) -> View {
        let item = sample(Game::Poe2, Rarity::Rare, "장갑");
        let long = StatLine { text: "플레이어의 공격으로 명중하는 적 하나당 생명력 획득 ".repeat(3), ..line(3.0, None, Better::Lower) };
        let unknown = StatLine { trade_ids: vec![], tier: None, roll: None, ..line(3.0, None, Better::Neither) };
        let filters = Filters::new(&item, vec![line(73.0, Some((60.0, 79.0)), Better::Higher), long, unknown]);
        View {
            game: Some(Game::Poe2),
            leagues: vec!["Standard".into(), "Hardcore".into()],
            league: Some("Standard".into()),
            item: Some(item),
            filters: Some(filters),
            search,
            revision: 1,
            ..Default::default()
        }
    }

    fn listings() -> Vec<Listing> {
        let listing = |currency: &str| Listing {
            price: Some(Price { amount: 1.5, currency: currency.into() }),
            account: "아주긴계정이름".repeat(8),
            indexed: "2026-01-31T05:06:07Z".into(),
            item_level: Some(82),
            stack: 3,
            name: None,
            type_line: None,
            mods: vec!["생명력 최대치 +73".into()],
            online: None,
            instant_buyout: currency == "divine",
        };
        vec![listing("divine"), listing("vaal"), Listing { price: None, ..listing("") }]
    }

    /// Made up, but shaped like a real result.
    fn market() -> Vec<Listing> {
        [
            (1.0, "divine", "여행자의상점#2817", true, true),
            (1.2, "divine", "돌아온대장장이#0412", true, true),
            (1.2, "divine", "돌아온대장장이#0412", true, true),
            (210.0, "exalted", "고철수집가#3108", false, true),
            (1.5, "divine", "겨울장터#1195", true, false),
            (2.0, "divine", "느긋한상인#5521", false, true),
            (3.0, "annul", "새벽시장#8812", true, false),
            (2.5, "divine", "세번째금고#9023", false, true),
        ]
        .map(|(amount, currency, account, instant_buyout, online)| Listing {
            price: Some(Price { amount, currency: currency.into() }),
            account: account.into(),
            stack: 1,
            online: online.then_some(true),
            instant_buyout,
            ..listings().remove(0)
        })
        .into()
    }

    #[test]
    fn a_row_is_ticked_by_clicking_its_text() {
        let ctx = egui::Context::default();
        let mut on = false;
        for usable in [false, true] {
            let at = pos2(120.0, 20.0);
            let button = |pressed| Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            for events in [vec![], vec![Event::PointerMoved(at)], vec![button(true)], vec![button(false)], vec![]] {
                frame(&ctx, events, |ui| check(ui, &mut on, usable, "생명력".into(), None));
            }
            assert_eq!(on, usable);
        }
    }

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

    fn offers() -> Vec<Offer> {
        [("divine", 1.0, 180.0), ("divine", 1.0, 175.0), ("chaos", 7.0, 2.0)]
            .map(|(have, have_amount, want_amount)| Offer {
                have_currency: have.into(),
                have_amount,
                want_amount,
                stock: 1234,
                account: "계정#1234".into(),
            })
            .into()
    }

    #[test]
    fn every_phase_draws_and_leaves_the_keyboard_alone() {
        let phases = [
            View::default(),
            View { notice: Some("오류".into()), game: Some(Game::Poe1), ..Default::default() },
            loaded(Search::Idle),
            loaded(Search::Running(Instant::now())),
            loaded(Search::Limited { until: Instant::now(), again: None }),
            loaded(Search::Limited { until: Instant::now() + Duration::from_secs(8), again: Some(true) }),
            loaded(Search::Failed("요청 한도에 도달했습니다.".into())),
            View { candidates: vec![("가".into(), "A".into())], filters: None, ..loaded(Search::Idle) },
            View { rates: Some(Rates { league: "Standard".into(), values: vec![("chaos", 180.0)] }), ..loaded(Search::Running(Instant::now())) },
            loaded(Search::Offers(vec![])),
            loaded(Search::Login { page: String::new() }),
            loaded(Search::Offers(offers())),
            loaded(Search::Done { total: 0, page: String::new(), listings: vec![] }),
            loaded(Search::Done { total: 120, page: String::new(), listings: listings() }),
        ];
        for view in phases {
            let timed = matches!(view.search, Search::Running(_) | Search::Limited { .. });
            let ctx = egui::Context::default();
            let (jobs, queue) = mpsc::channel();
            let mut overlay = Overlay::new(Shared::new(view.into()), jobs);
            for _ in 0..3 {
                frame(&ctx, vec![], |ui| overlay.ui(ui));
                assert_eq!(ctx.memory(|m| m.focused()), None);
            }
            // A search that runs shows its time.
            assert!(timed || !ctx.has_requested_repaint(), "must settle instead of repainting forever");
            assert!(queue.try_recv().is_err());
        }
    }

    #[test]
    fn an_update_can_wait() {
        let ctx = egui::Context::default();
        let mut overlay = Overlay::new(Shared::new(loaded(Search::Idle).into()), mpsc::channel().0);
        frame(&ctx, vec![], |ui| overlay.ui(ui));
        overlay.update = Some("2026.12.5".into());
        // "Later" is the last button of the line, which is right under the header.
        let mut at = pos2(0.0, 0.0);
        frame(&ctx, vec![], |ui| {
            at = pos2(ui.max_rect().right() - 24.0, 1.0 + 32.0 + 14.0);
            overlay.ui(ui)
        });
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        for events in [vec![Event::PointerMoved(at)], vec![button(true)], vec![button(false)]] {
            assert!(overlay.update.is_some());
            frame(&ctx, events, |ui| overlay.ui(ui));
        }
        assert_eq!((overlay.update, overlay.later.as_deref()), (None, Some("2026.12.5")));
    }

    #[test]
    fn searches_again_once_after_the_limit() {
        let jobs_for = |again, wait, filters: bool| {
            let mut view = loaded(Search::Limited { until: Instant::now() + Duration::from_secs(wait), again });
            if !filters {
                view.filters = None;
            }
            let (jobs, queue) = mpsc::channel();
            let mut overlay = Overlay::new(Shared::new(view.into()), jobs);
            let ctx = egui::Context::default();
            for _ in 0..5 {
                frame(&ctx, vec![], |ui| overlay.ui(ui));
            }
            queue.try_iter().collect::<Vec<_>>()
        };
        assert!(matches!(jobs_for(Some(false), 0, true)[..], [Job::Search { exchange: false, again: true }]));
        assert!(jobs_for(Some(false), 9, true).is_empty());
        assert!(jobs_for(None, 0, true).is_empty());
        assert!(jobs_for(Some(true), 0, false).is_empty());
    }

    fn wheel_up() -> Event {
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, 1.0),
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
            source: egui::MouseWheelSource::Wheel,
        }
    }

    #[test]
    fn every_currency_has_an_icon() {
        let ctx = egui::Context::default();
        for (game, ids) in [
            // What a seller can choose as the price on the trade site.
            (Game::Poe1, "chaos exalted divine mirror blessed chrome gcp jewellers scour regret fusing chance alt alch regal vaal annul"),
            (Game::Poe2, "aug transmute exalted regal chaos vaal alch divine annul mirror chance"),
        ] {
            let icons = Icons::load(&ctx, Some(game));
            let [width, height] = icons.sheet.resolution();
            assert_eq!((width, height % Icons::SIZE), (Icons::COLUMNS * Icons::SIZE, 0));
            assert!(icons.names.lines().count() <= Icons::COLUMNS * height / Icons::SIZE);
            for id in ids.split(' ') {
                let (part, name) = icons.find(id).unwrap_or_else(|| panic!("{game:?} {id}"));
                assert!(part.max.x <= 1.001 && part.max.y <= 1.001 && !name.is_empty());
            }
            assert!(icons.find("unknown").is_none());
        }
    }

    #[test]
    fn the_league_is_picked_at_the_top() {
        let ctx = egui::Context::default();
        let view = loaded(Search::Idle);
        let mut picked = None;
        let mut click = |at: Pos2| {
            let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![Event::PointerMoved(at)], vec![], vec![button(true)], vec![button(false)], vec![], vec![]] {
                frame(&ctx, events, |ui| {
                    header(ui, &view, &Icons::load(ui.ctx(), view.game), &mut picked);
                });
            }
            picked.clone()
        };
        assert_eq!(click(pos2(240.0, 16.0)), None);
        // The second one of the open list.
        let picked = (40..90).step_by(6).find_map(|y| click(pos2(240.0, y as f32)).or_else(|| click(pos2(240.0, 16.0))));
        assert_eq!(picked.as_deref(), Some("Hardcore"));
    }

    #[test]
    fn wheel_changes_a_number_without_focus() {
        let ctx = egui::Context::default();
        let mut fields = Fields::default();
        let mut value = Some(65.0);
        let id = Id::unique("field");
        let over = Event::PointerMoved(pos2(20.0, 15.0));
        for events in [vec![], vec![over], vec![wheel_up()], vec![]] {
            frame(&ctx, events, |ui| {
                fields.number(ui, id, "최소", &mut value, 73.0);
            });
        }
        assert_eq!(value, Some(66.0));
        assert_eq!(ctx.memory(|m| m.focused()), None);

        // The pointer has rested here since the page was scrolled.
        fields.scrolled_at = Some(pos2(20.0, 15.0));
        frame(&ctx, vec![wheel_up()], |ui| {
            fields.number(ui, id, "최소", &mut value, 73.0);
        });
        assert_eq!(value, Some(66.0));
    }

    #[test]
    fn one_seller_counts_once_per_price() {
        let mut all = listings();
        all.extend(listings());
        all[3].account = "다른 계정".into();
        let counts: Vec<_> = grouped(&all).iter().map(|(_, count)| *count).collect();
        assert_eq!(counts, [1, 2, 2, 1]);
    }

    #[test]
    fn listing_age() {
        // 2024-03-01T00:00:00Z
        let now = 1_709_251_200;
        assert_eq!(ago("2024-02-29T21:00:00Z", now).as_deref(), Some("3시간 전"));
        assert_eq!(ago("2024-02-29T23:59:30Z", now).as_deref(), Some("방금 전"));
        assert_eq!(ago("2024-02-29T23:15:00Z", now).as_deref(), Some("45분 전"));
        assert_eq!(ago("2023-12-31T00:00:00Z", now).as_deref(), Some("61일 전"));
        assert_eq!(ago("today", now), None);
    }

    /// See snapshot.rs for how to run it; it does nothing otherwise.
    #[test]
    fn snapshot() {
        if std::env::var_os("SNAPSHOT_DIR").is_none() {
            return;
        }
        // Only when this test runs alone: the language belongs to the whole process.
        if std::env::var_os("SNAPSHOT_ENGLISH").is_some() {
            settings::change(|settings| settings.english = true);
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let load = |game, data: &str, file: &str| {
            let names = item::GameData::load(&root.join(data)).unwrap();
            let stats = item::StatData::load(&root.join(data)).unwrap();
            let text = std::fs::read_to_string(root.join("samples/ko").join(file)).unwrap();
            let item = item::parse(&text, game, &names).unwrap();
            let filters = Filters::new(&item, item::match_stats(&item, &stats));
            if filters.map {
                settings::change(|settings| {
                    let marks = [Mark::Danger, Mark::Warning, Mark::Good];
                    let rows = filters.stats.iter().skip(1).zip(marks);
                    settings.map_marks = rows.map(|(row, mark)| (mark_key(&row.line.text), mark)).collect();
                });
            }
            let candidates = match file.contains("unique-axe") {
                true => names.uniques_of("Vaal Hatchet").iter().map(|r| (r.name.to_string(), r.ref_name.to_string())).collect(),
                false => vec![],
            };
            let filters = candidates.is_empty().then_some(filters);
            let rates = Some(Rates { league: "Standard".into(), values: vec![("exalted", 346.3), ("chaos", 21.2)] });
            let search = match item.stack_size {
                Some(_) => Search::Offers(offers()),
                None => Search::Done { total: 42, page: String::new(), listings: market() },
            };
            let related = [("아트지리의 약속", Some(3.0)), ("필멸의 분노", None)];
            let prices = quotes::Prices {
                quote: Some(trade::Quote { chaos: 1165.0, graph: vec![0.0, 12.0, -4.0, 8.0, 22.0, 18.0, 31.0], page: String::new() }),
                related: related.map(|(name, chaos)| quotes::Related { name: name.into(), chaos, own: false }).into(),
                divine: Some(782.5),
            };
            let prices = if game == Game::Poe1 { prices } else { Default::default() };
            let view = View { game: Some(game), item: Some(item), filters, candidates, rates, prices, ..loaded(search) };
            Overlay::new(Shared::new(view.into()), mpsc::channel().0)
        };
        for (name, game, data, file) in [
            ("amulet", Game::Poe1, "data/poe1/ko", "rare-amulet-anointed-crafted.txt"),
            ("cloak", Game::Poe1, "data/poe1/ko", "unique-body-cloak-of-flame.txt"),
            ("rare", Game::Poe2, "data/poe2/ko", "poe2/rare-belt-rawhide.txt"),
            ("unique", Game::Poe1, "data/poe1/ko", "3.30-unique-corrupted-implicit-kaoms-primacy.txt"),
            ("gloves", Game::Poe2, "data/poe2/ko", "poe2/rare-gloves-armour.txt"),
            ("axe", Game::Poe1, "data/poe1/ko", "3.30-unique-axe-jack.txt"),
            ("map", Game::Poe1, "data/poe1/ko", "3.30-rare-map-atlas-drops.txt"),
            ("blight", Game::Poe1, "data/poe1/ko", "3.30-rare-blighted-map.txt"),
            ("mace", Game::Poe1, "data/poe1/ko", "3.30-rare-twohand-mace-unidentified-corrupted.txt"),
            ("currency", Game::Poe2, "data/poe2/ko", "poe2/currency-gnawed-rib.txt"),
        ] {
            let mut overlay = load(game, data, file);
            if name == "gloves" {
                // The line of an update comes with the next item, and there is none here.
                (overlay.revision, overlay.update) = (1, Some("2026.12.5".into()));
            }
            // Tall enough for every group.
            let height = if name == "amulet" { 1300 } else { 850 };
            crate::snapshot::save(name, &mut |ui| overlay.ui(ui), [575, height], 1.25);
        }
        let mut overlay = load(Game::Poe2, "data/poe2/ko", "poe2/currency-gnawed-rib.txt");
        overlay.view.lock().unwrap().search = Search::Login { page: String::new() };
        crate::snapshot::save("login", &mut |ui| overlay.ui(ui), [575, 400], 1.25);
        for (name, search) in [
            ("running", Search::Running(Instant::now() - Duration::from_millis(1240))),
            ("limited", Search::Limited { until: Instant::now() + Duration::from_secs(8), again: Some(true) }),
        ] {
            let mut overlay = load(Game::Poe2, "data/poe2/ko", "poe2/rare-gloves-armour.txt");
            {
                let mut view = overlay.view.lock().unwrap();
                (view.search, view.usual) = (search, Some(Duration::from_millis(1500)));
            }
            crate::snapshot::save(name, &mut |ui| overlay.ui(ui), [575, 850], 1.25);
        }
    }
}
