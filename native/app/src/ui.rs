//! The window over the game: the price window, or the board.

mod conditions;
mod header;
mod results;
pub mod style;
pub mod tags;

use std::time::Instant;
use std::sync::mpsc::Sender;
use egui::{Frame, Rect, Sense, Stroke, Ui, vec2};
use crate::board::{Action, Board};
use crate::filters::Filters;
use crate::platform;
use crate::settings::{self, t};
use crate::worker::{Job, Search, Shared};
use style::{BORDER, ERROR, Icons, PANEL, SIDE, install_style, muted};
use header::header;
pub use header::{UpdateChoice, update_line};
use conditions::{Fields, Pictures, chips, filter_rows, name_bar, unique_picker};
use results::{quote_row, results, search_row};

pub struct Overlay {
    view: Shared,
    jobs: Sender<Job>,
    /// Of the game they were loaded for.
    icons: Option<(Option<core_types::Game>, Icons)>,
    styled: bool,
    revision: u64,
    /// A new version that waits for a restart. Only looked up with a new item, so that the line of it
    /// does not push the window down under the mouse.
    update: Option<String>,
    /// The version the user does not want to hear about again.
    later: Option<String>,
    fields: Fields,
    pictures: Pictures,
    board: Board,
    toggle: crate::settings_ui::ToggleKey,
}

impl Overlay {
    pub fn new(view: Shared, jobs: Sender<Job>) -> Self {
        Self { view, jobs, icons: None, styled: false, revision: 0, update: None, later: None, fields: Fields::default(), pictures: Pictures::new(), board: Board::default(), toggle: Default::default() }
    }

    /// The parts of the board that were drawn last.
    pub fn board_shape(&self) -> &[Rect] {
        self.board.shape()
    }

    fn show_board(&mut self, ui: &mut Ui) {
        if self.toggle.pressed(ui, settings::with(|settings| settings.toggle_key)) {
            platform::hide_overlay();
        }
        let before = settings::current();
        let mut now = before.clone();
        self.board.update = crate::update::ready().filter(|version| self.later.as_ref() != Some(version));
        let action = self.board.ui(ui.ctx(), &mut now);
        if now != before {
            let keys = now.working_hotkeys() != before.working_hotkeys();
            settings::change(|settings| *settings = now);
            if keys {
                platform::reload_hotkeys();
            }
            ui.ctx().request_repaint();
        }
        match action {
            Some(Action::Search(number)) => platform::search_stash(number),
            Some(Action::Settings(searches)) => platform::open_settings(searches),
            Some(Action::Update(UpdateChoice::Restart)) => crate::update::restart(),
            Some(Action::Update(UpdateChoice::Later)) => self.later = self.board.update.take(),
            Some(Action::Paste(text)) => _ = self.jobs.send(Job::Paste(text)),
            None => {}
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        if !std::mem::replace(&mut self.styled, true) {
            install_style(ui.ctx());
        }
        let fields = &mut self.fields;
        // Only acts when the value is new.
        ui.ctx().set_zoom_factor(settings::current().zoom as f32 / 100.0);
        if platform::showing_board() {
            self.show_board(ui);
            return;
        }
        let mut picked = None;
        let mut search = false;
        let mut exchange = true;
        let mut identified = None;
        let mut guard = self.view.lock().unwrap();
        let view = &mut *guard;
        if self.icons.as_ref().is_none_or(|(game, _)| *game != view.game) {
            self.icons = Some((view.game, Icons::load(ui.ctx(), view.game)));
        }
        let Some((_, icons)) = &self.icons else { return };

        let new_item = std::mem::replace(&mut self.revision, view.revision) != view.revision;
        if new_item {
            fields.editing = None;
            fields.collapsed = false;
            self.pictures.clear();
            self.update = crate::update::ready().filter(|version| self.later.as_ref() != Some(version));
            ui.memory_mut(|m| m.stop_text_input());
        }

        let frame = Frame::new().fill(PANEL).stroke(Stroke::new(1.0, BORDER)).inner_margin(1.0);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            header(ui, view, icons, &mut picked);
            if let Some(version) = &self.update {
                let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
                match update_line(ui, bar, version, true) {
                    Some(UpdateChoice::Restart) => crate::update::restart(),
                    Some(UpdateChoice::Later) => self.later = self.update.take(),
                    None => {}
                }
            }
            Frame::new().inner_margin(SIDE).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 8.0;
                let height = ui.available_height();
                if let Some(notice) = &view.notice {
                    ui.colored_label(ERROR, notice);
                }
                let Some(item) = &view.item else {
                    if view.notice.is_none() {
                        let key = settings::with(|settings| settings.price_key);
                        ui.label(muted(match t("ko", "en") {
                            "en" => format!("Point at an item in the game and press {key}."),
                            _ => format!("게임에서 아이템에 마우스를 올리고 {key} 키를 누르세요."),
                        }));
                    }
                    return;
                };
                if !view.candidates.is_empty() {
                    identified = unique_picker(ui, item, &view.candidates, &mut self.pictures);
                }
                let Some(filters) = &mut view.filters else { return };
                name_bar(ui, item, filters);
                quote_row(ui, view, icons);
                let Some(filters) = &mut view.filters else { return };
                chips(ui, filters, fields);
                if !fields.collapsed {
                    // The rest of the window belongs to the prices, however many conditions there are.
                    let mut area = egui::ScrollArea::vertical().id_salt("conditions").max_height(height * 0.52);
                    if new_item {
                        area = area.vertical_scroll_offset(0.0);
                    }
                    area.auto_shrink([false, true]).show(ui, |ui| filter_rows(ui, item, filters, fields));
                }
                search = search_row(ui, filters, &view.search, fields);
                if let Some(wanted) = results(ui, view, icons) {
                    (search, exchange) = (true, wanted);
                }
            });
        });

        // A field that used the wheel clears the scroll; anything left moved the page.
        let (pointer, scroll) = ui.input(|i| (i.pointer.hover_pos(), i.smooth_scroll_delta.y));
        if scroll != 0.0 {
            fields.scrolled_at = pointer;
        }

        if let Some(name) = identified {
            // Cleared at once, so a second click cannot pick another one.
            view.candidates.clear();
            view.search = Search::Running(Instant::now());
            let _ = self.jobs.send(Job::Identify(name));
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
        // Closing the window forgets the search, so this only happens while the item is on the screen.
        let mut again = false;
        if let Search::Limited { until, again: wanted } = &mut view.search
            && !search
            && Instant::now() >= *until
            && let Some(wanted) = wanted.take()
            && view.filters.as_ref().is_some_and(Filters::can_search)
        {
            (search, exchange, again) = (true, wanted, true);
        }
        if search {
            // Shown at once, so a second click cannot queue the same search.
            view.search = Search::Running(Instant::now());
            let _ = self.jobs.send(Job::Search { exchange, again });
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
    use std::time::Duration;
    use super::conditions::check;
    use super::results::grouped;
    use crate::worker::{Rates, View};
    use crate::filters::Market;
    use crate::quotes;
    use egui::{Id, Pos2, pos2};
    use item::Rarity;
    use trade::{Listing, Offer, Price, Status};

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

    /// Offers like those for a cheap omen.
    fn coins() -> Vec<Offer> {
        [(5.0, 1.0, 4), (7.0, 1.0, 1), (8.0, 1.0, 12), (45.0, 5.0, 30), (10.0, 1.0, 2), (10.0, 1.0, 7)]
            .map(|(have_amount, want_amount, stock)| Offer {
                have_currency: "exalted".into(),
                have_amount,
                want_amount,
                stock,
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
            loaded(Search::Running(Instant::now())),
            loaded(Search::Limited { until: Instant::now(), again: None }),
            loaded(Search::Limited { until: Instant::now() + Duration::from_secs(8), again: Some(true) }),
            loaded(Search::Failed("요청 한도에 도달했습니다.".into())),
            View { candidates: vec![("가".into(), "A".into())], filters: None, ..loaded(Search::Idle) },
            View { rates: Some(Rates { league: "Standard".into(), values: vec![("chaos", 180.0)] }), ..loaded(Search::Running(Instant::now())) },
            loaded(Search::Offers { offers: vec![], hidden: Default::default() }),
            loaded(Search::Offers { offers: vec![], hidden: quotes::LeftOut { count: 3, nearest: Some(1170.0) } }),
            loaded(Search::Login { page: String::new() }),
            loaded(Search::Offers { offers: offers(), hidden: quotes::LeftOut { count: 14, nearest: Some(0.1) } }),
            loaded(Search::Done { total: 0, page: String::new(), listings: vec![] }),
            loaded(Search::Done { total: 120, page: String::new(), listings: listings() }),
        ];
        for view in phases {
            let timed = matches!(view.search, Search::Running(_) | Search::Limited { .. });
            let ctx = egui::Context::default();
            let (jobs, queue) = mpsc::channel();
            let mut overlay = Overlay::new(Shared::new(view.into()), jobs);
            for _ in 0..3 {
                frame(&ctx, vec![], |ui| overlay.ui(ui));
                assert_eq!(ctx.memory(|m| m.focused()), None);
            }
            // A search that runs shows its time.
            assert!(timed || !ctx.has_requested_repaint(), "must settle instead of repainting forever");
            assert!(queue.try_recv().is_err());
        }
    }

    #[test]
    fn an_update_can_wait() {
        let ctx = egui::Context::default();
        let mut overlay = Overlay::new(Shared::new(loaded(Search::Idle).into()), mpsc::channel().0);
        frame(&ctx, vec![], |ui| overlay.ui(ui));
        overlay.update = Some("2026.12.5".into());
        // "Later" is the last button of the line, which is right under the header.
        let mut at = pos2(0.0, 0.0);
        frame(&ctx, vec![], |ui| {
            at = pos2(ui.max_rect().right() - 24.0, 1.0 + 32.0 + 14.0);
            overlay.ui(ui)
        });
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        for events in [vec![Event::PointerMoved(at)], vec![button(true)], vec![button(false)]] {
            assert!(overlay.update.is_some());
            frame(&ctx, events, |ui| overlay.ui(ui));
        }
        assert_eq!((overlay.update, overlay.later.as_deref()), (None, Some("2026.12.5")));
    }

    #[test]
    fn searches_again_once_after_the_limit() {
        let jobs_for = |again, wait, filters: bool| {
            let mut view = loaded(Search::Limited { until: Instant::now() + Duration::from_secs(wait), again });
            if !filters {
                view.filters = None;
            }
            let (jobs, queue) = mpsc::channel();
            let mut overlay = Overlay::new(Shared::new(view.into()), jobs);
            let ctx = egui::Context::default();
            for _ in 0..5 {
                frame(&ctx, vec![], |ui| overlay.ui(ui));
            }
            queue.try_iter().collect::<Vec<_>>()
        };
        assert!(matches!(jobs_for(Some(false), 0, true)[..], [Job::Search { exchange: false, again: true }]));
        assert!(jobs_for(Some(false), 9, true).is_empty());
        assert!(jobs_for(None, 0, true).is_empty());
        assert!(jobs_for(Some(true), 0, false).is_empty());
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
    fn the_league_is_picked_at_the_top() {
        let ctx = egui::Context::default();
        let view = loaded(Search::Idle);
        let mut picked = None;
        let mut click = |at: Pos2| {
            let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![Event::PointerMoved(at)], vec![], vec![button(true)], vec![button(false)], vec![], vec![]] {
                frame(&ctx, events, |ui| {
                    header(ui, &view, &Icons::load(ui.ctx(), view.game), &mut picked);
                });
            }
            picked.clone()
        };
        assert_eq!(click(pos2(240.0, 16.0)), None);
        // The second one of the open list.
        let picked = (40..90).step_by(6).find_map(|y| click(pos2(240.0, y as f32)).or_else(|| click(pos2(240.0, 16.0))));
        assert_eq!(picked.as_deref(), Some("Hardcore"));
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
            let text = std::fs::read_to_string(root.join("samples/ko").join(file)).unwrap();
            let item = item::parse(&text, game, &names).unwrap();
            let filters = Filters::new(&item, item::match_stats(&item, &stats));
            let candidates = match file.contains("unique-axe") {
                true => names.uniques_of("Vaal Hatchet").iter().map(|r| (r.name.to_string(), r.ref_name.to_string())).collect(),
                false => vec![],
            };
            let filters = candidates.is_empty().then_some(filters);
            let rates = Some(Rates { league: "Standard".into(), values: vec![("exalted", 346.3), ("chaos", 21.2)] });
            let search = match item.stack_size {
                Some(_) => Search::Offers { offers: coins(), hidden: quotes::LeftOut { count: 14, nearest: Some(0.1) } },
                None => Search::Done { total: 42, page: String::new(), listings: market() },
            };
            let related = [("아트지리의 약속", Some(3.0)), ("필멸의 분노", None)];
            let prices = quotes::Prices {
                quote: Some(trade::Quote { chaos: 1165.0, graph: vec![0.0, 12.0, -4.0, 8.0, 22.0, 18.0, 31.0], page: String::new() }),
                related: related.map(|(name, chaos)| quotes::Related { name: name.into(), chaos, own: false }).into(),
                divine: Some(782.5),
                coin: None,
            };
            let coin = item.stack_size.map(|_| trade::CoinPrice {
                tag: "gnawed-rib".into(),
                divine: 0.02456,
                exalted: 9.04,
                chaos: 0.407,
                graph: vec![2.19, 4.61, 5.79, 11.95, 12.55, 7.67, -7.23],
                time: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() - 12 * 60,
                page: String::new(),
                traded: Some(16_700.0),
            });
            let prices = if game == Game::Poe1 { prices } else { quotes::Prices { coin, ..Default::default() } };
            let values = [("divine", 1.0), ("exalted", 1.0 / 346.3), ("chaos", 1.0 / 21.2), ("annul", 0.41), ("chance", 0.086)];
            let values = quotes::Values::of(game == Game::Poe2, &values);
            let view = View { game: Some(game), item: Some(item), filters, candidates, rates, prices, values, ..loaded(search) };
            Overlay::new(Shared::new(view.into()), mpsc::channel().0)
        };
        for (name, game, data, file) in [
            ("amulet", Game::Poe1, "data/poe1/ko", "rare-amulet-anointed-crafted.txt"),
            ("cloak", Game::Poe1, "data/poe1/ko", "unique-body-cloak-of-flame.txt"),
            ("rare", Game::Poe2, "data/poe2/ko", "poe2/rare-belt-rawhide.txt"),
            ("unique", Game::Poe1, "data/poe1/ko", "3.30-unique-corrupted-implicit-kaoms-primacy.txt"),
            ("gloves", Game::Poe2, "data/poe2/ko", "poe2/rare-gloves-armour.txt"),
            ("axe", Game::Poe1, "data/poe1/ko", "3.30-unique-axe-jack.txt"),
            ("map", Game::Poe1, "data/poe1/ko", "3.30-rare-map-atlas-drops.txt"),
            ("blight", Game::Poe1, "data/poe1/ko", "3.30-rare-blighted-map.txt"),
            ("mace", Game::Poe1, "data/poe1/ko", "3.30-rare-twohand-mace-unidentified-corrupted.txt"),
            ("currency", Game::Poe2, "data/poe2/ko", "poe2/currency-gnawed-rib.txt"),
            ("belt", Game::Poe2, "data/poe2/ko", "poe2/rare-belt-strength.txt"),
            ("kinds", Game::Poe2, "data/poe2/ko", "poe2/rare-body-kinds.txt"),
        ] {
            let mut overlay = load(game, data, file);
            if name == "gloves" {
                // The line of an update comes with the next item, and there is none here.
                (overlay.revision, overlay.update) = (1, Some("2026.12.5".into()));
            }
            // Tall enough for every group.
            let height = if matches!(name, "amulet" | "kinds") { 1300 } else { 850 };
            crate::snapshot::save(name, &mut |ui| overlay.ui(ui), [575, height], 1.25);
            // What each click on the labels of the kinds does.
            for (step, any) in [(1, [true, false, true]), (2, [false, true, false])] {
                if name != "kinds" {
                    break;
                }
                let mut kinds = vec![];
                for row in overlay.view.lock().unwrap().filters.as_mut().unwrap().stats.iter_mut().filter(|row| row.any_kind.is_some()) {
                    conditions::press_kind(row);
                    assert!(row.enabled);
                    kinds.extend(row.any_kind);
                }
                assert_eq!(kinds, any);
                overlay.styled = false;
                crate::snapshot::save(&format!("kinds-{step}"), &mut |ui| overlay.ui(ui), [575, height], 1.25);
            }
        }
        {
            let folder = root.join("data/poe2/ko");
            let (names, stats) = (item::GameData::load(&folder).unwrap(), item::StatData::load(&folder).unwrap());
            let text = "아이템 종류: 반지\n아이템 희귀도: 고유\n사파이어 반지\n--------\n아이템 레벨: 80\n--------\n미확인";
            let item = item::parse(text, Game::Poe2, &names).unwrap();
            assert!(item::match_stats(&item, &stats).is_empty());
            let candidates: Vec<_> = names.uniques_of(&item.ref_name).iter().map(|r| (r.name.to_string(), r.ref_name.to_string())).collect();
            // Real pictures only on request, because they come from the web.
            for address in candidates.iter().filter_map(|(_, name)| crate::pictures::address(Game::Poe2, name)) {
                if std::env::var_os("SNAPSHOT_PICTURES").is_some() {
                    crate::pictures::put(address, crate::pictures::load(address).unwrap());
                }
            }
            let view = View { item: Some(item), filters: None, candidates, ..loaded(Search::Idle) };
            let mut overlay = Overlay::new(Shared::new(view.into()), mpsc::channel().0);
            crate::snapshot::save("ring", &mut |ui| overlay.ui(ui), [575, 350], 1.25);
        }
        let mut overlay = load(Game::Poe2, "data/poe2/ko", "poe2/normal-helmet-exceptional.txt");
        crate::snapshot::save("crown", &mut |ui| overlay.ui(ui), [575, 400], 1.25);
        let mut overlay = load(Game::Poe2, "data/poe2/ko", "poe2/rare-gloves-armour.txt");
        overlay.view.lock().unwrap().filters.as_mut().unwrap().switch_base();
        crate::snapshot::save("base", &mut |ui| overlay.ui(ui), [575, 400], 1.25);
        // The site thinks that three orbs of chance are cheaper than 70 exalted orbs.
        let mut overlay = load(Game::Poe2, "data/poe2/ko", "poe2/normal-tablet.txt");
        let tablets = [(3.0, "chance", 81), (3.0, "chance", 80), (3.0, "chance", 79), (70.0, "exalted", 80), (4.0, "chaos", 80), (12.5, "chance", 82)];
        let tablets = tablets.map(|(amount, currency, level)| Listing {
            price: Some(Price { amount, currency: currency.into() }),
            account: format!("계정#{level}{amount}{currency}"),
            item_level: Some(level),
            instant_buyout: true,
            ..market().remove(0)
        });
        overlay.view.lock().unwrap().search = Search::Done { total: 10_000, page: String::new(), listings: tablets.into() };
        crate::snapshot::save("tablet", &mut |ui| overlay.ui(ui), [575, 520], 1.25);
        let mut overlay = load(Game::Poe2, "data/poe2/ko", "poe2/currency-gnawed-rib.txt");
        overlay.view.lock().unwrap().search = Search::Done { total: 0, page: String::new(), listings: vec![] };
        {
            let mut view = overlay.view.lock().unwrap();
            let coin = view.prices.coin.as_mut().unwrap();
            (coin.divine, coin.exalted, coin.chaos, coin.traded) = (0.00085, 0.315, 0.014, Some(15.3));
            (view.search, view.pay) = (Search::Offers { offers: vec![], hidden: quotes::LeftOut { count: 99, nearest: Some(1170.0) } }, Some("divine"));
        }
        crate::snapshot::save("doubtful", &mut |ui| overlay.ui(ui), [575, 450], 1.25);
        overlay.view.lock().unwrap().search = Search::Done { total: 0, page: String::new(), listings: vec![] };
        crate::snapshot::save("nothing", &mut |ui| overlay.ui(ui), [575, 400], 1.25);
        let widest = Market { status: Status::Any, listed: Some("2months"), currency: Some("exalted_divine") };
        overlay.view.lock().unwrap().filters.as_mut().unwrap().market = widest;
        overlay.view.lock().unwrap().search = Search::Done { total: 10_000, page: String::new(), listings: market() };
        overlay.styled = false;
        crate::snapshot::save("widest", &mut |ui| overlay.ui(ui), [575, 400], 1.25);
        overlay.view.lock().unwrap().search = Search::Login { page: String::new() };
        crate::snapshot::save("login", &mut |ui| overlay.ui(ui), [575, 400], 1.25);
        for (name, search) in [
            ("running", Search::Running(Instant::now() - Duration::from_millis(1240))),
            ("limited", Search::Limited { until: Instant::now() + Duration::from_secs(8), again: Some(true) }),
        ] {
            let mut overlay = load(Game::Poe2, "data/poe2/ko", "poe2/rare-gloves-armour.txt");
            {
                let mut view = overlay.view.lock().unwrap();
                (view.search, view.usual) = (search, Some(Duration::from_millis(1500)));
            }
            crate::snapshot::save(name, &mut |ui| overlay.ui(ui), [575, 850], 1.25);
        }
    }
}
