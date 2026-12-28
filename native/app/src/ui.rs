use std::sync::mpsc::Sender;

use eframe::egui::{self, Color32, RichText, Stroke};
use item::Rarity;

use crate::platform;
use crate::worker::{Job, Search, Shared, View};

const PANEL: Color32 = Color32::from_rgb(26, 32, 44);
const HEADER: Color32 = Color32::from_rgb(45, 55, 72);
const MUTED: Color32 = Color32::from_rgb(160, 174, 192);
const ERROR: Color32 = Color32::from_rgb(252, 129, 129);

pub struct Overlay {
    view: Shared,
    jobs: Sender<Job>,
    filter: String,
}

impl Overlay {
    pub fn new(view: Shared, jobs: Sender<Job>) -> Self {
        Self { view, jobs, filter: String::new() }
    }

    fn header(ui: &mut egui::Ui, view: &View) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(view.game.map_or("게임 대기 중", |game| game.label())).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("닫기").clicked() {
                    platform::hide_overlay();
                }
            });
        });
    }

    fn item(ui: &mut egui::Ui, view: &View) {
        let Some(item) = &view.item else { return };
        let color = match item.rarity {
            Some(Rarity::Unique) => Color32::from_rgb(214, 124, 66),
            Some(Rarity::Rare) => Color32::from_rgb(250, 240, 137),
            Some(Rarity::Magic) => Color32::from_rgb(144, 164, 255),
            _ => Color32::WHITE,
        };
        ui.label(RichText::new(&item.name).size(18.0).color(color));
        if item.base_type != item.name {
            ui.label(&item.base_type);
        }
        let mut facts = Vec::new();
        if let Some(level) = item.item_level {
            facts.push(format!("아이템 레벨 {level}"));
        }
        if let Some(level) = item.gem_level {
            facts.push(format!("젬 레벨 {level}"));
        }
        if let Some(tier) = item.map_tier {
            facts.push(format!("등급 {tier}"));
        }
        if let Some(quality) = item.quality {
            facts.push(format!("퀄리티 {quality}%"));
        }
        if item.corrupted {
            facts.push("타락".into());
        }
        if item.unidentified {
            facts.push("미확인".into());
        }
        if !facts.is_empty() {
            ui.label(RichText::new(facts.join(" · ")).color(MUTED));
        }
        for line in item.modifiers.iter().flat_map(|modifier| &modifier.lines) {
            ui.label(line);
        }
    }

    fn results(ui: &mut egui::Ui, view: &View, filter: &str) {
        match &view.search {
            Search::Idle => {}
            Search::Running => {
                ui.label(RichText::new("검색 중…").color(MUTED));
            }
            Search::Failed(error) => {
                ui.colored_label(ERROR, error);
            }
            Search::Done { total, listings } => {
                ui.label(RichText::new(format!("매물 {total}개")).color(MUTED));
                egui::Grid::new("listings").num_columns(3).striped(true).min_col_width(90.0).show(ui, |ui| {
                    for listing in listings.iter().filter(|l| filter.is_empty() || l.account.contains(filter)) {
                        let price = listing.price.as_ref();
                        let price = price.map_or("가격 없음".into(), |p| format!("{} {}", p.amount, p.currency));
                        ui.label(RichText::new(price).strong());
                        ui.label(listing.item_level.map(|level| format!("레벨 {level}")).unwrap_or_default());
                        ui.label(RichText::new(&listing.account).color(MUTED));
                        ui.end_row();
                    }
                });
            }
        }
    }
}

impl eframe::App for Overlay {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let mut picked = None;
        let frame = egui::Frame::new().fill(PANEL).stroke(Stroke::new(1.0, HEADER)).inner_margin(10.0);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            let view = self.view.lock().unwrap();
            Self::header(ui, &view);
            if let Some(league) = &view.league {
                egui::ComboBox::from_id_salt("league").selected_text(league).show_ui(ui, |ui| {
                    for id in &view.leagues {
                        if ui.selectable_label(id == league, id).clicked() {
                            picked = Some(id.clone());
                        }
                    }
                });
            }
            if let Some(notice) = &view.notice {
                ui.colored_label(ERROR, notice);
            }
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                Self::item(ui, &view);
                ui.separator();
                ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("판매자 찾기 (Shift+Space로 입력)"));
                Self::results(ui, &view, &self.filter);
                let ms = |time: Option<std::time::Duration>| time.map_or("-".into(), |t| t.as_millis().to_string());
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!(
                        "복사 {} ms · 표시 {} ms · 검색 {} ms",
                        ms(view.timings.copied),
                        ms(view.timings.shown),
                        ms(view.timings.searched)
                    ))
                    .small()
                    .color(MUTED),
                );
            });
        });
        if let Some(league) = picked {
            self.view.lock().unwrap().league = Some(league);
            let _ = self.jobs.send(Job::Search);
        }
    }
}
