//! The card's header: the page tabs on the left, the gear and the clock on
//! the right (`pages/mod.rs:546-700` of the reference).
//!
//! The layout is measured once per draw and kept, so what is drawn and what
//! takes the press are the same rectangles: the tabs, the gear, the clock and
//! the date.

use notch_core::datetime::Local;
use notch_core::geom::{palette, Color, Rect};

use crate::canvas::{Canvas, TextStyle, Weight};
use crate::icons::{self, Icon};
use crate::pages::PageKind;

/// Tab and right-side metrics (`pages/mod.rs:487-520`).
const TAB_H: f32 = 28.0;
const TAB_W: f32 = 30.0;
const TAB_ICON: f32 = 16.0;
const TAB_LABEL_X: f32 = 28.0;
const TAB_LABEL_END: f32 = 12.0;
const TAB_GAP: f32 = 2.0;
const DATE_GAP: f32 = 12.0;
const GEAR: f32 = 28.0;
const GEAR_GAP: f32 = 10.0;
const RIGHT_INSET: f32 = 6.0;

/// Where every header control sits, in the same space as the header rect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// One per tab, in `PageKind::ALL`'s order.
    pub tabs: [Rect; PageKind::ALL.len()],
    pub gear: Rect,
    pub clock: Option<Rect>,
    pub date: Option<Rect>,
}

impl Layout {
    /// The same rects in another space (a page rendered at the origin is
    /// composited at the body's place).
    pub fn offset(self, dx: f32, dy: f32) -> Layout {
        Layout {
            tabs: self.tabs.map(|r| r.offset(dx, dy)),
            gear: self.gear.offset(dx, dy),
            clock: self.clock.map(|r| r.offset(dx, dy)),
            date: self.date.map(|r| r.offset(dx, dy)),
        }
    }
}

/// Measure the header: `PageKind::ALL`'s tabs in a row on the left (the
/// active one carries its label; the others are icon slots), the gear and
/// the clock on the right.
pub fn layout(
    c: &mut impl Canvas,
    header: Rect,
    active: Option<PageKind>,
    clock: Option<&Local>,
    use_24h: bool,
) -> Layout {
    layout_with_prayer(c, header, active, clock, use_24h, true)
}

/// The header with the Prayer tab hidden while the add-on is off.
pub fn layout_with_prayer(
    c: &mut impl Canvas,
    header: Rect,
    active: Option<PageKind>,
    clock: Option<&Local>,
    use_24h: bool,
    show_prayer: bool,
) -> Layout {
    layout_with_addons(c, header, active, clock, use_24h, show_prayer, true)
}

/// The header with add-on tabs hidden while their add-on is off.
pub fn layout_with_addons(
    c: &mut impl Canvas,
    header: Rect,
    active: Option<PageKind>,
    clock: Option<&Local>,
    use_24h: bool,
    show_prayer: bool,
    show_markets: bool,
) -> Layout {
    let style = TextStyle::body()
        .weight(Weight::Semibold)
        .color(palette::TEXT);
    let mut tabs = [Rect::new(0.0, 0.0, 0.0, 0.0); PageKind::ALL.len()];
    let mut x = header.x;
    let mut tabs_end = header.x;
    for (slot, page) in tabs.iter_mut().zip(PageKind::ALL) {
        if (*page == PageKind::Prayer && !show_prayer)
            || (*page == PageKind::Markets && !show_markets)
        {
            *slot = Rect::new(x, header.center().y - TAB_H / 2.0, 0.0, TAB_H);
            continue;
        }
        let on = active == Some(*page);
        let w = if on {
            TAB_LABEL_X + c.measure(page.title(), &style, 400.0).0 + TAB_LABEL_END
        } else {
            TAB_W
        };
        *slot = Rect::new(x, header.center().y - TAB_H / 2.0, w, TAB_H);
        x += w + TAB_GAP;
        tabs_end = slot.right();
    }

    let right = header.right() - RIGHT_INSET;
    let time = clock.map(|clock| clock.clock(use_24h));
    let time_style = TextStyle::body()
        .weight(Weight::Semibold)
        .tabular(true)
        .color(palette::TEXT);
    let (time_w, time_h) = match &time {
        Some(time) => c.measure(time, &time_style, 400.0),
        None => (0.0, 0.0),
    };
    let clock_rect = time.as_ref().map(|_| {
        Rect::new(
            right - time_w,
            header.center().y - time_h / 2.0,
            time_w,
            time_h,
        )
    });

    let date = clock.map(|clock| clock.date_short()).and_then(|date| {
        let style = TextStyle::footnote().color(palette::TEXT_DIM);
        let (w, h) = c.measure(&date, &style, 400.0);
        let date_right = right - time_w - DATE_GAP;
        (date_right - w > tabs_end + 8.0)
            .then(|| Rect::new(date_right - w, header.center().y - h / 2.0, w, h))
    });

    let gear_right = date.or(clock_rect).map_or(right, |r| r.x) - GEAR_GAP;
    let gear = Rect::new(
        gear_right - GEAR,
        header.center().y - GEAR / 2.0,
        GEAR,
        GEAR,
    );

    Layout {
        tabs,
        gear,
        clock: clock_rect,
        date,
    }
}

/// Paint the header from a measured [`Layout`].
pub fn draw(
    c: &mut impl Canvas,
    layout: &Layout,
    active: Option<PageKind>,
    clock: Option<&Local>,
    use_24h: bool,
    settings_open: bool,
    highlight: Option<Rect>,
) {
    if let Some(r) = highlight {
        c.fill_rrect(r, r.h / 2.0, Color::rgba(255, 255, 255, 36));
    }
    for (tab, page) in layout.tabs.iter().zip(PageKind::ALL) {
        if tab.w <= 0.0 {
            continue;
        }
        draw_tab(c, *tab, *page, active == Some(*page), highlight.is_none());
    }
    draw_gear(c, layout.gear, settings_open);
    if let Some(clock) = clock {
        draw_time(c, layout, clock, use_24h);
    }
}

fn draw_tab(c: &mut impl Canvas, tab: Rect, page: PageKind, active: bool, capsule: bool) {
    let style = TextStyle::body()
        .weight(Weight::Semibold)
        .color(palette::TEXT);
    if active && capsule {
        c.fill_rrect(tab, TAB_H / 2.0, Color::rgba(255, 255, 255, 36));
    }
    icons::draw(
        c,
        page.icon(),
        Rect::new(
            tab.x + (TAB_W - TAB_ICON) / 2.0,
            tab.center().y - TAB_ICON / 2.0,
            TAB_ICON,
            TAB_ICON,
        ),
        if active {
            palette::TEXT
        } else {
            palette::TEXT_FAINT
        },
    );
    if active {
        let title = page.title();
        let (_, label_h) = c.measure(title, &style, 400.0);
        c.text(
            title,
            Rect::new(
                tab.x + TAB_LABEL_X,
                tab.center().y - label_h / 2.0,
                tab.w - TAB_LABEL_X,
                label_h,
            ),
            &style,
        );
    }
}

fn draw_time(c: &mut impl Canvas, layout: &Layout, clock: &Local, use_24h: bool) {
    let time = clock.clock(use_24h);
    let style = TextStyle::body()
        .weight(Weight::Semibold)
        .tabular(true)
        .color(palette::TEXT);
    if let Some(rect) = layout.clock {
        c.text(&time, rect, &style);
    }
    if let Some(rect) = layout.date {
        c.text(
            &clock.date_short(),
            rect,
            &TextStyle::footnote().color(palette::TEXT_DIM),
        );
    }
}

/// The gear, the reference's own path (`icons.rs:324-327`), in its slot.
fn draw_gear(c: &mut impl Canvas, r: Rect, lit: bool) {
    if lit {
        c.fill_rrect(r, r.w / 2.0, Color::rgba(255, 255, 255, 36));
    }
    let ink = if lit {
        palette::TEXT
    } else {
        palette::TEXT_FAINT
    };
    icons::draw(c, Icon::Gear, r.inset_xy(6.0, 6.0), ink);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Canvas;
    use notch_core::geom::Point;

    /// A canvas that measures every string as `len * 7` (enough for layout).
    struct Measurer;
    impl Canvas for Measurer {
        fn scale(&self) -> f32 {
            1.0
        }
        fn fill_rect(&mut self, _: Rect, _: Color) {}
        fn fill_rrect(&mut self, _: Rect, _: f32, _: Color) {}
        fn stroke_rrect(&mut self, _: Rect, _: f32, _: Color, _: f32) {}
        fn fill_circle(&mut self, _: Point, _: f32, _: Color) {}
        fn stroke_circle(&mut self, _: Point, _: f32, _: Color, _: f32) {}
        fn line(&mut self, _: Point, _: Point, _: Color, _: f32) {}
        fn arc(&mut self, _: Point, _: f32, _: f32, _: f32, _: Color, _: f32) {}
        fn ring(&mut self, _: Point, _: f32, _: f32, _: f32, _: Color, _: Color) {}
        fn path(&mut self, _: &[crate::canvas::Seg], _: Option<Color>, _: Option<(Color, f32)>) {}
        fn fill_path_stops(
            &mut self,
            _: &[crate::canvas::Seg],
            _: f32,
            _: f32,
            _: &[(f32, Color)],
        ) {
        }
        fn push_shape_mask(&mut self, _: Rect, _: f32, _: f32) {}
        fn push_outline_mask(&mut self, _: &[crate::canvas::Seg]) {}
        fn pop_mask(&mut self) {}
        fn clip(&mut self, _: Rect) {}
        fn unclip(&mut self) {}
        fn translate(&mut self, _: f32, _: f32) {}
        fn reset_transform(&mut self) {}
        fn scale_about(&mut self, _: Point, _: f32) {}
        fn text(&mut self, _: &str, _: Rect, _: &TextStyle) {}
        fn measure(&mut self, s: &str, _: &TextStyle, _: f32) -> (f32, f32) {
            (s.chars().count() as f32 * 7.0, 16.0)
        }
        fn image(&mut self, _: &crate::canvas::Image<'_>, _: Rect) {}
    }

    fn clock() -> Local {
        Local {
            year: 2026,
            month: 10,
            day: 24,
            hour: 13,
            minute: 57,
        }
    }

    #[test]
    fn the_gear_sits_left_of_the_clock_and_the_tab_at_the_left() {
        let header = Rect::new(32.0, 6.0, 596.0, 36.0);
        let layout = layout(
            &mut Measurer,
            header,
            Some(PageKind::System),
            Some(&clock()),
            true,
        );
        assert!(layout.tabs[PageKind::ALL.len() - 1].x > 32.0);
        assert_eq!(layout.tabs[0].x, 32.0);
        let clock_rect = layout.clock.unwrap();
        assert!(clock_rect.right() <= header.right() - 6.0 + 0.001);
        assert!(layout.gear.right() <= clock_rect.x - 10.0 + 0.001);
        assert!(
            layout.gear.x > layout.tabs[PageKind::ALL.len() - 1].right(),
            "no overlap with the tabs"
        );
        // The gear is a tap target, not a hairline.
        assert!(layout.gear.w >= 24.0 && layout.gear.h >= 24.0);
    }

    #[test]
    fn the_prayer_tab_is_hidden_when_its_addon_is_off() {
        let header = Rect::new(32.0, 6.0, 596.0, 36.0);
        let hidden = layout_with_prayer(
            &mut Measurer,
            header,
            Some(PageKind::System),
            Some(&clock()),
            true,
            false,
        );
        let shown = layout(
            &mut Measurer,
            header,
            Some(PageKind::System),
            Some(&clock()),
            true,
        );
        let prayer = PageKind::ALL
            .iter()
            .position(|page| *page == PageKind::Prayer)
            .unwrap();
        assert_eq!(hidden.tabs[prayer].w, 0.0);
        assert!(shown.tabs[prayer].w > 0.0);
    }

    #[test]
    fn an_inactive_tab_is_just_its_icon_slot() {
        let header = Rect::new(32.0, 6.0, 596.0, 36.0);
        let active = layout(
            &mut Measurer,
            header,
            Some(PageKind::System),
            Some(&clock()),
            true,
        );
        let inactive = layout(&mut Measurer, header, None, Some(&clock()), true);
        let system = PageKind::ALL
            .iter()
            .position(|p| *p == PageKind::System)
            .unwrap();
        assert_eq!(inactive.tabs[system].w, TAB_W);
        assert!(active.tabs[system].w > inactive.tabs[system].w);
    }
}
