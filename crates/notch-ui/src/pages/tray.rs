//! The Tray page: the items other apps published to the desktop's status
//! notifier, and one item's menu when it is opened.
//!
//! A row activates its item; the chevron at its end opens the item's
//! `com.canonical.dbusmenu` menu inside the card. Menus navigate one level at
//! a time with Back, because the card has no nested pop-ups.

use notch_core::data::tray::{HostItem, MenuRow};
use notch_core::geom::{palette, Color, Point, Rect};

use crate::canvas::{Align, Canvas, TextStyle, Weight};
use crate::pages::content_rect;

/// The page's height, like the System page's (`card_height` adds the header).
pub const H: f32 = 256.0;

const ROW_H: f32 = 40.0;
const ICON: f32 = 24.0;
const ICON_GAP: f32 = 12.0;
const CHEVRON: f32 = 28.0;
const MENU_H: f32 = 32.0;
const SEP_H: f32 = 9.0;
const BACK_H: f32 = 32.0;
const TITLE_CHARS: usize = 34;

/// Where a press lands on the Tray page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// The row's body: activate the item.
    Item(usize),
    /// The row's chevron: open the item's menu.
    Menu(usize),
    /// The menu's Back row.
    Back,
    /// A row of the open menu.
    Row(usize),
}

pub struct Row {
    pub rect: Rect,
    pub chevron: Rect,
}

pub struct MenuRowRect {
    pub rect: Rect,
    pub index: usize,
}

pub struct Layout {
    pub rows: Vec<Row>,
    pub back: Option<Rect>,
    pub menu: Vec<MenuRowRect>,
    pub content: Rect,
    /// The part rows may paint in: the content, or below a menu's Back row.
    pub viewport: Rect,
}

/// Measure the page for what it will draw. The same function feeds the press,
/// so what is drawn and what is hit cannot drift apart.
pub fn layout(body: Rect, items: &[HostItem], menu: Option<&[MenuRow]>, scroll: f32) -> Layout {
    let content = content_rect(body);
    if let Some(rows) = menu {
        let back = Rect::new(content.x, content.y, content.w, BACK_H);
        let viewport = Rect::new(
            content.x,
            back.bottom() + 6.0,
            content.w,
            (content.bottom() - back.bottom() - 6.0).max(0.0),
        );
        let mut y = viewport.y - scroll;
        let mut rects = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            let h = if row.separator { SEP_H } else { MENU_H };
            rects.push(MenuRowRect {
                rect: Rect::new(content.x, y, content.w, h),
                index,
            });
            y += h;
        }
        return Layout {
            rows: Vec::new(),
            back: Some(back),
            menu: rects,
            content,
            viewport,
        };
    }
    let rows = items
        .iter()
        .enumerate()
        .map(|(index, _)| {
            let y = content.y + index as f32 * ROW_H - scroll;
            Row {
                rect: Rect::new(content.x, y, content.w, ROW_H),
                chevron: Rect::new(
                    content.right() - CHEVRON,
                    y + (ROW_H - CHEVRON) / 2.0,
                    CHEVRON,
                    CHEVRON,
                ),
            }
        })
        .collect();
    Layout {
        rows,
        back: None,
        menu: Vec::new(),
        content,
        viewport: content,
    }
}

pub fn hit(layout: &Layout, at: Point) -> Option<Hit> {
    if let Some(back) = layout.back {
        if back.contains(at) {
            return Some(Hit::Back);
        }
    }
    // Rows are clipped to their viewport; a press in the header, the padding
    // or a menu's Back band is not a row.
    if !layout.viewport.contains(at) {
        return None;
    }
    for row in &layout.menu {
        if row.rect.contains(at) {
            return Some(Hit::Row(row.index));
        }
    }
    for (index, row) in layout.rows.iter().enumerate() {
        if row.chevron.contains(at) {
            return Some(Hit::Menu(index));
        }
        if row.rect.contains(at) {
            return Some(Hit::Item(index));
        }
    }
    None
}

/// How far the page can scroll for what it shows.
pub fn max_scroll(items: &[HostItem], menu: Option<&[MenuRow]>) -> f32 {
    let available = match menu {
        Some(_) => H - BACK_H - 6.0,
        None => H,
    };
    let total = match menu {
        Some(rows) => rows
            .iter()
            .map(|row| if row.separator { SEP_H } else { MENU_H })
            .sum(),
        None => items.len() as f32 * ROW_H,
    };
    (total - available).max(0.0)
}

pub fn draw(
    c: &mut impl Canvas,
    body: Rect,
    items: &[HostItem],
    menu: Option<&[MenuRow]>,
    scroll: f32,
    hover: Option<usize>,
    drag: Option<usize>,
) {
    let layout = layout(body, items, menu, scroll);
    match menu {
        Some(rows) => draw_menu(c, &layout, rows),
        None => {
            draw_list(c, &layout, items, drag);
            if drag.is_none() {
                draw_tooltip(c, &layout, items, hover);
            }
        }
    }
    draw_scrollbar(c, &layout, scroll, items, menu);
}

/// The row whose centre is nearest `at`, for a drag's target.
pub fn row_near(layout: &Layout, at: Point) -> Option<usize> {
    if !layout.viewport.contains(at) {
        return None;
    }
    layout
        .rows
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            let da = (a.rect.center().y - at.y).abs();
            let db = (b.rect.center().y - at.y).abs();
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(index, _)| index)
}

/// The row under the pointer, for the tooltip.
pub fn row_at(layout: &Layout, at: Point) -> Option<usize> {
    if !layout.viewport.contains(at) {
        return None;
    }
    layout.rows.iter().position(|row| row.rect.contains(at))
}

/// The full title and status of the hovered row, above it when there is room.
fn draw_tooltip(c: &mut impl Canvas, layout: &Layout, items: &[HostItem], hover: Option<usize>) {
    let Some(index) = hover else {
        return;
    };
    let Some(row) = layout.rows.get(index) else {
        return;
    };
    let Some(item) = items.get(index) else {
        return;
    };
    let text = format!("{} \u{00b7} {}", item.title, item.status);
    let style = TextStyle::footnote().color(palette::TEXT);
    let (measured, _) = c.measure(&text, &style, layout.content.w - 16.0);
    let w = (measured + 16.0).min(layout.content.w);
    let h = 24.0;
    let y = if row.rect.y - h - 4.0 >= layout.content.y {
        row.rect.y - h - 4.0
    } else {
        (row.rect.bottom() + 4.0).min(layout.content.bottom() - h)
    };
    let box_rect = Rect::new(layout.content.x, y, w, h);
    c.fill_rrect(box_rect, 8.0, Color::rgba(18, 18, 22, 250));
    c.text(
        &text,
        Rect::new(box_rect.x + 8.0, box_rect.y, box_rect.w - 16.0, box_rect.h),
        &style,
    );
}

/// A thin thumb at the right when there is more than fits.
fn draw_scrollbar(
    c: &mut impl Canvas,
    layout: &Layout,
    scroll: f32,
    items: &[HostItem],
    menu: Option<&[MenuRow]>,
) {
    let max = max_scroll(items, menu);
    if max <= 0.0 {
        return;
    }
    let view = layout.viewport;
    let track = Rect::new(view.right() - 2.0, view.y, 2.0, view.h);
    c.fill_rrect(track, 1.0, Color::rgba(255, 255, 255, 18));
    let visible = (view.h / (view.h + max)).clamp(0.12, 1.0);
    let thumb_h = (view.h * visible).max(24.0);
    let travel = view.h - thumb_h;
    let y = view.y + travel * (scroll / max).clamp(0.0, 1.0);
    c.fill_rrect(
        Rect::new(track.x, y, 2.0, thumb_h),
        1.0,
        Color::rgba(255, 255, 255, 64),
    );
}

fn draw_list(c: &mut impl Canvas, layout: &Layout, items: &[HostItem], drag: Option<usize>) {
    if items.is_empty() {
        c.text(
            "No tray items",
            Rect::new(layout.content.x, layout.content.y, layout.content.w, 24.0),
            &TextStyle::body().color(palette::TEXT_DIM),
        );
        return;
    }
    let title = TextStyle::body().color(palette::TEXT);
    let status = TextStyle::footnote().color(palette::TEXT_FAINT);
    let chevron = TextStyle::body().color(palette::TEXT_FAINT);
    c.clip(layout.viewport);
    for (index, (row, item)) in layout.rows.iter().zip(items).enumerate() {
        if drag == Some(index) {
            c.fill_rrect(
                Rect::new(row.rect.x, row.rect.y + 2.0, row.rect.w, row.rect.h - 4.0),
                8.0,
                palette::SURFACE_HOVER,
            );
        }
        let icon = Rect::new(
            row.rect.x + 4.0,
            row.rect.center().y - ICON / 2.0,
            ICON,
            ICON,
        );
        draw_icon(c, icon, item);
        let text_x = icon.right() + ICON_GAP;
        let status_w = 64.0;
        c.text(
            &shorten(&item.title),
            Rect::new(
                text_x,
                row.rect.y,
                (row.rect.w - (text_x - row.rect.x) - CHEVRON - status_w).max(20.0),
                row.rect.h,
            ),
            &title,
        );
        c.text(
            &item.status,
            Rect::new(
                row.chevron.x - status_w - 6.0,
                row.rect.y,
                status_w,
                row.rect.h,
            ),
            &status.align(Align::Right),
        );
        if item.menu.is_some() {
            c.text_centered("\u{203a}", row.chevron, &chevron);
        }
    }
    c.unclip();
}

fn draw_menu(c: &mut impl Canvas, layout: &Layout, rows: &[MenuRow]) {
    let Some(back) = layout.back else {
        return;
    };
    c.text(
        "\u{2039}  Back",
        Rect::new(back.x + 4.0, back.y, back.w, back.h),
        &TextStyle::body().color(palette::TEXT_DIM),
    );
    c.fill_rrect(
        Rect::new(back.x, back.bottom() - 1.0, back.w, 1.0),
        0.5,
        Color::rgba(255, 255, 255, 24),
    );
    if rows.is_empty() {
        c.text(
            "No menu",
            Rect::new(
                layout.content.x + 4.0,
                back.bottom() + 12.0,
                layout.content.w,
                24.0,
            ),
            &TextStyle::body().color(palette::TEXT_DIM),
        );
        return;
    }
    let label = TextStyle::body().color(palette::TEXT);
    let dim = TextStyle::body().color(palette::TEXT_FAINT);
    let faint = TextStyle::footnote().color(palette::TEXT_FAINT);
    c.clip(layout.viewport);
    for row in &layout.menu {
        let Some(item) = rows.get(row.index) else {
            continue;
        };
        if item.separator {
            c.fill_rrect(
                Rect::new(row.rect.x, row.rect.center().y, row.rect.w, 1.0),
                0.5,
                Color::rgba(255, 255, 255, 24),
            );
            continue;
        }
        let x = if item.checked.is_some() {
            c.text(
                "\u{2713}",
                Rect::new(row.rect.x + 4.0, row.rect.y, 16.0, row.rect.h),
                &faint,
            );
            row.rect.x + 24.0
        } else {
            row.rect.x + 8.0
        };
        c.text(
            &shorten(&item.label),
            Rect::new(x, row.rect.y, row.rect.right() - x - 24.0, row.rect.h),
            if item.enabled { &label } else { &dim },
        );
        if item.submenu {
            c.text_centered(
                "\u{203a}",
                Rect::new(row.rect.right() - 24.0, row.rect.y, 24.0, row.rect.h),
                &faint,
            );
        }
    }
    c.unclip();
}

fn draw_icon(c: &mut impl Canvas, rect: Rect, item: &HostItem) {
    if let Some(art) = &item.icon {
        let img = crate::canvas::Image {
            w: art.w,
            h: art.h,
            rgba: &art.rgba,
        };
        c.image_smooth(&img, rect);
        return;
    }
    c.fill_rrect(rect, 6.0, palette::SURFACE);
    let initial = item
        .title
        .chars()
        .next()
        .map(|ch| ch.to_uppercase().collect::<String>())
        .unwrap_or_else(|| "?".into());
    c.text_centered(
        &initial,
        rect,
        &TextStyle::new(11.0)
            .weight(Weight::Semibold)
            .align(Align::Center)
            .color(palette::TEXT),
    );
}

fn shorten(text: &str) -> String {
    let mut out: String = text.chars().take(TITLE_CHARS).collect();
    if text.chars().count() > TITLE_CHARS {
        out.push('\u{2026}');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use notch_core::data::tray::MenuRow;

    fn item(title: &str, menu: bool) -> HostItem {
        HostItem {
            id: title.into(),
            service: ":1.1".into(),
            path: "/Item".into(),
            title: title.into(),
            status: "Active".into(),
            icon: None,
            menu: menu.then(|| "/Menu".to_string()),
            item_is_menu: false,
        }
    }

    fn body() -> Rect {
        Rect::new(0.0, 0.0, 620.0, 50.0 + H + 18.0)
    }

    #[test]
    fn rows_are_stacked_under_the_header() {
        let items = vec![item("Network", true), item("Bluetooth", false)];
        let layout = layout(body(), &items, None, 0.0);
        assert_eq!(layout.rows.len(), 2);
        assert_eq!(layout.rows[0].rect.y, content_rect(body()).y);
        assert_eq!(layout.rows[1].rect.y, layout.rows[0].rect.y + ROW_H);
        assert!(layout.rows[0].chevron.right() <= layout.content.right());
    }

    #[test]
    fn a_drag_finds_the_nearest_row() {
        let items = vec![item("A", false), item("B", false), item("C", false)];
        let layout = layout(body(), &items, None, 0.0);
        let between = Point::new(
            layout.rows[0].rect.center().x,
            layout.rows[0].rect.bottom() - 1.0,
        );
        assert_eq!(row_near(&layout, between), Some(0));
        assert_eq!(row_near(&layout, layout.rows[2].rect.center()), Some(2));
    }

    #[test]
    fn the_pointer_finds_the_row_for_its_tooltip() {
        let items = vec![item("Network", true), item("Bluetooth", false)];
        let layout = layout(body(), &items, None, 0.0);
        assert_eq!(row_at(&layout, layout.rows[1].rect.center()), Some(1));
        assert_eq!(row_at(&layout, Point::new(10.0, 5.0)), None);
    }

    #[test]
    fn a_press_finds_the_row_and_its_chevron() {
        let items = vec![item("Network", true)];
        let layout = layout(body(), &items, None, 0.0);
        let row = &layout.rows[0];
        assert_eq!(hit(&layout, row.rect.center()), Some(Hit::Item(0)));
        assert_eq!(hit(&layout, row.chevron.center()), Some(Hit::Menu(0)));
        assert_eq!(hit(&layout, Point::new(600.0, 250.0)), None);
    }

    #[test]
    fn the_menu_has_a_back_row_and_skips_separator_height() {
        let rows = vec![
            MenuRow {
                id: 1,
                label: "Wi-Fi".into(),
                enabled: true,
                separator: false,
                checked: Some(true),
                submenu: false,
            },
            MenuRow {
                id: 2,
                label: String::new(),
                enabled: true,
                separator: true,
                checked: None,
                submenu: false,
            },
        ];
        let layout = layout(body(), &[], Some(&rows), 0.0);
        assert!(layout.back.is_some());
        assert_eq!(layout.menu.len(), 2);
        assert!(layout.menu[1].rect.h < layout.menu[0].rect.h);
        assert_eq!(
            hit(&layout, layout.back.expect("back").center()),
            Some(Hit::Back)
        );
        assert_eq!(
            hit(&layout, layout.menu[0].rect.center()),
            Some(Hit::Row(0))
        );
    }

    #[test]
    fn a_long_menu_scrolls_within_the_page() {
        let rows: Vec<MenuRow> = (0..20)
            .map(|id| MenuRow {
                id,
                label: format!("Row {id}"),
                enabled: true,
                separator: false,
                checked: None,
                submenu: false,
            })
            .collect();
        let max = max_scroll(&[], Some(&rows));
        assert!(max > 0.0);
        let top = layout(body(), &[], Some(&rows), 0.0);
        let down = layout(body(), &[], Some(&rows), max);
        assert!(down.menu[0].rect.y < top.menu[0].rect.y);
        assert!(
            max_scroll(&[], Some(&rows[..2])) == 0.0,
            "short menus do not scroll"
        );
    }

    #[test]
    fn long_labels_are_cut_with_an_ellipsis() {
        assert_eq!(shorten("short"), "short");
        let long = "a".repeat(TITLE_CHARS + 4);
        let cut = shorten(&long);
        assert_eq!(cut.chars().count(), TITLE_CHARS + 1);
        assert!(cut.ends_with('\u{2026}'));
    }
}
