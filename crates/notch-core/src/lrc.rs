//! LRC (timed lyrics) parsing and lookup, ported from Oyenza Studio
//! (`poni-core/src/lrc.rs`, MIT; see THIRD-PARTY-NOTICES.md).
//!
//! Supports `[mm:ss.xx]`, `[mm:ss.xxx]`, `[mm:ss:xx]`, `[mm:ss]`, several
//! timestamps on one line, `[offset:±ms]`, and ignores metadata tags
//! (`[ar:…]`, `[ti:…]`, …) and enhanced word timings (`<mm:ss.xx>`).

#[derive(Clone, Debug, PartialEq)]
pub struct LyricWord {
    pub time_s: f64,
    pub end_s: Option<f64>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LyricLine {
    pub time_s: f64,
    pub end_s: Option<f64>,
    pub text: String,
    /// Word timings from an enhanced LRC (`<mm:ss.xx>`); empty when the line
    /// has only its own stamp (the usual LRCLIB sheet).
    pub words: Vec<LyricWord>,
    /// Background vocals (`ttm:role="x-bg"`), shown smaller under the line.
    pub bg: Vec<LyricWord>,
    /// The line in Latin letters (kana/Korean romanization), empty when there
    /// is nothing to read or pronunciation is off (`romanize::line_roman`).
    pub roman: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cue {
    Line(usize),
    Break(usize),
}

impl Cue {
    pub fn row(self) -> usize {
        match self {
            Cue::Line(i) | Cue::Break(i) => i,
        }
    }
}

const BREAK_S: f64 = 2.0;
const INFER_GAP_S: f64 = 4.0;
const EST_WORD_S: f64 = 0.4;
const EST_PAD_S: f64 = 0.8;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lyrics {
    pub lines: Vec<LyricLine>,
    /// `true` when lines carry real timestamps.
    pub synced: bool,
}

impl Lyrics {
    /// Unsynced lyrics from plain text (one line per row, all at t=0).
    pub fn plain(text: &str) -> Lyrics {
        let lines = text
            .lines()
            .map(|raw| {
                let trimmed = raw.trim();
                let (main, bg) = split_parens(trimmed);
                LyricLine {
                    time_s: 0.0,
                    end_s: None,
                    text: main,
                    words: Vec::new(),
                    bg: bg
                        .into_iter()
                        .map(|word| LyricWord {
                            time_s: 0.0,
                            end_s: None,
                            text: word,
                        })
                        .collect(),
                    roman: String::new(),
                }
            })
            .collect();
        Lyrics {
            lines,
            synced: false,
        }
    }

    /// Fill (or clear) every line's pronunciation line. Latin lines keep an
    /// empty `roman`: there is nothing to read.
    pub fn romanize(&mut self, on: bool) {
        for line in &mut self.lines {
            line.roman = if on {
                crate::romanize::line_roman(&line.text).unwrap_or_default()
            } else {
                String::new()
            };
        }
    }

    pub fn is_empty(&self) -> bool {
        self.lines.iter().all(|l| l.text.trim().is_empty())
    }

    /// Number of lines with text (blank stanza breaks don't count).
    pub fn text_lines(&self) -> usize {
        self.lines
            .iter()
            .filter(|l| !l.text.trim().is_empty())
            .count()
    }

    /// The line to show as active: a timed blank row is a stanza break, so
    /// the line before it stays lit until the next one starts. Without this
    /// the column goes all-dim through an instrumental (Spotify and Apple
    /// Music keep the last line bright).
    pub fn cue_at(&self, t: f64) -> Option<Cue> {
        if !self.synced {
            return None;
        }
        let i = self.line_index_at(t)?;
        if !self.lines[i].text.trim().is_empty() {
            return Some(Cue::Line(i));
        }
        if self.break_at(t) == Some(i) {
            return Some(Cue::Break(i));
        }
        (0..=i)
            .rev()
            .find(|&k| !self.lines[k].text.trim().is_empty())
            .map(Cue::Line)
    }

    pub fn display_index_at(&self, t: f64) -> Option<usize> {
        match self.cue_at(t)? {
            Cue::Line(i) => Some(i),
            Cue::Break(i) => (0..i)
                .rev()
                .find(|&k| !self.lines[k].text.trim().is_empty()),
        }
    }

    /// A long timed blank row: an instrumental break worth a note in the
    /// middle of the column. Shorter blanks are stanza spacing, not breaks.
    pub fn break_at(&self, t: f64) -> Option<usize> {
        let i = self.line_index_at(t)?;
        let line = self.lines.get(i)?;
        if !line.text.trim().is_empty() {
            return None;
        }
        let next = self
            .lines
            .get(i + 1)
            .map(|l| l.time_s)
            .unwrap_or(line.time_s);
        (next - line.time_s >= BREAK_S).then_some(i)
    }

    /// Where the column should rest: on the break's note during an
    /// instrumental, otherwise on the line being sung.
    pub fn scroll_index_at(&self, t: f64) -> Option<usize> {
        self.cue_at(t).map(Cue::row)
    }

    /// Index of the line active at `t` seconds: the last line whose time is
    /// `<= t`. `None` before the first line or for unsynced lyrics.
    pub fn line_index_at(&self, t: f64) -> Option<usize> {
        if !self.synced || self.lines.is_empty() {
            return None;
        }
        // partition_point: first index whose time > t
        let idx = self.lines.partition_point(|l| l.time_s <= t);
        if idx == 0 {
            None
        } else {
            Some(idx - 1)
        }
    }

    /// Progress 0..=1 through line `i` at time `t` (used for smooth scrolling).
    pub fn line_progress(&self, i: usize, t: f64) -> f32 {
        let Some(line) = self.lines.get(i) else {
            return 0.0;
        };
        let next = self
            .lines
            .get(i + 1)
            .map(|l| l.time_s)
            .unwrap_or(line.time_s + 4.0);
        let span = (next - line.time_s).max(0.05);
        ((t - line.time_s) / span).clamp(0.0, 1.0) as f32
    }

    /// The line's words and how much of each has been sung at `t` (0..1).
    /// Real word stamps win; without them the line is filled across its span
    /// by character weight — an approximation, but it keeps the column alive.
    fn sung_span(&self, i: usize, words_n: usize) -> f64 {
        let Some(line) = self.lines.get(i) else {
            return 4.0;
        };
        if let Some(end) = line.end_s {
            if end > line.time_s {
                return end - line.time_s;
            }
        }
        let next = self
            .lines
            .get(i + 1)
            .map(|l| l.time_s)
            .unwrap_or(line.time_s + EST_PAD_S + EST_WORD_S);
        let span = (next - line.time_s).max(0.05);
        let words_n = words_n.max(1) as f64;
        let plausible = words_n * EST_WORD_S + EST_PAD_S;
        span.min(plausible).max(0.05)
    }

    fn line_end(&self, i: usize, words_n: usize) -> f64 {
        self.lines
            .get(i)
            .map_or(0.0, |l| l.time_s + self.sung_span(i, words_n))
    }

    pub fn sung(&self, i: usize, t: f64) -> Option<Vec<(String, f32)>> {
        let line = self.lines.get(i)?;
        if line.words.is_empty() {
            let words: Vec<&str> = line.text.split_whitespace().collect();
            if words.is_empty() {
                return None;
            }
            let est = self.sung_span(i, words.len());
            let progress = ((t - line.time_s) / est).clamp(0.0, 1.0) as f32;
            let weights: Vec<f32> = words
                .iter()
                .map(|w| w.chars().count().max(1) as f32)
                .collect();
            let total: f32 = weights.iter().sum();
            let target = progress * total;
            let mut acc = 0.0;
            let mut out = Vec::with_capacity(words.len());
            for (word, len) in words.iter().zip(weights) {
                let fill = ((target - acc) / len).clamp(0.0, 1.0);
                out.push(((*word).to_string(), fill));
                acc += len;
            }
            return Some(out);
        }
        let end = self.line_end(i, line.words.len());
        let mut out = Vec::with_capacity(line.words.len());
        for (k, word) in line.words.iter().enumerate() {
            let next = word
                .end_s
                .filter(|&e| e > word.time_s)
                .unwrap_or_else(|| line.words.get(k + 1).map_or(end, |w| w.time_s));
            let span = (next - word.time_s).max(0.05);
            out.push((
                word.text.clone(),
                ((t - word.time_s) / span).clamp(0.0, 1.0) as f32,
            ));
        }
        Some(out)
    }

    /// The background vocals of line `i` with their fill, like [`sung`].
    pub fn sung_bg(&self, i: usize, t: f64) -> Option<Vec<(String, f32)>> {
        let line = self.lines.get(i)?;
        if line.bg.is_empty() {
            return None;
        }
        let end = self.line_end(i, line.words.len().max(line.bg.len()));
        let mut out = Vec::with_capacity(line.bg.len());
        for (k, word) in line.bg.iter().enumerate() {
            let next = word.end_s.filter(|&e| e > word.time_s).unwrap_or_else(|| {
                line.bg
                    .get(k + 1)
                    .map_or(end, |w| w.time_s)
                    .min(end.max(word.time_s + 0.05))
            });
            let span = (next - word.time_s).max(0.05);
            out.push((
                word.text.clone(),
                ((t - word.time_s) / span).clamp(0.0, 1.0) as f32,
            ));
        }
        Some(out)
    }

    /// The words of the line active at `t`, if any.
    pub fn line_at(&self, t: f64) -> Option<&str> {
        let i = self.line_index_at(t)?;
        let text = self.lines[i].text.trim();
        (!text.is_empty()).then_some(text)
    }
}

/// Parse LRC text. Lines without timestamps are ignored when at least one
/// timestamped line exists; otherwise the text is treated as plain lyrics.
pub fn parse_lrc(src: &str) -> Lyrics {
    let mut offset_ms: f64 = 0.0;
    let mut out: Vec<LyricLine> = Vec::new();
    let mut plain_rows: Vec<String> = Vec::new();

    for raw in src.lines() {
        let mut rest = raw.trim_start_matches('\u{feff}').trim();
        let mut stamps: Vec<f64> = Vec::new();
        let mut is_tag = false;
        while let Some(stripped) = rest.strip_prefix('[') {
            let Some(end) = stripped.find(']') else { break };
            let inner = &stripped[..end];
            if let Some(t) = parse_stamp(inner) {
                stamps.push(t);
            } else if let Some((key, val)) = inner.split_once(':') {
                is_tag = true;
                if key.trim().eq_ignore_ascii_case("offset") {
                    offset_ms = val.trim().parse::<f64>().unwrap_or(0.0);
                }
            } else {
                break;
            }
            rest = stripped[end + 1..].trim_start();
        }
        if stamps.is_empty() {
            if !is_tag && !rest.is_empty() {
                plain_rows.push(rest.to_string());
            }
            continue;
        }
        let (text, words) = parse_words(rest, stamps[0]);
        let (text, words, bg) = if words.is_empty() {
            let (main, bg_tokens) = split_parens(&text);
            let n = bg_tokens.len().max(1) as f64;
            let est = (main.split_whitespace().count() + bg_tokens.len()).max(1) as f64
                * EST_WORD_S
                + EST_PAD_S;
            let bg = bg_tokens
                .into_iter()
                .enumerate()
                .map(|(k, word)| LyricWord {
                    time_s: stamps[0] + est * k as f64 / n,
                    end_s: Some(stamps[0] + est * (k + 1) as f64 / n),
                    text: word,
                })
                .collect();
            (main, Vec::new(), bg)
        } else {
            let (main_words, bg) = split_word_bg(words);
            let text = main_words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            (text, main_words, bg)
        };
        for t in stamps {
            out.push(LyricLine {
                time_s: t,
                end_s: None,
                text: text.clone(),
                words: words.clone(),
                bg: bg.clone(),
                roman: String::new(),
            });
        }
    }

    if out.is_empty() {
        return Lyrics::plain(&plain_rows.join("\n"));
    }
    // Positive offset means lyrics appear earlier (LRC convention).
    let shift = offset_ms / 1000.0;
    for l in &mut out {
        l.time_s = (l.time_s - shift).max(0.0);
        for w in &mut l.words {
            w.time_s = (w.time_s - shift).max(0.0);
            if let Some(e) = &mut w.end_s {
                *e = (*e - shift).max(0.0);
            }
        }
        for w in &mut l.bg {
            w.time_s = (w.time_s - shift).max(0.0);
            if let Some(e) = &mut w.end_s {
                *e = (*e - shift).max(0.0);
            }
        }
    }
    out.sort_by(|a, b| {
        a.time_s
            .partial_cmp(&b.time_s)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let out = add_inferred_gaps(out);
    Lyrics {
        lines: out,
        synced: true,
    }
}

fn est_sing_s(line: &LyricLine) -> f64 {
    let n = if line.words.is_empty() {
        line.text.split_whitespace().count()
    } else {
        line.words.len()
    };
    n.max(1) as f64 * EST_WORD_S + EST_PAD_S
}

fn blank_line(time_s: f64) -> LyricLine {
    LyricLine {
        time_s,
        end_s: None,
        text: String::new(),
        words: Vec::new(),
        bg: Vec::new(),
        roman: String::new(),
    }
}

fn add_inferred_gaps(lines: Vec<LyricLine>) -> Vec<LyricLine> {
    let mut out = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        out.push(line.clone());
        if line.text.trim().is_empty() {
            continue;
        }
        let Some(next) = lines.get(i + 1) else {
            continue;
        };
        if next.text.trim().is_empty() {
            continue;
        }
        let end = line.end_s.unwrap_or(line.time_s + est_sing_s(line));
        if next.time_s - end >= INFER_GAP_S {
            out.push(blank_line(end));
        }
    }
    out
}

fn split_parens(text: &str) -> (String, Vec<String>) {
    let mut main = String::new();
    let mut bg = String::new();
    let mut depth = 0usize;
    for ch in text.chars() {
        match ch {
            '(' | '（' => {
                depth += 1;
                if depth == 1 && !bg.is_empty() && !bg.ends_with(' ') {
                    bg.push(' ');
                }
            }
            ')' | '）' => {
                depth = depth.saturating_sub(1);
                if depth == 0 && !bg.ends_with(' ') {
                    bg.push(' ');
                }
            }
            c if depth > 0 => bg.push(c),
            c => main.push(c),
        }
    }
    let main = main.split_whitespace().collect::<Vec<_>>().join(" ");
    let bg_tokens: Vec<String> = bg.split_whitespace().map(str::to_string).collect();
    if main.is_empty() && !bg_tokens.is_empty() {
        (bg_tokens.join(" "), Vec::new())
    } else {
        (main, bg_tokens)
    }
}

fn split_word_bg(words: Vec<LyricWord>) -> (Vec<LyricWord>, Vec<LyricWord>) {
    let mut main = Vec::new();
    let mut bg = Vec::new();
    let mut depth = 0usize;
    for word in words {
        let mut m = String::new();
        let mut b = String::new();
        for ch in word.text.chars() {
            match ch {
                '(' | '（' => depth += 1,
                ')' | '）' => {
                    depth = depth.saturating_sub(1);
                }
                c if depth > 0 => b.push(c),
                c => m.push(c),
            }
        }
        for tok in m.split_whitespace() {
            main.push(LyricWord {
                time_s: word.time_s,
                end_s: word.end_s,
                text: tok.to_string(),
            });
        }
        for tok in b.split_whitespace() {
            bg.push(LyricWord {
                time_s: word.time_s,
                end_s: word.end_s,
                text: tok.to_string(),
            });
        }
    }
    if main.is_empty() && !bg.is_empty() {
        (bg, Vec::new())
    } else {
        (main, bg)
    }
}

/// Parse an Apple-style TTML lyric sheet: `<p begin>` lines with
/// `<span begin>` words (`itunes:timing="Word"`). The few tags involved are
/// read without an XML dependency; everything else is ignored.
pub fn parse_ttml(src: &str) -> Lyrics {
    let mut lines: Vec<LyricLine> = Vec::new();
    let mut rest = src;
    while let Some(at) = rest.find("<p") {
        let after = &rest[at..];
        let Some(gt) = after.find('>') else {
            break;
        };
        let tag = &after[..gt];
        let Some(begin) = attr(tag, "begin").and_then(parse_time) else {
            rest = &after[gt + 1..];
            continue;
        };
        let end = attr(tag, "end").and_then(parse_time);
        if tag.ends_with('/') {
            rest = &after[gt + 1..];
            continue;
        }
        let body_start = at + gt + 1;
        let Some(close) = rest[body_start..].find("</p>") else {
            break;
        };
        let body = &rest[body_start..body_start + close];
        let (text, words, bg) = ttml_words(body, begin, end);
        let (text, words, mut bg) = if words.is_empty() {
            let (main, bg_tokens) = split_parens(&text);
            let n = bg_tokens.len().max(1) as f64;
            let span = end.unwrap_or(begin + EST_PAD_S + EST_WORD_S * n);
            let bg = bg_tokens
                .into_iter()
                .enumerate()
                .map(|(k, word)| LyricWord {
                    time_s: begin + (span - begin) * k as f64 / n,
                    end_s: Some(begin + (span - begin) * (k + 1) as f64 / n),
                    text: word,
                })
                .collect();
            (main, Vec::new(), bg)
        } else {
            let (main_words, mut pbg) = split_word_bg(words);
            let text = main_words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            (text, main_words, {
                let mut all = bg;
                all.append(&mut pbg);
                all
            })
        };
        bg.shrink_to_fit();
        if !text.is_empty() {
            lines.push(LyricLine {
                time_s: begin,
                end_s: end.filter(|&e| e > begin),
                text,
                words,
                bg,
                roman: String::new(),
            });
        }
        rest = &rest[body_start + close + 4..];
    }
    lines.sort_by(|a, b| {
        a.time_s
            .partial_cmp(&b.time_s)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let lines = add_inferred_gaps(lines);
    Lyrics {
        synced: !lines.is_empty(),
        lines,
    }
}

/// One line's text and its word stamps. Translations and background vocals
/// (`ttm:role="x-…"`) are dropped; syllables of one word (spans separated by
/// a newline, not a space) are joined, so "an"+"gel" reads "angel".
/// A line's main text and words, plus its background vocals. The `x-bg`
/// blocks are pulled out whole (their inner spans keep their times) and read
/// separately; the main text never contains them.
fn ttml_words(
    body: &str,
    line_time: f64,
    line_end: Option<f64>,
) -> (String, Vec<LyricWord>, Vec<LyricWord>) {
    let (main, blocks) = split_bg(body);
    let (text, words) = words_from(&main, line_time, line_end);
    let mut bg = Vec::new();
    for block in blocks {
        let (_, extra) = words_from(block, line_time, line_end);
        bg.extend(extra);
    }
    (text, words, bg)
}

/// Remove the `x-bg` spans from a line body, returning the rest and the
/// inside of each background block.
fn split_bg(body: &str) -> (String, Vec<&str>) {
    let mut main = String::new();
    let mut blocks = Vec::new();
    let mut rest = body;
    while let Some(at) = rest.find("<span") {
        main.push_str(&rest[..at]);
        let after = &rest[at..];
        let Some(gt) = after.find('>') else {
            break;
        };
        let tag = &after[..gt];
        let Some(close_rel) = span_end(&after[gt + 1..]) else {
            break;
        };
        let close = gt + 1 + close_rel;
        if attr(tag, "ttm:role") == Some("x-bg") {
            blocks.push(&after[gt + 1..close]);
        } else {
            main.push_str(&after[..close + 7]);
        }
        rest = &after[close + 7..];
    }
    main.push_str(rest);
    (main, blocks)
}

fn words_from(body: &str, line_time: f64, line_end: Option<f64>) -> (String, Vec<LyricWord>) {
    let mut spans: Vec<(f64, Option<f64>, String, String, bool)> = Vec::new();
    let mut pos = 0;
    while let Some(at) = body[pos..].find("<span") {
        let abs = pos + at;
        let after = &body[abs..];
        let Some(gt) = after.find('>') else {
            break;
        };
        let tag = &after[..gt];
        // A background vocal is a nested span holding its own spans; find
        // the close that matches *this* tag, not the first `</span>` inside.
        let Some(close_rel) = span_end(&after[gt + 1..]) else {
            break;
        };
        let close = gt + 1 + close_rel;
        let role = attr(tag, "ttm:role").unwrap_or("");
        let raw = decode_entities(&after[gt + 1..close]);
        let trailing = raw.chars().last().is_some_and(char::is_whitespace);
        let inside = raw.trim().to_string();
        let sep = decode_entities(&body[pos..abs]);
        if !role.starts_with("x-") && !inside.is_empty() {
            let begin = attr(tag, "begin").and_then(parse_time).unwrap_or(line_time);
            let end = attr(tag, "end").and_then(parse_time).filter(|&e| e > begin);
            spans.push((begin, end, inside, sep, trailing));
        }
        pos = abs + close + 7;
    }
    if spans.is_empty() {
        let tail = decode_entities(body.trim());
        return (tail.trim().to_string(), Vec::new());
    }
    let mut words: Vec<LyricWord> = Vec::new();
    let mut previous_trailing = false;
    let total = spans.len();
    for (k, (time, end, text, sep, trailing)) in spans.into_iter().enumerate() {
        // A space (inside the span or between spans) ends a word; a bare
        // newline is just how the file is laid out between syllables.
        let separated = sep.chars().any(|c| c == ' ' || c == '\t');
        let new_word = words.is_empty() || previous_trailing || separated;
        let end = end.or_else(|| if k + 1 == total { line_end } else { None });
        if new_word {
            words.push(LyricWord {
                time_s: time,
                end_s: end,
                text,
            });
        } else if let Some(word) = words.last_mut() {
            word.text.push_str(&text);
            if end.is_some() {
                word.end_s = end;
            }
        }
        previous_trailing = trailing;
    }
    let plain = words
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    (plain, words)
}

/// Offset of the `</span>` that closes the tag whose body starts at `s`,
/// counting nested `<span>` elements.
fn span_end(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut pos = 0;
    while let Some(at) = s[pos..].find('<') {
        let abs = pos + at;
        if s[abs..].starts_with("<span") {
            depth += 1;
        } else if s[abs..].starts_with("</span>") {
            if depth == 0 {
                return Some(abs);
            }
            depth -= 1;
        }
        pos = abs + 1;
    }
    None
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let at = tag.find(name)?;
    let rest = &tag[at + name.len()..];
    let rest = rest.trim_start_matches([' ', '=', ':']);
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let rest = &rest[quote.len_utf8()..];
    let end = rest.find(quote)?;
    Some(&rest[..end])
}

/// `HH:MM:SS.mmm`, `MM:SS.fff`, `SS.fff` or `12.3s` → seconds.
fn parse_time(text: &str) -> Option<f64> {
    let text = text.trim().trim_end_matches('s').replace(',', ".");
    let parts: Vec<f64> = text
        .split(':')
        .map(|p| p.trim().parse::<f64>())
        .collect::<Result<_, _>>()
        .ok()?;
    let seconds = match parts.as_slice() {
        [h, m, s] => h * 3600.0 + m * 60.0 + s,
        [m, s] => m * 60.0 + s,
        [s] => *s,
        _ => return None,
    };
    seconds.is_finite().then_some(seconds)
}

fn decode_entities(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

/// `mm:ss`, `mm:ss.xx`, `mm:ss.xxx`, `mm:ss:xx` → seconds.
fn parse_stamp(s: &str) -> Option<f64> {
    let s = s.trim();
    let (min, rest) = s.split_once(':')?;
    let min: u32 = min.trim().parse().ok()?;
    let (sec, frac) = match rest.find(['.', ':']) {
        Some(i) => (&rest[..i], Some(&rest[i + 1..])),
        None => (rest, None),
    };
    if sec.is_empty() || !sec.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let sec: u32 = sec.parse().ok()?;
    let frac_s = match frac {
        Some(f) if !f.is_empty() => {
            if !f.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let v: f64 = f.parse().ok()?;
            v / 10f64.powi(f.len() as i32)
        }
        _ => 0.0,
    };
    Some(min as f64 * 60.0 + sec as f64 + frac_s)
}

/// Split a line body into its plain text and enhanced-LRC word timings.
/// A tag that is not a stamp is kept as literal text.
fn parse_words(body: &str, line_time: f64) -> (String, Vec<LyricWord>) {
    fn flush(word: LyricWord, out: &mut Vec<LyricWord>) {
        let text = word.text.trim().to_string();
        if !text.is_empty() {
            out.push(LyricWord {
                time_s: word.time_s,
                end_s: word.end_s,
                text,
            });
        }
    }
    let mut words: Vec<LyricWord> = Vec::new();
    let mut pending: Option<LyricWord> = None;
    let mut timed = false;
    let mut rest = body;
    while let Some(open) = rest.find('<') {
        let before = &rest[..open];
        if !before.trim().is_empty() {
            match pending.as_mut() {
                Some(word) => word.text.push_str(before),
                None => {
                    pending = Some(LyricWord {
                        time_s: line_time,
                        end_s: None,
                        text: before.to_string(),
                    })
                }
            }
        }
        let Some(close) = rest[open..].find('>').map(|i| open + i) else {
            break;
        };
        let inner = &rest[open + 1..close];
        match parse_stamp(inner) {
            Some(t) => {
                timed = true;
                if let Some(word) = pending.take() {
                    flush(word, &mut words);
                }
                pending = Some(LyricWord {
                    time_s: t,
                    end_s: None,
                    text: String::new(),
                });
            }
            None => {
                // Not a timing: keep the angle-bracketed text as it is.
                let literal = &rest[open..=close];
                match pending.as_mut() {
                    Some(word) => word.text.push_str(literal),
                    None => {
                        pending = Some(LyricWord {
                            time_s: line_time,
                            end_s: None,
                            text: literal.to_string(),
                        })
                    }
                }
            }
        }
        rest = &rest[close + 1..];
    }
    if !rest.is_empty() {
        match pending.as_mut() {
            Some(word) => word.text.push_str(rest),
            None => {
                pending = Some(LyricWord {
                    time_s: line_time,
                    end_s: None,
                    text: rest.to_string(),
                })
            }
        }
    }
    if !timed {
        // Angle brackets without a stamp are plain text.
        return (body.trim().to_string(), Vec::new());
    }
    if let Some(word) = pending {
        flush(word, &mut words);
    }
    if words.is_empty() {
        return (body.trim().to_string(), Vec::new());
    }
    let text = words
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    (text, words)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Test fixtures are original placeholder text, not real song lyrics.
    const SAMPLE: &str = "[ti:Test]\n[ar:Nobody]\n[00:01.00]first line\n[00:05.50][00:20.00]repeat line\n[00:10.250]third <00:10.50>word <00:11.00>timed\n[00:15:00]colon fraction\nno stamp here\n";
    #[test]
    fn lyrics_can_carry_their_pronunciation() {
        let mut lyrics = Lyrics::plain("ありがとう\n사랑해\nhello");
        lyrics.romanize(true);
        assert_eq!(lyrics.lines[0].roman, "arigatou");
        assert_eq!(lyrics.lines[1].roman, "sa rang hae");
        assert_eq!(lyrics.lines[2].roman, "");
        lyrics.romanize(false);
        assert!(lyrics.lines.iter().all(|l| l.roman.is_empty()));
    }

    #[test]
    fn parses_multiple_formats() {
        let l = parse_lrc(SAMPLE);
        assert!(l.synced);
        let times: Vec<f64> = l.lines.iter().map(|x| x.time_s).collect();
        assert_eq!(times, vec![1.0, 5.5, 10.25, 15.0, 20.0]);
        assert_eq!(l.lines[2].text, "third word timed");
        assert_eq!(l.lines[1].text, "repeat line");
        assert_eq!(l.lines[4].text, "repeat line");
    }

    #[test]
    fn index_lookup() {
        let l = parse_lrc(SAMPLE);
        assert_eq!(l.line_index_at(0.5), None);
        assert_eq!(l.line_index_at(1.0), Some(0));
        assert_eq!(l.line_index_at(7.0), Some(1));
        assert_eq!(l.line_index_at(999.0), Some(4));
        let p = l.line_progress(0, 3.25);
        assert!((p - 0.5).abs() < 1e-6);
        assert_eq!(l.line_at(5.5), Some("repeat line"));
        assert_eq!(l.line_at(0.2), None);
    }

    #[test]
    fn a_plain_line_fills_by_its_words_proportionally() {
        let near = parse_lrc("[00:00.00]aaaa bbbb\n[00:04.00]c");
        let est = 2.0 * EST_WORD_S + EST_PAD_S;
        let half = near.sung(0, est * 0.5).unwrap();
        assert!((half[0].1 - 1.0).abs() < 0.01, "{:?}", half[0]);
        assert!(half[1].1 < 0.01);
        let later = near.sung(0, est * 0.75).unwrap();
        assert!((later[1].1 - 0.5).abs() < 0.01, "{:?}", later[1]);
        let done = near.sung(0, 4.0).unwrap();
        assert_eq!(done[1].1, 1.0, "the fill ends with the sung words");
        let far = parse_lrc("[00:00.00]aaaa bbbb\n[00:10.00]c");
        let capped = far.sung(0, 3.0).unwrap();
        assert!((capped[1].1 - 1.0).abs() < 0.01, "{:?}", capped[1]);
    }

    #[test]
    fn a_ttml_sheet_keeps_its_word_times() {
        let src = r#"<?xml version="1.0" encoding="UTF-8"?>
<tt xmlns="http://www.w3.org/ns/ttml" itunes:timing="Word"><body><div>
<p begin="00:12.34" end="00:15.00"><span begin="00:12.34">Senyum </span><span begin="00:12.90">bahagia </span><span begin="00:13.60">selalu</span></p>
<p begin="00:16.00" end="00:18.00"><span begin="00:16.00">Baris &amp; kedua</span></p>
</div></body></tt>"#;
        let l = parse_ttml(src);
        assert_eq!(l.lines.len(), 2);
        assert!((l.lines[0].time_s - 12.34).abs() < 1e-6);
        assert_eq!(l.lines[0].text, "Senyum bahagia selalu");
        assert_eq!(l.lines[0].words.len(), 3);
        assert!((l.lines[0].words[2].time_s - 13.60).abs() < 1e-6);
        assert_eq!(l.lines[1].text, "Baris & kedua");
    }

    #[test]
    fn a_ttml_line_drops_translations_and_joins_syllables() {
        let src = r#"<p begin="24.0"><span begin="24.1">&apos;Cause</span> <span begin="24.2">he</span> <span begin="24.3">was</span> <span begin="24.4">an</span> <span begin="24.5">an</span>
<span begin="24.6">gel</span><span ttm:role="x-translation" xml:lang="zh-CN">因为</span><span ttm:role="x-bg" begin="24.7">hmm</span></p>"#;
        let l = parse_ttml(src);
        let line = &l.lines[0];
        assert_eq!(line.text, "'Cause he was an angel");
        assert_eq!(line.words.len(), 5);
        assert_eq!(line.words[4].text, "angel");
        assert!((line.words[4].time_s - 24.5).abs() < 1e-6);
        assert!(!line.text.contains('因'));
    }

    #[test]
    fn a_nested_background_span_is_dropped_whole() {
        let src = r#"<p begin="1.0"><span begin="1.0">a</span> <span ttm:role="x-bg"><span begin="1.1">(b</span> <span begin="1.2">c)</span></span> <span begin="1.3">d</span></p>"#;
        let l = parse_ttml(src);
        assert_eq!(l.lines[0].text, "a d");
        assert_eq!(l.lines[0].words.len(), 2);
        assert_eq!(l.lines[0].bg.len(), 2, "the background stays, separately");
        assert_eq!(l.lines[0].bg[0].text, "(b");
    }

    #[test]
    fn a_ttml_line_without_spans_is_line_level() {
        let l = parse_ttml("<p begin=\"01:02.50\">just these words</p>");
        assert_eq!(l.lines.len(), 1);
        assert_eq!(l.lines[0].text, "just these words");
        assert!(l.lines[0].words.is_empty());
    }

    #[test]
    fn a_long_blank_is_a_break_and_a_short_one_is_not() {
        let l =
            parse_lrc("[00:01.00]a\n[00:05.00]\n[00:12.00]b\n[00:13.00]\n[00:13.50]c\n[00:14.00]d");
        assert_eq!(l.break_at(6.0), Some(1), "seven seconds of melody");
        assert_eq!(l.scroll_index_at(6.0), Some(1));
        assert_eq!(l.break_at(13.2), None, "half a second is spacing");
        assert_eq!(l.scroll_index_at(13.2), Some(2), "keeps the sung line");
        assert_eq!(l.break_at(2.0), None);
    }

    #[test]
    fn a_blank_stanza_keeps_the_previous_line_active() {
        let l = parse_lrc("[00:01.00]a\n[00:02.00]b\n[00:03.00]\n[00:04.00]c\n[00:05.00]d");
        assert_eq!(l.line_index_at(3.5), Some(2), "the break itself is active");
        assert_eq!(l.display_index_at(3.5), Some(1), "but b stays lit");
        assert_eq!(l.display_index_at(4.0), Some(3));
        assert_eq!(l.display_index_at(0.5), None);
    }

    #[test]
    fn offset_applies() {
        let l = parse_lrc("[offset:+500]\n[00:02.00]a\n");
        assert!((l.lines[0].time_s - 1.5).abs() < 1e-9);
    }

    #[test]
    fn plain_text_fallback() {
        let l = parse_lrc("hello\nworld\n");
        assert!(!l.synced);
        assert_eq!(l.lines.len(), 2);
        assert_eq!(l.line_index_at(5.0), None);
    }

    #[test]
    fn rejects_bad_stamps() {
        assert_eq!(parse_stamp("ab:cd"), None);
        assert_eq!(parse_stamp("01:2x"), None);
        assert_eq!(parse_stamp("01:02"), Some(62.0));
    }

    #[test]
    fn keeps_non_timing_angle_brackets() {
        let l = parse_lrc("[00:01.00]a <b> c");
        assert_eq!(l.lines[0].text, "a <b> c");
        assert!(l.lines[0].words.is_empty());
    }

    #[test]
    fn a_ttml_gap_after_end_becomes_a_break() {
        let l = parse_ttml(
            r#"<p begin="10.0" end="13.0">one line</p><p begin="20.0" end="22.0">next line</p>"#,
        );
        assert_eq!(l.lines.len(), 3);
        assert!(l.lines[1].text.is_empty());
        assert!((l.lines[1].time_s - 13.0).abs() < 1e-6);
        assert_eq!(l.cue_at(15.0), Some(Cue::Break(1)));
        assert_eq!(l.display_index_at(15.0), Some(0));
        assert_eq!(l.cue_at(11.0), Some(Cue::Line(0)));
        assert_eq!(l.cue_at(21.0), Some(Cue::Line(2)));
        assert_eq!(l.scroll_index_at(15.0), Some(1));
    }

    #[test]
    fn a_long_lrc_pause_becomes_a_break_without_a_blank_row() {
        let l = parse_lrc("[00:00.00]one two\n[00:12.00]next");
        assert_eq!(l.lines.len(), 3, "{:?}", l.lines);
        assert!(l.lines[1].text.is_empty());
        let end = 2.0 * EST_WORD_S + EST_PAD_S;
        assert!((l.lines[1].time_s - end).abs() < 1e-6);
        assert_eq!(l.cue_at(5.0), Some(Cue::Break(1)));
        assert_eq!(l.cue_at(end - 0.5), Some(Cue::Line(0)));
        assert_eq!(l.cue_at(12.0), Some(Cue::Line(2)));
    }

    #[test]
    fn a_normal_lrc_line_gets_no_inferred_break() {
        let l = parse_lrc("[00:00.00]one two\n[00:04.00]next");
        assert_eq!(l.lines.len(), 2);
        assert_eq!(l.cue_at(2.0), Some(Cue::Line(0)));
    }

    #[test]
    fn parentheses_move_to_background_vocals() {
        let l = parse_lrc("[00:01.00]hello (soft echo) world\n[00:06.00]next");
        assert_eq!(l.lines[0].text, "hello world");
        let bg: Vec<&str> = l.lines[0].bg.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(bg, vec!["soft", "echo"]);
        assert!(l.lines[0].bg[0].time_s >= 1.0);
        assert!(l.lines[0].bg[0].time_s < l.lines[0].bg[1].time_s);
        let p = Lyrics::plain("a (b c) d");
        assert_eq!(p.lines[0].text, "a d");
        let bg: Vec<&str> = p.lines[0].bg.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(bg, vec!["b", "c"]);
    }

    #[test]
    fn enhanced_lrc_parenthetical_words_keep_their_times() {
        let l =
            parse_lrc("[00:10.00]<00:10.00>hello <00:11.00>(echo <00:12.00>now) <00:13.00>world");
        let line = &l.lines[0];
        assert_eq!(line.text, "hello world");
        let words: Vec<&str> = line.words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(words, vec!["hello", "world"]);
        let bg: Vec<&str> = line.bg.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(bg, vec!["echo", "now"]);
        assert!((line.words[1].time_s - 13.0).abs() < 1e-6);
        assert!((line.bg[0].time_s - 11.0).abs() < 1e-6);
    }

    #[test]
    fn a_ttml_word_end_stops_its_fill() {
        let l = parse_ttml(
            r#"<p begin="10.0" end="12.0"><span begin="10.0" end="10.5">a</span> <span begin="11.0" end="11.5">b</span></p><p begin="20.0" end="22.0">x</p>"#,
        );
        let mid = l.sung(0, 11.25).unwrap();
        assert_eq!(mid[0].1, 1.0);
        assert!((mid[1].1 - 0.5).abs() < 0.01, "{:?}", mid);
        let done = l.sung(0, 12.0).unwrap();
        assert_eq!(done[1].1, 1.0);
        assert_eq!(l.cue_at(15.0), Some(Cue::Break(1)));
    }

    #[test]
    fn bg_fill_uses_its_own_times() {
        let l = parse_lrc("[00:01.00]hello (echo now)\n[00:06.00]next");
        assert_eq!(l.lines[0].text, "hello");
        let bg = l.sung_bg(0, 1.1).unwrap();
        assert_eq!(bg[0].0, "echo");
        assert!(bg[0].1 < 1.0);
    }

    #[test]
    fn enhanced_word_timings_are_kept() {
        let l = parse_lrc("[00:10.00]<00:10.00>Senyum <00:12.00>bahagia");
        let line = &l.lines[0];
        assert_eq!(line.text, "Senyum bahagia");
        assert_eq!(line.words.len(), 2);
        assert_eq!(line.words[1].text, "bahagia");
        let fill = l.sung(0, 11.0).unwrap();
        assert!((fill[0].1 - 0.5).abs() < 0.01, "{:?}", fill[0]);
        assert_eq!(fill[1].1, 0.0);
    }
}
