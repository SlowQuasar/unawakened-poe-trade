//! The search button, what the search found, and the prices of other sites.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use egui::{Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Sense, Stroke, Ui, pos2, vec2};
use trade::{CoinPrice, Listing, Offer, Price, Status};
use crate::filters::{Filters, Market, Property, PropertyRow, currencies, times};
use crate::font::bold;
use crate::quotes::Values;
use crate::{login, platform, quotes};
use crate::settings::{self, t};
use crate::worker::{Search, View};
use super::style::{BAR, CHOSEN, CORRUPTED, ERROR, INSTANT, Icons, MUTED, STRIPE, TEXT, WARNING, cell, coin as coin_icon, muted, price, short, title};
use super::conditions::Fields;

/// Listings of one seller at one price count once, so nobody can fill the list.
pub(super) fn grouped(listings: &[Listing]) -> Vec<(&Listing, usize)> {
    let mut groups: Vec<(&Listing, usize)> = Vec::new();
    for listing in listings {
        let same = |other: &Listing| {
            let price = |l: &Listing| l.price.as_ref().map(|price| (price.amount, price.currency.clone()));
            other.account == listing.account && price(other) == price(listing)
        };
        match groups.iter_mut().find(|(other, _)| same(other)) {
            Some((_, count)) => *count += 1,
            None => groups.push((listing, 1)),
        }
    }
    groups
}

/// The prices from the cheapest on. The site sorts by what it thinks the currencies are worth, which can be
/// far off for some. Its order has to do if nobody knows better.
fn by_value<'a>(groups: &[(&'a Listing, usize)], values: &Values) -> Vec<&'a Price> {
    let mut prices: Vec<_> = groups.iter().filter_map(|(listing, _)| listing.price.as_ref()).collect();
    if prices.iter().all(|price| values.in_divine(price).is_some()) {
        prices.sort_by(|a, b| values.in_divine(a).partial_cmp(&values.in_divine(b)).unwrap_or(std::cmp::Ordering::Equal));
    }
    prices
}

/// The cheapest and the middle price stay visible while the list scrolls.
fn summary(ui: &mut Ui, groups: &[(&Listing, usize)], values: &Values, icons: &Icons) {
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        let prices = by_value(groups, values);
        let price = |ui: &mut Ui, listed: &Price| {
            price(ui, 18.0, listed.amount, &listed.currency, icons);
            if let Some((amount, currency)) = values.common_price(listed) {
                ui.label(muted("=").small());
                ui.label(RichText::new(rough(amount)).font(bold(14.0)).color(TEXT));
                coin_icon(ui, currency, 17.0, icons);
            }
        };
        if let Some(lowest) = prices.first() {
            ui.label(muted(t("최저", "lowest")).small());
            price(ui, lowest);
        }
        if prices.len() >= 3 {
            let middle = prices[(prices.len() - 1) / 2];
            ui.add_space(12.0);
            ui.label(muted(match t("ko", "en") {
                "en" => format!("median of {}", prices.len()),
                _ => format!("{}개 중간값", prices.len()),
            }).small());
            price(ui, middle);
        }
    });
}

/// Nobody knows it better than this.
fn rough(amount: f64) -> String {
    if amount >= 20.0 { format!("{amount:.0}") } else if amount >= 1.0 { short((amount * 10.0).round() / 10.0) } else { short((amount * 100.0).round() / 100.0) }
}

/// The columns that a list of results needs.
#[derive(Clone, Copy)]
struct Columns {
    /// What prices in less common currencies come to.
    value: bool,
    stock: bool,
    level: bool,
    seller: bool,
}

const PRICE_WIDTH: f32 = 142.0;
const VALUE_WIDTH: f32 = 72.0;
const STOCK_WIDTH: f32 = 48.0;
const LEVEL_WIDTH: f32 = 80.0;
const AGE_WIDTH: f32 = 92.0;
fn table_head(ui: &mut Ui, columns: Columns) {
    let left = Layout::left_to_right(Align::Center);
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        let mut head = |width, text: &str| cell(ui, width, left, |ui| _ = ui.label(muted(text).small()));
        head(PRICE_WIDTH, t("가격", "Price"));
        if columns.value {
            head(VALUE_WIDTH, t("환산", "About"));
        }
        if columns.stock {
            head(STOCK_WIDTH, t("재고", "Stock"));
        }
        if columns.level {
            head(LEVEL_WIDTH, t("아이템 레벨", "Item level"));
        }
        head(AGE_WIDTH, t("등록 시간", "Listed"));
        if columns.seller {
            head(60.0, t("판매자", "Seller"));
        }
    });
}

/// Every second row has a lighter background.
fn striped(ui: &mut Ui, index: usize, add: impl FnOnce(&mut Ui)) -> egui::Response {
    let behind = ui.painter().add(egui::Shape::Noop);
    let row = ui.horizontal(|ui| {
        ui.set_min_width(ui.available_width());
        ui.add_space(6.0);
        add(ui);
    });
    if index % 2 == 0 {
        ui.painter().set(behind, egui::Shape::rect_filled(row.response.rect, CornerRadius::ZERO, STRIPE));
    }
    row.response
}

/// The last week as a small line.
fn sparkline(ui: &mut Ui, graph: &[f64]) {
    let (rect, _) = ui.allocate_exact_size(vec2(54.0, 20.0), Sense::hover());
    let low = graph.iter().copied().fold(f64::INFINITY, f64::min);
    let high = graph.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let height = (high - low).max(1.0);
    let step = rect.width() / (graph.len() - 1) as f32;
    let points = graph.iter().enumerate().map(|(day, value)| {
        pos2(rect.left() + step * day as f32, rect.bottom() - 2.0 - ((value - low) / height) as f32 * (rect.height() - 4.0))
    });
    ui.painter().add(egui::Shape::line(points.collect(), Stroke::new(1.5, MUTED)));
}

fn last_week(ui: &mut Ui, graph: &[f64]) {
    let Some((direction, percent)) = quotes::trend(graph) else { return };
    ui.add_space(6.0);
    sparkline(ui, graph);
    let (sign, color) = match direction {
        1 => ("▲", INSTANT),
        -1 => ("▼", ERROR),
        _ => ("±", MUTED),
    };
    let label = format!("{sign} {percent}% · {}", t("7일", "7 days"));
    ui.label(RichText::new(label).small().color(color));
}

fn factor(times: f64) -> String {
    match times {
        10.0.. => format!("{times:.0}"),
        0.1.. => format!("{times:.1}"),
        _ => short(times),
    }
}

/// What currency costs on the exchange inside the game, and how old that price is.
fn coin_row(ui: &mut Ui, coin: &CoinPrice, icons: &Icons) {
    let ways = quotes::paid_in(coin);
    let worth = |currency| coin.within(currency).unwrap_or_default();
    ui.horizontal(|ui| {
        ui.set_min_height(26.0);
        ui.label(muted(t("시세", "worth")).small());
        let color = if coin.doubtful() { MUTED } else { Color32::WHITE };
        ui.label(RichText::new(short(worth(ways[0]))).font(bold(18.0)).color(color));
        coin_icon(ui, ways[0], 20.0, icons);
        for currency in &ways[1..] {
            ui.label(muted("=").small());
            ui.label(RichText::new(short(worth(currency))).font(bold(14.0)).color(if coin.doubtful() { MUTED } else { TEXT }));
            coin_icon(ui, currency, 17.0, icons);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(muted("poe.ninja").small()).clicked() {
                platform::open_page(&coin.page);
            }
        });
    });
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.horizontal(|ui| {
            // Many cheap ones for one expensive one is easier to read than a small fraction.
            if coin.divine < 0.94 {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(muted("1").small());
                coin_icon(ui, "divine", 15.0, icons);
                let count = short(1.0 / coin.divine);
                ui.label(muted(if t("ko", "en") == "en" { format!("= {count}") } else { format!("= {count}개") }).small());
            }
            if let Some(moved) = quotes::moved(&coin.graph) {
                sparkline(ui, &coin.graph);
                let (sign, color) = if moved > 0.0 { ("▲", INSTANT) } else if moved < 0.0 { ("▼", ERROR) } else { ("±", MUTED) };
                let label = format!("{sign} {:.0}% · {}", moved.abs(), t("7일", "7 days"));
                ui.label(RichText::new(label).small().color(color));
            }
        });
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs());
        let minutes = now.saturating_sub(coin.time) / 60;
        // poe.ninja has a new one about every half hour.
        let color = if minutes > 90 { WARNING } else { MUTED };
        let text = format!("{} · {}", t("게임 내 화폐 거래소의 마지막 시세", "last price on the currency exchange in the game"), since(minutes as i64));
        ui.label(RichText::new(text).small().color(color));
        if let Some(traded) = coin.traded.filter(|_| coin.doubtful()) {
            let count = traded.round().max(1.0);
            ui.colored_label(WARNING, RichText::new(match t("ko", "en") {
                "en" => format!("Doubtful: only about {count} were traded lately."),
                _ => format!("믿기 어려운 시세입니다. 최근 거래된 것이 약 {count}개뿐입니다."),
            }).small());
        }
    });
}

/// Which currency the offers are in. Each is a search of its own, so only the first comes by itself.
/// Returns true when another one was picked.
fn ways_row(ui: &mut Ui, view: &mut View, icons: &Icons) -> bool {
    let Some(coin) = view.prices.coin.as_ref() else { return false };
    let shown = match &view.search {
        Search::Offers { offers, .. } => view.pay.or(offers.first().and_then(|offer| {
            quotes::paid_in(coin).into_iter().find(|way| *way == offer.have_currency)
        })).or(quotes::likely_paid_in(coin).first().copied()),
        Search::Running(_) if view.pay.is_some() => view.pay,
        _ => return false,
    };
    let ways = quotes::paid_in(coin);
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.label(muted(t("거래소 매물", "Offers for")).small());
        for way in ways {
            let name = match way {
                "chaos" => t("카오스", "Chaos"),
                "divine" => t("신성한", "Divine"),
                _ => t("엑잘", "Exalted"),
            };
            coin_icon(ui, way, 17.0, icons);
            if ui.selectable_label(shown == Some(way), name).clicked() && shown != Some(way) {
                picked = Some(way);
            }
            ui.add_space(6.0);
        }
    });
    if picked.is_some() {
        view.pay = picked;
    }
    picked.is_some()
}

/// What other sites say about the price, before anything is searched.
pub(super) fn quote_row(ui: &mut Ui, view: &View, icons: &Icons) {
    let prices = &view.prices;
    if let Some(coin) = &prices.coin {
        return coin_row(ui, coin, icons);
    }
    if prices.quote.is_none() && prices.related.is_empty() && view.prediction.is_none() {
        return;
    }
    let worth = |ui: &mut Ui, size: f32, chaos: f64| {
        let (amount, currency) = quotes::in_best_currency(chaos, prices.divine);
        price(ui, size, amount, currency, icons);
    };
    ui.horizontal(|ui| {
        ui.set_min_height(26.0);
        if let Some(quote) = &prices.quote {
            ui.label(muted(t("시세", "worth")).small());
            worth(ui, 18.0, quote.chaos);
            last_week(ui, &quote.graph);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(quote) = &prices.quote
                && ui.button(muted("poe.ninja").small()).clicked()
            {
                platform::open_page(&quote.page);
            }
            if !prices.related.is_empty() {
                ui.menu_button(RichText::new(t("관련 아이템", "Related items")).small(), |ui| {
                    egui::Grid::new("related").num_columns(2).striped(true).show(ui, |ui| {
                        for related in &prices.related {
                            ui.label(RichText::new(&related.name).color(if related.own { CHOSEN } else { TEXT }));
                            ui.horizontal(|ui| match related.chaos {
                                Some(chaos) => worth(ui, 14.0, chaos),
                                None => _ = ui.label(muted("-")),
                            });
                            ui.end_row();
                        }
                    });
                });
            }
        });
    });
    match &view.prediction {
        Some(Ok(estimate)) => {
            let row = ui.horizontal(|ui| {
                ui.label(muted("poeprices.info").small());
                ui.label(RichText::new(format!("{} ~", short(estimate.min))).font(bold(16.0)));
                price(ui, 16.0, estimate.max, &estimate.currency, icons);
                ui.label(muted(format!("{} {}%", t("신뢰도", "confidence"), estimate.confidence)).small());
                if ui.button(muted(t("열기", "Open")).small()).clicked() {
                    platform::open_page(&estimate.page);
                }
            });
            row.response.on_hover_ui(|ui| {
                for (name, share) in &estimate.reasons {
                    ui.label(format!("{:+.0}%  {name}", share * 100.0));
                }
            });
        }
        Some(Err(error)) => _ = ui.label(muted(format!("poeprices.info: {error}")).small()),
        None => {}
    }
}

/// How many listings there are. The site stops counting at 10000.
fn found(total: u64) -> String {
    let number = if total >= 10_000 { "10,000+".into() } else { total.to_string() };
    if t("ko", "en") == "en" { format!("{number} found") } else { format!("{number}개") }
}

/// Which listings count. Lists everything with a mark at the chosen ones.
fn market_menu(ui: &mut Ui, filters: &mut Filters) {
    let market = filters.market;
    // Short, because the number of results is beside it. The menu has the whole names.
    let mut parts = vec![match market.status {
        Status::Any => t("오프라인 포함", "Offline too"),
        Status::Available => t("직접 거래 포함", "In person too"),
        Status::Merchant => t("즉시", "Instant"),
    }];
    parts.extend(market.listed.map(|listed| match listed {
        "1day" => t("1일", "1 day"),
        "3days" => t("3일", "3 days"),
        "1week" => t("1주", "1 week"),
        "2weeks" => t("2주", "2 weeks"),
        "1month" => t("1달", "1 month"),
        _ => t("2달", "2 months"),
    }));
    parts.extend(market.currency.map(|currency| match currency {
        "chaos" => t("카오스", "Chaos"),
        "divine" => t("신성한", "Divine"),
        "exalted" => t("엑잘", "Exalted"),
        "chaos_divine" => t("카오스+신성한", "Chaos+divine"),
        _ => t("엑잘+신성한", "Exalted+divine"),
    }));
    let times = times();
    let currencies = currencies(filters.game);
    let usual = Market { status: Market::STATUS, listed: Market::LISTED, currency: None };
    let color = if market == usual { MUTED } else { WARNING };
    ui.menu_button(RichText::new(format!("{} ▼", parts.join(" · "))).color(color).small(), |ui| {
        ui.set_min_width(190.0);
        for (status, name) in [
            (Status::Merchant, t("즉시 구매만", "Instant buyout only")),
            (Status::Available, t("직접 거래도", "Trades in person too")),
            (Status::Any, t("오프라인 판매자도", "Offline sellers too")),
        ] {
            if ui.selectable_label(market.status == status, name).clicked() {
                filters.market.status = status;
                // Without a limit most offline listings are forgotten ones.
                filters.market.listed = if status == Status::Any { Some("2months") } else { Market::LISTED };
            }
        }
        ui.separator();
        for (id, name) in times {
            if ui.selectable_label(market.listed == id, name).clicked() {
                filters.market.listed = id;
            }
        }
        ui.separator();
        for (id, name) in currencies {
            if ui.selectable_label(market.currency == id, name).clicked() {
                filters.market.currency = id;
                let game = filters.game.label();
                settings::change(|settings| match id {
                    Some(id) => _ = settings.currencies.insert(game.into(), id.into()),
                    None => _ = settings.currencies.remove(game),
                });
            }
        }
    });
}

fn progress(elapsed: Duration, usual: Option<Duration>) -> String {
    let mut text = format!("{} {:.1}{}", t("검색 중…", "Searching…"), elapsed.as_secs_f32(), t("초", " s"));
    if let Some(usual) = usual {
        text += &format!(" ({} {:.1}{})", t("보통", "usually"), usual.as_secs_f32(), t("초", " s"));
    }
    text
}

fn countdown(left: Duration, again: bool) -> String {
    let seconds = left.as_secs_f32().ceil();
    match (t("ko", "en"), again) {
        ("en", true) => format!("Request limit of the trade site reached. Searches again in {seconds} s."),
        ("en", false) => format!("Request limit of the trade site reached. You can search again in {seconds} s."),
        (_, true) => format!("거래소 요청 한도에 도달했습니다. {seconds}초 뒤에 자동으로 다시 검색합니다."),
        (_, false) => format!("거래소 요청 한도에 도달했습니다. {seconds}초 뒤에 다시 검색할 수 있습니다."),
    }
}

/// Returns whether the user asks for a search on the exchange (true) or in the item listings (false).
pub(super) fn results(ui: &mut Ui, view: &mut View, icons: &Icons) -> Option<bool> {
    let exchange = ways_row(ui, view, icons);
    if found_things(ui, view, icons) { Some(false) } else { exchange.then_some(true) }
}

/// Returns true when the user asks for the item listings instead.
fn found_things(ui: &mut Ui, view: &mut View, icons: &Icons) -> bool {
    match &view.search {
        Search::Idle => {
            if view.filters.as_ref().is_some_and(|filters| !filters.auto_search()) {
                ui.label(muted(t("비교할 조건을 고르고 검색을 누르세요.", "Choose what to compare, then press Search.")));
            }
        }
        Search::Running(since) => {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            ui.label(muted(progress(since.elapsed(), view.usual)));
        }
        Search::Limited { until, again } => {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                ui.label(muted(t("이제 다시 검색할 수 있습니다.", "You can search again now.")));
            } else {
                // Again when the number changes.
                ui.ctx().request_repaint_after(Duration::from_nanos(left.subsec_nanos().max(1_000_000).into()));
                ui.colored_label(WARNING, countdown(left, again.is_some()));
            }
        }
        Search::Failed(error) => {
            ui.colored_label(ERROR, error);
        }
        Search::Login { page } => {
            ui.label(t("재화 교환 매물을 보려면 거래소 로그인이 필요합니다.", "The offers for currency need a login on the trade site."));
            ui.label(muted(t(
                "로그인한 뒤 다시 가격을 확인하세요. 일반 검색은 로그인 없이 되지만 실제 시세와 많이 다를 수 있습니다.",
                "Log in, then check the price again. The listings need no login, but their prices may be far off.",
            )));
            if login::window() == login::Window::Failed {
                ui.colored_label(ERROR, login::failed());
            }
            return ui
                .horizontal(|ui| {
                    if ui.button(t("로그인", "Log in")).clicked() {
                        login::open(settings::with(|settings| settings.host()));
                        platform::hide_overlay();
                    }
                    if ui.button(t("브라우저에서 교환 보기", "Open the exchange")).clicked() {
                        platform::open_page(page);
                    }
                    ui.button(t("일반 검색으로 찾기", "Search the listings instead")).clicked()
                })
                .inner;
        }
        Search::Offers { offers, hidden } if offers.is_empty() => {
            match hidden.nearest {
                None => _ = ui.label(muted(t("교환소에 매물이 없습니다.", "The exchange has no offers."))),
                Some(nearest) => {
                    ui.colored_label(WARNING, t("믿을 만한 매물이 없습니다.", "None of the offers can be trusted."));
                    let (count, nearest) = (hidden.count, factor(nearest));
                    ui.label(muted(match t("ko", "en") {
                        "en" => format!("All {count} offers are far off the price. The nearest asks for {nearest} times as much."),
                        _ => format!("올라온 매물 {count}개가 모두 시세와 크게 다릅니다. 가장 가까운 것도 시세의 {nearest}배입니다."),
                    }));
                }
            }
            return ui.button(t("일반 검색으로 찾기", "Search the listings instead")).clicked();
        }
        Search::Offers { offers, hidden } => {
            scroll(ui, |ui| {
                let mut index = 0;
                for group in offers.chunk_by(|a, b| a.have_currency == b.have_currency) {
                    // The row above says it already.
                    if view.prices.coin.is_none() {
                        title(ui, &format!("{} {}", icons.name(&group[0].have_currency), t("교환", "offers")));
                    }
                    for offer in group {
                        offer_row(ui, index, offer, icons);
                        index += 1;
                    }
                }
                if hidden.count > 0 {
                    ui.add_space(6.0);
                    ui.label(muted(match t("ko", "en") {
                        "en" => format!("{} offers that are far off the price are left out.", hidden.count),
                        _ => format!("시세와 크게 다른 매물 {}개는 뺐습니다.", hidden.count),
                    }).small());
                }
            });
        }
        Search::Done { total: 0, .. } => {
            ui.label(muted(t("조건에 맞는 매물이 없습니다.", "Nothing matches these conditions.")));
            if let Some(filters) = view.filters.as_mut().filter(|filters| filters.market.narrow())
                && ui.button(t("직접 거래와 오래된 매물까지 찾기", "Include trades in person and older listings")).clicked()
            {
                filters.market.widen();
                return true;
            }
        }
        Search::Done { listings, .. } => {
            let groups = grouped(listings);
            summary(ui, &groups, &view.values, icons);
            let by_level = |row: &PropertyRow| row.property == Property::ItemLevel;
            let (level, seller) = (view.filters.as_ref().is_some_and(|filters| filters.properties.iter().any(by_level)), settings::with(|settings| settings.show_seller));
            let odd = |(listing, _): &(&Listing, usize)| listing.price.as_ref().is_some_and(|price| view.values.common_price(price).is_some());
            let columns = Columns {
                // There is no room for all of them.
                value: !(level && seller) && groups.iter().any(odd),
                stock: listings.iter().any(|listing| listing.stack > 1),
                level,
                seller,
            };
            table_head(ui, columns);
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs() as i64);
            scroll(ui, |ui| {
                for (index, (listing, count)) in groups.into_iter().enumerate() {
                    listing_row(ui, index, listing, count, columns, &view.values, icons, now);
                }
            });
        }
    }
    false
}

fn scroll(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical().id_salt("results").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        add(ui);
    });
}

fn offer_row(ui: &mut Ui, index: usize, offer: &Offer, icons: &Icons) {
    let left = Layout::left_to_right(Align::Center);
    striped(ui, index, |ui| {
        cell(ui, 110.0, left, |ui| price(ui, 15.0, offer.have_amount / offer.want_amount, &offer.have_currency, icons));
        cell(ui, 90.0, left, |ui| {
            let ratio = format!("{} : {}", short(offer.have_amount), short(offer.want_amount));
            ui.add(egui::Label::new(muted(ratio)).truncate());
        });
        cell(ui, 90.0, left, |ui| {
            ui.add(egui::Label::new(format!("{} {}", t("재고", "stock"), offer.stock)).truncate());
        });
        if settings::with(|settings| settings.show_seller) {
            cell(ui, ui.available_width(), left, |ui| {
                ui.add(egui::Label::new(muted(&offer.account).small()).truncate());
            });
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn listing_row(
    ui: &mut Ui,
    index: usize,
    listing: &Listing,
    count: usize,
    columns: Columns,
    values: &Values,
    icons: &Icons,
    now: i64,
) {
    let left = Layout::left_to_right(Align::Center);
    let row = striped(ui, index, |ui| {
        cell(ui, PRICE_WIDTH, left, |ui| {
            match &listing.price {
                None => _ = ui.label(muted(t("가격 없음", "no price"))),
                Some(listed) => price(ui, 15.0, listed.amount, &listed.currency, icons),
            }
            if count > 1 {
                let text = RichText::new(format!("×{count}")).small().color(BAR);
                Frame::new().fill(MUTED).corner_radius(3).inner_margin(Margin::symmetric(4, 0)).show(ui, |ui| ui.label(text));
            }
            if listing.instant_buyout {
                ui.label(RichText::new(t("즉시", "buy")).small().color(INSTANT));
            }
        });
        if columns.value {
            cell(ui, VALUE_WIDTH, left, |ui| {
                if let Some((amount, currency)) = listing.price.as_ref().and_then(|price| values.common_price(price)) {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(RichText::new(rough(amount)).color(TEXT));
                    coin_icon(ui, currency, 17.0, icons);
                }
            });
        }
        if columns.stock {
            cell(ui, STOCK_WIDTH, left, |ui| _ = ui.label(listing.stack.to_string()));
        }
        if columns.level {
            cell(ui, LEVEL_WIDTH, left, |ui| {
                _ = ui.label(listing.item_level.filter(|level| *level > 0).map(|level| level.to_string()).unwrap_or_default());
            });
        }
        cell(ui, AGE_WIDTH, left, |ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.0, if listing.online.is_some() { INSTANT } else { CORRUPTED });
            ui.label(RichText::new(ago(&listing.indexed, now).unwrap_or_default()).small());
        });
        if columns.seller {
            cell(ui, ui.available_width(), left, |ui| {
                ui.add(egui::Label::new(RichText::new(&listing.account).small()).truncate());
            });
        }
    });
    if !listing.mods.is_empty() {
        row.on_hover_ui(|ui| {
            for name in [&listing.name, &listing.type_line].into_iter().flatten().filter(|name| !name.is_empty()) {
                ui.label(RichText::new(name).font(bold(14.0)));
            }
            if let Some(level) = listing.item_level.filter(|level| *level > 0) {
                ui.label(muted(format!("{} {level}", t("아이템 레벨", "Item level"))));
            }
            for line in &listing.mods {
                ui.label(line);
            }
        });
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
    Some(since((now - then) / 60))
}

fn since(minutes: i64) -> String {
    match minutes {
        ..1 => t("방금 전", "now").into(),
        1..60 => format!("{minutes}{}", t("분 전", "m ago")),
        60..1440 => format!("{}{}", minutes / 60, t("시간 전", "h ago")),
        _ => format!("{}{}", minutes / 1440, t("일 전", "d ago")),
    }
}

/// Search button, number of results and the link to the site. Returns true when a search was asked for.
pub(super) fn search_row(ui: &mut Ui, filters: &mut Filters, search: &Search, fields: &mut Fields) -> bool {
    let ready = filters.can_search() && !matches!(search, Search::Running(_));
    ui.horizontal(|ui| {
        let button = egui::Button::new(t("검색", "Search")).min_size(vec2(80.0, 28.0));
        let clicked = ui.add_enabled(ready, button).clicked();
        market_menu(ui, filters);
        if let Search::Done { total, page, .. } = search {
            ui.label(muted(found(*total)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(t("거래소", "Trade site")).clicked() {
                    platform::open_page(page);
                }
            });
        }
        let submitted = std::mem::take(&mut fields.submit);
        ready && (clicked || submitted)
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lowest_price_is_the_cheapest() {
        let listing = |amount, currency: &str| Listing {
            price: Some(Price { amount, currency: currency.into() }),
            account: String::new(),
            indexed: String::new(),
            item_level: None,
            stack: 1,
            name: None,
            type_line: None,
            mods: vec![],
            online: None,
            instant_buyout: true,
        };
        // In the order of the site.
        let listings = [listing(3.0, "chance"), listing(41.0, "exalted"), listing(2.0, "chaos"), listing(1.0, "divine")];
        let groups: Vec<_> = listings.iter().map(|listing| (listing, 1)).collect();
        let order = |values: &Values| by_value(&groups, values).into_iter().map(|price| price.currency.as_str()).collect::<Vec<_>>();
        let known = [("divine", 1.0), ("exalted", 1.0 / 333.7), ("chaos", 1.0 / 18.66), ("chance", 0.086)];
        assert_eq!(order(&Values::of(true, &known)), ["chaos", "exalted", "chance", "divine"]);
        assert_eq!(order(&Values::of(true, &known[..3])), ["chance", "exalted", "chaos", "divine"]);
        assert_eq!([0.123456, 1.72, 9.96, 86.1, 1234.5].map(rough), ["0.12", "1.7", "10", "86", "1234"]);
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
}
