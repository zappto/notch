pub mod yahoo;

use crate::datetime::{civil_from_days, weekday_from_days};

pub const MAX: usize = 10;
pub const INDEX: &str = "IHSG";
const WIB_S: i64 = 7 * 3600;
const MINUS: char = '\u{2212}';

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Stocks,
    Currency,
    Crypto,
}

impl Category {
    pub const ALL: [Category; 3] = [Category::Stocks, Category::Currency, Category::Crypto];

    pub fn title(self) -> &'static str {
        match self {
            Category::Stocks => "Stocks",
            Category::Currency => "Currency",
            Category::Crypto => "Crypto",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Category::Stocks => "stocks",
            Category::Currency => "currency",
            Category::Crypto => "crypto",
        }
    }

    pub fn from_key(key: &str) -> Option<Category> {
        match key {
            "stocks" | "stock" => Some(Category::Stocks),
            "currency" => Some(Category::Currency),
            "crypto" => Some(Category::Crypto),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AssetKind {
    Stock,
    Index,
    Currency,
    Crypto,
}

impl AssetKind {
    pub fn category(self) -> Category {
        match self {
            AssetKind::Stock | AssetKind::Index => Category::Stocks,
            AssetKind::Currency => Category::Currency,
            AssetKind::Crypto => Category::Crypto,
        }
    }
}

pub fn kind_for(category: Category, code: &str) -> AssetKind {
    match category {
        Category::Stocks if code == INDEX => AssetKind::Index,
        Category::Stocks => AssetKind::Stock,
        Category::Currency => AssetKind::Currency,
        Category::Crypto => AssetKind::Crypto,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Show {
    #[default]
    Percent,
    Points,
    Cap,
}

impl Show {
    pub fn next(self) -> Show {
        match self {
            Show::Percent => Show::Points,
            Show::Points => Show::Cap,
            Show::Cap => Show::Percent,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Show::Percent => "percent",
            Show::Points => "points",
            Show::Cap => "cap",
        }
    }

    pub fn from_key(key: &str) -> Option<Show> {
        match key {
            "percent" => Some(Show::Percent),
            "points" => Some(Show::Points),
            "cap" => Some(Show::Cap),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Range {
    #[default]
    Day,
    Month,
    HalfYear,
    Year,
}

impl Range {
    pub const ALL: [Range; 4] = [Range::Day, Range::Month, Range::HalfYear, Range::Year];

    pub fn label(self) -> &'static str {
        match self {
            Range::Day => "1D",
            Range::Month => "1M",
            Range::HalfYear => "6M",
            Range::Year => "1Y",
        }
    }

    pub fn yahoo_range(self) -> &'static str {
        match self {
            Range::Day => "1d",
            Range::Month => "1mo",
            Range::HalfYear => "6mo",
            Range::Year => "1y",
        }
    }

    pub fn yahoo_interval(self) -> &'static str {
        match self {
            Range::Day => "5m",
            _ => "1d",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Range::Day => "1d",
            Range::Month => "1m",
            Range::HalfYear => "6m",
            Range::Year => "1y",
        }
    }

    pub fn from_key(key: &str) -> Option<Range> {
        match key {
            "1d" => Some(Range::Day),
            "1m" => Some(Range::Month),
            "6m" => Some(Range::HalfYear),
            "1y" => Some(Range::Year),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    Pre,
    Open,
    Break,
    Closing,
    #[default]
    Closed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Quote {
    pub code: String,
    pub name: String,
    pub kind: AssetKind,
    pub currency: String,
    pub price: f64,
    pub prev: f64,
    pub open: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub volume: Option<f64>,
    pub value: Option<f64>,
    pub w52: Option<(f64, f64)>,
    pub mcap: Option<f64>,
    pub spark: Vec<(i64, f64)>,
    pub delayed: bool,
    pub source: String,
}

impl Quote {
    pub fn change(&self) -> f64 {
        self.price - self.prev
    }

    pub fn change_pct(&self) -> Option<f64> {
        (self.prev > 0.0).then(|| (self.price / self.prev - 1.0) * 100.0)
    }

    pub fn trend(&self) -> Trend {
        trend_of(self.price, self.prev)
    }

    pub fn pill(&self, show: Show) -> String {
        match show {
            Show::Percent => self.change_pct().map_or_else(|| "\u{2014}".into(), fmt_pct),
            Show::Points => fmt_change(self.change(), self.kind),
            Show::Cap => match self.mcap {
                Some(m) if self.kind == AssetKind::Stock || self.kind == AssetKind::Crypto => {
                    fmt_cap(m, &self.currency)
                }
                _ => fmt_change(self.change(), self.kind),
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trend {
    Up,
    Down,
    Flat,
}

pub fn trend_of(now: f64, base: f64) -> Trend {
    let d = now - base;
    if d.abs() < 0.005 {
        Trend::Flat
    } else if d > 0.0 {
        Trend::Up
    } else {
        Trend::Down
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Board {
    pub rows: Vec<Quote>,
    pub at: i64,
    pub delayed: bool,
    pub source: String,
    pub phase: Phase,
    pub stale: bool,
}

impl Board {
    pub fn quote(&self, code: &str) -> Option<&Quote> {
        self.rows.iter().find(|q| q.code == code)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    pub code: String,
    pub points: Vec<(i64, f64)>,
    pub prev: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub code: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Watchlist {
    pub codes: Vec<String>,
    pub pick: String,
    pub show: Show,
    pub range: Range,
}

impl Watchlist {
    pub fn default_for(category: Category) -> Watchlist {
        let codes: Vec<String> = match category {
            Category::Stocks => vec![
                "BBCA".into(),
                "BBRI".into(),
                "BMRI".into(),
                "TLKM".into(),
                "ASII".into(),
            ],
            Category::Currency => {
                vec!["USD/IDR".into(), "EUR/USD".into(), "SGD/IDR".into()]
            }
            Category::Crypto => vec!["BTC/USD".into(), "ETH/USD".into()],
        };
        let pick = match category {
            Category::Stocks => INDEX.into(),
            _ => codes.first().cloned().unwrap_or_default(),
        };
        Watchlist {
            codes,
            pick,
            show: Show::Percent,
            range: Range::Day,
        }
    }

    pub fn full(&self) -> bool {
        self.codes.len() >= MAX
    }

    pub fn has(&self, code: &str) -> bool {
        self.codes.iter().any(|c| c == code)
    }

    pub fn add(&mut self, code: &str) -> bool {
        let code = code.trim();
        if code.is_empty() || self.full() || self.has(code) {
            return false;
        }
        self.codes.push(code.to_string());
        if self.pick.is_empty() {
            self.pick = code.to_string();
        }
        true
    }

    pub fn remove(&mut self, code: &str) -> bool {
        let Some(i) = self.codes.iter().position(|c| c == code) else {
            return false;
        };
        self.codes.remove(i);
        if self.pick == code {
            self.pick = self.codes.first().cloned().unwrap_or_else(|| {
                if self.codes.is_empty() {
                    String::new()
                } else {
                    INDEX.into()
                }
            });
            if self.pick.is_empty() {
                self.pick = if self.codes.is_empty() {
                    String::new()
                } else {
                    self.codes[0].clone()
                };
            }
        }
        true
    }

    pub fn move_to(&mut self, code: &str, to: usize) {
        let Some(from) = self.codes.iter().position(|c| c == code) else {
            return;
        };
        let item = self.codes.remove(from);
        let at = to.min(self.codes.len());
        self.codes.insert(at, item);
    }

    pub fn tidy(&mut self, category: Category) {
        let mut seen = Vec::new();
        for code in self.codes.drain(..) {
            if let Some(code) = normalize(category, &code) {
                if code != INDEX && !seen.contains(&code) && seen.len() < MAX {
                    seen.push(code);
                }
            }
        }
        self.codes = seen;
        if self.pick.is_empty() {
            self.pick = if category == Category::Stocks {
                INDEX.into()
            } else {
                self.codes.first().cloned().unwrap_or_default()
            };
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MarketStore {
    pub stocks: Watchlist,
    pub currency: Watchlist,
    pub crypto: Watchlist,
}

impl Default for MarketStore {
    fn default() -> Self {
        MarketStore {
            stocks: Watchlist::default_for(Category::Stocks),
            currency: Watchlist::default_for(Category::Currency),
            crypto: Watchlist::default_for(Category::Crypto),
        }
    }
}

impl MarketStore {
    pub fn list(&self, category: Category) -> &Watchlist {
        match category {
            Category::Stocks => &self.stocks,
            Category::Currency => &self.currency,
            Category::Crypto => &self.crypto,
        }
    }

    pub fn list_mut(&mut self, category: Category) -> &mut Watchlist {
        match category {
            Category::Stocks => &mut self.stocks,
            Category::Currency => &mut self.currency,
            Category::Crypto => &mut self.crypto,
        }
    }

    pub fn tidy(&mut self) {
        self.stocks.tidy(Category::Stocks);
        self.currency.tidy(Category::Currency);
        self.crypto.tidy(Category::Crypto);
    }
}

pub fn normalize(category: Category, input: &str) -> Option<String> {
    let upper = input.trim().to_ascii_uppercase();
    if upper.is_empty() {
        return None;
    }
    match category {
        Category::Stocks => {
            let code = upper.strip_suffix(".JK").unwrap_or(&upper);
            if code == "^JKSE" || code == INDEX {
                return Some(INDEX.into());
            }
            if code.len() == 4 && code.bytes().all(|b| b.is_ascii_uppercase()) {
                Some(code.to_string())
            } else {
                None
            }
        }
        Category::Currency => {
            let body = upper.strip_suffix("=X").unwrap_or(&upper);
            let joined: String = body.chars().filter(|c| c.is_ascii_alphabetic()).collect();
            if joined.len() != 6 {
                return None;
            }
            Some(format!("{}/{}", &joined[..3], &joined[3..]))
        }
        Category::Crypto => {
            let body = upper.replace('-', "/");
            let (base, quote) = if let Some((base, quote)) = body.split_once('/') {
                (base.to_string(), quote.to_string())
            } else if body.len() >= 2 && body.bytes().all(|b| b.is_ascii_alphanumeric()) {
                (body.clone(), "USD".into())
            } else {
                return None;
            };
            if base.len() < 2
                || base.len() > 10
                || !base.bytes().all(|b| b.is_ascii_alphanumeric())
                || quote.len() < 3
                || quote.len() > 5
                || !quote.bytes().all(|b| b.is_ascii_alphabetic())
            {
                return None;
            }
            Some(format!("{base}/{quote}"))
        }
    }
}

pub fn yahoo_symbol(kind: AssetKind, code: &str) -> Option<String> {
    match kind {
        AssetKind::Index => (code.eq_ignore_ascii_case(INDEX)
            || code.eq_ignore_ascii_case("^JKSE"))
        .then(|| "^JKSE".into()),
        AssetKind::Stock => normalize(Category::Stocks, code)
            .filter(|code| code != INDEX)
            .map(|code| format!("{code}.JK")),
        AssetKind::Currency => {
            normalize(Category::Currency, code).map(|code| format!("{}=X", code.replace('/', "")))
        }
        AssetKind::Crypto => normalize(Category::Crypto, code).map(|code| code.replace('/', "-")),
    }
}

pub fn symbol_code(kind: AssetKind, symbol: &str) -> Option<String> {
    match kind {
        AssetKind::Index => Some(INDEX.into()),
        AssetKind::Stock => normalize(Category::Stocks, symbol),
        AssetKind::Currency => normalize(Category::Currency, symbol),
        AssetKind::Crypto => normalize(Category::Crypto, symbol),
    }
}

pub fn fmt_price(p: f64, kind: AssetKind) -> String {
    if !p.is_finite() {
        return "\u{2014}".into();
    }
    let neg = if p < 0.0 { MINUS } else { ' ' };
    let p = p.abs();
    let (decimals, grouped) = match kind {
        AssetKind::Stock => (0, true),
        AssetKind::Index => (2, true),
        AssetKind::Currency => (if p < 100.0 { 4 } else { 2 }, p >= 100.0),
        AssetKind::Crypto => (if p < 1.0 { 4 } else { 2 }, p >= 1000.0),
    };
    let factor = 10u64.pow(decimals);
    let units = (p * factor as f64).round() as u64;
    let whole = units / factor;
    let frac = units % factor;
    let whole_s = if grouped {
        group(whole)
    } else {
        whole.to_string()
    };
    let s = if decimals == 0 {
        whole_s
    } else {
        format!("{whole_s}.{frac:0width$}", width = decimals as usize)
    };
    if neg == ' ' {
        s
    } else {
        format!("{MINUS}{s}")
    }
}

fn group(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn sign(d: f64, zero: f64) -> String {
    if d.abs() < zero {
        String::new()
    } else if d > 0.0 {
        "+".into()
    } else {
        MINUS.to_string()
    }
}

pub fn fmt_change(d: f64, kind: AssetKind) -> String {
    let zero = match kind {
        AssetKind::Stock => 0.5,
        AssetKind::Index => 0.005,
        AssetKind::Currency => 0.00005,
        AssetKind::Crypto => 0.005,
    };
    format!("{}{}", sign(d, zero), fmt_price(d.abs(), kind))
}

pub fn fmt_pct(pct: f64) -> String {
    format!("{}{:.2}%", sign(pct, 0.005), pct.abs())
}

pub fn fmt_big(v: f64) -> String {
    if !v.is_finite() {
        return "\u{2014}".into();
    }
    let a = v.abs();
    let (x, unit) = match a {
        a if a >= 1e12 => (a / 1e12, "T"),
        a if a >= 1e9 => (a / 1e9, "B"),
        a if a >= 1e6 => (a / 1e6, "M"),
        a if a >= 1e3 => (a / 1e3, "K"),
        a => (a, ""),
    };
    let x = if x >= 100.0 {
        format!("{x:.0}")
    } else if x >= 10.0 {
        format!("{x:.1}")
    } else {
        format!("{x:.2}")
    };
    let x = if x.contains('.') {
        x.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        x
    };
    format!(
        "{}{x}{unit}",
        if v < 0.0 {
            MINUS.to_string()
        } else {
            String::new()
        }
    )
}

pub fn fmt_cap(v: f64, currency: &str) -> String {
    let prefix = match currency {
        "IDR" => "Rp",
        "USD" => "$",
        _ => "",
    };
    if prefix.is_empty() {
        format!("{} {currency}", fmt_big(v))
    } else {
        format!("{prefix}{}", fmt_big(v))
    }
}

pub fn session_phase(now_utc: i64) -> Phase {
    let local = now_utc + WIB_S;
    let day = local.div_euclid(86_400);
    let minute = local.rem_euclid(86_400) / 60;
    let weekday = weekday_from_days(day);
    match weekday {
        1..=4 => {
            if minute < 540 {
                Phase::Pre
            } else if minute < 720 {
                Phase::Open
            } else if minute < 810 {
                Phase::Break
            } else if minute < 949 {
                Phase::Open
            } else {
                Phase::Closed
            }
        }
        5 => {
            if minute < 540 {
                Phase::Pre
            } else if minute < 690 {
                Phase::Open
            } else if minute < 840 {
                Phase::Break
            } else if minute < 949 {
                Phase::Open
            } else {
                Phase::Closed
            }
        }
        _ => Phase::Closed,
    }
}

pub fn status(kind: AssetKind, delayed: bool, source: &str, phase: Phase) -> String {
    match kind {
        AssetKind::Currency | AssetKind::Crypto => {
            let tag = if source.eq_ignore_ascii_case("CoinMarketCap") {
                "CoinMarketCap"
            } else if delayed {
                "Delayed"
            } else {
                "Yahoo Finance"
            };
            format!("24/7 \u{b7} {tag}")
        }
        AssetKind::Stock | AssetKind::Index => match phase {
            Phase::Open => {
                if delayed {
                    "Open \u{b7} delayed".into()
                } else {
                    "Open".into()
                }
            }
            Phase::Break => "Lunch break".into(),
            Phase::Pre => "Opens soon".into(),
            Phase::Closing => {
                if delayed {
                    "Closing \u{b7} delayed".into()
                } else {
                    "Closing".into()
                }
            }
            Phase::Closed => "Closed".into(),
        },
    }
}

pub fn wib_day(now_utc: i64) -> i64 {
    (now_utc + WIB_S).div_euclid(86_400)
}

pub fn wib_day_label(day: i64) -> String {
    let (y, m, d) = civil_from_days(day);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn sample_line(points: &[(i64, f64)], samples: usize) -> Vec<(f32, f32)> {
    if samples == 0 || points.is_empty() {
        return Vec::new();
    }
    let mut clean: Vec<(f64, f64)> = points
        .iter()
        .map(|(t, v)| (*t as f64, *v))
        .filter(|(_, v)| v.is_finite())
        .collect();
    if clean.is_empty() {
        return Vec::new();
    }
    clean.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for (_, v) in &clean {
        lo = lo.min(*v);
        hi = hi.max(*v);
    }
    let (t0, t1) = (clean[0].0, clean[clean.len() - 1].0);
    let mut out = Vec::with_capacity(samples);
    for i in 0..samples {
        let x = if samples == 1 {
            0.5
        } else {
            i as f64 / (samples - 1) as f64
        };
        let t = if t1 > t0 { t0 + (t1 - t0) * x } else { t0 };
        let v = if clean.len() == 1 {
            clean[0].1
        } else {
            let mut j = 0;
            while j + 1 < clean.len() && clean[j + 1].0 < t {
                j += 1;
            }
            let a = clean[j];
            let b = clean[(j + 1).min(clean.len() - 1)];
            if b.0 > a.0 {
                a.1 + (b.1 - a.1) * ((t - a.0) / (b.0 - a.0))
            } else {
                a.1
            }
        };
        let y = if hi > lo {
            ((v - lo) / (hi - lo)).clamp(0.0, 1.0)
        } else {
            0.5
        };
        out.push((x as f32, y as f32));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_map_per_category() {
        assert_eq!(
            yahoo_symbol(AssetKind::Stock, "BBCA").as_deref(),
            Some("BBCA.JK")
        );
        assert_eq!(
            yahoo_symbol(AssetKind::Index, "IHSG").as_deref(),
            Some("^JKSE")
        );
        assert_eq!(
            yahoo_symbol(AssetKind::Currency, "USD/IDR").as_deref(),
            Some("USDIDR=X")
        );
        assert_eq!(
            yahoo_symbol(AssetKind::Crypto, "BTC/USD").as_deref(),
            Some("BTC-USD")
        );
        assert_eq!(
            normalize(Category::Stocks, " bbca ").as_deref(),
            Some("BBCA")
        );
        assert_eq!(normalize(Category::Stocks, "ihsg").as_deref(), Some("IHSG"));
        assert_eq!(
            normalize(Category::Currency, "usd/idr").as_deref(),
            Some("USD/IDR")
        );
        assert_eq!(
            normalize(Category::Crypto, "btc-usd").as_deref(),
            Some("BTC/USD")
        );
        assert_eq!(normalize(Category::Stocks, "x"), None);
    }

    #[test]
    fn store_defaults_and_watchlist_limits() {
        let mut s = MarketStore::default();
        assert_eq!(s.stocks.codes, vec!["BBCA", "BBRI", "BMRI", "TLKM", "ASII"]);
        assert_eq!(s.stocks.pick, "IHSG");
        assert_eq!(s.currency.pick, "USD/IDR");
        assert_eq!(s.crypto.pick, "BTC/USD");
        assert!(s.currency.add("JPY/IDR"));
        assert!(!s.currency.add("JPY/IDR"));
        for i in 0..12 {
            s.currency.add(&format!("C{i:02}"));
        }
        assert_eq!(s.currency.codes.len(), MAX);
        s.currency.move_to("JPY/IDR", 0);
        assert_eq!(s.currency.codes[0], "JPY/IDR");
        assert!(s.currency.remove("JPY/IDR"));
        assert!(!s.currency.has("JPY/IDR"));
    }

    #[test]
    fn formats_and_session_phase() {
        assert_eq!(fmt_price(5850.0, AssetKind::Stock), "5,850");
        assert_eq!(fmt_price(5167.367, AssetKind::Index), "5,167.37");
        assert_eq!(fmt_price(1.07446, AssetKind::Currency), "1.0745");
        assert_eq!(fmt_change(250.0, AssetKind::Stock), "+250");
        assert_eq!(fmt_pct(4.464), "+4.46%");
        assert!(fmt_cap(718_825_993_535_488.0, "IDR").starts_with("Rp"));
        assert_eq!(session_phase(1_797_559_200), Phase::Open);
    }

    #[test]
    fn chart_lines_resample_to_fixed_samples() {
        let pts = vec![(0, 1.0), (10, 2.0), (20, 1.5)];
        let line = sample_line(&pts, 160);
        assert_eq!(line.len(), 160);
        assert!(line
            .iter()
            .all(|(x, y)| (0.0..=1.0).contains(x) && (0.0..=1.0).contains(y)));
        assert!(sample_line(&pts, 0).is_empty());
    }
}
