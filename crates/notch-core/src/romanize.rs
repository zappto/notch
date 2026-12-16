//! Pronunciation lines under Japanese and Korean lyrics, the way Apple Music's
//! "Show Pronunciation" writes them (`poni-core/romanize`).
//!
//! Japanese is read from its kana (Hepburn: し → shi, っ doubles the next
//! consonant, ん takes an apostrophe before a vowel). A line with kanji is left
//! alone: its reading needs a morphological dictionary, which is the Japanese
//! readings add-on's job (`addons.rs`, JAPANESE_READINGS). Korean is read
//! syllable by syllable (Revised Romanization, with the sound changes inside a
//! word). Chinese is not read here: pinyin needs its own table.

/// The pronunciation line for `line`, or `None` when there is nothing to read
/// (Latin, digits, punctuation) or the line has kanji.
pub fn line_roman(line: &str) -> Option<String> {
    let (mut kana, mut hangul, mut han) = (false, false, false);
    for c in line.chars() {
        if is_kana(c) {
            kana = true;
        } else if is_hangul(c) {
            hangul = true;
        } else if is_han(c) {
            han = true;
        }
    }
    // Kanji without its reading would leave a half-read line; wait for the
    // dictionary rather than print the kana only.
    if han {
        return None;
    }
    let roman = if kana {
        kana_to_romaji(line)
    } else if hangul {
        korean_line(line)
    } else {
        return None;
    };
    let roman = roman.trim().to_string();
    (!roman.is_empty()).then_some(roman)
}

// ------------------------------------------------------------------ Japanese

fn is_vowel(c: char) -> bool {
    matches!(c, 'a' | 'i' | 'u' | 'e' | 'o')
}

/// Hiragana/katakana (full and half width) to romaji, Hepburn as lyric sites
/// write it. Latin words, digits and spaces pass through; punctuation becomes
/// its ASCII form.
pub fn kana_to_romaji(kana: &str) -> String {
    let chars = normalize(kana);
    let mut out = String::with_capacity(kana.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            'っ' => {
                // Double the next consonant; dropped before a vowel or at the end.
                if let Some((next, _)) = syllable(&chars, i + 1) {
                    if next.starts_with("ch") {
                        out.push('t');
                    } else if let Some(first) = next.chars().next().filter(|c| !is_vowel(*c)) {
                        out.push(first);
                    }
                }
                i += 1;
            }
            'ん' => {
                out.push('n');
                if let Some((next, _)) = syllable(&chars, i + 1) {
                    if next.starts_with(|c: char| is_vowel(c) || c == 'y') {
                        out.push('\'');
                    }
                }
                i += 1;
            }
            'ー' => {
                if let Some(v) = out.chars().last().filter(|c| is_vowel(*c)) {
                    out.push(v);
                }
                i += 1;
            }
            _ => {
                if let Some((roman, len)) = syllable(&chars, i) {
                    out.push_str(&roman);
                    i += len;
                } else {
                    if c.is_whitespace() {
                        out.push(' ');
                    } else if c.is_alphanumeric() {
                        out.extend(c.to_lowercase());
                    } else {
                        push_ascii_punct(&mut out, c);
                    }
                    i += 1;
                }
            }
        }
    }
    out
}

/// The syllable starting at `i` (a kana plus any small kana it combines with)
/// and how many chars it used. `None` for っ, ん, ー and non-kana.
fn syllable(chars: &[char], i: usize) -> Option<(String, usize)> {
    let c = *chars.get(i)?;
    let base = base_roman(c)?;
    if let Some(&small) = chars.get(i + 1) {
        if let Some(combo) = combine(c, base, small) {
            return Some((combo, 2));
        }
    }
    Some((base.to_string(), 1))
}

/// A kana followed by a small ゃゅょ or ぁぃぅぇぉ, when the pair has its own spelling.
fn combine(c: char, base: &str, small: char) -> Option<String> {
    let fixed = match (c, small) {
        ('ふ', 'ぁ') => "fa",
        ('ふ', 'ぃ') => "fi",
        ('ふ', 'ぇ') => "fe",
        ('ふ', 'ぉ') => "fo",
        ('ふ', 'ゃ') => "fya",
        ('ふ', 'ゅ') => "fyu",
        ('ふ', 'ょ') => "fyo",
        ('ゔ', 'ぁ') => "va",
        ('ゔ', 'ぃ') => "vi",
        ('ゔ', 'ぇ') => "ve",
        ('ゔ', 'ぉ') => "vo",
        ('ゔ', 'ゅ') => "vyu",
        ('て', 'ぃ') => "ti",
        ('て', 'ゅ') => "tyu",
        ('で', 'ぃ') => "di",
        ('で', 'ゅ') => "dyu",
        ('と', 'ぅ') => "tu",
        ('ど', 'ぅ') => "du",
        ('う', 'ぁ') => "wa",
        ('う', 'ぃ') => "wi",
        ('う', 'ぇ') => "we",
        ('う', 'ぉ') => "wo",
        ('つ', 'ぁ') => "tsa",
        ('つ', 'ぃ') => "tsi",
        ('つ', 'ぇ') => "tse",
        ('つ', 'ぉ') => "tso",
        ('く', 'ぁ') => "kwa",
        ('く', 'ぃ') => "kwi",
        ('く', 'ぇ') => "kwe",
        ('く', 'ぉ') => "kwo",
        ('ぐ', 'ぁ') => "gwa",
        ('す', 'ぃ') => "si",
        ('ず', 'ぃ') => "zi",
        ('い', 'ぇ') => "ye",
        _ => "",
    };
    if !fixed.is_empty() {
        return Some(fixed.to_string());
    }
    // き + ゃ -> kya, し + ゃ -> sha, ち + ぇ -> che, ...
    let vowel = match small {
        'ゃ' => "a",
        'ゅ' => "u",
        'ょ' => "o",
        'ぇ' => "e",
        _ => return None,
    };
    let stem = base.strip_suffix('i').filter(|s| !s.is_empty())?;
    if matches!(stem, "sh" | "ch" | "j") {
        Some(format!("{stem}{vowel}"))
    } else {
        Some(format!("{stem}y{vowel}"))
    }
}

/// Romaji for one hiragana (after `normalize`). `None` for っ, ん, ー and non-kana.
fn base_roman(c: char) -> Option<&'static str> {
    const TABLE: [&str; 86] = [
        "a", "a", "i", "i", "u", "u", "e", "e", "o", "o", // ぁ-お
        "ka", "ga", "ki", "gi", "ku", "gu", "ke", "ge", "ko", "go", // か-ご
        "sa", "za", "shi", "ji", "su", "zu", "se", "ze", "so", "zo", // さ-ぞ
        "ta", "da", "chi", "ji", "", "tsu", "zu", "te", "de", "to", "do", // た-ど
        "na", "ni", "nu", "ne", "no", // な-の
        "ha", "ba", "pa", "hi", "bi", "pi", "fu", "bu", "pu", "he", "be", "pe", "ho", "bo",
        "po", // は-ぽ
        "ma", "mi", "mu", "me", "mo", // ま-も
        "ya", "ya", "yu", "yu", "yo", "yo", // ゃ-よ
        "ra", "ri", "ru", "re", "ro", // ら-ろ
        "wa", "wa", "wi", "we", "wo", "", "vu", "ka", "ke", // ゎ-ゖ
    ];
    match c {
        'ヷ' => Some("va"),
        'ヸ' => Some("vi"),
        'ヹ' => Some("ve"),
        'ヺ' => Some("vo"),
        'ゟ' => Some("yori"),
        'ヿ' => Some("koto"),
        '\u{3041}'..='\u{3096}' => {
            let r = TABLE[c as usize - 0x3041];
            (!r.is_empty()).then_some(r)
        }
        _ => None,
    }
}

/// Half-width katakana to full width, voicing marks merged into the kana,
/// iteration marks expanded, then katakana to hiragana (ー and ヷ-ヺ stay).
fn normalize(s: &str) -> Vec<char> {
    const HALF: &str = "ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワン";
    // Small katakana for Ainu (U+31F0-U+31FF), read as the full-size kana.
    const AINU: &str = "クシストヌハヒフヘホムラリルレロ";
    let mut out: Vec<char> = Vec::with_capacity(s.len());
    for c in s.chars() {
        let c = match c {
            '\u{FF66}'..='\u{FF9D}' => HALF.chars().nth(c as usize - 0xFF66).unwrap_or(c),
            '\u{31F0}'..='\u{31FF}' => AINU.chars().nth(c as usize - 0x31F0).unwrap_or(c),
            '\u{FF9E}' | '\u{309B}' => '\u{3099}',
            '\u{FF9F}' | '\u{309C}' => '\u{309A}',
            _ => c,
        };
        match c {
            '\u{3099}' | '\u{309A}' => {
                if let Some(last) = out.last_mut() {
                    if let Some(v) = voiced(*last, c == '\u{309A}') {
                        *last = v;
                    }
                }
            }
            'ゝ' | 'ヽ' => {
                if let Some(&p) = out.last() {
                    out.push(p);
                }
            }
            'ゞ' | 'ヾ' => {
                if let Some(&p) = out.last() {
                    out.push(voiced(p, false).unwrap_or(p));
                }
            }
            _ => out.push(c),
        }
    }
    for c in &mut out {
        if let '\u{30A1}'..='\u{30F6}' = *c {
            *c = char::from_u32(*c as u32 - 0x60).unwrap_or(*c);
        }
    }
    out
}

/// The voiced (゛) or semi-voiced (゜) form of a kana, in the same script.
fn voiced(c: char, semi: bool) -> Option<char> {
    let kata = matches!(c, '\u{30A1}'..='\u{30F6}');
    let h = if kata {
        char::from_u32(c as u32 - 0x60)?
    } else {
        c
    };
    let v = match (h, semi) {
        (
            'か' | 'き' | 'く' | 'け' | 'こ' | 'さ' | 'し' | 'す' | 'せ' | 'そ' | 'た' | 'ち'
            | 'つ' | 'て' | 'と',
            false,
        ) => char::from_u32(h as u32 + 1)?,
        ('は' | 'ひ' | 'ふ' | 'へ' | 'ほ', _) => char::from_u32(h as u32 + 1 + semi as u32)?,
        ('う', false) => 'ゔ',
        ('わ', false) if kata => return Some('ヷ'),
        ('ゐ', false) if kata => return Some('ヸ'),
        ('ゑ', false) if kata => return Some('ヹ'),
        ('を', false) if kata => return Some('ヺ'),
        _ => return None,
    };
    if kata {
        char::from_u32(v as u32 + 0x60)
    } else {
        Some(v)
    }
}

// -------------------------------------------------------------------- Korean

const INITIAL: [&str; 19] = [
    "g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t", "p",
    "h",
];
const VOWEL: [&str; 21] = [
    "a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo", "we",
    "wi", "yu", "eu", "ui", "i",
];
/// Compatibility jamo consonants (ㄱ-ㅎ, U+3131-U+314E) written alone, as in ㅋㅋ.
const LONE_CONSONANT: [&str; 30] = [
    "k", "kk", "ks", "n", "nj", "nh", "t", "tt", "l", "lk", "lm", "lb", "ls", "lt", "lp", "lh",
    "m", "p", "pp", "ps", "s", "ss", "ng", "j", "jj", "ch", "k", "t", "p", "h",
];

const I_N: usize = 2; // ㄴ
const I_R: usize = 5; // ㄹ
const I_M: usize = 6; // ㅁ
const I_SILENT: usize = 11; // ㅇ
const V_I: usize = 20; // ㅣ

/// How a final consonant sounds before another consonant or at the end of a word.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Coda {
    K,
    T,
    P,
    N,
    L,
    M,
    Ng,
}

impl Coda {
    fn roman(self) -> &'static str {
        match self {
            Coda::K => "k",
            Coda::T => "t",
            Coda::P => "p",
            Coda::N => "n",
            Coda::L => "l",
            Coda::M => "m",
            Coda::Ng => "ng",
        }
    }

    /// k/t/p before ㄴ, ㅁ (or ㄹ) become ng/n/m.
    fn nasal(self) -> Coda {
        match self {
            Coda::K => Coda::Ng,
            Coda::T => Coda::N,
            Coda::P => Coda::M,
            other => other,
        }
    }
}

/// Final consonant index (1..=27) to its sound: ㄷㅅㅆㅈㅊㅌㅎ -> t, ㄱㄲㅋ -> k, ㅂㅍ -> p;
/// double finals keep one of their two.
fn coda(t: usize) -> Coda {
    const CODA: [Coda; 28] = [
        Coda::T, // (no final)
        Coda::K,
        Coda::K,
        Coda::K, // ㄱ ㄲ ㄳ
        Coda::N,
        Coda::N,
        Coda::N, // ㄴ ㄵ ㄶ
        Coda::T, // ㄷ
        Coda::L, // ㄹ
        Coda::K,
        Coda::M,
        Coda::L,
        Coda::L,
        Coda::L,
        Coda::P,
        Coda::L, // ㄺ ㄻ ㄼ ㄽ ㄾ ㄿ ㅀ
        Coda::M, // ㅁ
        Coda::P,
        Coda::P, // ㅂ ㅄ
        Coda::T,
        Coda::T,  // ㅅ ㅆ
        Coda::Ng, // ㅇ
        Coda::T,
        Coda::T, // ㅈ ㅊ
        Coda::K,
        Coda::T,
        Coda::P,
        Coda::T, // ㅋ ㅌ ㅍ ㅎ
    ];
    CODA[t]
}

/// Before a vowel (silent ㅇ): what stays as the final and which initial moves on.
/// ㅇ never moves; ㅎ disappears (좋아 -> jo a); double finals split (닭이 -> dal gi).
fn liaison(t: usize) -> (&'static str, Option<&'static str>) {
    match t {
        1 => ("", Some("g")),
        2 => ("", Some("kk")),
        3 => ("k", Some("s")),
        4 => ("", Some("n")),
        5 => ("n", Some("j")),
        6 => ("", Some("n")),
        7 => ("", Some("d")),
        8 => ("", Some("r")),
        9 => ("l", Some("g")),
        10 => ("l", Some("m")),
        11 => ("l", Some("b")),
        12 => ("l", Some("s")),
        13 => ("l", Some("t")),
        14 => ("l", Some("p")),
        15 => ("", Some("r")),
        16 => ("", Some("m")),
        17 => ("", Some("b")),
        18 => ("p", Some("s")),
        19 => ("", Some("s")),
        20 => ("", Some("ss")),
        21 => ("ng", None),
        22 => ("", Some("j")),
        23 => ("", Some("ch")),
        24 => ("", Some("k")),
        25 => ("", Some("t")),
        26 => ("", Some("p")),
        _ => ("", None),
    }
}

#[derive(Clone, Copy)]
enum Unit {
    /// Initial, vowel and final indexes of a syllable (final 0 = none).
    Syllable(usize, usize, usize),
    /// A lone jamo (ㅋ, ㅠ) or one we can't read: written as is, no sound changes.
    Lone(&'static str),
}

/// Romanize one run of Hangul: syllables separated by single spaces.
fn word_roman(word: &str) -> String {
    let units = units(word);
    let mut parts: Vec<String> = Vec::with_capacity(units.len());
    // The initial a final consonant moved onto (or changed) for the next syllable.
    let mut carried: Option<&'static str> = None;
    for (i, unit) in units.iter().enumerate() {
        let (l, v, t) = match *unit {
            Unit::Syllable(l, v, t) => (l, v, t),
            Unit::Lone(s) => {
                carried = None;
                if !s.is_empty() {
                    parts.push(s.to_string());
                }
                continue;
            }
        };
        let initial = carried.take().unwrap_or(INITIAL[l]);
        let next = match units.get(i + 1) {
            Some(&Unit::Syllable(nl, nv, _)) => Some((nl, nv)),
            _ => None,
        };
        let fin = match (t, next) {
            (0, _) => "",
            (_, None) => coda(t).roman(),
            (_, Some((I_SILENT, nv))) => {
                let (stay, moved) = liaison(t);
                // ㄷ, ㅌ before 이 become j, ch (같이 -> ga chi).
                carried = match moved {
                    Some("d") if nv == V_I => Some("j"),
                    Some("t") if nv == V_I => Some("ch"),
                    other => other,
                };
                stay
            }
            (_, Some((nl, _))) => {
                let mut c = coda(t);
                if t == 9 && nl == 0 {
                    c = Coda::L; // ㄺ before ㄱ: 읽고 -> il go
                }
                match (c, nl) {
                    (_, I_N | I_M) => {
                        c = c.nasal();
                        if c == Coda::L && nl == I_N {
                            carried = Some("l"); // 설날 -> seol lal
                        }
                    }
                    (Coda::L, I_R) => carried = Some("l"), // 빨리 -> ppal li
                    (Coda::N, I_R) => {
                        c = Coda::L; // 신라 -> sil la
                        carried = Some("l");
                    }
                    (_, I_R) => {
                        c = c.nasal(); // 종로 -> jong no, 국립 -> gung nip
                        carried = Some("n");
                    }
                    _ => {}
                }
                c.roman()
            }
        };
        parts.push(format!("{initial}{}{fin}", VOWEL[v]));
    }
    parts.join(" ")
}

/// Syllables (precomposed, or composed from conjoining jamo) and lone jamo.
fn units(word: &str) -> Vec<Unit> {
    let chars: Vec<char> = word.chars().collect();
    let mut out = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i] as usize;
        i += 1;
        match c {
            0xAC00..=0xD7A3 => {
                let s = c - 0xAC00;
                out.push(Unit::Syllable(s / 588, s % 588 / 28, s % 28));
            }
            0x1100..=0x1112 if matches!(chars.get(i), Some(&v) if ('\u{1161}'..='\u{1175}').contains(&v)) =>
            {
                let v = chars[i] as usize - 0x1161;
                i += 1;
                let mut t = 0;
                if let Some(&f) = chars
                    .get(i)
                    .filter(|f| ('\u{11A8}'..='\u{11C2}').contains(*f))
                {
                    t = f as usize - 0x11A7;
                    i += 1;
                }
                out.push(Unit::Syllable(c - 0x1100, v, t));
            }
            0x3131..=0x314E => out.push(Unit::Lone(LONE_CONSONANT[c - 0x3131])),
            0x314F..=0x3163 => out.push(Unit::Lone(VOWEL[c - 0x314F])),
            _ => out.push(Unit::Lone("")),
        }
    }
    out
}

/// A whole Korean line: Hangul runs read, everything else (Latin, punctuation)
/// kept as written, words one space apart.
fn korean_line(line: &str) -> String {
    let mut out = String::new();
    let mut run = String::new();
    for c in line.chars() {
        if is_hangul(c) {
            run.push(c);
            continue;
        }
        if !run.is_empty() {
            push_word(&mut out, &run);
            run.clear();
        }
        out.push(c);
    }
    if !run.is_empty() {
        push_word(&mut out, &run);
    }
    out
}

fn push_word(out: &mut String, run: &str) {
    if !out.is_empty() && !out.ends_with(char::is_whitespace) {
        out.push(' ');
    }
    out.push_str(&word_roman(run));
}

// ---------------------------------------------------------------- character classes

fn is_kana(c: char) -> bool {
    matches!(c,
        '\u{3041}'..='\u{3096}' | '\u{3099}'..='\u{309F}' | '\u{30A1}'..='\u{30FA}'
        | '\u{30FC}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' | '\u{FF66}'..='\u{FF9F}')
}

fn is_hangul(c: char) -> bool {
    matches!(c,
        '\u{AC00}'..='\u{D7A3}' | '\u{1100}'..='\u{11FF}' | '\u{3131}'..='\u{318E}'
        | '\u{A960}'..='\u{A97F}' | '\u{D7B0}'..='\u{D7FF}')
}

/// CJK ideographs (all blocks) plus 々 〆 〇.
fn is_han(c: char) -> bool {
    matches!(c,
        '\u{3005}'..='\u{3007}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{2FFFD}' | '\u{30000}'..='\u{3FFFD}')
}

/// Append how punctuation reads: full width to ASCII (、→ , 。→ .), CJK quotes
/// and brackets to ASCII ones, middle dots dropped, ASCII kept, other symbols
/// (♪, emoji) dropped.
fn push_ascii_punct(out: &mut String, c: char) {
    let s = match c {
        '、' | '，' | '､' | '﹐' | '﹑' => ",",
        '。' | '．' | '｡' | '﹒' => ".",
        '「' | '」' | '『' | '』' | '“' | '”' | '„' | '〝' | '〞' | '〟' | '｢' | '｣' | '《'
        | '》' | '〈' | '〉' | '«' | '»' => "\"",
        '‘' | '’' | '‚' => "'",
        '【' | '〔' | '〖' | '〘' | '〚' => "[",
        '】' | '〕' | '〗' | '〙' | '〛' => "]",
        '…' | '⋯' => "...",
        '‥' => "..",
        '〜' | '～' | '〰' => "~",
        '—' | '–' | '―' | '‐' | '‑' | '‒' | '−' => "-",
        '・' | '･' | '·' | '•' => "",
        '\u{FF01}'..='\u{FF5E}' => {
            out.extend(char::from_u32(c as u32 - 0xFEE0));
            return;
        }
        _ if c.is_ascii() => {
            out.push(c);
            return;
        }
        _ => "",
    };
    out.push_str(s);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(s: &str) -> String {
        kana_to_romaji(s)
    }

    #[test]
    fn kana_basic_hepburn() {
        assert_eq!(r("ありがとう"), "arigatou");
        assert_eq!(r("しちつふじ"), "shichitsufuji");
        assert_eq!(r("ずっと"), "zutto");
        assert_eq!(r("きょう"), "kyou");
        assert_eq!(r("しんぶん"), "shinbun");
        assert_eq!(r("れんあい"), "ren'ai");
        assert_eq!(r("ラーメン"), "raamen");
        assert_eq!(r("ファン"), "fan");
        assert_eq!(r("ﾗｰﾒﾝ"), "raamen");
        assert_eq!(r("ね、ねえ。"), "ne,nee.");
    }

    #[test]
    fn korean_syllables_and_changes() {
        assert_eq!(word_roman("사랑해"), "sa rang hae");
        assert_eq!(word_roman("같이"), "ga chi");
        assert_eq!(word_roman("감사합니다"), "gam sa ham ni da");
        assert_eq!(word_roman("좋아"), "jo a");
        assert_eq!(word_roman("신라"), "sil la");
        assert_eq!(word_roman("ㅋㅋ"), "k k");
    }

    #[test]
    fn a_line_reads_only_when_it_can() {
        assert_eq!(line_roman("ありがとう"), Some("arigatou".to_string()));
        assert_eq!(line_roman("사랑해"), Some("sa rang hae".to_string()));
        // Kanji needs the readings dictionary: leave the line alone.
        assert_eq!(line_roman("愛してる"), None);
        assert_eq!(line_roman("just words"), None);
        assert_eq!(line_roman("♪ ♪"), None);
    }

    #[test]
    fn a_korean_line_keeps_its_latin_words() {
        assert_eq!(korean_line("I love 너"), "I love neo");
    }
}
