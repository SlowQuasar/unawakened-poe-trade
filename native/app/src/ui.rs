use std::sync::mpsc::Sender;
use std::time::{SystemTime, UNIX_EPOCH};

use egui::{self, Align, Color32, CornerRadius, FontId, Frame, Id, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, Ui, pos2, vec2};
use item::{ParsedItem, Rarity};
use trade::{Listing, Offer};

use crate::filters::{Filters, PropertyRow, StatRow};
use crate::font::bold;
use crate::platform;
use crate::settings::{self, Mark, mark_key, t};
use crate::settings_ui::Screen;
use crate::worker::{Job, Rates, Search, Shared, View};

pub const PANEL: Color32 = Color32::from_rgb(23, 22, 20);
const BAR: Color32 = Color32::from_rgb(33, 31, 27);
const RESULTS: Color32 = Color32::from_rgb(29, 27, 24);
const INPUT: Color32 = Color32::from_rgb(14, 13, 12);
const LINE: Color32 = Color32::from_rgb(53, 49, 42);
const BORDER: Color32 = Color32::from_rgb(74, 67, 56);
const TEXT: Color32 = Color32::from_rgb(243, 238, 229);
pub const MUTED: Color32 = Color32::from_rgb(160, 151, 135);
const FAINT: Color32 = Color32::from_rgb(106, 97, 82);
pub const GOLD: Color32 = Color32::from_rgb(201, 164, 92);
pub const ERROR: Color32 = Color32::from_rgb(240, 130, 115);
const INSTANT: Color32 = Color32::from_rgb(127, 196, 138);
const UNIQUE: Color32 = Color32::from_rgb(224, 138, 78);
const SIDE: i8 = 14;
const FOOTER: f32 = 32.0;
const NUMBER_WIDTH: f32 = 52.0;
const BADGE_WIDTH: f32 = 24.0;
const MARK_WIDTH: f32 = 44.0;
const WARNING: Color32 = Color32::from_rgb(232, 184, 74);

pub struct Overlay {
    view: Shared,
    jobs: Sender<Job>,
    icons: Option<[TextureHandle; 3]>,
    revision: u64,
    fields: Fields,
    settings: Screen,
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

fn load_icons(ctx: &egui::Context) -> [TextureHandle; 3] {
    let files: [(&str, &[u8]); 3] = [
        ("divine", include_bytes!("../assets/divine.png")),
        ("chaos", include_bytes!("../assets/chaos.png")),
        ("exalted", include_bytes!("../assets/exa.png")),
    ];
    files.map(|(name, bytes)| {
        // The files are embedded 8-bit RGBA, checked by the tests.
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().expect("embedded icon");
        let mut pixels = vec![0; reader.output_buffer_size().expect("embedded icon")];
        let info = reader.next_frame(&mut pixels).expect("embedded icon");
        let size = [info.width as usize, info.height as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, &pixels[..info.buffer_size()]);
        ctx.load_texture(name, image, egui::TextureOptions::LINEAR)
    })
}

/// Set once: nothing that blurs, fades or blinks, because every repaint is drawn by the CPU.
fn install_style(ctx: &egui::Context) {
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
        visuals.selection.bg_fill = Color32::from_rgb(92, 74, 40);
        visuals.selection.stroke = Stroke::new(1.0, GOLD);
        let widgets = &mut visuals.widgets;
        for (state, fill, edge) in [
            (&mut widgets.noninteractive, PANEL, LINE),
            (&mut widgets.inactive, BAR, LINE),
            (&mut widgets.hovered, Color32::from_rgb(45, 42, 36), FAINT),
            (&mut widgets.active, Color32::from_rgb(58, 53, 44), GOLD),
            (&mut widgets.open, Color32::from_rgb(45, 42, 36), FAINT),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::new(1.0, edge);
            state.fg_stroke = Stroke::new(1.0, MUTED);
            state.corner_radius = CornerRadius::same(2);
            state.expansion = 0.0;
        }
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

/// A block across the whole window, with a line above it.
pub fn section<R>(ui: &mut Ui, fill: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let frame = Frame::new().fill(fill).inner_margin(Margin::symmetric(SIDE, 7));
    let shown = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 4.0;
        add(ui)
    });
    let rect = shown.response.rect;
    ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0, LINE));
    shown.inner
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

fn header(ui: &mut Ui, view: &mut View, picked: &mut Option<String>) {
    let frame = Frame::new().fill(BAR).inner_margin(Margin { left: SIDE, right: 8, top: 5, bottom: 5 });
    frame.show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(view.game.map_or(t("게임 대기 중", "Waiting for the game"), |game| game.label())).font(bold(14.0)));
            if let Some(league) = &view.league {
                let shown = muted(league);
                egui::ComboBox::from_id_salt("league").width(180.0).selected_text(shown).show_ui(ui, |ui| {
                    for id in &view.leagues {
                        if ui.selectable_label(id == league, id).clicked() && id != league {
                            *picked = Some(id.clone());
                        }
                    }
                });
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if close_button(ui) {
                    platform::hide_overlay();
                }
                let text = if view.settings_open { t("돌아가기", "Back") } else { t("설정", "Settings") };
                if ui.button(muted(text)).clicked() {
                    view.settings_open = !view.settings_open;
                }
            });
        });
    });
}

fn item_block(ui: &mut Ui, item: &ParsedItem) {
    let color = match item.rarity {
        Some(Rarity::Unique) => UNIQUE,
        Some(Rarity::Rare) => Color32::from_rgb(241, 226, 122),
        Some(Rarity::Magic) => Color32::from_rgb(150, 168, 250),
        Some(Rarity::Gem) => Color32::from_rgb(76, 190, 182),
        _ => TEXT,
    };
    ui.label(RichText::new(&item.name).font(bold(19.0)).color(color));
    let mut facts = Vec::new();
    if item.base_type != item.name {
        facts.push(item.base_type.clone());
    }
    let numbers = [
        (t("아이템 레벨", "Item level"), item.item_level),
        (t("젬 레벨", "Gem level"), item.gem_level),
        (t("지도 등급", "Map tier"), item.map_tier),
        (t("퀄리티", "Quality"), item.quality),
        (t("개수", "Count"), item.stack_size.map(|(count, _)| count)),
    ];
    facts.extend(numbers.into_iter().filter_map(|(name, value)| Some(format!("{name} {}", value?))));
    let flags = [(t("타락", "Corrupted"), item.corrupted), (t("미확인", "Unidentified"), item.unidentified), (t("복제", "Mirrored"), item.mirrored)];
    facts.extend(flags.into_iter().filter(|(_, set)| *set).map(|(name, _)| name.to_string()));
    if !facts.is_empty() {
        ui.label(muted(facts.join(" · ")));
    }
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
    filter_row(ui, fields, id, row.property.text(row.value), Badge::Tier(None), &mut row.enabled, true, numbers);
}

fn mark_style(mark: Mark) -> (Color32, &'static str) {
    match mark {
        Mark::Danger => (ERROR, t("위험", "danger")),
        Mark::Warning => (WARNING, t("주의", "caution")),
        Mark::Good => (INSTANT, t("좋음", "good")),
    }
}

/// Shows how the user rated a map modifier; a click changes it.
fn mark_button(ui: &mut Ui, key: &str, mark: Option<Mark>) {
    let (color, text) = mark.map_or((FAINT, t("표시", "mark")), mark_style);
    let (rect, response) = ui.allocate_exact_size(vec2(MARK_WIDTH, 20.0), Sense::click());
    let edge = if response.hovered() { GOLD } else { color };
    ui.painter().rect_stroke(rect, CornerRadius::same(2), Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, FontId::proportional(12.0), color);
    if response.clicked() {
        settings::change(|settings| match Mark::next(mark) {
            Some(mark) => _ = settings.map_marks.insert(key.into(), mark),
            None => _ = settings.map_marks.remove(key),
        });
    }
}

/// The verdict on a map, before any price: what the user marked before.
fn map_summary(ui: &mut Ui, filters: &Filters) {
    let marks: Vec<Mark> = settings::with(|settings| {
        filters.stats.iter().filter_map(|row| settings.map_marks.get(&mark_key(&row.line.text)).copied()).collect()
    });
    if marks.is_empty() {
        let hint = t("표시한 옵션 없음 · 옵션 옆 버튼으로 위험을 표시하세요", "No marked modifiers · mark them with the buttons below");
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
fn unique_picker(ui: &mut Ui, candidates: &[(String, String)]) -> Option<String> {
    let mut picked = None;
    section(ui, PANEL, |ui| {
        title(ui, t("미확인 고유 아이템입니다. 어떤 아이템인가요?", "Unidentified unique. Which one is it?"));
        egui::ScrollArea::vertical().id_salt("uniques").auto_shrink([false, true]).show(ui, |ui| {
            for (name, ref_name) in candidates {
                let text = RichText::new(name).color(UNIQUE);
                if ui.add_sized([ui.available_width() - 8.0, 32.0], egui::Button::new(text)).clicked() {
                    picked = Some(ref_name.clone());
                }
            }
        });
    });
    picked
}

fn stat_row(ui: &mut Ui, fields: &mut Fields, id: Id, row: &mut StatRow, map: bool) {
    let searchable = row.searchable();
    let numbers = row.value().filter(|_| searchable).map(|value| (&mut row.min, &mut row.max, value));
    let badge = if map { Badge::Mark(mark_key(&row.line.text)) } else { Badge::Tier(row.line.tier) };
    filter_row(ui, fields, id, row.line.text.clone(), badge, &mut row.enabled, searchable, numbers);
}

fn filter_rows(ui: &mut Ui, filters: &mut Filters, fields: &mut Fields) {
    if !filters.totals.is_empty() || filters.properties.iter().any(|row| row.main) {
        section(ui, PANEL, |ui| {
            title(ui, t("핵심 수치", "Main numbers"));
            for (index, row) in filters.properties.iter_mut().enumerate().filter(|(_, row)| row.main) {
                property_row(ui, fields, index, row);
            }
            for (index, row) in filters.totals.iter_mut().enumerate() {
                stat_row(ui, fields, Id::unique(("total", index)), row, false);
            }
        });
    }
    if !filters.stats.is_empty() {
        section(ui, PANEL, |ui| {
            title(ui, t("옵션", "Modifiers"));
            for (index, row) in filters.stats.iter_mut().enumerate() {
                stat_row(ui, fields, Id::unique(("stat", index)), row, filters.map);
            }
        });
    }
    let active = filters.other_conditions();
    if !filters.base_optional() && filters.corrupted.is_none() && filters.properties.iter().all(|row| row.main) {
        return;
    }
    section(ui, PANEL, |ui| {
        let mut text = t("기타 조건", "Other conditions").to_owned();
        if !active.is_empty() {
            text = format!("{text} · {}", active.join(", "));
        }
        egui::CollapsingHeader::new(muted(text)).id_salt("other").show_unindented(ui, |ui| {
            if filters.base_optional()
                && let Some(base) = &filters.base_type
            {
                check(ui, &mut filters.base_enabled, true, format!("{}: {base}", t("같은 베이스만", "Only this base")), None);
            }
            for (index, row) in filters.properties.iter_mut().enumerate().filter(|(_, row)| !row.main) {
                property_row(ui, fields, index, row);
            }
            if let Some(corrupted) = &mut filters.corrupted {
                let label = if corrupted.value { t("타락한 매물만", "Only corrupted") } else { t("타락하지 않은 매물만", "Only not corrupted") };
                check(ui, &mut corrupted.enabled, true, label.into(), None);
            }
        });
    });
}

/// What stands between the text of a row and its numbers.
enum Badge {
    Tier(Option<u32>),
    Mark(String),
}

#[allow(clippy::too_many_arguments)]
fn filter_row(
    ui: &mut Ui,
    fields: &mut Fields,
    id: Id,
    label: String,
    badge: Badge,
    enabled: &mut bool,
    searchable: bool,
    numbers: Option<(&mut Option<f64>, &mut Option<f64>, f64)>,
) {
    ui.horizontal(|ui| {
        let gap = ui.spacing().item_spacing.x;
        let mark = match &badge {
            Badge::Mark(key) => settings::with(|settings| settings.map_marks.get(key).copied()),
            Badge::Tier(_) => None,
        };
        let badge_width = if matches!(badge, Badge::Mark(_)) { MARK_WIDTH } else { BADGE_WIDTH };
        let width = ui.available_width() - 2.0 * NUMBER_WIDTH - badge_width - 3.0 * gap;
        ui.allocate_ui_with_layout(vec2(width, 24.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(width);
            check(ui, enabled, searchable, label, mark.map(|mark| mark_style(mark).0));
        });
        cell(ui, badge_width, Layout::right_to_left(Align::Center), |ui| {
            match badge {
                Badge::Tier(Some(tier)) => _ = ui.label(muted(format!("T{tier}")).small()),
                Badge::Tier(None) => {}
                Badge::Mark(key) => mark_button(ui, &key, mark),
            }
        });
        if let Some((min, max, value)) = numbers {
            if !*enabled {
                ui.visuals_mut().override_text_color = Some(MUTED);
            }
            let changed = fields.number(ui, id.with("min"), t("최소", "min"), min, value);
            // Editing a number means the user wants the condition.
            if fields.number(ui, id.with("max"), t("최대", "max"), max, value) || changed {
                *enabled = true;
            }
        }
    });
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
fn summary(ui: &mut Ui, total: u64, groups: &[(&Listing, usize)], icons: &[TextureHandle; 3]) {
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        let prices: Vec<_> = groups.iter().filter_map(|(listing, _)| listing.price.as_ref()).collect();
        if let Some(lowest) = prices.first() {
            ui.label(muted(t("최저", "lowest")).small());
            price(ui, 20.0, lowest.amount, &lowest.currency, icons);
        }
        if prices.len() >= 3 {
            let middle = prices[(prices.len() - 1) / 2];
            ui.add_space(12.0);
            ui.label(muted(match t("ko", "en") {
                "en" => format!("median of {}", prices.len()),
                _ => format!("{}개 중간값", prices.len()),
            }).small());
            price(ui, 20.0, middle.amount, &middle.currency, icons);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(muted(format!("{} {total}{}", t("매물", "listings"), t("개", ""))).small());
        });
    });
}

/// Returns true when the user asks for the item listings instead of the exchange.
fn results(ui: &mut Ui, view: &View, icons: &[TextureHandle; 3]) -> bool {
    match &view.search {
        Search::Idle => {
            if view.filters.as_ref().is_some_and(|filters| !filters.auto_search()) {
                ui.label(muted(t("비교할 조건을 고르고 검색을 누르세요.", "Choose what to compare, then press Search.")));
            }
        }
        Search::Running => {
            ui.label(muted(t("검색 중…", "Searching…")));
        }
        Search::Failed(error) => {
            ui.colored_label(ERROR, error);
        }
        Search::Offers(offers) if offers.is_empty() => {
            ui.label(muted(t("교환소에 매물이 없습니다.", "The exchange has no offers.")));
            return ui.button(t("일반 검색으로 찾기", "Search the listings instead")).clicked();
        }
        Search::Offers(offers) => {
            scroll(ui, |ui| {
                for group in offers.chunk_by(|a, b| a.have_currency == b.have_currency) {
                    title(ui, &format!("{} {}", currency_name(&group[0].have_currency), t("교환", "offers")));
                    for offer in group {
                        offer_row(ui, offer, icons);
                    }
                }
            });
        }
        Search::Done { total: 0, .. } => {
            ui.label(muted(t("조건에 맞는 매물이 없습니다.", "Nothing matches these conditions.")));
        }
        Search::Done { total, listings, .. } => {
            let groups = grouped(listings);
            summary(ui, *total, &groups, icons);
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs() as i64);
            scroll(ui, |ui| {
                for (listing, count) in groups {
                    listing_row(ui, listing, count, icons, now);
                }
            });
        }
    }
    false
}

fn scroll(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical().id_salt("results").auto_shrink([false, false]).show(ui, add);
}

fn price(ui: &mut Ui, size: f32, amount: f64, currency: &str, icons: &[TextureHandle; 3]) {
    ui.label(RichText::new(short(amount)).font(bold(size)).color(Color32::WHITE));
    coin(ui, currency, 20.0, icons);
}

fn coin(ui: &mut Ui, currency: &str, size: f32, icons: &[TextureHandle; 3]) {
    match icons.iter().find(|icon| icon.name() == currency) {
        Some(icon) => ui.image((icon.id(), vec2(size, size))),
        None => ui.add(egui::Label::new(currency_name(currency)).truncate()),
    };
}

/// A thin line between rows.
fn rule(ui: &Ui, row: Rect) {
    ui.painter().hline(row.x_range(), row.bottom() + 2.0, Stroke::new(1.0, Color32::from_rgb(40, 37, 32)));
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

fn offer_row(ui: &mut Ui, offer: &Offer, icons: &[TextureHandle; 3]) {
    let left = Layout::left_to_right(Align::Center);
    let row = ui.horizontal(|ui| {
        cell(ui, 110.0, left, |ui| price(ui, 16.0, offer.have_amount / offer.want_amount, &offer.have_currency, icons));
        cell(ui, 90.0, left, |ui| {
            let ratio = format!("{} : {}", short(offer.have_amount), short(offer.want_amount));
            ui.add(egui::Label::new(muted(ratio)).truncate());
        });
        cell(ui, 90.0, left, |ui| {
            ui.add(egui::Label::new(format!("{} {}", t("재고", "stock"), offer.stock)).truncate());
        });
        cell(ui, ui.available_width(), left, |ui| {
            ui.add(egui::Label::new(muted(&offer.account)).truncate());
        });
    });
    rule(ui, row.response.rect);
}

fn listing_row(ui: &mut Ui, listing: &Listing, count: usize, icons: &[TextureHandle; 3], now: i64) {
    let left = Layout::left_to_right(Align::Center);
    let row = ui.horizontal(|ui| {
        cell(ui, 110.0, left, |ui| match &listing.price {
            None => {
                ui.label(muted(t("가격 없음", "no price")));
            }
            Some(listed) => price(ui, 16.0, listed.amount, &listed.currency, icons),
        });
        cell(ui, 44.0, left, |ui| {
            if count > 1 {
                ui.label(RichText::new(format!("×{count}")).small().color(GOLD));
            }
            if listing.stack > 1 {
                ui.label(muted(format!("{}{}", listing.stack, t("개", " pcs"))).small());
            }
        });
        cell(ui, 26.0, left, |ui| {
            if listing.instant_buyout {
                ui.label(RichText::new(t("즉시", "buy")).small().color(INSTANT));
            }
        });
        let (dot, _) = ui.allocate_exact_size(vec2(7.0, 7.0), Sense::hover());
        ui.painter().circle_filled(dot.center(), 3.5, if listing.online.is_some() { INSTANT } else { FAINT });
        let rest = ui.available_width() - 72.0 - ui.spacing().item_spacing.x;
        cell(ui, rest, left, |ui| {
            ui.add(egui::Label::new(muted(&listing.account)).truncate());
        });
        cell(ui, 72.0, Layout::right_to_left(Align::Center), |ui| {
            ui.label(muted(ago(&listing.indexed, now).unwrap_or_default()));
        });
    });
    rule(ui, row.response.rect);
    if !listing.mods.is_empty() {
        row.response.on_hover_ui(|ui| {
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

/// Names for the common currencies; others keep the trade site's id.
fn currency_name(id: &str) -> &str {
    if t("ko", "en") == "en" {
        return id;
    }
    match id {
        "alch" => "연금술",
        "divine" => "신성한 오브",
        "chaos" => "카오스 오브",
        "exalted" => "엑잘티드 오브",
        "annul" => "소멸",
        "aug" => "확장",
        "chance" => "기회",
        "fusing" => "연결",
        "mirror" => "거울",
        "regal" => "제왕",
        "transmute" => "변환",
        "vaal" => "바알",
        id => id,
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

fn footer(ui: &mut Ui, search: &Search, rates: Option<&Rates>, icons: &[TextureHandle; 3]) {
    section(ui, PANEL, |ui| {
        ui.horizontal(|ui| {
            ui.label(muted(t("Esc 닫기", "Esc closes")).small());
            if let Some(rates) = rates {
                ui.add_space(8.0);
                coin(ui, "divine", 16.0, icons);
                for (currency, value) in &rates.values {
                    ui.label(muted(format!("= {}", short(*value))).small());
                    coin(ui, currency, 16.0, icons);
                }
            }
            if let Search::Done { page, .. } = search {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let link = RichText::new(t("거래소에서 보기", "Open on the trade site")).small().color(GOLD);
                    if ui.add(egui::Label::new(link).sense(Sense::click())).clicked() {
                        platform::open_page(page);
                    }
                });
            }
        });
    });
}

impl Overlay {
    pub fn new(view: Shared, jobs: Sender<Job>) -> Self {
        Self { view, jobs, icons: None, revision: 0, fields: Fields::default(), settings: Screen::default() }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let icons = self.icons.get_or_insert_with(|| {
            install_style(ui.ctx());
            load_icons(ui.ctx())
        });
        let fields = &mut self.fields;
        // Only acts when the value is new.
        ui.ctx().set_zoom_factor(settings::current().zoom as f32 / 100.0);
        let mut picked = None;
        let mut search = false;
        let mut exchange = true;
        let mut identified = None;
        let mut guard = self.view.lock().unwrap();
        let view = &mut *guard;

        let was_open = view.settings_open;
        if platform::take_settings_request() {
            view.settings_open = true;
        }
        if !view.settings_open {
            self.settings = Screen::default();
        }
        let new_item = std::mem::replace(&mut self.revision, view.revision) != view.revision;
        if new_item {
            fields.editing = None;
            ui.memory_mut(|m| m.stop_text_input());
        }

        let frame = Frame::new().fill(PANEL).stroke(Stroke::new(1.0, BORDER)).inner_margin(1.0);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let height = ui.available_height();
            header(ui, view, &mut picked);
            if view.settings_open {
                self.settings.ui(ui);
                return;
            }
            if let Some(notice) = &view.notice {
                section(ui, PANEL, |ui| ui.colored_label(ERROR, notice));
            }
            if let Some(item) = &view.item {
                section(ui, PANEL, |ui| {
                    item_block(ui, item);
                    if let Some(filters) = view.filters.as_ref().filter(|filters| filters.map) {
                        map_summary(ui, filters);
                    }
                });
                if !view.candidates.is_empty() {
                    identified = unique_picker(ui, &view.candidates);
                }
            } else if view.notice.is_none() {
                let key = settings::current().price_key;
                let text = match t("ko", "en") {
                    "en" => format!("Point at an item in the game and press {key}."),
                    _ => format!("게임에서 아이템에 마우스를 올리고 {key} 키를 누르세요."),
                };
                section(ui, PANEL, |ui| ui.label(muted(text)));
            }
            if let Some(filters) = &mut view.filters {
                // The rest of the window belongs to the prices, however many conditions there are.
                let mut area = egui::ScrollArea::vertical().id_salt("conditions").max_height(height * 0.5);
                if new_item {
                    area = area.vertical_scroll_offset(0.0);
                }
                area.auto_shrink([false, true]).show(ui, |ui| filter_rows(ui, filters, fields));
                section(ui, PANEL, |ui| {
                    let ready = filters.can_search() && !matches!(view.search, Search::Running);
                    let text = RichText::new(t("검색", "Search")).font(bold(14.0)).color(PANEL);
                    let button = egui::Button::new(text).fill(GOLD).stroke(Stroke::NONE);
                    let clicked = ui
                        .add_enabled_ui(ready, |ui| ui.add_sized([ui.available_width(), 32.0], button).clicked())
                        .inner;
                    let submitted = std::mem::take(&mut fields.submit);
                    search = ready && (clicked || submitted);
                });
                let rest = (ui.available_height() - FOOTER).max(0.0);
                ui.allocate_ui(vec2(ui.available_width(), rest), |ui| {
                    let wants_listings = section(ui, RESULTS, |ui| {
                        ui.set_height((rest - 14.0).max(0.0));
                        results(ui, view, icons)
                    });
                    if wants_listings {
                        (search, exchange) = (true, false);
                    }
                });
                let rates = view.rates.as_ref().filter(|rates| Some(&rates.league) == view.league.as_ref());
                footer(ui, &view.search, rates, icons);
            }
        });

        // A field that used the wheel clears the scroll; anything left moved the page.
        let (pointer, scroll) = ui.input(|i| (i.pointer.hover_pos(), i.smooth_scroll_delta.y));
        if scroll != 0.0 {
            fields.scrolled_at = pointer;
        }

        if let Some(name) = identified {
            // Cleared at once, so a second click cannot pick another one.
            view.candidates.clear();
            view.search = Search::Running;
            let _ = self.jobs.send(Job::Identify(name));
        }
        // On leaving, so that trying several choices costs one request.
        if was_open && !view.settings_open {
            let _ = self.jobs.send(Job::Reload);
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
        if search {
            // Shown at once, so a second click cannot queue the same search.
            view.search = Search::Running;
            let _ = self.jobs.send(Job::Search { exchange });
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
            View { settings_open: true, ..loaded(Search::Idle) },
            loaded(Search::Running),
            loaded(Search::Failed("요청 한도에 도달했습니다.".into())),
            View { candidates: vec![("가".into(), "A".into())], filters: None, ..loaded(Search::Idle) },
            View { rates: Some(Rates { league: "Standard".into(), values: vec![("chaos", 180.0)] }), ..loaded(Search::Running) },
            loaded(Search::Offers(vec![])),
            loaded(Search::Offers(offers())),
            loaded(Search::Done { total: 0, page: String::new(), listings: vec![] }),
            loaded(Search::Done { total: 120, page: String::new(), listings: listings() }),
        ];
        for view in phases {
            let ctx = egui::Context::default();
            let (jobs, queue) = mpsc::channel();
            let mut overlay = Overlay::new(Shared::new(view.into()), jobs);
            for _ in 0..3 {
                frame(&ctx, vec![], |ui| overlay.ui(ui));
                assert_eq!(ctx.memory(|m| m.focused()), None);
            }
            assert!(!ctx.has_requested_repaint(), "must settle instead of repainting forever");
            assert!(queue.try_recv().is_err());
        }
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
            let text = std::fs::read_to_string(root.join("../docs/analysis/samples/ko").join(file)).unwrap();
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
            let view = View { game: Some(game), item: Some(item), filters, candidates, rates, ..loaded(search) };
            Overlay::new(Shared::new(view.into()), mpsc::channel().0)
        };
        for (name, game, data, file) in [
            ("rare", Game::Poe2, "testdata/poe2/ko", "poe2/rare-belt-rawhide.txt"),
            ("unique", Game::Poe1, "testdata/poe1/ko", "3.30-unique-corrupted-implicit-kaoms-primacy.txt"),
            ("gloves", Game::Poe2, "testdata/poe2/ko", "poe2/rare-gloves-armour.txt"),
            ("axe", Game::Poe1, "testdata/poe1/ko", "3.30-unique-axe-jack.txt"),
            ("map", Game::Poe1, "testdata/poe1/ko", "3.30-rare-map-atlas-drops.txt"),
            ("currency", Game::Poe2, "testdata/poe2/ko", "poe2/currency-gnawed-rib.txt"),
        ] {
            crate::snapshot::save(name, &mut load(game, data, file), [575, 850], 1.25);
        }
        let view = View { settings_open: true, ..loaded(Search::Idle) };
        crate::snapshot::save("settings", &mut Overlay::new(Shared::new(view.into()), mpsc::channel().0), [575, 850], 1.25);
    }
}
