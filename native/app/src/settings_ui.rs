//! The settings window. Laid out like the one of the Electron version: a menu, a page, save and cancel.

use egui::{Align, Button, Color32, Event, Frame, Id, Key, Layout, Margin, Rect, RichText, Stroke, Ui, UiBuilder, pos2, vec2};

use core_types::Game;

use crate::login;
use crate::platform;
use crate::settings::{
    self, COMMANDS, Command, Hotkey, LONGEST_SEARCH, Mark, RANGES, SEARCHES, Search, SearchList, Settings, TOOLS, Tool, ZOOMS, t,
};
use crate::ui::{BAR, BUTTON, ERROR, GOLD, MUTED, PANEL, TEXT, close_button, mark_button, muted};
use crate::update::{self, LEAGUES, REPOSITORY, State, VERSION};

/// Logical pixels before the window size setting.
pub const SIZE: [f32; 2] = [760.0, 560.0];
const MENU: f32 = 150.0;
const BUTTONS: f32 = 50.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Page {
    Hotkeys,
    Chat,
    Searches,
    General,
    Prices,
    Maps,
    About,
}

/// Groups are separated by a line.
const MENU_GROUPS: [&[Page]; 4] = [&[Page::Hotkeys, Page::Chat, Page::Searches], &[Page::General], &[Page::Prices, Page::Maps], &[Page::About]];

impl Page {
    fn name(self) -> &'static str {
        match self {
            Self::Hotkeys => t("단축키", "Hotkeys"),
            Self::Chat => t("채팅", "Chat"),
            Self::Searches => t("보관함 검색", "Stash searches"),
            Self::General => t("일반", "General"),
            Self::Prices => t("가격 확인", "Price check"),
            Self::Maps => t("지도", "Maps"),
            Self::About => t("정보", "About"),
        }
    }
}

/// Where the commands start in `Settings::hotkeys`.
const FIRST_COMMAND: usize = 3 + TOOLS.len();

#[derive(Clone, Copy, PartialEq)]
enum Slot {
    Price,
    Toggle,
    /// By position in `TOOLS`.
    Tool(usize),
    /// The price in a window that does not close by itself.
    Pinned,
    /// By position in the settings.
    Command(usize),
    /// By list and position in it.
    Search(usize, usize),
}

impl Slot {
    /// Where `Settings::hotkeys` has it.
    fn position(self, settings: &Settings) -> usize {
        match self {
            Self::Price => 0,
            Self::Toggle => 1,
            Self::Tool(index) => index + 2,
            Self::Pinned => FIRST_COMMAND - 1,
            Self::Command(index) => index + FIRST_COMMAND,
            Self::Search(list, index) => {
                let before: usize = settings.searches[..list].iter().map(|list| list.entries.len()).sum();
                FIRST_COMMAND + settings.commands.len() + before + index
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    Save,
    Cancel,
    /// By a key, which goes back to the game.
    Leave,
}

/// Tells a new press of the key that opened a window from the one that is still held.
#[derive(Default)]
pub struct ToggleKey {
    released: bool,
}

impl ToggleKey {
    pub fn pressed(&mut self, ui: &Ui, key: Hotkey) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
        let now = ui.input(|input| pressed(&input.events)) == Some(Some(key));
        if now && self.released {
            // The next window may open with the same press.
            self.released = false;
            return true;
        }
        self.released |= !now && unsafe { GetAsyncKeyState(key.key.into()) } >= 0;
        false
    }
}

pub struct Screen {
    toggle: ToggleKey,
    page: Page,
    /// The settings when the window opened.
    before: Settings,
    /// Nothing applies until it is saved.
    draft: Settings,
    /// The hotkey that waits for a new combination.
    capturing: Option<Slot>,
    /// Why the last combination was refused.
    refused: Option<&'static str>,
    maps: MapList,
}

/// Every modifier a map can have, to mark them before they drop.
#[derive(Default)]
struct MapList {
    poe2: bool,
    /// Which game `entries` belongs to.
    loaded: Option<bool>,
    entries: Vec<String>,
    search: String,
    only_marked: bool,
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

/// The login on the trade site. It works at once, it is not one of the settings to save.
fn account(ui: &mut Ui, host: &'static str) {
    let login = login::get(host);
    ui.label(t("거래소 로그인", "Trade site login"));
    ui.horizontal(|ui| match &login {
        Some(login) => {
            ui.label(if login.account.is_empty() { t("로그인됨", "Logged in") } else { &login.account });
            if ui.button(t("로그아웃", "Log out")).clicked() {
                login::forget(host);
            }
        }
        None => {
            let open = login::window() == login::Window::Open;
            let text = if open { t("로그인 창이 열려 있습니다", "The login window is open") } else { t("로그인", "Log in") };
            if ui.add_enabled(!open, Button::new(text).min_size(vec2(96.0, 28.0))).clicked() {
                login::open(host);
            }
        }
    });
    if login::window() == login::Window::Failed {
        ui.colored_label(ERROR, login::failed());
    }
    hint(ui, t(
        "재화 교환 시세를 볼 때 필요합니다. 인증은 거래소와 카카오 화면에서 직접 하고, 앱은 로그인 상태만 이 컴퓨터에 암호화해 저장합니다. 로그인하면 검색 가능 횟수가 조금 줄어들 수 있습니다.",
        "Needed for the prices of the currency exchange. You log in on the pages of the trade site; the app only keeps the session, encrypted on this computer. Fewer searches per minute may be allowed.",
    ));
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
    /// `searches`: starts with the saved searches.
    pub fn new(searches: bool) -> Self {
        let now = settings::current();
        let page = if searches { Page::Searches } else { Page::Hotkeys };
        Self { toggle: ToggleKey::default(), page, before: now.clone(), draft: now, capturing: None, refused: None, maps: MapList::default() }
    }

    /// Returns what to do when the window should close.
    pub fn ui(&mut self, ui: &mut Ui) -> Option<Outcome> {
        let mut outcome = None;
        // Escape belongs to a text field or a waiting hotkey first.
        if ui.input(|input| input.key_pressed(Key::Escape)) {
            if self.capturing.take().is_none() && ui.memory(|memory| memory.focused()).is_none() {
                outcome = Some(Outcome::Leave);
            }
        }
        // The key that opened the window closes it, unless that would lose changes.
        let toggled = self.toggle.pressed(ui, self.before.toggle_key);
        let busy = self.capturing.is_some() || ui.memory(|memory| memory.focused()).is_some();
        if toggled && !busy && self.draft == self.before {
            outcome = Some(Outcome::Leave);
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
                // Has a long list that scrolls by itself.
                if self.page == Page::Maps {
                    Frame::new().inner_margin(Margin::same(18)).show(ui, |ui| self.maps(ui));
                    return;
                }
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

    /// The league of one game, like in the settings of the Electron version.
    fn league(&mut self, ui: &mut Ui, game: Game, known: Option<Option<Vec<String>>>) {
        let key = self.draft.league_key(game);
        field(ui, &format!("{} {}", game.label(), t("리그", "league")), |ui| {
            let mut leagues = match known {
                Some(Some(leagues)) => leagues,
                Some(None) => return hint(ui, t("리그 목록을 받지 못했습니다. 설정을 다시 열면 다시 시도합니다.", "Cannot get the leagues. Open the settings again to retry.")),
                None if key != self.before.league_key(game) => return hint(ui, t("저장한 뒤 설정을 다시 열면 고를 수 있습니다.", "Save and open the settings again to choose.")),
                None => return hint(ui, t("리그 목록을 받는 중…", "Getting the leagues…")),
            };
            let private = self.draft.private_league.trim();
            if !private.is_empty() && !leagues.iter().any(|id| id == private) {
                leagues.push(private.into());
            }
            let now = self.draft.leagues.get(&key).filter(|id| leagues.contains(id)).cloned();
            let now = now.or_else(|| crate::worker::default_league(&leagues)).unwrap_or_default();
            egui::ComboBox::from_id_salt(("league", game)).width(300.0).selected_text(now.as_str()).show_ui(ui, |ui| {
                for id in leagues {
                    if ui.selectable_label(id == now, id.as_str()).clicked() && id != now {
                        self.draft.leagues.insert(key.clone(), id);
                    }
                }
            });
        });
    }

    /// The price window can change the league and the marks while this window is open, so those stay.
    fn apply(mut self, settings: &mut Settings) {
        let mut leagues = std::mem::take(&mut settings.leagues);
        self.draft.leagues.retain(|key, league| self.before.leagues.get(key) != Some(league));
        leagues.append(&mut self.draft.leagues);
        self.draft.leagues = leagues;
        self.draft.currencies = std::mem::take(&mut settings.currencies);
        let mut marks = std::mem::take(&mut settings.map_marks);
        // Only what was changed here; the price window may have added others meanwhile.
        for key in self.before.map_marks.keys().chain(self.draft.map_marks.keys()) {
            let new = self.draft.map_marks.get(key);
            if new != self.before.map_marks.get(key) {
                match new {
                    Some(mark) => _ = marks.insert(key.clone(), *mark),
                    None => _ = marks.remove(key),
                }
            }
        }
        self.draft.map_marks = marks;
        self.draft.commands.retain(|command| !command.text.trim().is_empty());
        for list in &mut self.draft.searches {
            list.entries.retain(|search| !search.text.trim().is_empty());
        }
        self.draft.searches.retain(|list| !list.entries.is_empty());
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
                if self.draft.auto_close || self.draft.pinned_key.is_some() {
                    row(ui, t("가격 확인 (자동 숨김 없이 열기)", "Price check (stays open)"), |ui| self.hotkey(ui, Slot::Pinned, 190.0));
                }
                row(ui, t("오버레이 열기/닫기", "Open or close the overlay"), |ui| self.hotkey(ui, Slot::Toggle, 190.0));
                ui.add_space(8.0);
                ui.label(muted(t("커서 아래 아이템으로", "With the item under the cursor")));
                for (index, tool) in TOOLS.into_iter().enumerate() {
                    let name = match tool {
                        Tool::Wiki => t("위키 열기", "Open the wiki"),
                        Tool::Database => t("PoEDB 열기", "Open PoEDB"),
                        Tool::Craft => t("Craft of Exile 열기", "Open Craft of Exile"),
                        Tool::Similar => t("보관함에서 같은 아이템 찾기", "Find it in the stash"),
                    };
                    row(ui, name, |ui| self.hotkey(ui, Slot::Tool(index), 190.0));
                }
                ui.add_space(8.0);
                let text = t("Ctrl + 마우스 휠로 보관함 탭 넘기기", "Change the stash tab with Ctrl and the mouse wheel");
                ui.checkbox(&mut self.draft.stash_scroll, text);
                ui.add_space(8.0);
                self.problems(ui);
                hint(
                    ui,
                    t(
                        "버튼을 누른 뒤 원하는 키를 누르세요. 아이템 단축키는 Backspace로 지웁니다.",
                        "Click a button, then press the keys you want. Backspace removes the key of a lookup.",
                    ),
                );
            }
            Page::Chat => self.commands(ui),
            Page::Searches => self.searches(ui),
            Page::General => self.general(ui),
            Page::Prices => {
                for game in [Game::Poe1, Game::Poe2] {
                    let known = crate::worker::known_leagues(&self.draft.league_key(game));
                    self.league(ui, game, known);
                }
                ui.add_space(14.0);
                field(ui, t("검색 범위", "Search range"), |ui| {
                    stepper(ui, &mut self.draft.range, 5, RANGES);
                    if choice(ui, self.draft.range == 0, t("정확한 수치", "Exact")) {
                        self.draft.range = 0;
                    }
                });
                hint(ui, t("아이템보다 이만큼 낮은 매물까지 찾습니다.", "Also finds listings this much worse than the item."));
                ui.add_space(14.0);
                field(ui, t("비공개 리그", "Private league"), |ui| {
                    let name = egui::TextEdit::singleline(&mut self.draft.private_league)
                        .hint_text("My League (PL12345)")
                        .char_limit(100)
                        .align(egui::Align2::LEFT_CENTER);
                    ui.add_sized([300.0, 28.0], name);
                });
                hint(
                    ui,
                    t(
                        "적으면 위의 리그 목록에 나옵니다. 괄호 안의 번호까지 똑같이 적어야 합니다.",
                        "It is then in the league lists above. Include the number in brackets.",
                    ),
                );
                ui.add_space(14.0);
                let text = t("마우스를 멀리 옮기면 가격 창 닫기", "Close the price window when the mouse moves away");
                ui.checkbox(&mut self.draft.auto_close, text);
                let text = t(
                    "가격 확인 키의 Ctrl을 누르고 있으면 닫히지 않고, 창 안을 클릭하면 Esc를 누를 때까지 남습니다. 끄면 항상 Esc로 닫습니다.",
                    "It stays while Ctrl of the price key is held, and after a click in it until Escape. When off, only Escape closes it.",
                );
                hint(ui, text);
                ui.checkbox(&mut self.draft.show_seller, t("판매자 표시", "Show the seller"));
                // The site reads English items only.
                if self.draft.english {
                    ui.checkbox(&mut self.draft.prediction, "Estimate rare PoE1 items with poeprices.info");
                    hint(ui, "Sends the text of the item to that site.");
                }
            }
            Page::Maps => {}
            Page::About => self.about(ui),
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
        account(ui, draft.host());
        field(ui, t("화면 크기", "Window size"), |ui| stepper(ui, &mut draft.zoom, 10, ZOOMS));
        ui.checkbox(&mut draft.restore_clipboard, t("클립보드 복원", "Restore the clipboard"));
        hint(ui, t("가격 확인이나 채팅 명령을 쓴 뒤 원래 복사해 둔 글을 되돌립니다.", "Puts back the text you had copied before a price check or a chat command."));
        ui.checkbox(&mut draft.ready_notice, t("게임 창을 찾으면 화면에 잠깐 알림 표시", "Show a short notice when the game window is found"));
    }

    fn maps(&mut self, ui: &mut Ui) {
        let list = &mut self.maps;
        ui.horizontal(|ui| {
            for (poe2, name) in [(false, "PoE1"), (true, "PoE2")] {
                if choice(ui, list.poe2 == poe2, name) {
                    list.poe2 = poe2;
                }
            }
            let field = egui::TextEdit::singleline(&mut list.search).hint_text(t("검색…", "Search…")).align(egui::Align2::LEFT_CENTER);
            ui.add_sized([210.0, 28.0], field);
            if choice(ui, list.only_marked, t("표시한 것만", "Only marked")) {
                list.only_marked = true;
            } else if list.only_marked && choice(ui, false, t("전체 보기", "Show all")) {
                list.only_marked = false;
            }
        });
        if list.loaded != Some(list.poe2) {
            list.loaded = Some(list.poe2);
            let game = if list.poe2 { Game::Poe2 } else { Game::Poe1 };
            list.entries = crate::data::set(game, self.before.english).map_modifiers().unwrap_or_else(|error| {
                eprintln!("no map modifiers: {error}");
                Vec::new()
            });
        }
        let query = list.search.to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        let marks = &self.draft.map_marks;
        // Marks from older data or the other game would be impossible to remove otherwise.
        let mut shown: Vec<(&str, String)> = if list.only_marked {
            marks.keys().map(|key| (key.as_str(), key.clone())).collect()
        } else {
            list.entries.iter().map(|text| (text.as_str(), settings::mark_key(text))).collect()
        };
        shown.retain(|(text, _)| {
            let text = text.to_lowercase();
            words.iter().all(|word| text.contains(word))
        });
        ui.add_space(4.0);
        hint(ui, &format!("{}: {}", t("검색된 옵션", "Modifiers found"), shown.len()));
        let mut changed = None;
        egui::ScrollArea::vertical().id_salt("modifiers").auto_shrink([false, false]).show_rows(ui, 24.0, shown.len(), |ui, rows| {
            for (text, key) in &shown[rows] {
                ui.horizontal(|ui| {
                    ui.set_min_height(24.0);
                    let mark = marks.get(key).copied();
                    if mark_button(ui, mark) {
                        changed = Some((key.clone(), Mark::next(mark)));
                    }
                    // One line each, so that long lists stay fast; the rest is shown on hover.
                    ui.add(egui::Label::new(text.replace('\n', " ")).truncate());
                });
            }
        });
        match changed {
            Some((key, Some(mark))) => _ = self.draft.map_marks.insert(key, mark),
            Some((key, None)) => _ = self.draft.map_marks.remove(&key),
            None => {}
        }
    }

    fn about(&mut self, ui: &mut Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(10.0);
            ui.label(RichText::new("Unawakened PoE Trade").font(crate::font::bold(18.0)));
            ui.label(muted(t("아직 덜 깼습니다. 그래도 시세는 봅니다.", "Not quite awake. Still checks prices.")).italics());
            ui.label(format!("{} {VERSION}", t("버전", "Version")));
            hint(ui, &format!("{} {LEAGUES}", t("지원 리그:", "Made for")));
            let link = |ui: &mut Ui, text: &str, page: &str| {
                if ui.add(Button::new(RichText::new(text).underline()).fill(PANEL).stroke(Stroke::NONE)).clicked() {
                    platform::open_page(&format!("{REPOSITORY}/{page}"));
                }
            };
            link(ui, t("릴리즈 노트", "Release notes"), "releases");
            link(ui, t("버그 신고", "Report a bug"), "issues");
            ui.add_space(8.0);
            Frame::new().stroke(Stroke::new(1.0, BUTTON)).corner_radius(4).inner_margin(12).show(ui, |ui| {
                ui.set_width(300.0);
                self.updates(ui);
            });
            ui.add_space(16.0);
            hint(ui, t("신성한 오브 시세: poe.ninja", "Divine orb rates: poe.ninja"));
            hint(ui, t("Awakened PoE Trade를 바탕으로 만든 독립 프로젝트입니다. MIT 라이선스.", "An independent project based on Awakened PoE Trade. MIT license."));
            hint(ui, t("비공식 도구입니다. Grinding Gear Games, 카카오게임즈와 관련이 없습니다.", "Unofficial. Not affiliated with Grinding Gear Games or Kakao Games."));
        });
    }

    fn updates(&mut self, ui: &mut Ui) {
        let check = |ui: &mut Ui| {
            if ui.button(t("지금 확인", "Check now")).clicked() {
                update::check();
            }
        };
        match update::state() {
            State::Unknown => {
                ui.label(t("아직 업데이트를 확인하지 않았습니다.", "Updates have not been checked yet."));
                check(ui);
            }
            State::Checking => _ = ui.label(t("업데이트 확인 중…", "Checking for updates…")),
            State::Latest(at) => {
                ui.label(t("최신 버전을 사용 중입니다.", "This is the latest version."));
                let minutes = at.elapsed().map_or(0, |time| time.as_secs() / 60);
                hint(ui, &match (minutes, t("ko", "en")) {
                    (0, _) => t("방금 확인함", "Checked just now").to_owned(),
                    (_, "en") => format!("Checked {minutes} min ago"),
                    _ => format!("{minutes}분 전에 확인함"),
                });
                check(ui);
            }
            State::Downloading(version) => _ = ui.label(format!("{version} {}", t("내려받는 중…", "is downloading…"))),
            State::Ready(version) => {
                ui.label(format!("{version} {}", t("설치 완료", "is installed")));
                hint(ui, t("다음에 켤 때 적용됩니다.", "It is used from the next start."));
                if ui.add(gold(t("지금 다시 시작", "Restart now"))).clicked() {
                    update::restart();
                }
            }
            State::Failed(error) => {
                ui.colored_label(ERROR, t("업데이트하지 못했습니다.", "The update failed."));
                hint(ui, &error);
                check(ui);
            }
        }
        ui.checkbox(&mut self.draft.auto_update, t("자동으로 업데이트", "Update automatically"));
        hint(ui, t("10분마다 확인하고, 새 버전이 준비되면 알려 줍니다.", "Looks every 10 minutes and tells you when a new version is ready."));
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

    fn searches(&mut self, ui: &mut Ui) {
        let key = self.draft.toggle_key;
        hint(
            ui,
            &match t("ko", "en") {
                "en" => format!("With the stash open, press {key} and click a search in the list. A key uses it without the list."),
                _ => format!("보관함을 열고 {key}를 누른 뒤 목록에서 고르세요. 단축키를 정하면 목록 없이 바로 찾습니다."),
            },
        );
        self.problems(ui);
        let (mut remove, mut raise) = (None, None);
        for list in 0..self.draft.searches.len() {
            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                let title = egui::TextEdit::singleline(&mut self.draft.searches[list].title)
                    .id(Id::unique(("list", list)))
                    .hint_text(t("목록 이름", "Name of the list"))
                    .char_limit(60)
                    .align(egui::Align2::LEFT_CENTER);
                ui.add_sized([250.0, 28.0], title);
                if ui.button(muted(t("목록 삭제", "Remove the list"))).clicked() {
                    remove = Some((list, None));
                }
            });
            for index in 0..self.draft.searches[list].entries.len() {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(index > 0, Button::new(muted("▲")).min_size(vec2(28.0, 28.0))).clicked() {
                        raise = Some((list, index));
                    }
                    let text = &mut self.draft.searches[list].entries[index].text;
                    let long = text.chars().count() > LONGEST_SEARCH;
                    let mut field = egui::TextEdit::singleline(text)
                        .id(Id::unique(("search", list, index)))
                        .hint_text(t("단어 또는 정규식", "Words or a regular expression"))
                        .align(egui::Align2::LEFT_CENTER);
                    if long {
                        field = field.text_color(ERROR);
                    }
                    ui.add_sized([410.0, 28.0], field);
                    if close_button(ui) {
                        remove = Some((list, Some(index)));
                    }
                });
                ui.horizontal(|ui| {
                    ui.add_space(34.0);
                    let search = &mut self.draft.searches[list].entries[index];
                    let name = egui::TextEdit::singleline(&mut search.name)
                        .id(Id::unique(("name", list, index)))
                        .hint_text(t("약칭 (목록에 보일 이름)", "Short name for the list"))
                        .char_limit(60)
                        .align(egui::Align2::LEFT_CENTER);
                    ui.add_sized([234.0, 28.0], name);
                    self.hotkey(ui, Slot::Search(list, index), 170.0);
                });
                let length = self.draft.searches[list].entries[index].text.chars().count();
                if length > LONGEST_SEARCH {
                    let text = t("게임 검색창에는 이 글자 수까지만 들어갑니다", "The search field of the game takes no more than this");
                    ui.colored_label(ERROR, format!("{length} / {LONGEST_SEARCH} · {text}"));
                }
            }
            ui.add_space(4.0);
            if self.saved() < SEARCHES && ui.button(t("검색어 추가", "Add a search")).clicked() {
                self.draft.searches[list].entries.push(Search::default());
                (self.capturing, self.refused) = (None, None);
            }
        }
        ui.add_space(8.0);
        if self.saved() < SEARCHES && ui.button(t("목록 추가", "Add a list")).clicked() {
            let new = SearchList { entries: vec![Search::default()], ..SearchList::example(self.draft.searches.len()) };
            self.draft.searches.push(new);
        }
        if let Some((list, index)) = raise {
            self.draft.searches[list].entries.swap(index - 1, index);
        }
        match remove {
            Some((list, Some(index))) => _ = self.draft.searches[list].entries.remove(index),
            Some((list, None)) => _ = self.draft.searches.remove(list),
            None => {}
        }
        if remove.is_some() || raise.is_some() {
            (self.capturing, self.refused) = (None, None);
        }
    }

    fn saved(&self) -> usize {
        self.draft.searches.iter().map(|list| list.entries.len()).sum()
    }

    /// Why a hotkey was refused or does not work.
    fn problems(&self, ui: &mut Ui) {
        if let Some(reason) = self.refused {
            ui.colored_label(ERROR, reason);
        }
        let first_search = FIRST_COMMAND + self.draft.commands.len();
        for (position, key) in self.draft.hotkeys().into_iter().enumerate() {
            let page = match position {
                _ if position >= first_search => Page::Searches,
                _ if position >= FIRST_COMMAND => Page::Chat,
                _ => Page::Hotkeys,
            };
            if let Some(key) = key
                && page == self.page
                && platform::hotkey_taken(key)
            {
                let text = t("다른 프로그램이 쓰고 있어 작동하지 않습니다", "Used by another program, so it does not work");
                ui.colored_label(ERROR, format!("{key}: {text}"));
            }
        }
    }

    fn hotkey(&mut self, ui: &mut Ui, slot: Slot, width: f32) {
        let waiting = self.capturing == Some(slot);
        let text = match self.draft.hotkeys()[slot.position(&self.draft)] {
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
        let clear = !matches!(slot, Slot::Price | Slot::Toggle) && ui.input(|input| input.key_pressed(Key::Backspace));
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
        others.remove(slot.position(&self.draft));
        if key.is_some() && others.contains(&key) {
            self.refused = Some(t("다른 기능에서 이미 쓰는 키입니다.", "Another function already uses this."));
            return;
        }
        match (slot, key) {
            (Slot::Price, Some(key)) => self.draft.price_key = key,
            (Slot::Toggle, Some(key)) => self.draft.toggle_key = key,
            (Slot::Tool(index), key) => self.draft.tool_keys[index] = key,
            (Slot::Pinned, key) => self.draft.pinned_key = key,
            (Slot::Command(index), key) => self.draft.commands[index].key = key,
            (Slot::Search(list, index), key) => self.draft.searches[list].entries[index].key = key,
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
        let mut screen = Screen::new(false);
        let (price, toggle) = (screen.draft.price_key, screen.draft.toggle_key);
        screen.assign(Slot::Price, Some(toggle), false);
        assert!(screen.refused.take().is_some() && screen.draft.price_key == price);
        screen.assign(Slot::Command(0), Some(price), false);
        assert!(screen.refused.take().is_some());
        screen.assign(Slot::Command(0), None, true);
        assert_eq!((screen.refused, screen.draft.commands[0].key), (None, None));
        screen.assign(Slot::Price, "F7".parse().ok(), false);
        assert_eq!(screen.draft.price_key.to_string(), "F7");

        let list = |count| SearchList { entries: vec![Search { text: "a".into(), ..Default::default() }; count], ..Default::default() };
        screen.draft.searches = vec![list(2), list(0), list(2)];
        screen.assign(Slot::Search(2, 1), "F3".parse().ok(), false);
        assert!(screen.refused.is_none());
        assert_eq!(screen.draft.hotkeys()[Slot::Search(2, 1).position(&screen.draft)], "F3".parse().ok());
        screen.assign(Slot::Search(0, 0), "F3".parse().ok(), false);
        assert!(screen.refused.take().is_some());
        screen.draft.searches[0].entries[0].text = " ".into();
        let mut settings = Settings::default();
        screen.apply(&mut settings);
        assert_eq!(settings.searches.iter().map(|list| list.entries.len()).collect::<Vec<_>>(), [1, 2]);
    }

    #[test]
    fn the_key_that_opened_it_closes_it() {
        let run = |screen: &mut Screen| {
            let ctx = egui::Context::default();
            let key = Event::Key { key: Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::SHIFT };
            let input = egui::RawInput { events: vec![key], ..Default::default() };
            let mut outcome = None;
            ctx.run_ui(Default::default(), |ui| _ = screen.ui(ui)).textures_delta.clear();
            ctx.run_ui(input, |ui| outcome = screen.ui(ui).or(outcome)).textures_delta.clear();
            outcome
        };
        assert_eq!(run(&mut Screen::new(false)), Some(Outcome::Leave));
        let mut changed = Screen::new(false);
        changed.draft.range += 5;
        assert_eq!(run(&mut changed), None);
        let mut waiting = Screen { capturing: Some(Slot::Price), ..Screen::new(false) };
        assert_eq!(run(&mut waiting), None);
    }

    #[test]
    fn saving_keeps_what_the_price_window_changed() {
        let mut screen = Screen::new(false);
        let marks = [("a", Mark::Danger), ("b", Mark::Danger), ("c", Mark::Good)];
        screen.before.map_marks = marks.map(|(key, mark)| (key.to_string(), mark)).into();
        screen.draft.map_marks = screen.before.map_marks.clone();
        screen.draft.map_marks.remove("a");
        screen.draft.map_marks.insert("b".into(), Mark::Warning);
        screen.draft.map_marks.insert("listed".into(), Mark::Danger);
        screen.draft.range = 25;
        screen.draft.commands.push(Command::default());

        let mut settings = screen.before.clone();
        settings.map_marks.insert("new".into(), Mark::Good);
        settings.leagues.insert("kakao PoE1".into(), "Covens".into());
        screen.draft.leagues.insert("kakao PoE2".into(), "Standard".into());
        screen.apply(&mut settings);
        let kept: Vec<_> = settings.map_marks.iter().map(|(key, mark)| (key.as_str(), *mark)).collect();
        assert_eq!(kept, [("b", Mark::Warning), ("c", Mark::Good), ("listed", Mark::Danger), ("new", Mark::Good)]);
        assert_eq!((settings.range, settings.commands.len(), settings.leagues.len()), (25, 2, 2));
    }

    #[test]
    fn a_league_is_picked() {
        let ctx = egui::Context::default();
        let mut screen = Screen::new(false);
        screen.draft.private_league = "Mine (PL1)".into();
        let known = || Some(Some(vec!["Standard".to_string(), "Covens".into()]));
        let click = |screen: &mut Screen, y: f32| {
            let pos = pos2(60.0, y);
            let button = |pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            for events in [vec![Event::PointerMoved(pos)], vec![], vec![button(true)], vec![button(false)], vec![], vec![]] {
                let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), SIZE.into())), events, ..Default::default() };
                ctx.run_ui(input, |ui| screen.league(ui, Game::Poe2, known())).textures_delta.clear();
            }
            screen.draft.leagues.values().next().cloned()
        };
        let list = 40.0;
        let mut found = std::collections::BTreeSet::new();
        for y in (50..140).step_by(6) {
            screen.draft.leagues.clear();
            click(&mut screen, list);
            found.extend(click(&mut screen, y as f32));
            // Closes what may still be open.
            click(&mut screen, 500.0);
        }
        // The current league is chosen without asking, and picking it again changes nothing.
        assert_eq!(found.into_iter().collect::<Vec<_>>(), ["Mine (PL1)", "Standard"]);
    }

    #[test]
    fn every_page_draws_and_settles() {
        for page in MENU_GROUPS.concat() {
            let ctx = egui::Context::default();
            crate::ui::install_style(&ctx);
            let mut screen = Screen { page, ..Screen::new(false) };
            for _ in 0..3 {
                let screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), SIZE.into()));
                let input = egui::RawInput { screen_rect, ..Default::default() };
                let mut output = ctx.run_ui(input, |ui| assert_eq!(screen.ui(ui), None));
                output.textures_delta.clear();
            }
            assert!(!ctx.has_requested_repaint(), "{page:?}");
            assert!(page != Page::Maps || screen.maps.entries.len() > 50);
        }
    }

    /// See snapshot.rs for how to run it; it does nothing otherwise.
    #[test]
    fn snapshot() {
        for page in MENU_GROUPS.concat() {
            let mut screen = Screen { page, ..Screen::new(false) };
            screen.maps.poe2 = true;
            let marks = [("몬스터의 원소 저항 #%", Mark::Danger), ("고유 보스가 주는 피해 #% 증가", Mark::Warning)];
            screen.draft.map_marks = marks.map(|(key, mark)| (key.to_string(), mark)).into();
            let search = |name: &str, text: &str, key: &str| Search { name: name.into(), text: text.into(), key: key.parse().ok() };
            let entries = vec![search("RF는 못 도는 옵션", "\"!및.*감|재생|급회\"", "F3"), search("", &"가나다라|".repeat(60), "")];
            screen.draft.searches = vec![SearchList { title: "지도 굴리기".into(), entries, ..Default::default() }];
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
