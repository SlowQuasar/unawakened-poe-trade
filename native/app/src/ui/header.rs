//! The top of the price window: rates, league and the line about a new version.

use egui::{Align, Color32, FontId, Layout, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use crate::platform;
use crate::settings::t;
use crate::worker::{Rates, View};
use super::style::{BAR, INSTANT, Icons, TEXT, close_button, coin, muted, short};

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
pub(super) fn header(ui: &mut Ui, view: &View, icons: &Icons, picked: &mut Option<String>) {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateChoice {
    Restart,
    Later,
}

/// Says in `bar` that a new version waits for a restart.
pub fn update_line(ui: &mut Ui, bar: Rect, version: &str, notes: bool) -> Option<UpdateChoice> {
    const FILL: Color32 = Color32::from_rgb(38, 84, 66);
    const RESTART: Color32 = Color32::from_rgb(56, 120, 94);
    const QUIET: Color32 = Color32::from_rgb(190, 220, 205);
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
    // Takes no room of its own, so the caller decides how big the line is.
    let ui = &mut ui.new_child(area);
    ui.spacing_mut().item_spacing.x = 4.0;
    // Not a cross: it would be right under the one that closes the window.
    let later = button(ui, t("나중에", "Later"), QUIET, FILL).then_some(UpdateChoice::Later);
    let restart = button(ui, t("다시 시작", "Restart"), TEXT, RESTART).then_some(UpdateChoice::Restart);
    if notes && button(ui, t("변경 내용", "What's new"), QUIET, FILL) {
        platform::open_page(&format!("{}/releases/tag/v{version}", crate::update::REPOSITORY));
    }
    restart.or(later)
}
