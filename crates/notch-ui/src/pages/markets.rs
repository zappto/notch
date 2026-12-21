use notch_core::datetime::{civil_from_days, MONTH_SHORT};
use notch_core::geom::{palette, Color, Point, Rect};
use notch_core::markets::{
    fmt_big, fmt_cap, fmt_change, fmt_pct, fmt_price, kind_for, trend_of, AssetKind, Board,
    Category, History, MarketStore, Quote, Range, SearchHit, Trend, INDEX,
};

use crate::canvas::{Align, Canvas, Seg, TextStyle, Weight};
use crate::pages::content_rect;
use crate::text_field::TextField;

pub const H: f32 = 376.0;
const STRIP_H: f32 = 28.0;
const GAP: f32 = 12.0;
pub const WORKSPACE_H: f32 = H - STRIP_H - GAP;
pub const ROW_H: f32 = 48.0;
pub const ADD_H: f32 = 48.0;
const COL_GAP: f32 = 24.0;
const LIST_MIN: f32 = 232.0;
const LIST_MAX: f32 = 276.0;
const LIST_RATIO: f32 = 0.43;
const PILL_W: f32 = 68.0;
const PILL_H: f32 = 20.0;
const SPARK_W: f32 = 44.0;
const EDIT_W: f32 = 26.0;
const FIELD_H: f32 = 36.0;
const RESULT_H: f32 = 38.0;
const RESULTS: usize = 5;
const CAT_W: f32 = 82.0;
const CAT_H: f32 = 28.0;
const CAT_GAP: f32 = 4.0;
const RANGE_W: f32 = 34.0;
const RANGE_H: f32 = 24.0;
const RANGE_GAP: f32 = 2.0;
const PRICE_Y: f32 = 30.0;
const CHART_Y: f32 = 72.0;
const CHART_H: f32 = 138.0;
const AXIS_Y: f32 = 214.0;
const AXIS_H: f32 = 16.0;
const STATS_Y: f32 = 242.0;
const STAT_H: f32 = 38.0;
const STAT_GAP: f32 = 12.0;
const ROW_PAD: f32 = 12.0;
const PRICE_W: f32 = 76.0;

pub struct View<'a> {
    pub category: Category,
    pub store: &'a MarketStore,
    pub board: Option<&'a Board>,
    pub chart: Option<&'a History>,
    pub adding: bool,
    pub editing: bool,
    pub query: &'a TextField,
    pub results: &'a [SearchHit],
    pub hover: Option<&'a str>,
    pub drag: Option<(&'a str, f32)>,
    pub scroll: f32,
    pub now: i64,
    pub status: String,
    pub error: Option<String>,
    pub scrub: Option<(i64, f64)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hit {
    Category(Category),
    Row(String),
    Cycle(String),
    Range(Range),
    Add,
    AddResult(usize),
    Edit,
    Delete(String),
    Drag(String),
    Scrub(u64),
    CloseSearch,
}

pub struct Layout {
    pub area: Rect,
    pub categories: [(Category, Rect); 3],
    pub category_track: Rect,
    pub workspace: Rect,
    pub list: Rect,
    pub detail: Rect,
    pub rows: Vec<(String, Rect)>,
    pub pills: Vec<(String, Rect)>,
    pub add: Rect,
    pub edit: Rect,
    pub search: Option<Rect>,
    pub results: Vec<Rect>,
    pub ranges: [(Range, Rect); 4],
    pub chart: Rect,
    pub axis: Rect,
    pub stats: Rect,
}

fn ordered(category: Category, store: &MarketStore) -> Vec<String> {
    let mut codes = Vec::new();
    if category == Category::Stocks {
        codes.push(INDEX.to_string());
    }
    codes.extend(store.list(category).codes.iter().cloned());
    codes
}

fn categories_rects(area: Rect) -> [(Category, Rect); 3] {
    let mut out = [(Category::Stocks, Rect::new(0.0, 0.0, 0.0, 0.0)); 3];
    for (i, cat) in Category::ALL.into_iter().enumerate() {
        out[i] = (
            cat,
            Rect::new(area.x + i as f32 * (CAT_W + CAT_GAP), area.y, CAT_W, CAT_H),
        );
    }
    out
}

fn row_delete_rect(row: Rect) -> Rect {
    Rect::new(row.x + ROW_PAD, row.center().y - 11.0, 22.0, 22.0)
}

fn row_handle_rect(row: Rect) -> Rect {
    Rect::new(row.right() - 30.0, row.center().y - 10.0, 22.0, 20.0)
}

fn row_pill_rect(row: Rect) -> Rect {
    Rect::new(
        row.right() - ROW_PAD - PILL_W,
        row.bottom() - 5.0 - PILL_H,
        PILL_W,
        PILL_H,
    )
}

pub fn layout(body: Rect, view: &View<'_>) -> Layout {
    let area = content_rect(body);
    let categories = categories_rects(area);
    let category_track = Rect::new(
        area.x,
        area.y,
        Category::ALL.len() as f32 * CAT_W + (Category::ALL.len() - 1) as f32 * CAT_GAP,
        CAT_H,
    );
    let workspace = Rect::new(
        area.x,
        area.y + STRIP_H + GAP,
        area.w,
        (area.h - STRIP_H - GAP).max(0.0),
    );
    let list_w = (workspace.w * LIST_RATIO).clamp(LIST_MIN, LIST_MAX).round();
    let list = Rect::new(workspace.x, workspace.y, list_w, workspace.h);
    let detail = Rect::new(
        list.right() + COL_GAP,
        workspace.y,
        (workspace.w - list_w - COL_GAP).max(0.0),
        workspace.h,
    );
    let codes = ordered(view.category, view.store);
    let rows: Vec<(String, Rect)> = codes
        .iter()
        .enumerate()
        .map(|(i, code)| {
            let y = list.y + i as f32 * ROW_H - view.scroll;
            (code.clone(), Rect::new(list.x, y, list.w, ROW_H))
        })
        .collect();
    let pills = rows
        .iter()
        .map(|(code, r)| (code.clone(), row_pill_rect(*r)))
        .collect();
    let add_y = list.y + codes.len() as f32 * ROW_H - view.scroll;
    let add = Rect::new(list.x, add_y, list.w, ADD_H);
    let edit = Rect::new(add.right() - 8.0 - 58.0, add.y + 2.0, 58.0, 24.0);
    let search = view
        .adding
        .then(|| Rect::new(list.right() - 70.0, list.y, 70.0, FIELD_H));
    let results = if view.adding {
        let top = list.y + FIELD_H + 12.0;
        view.results
            .iter()
            .take(RESULTS)
            .enumerate()
            .map(|(i, _)| Rect::new(list.x, top + i as f32 * RESULT_H, list.w, RESULT_H))
            .collect()
    } else {
        Vec::new()
    };
    let mut ranges = [(Range::Day, Rect::new(0.0, 0.0, 0.0, 0.0)); 4];
    let total = 4.0 * RANGE_W + 3.0 * RANGE_GAP;
    let rx = detail.right() - total;
    for (i, range) in Range::ALL.into_iter().enumerate() {
        ranges[i] = (
            range,
            Rect::new(
                rx + i as f32 * (RANGE_W + RANGE_GAP),
                detail.y,
                RANGE_W,
                RANGE_H,
            ),
        );
    }
    let chart = Rect::new(detail.x, detail.y + CHART_Y, detail.w, CHART_H);
    let axis = Rect::new(detail.x, detail.y + AXIS_Y, detail.w, AXIS_H);
    let stats = Rect::new(detail.x, detail.y + STATS_Y, detail.w, 2.0 * STAT_H);
    Layout {
        area,
        categories,
        category_track,
        workspace,
        list,
        detail,
        rows,
        pills,
        add,
        edit,
        search,
        results,
        ranges,
        chart,
        axis,
        stats,
    }
}

fn list_at(l: &Layout, at: Point) -> bool {
    at.y >= l.list.y && at.y <= l.list.bottom() && at.x >= l.list.x && at.x <= l.list.right()
}

pub fn hit(body: Rect, view: &View<'_>, at: Point) -> Option<Hit> {
    let l = layout(body, view);
    for (cat, r) in l.categories {
        if r.contains(at) {
            return Some(Hit::Category(cat));
        }
    }
    if view.adding {
        if !list_at(&l, at) {
            return None;
        }
        if let Some(r) = l.search {
            if r.contains(at) {
                return Some(Hit::CloseSearch);
            }
        }
        for (i, r) in l.results.iter().enumerate() {
            if r.contains(at) {
                return Some(Hit::AddResult(i));
            }
        }
        return None;
    }
    if list_at(&l, at) {
        for (code, row) in &l.rows {
            if !row.contains(at) {
                continue;
            }
            if view.editing {
                if row_delete_rect(*row).contains(at) {
                    return Some(Hit::Delete(code.clone()));
                }
                return Some(Hit::Drag(code.clone()));
            }
            if row_pill_rect(*row).contains(at) {
                return Some(Hit::Cycle(code.clone()));
            }
            return Some(Hit::Row(code.clone()));
        }
        if l.edit.contains(at) {
            return Some(Hit::Edit);
        }
        if l.add.contains(at) {
            return Some(Hit::Add);
        }
    }
    for (range, r) in l.ranges {
        if r.contains(at) {
            return Some(Hit::Range(range));
        }
    }
    if l.chart.contains(at) {
        let f = ((at.x - l.chart.x) / l.chart.w.max(1.0)).clamp(0.0, 1.0);
        return Some(Hit::Scrub((f * 1000.0).round() as u64));
    }
    None
}

fn trend_color(t: Trend) -> Color {
    match t {
        Trend::Up => palette::GREEN,
        Trend::Down => palette::RED,
        Trend::Flat => Color::rgba(255, 255, 255, 120),
    }
}

fn add_label(category: Category) -> &'static str {
    match category {
        Category::Stocks => "Add a stock",
        Category::Currency => "Add a currency",
        Category::Crypto => "Add a coin",
    }
}

fn search_placeholder(category: Category) -> &'static str {
    match category {
        Category::Stocks => "Code or name, like BBCA",
        Category::Currency => "Pair, like USD/IDR",
        Category::Crypto => "Coin, like BTC/USD",
    }
}

pub fn draw(c: &mut impl Canvas, body: Rect, view: &View<'_>) {
    let l = layout(body, view);
    c.fill_rrect(
        l.category_track,
        CAT_H / 2.0,
        Color::rgba(255, 255, 255, 10),
    );
    for (cat, r) in l.categories {
        let on = cat == view.category;
        if on {
            c.fill_rrect(
                Rect::new(r.x + 2.0, r.y + 2.0, r.w - 4.0, r.h - 4.0),
                (CAT_H - 4.0) / 2.0,
                palette::SURFACE_HOVER,
            );
        }
        c.text_centered(
            cat.title(),
            r,
            &TextStyle::footnote()
                .weight(if on { Weight::Semibold } else { Weight::Medium })
                .align(Align::Center)
                .color(if on { palette::TEXT } else { palette::TEXT_DIM }),
        );
    }
    if view.adding {
        draw_search(c, &l, view);
    } else {
        draw_list(c, &l, view);
    }
    draw_detail(c, &l, view);
}

fn draw_search(c: &mut impl Canvas, l: &Layout, view: &View<'_>) {
    let field = Rect::new(l.list.x, l.list.y, (l.list.w - 78.0).max(0.0), FIELD_H);
    c.fill_rrect(field, 10.0, palette::SURFACE);
    let style = TextStyle::body().color(if view.query.is_empty() {
        palette::TEXT_FAINT
    } else {
        palette::TEXT
    });
    if view.query.is_empty() {
        c.text(
            search_placeholder(view.category),
            Rect::new(field.x + 12.0, field.y, (field.w - 20.0).max(0.0), field.h),
            &TextStyle::body().color(palette::TEXT_FAINT),
        );
    } else {
        let (_, visible, _) = view.query.visible_composed(40);
        c.text(
            &visible,
            Rect::new(field.x + 12.0, field.y, (field.w - 20.0).max(0.0), field.h),
            &style,
        );
    }
    if let Some(cancel) = l.search {
        c.fill_rrect(cancel, 10.0, palette::SURFACE_HOVER);
        c.text_centered(
            "Cancel",
            cancel,
            &TextStyle::footnote()
                .weight(Weight::Medium)
                .align(Align::Center)
                .color(palette::TEXT),
        );
    }
    let top = l.list.y + FIELD_H + 12.0;
    c.clip(l.list);
    if view.results.is_empty() {
        let hint = if view.query.is_empty() {
            "Type a code or a name".to_string()
        } else {
            "No match — press Enter to add the code".to_string()
        };
        c.text(
            &hint,
            Rect::new(l.list.x + 4.0, top + 2.0, (l.list.w - 8.0).max(0.0), 20.0),
            &TextStyle::footnote().color(palette::TEXT_DIM),
        );
        c.unclip();
        return;
    }
    for (i, hit) in view.results.iter().take(RESULTS).enumerate() {
        let r = Rect::new(l.list.x, top + i as f32 * RESULT_H, l.list.w, RESULT_H);
        if i == 0 {
            c.fill_rrect(r.inset_xy(0.0, 1.0), 9.0, Color::rgba(255, 255, 255, 24));
        }
        let code_st = TextStyle::body().weight(Weight::Semibold);
        let cw = c.measure(&hit.code, &code_st, 100.0).0.ceil().max(40.0);
        c.text(
            &hit.code,
            Rect::new(r.x + ROW_PAD, r.y, cw + 2.0, r.h),
            &code_st,
        );
        c.text(
            &hit.name,
            Rect::new(
                r.x + ROW_PAD + cw + 12.0,
                r.y,
                (r.w - ROW_PAD * 2.0 - cw - 12.0).max(0.0),
                r.h,
            ),
            &TextStyle::footnote().color(palette::TEXT_DIM),
        );
    }
    c.unclip();
}

fn value_bounds(points: &[(i64, f64)], extra: Option<f64>) -> (f64, f64) {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for &(_, v) in points {
        if v.is_finite() {
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    if let Some(v) = extra.filter(|v| v.is_finite()) {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    if !lo.is_finite() || !hi.is_finite() {
        return (0.0, 1.0);
    }
    if (hi - lo).abs() < f64::EPSILON {
        let pad = hi.abs().max(1.0) * 0.01;
        lo -= pad;
        hi += pad;
    }
    (lo, hi)
}

fn dotted(c: &mut impl Canvas, x0: f32, x1: f32, y: f32, color: Color) {
    let mut segs = Vec::new();
    let mut x = x0 + 0.5;
    while x + 1.5 < x1 {
        segs.push(Seg::MoveTo(Point::new(x, y)));
        segs.push(Seg::LineTo(Point::new(x + 1.5, y)));
        x += 6.0;
    }
    if !segs.is_empty() {
        c.path(&segs, None, Some((color, 1.0)));
    }
}

fn draw_spark(c: &mut impl Canvas, r: Rect, q: &Quote) {
    let values: Vec<(i64, f64)> = q
        .spark
        .iter()
        .copied()
        .filter(|(_, v)| v.is_finite())
        .collect();
    if values.len() < 2 {
        return;
    }
    let (lo, hi) = value_bounds(&values, Some(q.prev));
    let span = (hi - lo).max(1e-12);
    let col = trend_color(q.trend());
    let n = (values.len() - 1) as f32;
    let point = |i: usize, v: f64| {
        Point::new(
            r.x + i as f32 / n * r.w,
            r.bottom() - ((v - lo) / span) as f32 * r.h,
        )
    };
    let base_y = (r.bottom() - ((q.prev - lo) / span) as f32 * r.h).round() + 0.5;
    if base_y >= r.y && base_y <= r.bottom() {
        dotted(c, r.x, r.right(), base_y, Color::rgba(255, 255, 255, 52));
    }
    let line: Vec<Seg> = values
        .iter()
        .enumerate()
        .map(|(i, (_, v))| {
            let p = point(i, *v);
            if i == 0 {
                Seg::MoveTo(p)
            } else {
                Seg::LineTo(p)
            }
        })
        .collect();
    let mut area = line.clone();
    area.push(Seg::LineTo(Point::new(r.right(), r.bottom())));
    area.push(Seg::LineTo(Point::new(r.x, r.bottom())));
    area.push(Seg::Close);
    c.path(&area, Some(col.with_alpha(26)), None);
    c.path(&line, None, Some((col, 1.4)));
}

fn draw_row_handle(c: &mut impl Canvas, row: Rect) {
    let h = row_handle_rect(row);
    let x0 = h.right() - 16.0;
    let x1 = h.right() - 2.0;
    for j in 0..3 {
        let y = (h.center().y - 5.0 + j as f32 * 5.0).round() + 0.5;
        c.line(
            Point::new(x0, y),
            Point::new(x1, y),
            palette::TEXT_FAINT,
            1.4,
        );
    }
}

fn draw_list(c: &mut impl Canvas, l: &Layout, view: &View<'_>) {
    c.clip(l.list);
    for (code, row) in &l.rows {
        if row.bottom() < l.list.y || row.y > l.list.bottom() {
            continue;
        }
        let list = view.store.list(view.category);
        let picked = list.pick == *code;
        let hovered = view.hover == Some(code.as_str()) && !picked && !view.editing;
        if picked || hovered {
            c.fill_rrect(
                Rect::new(row.x, row.y + 2.0, row.w, row.h - 4.0),
                10.0,
                if picked {
                    Color::rgba(255, 255, 255, 30)
                } else {
                    Color::rgba(255, 255, 255, 16)
                },
            );
        }
        if view.editing && code != INDEX {
            let del = row_delete_rect(*row);
            c.fill_circle(del.center(), 9.0, palette::RED);
            c.line(
                Point::new(del.center().x - 3.5, del.center().y),
                Point::new(del.center().x + 3.5, del.center().y),
                Color::rgba(255, 255, 255, 235),
                1.6,
            );
            draw_row_handle(c, *row);
        }
        let q = view.board.and_then(|b| b.quote(code));
        let name = q
            .map(|q| q.name.clone())
            .filter(|n| !n.is_empty() && n != code)
            .unwrap_or_else(|| match code.as_str() {
                INDEX => "IDX Composite".into(),
                _ if view.category == Category::Currency => "Exchange rate".into(),
                _ if view.category == Category::Crypto => "Crypto".into(),
                _ => String::new(),
            });
        let x0 = row.x + ROW_PAD + if view.editing { EDIT_W } else { 0.0 };
        let price_x = row.right() - ROW_PAD - PRICE_W;
        let spark = Rect::new(
            price_x - 8.0 - SPARK_W,
            row.center().y - 11.0,
            SPARK_W,
            22.0,
        );
        let text_end = if view.editing {
            row.right() - ROW_PAD - if code == INDEX { 0.0 } else { 26.0 }
        } else {
            spark.x - 8.0
        };
        let text_w = (text_end - x0).max(0.0);
        c.text(
            code,
            Rect::new(x0, row.y + 7.0, text_w, 18.0),
            &TextStyle::body().weight(Weight::Semibold),
        );
        c.text(
            &name,
            Rect::new(x0, row.y + 24.0, text_w, 16.0),
            &TextStyle::footnote().color(palette::TEXT_DIM),
        );
        if !view.editing {
            if let Some(q) = q {
                draw_spark(c, spark, q);
                let kind = q.kind;
                c.text(
                    &fmt_price(q.price, kind),
                    Rect::new(price_x, row.y + 4.0, PRICE_W, 18.0),
                    &TextStyle::body()
                        .weight(Weight::Semibold)
                        .tabular(true)
                        .align(Align::Right),
                );
                let pill = row_pill_rect(*row);
                let col = trend_color(q.trend());
                c.fill_rrect(pill, PILL_H / 2.0, col.with_alpha(48));
                c.text_centered(
                    &q.pill(list.show),
                    pill,
                    &TextStyle::footnote()
                        .weight(Weight::Medium)
                        .tabular(true)
                        .align(Align::Center)
                        .color(col),
                );
            } else {
                c.text(
                    "…",
                    Rect::new(price_x, row.y + 4.0, PRICE_W, 18.0),
                    &TextStyle::body()
                        .align(Align::Right)
                        .color(palette::TEXT_FAINT),
                );
            }
        }
    }
    let add = l.add;
    let list = view.store.list(view.category);
    let full = list.full();
    c.text(
        if full {
            "List full (10)"
        } else {
            add_label(view.category)
        },
        Rect::new(add.x + ROW_PAD, add.y + 4.0, (add.w - 90.0).max(0.0), 22.0),
        &TextStyle::footnote().weight(Weight::Medium).color(if full {
            palette::TEXT_FAINT
        } else {
            palette::TEXT
        }),
    );
    c.fill_rrect(l.edit, 8.0, palette::SURFACE);
    c.text_centered(
        if view.editing { "Done" } else { "Edit" },
        l.edit,
        &TextStyle::footnote()
            .weight(Weight::Medium)
            .align(Align::Center)
            .color(palette::TEXT),
    );
    c.text(
        "Prices from Yahoo Finance (delayed)",
        Rect::new(
            add.x + ROW_PAD,
            add.y + 28.0,
            (add.w - ROW_PAD * 2.0).max(0.0),
            14.0,
        ),
        &TextStyle::caption().color(palette::TEXT_FAINT),
    );
    c.unclip();
}

fn fmt_tick(ts: i64, kind: AssetKind) -> String {
    let local = if matches!(kind, AssetKind::Stock | AssetKind::Index) {
        ts + 7 * 3600
    } else {
        ts
    };
    let s = local.rem_euclid(86_400);
    format!("{:02}:{:02}", s / 3600, s % 3600 / 60)
}

fn date_parts(ts: i64, kind: AssetKind) -> (i32, u8, u8) {
    let local = if matches!(kind, AssetKind::Stock | AssetKind::Index) {
        ts + 7 * 3600
    } else {
        ts
    };
    civil_from_days(local.div_euclid(86_400))
}

fn tick_label(ts: i64, kind: AssetKind, range: Range, with_year: bool) -> String {
    if range == Range::Day {
        return fmt_tick(ts, kind);
    }
    let (year, month, day) = date_parts(ts, kind);
    let mon = MONTH_SHORT[(month.clamp(1, 12) - 1) as usize];
    if with_year {
        format!("{day} {mon} {year}")
    } else {
        format!("{day} {mon}")
    }
}

fn chart_points(view: &View<'_>, q: Option<&Quote>) -> Vec<(i64, f64)> {
    let range = view.store.list(view.category).range;
    if let Some(h) = view.chart {
        if !h.points.is_empty() {
            return h.points.clone();
        }
    }
    if range == Range::Day {
        return q.map(|q| q.spark.clone()).unwrap_or_default();
    }
    Vec::new()
}

fn draw_detail(c: &mut impl Canvas, l: &Layout, view: &View<'_>) {
    let list = view.store.list(view.category);
    let pick = list.pick.as_str();
    let range = list.range;
    if pick.is_empty() {
        c.text(
            "No assets yet",
            Rect::new(l.detail.x, l.detail.y + 12.0, l.detail.w, 24.0),
            &TextStyle::body().weight(Weight::Semibold),
        );
        c.text(
            "Add one from the list to see its chart.",
            Rect::new(l.detail.x, l.detail.y + 38.0, l.detail.w, 20.0),
            &TextStyle::footnote().color(palette::TEXT_DIM),
        );
        return;
    }
    let q = view.board.and_then(|b| b.quote(pick));
    let kind = q
        .map(|q| q.kind)
        .unwrap_or_else(|| kind_for(view.category, pick));
    let title_style = TextStyle::value();
    let title_w = c.measure(pick, &title_style, 200.0).0.ceil();
    let seg_x = l.ranges[0].1.x;
    c.text(
        pick,
        Rect::new(l.detail.x, l.detail.y, title_w + 2.0, RANGE_H),
        &title_style,
    );
    if let Some(q) = q {
        if q.name != pick {
            let nx = l.detail.x + title_w + 8.0;
            c.text(
                &q.name,
                Rect::new(
                    nx,
                    l.detail.y + 1.0,
                    (seg_x - 10.0 - nx).max(0.0),
                    RANGE_H - 2.0,
                ),
                &TextStyle::footnote().color(palette::TEXT_DIM),
            );
        }
    }
    for (rng, r) in l.ranges {
        let on = rng == range;
        if on {
            c.fill_rrect(
                Rect::new(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0),
                10.0,
                Color::rgba(255, 255, 255, 32),
            );
        }
        c.text_centered(
            rng.label(),
            r,
            &TextStyle::footnote()
                .weight(if on { Weight::Semibold } else { Weight::Medium })
                .align(Align::Center)
                .color(if on { palette::TEXT } else { palette::TEXT_DIM }),
        );
    }

    let points = chart_points(view, q);
    let day_base = if range == Range::Day {
        view.chart
            .and_then(|h| h.prev)
            .or_else(|| q.map(|q| q.prev))
    } else {
        None
    };
    let scrub_point = view.scrub.and_then(|(ts, _)| {
        points
            .iter()
            .copied()
            .min_by_key(|p| (p.0 - ts).unsigned_abs())
    });

    let mut price_text: Option<String> = None;
    let mut change_text: Option<String> = None;
    let mut change_col = palette::TEXT_DIM;
    let mut when_text: Option<String> = None;
    if let Some((ts, v)) = scrub_point {
        let base = if range == Range::Day {
            day_base.or_else(|| q.map(|q| q.prev))
        } else {
            points.first().map(|p| p.1)
        };
        price_text = Some(fmt_price(v, kind));
        if let Some(base) = base {
            let d = v - base;
            let pct = (base > 0.0).then(|| d / base * 100.0);
            change_text = Some(match pct {
                Some(p) => format!("{} ({})", fmt_change(d, kind), fmt_pct(p)),
                None => fmt_change(d, kind),
            });
            change_col = trend_color(trend_of(v, base));
        }
        when_text = Some(tick_label(ts, kind, range, false));
    } else if let Some(q) = q {
        price_text = Some(fmt_price(q.price, kind));
        change_text = Some(match q.change_pct() {
            Some(p) => format!("{} ({})", fmt_change(q.change(), kind), fmt_pct(p)),
            None => fmt_change(q.change(), kind),
        });
        change_col = trend_color(q.trend());
    }
    let price_y = l.detail.y + PRICE_Y;
    if let Some(price) = &price_text {
        let price_st = TextStyle::new(28.0).weight(Weight::Semibold).tabular(true);
        let pw = c.measure(price, &price_st, 240.0).0.ceil();
        c.text(
            price,
            Rect::new(l.detail.x, price_y, pw + 2.0, 34.0),
            &price_st,
        );
        let mut x = l.detail.x + pw + 10.0;
        if let Some(change) = &change_text {
            let change_st = TextStyle::body()
                .weight(Weight::Semibold)
                .tabular(true)
                .color(change_col);
            let cw = c.measure(change, &change_st, 240.0).0.ceil();
            let room = (l.detail.right() - x).max(0.0);
            if room > 0.0 {
                c.text(
                    change,
                    Rect::new(x, price_y, cw.min(room) + 2.0, 34.0),
                    &change_st,
                );
                x += cw + 8.0;
            }
        }
        if let Some(when) = &when_text {
            let room = l.detail.right() - x;
            if room > 24.0 {
                c.text(
                    when,
                    Rect::new(x, price_y, room, 34.0),
                    &TextStyle::footnote().color(palette::TEXT_FAINT),
                );
            }
        }
    } else {
        let text = if view.error.is_some() {
            "Offline"
        } else {
            "Getting prices…"
        };
        c.text(
            text,
            Rect::new(l.detail.x, price_y, l.detail.w, 34.0),
            &TextStyle::body().color(palette::TEXT_DIM),
        );
    }

    let chart = l.chart;
    if points.len() >= 2 {
        let last = points.last().map(|p| p.1).unwrap_or(0.0);
        let first = points.first().map(|p| p.1).unwrap_or(last);
        let chart_base = if range == Range::Day {
            day_base.or(Some(first))
        } else {
            Some(first)
        };
        let chart_color = trend_color(chart_base.map(|b| trend_of(last, b)).unwrap_or(Trend::Flat));
        let bounds_extra = if range == Range::Day { day_base } else { None };
        let (mut lo, mut hi) = value_bounds(&points, bounds_extra);
        let pad = ((hi - lo).abs().max(hi.abs() * 0.0005).max(1e-9)) * 0.10;
        lo -= pad;
        hi += pad;
        let span = (hi - lo).max(1e-12);
        let t0 = points.first().map(|p| p.0).unwrap_or(0);
        let t1 = points.last().map(|p| p.0).unwrap_or(0);
        let n = (points.len() - 1) as f32;
        let x_at = |t: i64, i: usize| -> f32 {
            let f = if t1 > t0 {
                ((t - t0) as f64 / (t1 - t0) as f64) as f32
            } else {
                i as f32 / n
            };
            chart.x + f.clamp(0.0, 1.0) * chart.w
        };
        let y_at = |v: f64| -> f32 {
            chart.bottom() - (((v - lo) / span).clamp(0.0, 1.0) as f32) * chart.h
        };
        if range == Range::Day {
            if let Some(b) = day_base {
                if b.is_finite() && b >= lo && b <= hi {
                    dotted(
                        c,
                        chart.x,
                        chart.right(),
                        y_at(b).round() + 0.5,
                        Color::rgba(255, 255, 255, 68),
                    );
                }
            }
        }
        let pts: Vec<(f32, f32)> = points
            .iter()
            .enumerate()
            .map(|(i, (t, v))| (x_at(*t, i), y_at(*v)))
            .collect();
        let line: Vec<Seg> = pts
            .iter()
            .enumerate()
            .map(|(i, (x, y))| {
                let p = Point::new(*x, *y);
                if i == 0 {
                    Seg::MoveTo(p)
                } else {
                    Seg::LineTo(p)
                }
            })
            .collect();
        let mut area = line.clone();
        area.push(Seg::LineTo(Point::new(
            pts.last().map(|p| p.0).unwrap_or(chart.x),
            chart.bottom(),
        )));
        area.push(Seg::LineTo(Point::new(
            pts.first().map(|p| p.0).unwrap_or(chart.x),
            chart.bottom(),
        )));
        area.push(Seg::Close);
        c.clip(Rect::new(
            chart.x - 1.0,
            chart.y - 4.0,
            chart.w + 2.0,
            chart.h + 6.0,
        ));
        c.fill_path_stops(
            &area,
            chart.y,
            chart.bottom(),
            &[
                (0.0, chart_color.with_alpha(70)),
                (0.45, chart_color.with_alpha(24)),
                (1.0, chart_color.with_alpha(0)),
            ],
        );
        c.path(&line, None, Some((chart_color, 2.0)));
        c.unclip();
        if let Some((ts, _)) = scrub_point {
            if let Some((idx, (t, v))) = points
                .iter()
                .enumerate()
                .min_by_key(|(_, p)| (p.0 - ts).unsigned_abs())
            {
                let p = Point::new(x_at(*t, idx), y_at(*v));
                c.line(
                    Point::new(p.x, chart.y - 2.0),
                    Point::new(p.x, chart.bottom() + 2.0),
                    Color::rgba(255, 255, 255, 64),
                    1.0,
                );
                c.fill_circle(p, 5.5, palette::ISLAND);
                c.fill_circle(p, 3.5, chart_color);
            }
        }
    } else {
        let msg = if view.error.is_some() {
            "Chart unavailable".to_string()
        } else if range == Range::Day {
            "No chart yet".to_string()
        } else {
            format!("Getting {} chart…", range.label())
        };
        c.text(
            &msg,
            Rect::new(chart.x, chart.y, chart.w, chart.h),
            &TextStyle::footnote()
                .align(Align::Center)
                .color(palette::TEXT_FAINT),
        );
    }

    let axis = l.axis;
    let status = view.error.as_deref().unwrap_or(view.status.as_str());
    let status_color = if view.error.is_some() {
        palette::ORANGE
    } else {
        palette::TEXT_FAINT
    };
    let mut room = axis;
    if points.len() >= 2 {
        let first_ts = points.first().map(|p| p.0).unwrap_or(0);
        let last_ts = points.last().map(|p| p.0).unwrap_or(0);
        let first_year = date_parts(first_ts, kind).0;
        let last_year = date_parts(last_ts, kind).0;
        let with_year = range != Range::Day && first_year != last_year;
        let a = tick_label(first_ts, kind, range, with_year);
        let b = tick_label(last_ts, kind, range, with_year);
        let axis_st = TextStyle::caption().color(palette::TEXT_FAINT);
        let aw = c.measure(&a, &axis_st, 200.0).0.ceil().max(1.0);
        let bw = c.measure(&b, &axis_st, 200.0).0.ceil().max(1.0);
        c.text(&a, Rect::new(axis.x, axis.y, aw + 1.0, axis.h), &axis_st);
        c.text(
            &b,
            Rect::new(axis.right() - bw, axis.y, bw + 1.0, axis.h),
            &TextStyle::caption()
                .align(Align::Right)
                .color(palette::TEXT_FAINT),
        );
        let left = axis.x + aw + 12.0;
        let right = axis.right() - bw - 12.0;
        room = Rect::new(left, axis.y, (right - left).max(0.0), axis.h);
    }
    if room.w > 1.0 {
        c.text(
            status,
            Rect::new(room.x, room.y, room.w, room.h),
            &TextStyle::caption()
                .color(status_color)
                .align(Align::Center),
        );
    }

    if let Some(q) = q {
        let dash = || "—".to_string();
        let p = |v: Option<f64>| v.map_or_else(dash, |v| fmt_price(v, kind));
        let cells: Vec<(&str, String)> = match kind {
            AssetKind::Stock | AssetKind::Crypto => vec![
                ("Open", p(q.open)),
                ("High", p(q.high)),
                ("Low", p(q.low)),
                ("Volume", q.volume.map_or_else(dash, fmt_big)),
                (
                    "Mkt cap",
                    q.mcap.map_or_else(dash, |v| fmt_cap(v, &q.currency)),
                ),
                (
                    "Value",
                    q.value.map_or_else(dash, |v| fmt_cap(v, &q.currency)),
                ),
                ("52W high", p(q.w52.map(|w| w.1))),
                ("52W low", p(q.w52.map(|w| w.0))),
            ],
            AssetKind::Index | AssetKind::Currency => vec![
                ("Open", p(q.open)),
                ("High", p(q.high)),
                ("Low", p(q.low)),
                ("Prev close", p(Some(q.prev))),
                ("52W high", p(q.w52.map(|w| w.1))),
                ("52W low", p(q.w52.map(|w| w.0))),
            ],
        };
        let cols = 4usize;
        let cw = (l.stats.w - (cols - 1) as f32 * STAT_GAP) / cols as f32;
        let row_h = l.stats.h / 2.0;
        let label_st = TextStyle::caption().color(palette::TEXT_FAINT);
        let value_st = TextStyle::footnote().weight(Weight::Semibold).tabular(true);
        for (i, (label, value)) in cells.into_iter().enumerate() {
            let cell = Rect::new(
                l.stats.x + (i % cols) as f32 * (cw + STAT_GAP),
                l.stats.y + (i / cols) as f32 * row_h,
                cw,
                row_h,
            );
            c.line(
                Point::new(cell.x, cell.y + 0.5),
                Point::new(cell.right(), cell.y + 0.5),
                Color::rgba(255, 255, 255, 18),
                1.0,
            );
            c.text(
                label,
                Rect::new(cell.x, cell.y + 4.0, cell.w, 13.0),
                &label_st,
            );
            c.text(
                &value,
                Rect::new(cell.x, cell.y + 18.0, cell.w, 16.0),
                &value_st,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text_field::TextField;
    use notch_core::markets::{AssetKind, Board, Phase, Quote, SearchHit};

    fn sample_board() -> Board {
        let q = Quote {
            code: "BBCA".into(),
            name: "Bank Central Asia".into(),
            kind: AssetKind::Stock,
            currency: "IDR".into(),
            price: 5850.0,
            prev: 5600.0,
            open: Some(5650.0),
            high: Some(5850.0),
            low: Some(5650.0),
            volume: Some(1000.0),
            value: Some(5_850_000.0),
            w52: Some((4740.0, 8250.0)),
            mcap: Some(718_000_000_000_000.0),
            spark: vec![(1, 5600.0), (2, 5850.0)],
            delayed: true,
            source: "Delayed Quote".into(),
        };
        Board {
            rows: vec![q],
            at: 0,
            delayed: true,
            source: "Delayed Quote".into(),
            phase: Phase::Open,
            stale: false,
        }
    }

    fn view<'a>(
        store: &'a MarketStore,
        board: &'a Board,
        field: &'a TextField,
        results: &'a [SearchHit],
    ) -> View<'a> {
        View {
            category: Category::Stocks,
            store,
            board: Some(board),
            chart: None,
            adding: false,
            editing: false,
            query: field,
            results,
            hover: None,
            drag: None,
            scroll: 0.0,
            now: 1_797_559_200,
            status: "Open · delayed".into(),
            error: None,
            scrub: None,
        }
    }

    #[test]
    fn the_page_is_tall_enough_and_hits_its_parts() {
        assert_eq!(
            crate::pages::content_height(crate::pages::PageKind::Markets),
            H
        );
        let store = MarketStore::default();
        let board = sample_board();
        let field = TextField::new(40);
        let results = vec![SearchHit {
            code: "ADRO".into(),
            name: "Alamtri".into(),
        }];
        let v = view(&store, &board, &field, &results);
        let body = Rect::new(20.0, 0.0, 620.0, 444.0);
        let l = layout(body, &v);
        assert_eq!(l.categories.len(), 3);
        assert!(l.detail.x > l.list.x);
        assert_eq!(
            hit(body, &v, l.categories[1].1.center()),
            Some(Hit::Category(Category::Currency))
        );
        assert_eq!(
            hit(body, &v, l.rows[0].1.center()),
            Some(Hit::Row("IHSG".into()))
        );
        assert_eq!(
            hit(body, &v, l.pills[1].1.center()),
            Some(Hit::Cycle("BBCA".into()))
        );
        assert_eq!(
            hit(body, &v, l.ranges[3].1.center()),
            Some(Hit::Range(Range::Year))
        );
        assert_eq!(hit(body, &v, l.add.center()), Some(Hit::Add));
        assert!(matches!(
            hit(body, &v, l.chart.center()),
            Some(Hit::Scrub(_))
        ));
    }

    #[test]
    fn sections_keep_their_gaps_and_do_not_overlap() {
        let store = MarketStore::default();
        let board = sample_board();
        let field = TextField::new(40);
        let v = view(&store, &board, &field, &[]);
        let body = Rect::new(20.0, 0.0, 620.0, 444.0);
        let l = layout(body, &v);
        assert!(l.categories[0].1.bottom() + 8.0 <= l.workspace.y);
        assert!(l.list.right() + 20.0 <= l.detail.x);
        assert!(l.chart.bottom() + 2.0 <= l.axis.y);
        assert!(l.axis.bottom() + 8.0 <= l.stats.y);
        assert!(l.stats.bottom() + 8.0 <= l.detail.bottom());
        assert!(l.add.bottom() <= l.list.bottom() + 0.5);
    }

    #[test]
    fn chart_axis_uses_dates_for_long_ranges() {
        let ts = 1_797_559_200;
        assert_eq!(tick_label(ts, AssetKind::Stock, Range::Day, false).len(), 5);
        let month = tick_label(ts, AssetKind::Stock, Range::Month, false);
        assert!(month.contains("Dec"));
        let year = tick_label(ts, AssetKind::Stock, Range::Year, true);
        assert!(year.contains("2026"));
        let (lo, hi) = value_bounds(&[(1, 10.0), (2, 12.0)], Some(9.0));
        assert_eq!((lo, hi), (9.0, 12.0));
    }

    #[test]
    fn search_and_edit_hit_their_rows() {
        let store = MarketStore::default();
        let board = sample_board();
        let mut field = TextField::new(40);
        field.set_text("adro");
        let results = vec![SearchHit {
            code: "ADRO".into(),
            name: "Alamtri".into(),
        }];
        let mut v = view(&store, &board, &field, &results);
        v.adding = true;
        let body = Rect::new(20.0, 0.0, 620.0, 444.0);
        let l = layout(body, &v);
        assert_eq!(
            hit(body, &v, l.results[0].center()),
            Some(Hit::AddResult(0))
        );
        assert_eq!(
            hit(body, &v, l.search.unwrap().center()),
            Some(Hit::CloseSearch)
        );
        v.adding = false;
        v.editing = true;
        let l = layout(body, &v);
        assert_eq!(hit(body, &v, l.edit.center()), Some(Hit::Edit));
    }
}
