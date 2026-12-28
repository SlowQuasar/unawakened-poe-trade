//! The settings window. Laid out like the one of the Electron version: a menu, a page, save and cancel.

use egui::{Align, Button, Color32, Event, Frame, Id, Key, Layout, Margin, Rect, RichText, Stroke, Ui, UiBuilder, pos2, vec2};

use crate::platform;
use crate::settings::{self, COMMANDS, Command, Hotkey, Mark, RANGES, Settings, ZOOMS, t};
use crate::ui::{BAR, ERROR, GOLD, MUTED, PANEL, TEXT, close_button, mark_button, muted};

/// Logical pixels before the window size setting.
pub const SIZE: [f32; 2] = [760.0, 560.0];
const MENU: f32 = 150.0;
const BUTTONS: f32 = 50.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Page {
    Hotkeys,
    Chat,
    General,
    Prices,
    Maps,
    About,
}

/// Groups are separated by a line.
const MENU_GROUPS: [&[Page]; 4] = [&[Page::Hotkeys, Page::Chat], &[Page::General], &[Page::Prices, Page::Maps], &[Page::About]];

impl Page {
    fn name(self) -> &'static str {
        match self {
            Self::Hotkeys => t("단축키", "Hotkeys"),
            Self::Chat => t("채팅", "Chat"),
            Self::General => t("일반", "General"),
            Self::Prices => t("가격 확인", "Price check"),
            Self::Maps => t("지도", "Maps"),
            Self::About => t("정보", "About"),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Slot {
    Price,
    Toggle,
    /// By position in the settings.
    Command(usize),
}

impl Slot {
    /// Where `Settings::hotkeys` has it.
    fn position(self) -> usize {
        match self {
            Self::Price => 0,
            Self::Toggle => 1,
            Self::Command(index) => index + 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    Save,
    Cancel,
}

pub struct Screen {
    page: Page,
    /// The settings when the window opened.
    before: Settings,
    /// Nothing applies until it is saved.
    draft: Settings,
    /// The hotkey that waits for a new combination.
    capturing: Option<Slot>,
    /// Why the last combination was refused.
    refused: Option<&'static str>,
}

/// egui reports these like any other key, before the key they belong to.
fn is_modifier(key: Key) -> bool {
    ["Control", "Shift", "Alt", "Super"].iter().any(|name| key.name().starts_with(name))
}

/// The combination pressed in this frame. Modifiers alone do not count.
fn pressed(events: &[Event]) -> Option<Option<Hotkey>> {
    events.iter().find_map(|event| match event {
        Event::Key { key, pressed: true, repeat: false, modifiers, .. } if *key != Key::Escape && !is_modifier(*key) => {
            Some(Hotkey::new(modifiers.ctrl, modifiers.shift, modifiers.alt, key.name()))
        }
        // These arrive as commands instead of keys.
        Event::Copy | Event::Cut | Event::Paste(_) => Some(None),
        _ => None,
    })
}

/// A label on its own line, with the controls below it.
fn field(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.label(label);
    ui.horizontal(add);
    ui.add_space(12.0);
}

/// Like `field`, with the controls at the right.
fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(32.0);
        ui.label(label);
        ui.with_layout(Layout::right_to_left(Align::Center), add);
    });
}

fn gold(text: &str) -> Button<'static> {
    Button::new(RichText::new(text).color(PANEL)).fill(GOLD).stroke(Stroke::NONE)
}

fn choice(ui: &mut Ui, selected: bool, text: &str) -> bool {
    let button = if selected { gold(text) } else { Button::new(muted(text)) };
    ui.add_sized([96.0, 28.0], button).clicked() && !selected
}

fn stepper(ui: &mut Ui, value: &mut u32, step: u32, range: std::ops::RangeInclusive<u32>) {
    let button = |ui: &mut Ui, text, on| ui.add_enabled(on, Button::new(text).min_size(vec2(30.0, 28.0))).clicked();
    let less = button(ui, "-", *value > *range.start());
    ui.add_sized([60.0, 28.0], egui::Label::new(format!("{value}%")));
    let more = button(ui, "+", *value < *range.end());
    if less || more {
        let new = if more { *value + step } else { value.saturating_sub(step) };
        *value = new.clamp(*range.start(), *range.end());
    }
}

fn hint(ui: &mut Ui, text: &str) {
    ui.label(muted(text).small());
}

impl Screen {
    pub fn new() -> Self {
        let now = settings::current();
        Self { page: Page::Hotkeys, before: now.clone(), draft: now, capturing: None, refused: None }
    }

    /// Returns what to do when the window should close.
    pub fn ui(&mut self, ui: &mut Ui) -> Option<Outcome> {
        let mut outcome = None;
        // Escape belongs to a text field or a waiting hotkey first.
        if ui.input(|input| input.key_pressed(Key::Escape)) {
            if self.capturing.take().is_none() && ui.memory(|memory| memory.focused()).is_none() {
                outcome = Some(Outcome::Cancel);
            }
        }
        // The key that opened the window closes it, unless that would lose changes.
        let toggled = ui.input(|input| pressed(&input.events)) == Some(Some(self.before.toggle_key));
        let busy = self.capturing.is_some() || ui.memory(|memory| memory.focused()).is_some();
        if toggled && !busy && self.draft == self.before {
            outcome = Some(Outcome::Cancel);
        }
        self.capture(ui);
        egui::CentralPanel::default().frame(Frame::new().fill(BAR)).show(ui, |ui| {
            let all = ui.max_rect();
            let menu = Rect::from_min_max(all.min, pos2(all.left() + MENU, all.bottom()));
            let page = Rect::from_min_max(pos2(menu.right(), all.top()), pos2(all.right(), all.bottom() - BUTTONS));
            let buttons = Rect::from_min_max(page.left_bottom(), all.max);
            ui.painter().rect_filled(page, 0.0, PANEL);
            ui.scope_builder(UiBuilder::new().max_rect(menu.shrink(10.0)), |ui| self.menu(ui));
            ui.scope_builder(UiBuilder::new().max_rect(page), |ui| {
                egui::ScrollArea::vertical().id_salt(self.page.name()).auto_shrink([false, false]).show(ui, |ui| {
                    Frame::new().inner_margin(Margin::same(18)).show(ui, |ui| {
                        ui.set_max_width(500.0);
                        ui.spacing_mut().item_spacing.y = 6.0;
                        self.content(ui);
                    });
                });
            });
            let layout = Layout::right_to_left(Align::Center);
            ui.scope_builder(UiBuilder::new().max_rect(buttons.shrink2(vec2(14.0, 8.0))).layout(layout), |ui| {
                if ui.add_sized([90.0, 30.0], Button::new(t("취소", "Cancel"))).clicked() {
                    outcome = Some(Outcome::Cancel);
                }
                if ui.add_sized([90.0, 30.0], gold(t("저장", "Save"))).clicked() {
                    outcome = Some(Outcome::Save);
                }
            });
        });
        outcome
    }

    /// Makes the draft the settings.
    pub fn save(self) {
        settings::change(|settings| self.apply(settings));
        platform::reload_hotkeys();
    }

    /// The price window can change the league and the marks while this window is open, so those stay.
    fn apply(mut self, settings: &mut Settings) {
        self.draft.leagues = std::mem::take(&mut settings.leagues);
        let mut marks = std::mem::take(&mut settings.map_marks);
        for (key, old) in &self.before.map_marks {
            match self.draft.map_marks.get(key) {
                None => _ = marks.remove(key),
                Some(new) if new != old => _ = marks.insert(key.clone(), *new),
                Some(_) => {}
            }
        }
        self.draft.map_marks = marks;
        self.draft.commands.retain(|command| !command.text.trim().is_empty());
        *settings = self.draft;
    }

    fn menu(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 4.0;
        for (index, group) in MENU_GROUPS.iter().enumerate() {
            if index > 0 {
                ui.separator();
            }
            for page in *group {
                let selected = self.page == *page;
                let text = RichText::new(page.name()).color(if selected { TEXT } else { MUTED });
                let button = Button::new(text).fill(if selected { PANEL } else { Color32::TRANSPARENT }).stroke(Stroke::NONE);
                let area = vec2(ui.available_width(), 30.0);
                let clicked = ui.allocate_ui_with_layout(area, Layout::top_down_justified(Align::Min), |ui| {
                    ui.add(button.min_size(area)).clicked()
                });
                if clicked.inner {
                    (self.page, self.capturing, self.refused) = (*page, None, None);
                }
            }
        }
        ui.add_space(10.0);
        if ui.add_sized([ui.available_width(), 28.0], Button::new(muted(t("앱 종료", "Quit")))).clicked() {
            platform::quit();
        }
    }

    fn content(&mut self, ui: &mut Ui) {
        match self.page {
            Page::Hotkeys => {
                row(ui, t("가격 확인", "Price check"), |ui| self.hotkey(ui, Slot::Price, 190.0));
                row(ui, t("설정 열기/닫기", "Open or close the settings"), |ui| self.hotkey(ui, Slot::Toggle, 190.0));
                self.problems(ui);
                hint(ui, t("버튼을 누른 뒤 원하는 키를 누르세요.", "Click a button, then press the keys you want."));
            }
            Page::Chat => self.commands(ui),
            Page::General => self.general(ui),
            Page::Prices => {
                field(ui, t("검색 범위", "Search range"), |ui| {
                    stepper(ui, &mut self.draft.range, 5, RANGES);
                    if choice(ui, self.draft.range == 0, t("정확한 수치", "Exact")) {
                        self.draft.range = 0;
                    }
                });
                hint(
                    ui,
                    t(
                        "아이템보다 이만큼 낮은 매물까지 찾습니다. 리그는 가격 창 위쪽에서 고릅니다.",
                        "Also finds listings this much worse than the item. The league is chosen at the top of the price window.",
                    ),
                );
            }
            Page::Maps => self.maps(ui),
            Page::About => {
                ui.label(RichText::new("Unawakened PoE Trade").font(crate::font::bold(18.0)));
                ui.label(muted(format!("{} {}", t("버전", "Version"), env!("CARGO_PKG_VERSION"))));
                ui.add_space(8.0);
                ui.label(muted(t(
                    "Awakened PoE Trade를 바탕으로 만든 독립 프로젝트입니다. (MIT 라이선스)",
                    "An independent project based on Awakened PoE Trade. (MIT license)",
                )));
                ui.label(muted(t("신성한 오브 시세: poe.ninja", "Divine orb rates: poe.ninja")));
            }
        }
    }

    fn general(&mut self, ui: &mut Ui) {
        let draft = &mut self.draft;
        field(ui, t("게임 언어", "Game language"), |ui| {
            for (english, name) in [(false, "한국어"), (true, "English")] {
                if choice(ui, draft.english == english, name) {
                    draft.english = english;
                }
            }
        });
        field(ui, t("거래소", "Trade site"), |ui| {
            // The Kakao site only knows Korean names.
            if !draft.english && choice(ui, !draft.global(), t("카카오", "Kakao")) {
                draft.global_site = false;
            }
            if choice(ui, draft.global(), t("글로벌", "Global")) {
                draft.global_site = true;
            }
        });
        field(ui, t("화면 크기", "Window size"), |ui| stepper(ui, &mut draft.zoom, 10, ZOOMS));
    }

    fn maps(&mut self, ui: &mut Ui) {
        if self.draft.map_marks.is_empty() {
            ui.label(muted(t("아직 표시한 지도 옵션이 없습니다.", "No map modifiers are marked yet.")));
        }
        let mut changed: Option<(String, Option<Mark>)> = None;
        for (key, mark) in &self.draft.map_marks {
            ui.horizontal(|ui| {
                if mark_button(ui, Some(*mark)) {
                    // Going past the last mark starts again; only the cross removes the line.
                    changed = Some((key.clone(), Mark::next(Some(*mark)).or(Some(Mark::Danger))));
                }
                let width = ui.available_width() - 34.0;
                ui.allocate_ui(vec2(width, 26.0), |ui| {
                    ui.set_min_width(width);
                    ui.add(egui::Label::new(key).wrap());
                });
                if close_button(ui) {
                    changed = Some((key.clone(), None));
                }
            });
        }
        match changed {
            Some((key, Some(mark))) => _ = self.draft.map_marks.insert(key, mark),
            Some((key, None)) => _ = self.draft.map_marks.remove(&key),
            None => {}
        }
        ui.add_space(8.0);
        hint(
            ui,
            t(
                "지도에서 가격 확인을 하면 옵션마다 표시 버튼이 나옵니다. 거기서 고른 옵션이 여기에 모입니다.",
                "Check the price of a map to mark its modifiers. They are collected here.",
            ),
        );
    }

    fn commands(&mut self, ui: &mut Ui) {
        let mut removed = None;
        for index in 0..self.draft.commands.len() {
            ui.horizontal(|ui| {
                let command = &mut self.draft.commands[index];
                let field = egui::TextEdit::singleline(&mut command.text)
                    .id(Id::unique(("command", index)))
                    .hint_text("/hideout")
                    .char_limit(200)
                    .align(egui::Align2::LEFT_CENTER);
                ui.add_sized([200.0, 28.0], field);
                let text = t("전송", "send");
                let button = if command.send { gold(text) } else { Button::new(muted(text)) };
                if ui.add_sized([56.0, 28.0], button).clicked() {
                    command.send = !command.send;
                }
                self.hotkey(ui, Slot::Command(index), 170.0);
                if close_button(ui) {
                    removed = Some(index);
                }
            });
        }
        if let Some(index) = removed {
            self.draft.commands.remove(index);
            (self.capturing, self.refused) = (None, None);
        }
        self.problems(ui);
        if self.draft.commands.len() < COMMANDS && ui.button(t("명령 추가", "Add a command")).clicked() {
            self.draft.commands.push(Command { send: true, ..Default::default() });
        }
        ui.add_space(8.0);
        hint(ui, t("@last는 마지막으로 귓속말한 사람입니다.", "@last is the player who whispered last."));
        hint(ui, t("전송을 끄면 채팅창에 쓰기만 합니다.", "With send off, the text only waits in the chat."));
        hint(
            ui,
            t("키를 지우려면 키 버튼을 누르고 Backspace를 누르세요.", "To remove a key, click it and press Backspace."),
        );
    }

    /// Why a hotkey was refused or does not work.
    fn problems(&self, ui: &mut Ui) {
        if let Some(reason) = self.refused {
            ui.colored_label(ERROR, reason);
        }
        let commands = self.page == Page::Chat;
        for (position, (now, new)) in self.before.hotkeys().into_iter().zip(self.draft.hotkeys()).enumerate() {
            // A key that was changed here has not been tried yet.
            if let Some(key) = now
                && now == new
                && (position >= 2) == commands
                && platform::hotkey_taken(position)
            {
                let text = t("다른 프로그램이 쓰고 있어 작동하지 않습니다", "Used by another program, so it does not work");
                ui.colored_label(ERROR, format!("{key}: {text}"));
            }
        }
    }

    fn hotkey(&mut self, ui: &mut Ui, slot: Slot, width: f32) {
        let waiting = self.capturing == Some(slot);
        let text = match self.draft.hotkeys()[slot.position()] {
            _ if waiting => RichText::new(t("키를 누르세요…", "Press the keys…")).color(GOLD),
            Some(key) => RichText::new(key.to_string()),
            None => muted(t("키 없음", "no key")),
        };
        if ui.add_sized([width, 28.0], Button::new(text)).clicked() {
            self.capturing = (!waiting).then_some(slot);
            self.refused = None;
        }
    }

    fn capture(&mut self, ui: &mut Ui) {
        let Some(slot) = self.capturing else { return };
        let clear = matches!(slot, Slot::Command(_)) && ui.input(|input| input.key_pressed(Key::Backspace));
        let key = match ui.input(|input| pressed(&input.events)) {
            _ if clear => None,
            None => return,
            Some(key) => key,
        };
        // Space or Enter must not press the button as well.
        ui.input_mut(|input| input.events.retain(|event| !matches!(event, Event::Key { .. })));
        ui.memory_mut(|memory| memory.stop_text_input());
        self.assign(slot, key, clear);
    }

    fn assign(&mut self, slot: Slot, key: Option<Hotkey>, clear: bool) {
        self.capturing = None;
        if key.is_none() && !clear {
            self.refused = Some(t(
                "쓸 수 없는 키입니다. F키나 Ctrl·Alt 조합을 쓰세요.",
                "This cannot be used. Use an F key, or a combination with Ctrl or Alt.",
            ));
            return;
        }
        let mut others = self.draft.hotkeys();
        others.remove(slot.position());
        if key.is_some() && others.contains(&key) {
            self.refused = Some(t("다른 기능에서 이미 쓰는 키입니다.", "Another function already uses this."));
            return;
        }
        match (slot, key) {
            (Slot::Price, Some(key)) => self.draft.price_key = key,
            (Slot::Toggle, Some(key)) => self.draft.toggle_key = key,
            (Slot::Command(index), key) => self.draft.commands[index].key = key,
            (_, None) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Modifiers;

    #[test]
    fn reads_the_pressed_combination() {
        let press = |key, modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let read = |event| pressed(&[Event::PointerGone, event]).map(|key| key.map(|key| key.to_string()));
        assert_eq!(read(press(Key::D, Modifiers::CTRL)), Some(Some("Ctrl + D".into())));
        assert_eq!(read(press(Key::Space, Modifiers::SHIFT)), Some(Some("Shift + Space".into())));
        for (key, name) in [(Key::F5, "F5"), (Key::PageUp, "Alt + PageUp"), (Key::Num3, "Alt + 3"), (Key::Backtick, "Alt + Backtick")] {
            let modifiers = if key == Key::F5 { Modifiers::NONE } else { Modifiers::ALT };
            assert_eq!(read(press(key, modifiers)), Some(Some(name.into())));
        }
        assert_eq!(read(press(Key::D, Modifiers::NONE)), Some(None));
        // A person holds the modifier first.
        for key in [Key::ControlLeft, Key::ControlRight, Key::ShiftLeft, Key::ShiftRight, Key::AltLeft, Key::AltRight] {
            assert_eq!(read(press(key, Modifiers::CTRL)), None, "{key:?}");
        }
        let both = [press(Key::ControlLeft, Modifiers::CTRL), press(Key::E, Modifiers::CTRL)];
        assert_eq!(pressed(&both).flatten().map(|key| key.to_string()), Some("Ctrl + E".into()));
        assert_eq!(read(Event::Copy), Some(None));
        assert_eq!(read(press(Key::Escape, Modifiers::NONE)), None);
        assert_eq!(pressed(&[]), None);
    }

    #[test]
    fn a_key_does_only_one_thing() {
        let mut screen = Screen::new();
        let (price, toggle) = (screen.draft.price_key, screen.draft.toggle_key);
        screen.assign(Slot::Price, Some(toggle), false);
        assert!(screen.refused.take().is_some() && screen.draft.price_key == price);
        screen.assign(Slot::Command(0), Some(price), false);
        assert!(screen.refused.take().is_some());
        screen.assign(Slot::Command(0), None, true);
        assert_eq!((screen.refused, screen.draft.commands[0].key), (None, None));
        screen.assign(Slot::Price, "F7".parse().ok(), false);
        assert_eq!(screen.draft.price_key.to_string(), "F7");
    }

    #[test]
    fn the_key_that_opened_it_closes_it() {
        let run = |screen: &mut Screen| {
            let ctx = egui::Context::default();
            let key = Event::Key { key: Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::SHIFT };
            let input = egui::RawInput { events: vec![key], ..Default::default() };
            let mut outcome = None;
            ctx.run_ui(input, |ui| outcome = screen.ui(ui).or(outcome)).textures_delta.clear();
            outcome
        };
        assert_eq!(run(&mut Screen::new()), Some(Outcome::Cancel));
        let mut changed = Screen::new();
        changed.draft.range += 5;
        assert_eq!(run(&mut changed), None);
        let mut waiting = Screen { capturing: Some(Slot::Price), ..Screen::new() };
        assert_eq!(run(&mut waiting), None);
    }

    #[test]
    fn saving_keeps_what_the_price_window_changed() {
        let mut screen = Screen::new();
        let marks = [("a", Mark::Danger), ("b", Mark::Danger), ("c", Mark::Good)];
        screen.before.map_marks = marks.map(|(key, mark)| (key.to_string(), mark)).into();
        screen.draft.map_marks = screen.before.map_marks.clone();
        screen.draft.map_marks.remove("a");
        screen.draft.map_marks.insert("b".into(), Mark::Warning);
        screen.draft.range = 25;
        screen.draft.commands.push(Command::default());

        let mut settings = screen.before.clone();
        settings.map_marks.insert("new".into(), Mark::Good);
        settings.leagues.insert("kakao PoE1".into(), "Covens".into());
        screen.apply(&mut settings);
        let kept: Vec<_> = settings.map_marks.iter().map(|(key, mark)| (key.as_str(), *mark)).collect();
        assert_eq!(kept, [("b", Mark::Warning), ("c", Mark::Good), ("new", Mark::Good)]);
        assert_eq!((settings.range, settings.commands.len(), settings.leagues.len()), (25, 2, 1));
    }

    #[test]
    fn every_page_draws_and_settles() {
        for page in MENU_GROUPS.concat() {
            let ctx = egui::Context::default();
            let mut screen = Screen { page, ..Screen::new() };
            for _ in 0..3 {
                let screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), SIZE.into()));
                let input = egui::RawInput { screen_rect, ..Default::default() };
                let mut output = ctx.run_ui(input, |ui| assert_eq!(screen.ui(ui), None));
                output.textures_delta.clear();
            }
            assert!(!ctx.has_requested_repaint(), "{page:?}");
        }
    }

    /// See snapshot.rs for how to run it; it does nothing otherwise.
    #[test]
    fn snapshot() {
        for page in MENU_GROUPS.concat() {
            let mut screen = Screen { page, ..Screen::new() };
            let marks = [("지역에 고유 보스 #마리 등장", Mark::Danger), ("고유 보스가 주는 피해 #% 증가", Mark::Warning)];
            screen.draft.map_marks = marks.map(|(key, mark)| (key.to_string(), mark)).into();
            let mut styled = false;
            let mut draw = |ui: &mut Ui| {
                if !std::mem::replace(&mut styled, true) {
                    crate::ui::install_style(ui.ctx());
                }
                screen.ui(ui);
            };
            crate::snapshot::save(&format!("settings-{page:?}"), &mut draw, SIZE.map(|side| side as usize), 1.0);
        }
    }
}
