//! The settings screen, shown in place of the item.

use egui::{Align, Button, Event, Key, Layout, RichText, Stroke, Ui, vec2};

use crate::platform;
use crate::settings::{self, COMMANDS, Command, Hotkey, RANGES, Settings, ZOOMS, t};
use crate::ui::{ERROR, GOLD, PANEL, close_button, muted, section, title};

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

#[derive(Default)]
pub struct Screen {
    /// The hotkey that waits for a new combination.
    capturing: Option<Slot>,
    /// Why the last combination was refused.
    refused: Option<(Slot, &'static str)>,
}

/// The combination pressed in this frame. Modifiers alone do not count.
fn pressed(events: &[Event]) -> Option<Option<Hotkey>> {
    events.iter().find_map(|event| match event {
        Event::Key { key, pressed: true, repeat: false, modifiers, .. } if *key != Key::Escape => {
            Some(Hotkey::new(modifiers.ctrl, modifiers.shift, modifiers.alt, key.name()))
        }
        // These arrive as commands instead of keys.
        Event::Copy | Event::Cut | Event::Paste(_) => Some(None),
        _ => None,
    })
}

fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        ui.label(label);
        // Right to left, so the last control is added first.
        ui.with_layout(Layout::right_to_left(Align::Center), add);
    });
}

fn choice(ui: &mut Ui, selected: bool, text: &str) -> bool {
    let button = if selected {
        Button::new(RichText::new(text).color(PANEL)).fill(GOLD).stroke(Stroke::NONE)
    } else {
        Button::new(muted(text))
    };
    ui.add_sized([84.0, 26.0], button).clicked() && !selected
}

/// Returns the new value when a button was pressed.
fn stepper(ui: &mut Ui, value: u32, step: u32, range: std::ops::RangeInclusive<u32>) -> Option<u32> {
    let more = ui.add_enabled(value < *range.end(), Button::new("+").min_size(vec2(28.0, 26.0))).clicked();
    ui.allocate_ui_with_layout(vec2(56.0, 26.0), Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| {
        ui.label(format!("{value}%"));
    });
    let less = ui.add_enabled(value > *range.start(), Button::new("-").min_size(vec2(28.0, 26.0))).clicked();
    let new = if more { value + step } else { value.saturating_sub(step) };
    (more || less).then(|| new.clamp(*range.start(), *range.end()))
}

impl Screen {
    pub fn ui(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical().id_salt("settings").auto_shrink([false, false]).show(ui, |ui| self.sections(ui));
    }

    fn sections(&mut self, ui: &mut Ui) {
        let now = settings::current();
        self.capture(ui, &now);
        section(ui, PANEL, |ui| {
            title(ui, t("게임과 거래소", "Game and trade site"));
            row(ui, t("게임 언어", "Game language"), |ui| {
                let english = choice(ui, now.english, "English");
                if choice(ui, !now.english, "한국어") || english {
                    settings::change(|settings| settings.english = english);
                }
            });
            row(ui, t("거래소", "Trade site"), |ui| {
                let global = choice(ui, now.global(), t("글로벌", "Global"));
                if !now.english && (choice(ui, !now.global(), t("카카오", "Kakao")) || global) {
                    settings::change(|settings| settings.global_site = global);
                }
            });
        });
        section(ui, PANEL, |ui| {
            title(ui, t("단축키", "Hotkeys"));
            row(ui, t("가격 확인", "Price check"), |ui| self.hotkey(ui, Slot::Price, Some(now.price_key), 174.0));
            row(ui, t("창 열기/닫기", "Open or close the window"), |ui| self.hotkey(ui, Slot::Toggle, Some(now.toggle_key), 174.0));
            self.problems(ui, &now, false);
        });
        section(ui, PANEL, |ui| self.commands(ui, &now));
        section(ui, PANEL, |ui| {
            title(ui, t("검색과 화면", "Search and display"));
            row(ui, t("검색 범위", "Search range"), |ui| {
                if let Some(range) = stepper(ui, now.range, 5, RANGES) {
                    settings::change(|settings| settings.range = range);
                }
            });
            let hint = t(
                "아이템보다 이만큼 낮은 매물까지 찾습니다. 다음 아이템부터 적용됩니다.",
                "Also finds listings this much worse than the item. Applies from the next item.",
            );
            ui.label(muted(hint).small());
            row(ui, t("화면 크기", "Window size"), |ui| {
                if let Some(zoom) = stepper(ui, now.zoom, 10, ZOOMS) {
                    settings::change(|settings| settings.zoom = zoom);
                    platform::resize_overlay();
                }
            });
        });
    }

    /// Why a hotkey was refused or does not work, below the group it belongs to.
    fn problems(&self, ui: &mut Ui, now: &Settings, commands: bool) {
        if let Some((slot, reason)) = self.refused
            && matches!(slot, Slot::Command(_)) == commands
        {
            ui.colored_label(ERROR, reason);
        }
        for (position, key) in now.hotkeys().into_iter().enumerate() {
            if let Some(key) = key
                && (position >= 2) == commands
                && platform::hotkey_taken(position)
            {
                let text = t("다른 프로그램이 쓰고 있어 작동하지 않습니다", "Used by another program, so it does not work");
                ui.colored_label(ERROR, format!("{key}: {text}"));
            }
        }
    }

    fn commands(&mut self, ui: &mut Ui, now: &Settings) {
        title(ui, t("채팅 명령", "Chat commands"));
        for (index, command) in now.commands.iter().enumerate() {
            ui.horizontal(|ui| {
                let mut text = command.text.clone();
                let field = egui::TextEdit::singleline(&mut text)
                    .id(egui::Id::unique(("command", index)))
                    .hint_text("/hideout")
                    .char_limit(200)
                    .align(egui::Align2::LEFT_CENTER);
                let response = ui.add_sized([168.0, 26.0], field);
                if response.clicked() || response.gained_focus() {
                    platform::focus_overlay();
                }
                if response.changed() {
                    settings::change(|settings| settings.commands[index].text = text);
                }
                self.hotkey(ui, Slot::Command(index), command.key, 128.0);
                let send = Button::new(RichText::new(t("전송", "send")).color(if command.send { PANEL } else { crate::ui::MUTED }));
                let send = if command.send { send.fill(GOLD).stroke(Stroke::NONE) } else { send };
                if ui.add_sized([46.0, 26.0], send).clicked() {
                    settings::change(|settings| settings.commands[index].send = !command.send);
                }
                if close_button(ui) {
                    settings::change(|settings| _ = settings.commands.remove(index));
                    platform::reload_hotkeys();
                    *self = Self::default();
                }
            });
        }
        self.problems(ui, now, true);
        if now.commands.len() < COMMANDS && ui.button(t("명령 추가", "Add a command")).clicked() {
            settings::change(|settings| settings.commands.push(Command { send: true, ..Default::default() }));
        }
        let hint = t(
            "@last는 마지막으로 귓속말한 사람입니다. 전송을 끄면 채팅창에 쓰기만 합니다. 키를 지우려면 키 버튼을 누르고 Backspace를 누르세요.",
            "@last is the player who whispered last. With send off, the text only waits in the chat. To remove a key, click it and press Backspace.",
        );
        ui.label(muted(hint).small());
    }

    fn hotkey(&mut self, ui: &mut Ui, slot: Slot, key: Option<Hotkey>, width: f32) {
        let waiting = self.capturing == Some(slot);
        let text = match key {
            _ if waiting => RichText::new(t("키를 누르세요…", "Press the keys…")).color(GOLD),
            Some(key) => RichText::new(key.to_string()),
            None => muted(t("키 없음", "no key")),
        };
        if ui.add_sized([width, 26.0], Button::new(text)).clicked() {
            self.capturing = (!waiting).then_some(slot);
            self.refused = None;
            // Also frees the current hotkeys, so they can be pressed here.
            platform::focus_overlay();
        }
    }

    fn capture(&mut self, ui: &mut Ui, now: &Settings) {
        let Some(slot) = self.capturing else { return };
        let clear = matches!(slot, Slot::Command(_)) && ui.input(|input| input.key_pressed(Key::Backspace));
        let key = if clear {
            None
        } else {
            match ui.input(|input| pressed(&input.events)) {
                None => return,
                Some(key) => key,
            }
        };
        self.capturing = None;
        // Space or Enter must not press the button as well.
        ui.input_mut(|input| input.events.retain(|event| !matches!(event, Event::Key { .. })));
        ui.memory_mut(|memory| memory.stop_text_input());
        if key.is_none() && !clear {
            let reason = t(
                "쓸 수 없는 키입니다. F키나 Ctrl·Alt 조합을 쓰세요.",
                "This cannot be used. Use an F key, or a combination with Ctrl or Alt.",
            );
            self.refuse(slot, reason);
            return;
        }
        let used = now.hotkeys().iter().enumerate().any(|(position, other)| position != slot.position() && *other == key);
        if key.is_some() && used {
            self.refuse(slot, t("다른 기능에서 이미 쓰는 키입니다.", "Another function already uses this."));
            return;
        }
        settings::change(|settings| match (slot, key) {
            (Slot::Price, Some(key)) => settings.price_key = key,
            (Slot::Toggle, Some(key)) => settings.toggle_key = key,
            (Slot::Command(index), key) => settings.commands[index].key = key,
            (_, None) => {}
        });
        platform::reload_hotkeys();
    }

    fn refuse(&mut self, slot: Slot, reason: &'static str) {
        self.capturing = None;
        self.refused = Some((slot, reason));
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
        assert_eq!(read(Event::Copy), Some(None));
        assert_eq!(read(press(Key::Escape, Modifiers::NONE)), None);
        assert_eq!(pressed(&[]), None);
    }
}
