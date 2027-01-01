//! The colours and the small parts that every window is made of.

use egui::{Color32, CornerRadius, FontId, Layout, Rect, RichText, Sense, Stroke, TextureHandle, Ui, pos2, vec2};
use crate::font::bold;
use crate::settings::t;

pub const PANEL: Color32 = Color32::from_rgb(45, 55, 72);
pub const BAR: Color32 = Color32::from_rgb(26, 32, 44);
const INPUT: Color32 = BAR;
pub const BUTTON: Color32 = Color32::from_rgb(74, 85, 104);
const LINE: Color32 = BUTTON;
pub(super) const STRIPE: Color32 = Color32::from_rgb(55, 65, 83);
pub(super) const BORDER: Color32 = BAR;
pub const TEXT: Color32 = Color32::from_rgb(237, 242, 247);
pub const MUTED: Color32 = Color32::from_rgb(160, 174, 192);
pub const FAINT: Color32 = Color32::from_rgb(113, 128, 150);
/// Marks what is chosen.
pub const CHOSEN: Color32 = Color32::from_rgb(203, 213, 224);
pub const ERROR: Color32 = Color32::from_rgb(240, 130, 115);
pub const INSTANT: Color32 = Color32::from_rgb(127, 196, 138);
pub(super) const CORRUPTED: Color32 = Color32::from_rgb(245, 101, 101);
pub(super) const UNIQUE: Color32 = Color32::from_rgb(224, 138, 78);
pub const PREFIX: Color32 = Color32::from_rgb(144, 205, 244);
pub const SUFFIX: Color32 = Color32::from_rgb(246, 178, 132);
pub(super) const SIDE: i8 = 14;
pub const WARNING: Color32 = Color32::from_rgb(232, 184, 74);
/// The icons and names of all currency of one game, made by tools/currency-icons.py.
pub(super) struct Icons {
    sheet: TextureHandle,
    /// Id and Korean name, in the order of the sheet.
    names: &'static str,
}

impl Icons {
    const COLUMNS: usize = 16;
    const SIZE: usize = 40;

    pub(super) fn load(ctx: &egui::Context, game: Option<core_types::Game>) -> Self {
        let (bytes, names): (&[u8], _) = match game {
            Some(core_types::Game::Poe2) => (include_bytes!("../../assets/currency-poe2.png"), include_str!("../../assets/currency-poe2.txt")),
            _ => (include_bytes!("../../assets/currency-poe1.png"), include_str!("../../assets/currency-poe1.txt")),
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

    /// Draws it there, if there is such an icon.
    pub(super) fn paint(&self, painter: &egui::Painter, place: Rect, currency: &str) {
        if let Some((part, _)) = self.find(currency) {
            painter.image(self.sheet.id(), place, part, Color32::WHITE);
        }
    }

    pub(super) fn name<'a>(&self, currency: &'a str) -> &'a str {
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
        visuals.selection.stroke = Stroke::new(1.0, CHOSEN);
        let widgets = &mut visuals.widgets;
        for (state, fill, edge) in [
            (&mut widgets.noninteractive, PANEL, LINE),
            (&mut widgets.inactive, BUTTON, BUTTON),
            (&mut widgets.hovered, STRIPE, FAINT),
            (&mut widgets.active, STRIPE, CHOSEN),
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
pub(super) fn cell(ui: &mut Ui, width: f32, layout: Layout, add: impl FnOnce(&mut Ui)) {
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

pub fn heading(ui: &mut Ui, (name, color): (&str, Color32), count: Option<usize>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(Rect::from_min_size(rect.min + vec2(0.0, 3.0), vec2(3.0, 14.0)), CornerRadius::same(1), color);
    let write = |x: f32, text: &str, size: f32, color: Color32| {
        painter.text(pos2(x, rect.center().y), egui::Align2::LEFT_CENTER, text, FontId::proportional(size), color).right()
    };
    let mut end = write(rect.left() + 10.0, name, 13.0, color);
    if let Some(count) = count {
        end = write(end + 6.0, &count.to_string(), 12.0, MUTED);
    }
    painter.hline(end + 8.0..=rect.right(), rect.center().y, Stroke::new(1.0, LINE));
}

pub(super) fn price(ui: &mut Ui, size: f32, amount: f64, currency: &str, icons: &Icons) {
    ui.label(RichText::new(short(amount)).font(bold(size)).color(Color32::WHITE));
    coin(ui, currency, 20.0, icons);
}

pub(super) fn coin(ui: &mut Ui, currency: &str, size: f32, icons: &Icons) {
    match icons.find(currency) {
        Some((part, _)) => ui.add(egui::Image::new((icons.sheet.id(), vec2(size, size))).uv(part)).on_hover_text(icons.name(currency)),
        None => ui.add(egui::Label::new(currency).truncate()),
    };
}

/// Enough digits to compare prices, also far below 1.
pub(super) fn short(amount: f64) -> String {
    let digits = match amount.abs() {
        100.0.. => 0,
        1.0.. => 2,
        0.01.. => 3,
        _ => 5,
    };
    let scale = 10f64.powi(digits);
    ((amount * scale).round() / scale).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_types::Game;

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
}
