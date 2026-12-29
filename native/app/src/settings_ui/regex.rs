//! The page that puts a stash search together from modifiers.

use std::sync::Mutex;

use egui::{Align, Button, Color32, CornerRadius, FontId, Frame, Label, Margin, RichText, Sense, Stroke, Ui, vec2};

use super::{Screen, Slot, choice, gold, hint};
use crate::settings::{Hotkey, LONGEST_SEARCH, SEARCHES, Search, SearchList, t};
use crate::stash_regex::{Affix, KINDS, Kind, Modifier, Recipe, groups};
use crate::ui::style::{BAR, BUTTON, CHOSEN, ERROR, FAINT, INSTANT, MUTED, PREFIX, SUFFIX, TEXT, heading, muted};

const ROW: f32 = 26.0;

/// One search that is being made.
#[derive(Clone, Default)]
struct Work {
    recipe: Recipe,
    name: String,
    key: Option<Hotkey>,
    /// Which of the saved searches it is.
    saved: Option<(usize, usize)>,
    /// Not in the draft of the settings yet.
    changed: bool,
}

#[derive(Clone)]
pub(super) struct Maker {
    kind: usize,
    works: [Work; KINDS.len()],
    query: String,
    only_chosen: bool,
    group: Option<&'static str>,
}

impl Default for Maker {
    fn default() -> Self {
        let works = KINDS.map(|kind| Work { recipe: Recipe { kind, ..Default::default() }, ..Default::default() });
        Self { kind: 0, works, query: String::new(), only_chosen: false, group: None }
    }
}

/// What was not saved when the window closed, for the next time it opens.
static KEPT: Mutex<Option<Maker>> = Mutex::new(None);

impl Maker {
    pub fn kept() -> Self {
        KEPT.lock().unwrap().clone().unwrap_or_default()
    }

    pub fn keep(&self) {
        let mut kept = Self { kind: self.kind, ..Self::default() };
        for (new, old) in kept.works.iter_mut().zip(&self.works) {
            if old.changed && !old.recipe.is_empty() {
                *new = Work { saved: None, ..old.clone() };
            }
        }
        *KEPT.lock().unwrap() = Some(kept);
    }

    /// The saved searches have other places now.
    pub fn moved(&mut self) {
        for work in &mut self.works {
            work.saved = None;
        }
    }

    fn work(&mut self) -> &mut Work {
        &mut self.works[self.kind]
    }

    pub fn key(&self) -> Option<Hotkey> {
        self.works[self.kind].key
    }

    pub fn set_key(&mut self, key: Option<Hotkey>) {
        let work = self.work();
        (work.key, work.changed) = (key, true);
    }

    pub fn saved_as(&self) -> Option<Slot> {
        self.works[self.kind].saved.map(|(list, index)| Slot::Search(list, index))
    }
}

enum Line {
    Heading(Affix, usize),
    Modifier(&'static Modifier),
}

fn toggle(ui: &mut Ui, on: bool, text: &str, color: Color32) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(44.0, 20.0), Sense::click());
    let edge = if on || response.hovered() { color } else { FAINT };
    let radius = CornerRadius::same(2);
    if on {
        ui.painter().rect_filled(rect, radius, color);
    }
    ui.painter().rect_stroke(rect, radius, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, FontId::proportional(12.0), if on { BAR } else { MUTED });
    response.clicked()
}

fn chip(ui: &mut Ui, on: bool, text: &str) -> bool {
    let text = RichText::new(text).size(13.0);
    let button = if on { Button::new(text.color(BAR)).fill(CHOSEN).stroke(Stroke::NONE) } else { Button::new(text.color(MUTED)) };
    ui.add(button.min_size(vec2(0.0, 26.0))).clicked()
}

impl Screen {
    pub(super) fn regex(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 6.0;
        self.follow();
        self.kinds(ui);
        let text = self.maker.work().recipe.text(self.draft.english);
        let length = text.chars().count();
        self.result(ui, &text, length);
        ui.separator();
        self.totals(ui);
        self.modifiers(ui);
    }

    /// The name and key may have been changed on the page of the searches.
    fn follow(&mut self) {
        let searches = &self.draft.searches;
        for work in self.maker.works.iter_mut().filter(|work| !work.changed) {
            if let Some(search) = work.saved.and_then(|(list, index)| searches.get(list)?.entries.get(index)) {
                (work.name, work.key) = (search.name.clone(), search.key);
            }
        }
    }

    fn kinds(&mut self, ui: &mut Ui) {
        let mut open = None;
        ui.horizontal(|ui| {
            for (index, kind) in KINDS.into_iter().enumerate() {
                if choice(ui, self.maker.kind == index, kind.name()) {
                    (self.maker.kind, self.maker.group, self.capturing, self.refused) = (index, None, None, None);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if ui.button(t("모두 지우기", "Clear")).clicked() {
                    let kind = KINDS[self.maker.kind];
                    *self.maker.work() = Work { recipe: Recipe { kind, ..Default::default() }, ..Default::default() };
                    (self.capturing, self.refused) = (None, None);
                }
                let lists = self.draft.searches.iter().enumerate();
                let made: Vec<_> = lists
                    .flat_map(|(list, all)| all.entries.iter().enumerate().map(move |(index, search)| ((list, index), search)))
                    .filter(|(_, search)| search.made.is_some())
                    .collect();
                ui.add_enabled_ui(!made.is_empty(), |ui| {
                    egui::ComboBox::from_id_salt("made").width(130.0).selected_text(t("저장한 것 열기", "Open a saved one")).show_ui(ui, |ui| {
                        for (at, search) in made {
                            // A search without a name is as long as its text.
                            let label: String = search.label().chars().take(30).collect();
                            if ui.selectable_label(false, label).clicked() {
                                open = Some((at, search.clone()));
                            }
                        }
                    });
                });
            });
        });
        if let Some((at, search)) = open {
            self.open(at, search);
        }
    }

    fn open(&mut self, at: (usize, usize), search: Search) {
        let Some(recipe) = search.made else { return };
        self.maker.kind = KINDS.iter().position(|kind| *kind == recipe.kind).unwrap_or(0);
        self.maker.group = None;
        *self.maker.work() = Work { recipe, name: search.name, key: search.key, saved: Some(at), changed: false };
        (self.capturing, self.refused) = (None, None);
    }

    fn result(&mut self, ui: &mut Ui, text: &str, length: usize) {
        let long = length > LONGEST_SEARCH;
        let edge = if long { ERROR } else { BUTTON };
        Frame::new().fill(BAR).stroke(Stroke::new(1.0, edge)).corner_radius(4).inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                let width = ui.available_width() - 80.0;
                ui.allocate_ui_with_layout(vec2(width, 20.0), egui::Layout::top_down(Align::Min), |ui| {
                    ui.set_width(width);
                    let shown = match text {
                        "" => muted(t("아래에서 옵션을 고르면 여기에 정규식이 만들어집니다.", "Choose modifiers below to make the text for the stash search.")),
                        // Much too long: the list below must stay on the screen.
                        _ if length > 330 => RichText::new(text.chars().take(330).chain(['…']).collect::<String>()).color(TEXT),
                        _ => RichText::new(text).color(TEXT),
                    };
                    ui.add(Label::new(shown).wrap());
                });
                ui.with_layout(egui::Layout::right_to_left(Align::Min), |ui| {
                    ui.label(RichText::new(format!("{length} / {LONGEST_SEARCH}")).small().color(if long { ERROR } else { MUTED }));
                });
            });
        });
        if long {
            let over = length - LONGEST_SEARCH;
            ui.colored_label(ERROR, match t("ko", "en") {
                "en" => format!("{over} characters too many. The search field of the game does not take all of it: choose fewer."),
                _ => format!("{over}자 넘었습니다. 게임 검색창에 다 들어가지 않으니 옵션을 줄여 주세요."),
            });
        }
        let ready = !text.is_empty() && !long;
        ui.horizontal(|ui| {
            let work = self.maker.work();
            let name = egui::TextEdit::singleline(&mut work.name)
                .hint_text(t("이름 (목록에 보일 이름)", "Name for the list"))
                .char_limit(60)
                .align(egui::Align2::LEFT_CENTER);
            if ui.add_sized([190.0, 28.0], name).changed() {
                work.changed = true;
            }
            let (saved, changed) = (work.saved.is_some(), work.changed);
            self.hotkey(ui, Slot::Made, 130.0);
            let label = if saved { t("바꾼 내용 반영", "Update the search") } else { t("보관함 검색에 추가", "Add to the searches") };
            let room = saved || self.saved() < SEARCHES;
            if ui.add_enabled(ready && room && (changed || !saved), gold(label).min_size(vec2(140.0, 28.0))).clicked() {
                self.add();
            }
            if ui.add_enabled(ready, Button::new(t("복사", "Copy")).min_size(vec2(56.0, 28.0))).clicked() {
                ui.copy_text(text.to_owned());
            }
        });
        if let Some(reason) = self.refused {
            ui.colored_label(ERROR, reason);
        } else if self.maker.work().saved.is_some() && !self.maker.work().changed && self.draft != self.before {
            hint(ui, t("보관함 검색에 넣었습니다. 아래 저장을 누르면 게임에서 쓸 수 있습니다.", "It is in the stash searches. Press Save below to use it in the game."));
        }
    }

    /// Puts the search into the draft of the settings. Returns whether that was possible.
    fn add(&mut self) -> bool {
        let work = self.maker.work().clone();
        if work.key.is_some() && self.used(work.key, Slot::Made) {
            self.refused = Some(t("다른 기능에서 이미 쓰는 키입니다.", "Another function already uses this."));
            return false;
        }
        let kind = work.recipe.kind;
        let search = Search { name: work.name.trim().into(), text: work.recipe.text(self.draft.english), key: work.key, made: Some(work.recipe) };
        let lists = &mut self.draft.searches;
        let at = match work.saved {
            Some((list, index)) => {
                lists[list].entries[index] = search;
                (list, index)
            }
            None => {
                let list = lists.iter().position(|list| list.title == kind.name()).unwrap_or_else(|| {
                    lists.push(SearchList { title: kind.name().into(), entries: Vec::new(), ..SearchList::example(lists.len()) });
                    lists.len() - 1
                });
                lists[list].entries.push(search);
                (list, lists[list].entries.len() - 1)
            }
        };
        let work = self.maker.work();
        (work.saved, work.changed) = (Some(at), false);
        (self.capturing, self.refused) = (None, None);
        true
    }

    /// Who saves on this page means the search that is shown. Returns whether the window may close.
    pub(super) fn finish_regex(&mut self) -> bool {
        let work = self.maker.work();
        let length = work.recipe.text(self.draft.english).chars().count();
        let ready = work.changed && length > 0 && length <= LONGEST_SEARCH && (work.saved.is_some() || self.saved() < SEARCHES);
        self.page != super::Page::Regex || !ready || self.add()
    }

    fn totals(&mut self, ui: &mut Ui) {
        let kind = KINDS[self.maker.kind];
        let totals = kind.totals();
        if totals.is_empty() {
            return;
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            let work = self.maker.work();
            for total in totals {
                ui.label(muted(total.name()).size(13.0));
                let mut text = work.recipe.least.get(total.id).map(u32::to_string).unwrap_or_default();
                let field = egui::TextEdit::singleline(&mut text).char_limit(3).align(egui::Align2::CENTER_CENTER);
                if ui.add_sized([36.0, 24.0], field).changed() {
                    match text.parse() {
                        Ok(least) if least > 0 => _ = work.recipe.least.insert(total.id.into(), least),
                        // A letter leaves the number as it was.
                        _ if text.is_empty() || text == "0" => _ = work.recipe.least.remove(total.id),
                        _ => {}
                    }
                    work.changed = true;
                }
                ui.add_space(3.0);
            }
            ui.label(muted(t("% 이상", "% +")).size(13.0));
        });
    }

    fn modifiers(&mut self, ui: &mut Ui) {
        let english = self.draft.english;
        let kind = KINDS[self.maker.kind];
        if kind == Kind::Tablet {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let own = groups().into_iter().filter(|(id, _)| kind.modifiers().any(|modifier| modifier.group.as_deref() == Some(id)));
                for (id, name) in [(None, t("전체", "All")), (Some(""), t("공통", "Common"))].into_iter().chain(own.map(|(id, name)| (Some(id), name))) {
                    if chip(ui, self.maker.group == id, name) {
                        self.maker.group = id;
                    }
                }
            });
        }
        let Maker { kind: tab, works, query, only_chosen, group } = &mut self.maker;
        let work = &mut works[*tab];
        let recipe = &mut work.recipe;
        ui.horizontal(|ui| {
            let field = egui::TextEdit::singleline(query).hint_text(t("옵션 검색…", "Search…")).align(egui::Align2::LEFT_CENTER);
            ui.add_sized([210.0, 28.0], field);
            let count = recipe.exclude.len() + recipe.want.len();
            if chip(ui, *only_chosen, &format!("{} {count}", t("고른 것만", "Chosen"))) {
                *only_chosen = !*only_chosen;
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                for (all, text) in [(true, t("모두", "all")), (false, t("하나라도", "any"))] {
                    if chip(ui, recipe.all == all, text) && recipe.all != all {
                        (recipe.all, work.changed) = (all, true);
                    }
                }
                ui.label(muted(t("원하는 옵션", "Wanted")).size(13.0));
            });
        });

        let query = query.to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        let chosen = |modifier: &Modifier| recipe.exclude.contains(&modifier.id) || recipe.want.contains(&modifier.id);
        let shown: Vec<_> = kind
            .modifiers()
            .filter(|modifier| group.is_none_or(|group| modifier.group.as_deref().unwrap_or_default() == group))
            .filter(|modifier| !*only_chosen || chosen(modifier))
            .filter(|modifier| {
                let text = modifier.text.get(english).join(" ").to_lowercase();
                words.iter().all(|word| text.contains(word))
            })
            .collect();
        let mut lines = Vec::new();
        for affix in [Affix::Prefix, Affix::Suffix] {
            let own: Vec<_> = shown.iter().filter(|modifier| modifier.affix == affix).map(|modifier| Line::Modifier(modifier)).collect();
            if !own.is_empty() {
                lines.push(Line::Heading(affix, own.len()));
                lines.extend(own);
            }
        }
        if lines.is_empty() {
            return hint(ui, t("맞는 옵션이 없습니다.", "No such modifiers."));
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical().id_salt(("options", *tab)).auto_shrink([false, false]).show_rows(ui, ROW, lines.len(), |ui, rows| {
            // Keeps the text clear of the scroll bar.
            ui.set_max_width(ui.available_width() - 8.0);
            for line in &lines[rows] {
                ui.allocate_ui_with_layout(vec2(ui.available_width(), ROW), egui::Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_height(ROW);
                    match line {
                        Line::Heading(Affix::Prefix, count) => heading(ui, (t("접두어", "Prefix"), PREFIX), Some(*count)),
                        Line::Heading(Affix::Suffix, count) => heading(ui, (t("접미어", "Suffix"), SUFFIX), Some(*count)),
                        Line::Modifier(modifier) => work.changed |= modifier_row(ui, recipe, modifier, english, group.is_none()),
                    }
                });
            }
        });
    }
}

/// Returns whether the choice changed.
fn modifier_row(ui: &mut Ui, recipe: &mut Recipe, modifier: &Modifier, english: bool, name_group: bool) -> bool {
    let (exclude, want) = (recipe.exclude.contains(&modifier.id), recipe.want.contains(&modifier.id));
    let off = toggle(ui, exclude, t("제외", "avoid"), ERROR);
    let on = toggle(ui, want, t("원함", "want"), INSTANT);
    if off || on {
        recipe.exclude.remove(&modifier.id);
        recipe.want.remove(&modifier.id);
        if off && !exclude {
            recipe.exclude.insert(modifier.id.clone());
        } else if on && !want {
            recipe.want.insert(modifier.id.clone());
        }
    }
    let group = groups().into_iter().find(|(id, _)| name_group && modifier.group.as_deref() == Some(id));
    if let Some((_, name)) = group {
        ui.label(muted(name).small());
    }
    let color = if exclude { ERROR } else if want { INSTANT } else { TEXT };
    let text = modifier.text.get(english);
    // One line each, so that long lists stay fast; the rest is shown on hover.
    let label = ui.add(Label::new(RichText::new(text.join(" / ")).color(color)).truncate());
    let also = modifier.also.get(english);
    if !also.is_empty() {
        let note = t("글이 겹쳐서 이 옵션도 함께 찾습니다:", "Also finds these, their text contains it:");
        label.on_hover_text(format!("{note}\n{}", also.join("\n")));
    }
    off || on
}

#[cfg(test)]
mod tests {
    use super::super::{Page, SIZE};
    use super::*;
    use crate::settings::Settings;

    fn screen(kind: Kind, exclude: usize, want: usize) -> Screen {
        let mut screen = Screen { page: Page::Regex, maker: Maker::default(), ..Screen::new(false) };
        screen.draft.searches.clear();
        screen.before.searches.clear();
        screen.maker.kind = KINDS.iter().position(|other| *other == kind).unwrap();
        let ids: Vec<_> = kind.modifiers().step_by(3).map(|modifier| modifier.id.clone()).collect();
        let work = screen.maker.work();
        work.recipe.exclude = ids[..exclude].iter().cloned().collect();
        work.recipe.want = ids[exclude..exclude + want].iter().cloned().collect();
        work.changed = exclude + want > 0;
        screen
    }

    #[test]
    fn a_search_is_added_and_opened_again() {
        let mut screen = screen(Kind::Tablet, 2, 1);
        screen.maker.work().name = " mine ".into();
        screen.assign(Slot::Made, "F3".parse().ok(), false);
        assert!(screen.add());
        let list = &screen.draft.searches[0];
        let first = list.entries[0].clone();
        assert_eq!((list.title.as_str(), first.name.as_str(), first.key), ("PoE2 서판", "mine", "F3".parse().ok()));
        assert_eq!(first.text, first.made.as_ref().unwrap().text(false));

        // Again changes the same one, also with its own key.
        screen.maker.work().recipe.all = true;
        screen.maker.work().changed = true;
        assert!(screen.add() && screen.saved() == 1 && screen.draft.searches[0].entries[0].made.as_ref().unwrap().all);

        // Another one goes into the same list, but cannot take the key.
        *screen.maker.work() = Work { changed: true, ..screen.maker.work().clone() };
        screen.maker.moved();
        assert!(!screen.add() && screen.refused.take().is_some());
        screen.assign(Slot::Made, None, true);
        assert!(screen.add() && screen.draft.searches.len() == 1 && screen.saved() == 2);

        let saved = screen.draft.searches[0].entries[0].clone();
        screen.maker = Maker::default();
        screen.open((0, 0), saved.clone());
        assert_eq!((KINDS[screen.maker.kind], screen.maker.key()), (Kind::Tablet, "F3".parse().ok()));
        assert_eq!(Some(&screen.maker.work().recipe), saved.made.as_ref());
    }

    #[test]
    fn saving_takes_what_is_shown() {
        let mut ready = screen(Kind::Waystone, 2, 0);
        assert!(ready.finish_regex() && ready.finish_regex());
        let mut settings = Settings::default();
        ready.apply(&mut settings);
        assert_eq!(settings.searches.iter().map(|list| list.entries.len()).collect::<Vec<_>>(), [1]);

        let mut empty = screen(Kind::Waystone, 0, 0);
        assert!(empty.finish_regex() && empty.saved() == 0);
        let mut long = screen(Kind::Map, 0, 1);
        long.maker.work().recipe.want = Kind::Map.modifiers().map(|modifier| modifier.id.clone()).collect();
        assert!(long.maker.work().recipe.text(false).chars().count() > LONGEST_SEARCH);
        assert!(long.finish_regex() && long.saved() == 0);
        let mut elsewhere = Screen { page: Page::General, ..screen(Kind::Map, 1, 0) };
        assert!(elsewhere.finish_regex() && elsewhere.saved() == 0);
    }

    #[test]
    fn the_buttons_choose() {
        let ctx = egui::Context::default();
        crate::ui::style::install_style(&ctx);
        let mut screen = screen(Kind::Waystone, 0, 0);
        let run = |screen: &mut Screen, events| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SIZE.into()));
            ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| assert_eq!(screen.ui(ui), None)).textures_delta.clear();
        };
        let click = |screen: &mut Screen, x: f32, y: f32| {
            let pos = egui::pos2(x, y);
            let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            for events in [vec![egui::Event::PointerMoved(pos)], vec![], vec![button(true)], vec![button(false)], vec![]] {
                run(screen, events);
            }
        };
        let (avoid, want, first, second) = (190.0, 240.0, 244.0, 270.0);
        let counts = |screen: &mut Screen| (screen.maker.work().recipe.exclude.len(), screen.maker.work().recipe.want.len());
        click(&mut screen, avoid, first);
        click(&mut screen, want, second);
        assert_eq!(counts(&mut screen), (1, 1));
        // The other button changes the choice, the same one takes it back.
        click(&mut screen, want, first);
        assert_eq!(counts(&mut screen), (0, 2));
        click(&mut screen, want, second);
        assert_eq!(counts(&mut screen), (0, 1));
        // Into the searches, which gives the page the line that says so.
        click(&mut screen, 570.0, 109.0);
        assert_eq!((screen.saved(), screen.maker.work().changed), (1, false));
        // Everything away; the saved one stays.
        click(&mut screen, 700.0, 32.0);
        assert!(screen.maker.work().recipe.is_empty() && screen.saved() == 1);
    }

    /// See snapshot.rs for how to run it; without a folder it only draws.
    #[test]
    fn snapshot() {
        // Only when this test runs alone: the language belongs to the whole process.
        if std::env::var_os("SNAPSHOT_ENGLISH").is_some() {
            crate::settings::change(|settings| settings.english = true);
        }
        let mut waystone = screen(Kind::Waystone, 3, 1);
        waystone.maker.work().name = "경로석 고르기".into();
        waystone.maker.work().recipe.least = [("rarity".to_string(), 40)].into();
        let mut added = screen(Kind::Tablet, 0, 3);
        added.add();
        let mut chosen = screen(Kind::Map, 2, 38);
        chosen.maker.work().recipe.want.extend(Kind::Map.modifiers().take(60).map(|modifier| modifier.id.clone()));
        chosen.maker.only_chosen = true;
        for (name, mut screen) in [("waystone", waystone), ("tablet", added), ("map", chosen)] {
            let mut styled = false;
            let mut draw = |ui: &mut Ui| {
                if !std::mem::replace(&mut styled, true) {
                    crate::ui::style::install_style(ui.ctx());
                }
                screen.ui(ui);
            };
            crate::snapshot::save(&format!("regex-{name}"), &mut draw, SIZE.map(|side| side as usize), 1.0);
        }
    }
}
