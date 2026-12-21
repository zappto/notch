//! Foreign city lookup through Open-Meteo's Geocoding API, and the compact
//! offline snapshot saved when one is picked (name, place, point, zone,
//! method and its DST clock).

use std::fmt::Write as _;

use serde::Deserialize;

use super::{world, Clock, Method, Place};

pub const API: &str = "https://geocoding-api.open-meteo.com/v1/search";
const SNAP_FROM: i64 = 1_767_225_600;

#[derive(Deserialize)]
struct Response {
    #[serde(default)]
    results: Option<Vec<Item>>,
}

#[derive(Deserialize)]
struct Item {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    latitude: Option<f64>,
    #[serde(default)]
    longitude: Option<f64>,
    #[serde(default)]
    timezone: Option<String>,
    #[serde(default)]
    country_code: Option<String>,
    #[serde(default)]
    country: Option<String>,
    #[serde(default)]
    admin1: Option<String>,
}

pub fn url(query: &str) -> String {
    let mut encoded = String::new();
    for b in query.trim().bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            encoded.push(b as char);
        } else {
            let _ = write!(encoded, "%{b:02X}");
        }
    }
    format!("{API}?name={encoded}&count=8&language=en&format=json")
}

/// Parse Open-Meteo's JSON into places (Indonesian places stay with the
/// add-on's Kemenag list). A clock is read from this Linux's zoneinfo.
pub fn parse(json: &str) -> Result<Vec<Place>, String> {
    parse_with(json, zone_clock)
}

pub(crate) fn parse_with<F: Fn(&str) -> Option<Clock>>(
    json: &str,
    zone: F,
) -> Result<Vec<Place>, String> {
    let response: Response = serde_json::from_str(json).map_err(|e| format!("geocoding: {e}"))?;
    let mut out = Vec::new();
    for item in response.results.unwrap_or_default() {
        let Some(name) = item
            .name
            .as_deref()
            .map(clean)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        let (Some(lat), Some(lng)) = (item.latitude, item.longitude) else {
            continue;
        };
        if !lat.is_finite()
            || !lng.is_finite()
            || !(-90.0..=90.0).contains(&lat)
            || !(-180.0..=180.0).contains(&lng)
        {
            continue;
        }
        let Some(tz) = item.timezone.as_deref().filter(|tz| safe_tz(tz)) else {
            continue;
        };
        let cc = item
            .country_code
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_ascii_uppercase();
        if cc == "ID" {
            continue;
        }
        let Some(clock) = zone(tz) else {
            continue;
        };
        let country = item.country.as_deref().map(clean).unwrap_or_default();
        let admin = item.admin1.as_deref().map(clean).unwrap_or_default();
        let prov = match (admin.is_empty(), country.is_empty()) {
            (false, false) => format!("{admin}, {country}"),
            (false, true) => admin,
            (true, false) => country,
            (true, true) => String::new(),
        };
        let (method, hanafi) = world_method(&cc);
        let snapshot = snapshot_line(&name, &prov, (lat, lng), tz, method, hanafi, &clock);
        let place = Place {
            id: world_id(lat, lng),
            label: name,
            kind: "world".into(),
            prov,
            lat,
            lng,
            tz: tz.to_string(),
            h0: super::default_h0(),
            subuh_angle: super::KEMENAG_SUBUH_ANGLE,
            isya_angle: super::KEMENAG_ISYA_ANGLE,
            method,
            hanafi,
            clock: Some(clock),
            world_lines: Some(snapshot),
        };
        if out.iter().any(|p: &Place| p.id == place.id) {
            continue;
        }
        out.push(place);
        if out.len() >= 8 {
            break;
        }
    }
    Ok(out)
}

/// The saved single-line snapshot as a place, or `None` when it is damaged.
pub fn saved_place(text: &str) -> Option<Place> {
    let mut f = text.split('\t');
    if f.next()? != "v1" {
        return None;
    }
    let name = clean(f.next()?);
    let prov = clean(f.next()?);
    let lat: f64 = f.next()?.parse().ok()?;
    let lng: f64 = f.next()?.parse().ok()?;
    if name.is_empty()
        || !lat.is_finite()
        || !lng.is_finite()
        || !(-90.0..=90.0).contains(&lat)
        || !(-180.0..=180.0).contains(&lng)
    {
        return None;
    }
    let tz = f.next()?;
    if !safe_tz(tz) {
        return None;
    }
    let method = Method::from_key(f.next()?)?;
    let hanafi = match f.next()? {
        "0" => false,
        "1" => true,
        _ => return None,
    };
    let first = f.next()?;
    let changes = match f.next() {
        Some("-") | None => "",
        Some(changes) => changes,
    };
    if f.next().is_some() {
        return None;
    }
    let clock = Clock::parse(first, changes)?;
    Some(Place {
        id: world_id(lat, lng),
        label: name,
        kind: "world".into(),
        prov,
        lat,
        lng,
        tz: tz.to_string(),
        h0: super::default_h0(),
        subuh_angle: super::KEMENAG_SUBUH_ANGLE,
        isya_angle: super::KEMENAG_ISYA_ANGLE,
        method,
        hanafi,
        clock: Some(clock),
        world_lines: Some(text.to_string()),
    })
}

pub fn world_method(country_code: &str) -> (Method, bool) {
    let cc = country_code.trim().to_ascii_uppercase();
    let method = match cc.as_str() {
        "SA" | "YE" | "OM" | "BH" => Method::UmmAlQura,
        "AE" => Method::Dubai,
        "QA" => Method::Qatar,
        "KW" => Method::Kuwait,
        "SG" | "MY" | "BN" => Method::Singapore,
        "TR" => Method::Turkey,
        "IR" => Method::Tehran,
        "PK" | "AF" | "BD" | "IN" => Method::Karachi,
        "GB" | "US" | "CA" => Method::MoonsightingCommittee,
        "EG" | "SY" | "LB" => Method::Egyptian,
        _ => Method::MuslimWorldLeague,
    };
    let hanafi = matches!(
        cc.as_str(),
        "PK" | "AF" | "BD" | "IN" | "UZ" | "TJ" | "KZ" | "KG" | "TM"
    );
    (method, hanafi)
}

fn world_id(lat: f64, lng: f64) -> String {
    format!("{}{:.5},{:.5}", world::ID_PREFIX, lat, lng)
}

fn snapshot_line(
    name: &str,
    prov: &str,
    (lat, lng): (f64, f64),
    tz: &str,
    method: Method,
    hanafi: bool,
    clock: &Clock,
) -> String {
    let (first, changes) = match clock {
        Clock::Fixed(offset) => (*offset, "-".to_string()),
        Clock::Changes(first, changes) => (
            *first,
            changes
                .iter()
                .map(|(at, off)| format!("{}={}", at.div_euclid(60), off))
                .collect::<Vec<_>>()
                .join(" "),
        ),
    };
    format!(
        "v1\t{name}\t{prov}\t{lat:.5}\t{lng:.5}\t{tz}\t{}\t{}\t{first}\t{changes}",
        method.key(),
        u8::from(hanafi),
    )
}

fn clean(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(80)
        .collect()
}

fn safe_tz(tz: &str) -> bool {
    !tz.is_empty()
        && !tz.starts_with('/')
        && !tz.contains('\\')
        && tz.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'+'))
        })
}

fn zone_clock(tz: &str) -> Option<Clock> {
    let data = std::fs::read(format!("/usr/share/zoneinfo/{tz}")).ok()?;
    let (first, changes) = crate::datetime::tzif_changes(&data, SNAP_FROM)?;
    let changes: Vec<(i64, i32)> = changes
        .into_iter()
        .map(|(at, off)| (at.div_euclid(60) * 60, off))
        .collect();
    Some(if changes.is_empty() {
        Clock::Fixed(first)
    } else {
        Clock::Changes(first, changes.into())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"results":[
        {"name":"Edinburgh","latitude":55.95206,"longitude":-3.19648,"timezone":"Europe/London","country_code":"GB","country":"United Kingdom","admin1":"Scotland"},
        {"name":"Edinburgh","latitude":39.35422,"longitude":-85.96666,"timezone":"America/Indiana/Indianapolis","country_code":"US","country":"United States","admin1":"Indiana"},
        {"name":"Bandung","latitude":-6.92222,"longitude":107.60694,"timezone":"Asia/Jakarta","country_code":"ID","country":"Indonesia","admin1":"West Java"}
    ]}"#;

    #[test]
    fn the_geocoding_url_encodes_what_was_typed() {
        assert_eq!(
            url(" new york "),
            "https://geocoding-api.open-meteo.com/v1/search?name=new%20york&count=8&language=en&format=json"
        );
        assert!(url("são paulo").ends_with("name=s%C3%A3o%20paulo&count=8&language=en&format=json"));
    }

    #[test]
    fn results_become_world_places_and_skip_indonesia() {
        let places = parse_with(SAMPLE, |_| Some(Clock::Fixed(0))).unwrap();
        assert_eq!(places.len(), 2);
        let first = &places[0];
        assert_eq!(first.label, "Edinburgh");
        assert_eq!(first.prov, "Scotland, United Kingdom");
        assert_eq!(first.id, "w:55.95206,-3.19648");
        assert_eq!(first.method, Method::MoonsightingCommittee);
        assert!(!first.hanafi);
        assert!(first.is_world());
        assert_eq!(
            saved_place(first.world_lines.as_deref().unwrap()),
            Some(first.clone())
        );
        assert_eq!(places[1].prov, "Indiana, United States");
    }

    #[test]
    fn a_saved_snapshot_keeps_its_clock_changes_and_rejects_damage() {
        let clock = Clock::Changes(60, vec![(1_020, 0), (2_040, 60)].into());
        let places = parse_with(SAMPLE, |_| Some(clock.clone())).unwrap();
        let back = saved_place(places[0].world_lines.as_deref().unwrap()).unwrap();
        assert_eq!(back.clock, Some(clock));
        assert_eq!(saved_place("v1\tX\tY\t999\t0\tUTC\tmwl\t0\t0\t"), None);
        assert_eq!(
            saved_place("v1\tX\tY\tnot-a-number\t0\tUTC\tmwl\t0\t0\t"),
            None
        );
    }

    #[test]
    fn country_methods_follow_the_reference_table() {
        assert_eq!(world_method("GB").0, Method::MoonsightingCommittee);
        assert_eq!(world_method("SA").0, Method::UmmAlQura);
        assert_eq!(world_method("PK"), (Method::Karachi, true));
        assert_eq!(world_method("FR"), (Method::MuslimWorldLeague, false));
        assert_eq!(world_method("TR").0, Method::Turkey);
        assert_eq!(world_method("EG").0, Method::Egyptian);
    }

    #[test]
    fn zoneinfo_clocks_keep_winter_and_summer_offsets() {
        if !std::path::Path::new("/usr/share/zoneinfo/Europe/London").exists() {
            return;
        }
        let clock = zone_clock("Europe/London").unwrap();
        let jan = crate::datetime::days_from_civil(2026, 1, 1) * 86_400;
        let jul = crate::datetime::days_from_civil(2026, 7, 1) * 86_400;
        assert_eq!(clock.offset_min(jan), 0);
        assert_eq!(clock.offset_min(jul), 60);
    }

    #[test]
    fn missing_or_bad_items_are_skipped_and_zones_are_checked() {
        let text = r#"{"results":[
            {"name":"No Zone","latitude":1,"longitude":2,"country_code":"GB"},
            {"name":"Bad Zone","latitude":1,"longitude":2,"timezone":"../etc/passwd","country_code":"GB"},
            {"name":"No Clock","latitude":1,"longitude":2,"timezone":"Europe/London","country_code":"GB"}
        ]}"#;
        let places = parse_with(text, |_| None).unwrap();
        assert!(places.is_empty());
        let places = parse_with(text, |tz| {
            (tz == "Europe/London").then_some(Clock::Fixed(0))
        })
        .unwrap();
        assert_eq!(places.len(), 1);
        assert_eq!(places[0].label, "No Clock");
    }
}
