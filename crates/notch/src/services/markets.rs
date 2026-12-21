use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use calloop::channel::{channel, Channel, Sender};
use notch_core::markets::{
    self, kind_for, session_phase, yahoo_symbol, AssetKind, Board, Category, History, Phase, Range,
    SearchHit, INDEX,
};

const UA: &str = concat!("notch/", env!("CARGO_PKG_VERSION"), " (Yahoo Finance)");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    Offline,
    Server,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChartWant {
    pub code: String,
    pub range: Range,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchWant {
    pub serial: u64,
    pub category: Category,
    pub query: String,
    pub skip: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Watch {
    pub open: bool,
    pub category: Category,
    pub codes: Vec<String>,
    pub chart: Option<ChartWant>,
    pub search: Option<SearchWant>,
}

impl Default for Watch {
    fn default() -> Self {
        Watch {
            open: false,
            category: Category::Stocks,
            codes: Vec::new(),
            chart: None,
            search: None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Event {
    Board {
        category: Category,
        board: Board,
    },
    Spark {
        category: Category,
        code: String,
        points: Vec<(i64, f64)>,
    },
    Chart {
        code: String,
        range: Range,
        result: Result<History, Trouble>,
    },
    Search {
        serial: u64,
        category: Category,
        result: Result<Vec<SearchHit>, Trouble>,
    },
    Failed {
        category: Category,
        trouble: Trouble,
    },
}

type WorkerSlot = Arc<Mutex<Option<JoinHandle<()>>>>;

pub struct MarketsService {
    tx: mpsc::Sender<Watch>,
    rx: Arc<Mutex<Option<mpsc::Receiver<Watch>>>>,
    worker: WorkerSlot,
    stop: Arc<AtomicBool>,
    out: Sender<Event>,
}

impl MarketsService {
    pub fn request(&self, watch: Watch) {
        self.ensure_worker();
        let _ = self.tx.send(watch);
    }

    fn ensure_worker(&self) {
        let mut slot = match self.worker.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        if slot.is_some() {
            return;
        }
        let rx = match self.rx.lock().ok().and_then(|mut g| g.take()) {
            Some(rx) => rx,
            None => return,
        };
        let out = self.out.clone();
        let stop = Arc::clone(&self.stop);
        if let Ok(handle) = thread::Builder::new()
            .name("markets".into())
            .spawn(move || worker(rx, out, stop))
        {
            *slot = Some(handle);
        }
    }
}

impl Drop for MarketsService {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Watch::default());
        if let Some(handle) = self.worker.lock().ok().and_then(|mut g| g.take()) {
            let _ = handle.join();
        }
    }
}

pub fn start() -> (MarketsService, Channel<Event>) {
    let (tx, rx) = mpsc::channel::<Watch>();
    let (out, events) = channel();
    (
        MarketsService {
            tx,
            rx: Arc::new(Mutex::new(Some(rx))),
            worker: Arc::new(Mutex::new(None)),
            stop: Arc::new(AtomicBool::new(false)),
            out,
        },
        events,
    )
}

fn valid_crumb(text: &str) -> bool {
    !text.is_empty() && text.len() <= 64 && !text.chars().any(char::is_whitespace)
}

pub fn backoff_s(failures: u32) -> u64 {
    (15u64 << (failures.saturating_sub(1)).min(6)).min(600)
}

pub fn quote_interval(category: Category, phase: Phase) -> u64 {
    match category {
        Category::Currency | Category::Crypto => 60,
        Category::Stocks => {
            if matches!(phase, Phase::Open | Phase::Closing) {
                30
            } else {
                300
            }
        }
    }
}

fn encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn quote_url(symbols: &[String], crumb: &str) -> Option<String> {
    if symbols.is_empty() {
        return None;
    }
    let joined = symbols.join(",");
    Some(format!(
        "https://query2.finance.yahoo.com/v7/finance/quote?symbols={}&crumb={}",
        encode(&joined),
        encode(crumb)
    ))
}

pub fn chart_url(symbol: &str, range: Range) -> String {
    format!(
        "https://query1.finance.yahoo.com/v8/finance/chart/{}?range={}&interval={}",
        encode(symbol),
        range.yahoo_range(),
        range.yahoo_interval()
    )
}

pub fn search_url(query: &str) -> String {
    format!(
        "https://query2.finance.yahoo.com/v1/finance/search?q={}&quotesCount=8&newsCount=0",
        encode(query.trim())
    )
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn cookie_path() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("notch");
    let _ = fs::create_dir_all(&dir);
    dir.join("yahoo.cookies")
}

enum HttpError {
    Unauthorized,
    Offline,
    Server,
}

fn curl_get(url: &str, jar: &PathBuf) -> Result<String, HttpError> {
    let out = Command::new("curl")
        .args([
            "-sSL",
            "--connect-timeout",
            "3",
            "--max-time",
            "8",
            "-A",
            UA,
            "-b",
        ])
        .arg(jar)
        .args(["--write-out", "\n%{http_code}", "--url", url])
        .stdin(Stdio::null())
        .output()
        .map_err(|_| HttpError::Offline)?;
    let text = String::from_utf8_lossy(&out.stdout);
    let (body, code) = text.rsplit_once('\n').unwrap_or((&text, "000"));
    let code = code.trim().parse::<u16>().unwrap_or(0);
    match code {
        200 => Ok(body.to_string()),
        401 => Err(HttpError::Unauthorized),
        0 => Err(HttpError::Offline),
        _ => Err(HttpError::Server),
    }
}

struct YahooClient {
    jar: PathBuf,
    crumb: Option<String>,
    crumb_retry: Option<Instant>,
}

impl YahooClient {
    fn new() -> Self {
        YahooClient {
            jar: cookie_path(),
            crumb: None,
            crumb_retry: None,
        }
    }

    fn refresh_crumb(&mut self) -> Result<String, Trouble> {
        let _ = Command::new("curl")
            .args([
                "-fsSL",
                "--connect-timeout",
                "3",
                "--max-time",
                "8",
                "-A",
                UA,
                "-c",
            ])
            .arg(&self.jar)
            .arg("https://fc.yahoo.com")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let out = Command::new("curl")
            .args([
                "-sSL",
                "--connect-timeout",
                "3",
                "--max-time",
                "8",
                "-A",
                UA,
                "-b",
            ])
            .arg(&self.jar)
            .args([
                "--write-out",
                "\n%{http_code}",
                "--url",
                "https://query1.finance.yahoo.com/v1/test/getcrumb",
            ])
            .stdin(Stdio::null())
            .output()
            .map_err(|_| Trouble::Offline)?;
        let text = String::from_utf8_lossy(&out.stdout);
        let (body, code) = text.rsplit_once('\n').unwrap_or((&text, "000"));
        let code = code.trim().parse::<u16>().unwrap_or(0);
        let failure = match code {
            200 => {
                let crumb = body.trim().to_string();
                if valid_crumb(&crumb) {
                    self.crumb = Some(crumb.clone());
                    self.crumb_retry = None;
                    return Ok(crumb);
                }
                Trouble::Server
            }
            0 => Trouble::Offline,
            _ => Trouble::Server,
        };
        if matches!(failure, Trouble::Server) {
            self.crumb_retry = Some(Instant::now() + Duration::from_secs(600));
        }
        Err(failure)
    }

    fn crumb(&mut self) -> Result<String, Trouble> {
        if let Some(c) = &self.crumb {
            return Ok(c.clone());
        }
        if self.crumb_retry.is_some_and(|t| Instant::now() < t) {
            return Err(Trouble::Server);
        }
        self.refresh_crumb()
    }

    fn get_crumbed(&mut self, url: impl Fn(&str) -> String) -> Result<String, Trouble> {
        for attempt in 0..2 {
            let crumb = self.crumb()?;
            match curl_get(&url(&crumb), &self.jar) {
                Ok(body) => return Ok(body),
                Err(HttpError::Unauthorized) if attempt == 0 => {
                    self.crumb = None;
                }
                Err(HttpError::Unauthorized | HttpError::Server) => return Err(Trouble::Server),
                Err(HttpError::Offline) => return Err(Trouble::Offline),
            }
        }
        Err(Trouble::Server)
    }

    fn get_plain(&self, url: &str) -> Result<String, Trouble> {
        curl_get(url, &self.jar).map_err(|e| match e {
            HttpError::Offline => Trouble::Offline,
            _ => Trouble::Server,
        })
    }
}

fn symbols_for(
    category: Category,
    codes: &[String],
) -> (Vec<String>, Vec<(AssetKind, String, String)>) {
    let mut raw = Vec::new();
    if category == Category::Stocks {
        raw.push(INDEX.to_string());
    }
    raw.extend(codes.iter().cloned());
    let mut symbols = Vec::new();
    let mut map = Vec::new();
    for code in raw {
        let kind = kind_for(category, &code);
        if let Some(symbol) = yahoo_symbol(kind, &code) {
            symbols.push(symbol.clone());
            map.push((kind, code, symbol));
        }
    }
    (symbols, map)
}

fn worker(rx: mpsc::Receiver<Watch>, out: Sender<Event>, stop: Arc<AtomicBool>) {
    let mut client = YahooClient::new();
    let mut watch = Watch::default();
    let mut need_quotes = false;
    let mut need_chart = false;
    let mut need_search = false;
    let mut next_quote: Option<Instant> = None;
    let mut next_chart: Option<Instant> = None;
    let mut failures = 0u32;
    let mut sparks_done: HashSet<(AssetKind, String)> = HashSet::new();
    let mut last_search: Option<u64> = None;
    let mut last_chart: Option<(String, Range, Category)> = None;

    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let now = Instant::now();
        if watch.open {
            if need_quotes || next_quote.is_some_and(|t| t <= now) {
                need_quotes = false;
                let (success, trouble) = do_quotes(&mut client, &watch, &out, &mut sparks_done);
                if success {
                    failures = 0;
                    let secs = quote_interval(watch.category, session_phase(now_unix()));
                    next_quote = Some(now + Duration::from_secs(secs));
                } else {
                    failures = failures.saturating_add(1);
                    next_quote = Some(now + Duration::from_secs(backoff_s(failures)));
                    if let Some(trouble) = trouble {
                        let _ = out.send(Event::Failed {
                            category: watch.category,
                            trouble,
                        });
                    }
                }
            }
            if let Some(want) = &watch.chart {
                if need_chart || next_chart.is_some_and(|t| t <= now) {
                    need_chart = false;
                    let key = (want.code.clone(), want.range, watch.category);
                    if last_chart.as_ref() != Some(&key) || next_chart.is_some_and(|t| t <= now) {
                        let result = do_chart(&mut client, watch.category, want);
                        let _ = out.send(Event::Chart {
                            code: want.code.clone(),
                            range: want.range,
                            result,
                        });
                        last_chart = Some(key);
                    }
                    next_chart = Some(now + Duration::from_secs(60));
                }
            } else {
                next_chart = None;
                last_chart = None;
            }
            if need_search {
                need_search = false;
                if let Some(search) = &watch.search {
                    if last_search != Some(search.serial) {
                        let result = do_search(&mut client, search);
                        let _ = out.send(Event::Search {
                            serial: search.serial,
                            category: search.category,
                            result,
                        });
                        last_search = Some(search.serial);
                    }
                }
            }
        }

        let wait = if watch.open {
            [next_quote, next_chart]
                .into_iter()
                .flatten()
                .filter(|t| *t > now)
                .min()
                .map(|t| t.saturating_duration_since(now))
        } else {
            None
        };
        let new_watch = match wait {
            Some(d) => match rx.recv_timeout(d) {
                Ok(watch) => watch,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            },
            None => match rx.recv() {
                Ok(watch) => watch,
                Err(_) => break,
            },
        };
        let old = watch.clone();
        watch = new_watch;
        if !watch.open {
            need_quotes = false;
            need_chart = false;
            need_search = false;
            next_quote = None;
            next_chart = None;
            failures = 0;
            continue;
        }
        if !old.open || old.category != watch.category || old.codes != watch.codes {
            need_quotes = true;
            next_quote = None;
            failures = 0;
        }
        if old.chart != watch.chart || old.category != watch.category {
            need_chart = watch.chart.is_some();
            next_chart = None;
        }
        if old.search != watch.search {
            need_search = watch.search.is_some();
        }
    }
}

fn do_quotes(
    client: &mut YahooClient,
    watch: &Watch,
    out: &Sender<Event>,
    sparks_done: &mut HashSet<(AssetKind, String)>,
) -> (bool, Option<Trouble>) {
    let (symbols, map) = symbols_for(watch.category, &watch.codes);
    if symbols.is_empty() {
        return (true, None);
    }
    let codes: Vec<String> = map.iter().map(|(_, code, _)| code.clone()).collect();
    let batch = match client.get_crumbed(|crumb| quote_url(&symbols, crumb).unwrap_or_default()) {
        Ok(body) => markets::yahoo::parse_quotes(&body, watch.category, &codes)
            .ok()
            .filter(|rows| !rows.is_empty()),
        Err(Trouble::Offline) => return (false, Some(Trouble::Offline)),
        Err(Trouble::Server) => None,
    };
    let fallback = batch.is_none();
    let rows = match batch {
        Some(rows) => rows,
        None => {
            let mut rows = Vec::new();
            for (kind, code, symbol) in &map {
                if let Ok(body) = client.get_plain(&chart_url(symbol, Range::Day)) {
                    if let Ok(quote) = markets::yahoo::parse_chart_quote(&body, *kind, code) {
                        rows.push(quote);
                    }
                }
            }
            if rows.is_empty() {
                return (false, Some(Trouble::Server));
            }
            rows
        }
    };
    let delayed = rows.first().is_some_and(|q| q.delayed);
    let source = rows
        .first()
        .map(|q| q.source.clone())
        .unwrap_or_else(|| "Yahoo Finance".into());
    let board = Board {
        rows,
        at: now_unix(),
        delayed,
        source,
        phase: session_phase(now_unix()),
        stale: false,
    };
    let _ = out.send(Event::Board {
        category: watch.category,
        board: board.clone(),
    });
    for (kind, code, symbol) in &map {
        if !sparks_done.insert((*kind, code.clone())) {
            continue;
        }
        if fallback {
            continue;
        }
        if let Ok(body) = client.get_plain(&chart_url(symbol, Range::Day)) {
            if let Ok(history) = markets::yahoo::parse_chart(&body, *kind, code, Range::Day) {
                if !history.points.is_empty() {
                    let _ = out.send(Event::Spark {
                        category: watch.category,
                        code: code.clone(),
                        points: history.points,
                    });
                }
            }
        }
    }
    (true, None)
}

fn do_chart(
    client: &mut YahooClient,
    category: Category,
    want: &ChartWant,
) -> Result<History, Trouble> {
    let kind = kind_for(category, &want.code);
    let symbol = yahoo_symbol(kind, &want.code).ok_or(Trouble::Server)?;
    let body = client.get_plain(&chart_url(&symbol, want.range))?;
    markets::yahoo::parse_chart(&body, kind, &want.code, want.range).map_err(|_| Trouble::Server)
}

fn do_search(client: &mut YahooClient, want: &SearchWant) -> Result<Vec<SearchHit>, Trouble> {
    let body = client.get_plain(&search_url(&want.query))?;
    markets::yahoo::parse_search(&body, want.category, &want.skip, 5).map_err(|_| Trouble::Server)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_encode_symbols_and_queries() {
        assert!(quote_url(&["BBCA.JK".into(), "^JKSE".into()], "abc")
            .unwrap()
            .contains("BBCA.JK%2C%5EJKSE"));
        assert_eq!(
            chart_url("BBCA.JK", Range::Day),
            "https://query1.finance.yahoo.com/v8/finance/chart/BBCA.JK?range=1d&interval=5m"
        );
        assert!(search_url("bank central").contains("q=bank%20central"));
        assert_eq!(backoff_s(1), 15);
        assert_eq!(backoff_s(9), 600);
        assert_eq!(quote_interval(Category::Stocks, Phase::Open), 30);
        assert_eq!(quote_interval(Category::Stocks, Phase::Closed), 300);
        assert_eq!(quote_interval(Category::Currency, Phase::Closed), 60);
        assert!(valid_crumb("aR92GwtrqPn"));
        assert!(!valid_crumb("Too Many Requests"));
        assert!(!valid_crumb(""));
    }
}
