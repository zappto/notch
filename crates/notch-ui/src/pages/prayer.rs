//! The Prayer page: the next prayer and its countdown on the left, today on
//! an arc on the right, and the place picker while choosing a city.

use notch_core::geom::{palette, Color, Point, Rect};
use notch_core::hijri::HijriDate;
use notch_core::prayer::{self, DayTimes, Place, Prayer, PrayerFollow, PrayerMoment, Site};

use crate::canvas::{Align, Canvas, Seg, TextStyle, Weight};
use crate::icons::{self, Icon};
use crate::pages::content_rect;
use crate::pages::settings;
use crate::settings::PrayerSound;
use crate::text_field::TextField;

pub const H: f32 = 146.0;
const LEFT_W: f32 = 232.0;
const LEFT_MIN: f32 = 190.0;
const SLOT_MIN: f32 = 50.0;
const COL_GAP: f32 = 12.0;
const NAME_H: f32 = 22.0;
const COUNT_Y: f32 = 22.0;
const COUNT_H: f32 = 38.0;
const AT_GAP: f32 = 14.0;
const PLACE_Y: f32 = 70.0;
const INFO_H: f32 = 15.0;
const HIJRI_GAP: f32 = 12.0;
const ARC_END_Y: f32 = 56.0;
const ARC_TOP_Y: f32 = 28.0;
const LABEL_Y: f32 = 64.0;
const TIME_Y: f32 = 78.0;
const SLOTS: [f32; 5] = [0.1, 0.3, 0.5, 0.7, 0.9];
const LINE_STEP: f32 = 6.0;
const LINE_DOT: f32 = 1.15;
const DOT_CLEAR: f32 = 11.0;
const MARK_CLEAR: f32 = 12.0;
const DOT_R: f32 = 3.5;
const NEXT_RING: f32 = 9.5;
const NEXT_DOT: f32 = 3.0;
const SUN_R: f32 = 5.0;
const SUN_HALO: f32 = 8.0;
const MOON_R: f32 = 8.0;
const MOON_ICON: f32 = 12.0;
const GONE: Color = Color::rgba(255, 255, 255, 107);
const TO_COME: Color = Color::rgba(255, 255, 255, 41);
const PAST_DOT: Color = Color::rgba(255, 255, 255, 77);
const LATER_DOT: Color = Color::rgba(255, 255, 255, 158);
const PAST_TEXT: Color = Color::rgba(255, 255, 255, 102);
const MOON: Color = Color::rgb(0xB9, 0xAE, 0xF7);
const FOOT_Y: f32 = 114.0;
const FOOT_H: f32 = 28.0;
const SEARCH_H: f32 = 32.0;
const RESULT_H: f32 = 26.0;
const RESULTS: usize = 8;
const FOLLOW_H: f32 = 28.0;
const FOLLOW_LABEL_W: f32 = 126.0;
const CHANGE_W: f32 = 104.0;
const QURAN_W: f32 = 90.0;
const SOUND_W: f32 = 156.0;
const REMIND_W: f32 = 132.0;

pub struct View<'a> {
    pub site: Option<Site>,
    pub place_label: String,
    pub place_line: String,
    pub times: Option<DayTimes>,
    pub next: Option<PrayerMoment>,
    pub day: i64,
    pub now: i64,
    pub hijri: Option<HijriDate>,
    pub sound: PrayerSound,
    pub remind_before: bool,
    pub picking: bool,
    pub query: &'a TextField,
    pub results: &'a [Place],
    pub follow: PrayerFollow,
    pub world_searching: bool,
    pub world_failed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    ChangePlace,
    ReadQuran,
    Sound(usize),
    RemindBefore,
    PickPlace,
    Done,
    Result(usize),
    Follow(usize),
}

const SOUNDS: [(&str, PrayerSound); 3] = [
    ("Adzan", PrayerSound::Adzan),
    ("Tone", PrayerSound::Tone),
    ("Silent", PrayerSound::Silent),
];
const FOLLOWS: [(&str, PrayerFollow); 2] = [
    ("Kemenag", PrayerFollow::Kemenag),
    ("Muhammadiyah (KHGT)", PrayerFollow::Muhammadiyah),
];

pub fn moment_title(p: Prayer) -> String {
    format!("It's time for {}", p.name())
}

pub fn sound_index(sound: PrayerSound) -> usize {
    SOUNDS.iter().position(|(_, s)| *s == sound).unwrap_or(1)
}

pub fn sound_at(index: usize) -> PrayerSound {
    SOUNDS[index.min(2)].1
}

pub fn follow_index(follow: PrayerFollow) -> usize {
    FOLLOWS.iter().position(|(_, f)| *f == follow).unwrap_or(0)
}

pub fn follow_at(index: usize) -> PrayerFollow {
    FOLLOWS[index.min(1)].1
}

fn left_width(w: f32) -> f32 {
    (w - COL_GAP - 5.0 * SLOT_MIN).clamp(LEFT_MIN, LEFT_W)
}

fn footer_rects(area: Rect) -> (Rect, Rect, Rect, Option<Rect>) {
    let change = Rect::new(
        area.x,
        area.y + FOOT_Y + (FOOT_H - 24.0) / 2.0,
        CHANGE_W,
        24.0,
    );
    let read = Rect::new(change.right() + 8.0, change.y, QURAN_W, 24.0);
    let left_w = left_width(area.w);
    let gx = area.x + left_w + COL_GAP;
    let sound = Rect::new(gx.max(read.right() + COL_GAP), change.y, SOUND_W, 24.0);
    let remind_x = area.right() - REMIND_W;
    let remind = (remind_x > sound.right() + 8.0)
        .then(|| Rect::new(remind_x, area.y + FOOT_Y, REMIND_W, FOOT_H));
    (change, read, sound, remind)
}

pub fn draw(c: &mut impl Canvas, body: Rect, view: &View<'_>) {
    let area = content_rect(body);
    if view.picking {
        draw_picker(c, area, view);
        return;
    }
    let (Some(site), Some(place), Some(times)) = (
        view.site.as_ref(),
        (!view.place_label.is_empty()).then_some(view.place_label.as_str()),
        view.times,
    ) else {
        draw_empty(c, area);
        return;
    };
    let now = view.now;
    let day = view.day;
    let left_w = left_width(area.w);
    let x = area.x;
    if let Some(n) = view.next {
        let name = n.prayer.name();
        c.text(
            name,
            Rect::new(x, area.y, left_w, NAME_H),
            &TextStyle::body()
                .weight(Weight::Semibold)
                .color(palette::ORANGE),
        );
        let count = countdown(n.at - now);
        let style = TextStyle::new(32.0).weight(Weight::Medium).tabular(true);
        let cw = c.measure(&count, &style, left_w).0.ceil();
        c.text(
            &count,
            Rect::new(x, area.y + COUNT_Y, cw + 2.0, COUNT_H),
            &style,
        );
        let ax = x + cw + AT_GAP;
        let aw = (x + left_w - ax).max(0.0);
        let when = if n.day > day { "tomorrow" } else { "today" };
        c.text(
            &site.hhmm(n.at),
            Rect::new(ax, area.y + COUNT_Y + 2.0, aw, 19.0),
            &TextStyle::body().weight(Weight::Semibold).tabular(true),
        );
        c.text(
            when,
            Rect::new(ax, area.y + COUNT_Y + 21.0, aw, 15.0),
            &TextStyle::footnote().color(palette::TEXT_DIM),
        );
    }
    let name_style = TextStyle::footnote().weight(Weight::Semibold);
    c.text(
        place,
        Rect::new(x, area.y + PLACE_Y, left_w, 17.0),
        &name_style,
    );
    if let Some(tag) = method_tag(site) {
        let tx = x + c.measure(place, &name_style, left_w).0.ceil() + 6.0;
        if tx < x + left_w - 40.0 {
            c.text(
                &tag,
                Rect::new(tx, area.y + PLACE_Y, x + left_w - tx, 17.0),
                &TextStyle::footnote().color(palette::TEXT_DIM),
            );
        }
    }
    c.text(
        &view.place_line,
        Rect::new(x, area.y + PLACE_Y + 17.0, left_w, 16.0),
        &TextStyle::footnote().color(palette::TEXT_DIM),
    );

    let gx = x + left_w + COL_GAP;
    let arc = Rect::new(gx, area.y, area.right() - gx, FOOT_Y);
    let place_pt = (site.lat, site.lng);
    let q = prayer::qibla(place_pt.0, place_pt.1);
    let info = format!(
        "Imsak {} \u{b7} Terbit {} \u{b7} Qibla {q:.0}\u{b0} {}",
        site.hhmm(times.imsak),
        site.hhmm(times.terbit),
        compass(q)
    );
    let info_style = TextStyle::footnote().color(palette::TEXT_DIM);
    let hijri_label = view.hijri.map(|d| d.label()).unwrap_or_default();
    let hw = if hijri_label.is_empty() {
        0.0
    } else {
        c.measure(&hijri_label, &info_style, arc.w).0 + HIJRI_GAP
    };
    let short = info.trim_end_matches(compass(q)).trim_end().to_string();
    let (info, show_hijri) = if hw + c.measure(&info, &info_style, arc.w).0 <= arc.w {
        (info, !hijri_label.is_empty())
    } else if hw + c.measure(&short, &info_style, arc.w).0 <= arc.w {
        (short, !hijri_label.is_empty())
    } else {
        (info, false)
    };
    let (iw, _) = c.measure(&info, &info_style, arc.w);
    c.text(
        &info,
        Rect::new(gx + (arc.w - iw).max(0.0), area.y, iw.max(1.0), INFO_H),
        &info_style,
    );
    if show_hijri {
        c.text(
            &hijri_label,
            Rect::new(gx, area.y, hw.max(1.0) - HIJRI_GAP, INFO_H),
            &TextStyle::footnote().color(palette::TEXT),
        );
    }
    draw_day(c, arc, site, &times, day, now, view.next);

    let (change, read, sound, remind) = footer_rects(area);
    pill(c, change, "Change place", palette::SURFACE, palette::TEXT);
    pill(c, read, "Read Quran", palette::SURFACE, palette::TEXT);
    let names: Vec<&str> = SOUNDS.iter().map(|(n, _)| *n).collect();
    settings::picker(c, sound, &names, sound_index(view.sound));
    if let Some(r) = remind {
        settings::switch_row(c, r, "10 min before", view.remind_before);
    }
}

fn draw_empty(c: &mut impl Canvas, area: Rect) {
    icons::draw(
        c,
        Icon::Moon,
        Rect::new(area.center().x - 14.0, area.center().y - 46.0, 28.0, 28.0),
        palette::ORANGE,
    );
    c.text_centered(
        "No place yet",
        Rect::new(area.x, area.center().y - 8.0, area.w, 20.0),
        &TextStyle::body()
            .weight(Weight::Semibold)
            .align(Align::Center),
    );
    c.text_centered(
        "Pick your city to see its times",
        Rect::new(area.x, area.center().y + 12.0, area.w, 16.0),
        &TextStyle::footnote()
            .align(Align::Center)
            .color(palette::TEXT_DIM),
    );
    let b = Rect::new(area.center().x - 60.0, area.center().y + 44.0, 120.0, 28.0);
    pill(c, b, "Pick a place", palette::SURFACE_HOVER, palette::TEXT);
}

fn draw_day(
    c: &mut impl Canvas,
    r: Rect,
    site: &Site,
    times: &DayTimes,
    day: i64,
    now: i64,
    next: Option<PrayerMoment>,
) {
    let midnight = site.midnight(day);
    let at = Prayer::ALL.map(|p| times.prayer(p));
    let here = day_pos(now, midnight, at);
    let point = |pos: f32| {
        Point::new(
            r.x + pos * r.w,
            r.y + ARC_END_Y - (ARC_END_Y - ARC_TOP_Y) * (std::f32::consts::PI * pos).sin(),
        )
    };
    let n = ((r.w / LINE_STEP).round() as usize).max(2);
    let (mut gone, mut to_come) = (Vec::new(), Vec::new());
    for i in 0..=n {
        let pos = i as f32 / n as f32;
        let near = |p: f32, d: f32| ((p - pos) * r.w).abs() < d;
        if SLOTS.iter().any(|&s| near(s, DOT_CLEAR)) || near(here, MARK_CLEAR) {
            continue;
        }
        let p = point(pos);
        let segs = if pos <= here { &mut gone } else { &mut to_come };
        let mut first = true;
        for k in 0..6 {
            let a = k as f32 * std::f32::consts::PI / 3.0;
            let pt = Point::new(p.x + LINE_DOT * a.cos(), p.y + LINE_DOT * a.sin());
            segs.push(if first {
                Seg::MoveTo(pt)
            } else {
                Seg::LineTo(pt)
            });
            first = false;
        }
        segs.push(Seg::Close);
    }
    for (segs, color) in [(gone, GONE), (to_come, TO_COME)] {
        if !segs.is_empty() {
            c.path(&segs, Some(color), None);
        }
    }
    let next_i = next.and_then(|m| Prayer::ALL.iter().position(|&p| p == m.prayer));
    let slot_w = r.w / SLOTS.len() as f32;
    for (i, p) in Prayer::ALL.iter().enumerate() {
        let ctr = point(SLOTS[i]);
        let is_next = next_i == Some(i);
        let t = match next {
            Some(m) if is_next => m.at,
            _ => at[i],
        };
        let past = !is_next && t <= now;
        if !is_next {
            c.fill_circle(ctr, DOT_R, if past { PAST_DOT } else { LATER_DOT });
        }
        let (name_c, time_c) = match (is_next, past) {
            (true, _) => (palette::ORANGE, palette::TEXT),
            (false, true) => (PAST_TEXT, PAST_TEXT),
            (false, false) => (palette::TEXT_DIM, palette::TEXT),
        };
        let weight = if is_next {
            Weight::Semibold
        } else {
            Weight::Regular
        };
        let x0 = r.x + SLOTS[i] * r.w - slot_w / 2.0;
        c.text_centered(
            p.name(),
            Rect::new(x0, r.y + LABEL_Y, slot_w, 14.0),
            &TextStyle::footnote()
                .weight(weight)
                .align(Align::Center)
                .color(name_c),
        );
        c.text_centered(
            &site.hhmm(t),
            Rect::new(x0, r.y + TIME_Y, slot_w, 16.0),
            &TextStyle::footnote()
                .weight(weight)
                .tabular(true)
                .align(Align::Center)
                .color(time_c),
        );
    }
    let m = point(here);
    if (times.terbit..times.maghrib).contains(&now) {
        c.fill_circle(m, SUN_HALO, palette::ORANGE.with_alpha(56));
        c.fill_circle(m, SUN_R, palette::ORANGE);
    } else {
        c.fill_circle(m, MOON_R, MOON.with_alpha(56));
        icons::draw(
            c,
            Icon::Moon,
            Rect::from_center(m, MOON_ICON, MOON_ICON),
            MOON,
        );
    }
    if let Some(i) = next_i {
        let ctr = point(SLOTS[i]);
        c.stroke_circle(ctr, NEXT_RING, palette::ORANGE, 1.5);
        if (ctr.x - m.x).abs() > NEXT_RING {
            c.fill_circle(ctr, NEXT_DOT, palette::ORANGE);
        }
    }
}

fn day_pos(now: i64, midnight: i64, at: [i64; 5]) -> f32 {
    let mut marks = [(midnight, 0.0f32); 7];
    for (i, &t) in at.iter().enumerate() {
        marks[i + 1] = (t, SLOTS[i]);
    }
    marks[6] = (midnight + 86_400, 1.0);
    for w in marks.windows(2) {
        let ((t0, p0), (t1, p1)) = (w[0], w[1]);
        if now < t1 {
            let k = ((now - t0) as f32 / (t1 - t0).max(1) as f32).clamp(0.0, 1.0);
            return p0 + (p1 - p0) * k;
        }
    }
    1.0
}

fn countdown(secs: i64) -> String {
    let s = secs.max(0);
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

fn compass(deg: f64) -> &'static str {
    const POINTS: [&str; 16] = [
        "N", "NNE", "NE", "ENE", "E", "ESE", "SE", "SSE", "S", "SSW", "SW", "WSW", "W", "WNW",
        "NW", "NNW",
    ];
    POINTS[(((deg.rem_euclid(360.0) + 11.25) / 22.5) as usize) % 16]
}

fn method_tag(site: &Site) -> Option<String> {
    match site.method {
        prayer::Method::Kemenag => None,
        m if site.hanafi => Some(format!("{}, Hanafi", m.name())),
        m => Some(m.name().to_string()),
    }
}

fn pill(c: &mut impl Canvas, r: Rect, label: &str, fill: Color, ink: Color) {
    c.fill_rrect(r, r.h / 2.0, fill);
    c.text_centered(
        label,
        r,
        &TextStyle::footnote()
            .weight(Weight::Medium)
            .align(Align::Center)
            .color(ink),
    );
}

fn draw_picker(c: &mut impl Canvas, area: Rect, view: &View<'_>) {
    let done = Rect::new(area.right() - 64.0, area.y, 64.0, SEARCH_H);
    let input = Rect::new(area.x, area.y, (done.x - 8.0 - area.x).max(0.0), SEARCH_H);
    c.fill_rrect(input, 8.0, palette::SURFACE);
    let style = TextStyle::body().color(if view.query.is_empty() {
        palette::TEXT_FAINT
    } else {
        palette::TEXT
    });
    if view.query.is_empty() {
        c.text(
            "Type a city, like Bandung or Edinburgh",
            Rect::new(input.x + 12.0, input.y, input.w - 16.0, input.h),
            &style,
        );
    } else {
        let (_, visible, _) = view.query.visible_composed(40);
        c.text(
            &visible,
            Rect::new(input.x + 12.0, input.y, input.w - 16.0, input.h),
            &style,
        );
    }
    pill(c, done, "Done", palette::SURFACE_HOVER, palette::TEXT);
    let top = area.y + SEARCH_H + 10.0;
    if view.results.is_empty() {
        let msg = if view.query.is_empty() {
            "Cities in Indonesia and worldwide"
        } else if view.world_searching {
            "Searching cities worldwide…"
        } else if view.world_failed {
            "Couldn't search cities worldwide"
        } else {
            "No city with that name"
        };
        c.text(
            msg,
            Rect::new(area.x, top, area.w, 18.0),
            &TextStyle::footnote().color(palette::TEXT_DIM),
        );
    } else {
        let col_w = (area.w - 16.0) / 2.0;
        for (i, place) in view.results.iter().take(RESULTS).enumerate() {
            let r = Rect::new(
                area.x + (i / 4) as f32 * (col_w + 16.0),
                top + (i % 4) as f32 * RESULT_H,
                col_w,
                RESULT_H,
            );
            c.fill_rrect(r, 6.0, palette::SURFACE);
            let lw = c.measure(&place.label, &TextStyle::body(), r.w).0.ceil();
            c.text(
                &place.label,
                Rect::new(r.x + 8.0, r.y, (lw + 2.0).min(r.w - 10.0), r.h),
                &TextStyle::body(),
            );
            if lw + 12.0 < r.w {
                c.text(
                    &place.prov,
                    Rect::new(r.x + lw + 14.0, r.y, r.w - lw - 16.0, r.h),
                    &TextStyle::footnote().color(palette::TEXT_DIM),
                );
            }
        }
    }
    let label = "Times and Hijri dates";
    let ls = TextStyle::footnote().color(palette::TEXT_DIM);
    c.text(
        label,
        Rect::new(area.x, area.bottom() - FOLLOW_H, FOLLOW_LABEL_W, FOLLOW_H),
        &ls,
    );
    let names: Vec<&str> = FOLLOWS.iter().map(|(n, _)| *n).collect();
    let px = area.x + FOLLOW_LABEL_W + 10.0;
    let picker_w = (area.right() - px).min(250.0);
    settings::picker(
        c,
        Rect::new(
            px,
            area.bottom() - FOLLOW_H + (FOLLOW_H - 24.0) / 2.0,
            picker_w,
            24.0,
        ),
        &names,
        follow_index(view.follow),
    );
}

pub fn hit(body: Rect, view: &View<'_>, at: Point) -> Option<Hit> {
    let area = content_rect(body);
    if view.picking {
        let done = Rect::new(area.right() - 64.0, area.y, 64.0, SEARCH_H);
        if done.contains(at) {
            return Some(Hit::Done);
        }
        let top = area.y + SEARCH_H + 10.0;
        if !view.results.is_empty() && at.y >= top {
            let col_w = (area.w - 16.0) / 2.0;
            let col = if at.x >= area.x + col_w + 16.0 { 1 } else { 0 };
            let row = ((at.y - top) / RESULT_H).floor() as usize;
            if row < 4 && at.x >= area.x && at.x <= area.x + 2.0 * col_w + 16.0 {
                let idx = row + col * 4;
                if idx < view.results.len().min(RESULTS) {
                    return Some(Hit::Result(idx));
                }
            }
        }
        let px = area.x + FOLLOW_LABEL_W + 10.0;
        let picker_w = (area.right() - px).min(250.0);
        let track = Rect::new(
            px,
            area.bottom() - FOLLOW_H + (FOLLOW_H - 24.0) / 2.0,
            picker_w,
            24.0,
        );
        if let Some(i) = settings::segment_at(track, FOLLOWS.len(), at) {
            return Some(Hit::Follow(i));
        }
        return None;
    }
    if view.site.is_none() || view.times.is_none() || view.place_label.is_empty() {
        let b = Rect::new(area.center().x - 60.0, area.center().y + 44.0, 120.0, 28.0);
        return b.contains(at).then_some(Hit::PickPlace);
    }
    let (change, read, sound, remind) = footer_rects(area);
    if change.contains(at) {
        return Some(Hit::ChangePlace);
    }
    if read.contains(at) {
        return Some(Hit::ReadQuran);
    }
    if let Some(i) = settings::segment_at(sound, SOUNDS.len(), at) {
        return Some(Hit::Sound(i));
    }
    if remind.is_some_and(|r| settings::switch_hit(r, at)) {
        return Some(Hit::RemindBefore);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use notch_core::hijri;
    use notch_core::prayer::PlaceList;

    const PLACES: &str = include_str!("../../../notch-core/tests/fixtures/prayer/places.json");

    fn view<'a>(field: &'a TextField, results: &'a [Place]) -> View<'a> {
        let list = PlaceList::parse(PLACES).unwrap();
        let place = list.find("jakarta").unwrap();
        let site = place.site().unwrap();
        let day = 20750;
        let times = prayer::day_times(&site, day);
        let now = site.midnight(day) + 14 * 3600;
        View {
            site: Some(site.clone()),
            place_label: place.label.clone(),
            place_line: "Picked by you".into(),
            times,
            next: prayer::next_prayer(&site, now),
            day,
            now,
            hijri: Some(hijri::date(hijri::Calendar::Kemenag, day)),
            sound: PrayerSound::Tone,
            remind_before: true,
            picking: false,
            query: field,
            results,
            follow: PrayerFollow::Kemenag,
            world_searching: false,
            world_failed: false,
        }
    }

    #[test]
    fn the_page_is_146_tall() {
        assert_eq!(
            crate::pages::content_height(crate::pages::PageKind::Prayer),
            H
        );
    }

    #[test]
    fn the_day_position_runs_through_each_prayer_dot() {
        let mid = 1_000_000;
        let at = [251, 700, 891, 1068, 1138].map(|m| mid + m * 60);
        assert_eq!(day_pos(mid, mid, at), 0.0);
        assert_eq!(day_pos(mid + 251 * 60, mid, at), SLOTS[0]);
        assert_eq!(day_pos(mid + 891 * 60, mid, at), SLOTS[2]);
        assert_eq!(day_pos(mid + 1138 * 60, mid, at), SLOTS[4]);
        assert_eq!(day_pos(mid + 24 * 3600, mid, at), 1.0);
    }

    #[test]
    fn the_footer_hits_its_controls_and_the_picker_hits_results() {
        let field = TextField::new(40);
        let list = PlaceList::parse(PLACES).unwrap();
        let results: Vec<Place> = list.search("band", 8).into_iter().cloned().collect();
        let body = Rect::new(20.0, 0.0, 620.0, 214.0);
        let v = view(&field, &results);
        let area = content_rect(body);
        let (change, read, sound, remind) = footer_rects(area);
        assert_eq!(hit(body, &v, change.center()), Some(Hit::ChangePlace));
        assert_eq!(hit(body, &v, read.center()), Some(Hit::ReadQuran));
        assert_eq!(
            hit(body, &v, settings::segment(sound, SOUNDS.len(), 0).center()),
            Some(Hit::Sound(0))
        );
        assert_eq!(
            hit(body, &v, settings::switch_rect(remind.unwrap()).center()),
            Some(Hit::RemindBefore)
        );
        let mut picking = view(&field, &results);
        picking.picking = true;
        let first = Rect::new(area.x + 8.0, area.y + SEARCH_H + 10.0 + 4.0, 10.0, 10.0);
        assert_eq!(hit(body, &picking, first.center()), Some(Hit::Result(0)));
    }

    #[test]
    fn names_the_compass_points() {
        assert_eq!(compass(295.1), "WNW");
        assert_eq!(compass(0.0), "N");
        assert_eq!(compass(359.0), "N");
        assert_eq!(compass(90.0), "E");
    }
}
