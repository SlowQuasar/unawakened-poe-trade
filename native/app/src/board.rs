//! What the overlay key shows over the game: the menu and the lists of saved searches, each where the
//! user put it. Works like the overlay of the Electron version.

use egui::{
    Align, Align2, Area, Color32, Context, CornerRadius, Frame, Id, Label, Layout, Order, Pos2, Rect, RichText, Sense, Stroke, StrokeKind,
    Ui, vec2,
};

use crate::settings::{Anchor, Corner, SEARCHES, Search, SearchList, Settings, t};
use crate::ui::style::{BAR, BUTTON, ERROR, MUTED, PANEL, TEXT, muted};
use crate::ui::{UpdateChoice, update_line};

const ROW: f32 = 30.0;
const HANDLE: f32 = 16.0;
/// Room for the line about a new version.
const UPDATE_WIDTH: f32 = 312.0;
/// How long the delete button must be held.
const HOLD: f64 = 1.0;
const CORNERS: [Corner; 4] = [Corner::Tl, Corner::Tr, Corner::Br, Corner::Bl];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Widget {
    Menu,
    List(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Type this search into the stash, numbered through all lists.
    Search(usize),
    /// Item text to look up.
    Paste(String),
    /// Whether to open them at the saved searches.
    Settings(bool),
    /// What to do with the new version.
    Update(UpdateChoice),
}

#[derive(Default)]
pub struct Board {
    /// The new version that waits for a restart.
    pub update: Option<String>,
    moving: Option<Widget>,
    /// Where the widget is while it is dragged. Saved when it is dropped.
    dragged: Option<(Widget, Anchor)>,
    /// The list whose delete button is held, and since when.
    deleting: Option<(usize, f64)>,
    menu_options: bool,
    adding: bool,
    paste: String,
    /// What is drawn. The game stays visible everywhere else.
    shape: Vec<Rect>,
}

fn pivot(corner: Corner) -> Align2 {
    match corner {
        Corner::Tl => Align2::LEFT_TOP,
        Corner::Tr => Align2::RIGHT_TOP,
        Corner::Br => Align2::RIGHT_BOTTOM,
        Corner::Bl => Align2::LEFT_BOTTOM,
    }
}

fn place(anchor: Anchor, screen: Rect) -> Pos2 {
    screen.min + screen.size() * vec2(anchor.x, anchor.y) / 100.0
}

/// A gear, which Malgun Gothic does not have.
fn gear_button(ui: &mut Ui) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ROW, ROW), Sense::click());
    let fill = if response.hovered() { BUTTON } else { PANEL };
    ui.painter().rect_filled(rect, CornerRadius::same(4), fill);
    for tooth in 0..8 {
        let way = egui::Vec2::angled(tooth as f32 * std::f32::consts::TAU / 8.0);
        ui.painter().line_segment([rect.center() + way * 5.0, rect.center() + way * 8.5], Stroke::new(3.0, TEXT));
    }
    ui.painter().circle(rect.center(), 5.0, fill, Stroke::new(2.5, TEXT));
    response.on_hover_text(t("설정", "Settings")).clicked()
}

fn list_name(list: &SearchList, index: usize) -> String {
    if list.title.trim().is_empty() { format!("#{}", index + 1) } else { list.title.clone() }
}

fn search_row(ui: &mut Ui, search: &Search, keys: bool) -> bool {
    let key = search.key.filter(|_| keys).map(|key| key.to_string());
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    ui.painter().rect_filled(rect, CornerRadius::same(4), if response.hovered() { BUTTON } else { PANEL });
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(8.0, 0.0))).layout(Layout::right_to_left(Align::Center)), |ui| {
        if let Some(key) = key {
            ui.label(muted(key).small());
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add(Label::new(search.label()).truncate().sense(Sense::hover()).show_tooltip_when_elided(false));
        });
    });
    response.clicked()
}

/// As wide as the longest row, within limits.
fn list_width(ui: &Ui, list: &SearchList, title: &str) -> f32 {
    let measure = |text: &str| {
        let font = egui::TextStyle::Body.resolve(ui.style());
        ui.painter().layout_no_wrap(text.to_owned(), font, TEXT).size().x
    };
    let has_keys = list.entries.iter().any(|search| search.key.is_some());
    let title = measure(title) + if has_keys { 100.0 } else { 16.0 };
    let rows = list.entries.iter().map(|search| {
        let key = search.key.filter(|_| list.keys).map_or(0.0, |key| measure(&key.to_string()) + 8.0);
        measure(search.label()) + key + 24.0
    });
    rows.fold(title, f32::max).clamp(120.0, 360.0)
}

impl Board {
    pub fn shape(&self) -> &[Rect] {
        &self.shape
    }

    /// Changes `settings` when the user moves, hides, adds or deletes something.
    pub fn ui(&mut self, ctx: &Context, settings: &mut Settings) -> Option<Action> {
        let mut action = None;
        self.shape.clear();
        self.menu(ctx, settings, &mut action);
        let mut first = 0;
        for index in 0..settings.searches.len() {
            // Deleting one ends the loop early.
            let Some(list) = settings.searches.get(index) else { break };
            let count = list.entries.len();
            if list.shown {
                self.list(ctx, settings, index, first, &mut action);
            }
            first += count;
        }
        action
    }

    /// Draws one widget at its place, and beside it what can be done with it while the pointer is there.
    fn widget(
        &mut self,
        ctx: &Context,
        widget: Widget,
        saved: &mut Anchor,
        actions: &[(&'static str, bool)],
        add: impl FnOnce(&mut Ui, &mut Self),
    ) -> Option<usize> {
        let screen = ctx.content_rect();
        let anchor = self.dragged.filter(|(dragged, _)| *dragged == widget).map_or(*saved, |(_, anchor)| anchor);
        let at = place(anchor, screen);
        let room = match anchor.pos {
            Corner::Tl | Corner::Tr => screen.bottom() - at.y,
            Corner::Bl | Corner::Br => at.y - screen.top(),
        };
        let area = Area::new(Id::unique(widget)).pivot(pivot(anchor.pos)).fixed_pos(at).constrain(true).show(ctx, |ui| {
            Frame::new().fill(BAR).inner_margin(4.0).show(ui, |ui| {
                ui.set_max_height((room - 8.0).max(80.0));
                add(ui, self);
            });
        });
        let rect = area.response.rect;
        self.shape.push(rect);

        // The buttons are on the side with more room.
        let (left, top) = (anchor.x <= 50.0, anchor.y <= 50.0);
        let (corner, align) = match (left, top) {
            (true, true) => (rect.right_top(), Align2::LEFT_TOP),
            (false, true) => (rect.left_top(), Align2::RIGHT_TOP),
            (true, false) => (rect.right_bottom(), Align2::LEFT_BOTTOM),
            (false, false) => (rect.left_bottom(), Align2::RIGHT_BOTTOM),
        };
        let id = Id::unique((widget, "actions"));
        let near = |rect: Rect| ctx.pointer_latest_pos().is_some_and(|pointer| rect.contains(pointer));
        let shown_before = ctx.data(|data| data.get_temp::<Rect>(id));
        let mut picked = None;
        if self.dragged.is_none() && (near(rect) || shown_before.is_some_and(near)) {
            let area = Area::new(id).order(Order::Foreground).pivot(align).fixed_pos(corner).show(ctx, |ui| {
                Frame::new().fill(Color32::from_rgb(14, 18, 25)).inner_margin(4.0).show(ui, |ui| {
                    // Fixed, or it could grow over the widget itself.
                    ui.set_width(76.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (index, (name, active)) in actions.iter().enumerate() {
                        let text = RichText::new(*name).color(TEXT);
                        let button = egui::Button::new(text).fill(if *active { BUTTON } else { Color32::TRANSPARENT }).stroke(Stroke::NONE);
                        if ui.add(button).clicked() {
                            picked = Some(index);
                        }
                    }
                    if let Widget::List(index) = widget {
                        self.delete_button(ui, index);
                    }
                });
            });
            self.shape.push(area.response.rect);
            ctx.data_mut(|data| data.insert_temp(id, area.response.rect));
        } else if shown_before.is_some() {
            ctx.data_mut(|data| data.remove::<Rect>(id));
        }
        if self.moving == Some(widget) {
            self.handles(ctx, widget, rect, saved, anchor);
        }
        picked
    }

    fn handles(&mut self, ctx: &Context, widget: Widget, rect: Rect, saved: &mut Anchor, anchor: Anchor) {
        let screen = ctx.content_rect();
        for corner in CORNERS {
            let own = corner == anchor.pos;
            let center = pivot(corner).pos_in_rect(&rect);
            let bounds = screen.shrink(HANDLE / 2.0);
            let handle = Rect::from_center_size(bounds.clamp(center), vec2(HANDLE, HANDLE));
            let area = Area::new(Id::unique((widget, corner))).order(Order::Tooltip).fixed_pos(handle.min).constrain(false).show(ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(handle.size(), Sense::drag());
                ui.painter().rect_filled(rect, 0.0, BUTTON);
                let edge = if own { TEXT } else { Color32::BLACK };
                ui.painter().rect_stroke(rect, 0.0, Stroke::new(4.0, edge), StrokeKind::Inside);
                response
            });
            self.shape.push(handle);
            if area.inner.dragged()
                && let Some(pointer) = area.inner.interact_pointer_pos()
            {
                let part = (screen.clamp(pointer) - screen.min) / screen.size() * 100.0;
                self.dragged = Some((widget, Anchor { pos: corner, x: part.x, y: part.y }));
                ctx.request_repaint();
            }
            if area.inner.drag_stopped()
                && let Some((_, anchor)) = self.dragged.take()
            {
                *saved = anchor;
                ctx.request_repaint();
            }
        }
    }

    /// Must be held, because a list cannot be brought back.
    fn delete_button(&mut self, ui: &mut Ui, index: usize) {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click_and_drag());
        let now = ui.input(|input| input.time);
        if response.is_pointer_button_down_on() {
            let since = match self.deleting {
                Some((held, since)) if held == index => since,
                _ => now,
            };
            self.deleting = Some((index, since));
            let part = ((now - since) / HOLD).min(1.0) as f32;
            ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(rect.width() * part, rect.height())), 2.0, ERROR);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(40));
        } else if self.deleting.is_some_and(|(held, _)| held == index) {
            self.deleting = None;
        }
        ui.painter().text(rect.left_center() + vec2(6.0, 0.0), Align2::LEFT_CENTER, t("지우기", "Delete"), egui::FontId::proportional(14.0), TEXT);
        if response.hovered() {
            ui.painter().rect_stroke(rect, 2.0, Stroke::new(1.0, MUTED), StrokeKind::Inside);
        }
    }

    fn menu(&mut self, ctx: &Context, settings: &mut Settings, action: &mut Option<Action>) {
        let mut anchor = settings.menu;
        let mut add_below = None;
        let actions = [(t("수정하기", "Edit"), self.menu_options), (t("이동하기", "Move"), self.moving == Some(Widget::Menu))];
        let picked = self.widget(ctx, Widget::Menu, &mut anchor, &actions, |ui, board| {
            if let Some(version) = &board.update {
                // Along the upper edge of the menu, over its margin. The rows below may be wider.
                let (line, _) = ui.allocate_exact_size(vec2(UPDATE_WIDTH, 24.0), Sense::hover());
                let drawn = ctx.memory(|memory| memory.area_rect(Id::unique(Widget::Menu))).map_or(0.0, |rect| rect.width());
                let size = vec2(drawn.max(UPDATE_WIDTH + 8.0), 28.0);
                if let Some(choice) = update_line(ui, Rect::from_min_size(line.min - vec2(4.0, 4.0), size), version, false) {
                    *action = Some(Action::Update(choice));
                }
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if gear_button(ui) {
                    *action = Some(Action::Settings(false));
                }
                for (index, list) in settings.searches.iter_mut().enumerate() {
                    if list.shown && !settings.menu_all {
                        continue;
                    }
                    let edge = if list.shown { MUTED } else { PANEL };
                    let button = egui::Button::new(list_name(list, index)).fill(PANEL).stroke(Stroke::new(1.0, edge));
                    if ui.add(button.min_size(vec2(0.0, ROW))).clicked() {
                        list.shown = !list.shown;
                    }
                }
                let more = ui.add(egui::Button::new(muted("···")).fill(BAR).stroke(Stroke::NONE).min_size(vec2(ROW, ROW)));
                if more.clicked() {
                    board.adding = !board.adding;
                }
                add_below = Some(more.rect.left_bottom());
            });
            if board.menu_options {
                ui.checkbox(&mut settings.menu_all, t("활성화된 위젯 표시하기", "Show active widgets"));
                return;
            }
            let field = egui::TextEdit::multiline(&mut board.paste)
                .id(Id::unique("paste"))
                .hint_text(t("가격 검색 (Ctrl + V)", "Price check (Ctrl + V)"))
                .desired_rows(1)
                .desired_width(if board.update.is_some() { UPDATE_WIDTH } else { 180.0 });
            if ui.add(field).changed() {
                // Items have many lines; a typed letter is none.
                let text = std::mem::take(&mut board.paste);
                if text.trim().contains('\n') {
                    *action = Some(Action::Paste(text));
                }
            }
        });
        settings.menu = anchor;
        match picked {
            Some(0) => self.menu_options = !self.menu_options,
            Some(_) => self.toggle_move(Widget::Menu),
            None => {}
        }
        if let Some(at) = add_below.filter(|_| self.adding) {
            let area = Area::new(Id::unique("add")).order(Order::Foreground).fixed_pos(at).show(ctx, |ui| {
                Frame::new().fill(PANEL).stroke(Stroke::new(1.0, BUTTON)).inner_margin(6.0).show(ui, |ui| {
                    ui.label(muted(t("위젯 추가 …", "Add widget …")).small());
                    ui.button(t("보관함 검색", "Stash search")).clicked()
                })
            });
            self.shape.push(area.response.rect);
            if area.inner.inner {
                self.adding = false;
                let saved: usize = settings.searches.iter().map(|list| list.entries.len()).sum();
                if saved < SEARCHES {
                    settings.searches.push(SearchList::example(settings.searches.len()));
                }
            }
        }
    }

    fn list(&mut self, ctx: &Context, settings: &mut Settings, index: usize, first: usize, action: &mut Option<Action>) {
        let widget = Widget::List(index);
        let list = &mut settings.searches[index];
        let mut anchor = list.anchor;
        let actions = [
            (t("숨기기", "Hide"), false),
            (t("수정하기", "Edit"), false),
            (t("이동하기", "Move"), self.moving == Some(widget)),
        ];
        let picked = self.widget(ctx, widget, &mut anchor, &actions, |ui, _| {
            let title = if list.title.trim().is_empty() { t("제목 없음", "Untitled").to_owned() } else { list.title.clone() };
            ui.set_width(list_width(ui, list, &title));
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 24.0), Layout::right_to_left(Align::Center), |ui| {
                if list.entries.iter().any(|search| search.key.is_some()) {
                    ui.checkbox(&mut list.keys, t("단축키", "Hotkeys"));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(Label::new(title).truncate()));
            });
            egui::ScrollArea::vertical().max_height(ui.available_height()).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                for (row, search) in list.entries.iter().enumerate() {
                    if search_row(ui, search, list.keys) {
                        *action = Some(Action::Search(first + row));
                    }
                }
            });
        });
        list.anchor = anchor;
        match picked {
            Some(0) => {
                list.shown = false;
                self.moving = self.moving.filter(|moving| *moving != widget);
            }
            Some(1) => *action = Some(Action::Settings(true)),
            Some(_) => self.toggle_move(widget),
            None => {}
        }
        let now = ctx.input(|input| input.time);
        if self.deleting.is_some_and(|(held, since)| held == index && now - since >= HOLD) {
            settings.searches.remove(index);
            // The others have new numbers.
            (self.deleting, self.moving, self.dragged) = (None, None, None);
            ctx.request_repaint();
        }
    }

    fn toggle_move(&mut self, widget: Widget) {
        self.moving = (self.moving != Some(widget)).then_some(widget);
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use egui::{Event, PointerButton, RawInput, pos2};

    const SCREEN: Rect = Rect { min: Pos2::ZERO, max: pos2(1600.0, 900.0) };

    pub fn saved() -> Settings {
        let search = |name: &str, text: &str, key: &str| Search { name: name.into(), text: text.into(), key: key.parse().ok(), made: None };
        let maps = vec![
            search("RF는 못 도는 옵션", "\"!및.*감|재생|급회\"", "F3"),
            search("", "\"!및.*감|재생|대치.-(9|1[0-2])%|급회|의 막|력의 4\\d%|강탈|신성|의심\"", "Ctrl + F3"),
            search("", "Reflect", ""),
        ];
        let list = |title: &str, entries, x, shown| SearchList {
            title: title.into(),
            entries,
            anchor: Anchor { pos: Corner::Tl, x, y: 30.0 },
            shown,
            ..Default::default()
        };
        let sorting = vec![search("화폐", "화폐", ""), search("점술 카드", "\"점술 카드\"", "")];
        let hidden = vec![search("", "Fossil", "")];
        let searches = vec![list("지도 굴리기", maps, 43.0, true), list("숨긴 목록", hidden, 10.0, false), list("정리", sorting, 80.0, true)];
        Settings { searches, ..Default::default() }
    }

    struct Player {
        ctx: Context,
        board: Board,
        settings: Settings,
        time: f64,
    }

    impl Player {
        fn new() -> Self {
            let ctx = Context::default();
            crate::ui::style::install_style(&ctx);
            let mut player = Self { ctx, board: Board::default(), settings: saved(), time: 0.0 };
            player.frame(vec![]);
            player.frame(vec![]);
            player
        }

        fn frame(&mut self, events: Vec<Event>) -> Option<Action> {
            self.time += 0.02;
            let input = RawInput { screen_rect: Some(SCREEN), time: Some(self.time), events, ..Default::default() };
            let mut action = None;
            let (board, settings) = (&mut self.board, &mut self.settings);
            self.ctx.run_ui(input, |ui| action = board.ui(ui.ctx(), settings).or(action.take())).textures_delta.clear();
            action
        }

        fn press(&mut self, pos: Pos2, pressed: bool) -> Option<Action> {
            let button = Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            self.frame(vec![Event::PointerMoved(pos), button])
        }

        fn click(&mut self, pos: Pos2) -> Option<Action> {
            self.frame(vec![Event::PointerMoved(pos)]);
            self.frame(vec![]);
            self.press(pos, true);
            self.press(pos, false)
        }

        fn rect(&self, widget: Widget) -> Rect {
            egui::AreaState::load(&self.ctx, Id::unique(widget)).unwrap().rect()
        }

        /// The buttons beside a widget, after the pointer went there.
        fn actions(&mut self, widget: Widget) -> Rect {
            let at = self.rect(widget).right_top() + vec2(-3.0, 3.0);
            for _ in 0..3 {
                self.frame(vec![Event::PointerMoved(at)]);
            }
            egui::AreaState::load(&self.ctx, Id::unique((widget, "actions"))).unwrap().rect()
        }

        /// Clicks the button with this number beside a widget.
        fn act(&mut self, widget: Widget, button: usize) -> Option<Action> {
            let actions = self.actions(widget);
            let height = (actions.height() - 8.0) / if widget == Widget::Menu { 2.0 } else { 4.0 };
            self.click(actions.left_top() + vec2(20.0, 4.0 + height * (button as f32 + 0.5)))
        }
    }

    #[test]
    fn everything_is_where_the_user_put_it() {
        let player = Player::new();
        assert_eq!(player.rect(Widget::Menu).min, pos2(80.0, 45.0));
        assert_eq!(player.rect(Widget::List(0)).min, pos2(688.0, 270.0));
        // The hidden one is only a name in the menu.
        assert!(egui::AreaState::load(&player.ctx, Id::unique(Widget::List(1))).is_none());
        assert_eq!(player.board.shape().len(), 3);
    }

    #[test]
    fn a_click_picks_the_search() {
        let mut player = Player::new();
        let row = |rect: Rect, row: f32| pos2(rect.center().x, rect.bottom() - 4.0 - 34.0 * row - 15.0);
        let at = row(player.rect(Widget::List(0)), 1.0);
        assert_eq!(player.click(at), Some(Action::Search(1)));
        // The numbers count the hidden list too, like the hotkeys do.
        let at = row(player.rect(Widget::List(2)), 0.0);
        assert_eq!(player.click(at), Some(Action::Search(5)));
        assert!(!player.actions(Widget::List(2)).intersects(player.rect(Widget::List(2)).shrink(1.0)));
        assert_eq!(player.settings.typed(player.settings.commands.len() + 5), Some(crate::settings::Typed::Stash(player.settings.searches[2].entries[1].clone())));
    }

    #[test]
    fn hides_shows_edits_and_deletes() {
        let mut player = Player::new();
        assert_eq!(player.act(Widget::List(0), 0), None);
        assert!(!player.settings.searches[0].shown);
        // The menu now has its name, right after the gear.
        let menu = player.rect(Widget::Menu);
        player.click(menu.min + vec2(4.0 + ROW + 4.0 + 20.0, 4.0 + 15.0));
        assert!(player.settings.searches[0].shown);

        assert_eq!(player.act(Widget::List(0), 1), Some(Action::Settings(true)));
        assert_eq!(player.click(menu.min + vec2(19.0, 19.0)), Some(Action::Settings(false)));

        // A short press deletes nothing.
        player.act(Widget::List(2), 3);
        assert_eq!(player.settings.searches.len(), 3);
        let actions = player.actions(Widget::List(2));
        let at = actions.left_bottom() + vec2(20.0, -14.0);
        player.frame(vec![Event::PointerMoved(at)]);
        player.press(at, true);
        for _ in 0..60 {
            player.frame(vec![]);
        }
        let titles: Vec<_> = player.settings.searches.iter().map(|list| list.title.as_str()).collect();
        assert_eq!(titles, ["지도 굴리기", "숨긴 목록"]);
    }

    #[test]
    fn moves_by_any_corner() {
        let mut player = Player::new();
        player.act(Widget::List(0), 2);
        player.frame(vec![]);
        let before = player.rect(Widget::List(0));
        let from = before.right_bottom();
        player.frame(vec![Event::PointerMoved(from)]);
        player.press(from, true);
        player.frame(vec![Event::PointerMoved(from + vec2(20.0, 20.0))]);
        player.frame(vec![Event::PointerMoved(pos2(1200.0, 720.0))]);
        assert_eq!(player.settings.searches[0].anchor.pos, Corner::Tl, "saved only when dropped");
        player.press(pos2(1200.0, 720.0), false);
        assert_eq!(player.settings.searches[0].anchor, Anchor { pos: Corner::Br, x: 75.0, y: 80.0 });
        player.frame(vec![]);
        let after = player.rect(Widget::List(0));
        assert!((after.max - pos2(1200.0, 720.0)).length() < 2.0 && (after.size() - before.size()).length() < 2.0, "{after:?}");
    }

    #[test]
    fn a_pasted_item_is_looked_up() {
        let mut player = Player::new();
        let field = player.rect(Widget::Menu).left_bottom() + vec2(60.0, -14.0);
        player.click(field);
        assert_eq!(player.frame(vec![Event::Text("a".into())]), None);
        let item = "아이템 종류: 반지\n아이템 희귀도: 희귀";
        assert_eq!(player.frame(vec![Event::Paste(item.into())]), Some(Action::Paste(item.into())));
        assert!(player.board.paste.is_empty());
    }

    #[test]
    fn a_new_version_is_offered_in_the_menu() {
        let mut player = Player::new();
        let height = player.rect(Widget::Menu).height();
        player.board.update = Some("2026.12.2".into());
        player.frame(vec![]);
        player.frame(vec![]);
        assert!(player.rect(Widget::Menu).height() > height + 24.0);
        let corner = player.rect(Widget::Menu).right_top();
        assert_eq!(player.click(corner + vec2(-90.0, 14.0)), Some(Action::Update(UpdateChoice::Restart)));
        assert_eq!(player.click(corner + vec2(-25.0, 14.0)), Some(Action::Update(UpdateChoice::Later)));
    }

    /// See snapshot.rs for how to run it; it does nothing otherwise.
    #[test]
    fn snapshot() {
        let (mut board, mut settings) = (Board { moving: Some(Widget::List(0)), update: Some("2026.12.12".into()), ..Default::default() }, saved());
        let mut styled = false;
        let mut draw = |ui: &mut Ui| {
            if !std::mem::replace(&mut styled, true) {
                crate::ui::style::install_style(ui.ctx());
            }
            board.ui(ui.ctx(), &mut settings);
        };
        crate::snapshot::save("board", &mut draw, [1600, 900], 1.25);
    }
}
