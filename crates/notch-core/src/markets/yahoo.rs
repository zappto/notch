use serde_json::Value;

use super::{
    normalize, symbol_code, yahoo_symbol, AssetKind, Category, History, Quote, Range, SearchHit,
};

fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}

fn clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn parse_quotes(
    json: &str,
    category: Category,
    codes: &[String],
) -> Result<Vec<Quote>, String> {
    let root: Value = serde_json::from_str(json).map_err(|e| format!("quotes: {e}"))?;
    let rows = root
        .get("quoteResponse")
        .and_then(|v| v.get("result"))
        .and_then(Value::as_array)
        .ok_or_else(|| "quotes: no quoteResponse.result".to_string())?;
    let mut out = Vec::new();
    for raw_code in codes {
        let Some(code) = normalize(category, raw_code) else {
            continue;
        };
        let kind = super::kind_for(category, &code);
        let Some(symbol) = yahoo_symbol(kind, &code) else {
            continue;
        };
        let Some(row) = rows.iter().find(|r| {
            r.get("symbol")
                .and_then(Value::as_str)
                .is_some_and(|s| s.eq_ignore_ascii_case(&symbol))
        }) else {
            continue;
        };
        let Some(price) = row.get("regularMarketPrice").and_then(num) else {
            continue;
        };
        let prev = row
            .get("regularMarketPreviousClose")
            .and_then(num)
            .or_else(|| {
                row.get("regularMarketChange")
                    .and_then(num)
                    .map(|c| price - c)
            })
            .unwrap_or(price);
        let open = row.get("regularMarketOpen").and_then(num);
        let high = row.get("regularMarketDayHigh").and_then(num);
        let low = row.get("regularMarketDayLow").and_then(num);
        let volume = row
            .get("regularMarketVolume")
            .and_then(num)
            .filter(|v| *v > 0.0);
        let mcap = row.get("marketCap").and_then(num).filter(|v| *v > 0.0);
        let w52 = match (
            row.get("fiftyTwoWeekHigh").and_then(num),
            row.get("fiftyTwoWeekLow").and_then(num),
        ) {
            (Some(hi), Some(lo)) if hi >= lo => Some((lo, hi)),
            _ => None,
        };
        let source = row
            .get("quoteSourceName")
            .and_then(text)
            .unwrap_or_else(|| "Yahoo Finance".into());
        let delayed = source.to_ascii_lowercase().contains("delay");
        let name = row
            .get("longName")
            .and_then(text)
            .or_else(|| row.get("shortName").and_then(text))
            .map(|n| clean(&n))
            .unwrap_or_else(|| code.clone());
        let currency = row
            .get("currency")
            .and_then(text)
            .unwrap_or_else(|| match kind {
                AssetKind::Currency => code.split('/').nth(1).unwrap_or("").to_string(),
                AssetKind::Crypto => "USD".into(),
                _ => "IDR".into(),
            });
        let value = match kind {
            AssetKind::Stock | AssetKind::Crypto => volume.map(|v| v * price),
            _ => None,
        };
        out.push(Quote {
            code,
            name,
            kind,
            currency,
            price,
            prev,
            open,
            high,
            low,
            volume,
            value,
            w52,
            mcap: match kind {
                AssetKind::Stock | AssetKind::Crypto => mcap,
                _ => None,
            },
            spark: Vec::new(),
            delayed,
            source,
        });
    }
    Ok(out)
}

pub fn parse_chart_quote(json: &str, kind: AssetKind, code: &str) -> Result<Quote, String> {
    let root: Value = serde_json::from_str(json).map_err(|e| format!("chart: {e}"))?;
    let result = root
        .get("chart")
        .and_then(|v| v.get("result"))
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .ok_or_else(|| "chart: no result".to_string())?;
    let meta = result
        .get("meta")
        .ok_or_else(|| "chart: no meta".to_string())?;
    let stamps = result.get("timestamp").and_then(Value::as_array);
    let q = result
        .get("indicators")
        .and_then(|v| v.get("quote"))
        .and_then(Value::as_array)
        .and_then(|a| a.first());
    let closes = q.and_then(|q| q.get("close")).and_then(Value::as_array);
    let opens = q.and_then(|q| q.get("open")).and_then(Value::as_array);
    let highs = q.and_then(|q| q.get("high")).and_then(Value::as_array);
    let lows = q.and_then(|q| q.get("low")).and_then(Value::as_array);
    let volumes = q.and_then(|q| q.get("volume")).and_then(Value::as_array);
    let mut spark = Vec::new();
    if let (Some(stamps), Some(closes)) = (stamps, closes) {
        for (s, c) in stamps.iter().zip(closes) {
            if let (Some(t), Some(v)) = (s.as_i64(), num(c)) {
                spark.push((t, v));
            }
        }
    }
    let price = meta
        .get("regularMarketPrice")
        .and_then(num)
        .or_else(|| spark.last().map(|p| p.1))
        .ok_or_else(|| "chart: no price".to_string())?;
    let prev = meta
        .get("chartPreviousClose")
        .and_then(num)
        .or_else(|| meta.get("previousClose").and_then(num))
        .unwrap_or(price);
    let first_num = |values: Option<&Vec<Value>>| values.and_then(|a| a.iter().find_map(num));
    let open = meta
        .get("regularMarketOpen")
        .and_then(num)
        .or_else(|| first_num(opens));
    let high = meta.get("regularMarketDayHigh").and_then(num).or_else(|| {
        highs.and_then(|a| {
            a.iter()
                .filter_map(num)
                .fold(None, |m: Option<f64>, v| Some(m.map_or(v, |x| x.max(v))))
        })
    });
    let low = meta.get("regularMarketDayLow").and_then(num).or_else(|| {
        lows.and_then(|a| {
            a.iter()
                .filter_map(num)
                .fold(None, |m: Option<f64>, v| Some(m.map_or(v, |x| x.min(v))))
        })
    });
    let volume = meta
        .get("regularMarketVolume")
        .and_then(num)
        .filter(|v| *v > 0.0)
        .or_else(|| {
            volumes.and_then(|a| {
                let sum: f64 = a.iter().filter_map(num).sum();
                (sum > 0.0).then_some(sum)
            })
        });
    let w52 = match (
        meta.get("fiftyTwoWeekHigh").and_then(num),
        meta.get("fiftyTwoWeekLow").and_then(num),
    ) {
        (Some(hi), Some(lo)) if hi >= lo => Some((lo, hi)),
        _ => None,
    };
    let code = symbol_code(kind, code).unwrap_or_else(|| code.to_string());
    let name = meta
        .get("longName")
        .and_then(text)
        .or_else(|| meta.get("shortName").and_then(text))
        .map(|n| clean(&n))
        .unwrap_or_else(|| code.clone());
    let currency = meta
        .get("currency")
        .and_then(text)
        .unwrap_or_else(|| match kind {
            AssetKind::Currency => code.split('/').nth(1).unwrap_or("").to_string(),
            AssetKind::Crypto => "USD".into(),
            _ => "IDR".into(),
        });
    let value = match kind {
        AssetKind::Stock | AssetKind::Crypto => volume.map(|v| v * price),
        _ => None,
    };
    Ok(Quote {
        code,
        name,
        kind,
        currency,
        price,
        prev,
        open,
        high,
        low,
        volume,
        value,
        w52,
        mcap: None,
        spark,
        delayed: !matches!(kind, AssetKind::Crypto),
        source: "Yahoo Finance".into(),
    })
}

pub fn parse_chart(
    json: &str,
    kind: AssetKind,
    code: &str,
    range: Range,
) -> Result<History, String> {
    let root: Value = serde_json::from_str(json).map_err(|e| format!("chart: {e}"))?;
    let result = root
        .get("chart")
        .and_then(|v| v.get("result"))
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .ok_or_else(|| "chart: no result".to_string())?;
    let prev = result
        .get("meta")
        .and_then(|m| m.get("chartPreviousClose"))
        .and_then(num)
        .filter(|_| range == Range::Day);
    let stamps = result.get("timestamp").and_then(Value::as_array);
    let closes = result
        .get("indicators")
        .and_then(|v| v.get("quote"))
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(|q| q.get("close"))
        .and_then(Value::as_array);
    let mut points = Vec::new();
    if let (Some(stamps), Some(closes)) = (stamps, closes) {
        for (s, c) in stamps.iter().zip(closes) {
            if let (Some(t), Some(v)) = (s.as_i64(), num(c)) {
                points.push((t, v));
            }
        }
    }
    let code = symbol_code(kind, code).unwrap_or_else(|| code.to_string());
    Ok(History { code, points, prev })
}

pub fn parse_search(
    json: &str,
    category: Category,
    skip: &[String],
    limit: usize,
) -> Result<Vec<SearchHit>, String> {
    let root: Value = serde_json::from_str(json).map_err(|e| format!("search: {e}"))?;
    let Some(items) = root.get("quotes").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out: Vec<SearchHit> = Vec::new();
    for item in items {
        let symbol = item.get("symbol").and_then(text).unwrap_or_default();
        let qtype = item.get("quoteType").and_then(text).unwrap_or_default();
        let exchange = item.get("exchange").and_then(text).unwrap_or_default();
        let short = item.get("shortname").and_then(text);
        let long = item.get("longname").and_then(text);
        let code = match category {
            Category::Stocks => {
                if !qtype.eq_ignore_ascii_case("EQUITY") || !exchange.eq_ignore_ascii_case("JKT") {
                    continue;
                }
                normalize(Category::Stocks, &symbol)
            }
            Category::Currency => {
                if !qtype.eq_ignore_ascii_case("CURRENCY") {
                    continue;
                }
                short
                    .as_deref()
                    .filter(|s| s.contains('/'))
                    .and_then(|s| normalize(Category::Currency, s))
                    .or_else(|| normalize(Category::Currency, &symbol))
            }
            Category::Crypto => {
                if !qtype.eq_ignore_ascii_case("CRYPTOCURRENCY") {
                    continue;
                }
                normalize(Category::Crypto, &symbol)
            }
        };
        let Some(code) = code else { continue };
        if skip.iter().any(|s| s == &code) || out.iter().any(|h| h.code == code) {
            continue;
        }
        let name = short
            .or(long)
            .map(|n| clean(&n))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| code.clone());
        out.push(SearchHit { code, name });
        if out.len() >= limit {
            break;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_yahoo_quote_and_chart_and_search() {
        let q = r#"{"quoteResponse":{"result":[{"symbol":"BBCA.JK","longName":"PT Bank Central Asia Tbk","regularMarketPrice":5850,"regularMarketChange":250,"regularMarketChangePercent":4.464,"regularMarketPreviousClose":5600,"regularMarketOpen":5650,"regularMarketDayHigh":5850,"regularMarketDayLow":5650,"regularMarketVolume":64136700,"marketCap":718825993535488,"fiftyTwoWeekHigh":8250,"fiftyTwoWeekLow":4740,"currency":"IDR","quoteSourceName":"Delayed Quote"}]}}"#;
        let rows = parse_quotes(q, Category::Stocks, &["BBCA".into()]).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].code, "BBCA");
        assert_eq!(rows[0].kind, AssetKind::Stock);
        assert_eq!(rows[0].price, 5850.0);
        assert!(rows[0].delayed);
        let c = r#"{"chart":{"result":[{"meta":{"chartPreviousClose":5600},"timestamp":[1,2],"indicators":{"quote":[{"close":[10,12]}]}}],"error":null}}"#;
        let h = parse_chart(c, AssetKind::Stock, "BBCA", Range::Day).unwrap();
        assert_eq!(h.code, "BBCA");
        assert_eq!(h.points, vec![(1, 10.0), (2, 12.0)]);
        assert_eq!(h.prev, Some(5600.0));
        let s = r#"{"quotes":[{"symbol":"BBCA.JK","exchange":"JKT","shortname":"Bank Central Asia","quoteType":"EQUITY"},{"symbol":"AAPL","exchange":"NMS","shortname":"Apple","quoteType":"EQUITY"}]}"#;
        let hits = parse_search(s, Category::Stocks, &[], 5).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].code, "BBCA");
        assert!(parse_quotes("{}", Category::Stocks, &[]).is_err());
    }

    #[test]
    fn chart_meta_becomes_a_quote_when_batch_is_unavailable() {
        let c = r#"{"chart":{"result":[{"meta":{"currency":"IDR","symbol":"BBCA.JK","longName":"PT Bank Central Asia Tbk","regularMarketPrice":5850,"chartPreviousClose":5600,"regularMarketVolume":300,"fiftyTwoWeekHigh":8250,"fiftyTwoWeekLow":4740,"regularMarketDayHigh":5850,"regularMarketDayLow":5650,"regularMarketTime":1797568197,"exchangeTimezoneName":"Asia/Jakarta"},"timestamp":[1,2],"indicators":{"quote":[{"open":[5650,5700],"high":[5800,5850],"low":[5640,5650],"close":[5700,5850],"volume":[100,200]}]}}],"error":null}}"#;
        let q = parse_chart_quote(c, AssetKind::Stock, "BBCA").unwrap();
        assert_eq!(q.code, "BBCA");
        assert_eq!(q.price, 5850.0);
        assert_eq!(q.prev, 5600.0);
        assert_eq!(q.open, Some(5650.0));
        assert_eq!(q.high, Some(5850.0));
        assert_eq!(q.low, Some(5650.0));
        assert_eq!(q.volume, Some(300.0));
        assert_eq!(q.w52, Some((4740.0, 8250.0)));
        assert_eq!(q.spark, vec![(1, 5700.0), (2, 5850.0)]);
        assert!(q.delayed);
        assert!(q.mcap.is_none());
    }

    #[test]
    fn malformed_rows_are_skipped_and_currency_crypto_parse() {
        let q = r#"{"quoteResponse":{"result":[
          {"symbol":"USDIDR=X","shortName":"USD/IDR","regularMarketPrice":18415,"regularMarketPreviousClose":18324,"regularMarketVolume":0,"currency":"IDR","quoteSourceName":"Delayed Quote"},
          {"symbol":"BTC-USD","longName":"Bitcoin USD","regularMarketPrice":44781.68,"regularMarketPreviousClose":44769.47,"marketCap":902173622272,"currency":"USD","quoteSourceName":"CoinMarketCap"},
          {"symbol":"BAD","regularMarketPrice":null}
        ]}}"#;
        let rows = parse_quotes(q, Category::Currency, &["USD/IDR".into()]).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].value, None);
        assert_eq!(rows[0].mcap, None);
        let rows = parse_quotes(
            q,
            Category::Crypto,
            &["BTC/USD".into(), "MISSING/USD".into()],
        )
        .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].code, "BTC/USD");
        assert!(!rows[0].delayed);
        assert_eq!(rows[0].source, "CoinMarketCap");
    }
}
