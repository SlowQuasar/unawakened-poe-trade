use std::sync::mpsc::Sender;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use egui::{self, Align, Color32, Id, Layout, Pos2, RichText, Stroke, TextureHandle, Ui, vec2};
use item::{ParsedItem, Rarity};
use trade::{Listing, Offer};

use crate::filters::Filters;
use crate::platform;
use crate::worker::{Job, Search, Shared, Timings, View};

const PANEL: Color32 = Color32::from_rgb(26, 32, 44);
const HEADER: Color32 = Color32::from_rgb(45, 55, 72);
const MUTED: Color32 = Color32::from_rgb(160, 174, 192);
const ERROR: Color32 = Color32::from_rgb(252, 129, 129);
const ACCENT: Color32 = Color32::from_rgb(43, 108, 176);
const INSTANT: Color32 = Color32::from_rgb(104, 211, 145);
const NUMBER_WIDTH: f32 = 46.0;
const BADGE_WIDTH: f32 = 26.0;

pub struct Overlay {
    view: Shared,
    jobs: Sender<Job>,
    icons: Option<[TextureHandle; 3]>,
    revision: u64,
    fields: Fields,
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
        style.interaction.selectable_labels = false;
        style.visuals.popup_shadow = egui::Shadow::NONE;
        style.visuals.window_shadow = egui::Shadow::NONE;
        style.visuals.text_cursor.blink = false;
        style.visuals.override_text_color = Some(Color32::from_rgb(237, 242, 247));
    });
}

fn muted(text: impl Into<String>) -> RichText {
    RichText::new(text).color(MUTED)
}

/// One table cell of a fixed width; long text is cut off.
fn cell(ui: &mut Ui, width: f32, layout: Layout, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(vec2(width, 22.0), layout, |ui| {
        ui.set_min_width(width);
        add(ui);
    });
}

fn header(ui: &mut Ui, view: &View, picked: &mut Option<String>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(view.game.map_or("게임 대기 중", |game| game.label())).strong());
        if let Some(league) = &view.league {
            egui::ComboBox::from_id_salt("league").width(200.0).selected_text(league).show_ui(ui, |ui| {
                for id in &view.leagues {
                    if ui.selectable_label(id == league, id).clicked() && id != league {
                        *picked = Some(id.clone());
                    }
                }
            });
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button("닫기").clicked() {
                platform::hide_overlay();
            }
        });
    });
}

fn item_block(ui: &mut Ui, item: &ParsedItem) {
    let color = match item.rarity {
        Some(Rarity::Unique) => Color32::from_rgb(214, 124, 66),
        Some(Rarity::Rare) => Color32::from_rgb(250, 240, 137),
        Some(Rarity::Magic) => Color32::from_rgb(144, 164, 255),
        Some(Rarity::Gem) => Color32::from_rgb(56, 178, 172),
        _ => Color32::WHITE,
    };
    ui.label(RichText::new(&item.name).size(18.0).color(color));
    if item.base_type != item.name {
        ui.label(&item.base_type);
    }
    let mut facts = Vec::new();
    let numbers = [
        ("아이템 레벨", item.item_level),
        ("젬 레벨", item.gem_level),
        ("지도 등급", item.map_tier),
        ("퀄리티", item.quality),
        ("개수", item.stack_size.map(|(count, _)| count)),
    ];
    facts.extend(numbers.into_iter().filter_map(|(name, value)| Some(format!("{name} {}", value?))));
    let flags = [("타락", item.corrupted), ("미확인", item.unidentified), ("복제", item.mirrored)];
    facts.extend(flags.into_iter().filter(|(_, set)| *set).map(|(name, _)| name.to_string()));
    if !facts.is_empty() {
        ui.label(muted(facts.join(" · ")));
    }
}

fn filter_rows(ui: &mut Ui, filters: &mut Filters, fields: &mut Fields) {
    if filters.base_optional()
        && let Some(base) = &filters.base_type
    {
        ui.checkbox(&mut filters.base_enabled, format!("베이스: {base}"));
    }
    for (index, row) in filters.properties.iter_mut().enumerate() {
        let label = RichText::new(row.text());
        let id = Id::unique(("property", index));
        let numbers = Some((&mut row.min, &mut row.max, row.value));
        filter_row(ui, fields, id, label, None, &mut row.enabled, true, numbers);
    }
    if let Some(corrupted) = &mut filters.corrupted {
        let label = if corrupted.value { "타락한 매물만" } else { "타락하지 않은 매물만" };
        ui.checkbox(&mut corrupted.enabled, label);
    }
    if !filters.stats.is_empty() {
        ui.separator();
    }
    for (index, row) in filters.totals.iter_mut().chain(&mut filters.stats).enumerate() {
        let searchable = row.searchable();
        let label = RichText::new(&row.line.text);
        let value = row.value().filter(|_| searchable);
        let numbers = value.map(|value| (&mut row.min, &mut row.max, value));
        let id = Id::unique(("stat", index));
        filter_row(ui, fields, id, label, row.line.tier, &mut row.enabled, searchable, numbers);
    }
}

#[allow(clippy::too_many_arguments)]
fn filter_row(
    ui: &mut Ui,
    fields: &mut Fields,
    id: Id,
    label: RichText,
    tier: Option<u32>,
    enabled: &mut bool,
    searchable: bool,
    numbers: Option<(&mut Option<f64>, &mut Option<f64>, f64)>,
) {
    ui.horizontal(|ui| {
        let gap = ui.spacing().item_spacing.x;
        let width = ui.available_width() - 2.0 * NUMBER_WIDTH - BADGE_WIDTH - 3.0 * gap;
        ui.allocate_ui_with_layout(vec2(width, 22.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(width);
            let label = if *enabled { label } else { label.color(MUTED) };
            ui.add_enabled(searchable, egui::Checkbox::new(enabled, label));
        });
        cell(ui, BADGE_WIDTH, Layout::left_to_right(Align::Center), |ui| {
            if let Some(tier) = tier {
                ui.label(muted(format!("T{tier}")).small());
            }
        });
        if let Some((min, max, value)) = numbers {
            let changed = fields.number(ui, id.with("min"), "최소", min, value);
            // Editing a number means the user wants the condition.
            if fields.number(ui, id.with("max"), "최대", max, value) || changed {
                *enabled = true;
            }
        }
    });
}

/// Returns true when the user asks for the item listings instead of the exchange.
fn results(ui: &mut Ui, view: &View, icons: &[TextureHandle; 3]) -> bool {
    match &view.search {
        Search::Idle => {
            if view.filters.as_ref().is_some_and(|filters| !filters.auto_search()) {
                ui.label(muted("비교할 속성을 고르고 검색을 누르세요."));
            }
        }
        Search::Running => {
            ui.label(muted("검색 중…"));
        }
        Search::Failed(error) => {
            ui.colored_label(ERROR, error);
        }
        Search::Offers(offers) if offers.is_empty() => {
            ui.label(muted("교환소에 매물이 없습니다."));
            return ui.button("일반 검색으로 찾기").clicked();
        }
        Search::Offers(offers) => {
            for group in offers.chunk_by(|a, b| a.have_currency == b.have_currency) {
                ui.label(muted(format!("{} 교환", currency_name(&group[0].have_currency))));
                for offer in group {
                    offer_row(ui, offer, icons);
                }
            }
        }
        Search::Done { total: 0, .. } => {
            ui.label(muted("조건에 맞는 매물이 없습니다."));
        }
        Search::Done { total, listings } => {
            ui.label(muted(format!("매물 {total}개")));
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs() as i64);
            for listing in listings {
                listing_row(ui, listing, icons, now);
            }
        }
    }
    false
}

fn price(ui: &mut Ui, amount: f64, currency: &str, icons: &[TextureHandle; 3]) {
    ui.label(RichText::new(short(amount)).strong());
    match icons.iter().find(|icon| icon.name() == currency) {
        Some(icon) => ui.image((icon.id(), vec2(18.0, 18.0))),
        None => ui.add(egui::Label::new(currency_name(currency)).truncate()),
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

fn offer_row(ui: &mut Ui, offer: &Offer, icons: &[TextureHandle; 3]) {
    let left = Layout::left_to_right(Align::Center);
    ui.horizontal(|ui| {
        cell(ui, 110.0, left, |ui| price(ui, offer.have_amount / offer.want_amount, &offer.have_currency, icons));
        cell(ui, 90.0, left, |ui| {
            let ratio = format!("{} : {}", short(offer.have_amount), short(offer.want_amount));
            ui.add(egui::Label::new(muted(ratio)).truncate());
        });
        cell(ui, 90.0, left, |ui| {
            ui.add(egui::Label::new(format!("재고 {}", offer.stock)).truncate());
        });
        cell(ui, ui.available_width(), left, |ui| {
            ui.add(egui::Label::new(muted(&offer.account)).truncate());
        });
    });
}

fn listing_row(ui: &mut Ui, listing: &Listing, icons: &[TextureHandle; 3], now: i64) {
    let left = Layout::left_to_right(Align::Center);
    let row = ui.horizontal(|ui| {
        cell(ui, 110.0, left, |ui| match &listing.price {
            None => {
                ui.label(muted("가격 없음"));
            }
            Some(listed) => price(ui, listed.amount, &listed.currency, icons),
        });
        cell(ui, 26.0, left, |ui| {
            if listing.instant_buyout {
                ui.label(RichText::new("즉시").small().color(INSTANT));
            }
        });
        cell(ui, 76.0, left, |ui| {
            let mut facts = Vec::new();
            if listing.stack > 1 {
                facts.push(format!("{}개", listing.stack));
            }
            if let Some(level) = listing.item_level.filter(|level| *level > 0) {
                facts.push(format!("Lv{level}"));
            }
            ui.add(egui::Label::new(facts.join(" ")).truncate());
        });
        let rest = ui.available_width() - 72.0 - ui.spacing().item_spacing.x;
        cell(ui, rest, left, |ui| {
            ui.add(egui::Label::new(muted(&listing.account)).truncate());
        });
        cell(ui, 72.0, Layout::right_to_left(Align::Center), |ui| {
            ui.label(muted(ago(&listing.indexed, now).unwrap_or_default()));
        });
    });
    if !listing.mods.is_empty() {
        row.response.on_hover_ui(|ui| {
            for name in [&listing.name, &listing.type_line].into_iter().flatten().filter(|name| !name.is_empty()) {
                ui.label(RichText::new(name).strong());
            }
            for line in &listing.mods {
                ui.label(line);
            }
        });
    }
}

/// Names for the common currencies; others keep the trade site's id.
fn currency_name(id: &str) -> &str {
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
        ..1 => "방금 전".into(),
        1..60 => format!("{minutes}분 전"),
        60..1440 => format!("{}시간 전", minutes / 60),
        _ => format!("{}일 전", minutes / 1440),
    })
}

fn footer(ui: &mut Ui, timings: &Timings) {
    let ms = |time: Option<Duration>| time.map_or("-".into(), |time| time.as_millis().to_string());
    let (copied, shown, searched) = (ms(timings.copied), ms(timings.shown), ms(timings.searched));
    ui.add_space(6.0);
    ui.label(muted(format!("복사 {copied} ms · 표시 {shown} ms · 검색 {searched} ms")).small());
}

impl Overlay {
    pub fn new(view: Shared, jobs: Sender<Job>) -> Self {
        Self { view, jobs, icons: None, revision: 0, fields: Fields::default() }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let icons = self.icons.get_or_insert_with(|| {
            install_style(ui.ctx());
            load_icons(ui.ctx())
        });
        let fields = &mut self.fields;
        let mut picked = None;
        let mut search = false;
        let mut exchange = true;
        let mut guard = self.view.lock().unwrap();
        let view = &mut *guard;

        let new_item = std::mem::replace(&mut self.revision, view.revision) != view.revision;
        if new_item {
            fields.editing = None;
            ui.memory_mut(|m| m.stop_text_input());
        }

        let frame = egui::Frame::new().fill(PANEL).stroke(Stroke::new(1.0, HEADER)).inner_margin(10.0);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            header(ui, view, &mut picked);
            if let Some(notice) = &view.notice {
                ui.colored_label(ERROR, notice);
            }
            ui.separator();
            let mut area = egui::ScrollArea::vertical().auto_shrink(false);
            if new_item {
                area = area.vertical_scroll_offset(0.0);
            }
            area.show(ui, |ui| {
                if let Some(item) = &view.item {
                    item_block(ui, item);
                    ui.separator();
                }
                if let Some(filters) = &mut view.filters {
                    filter_rows(ui, filters, fields);
                    ui.add_space(4.0);
                    let ready = filters.can_search() && !matches!(view.search, Search::Running);
                    let button = egui::Button::new(RichText::new("검색").strong()).fill(ACCENT);
                    let clicked = ui
                        .add_enabled_ui(ready, |ui| ui.add_sized([ui.available_width(), 26.0], button).clicked())
                        .inner;
                    let submitted = std::mem::take(&mut fields.submit);
                    search = ready && (clicked || submitted);
                    ui.add_space(4.0);
                }
                if results(ui, view, icons) {
                    (search, exchange) = (true, false);
                }
                footer(ui, &view.timings);
            });
        });

        // A field that used the wheel clears the scroll; anything left moved the page.
        let (pointer, scroll) = ui.input(|i| (i.pointer.hover_pos(), i.smooth_scroll_delta.y));
        if scroll != 0.0 {
            fields.scrolled_at = pointer;
        }

        if let Some(league) = picked {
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
    use egui::{Event, RawInput, Rect, pos2};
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
            loaded(Search::Running),
            loaded(Search::Failed("요청 한도에 도달했습니다.".into())),
            loaded(Search::Offers(vec![])),
            loaded(Search::Offers(offers())),
            loaded(Search::Done { total: 0, listings: vec![] }),
            loaded(Search::Done { total: 120, listings: listings() }),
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
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let load = |game, data: &str, file: &str| {
            let names = item::GameData::load(&root.join(data)).unwrap();
            let stats = item::StatData::load(&root.join(data)).unwrap();
            let text = std::fs::read_to_string(root.join("../docs/analysis/samples/ko").join(file)).unwrap();
            let item = item::parse(&text, game, &names).unwrap();
            let filters = Filters::new(&item, item::match_stats(&item, &stats));
            let search = match item.stack_size {
                Some(_) => Search::Offers(offers()),
                None => Search::Done { total: 120, listings: listings() },
            };
            let view = View { game: Some(game), item: Some(item), filters: Some(filters), ..loaded(search) };
            Overlay::new(Shared::new(view.into()), mpsc::channel().0)
        };
        for (name, game, data, file) in [
            ("rare", Game::Poe2, "testdata/poe2/ko", "poe2/rare-belt-rawhide.txt"),
            ("unique", Game::Poe1, "testdata/poe1/ko", "3.30-unique-corrupted-implicit-kaoms-primacy.txt"),
            ("gloves", Game::Poe2, "testdata/poe2/ko", "poe2/rare-gloves-armour.txt"),
            ("axe", Game::Poe1, "testdata/poe1/ko", "3.30-unique-axe-jack.txt"),
            ("currency", Game::Poe2, "testdata/poe2/ko", "poe2/currency-gnawed-rib.txt"),
        ] {
            crate::snapshot::save(name, &mut load(game, data, file), [575, 850], 1.25);
        }
    }
}
