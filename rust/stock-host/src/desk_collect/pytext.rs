//! Python text rules the market-data axes share, reproduced where their Python sources called the
//! standard library: `html.unescape`, the `<[^>]+>` tag strip, `\s+` runs, and
//! `email.utils.parsedate_to_datetime` (RFC 2822 dates of Naver `pubDate` and RSS items).
//!
//! # `html.unescape` subset
//!
//! The numeric references follow CPython exactly (the invalid-reference table, surrogates and
//! out-of-range values to U+FFFD, the invalid code points removed). The named references are the
//! HTML 4 set (252 names, `name2codepoint`), `&apos;`, the 106 legacy names Python resolves
//! without a semicolon (`&amp`, `&copy2026` → `©2026`, the longest-prefix rule) and their `;`
//! forms (`&COPY;`) — 365 entries generated from CPython's `html.entities`. A name only the
//! HTML 5 table holds (`&NewLine;`, `&hyphen;` …) stays as written, where Python would decode it —
//! the one documented difference (the feeds and the Naver titles use the HTML 4 names).
//!
//! # RFC 2822 dates
//!
//! [`parsedate_to_datetime`] is `email._parseaddr._parsedate_tz` statement for statement (the
//! day-name skip, the RFC 850 form, the day/month swap, two-digit years, `.`-separated clocks, the
//! named zones, `-0000` and an unknown zone as a naive time) followed by `datetime(...)`'s range
//! checks. Integers are ASCII digits (Python's `int()` also reads other scripts' digits).

use chrono::{NaiveDate, NaiveDateTime};

use crate::legacy_import::py::is_py_space;

/// `html.unescape(text)` (module doc: the named-reference subset).
pub fn html_unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < chars.len() {
        if chars[at] != '&' {
            out.push(chars[at]);
            at += 1;
            continue;
        }
        match charref(&chars[at + 1..]) {
            Some((consumed, replacement)) => {
                out.push_str(&replacement);
                at += 1 + consumed;
            }
            None => {
                out.push('&');
                at += 1;
            }
        }
    }
    out
}

/// One reference after `&` (`html._charref`): the characters it consumed and its replacement;
/// `None` where the pattern does not match.
fn charref(rest: &[char]) -> Option<(usize, String)> {
    if rest.first() == Some(&'#') {
        let hex = matches!(rest.get(1), Some('x' | 'X'));
        let start = if hex { 2 } else { 1 };
        let digits = rest[start.min(rest.len())..]
            .iter()
            .take_while(|ch| {
                if hex {
                    ch.is_ascii_hexdigit()
                } else {
                    ch.is_ascii_digit()
                }
            })
            .count();
        if digits == 0 {
            return None;
        }
        let radix: u64 = if hex { 16 } else { 10 };
        let number = rest[start..start + digits].iter().fold(0_u64, |acc, ch| {
            acc.saturating_mul(radix)
                .saturating_add(u64::from(ch.to_digit(16).unwrap_or(0)))
        });
        let mut consumed = start + digits;
        if rest.get(consumed) == Some(&';') {
            consumed += 1;
        }
        return Some((consumed, numeric_reference(number)));
    }
    let name_len = rest
        .iter()
        .take(32)
        .take_while(|ch| !matches!(ch, '\t' | '\n' | '\u{0c}' | ' ' | '<' | '&' | '#' | ';'))
        .count();
    if name_len == 0 {
        return None;
    }
    let mut consumed = name_len;
    if rest.get(consumed) == Some(&';') {
        consumed += 1;
    }
    let name: String = rest[..consumed].iter().collect();
    if let Some(value) = named(&name) {
        return Some((consumed, value.to_owned()));
    }
    // The longest name the table holds as a prefix (only the legacy names lack a semicolon).
    let chars: Vec<char> = name.chars().collect();
    for length in (2..chars.len()).rev() {
        let prefix: String = chars[..length].iter().collect();
        if let Some(value) = named(&prefix) {
            let tail: String = chars[length..].iter().collect();
            return Some((consumed, format!("{value}{tail}")));
        }
    }
    Some((consumed, format!("&{name}")))
}

/// `_replace_charref` for a numeric reference.
fn numeric_reference(number: u64) -> String {
    if let Some(replacement) = invalid_charref(number) {
        return replacement.to_owned();
    }
    if (0xD800..=0xDFFF).contains(&number) || number > 0x10_FFFF {
        return "\u{fffd}".to_owned();
    }
    let invalid = matches!(number, 0x1..=0x8 | 0xb | 0xe..=0x1f | 0x7f..=0x9f | 0xFDD0..=0xFDEF)
        || (number & 0xFFFE) == 0xFFFE;
    if invalid {
        return String::new();
    }
    u32::try_from(number)
        .ok()
        .and_then(char::from_u32)
        .map_or_else(|| "\u{fffd}".to_owned(), String::from)
}

/// `html._invalid_charrefs`.
fn invalid_charref(number: u64) -> Option<&'static str> {
    Some(match number {
        0x00 => "\u{fffd}",
        0x0d => "\r",
        0x80 => "\u{20ac}",
        0x81 => "\u{81}",
        0x82 => "\u{201a}",
        0x83 => "\u{0192}",
        0x84 => "\u{201e}",
        0x85 => "\u{2026}",
        0x86 => "\u{2020}",
        0x87 => "\u{2021}",
        0x88 => "\u{02c6}",
        0x89 => "\u{2030}",
        0x8a => "\u{0160}",
        0x8b => "\u{2039}",
        0x8c => "\u{0152}",
        0x8d => "\u{8d}",
        0x8e => "\u{017d}",
        0x8f => "\u{8f}",
        0x90 => "\u{90}",
        0x91 => "\u{2018}",
        0x92 => "\u{2019}",
        0x93 => "\u{201c}",
        0x94 => "\u{201d}",
        0x95 => "\u{2022}",
        0x96 => "\u{2013}",
        0x97 => "\u{2014}",
        0x98 => "\u{02dc}",
        0x99 => "\u{2122}",
        0x9a => "\u{0161}",
        0x9b => "\u{203a}",
        0x9c => "\u{0153}",
        0x9d => "\u{9d}",
        0x9e => "\u{017e}",
        0x9f => "\u{0178}",
        _ => return None,
    })
}

fn named(name: &str) -> Option<&'static str> {
    NAMED
        .binary_search_by(|(key, _)| key.as_bytes().cmp(name.as_bytes()))
        .ok()
        .map(|at| NAMED[at].1)
}

/// `re.sub(r"<[^>]+>", replacement, text)`: every `<` … `>` span with at least one character
/// between them.
pub fn strip_tags(text: &str, replacement: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < chars.len() {
        if chars[at] == '<'
            && let Some(close) = chars[at + 1..].iter().position(|ch| *ch == '>')
            && close > 0
        {
            out.push_str(replacement);
            at += close + 2;
            continue;
        }
        out.push(chars[at]);
        at += 1;
    }
    out
}

/// `re.sub(r"\s+", replacement, text)` (Python's `\s` = `str.isspace`).
pub fn replace_space_runs(text: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_run = false;
    for ch in text.chars() {
        if is_py_space(ch) {
            if !in_run {
                out.push_str(replacement);
                in_run = true;
            }
        } else {
            out.push(ch);
            in_run = false;
        }
    }
    out
}

/// Python `str.split()` (no argument): the runs between whitespace, empties dropped.
pub fn py_split(text: &str) -> Vec<&str> {
    text.split(is_py_space)
        .filter(|part| !part.is_empty())
        .collect()
}

/// Python `int(text)` for ASCII digits: surrounding whitespace, one sign, `_` between digits.
pub fn py_int(text: &str) -> Option<i64> {
    let text = text.trim_matches(is_py_space);
    let (negative, digits) = match text.as_bytes().first()? {
        b'-' => (true, &text[1..]),
        b'+' => (false, &text[1..]),
        _ => (false, text),
    };
    let bytes = digits.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_digit() || !bytes[bytes.len() - 1].is_ascii_digit() {
        return None;
    }
    let mut value: i64 = 0;
    let mut previous_underscore = false;
    for byte in bytes {
        if *byte == b'_' {
            if previous_underscore {
                return None;
            }
            previous_underscore = true;
            continue;
        }
        if !byte.is_ascii_digit() {
            return None;
        }
        previous_underscore = false;
        value = value.checked_mul(10)?.checked_add(i64::from(byte - b'0'))?;
    }
    Some(if negative { -value } else { value })
}

/// A `datetime` as Python built it: the wall time and, when aware, its UTC offset in seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PyDateTime {
    /// The wall time.
    pub local: NaiveDateTime,
    /// The offset east of UTC in seconds; `None` = a naive time.
    pub offset_secs: Option<i32>,
}

impl PyDateTime {
    /// `datetime.isoformat()`: microseconds only when non-zero, the offset as `±HH:MM[:SS]`.
    pub fn isoformat(&self) -> String {
        let micros = self.local.and_utc().timestamp_subsec_micros();
        let mut text = if micros == 0 {
            self.local.format("%Y-%m-%dT%H:%M:%S").to_string()
        } else {
            self.local.format("%Y-%m-%dT%H:%M:%S%.6f").to_string()
        };
        if let Some(offset) = self.offset_secs {
            let sign = if offset < 0 { '-' } else { '+' };
            let magnitude = offset.unsigned_abs();
            text.push_str(&format!(
                "{sign}{:02}:{:02}",
                magnitude / 3600,
                (magnitude % 3600) / 60
            ));
            if magnitude % 60 != 0 {
                text.push_str(&format!(":{:02}", magnitude % 60));
            }
        }
        text
    }

    /// The instant in µs since the epoch, a naive time read as UTC (`replace(tzinfo=UTC)`).
    pub fn utc_micros(&self) -> i64 {
        self.local.and_utc().timestamp_micros()
            - i64::from(self.offset_secs.unwrap_or(0)) * 1_000_000
    }
}

const DAY_NAMES: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
const MONTH_NAMES: [&str; 24] = [
    "jan",
    "feb",
    "mar",
    "apr",
    "may",
    "jun",
    "jul",
    "aug",
    "sep",
    "oct",
    "nov",
    "dec",
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// `email._parseaddr._timezones`.
fn named_zone(zone: &str) -> Option<i64> {
    Some(match zone {
        "UT" | "UTC" | "GMT" | "Z" => 0,
        "AST" => -400,
        "ADT" | "EDT" => -300,
        "EST" | "CDT" => -500,
        "CST" | "MDT" => -600,
        "MST" | "PDT" => -700,
        "PST" => -800,
        _ => return None,
    })
}

/// `email.utils.parsedate_to_datetime(text)`; `None` where Python raises (`ValueError`).
pub fn parsedate_to_datetime(text: &str) -> Option<PyDateTime> {
    let (fields, offset) = parsedate_tz(text)?;
    let [year, month, day, hour, minute, second] = fields;
    let in_range = |value: i64, low: i64, high: i64| (low..=high).contains(&value);
    if !in_range(year, 1, 9999)
        || !in_range(hour, 0, 23)
        || !in_range(minute, 0, 59)
        || !in_range(second, 0, 59)
    {
        return None;
    }
    let date = NaiveDate::from_ymd_opt(
        i32::try_from(year).ok()?,
        u32::try_from(month).ok()?,
        u32::try_from(day).ok()?,
    )?;
    let local = date.and_hms_opt(
        u32::try_from(hour).ok()?,
        u32::try_from(minute).ok()?,
        u32::try_from(second).ok()?,
    )?;
    let offset_secs = match offset {
        None => None,
        // `datetime.timezone` refuses an offset of a day or more.
        Some(seconds) if seconds.abs() >= 86_400 => return None,
        Some(seconds) => Some(i32::try_from(seconds).ok()?),
    };
    Some(PyDateTime { local, offset_secs })
}

/// `_parsedate_tz(data)`: `[yy, mm, dd, thh, tmm, tss]` and the offset in seconds (`None` for
/// `-0000`, an unknown zone, no zone).
fn parsedate_tz(text: &str) -> Option<([i64; 6], Option<i64>)> {
    let mut data: Vec<String> = py_split(text).into_iter().map(str::to_owned).collect();
    if data.is_empty() {
        return None;
    }
    if data[0].ends_with(',') || DAY_NAMES.contains(&data[0].to_lowercase().as_str()) {
        data.remove(0);
    } else if let Some(comma) = data[0].rfind(',') {
        data[0] = data[0][comma + 1..].to_owned();
    }
    if data.len() == 3 {
        let stuff: Vec<String> = data[0].split('-').map(str::to_owned).collect();
        if stuff.len() == 3 {
            let mut joined = stuff;
            joined.extend(data[1..].iter().cloned());
            data = joined;
        }
    }
    if data.len() == 4 {
        let s = data[3].clone();
        let sign = s.find('+').or_else(|| s.find('-'));
        match sign {
            Some(at) if at > 0 => {
                data.truncate(3);
                data.push(s[..at].to_owned());
                data.push(s[at..].to_owned());
            }
            _ => data.push(String::new()),
        }
    }
    if data.len() < 5 {
        return None;
    }
    data.truncate(5);
    let mut dd = data[0].clone();
    let mut mm = data[1].clone();
    let mut yy = data[2].clone();
    let mut tm = data[3].clone();
    let mut tz = data[4].clone();
    if dd.is_empty() || mm.is_empty() || yy.is_empty() {
        return None;
    }
    mm = mm.to_lowercase();
    if !MONTH_NAMES.contains(&mm.as_str()) {
        let swapped = dd.to_lowercase();
        dd = mm;
        mm = swapped;
        if !MONTH_NAMES.contains(&mm.as_str()) {
            return None;
        }
    }
    let mut month = MONTH_NAMES.iter().position(|name| *name == mm)? as i64 + 1;
    if month > 12 {
        month -= 12;
    }
    if dd.ends_with(',') {
        dd.pop();
    }
    if yy.find(':').is_some_and(|at| at > 0) {
        std::mem::swap(&mut yy, &mut tm);
    }
    if yy.ends_with(',') {
        yy.pop();
        if yy.is_empty() {
            return None;
        }
    }
    if !yy.chars().next().is_some_and(|ch| ch.is_ascii_digit()) {
        std::mem::swap(&mut yy, &mut tz);
    }
    if tm.ends_with(',') {
        tm.pop();
    }
    let parts: Vec<&str> = tm.split(':').collect();
    let (thh, tmm, tss) = match parts.as_slice() {
        [hour, minute] => (*hour, *minute, "0"),
        [hour, minute, second] => (*hour, *minute, *second),
        [single] if single.contains('.') => match single.split('.').collect::<Vec<_>>()[..] {
            [hour, minute] => (hour, minute, "0"),
            [hour, minute, second] => (hour, minute, second),
            _ => return None,
        },
        _ => return None,
    };
    let mut year = py_int(&yy)?;
    let day = py_int(&dd)?;
    let hour = py_int(thh)?;
    let minute = py_int(tmm)?;
    let second = py_int(tss)?;
    if year < 100 {
        year += if year > 68 { 1900 } else { 2000 };
    }
    let zone = tz.to_uppercase();
    let mut offset = named_zone(&zone);
    if offset.is_none() {
        offset = py_int(&zone);
        if offset == Some(0) && zone.starts_with('-') {
            offset = None;
        }
    }
    let offset = offset.map(|raw| {
        if raw == 0 {
            return 0;
        }
        let sign = if raw < 0 { -1 } else { 1 };
        let magnitude = raw.abs();
        sign * ((magnitude / 100) * 3600 + (magnitude % 100) * 60)
    });
    Some(([year, month, day, hour, minute, second], offset))
}

/// The named references (module doc), sorted by name for a binary search.
#[rustfmt::skip]
const NAMED: [(&str, &str); 365] = [
    ("AElig", "\u{c6}"),
    ("AElig;", "\u{c6}"),
    ("AMP", "&"),
    ("AMP;", "&"),
    ("Aacute", "\u{c1}"),
    ("Aacute;", "\u{c1}"),
    ("Acirc", "\u{c2}"),
    ("Acirc;", "\u{c2}"),
    ("Agrave", "\u{c0}"),
    ("Agrave;", "\u{c0}"),
    ("Alpha;", "\u{391}"),
    ("Aring", "\u{c5}"),
    ("Aring;", "\u{c5}"),
    ("Atilde", "\u{c3}"),
    ("Atilde;", "\u{c3}"),
    ("Auml", "\u{c4}"),
    ("Auml;", "\u{c4}"),
    ("Beta;", "\u{392}"),
    ("COPY", "\u{a9}"),
    ("COPY;", "\u{a9}"),
    ("Ccedil", "\u{c7}"),
    ("Ccedil;", "\u{c7}"),
    ("Chi;", "\u{3a7}"),
    ("Dagger;", "\u{2021}"),
    ("Delta;", "\u{394}"),
    ("ETH", "\u{d0}"),
    ("ETH;", "\u{d0}"),
    ("Eacute", "\u{c9}"),
    ("Eacute;", "\u{c9}"),
    ("Ecirc", "\u{ca}"),
    ("Ecirc;", "\u{ca}"),
    ("Egrave", "\u{c8}"),
    ("Egrave;", "\u{c8}"),
    ("Epsilon;", "\u{395}"),
    ("Eta;", "\u{397}"),
    ("Euml", "\u{cb}"),
    ("Euml;", "\u{cb}"),
    ("GT", ">"),
    ("GT;", ">"),
    ("Gamma;", "\u{393}"),
    ("Iacute", "\u{cd}"),
    ("Iacute;", "\u{cd}"),
    ("Icirc", "\u{ce}"),
    ("Icirc;", "\u{ce}"),
    ("Igrave", "\u{cc}"),
    ("Igrave;", "\u{cc}"),
    ("Iota;", "\u{399}"),
    ("Iuml", "\u{cf}"),
    ("Iuml;", "\u{cf}"),
    ("Kappa;", "\u{39a}"),
    ("LT", "<"),
    ("LT;", "<"),
    ("Lambda;", "\u{39b}"),
    ("Mu;", "\u{39c}"),
    ("Ntilde", "\u{d1}"),
    ("Ntilde;", "\u{d1}"),
    ("Nu;", "\u{39d}"),
    ("OElig;", "\u{152}"),
    ("Oacute", "\u{d3}"),
    ("Oacute;", "\u{d3}"),
    ("Ocirc", "\u{d4}"),
    ("Ocirc;", "\u{d4}"),
    ("Ograve", "\u{d2}"),
    ("Ograve;", "\u{d2}"),
    ("Omega;", "\u{3a9}"),
    ("Omicron;", "\u{39f}"),
    ("Oslash", "\u{d8}"),
    ("Oslash;", "\u{d8}"),
    ("Otilde", "\u{d5}"),
    ("Otilde;", "\u{d5}"),
    ("Ouml", "\u{d6}"),
    ("Ouml;", "\u{d6}"),
    ("Phi;", "\u{3a6}"),
    ("Pi;", "\u{3a0}"),
    ("Prime;", "\u{2033}"),
    ("Psi;", "\u{3a8}"),
    ("QUOT", "\""),
    ("QUOT;", "\""),
    ("REG", "\u{ae}"),
    ("REG;", "\u{ae}"),
    ("Rho;", "\u{3a1}"),
    ("Scaron;", "\u{160}"),
    ("Sigma;", "\u{3a3}"),
    ("THORN", "\u{de}"),
    ("THORN;", "\u{de}"),
    ("Tau;", "\u{3a4}"),
    ("Theta;", "\u{398}"),
    ("Uacute", "\u{da}"),
    ("Uacute;", "\u{da}"),
    ("Ucirc", "\u{db}"),
    ("Ucirc;", "\u{db}"),
    ("Ugrave", "\u{d9}"),
    ("Ugrave;", "\u{d9}"),
    ("Upsilon;", "\u{3a5}"),
    ("Uuml", "\u{dc}"),
    ("Uuml;", "\u{dc}"),
    ("Xi;", "\u{39e}"),
    ("Yacute", "\u{dd}"),
    ("Yacute;", "\u{dd}"),
    ("Yuml;", "\u{178}"),
    ("Zeta;", "\u{396}"),
    ("aacute", "\u{e1}"),
    ("aacute;", "\u{e1}"),
    ("acirc", "\u{e2}"),
    ("acirc;", "\u{e2}"),
    ("acute", "\u{b4}"),
    ("acute;", "\u{b4}"),
    ("aelig", "\u{e6}"),
    ("aelig;", "\u{e6}"),
    ("agrave", "\u{e0}"),
    ("agrave;", "\u{e0}"),
    ("alefsym;", "\u{2135}"),
    ("alpha;", "\u{3b1}"),
    ("amp", "&"),
    ("amp;", "&"),
    ("and;", "\u{2227}"),
    ("ang;", "\u{2220}"),
    ("apos;", "'"),
    ("aring", "\u{e5}"),
    ("aring;", "\u{e5}"),
    ("asymp;", "\u{2248}"),
    ("atilde", "\u{e3}"),
    ("atilde;", "\u{e3}"),
    ("auml", "\u{e4}"),
    ("auml;", "\u{e4}"),
    ("bdquo;", "\u{201e}"),
    ("beta;", "\u{3b2}"),
    ("brvbar", "\u{a6}"),
    ("brvbar;", "\u{a6}"),
    ("bull;", "\u{2022}"),
    ("cap;", "\u{2229}"),
    ("ccedil", "\u{e7}"),
    ("ccedil;", "\u{e7}"),
    ("cedil", "\u{b8}"),
    ("cedil;", "\u{b8}"),
    ("cent", "\u{a2}"),
    ("cent;", "\u{a2}"),
    ("chi;", "\u{3c7}"),
    ("circ;", "\u{2c6}"),
    ("clubs;", "\u{2663}"),
    ("cong;", "\u{2245}"),
    ("copy", "\u{a9}"),
    ("copy;", "\u{a9}"),
    ("crarr;", "\u{21b5}"),
    ("cup;", "\u{222a}"),
    ("curren", "\u{a4}"),
    ("curren;", "\u{a4}"),
    ("dArr;", "\u{21d3}"),
    ("dagger;", "\u{2020}"),
    ("darr;", "\u{2193}"),
    ("deg", "\u{b0}"),
    ("deg;", "\u{b0}"),
    ("delta;", "\u{3b4}"),
    ("diams;", "\u{2666}"),
    ("divide", "\u{f7}"),
    ("divide;", "\u{f7}"),
    ("eacute", "\u{e9}"),
    ("eacute;", "\u{e9}"),
    ("ecirc", "\u{ea}"),
    ("ecirc;", "\u{ea}"),
    ("egrave", "\u{e8}"),
    ("egrave;", "\u{e8}"),
    ("empty;", "\u{2205}"),
    ("emsp;", "\u{2003}"),
    ("ensp;", "\u{2002}"),
    ("epsilon;", "\u{3b5}"),
    ("equiv;", "\u{2261}"),
    ("eta;", "\u{3b7}"),
    ("eth", "\u{f0}"),
    ("eth;", "\u{f0}"),
    ("euml", "\u{eb}"),
    ("euml;", "\u{eb}"),
    ("euro;", "\u{20ac}"),
    ("exist;", "\u{2203}"),
    ("fnof;", "\u{192}"),
    ("forall;", "\u{2200}"),
    ("frac12", "\u{bd}"),
    ("frac12;", "\u{bd}"),
    ("frac14", "\u{bc}"),
    ("frac14;", "\u{bc}"),
    ("frac34", "\u{be}"),
    ("frac34;", "\u{be}"),
    ("frasl;", "\u{2044}"),
    ("gamma;", "\u{3b3}"),
    ("ge;", "\u{2265}"),
    ("gt", ">"),
    ("gt;", ">"),
    ("hArr;", "\u{21d4}"),
    ("harr;", "\u{2194}"),
    ("hearts;", "\u{2665}"),
    ("hellip;", "\u{2026}"),
    ("iacute", "\u{ed}"),
    ("iacute;", "\u{ed}"),
    ("icirc", "\u{ee}"),
    ("icirc;", "\u{ee}"),
    ("iexcl", "\u{a1}"),
    ("iexcl;", "\u{a1}"),
    ("igrave", "\u{ec}"),
    ("igrave;", "\u{ec}"),
    ("image;", "\u{2111}"),
    ("infin;", "\u{221e}"),
    ("int;", "\u{222b}"),
    ("iota;", "\u{3b9}"),
    ("iquest", "\u{bf}"),
    ("iquest;", "\u{bf}"),
    ("isin;", "\u{2208}"),
    ("iuml", "\u{ef}"),
    ("iuml;", "\u{ef}"),
    ("kappa;", "\u{3ba}"),
    ("lArr;", "\u{21d0}"),
    ("lambda;", "\u{3bb}"),
    ("lang;", "\u{27e8}"),
    ("laquo", "\u{ab}"),
    ("laquo;", "\u{ab}"),
    ("larr;", "\u{2190}"),
    ("lceil;", "\u{2308}"),
    ("ldquo;", "\u{201c}"),
    ("le;", "\u{2264}"),
    ("lfloor;", "\u{230a}"),
    ("lowast;", "\u{2217}"),
    ("loz;", "\u{25ca}"),
    ("lrm;", "\u{200e}"),
    ("lsaquo;", "\u{2039}"),
    ("lsquo;", "\u{2018}"),
    ("lt", "<"),
    ("lt;", "<"),
    ("macr", "\u{af}"),
    ("macr;", "\u{af}"),
    ("mdash;", "\u{2014}"),
    ("micro", "\u{b5}"),
    ("micro;", "\u{b5}"),
    ("middot", "\u{b7}"),
    ("middot;", "\u{b7}"),
    ("minus;", "\u{2212}"),
    ("mu;", "\u{3bc}"),
    ("nabla;", "\u{2207}"),
    ("nbsp", "\u{a0}"),
    ("nbsp;", "\u{a0}"),
    ("ndash;", "\u{2013}"),
    ("ne;", "\u{2260}"),
    ("ni;", "\u{220b}"),
    ("not", "\u{ac}"),
    ("not;", "\u{ac}"),
    ("notin;", "\u{2209}"),
    ("nsub;", "\u{2284}"),
    ("ntilde", "\u{f1}"),
    ("ntilde;", "\u{f1}"),
    ("nu;", "\u{3bd}"),
    ("oacute", "\u{f3}"),
    ("oacute;", "\u{f3}"),
    ("ocirc", "\u{f4}"),
    ("ocirc;", "\u{f4}"),
    ("oelig;", "\u{153}"),
    ("ograve", "\u{f2}"),
    ("ograve;", "\u{f2}"),
    ("oline;", "\u{203e}"),
    ("omega;", "\u{3c9}"),
    ("omicron;", "\u{3bf}"),
    ("oplus;", "\u{2295}"),
    ("or;", "\u{2228}"),
    ("ordf", "\u{aa}"),
    ("ordf;", "\u{aa}"),
    ("ordm", "\u{ba}"),
    ("ordm;", "\u{ba}"),
    ("oslash", "\u{f8}"),
    ("oslash;", "\u{f8}"),
    ("otilde", "\u{f5}"),
    ("otilde;", "\u{f5}"),
    ("otimes;", "\u{2297}"),
    ("ouml", "\u{f6}"),
    ("ouml;", "\u{f6}"),
    ("para", "\u{b6}"),
    ("para;", "\u{b6}"),
    ("part;", "\u{2202}"),
    ("permil;", "\u{2030}"),
    ("perp;", "\u{22a5}"),
    ("phi;", "\u{3c6}"),
    ("pi;", "\u{3c0}"),
    ("piv;", "\u{3d6}"),
    ("plusmn", "\u{b1}"),
    ("plusmn;", "\u{b1}"),
    ("pound", "\u{a3}"),
    ("pound;", "\u{a3}"),
    ("prime;", "\u{2032}"),
    ("prod;", "\u{220f}"),
    ("prop;", "\u{221d}"),
    ("psi;", "\u{3c8}"),
    ("quot", "\""),
    ("quot;", "\""),
    ("rArr;", "\u{21d2}"),
    ("radic;", "\u{221a}"),
    ("rang;", "\u{27e9}"),
    ("raquo", "\u{bb}"),
    ("raquo;", "\u{bb}"),
    ("rarr;", "\u{2192}"),
    ("rceil;", "\u{2309}"),
    ("rdquo;", "\u{201d}"),
    ("real;", "\u{211c}"),
    ("reg", "\u{ae}"),
    ("reg;", "\u{ae}"),
    ("rfloor;", "\u{230b}"),
    ("rho;", "\u{3c1}"),
    ("rlm;", "\u{200f}"),
    ("rsaquo;", "\u{203a}"),
    ("rsquo;", "\u{2019}"),
    ("sbquo;", "\u{201a}"),
    ("scaron;", "\u{161}"),
    ("sdot;", "\u{22c5}"),
    ("sect", "\u{a7}"),
    ("sect;", "\u{a7}"),
    ("shy", "\u{ad}"),
    ("shy;", "\u{ad}"),
    ("sigma;", "\u{3c3}"),
    ("sigmaf;", "\u{3c2}"),
    ("sim;", "\u{223c}"),
    ("spades;", "\u{2660}"),
    ("sub;", "\u{2282}"),
    ("sube;", "\u{2286}"),
    ("sum;", "\u{2211}"),
    ("sup1", "\u{b9}"),
    ("sup1;", "\u{b9}"),
    ("sup2", "\u{b2}"),
    ("sup2;", "\u{b2}"),
    ("sup3", "\u{b3}"),
    ("sup3;", "\u{b3}"),
    ("sup;", "\u{2283}"),
    ("supe;", "\u{2287}"),
    ("szlig", "\u{df}"),
    ("szlig;", "\u{df}"),
    ("tau;", "\u{3c4}"),
    ("there4;", "\u{2234}"),
    ("theta;", "\u{3b8}"),
    ("thetasym;", "\u{3d1}"),
    ("thinsp;", "\u{2009}"),
    ("thorn", "\u{fe}"),
    ("thorn;", "\u{fe}"),
    ("tilde;", "\u{2dc}"),
    ("times", "\u{d7}"),
    ("times;", "\u{d7}"),
    ("trade;", "\u{2122}"),
    ("uArr;", "\u{21d1}"),
    ("uacute", "\u{fa}"),
    ("uacute;", "\u{fa}"),
    ("uarr;", "\u{2191}"),
    ("ucirc", "\u{fb}"),
    ("ucirc;", "\u{fb}"),
    ("ugrave", "\u{f9}"),
    ("ugrave;", "\u{f9}"),
    ("uml", "\u{a8}"),
    ("uml;", "\u{a8}"),
    ("upsih;", "\u{3d2}"),
    ("upsilon;", "\u{3c5}"),
    ("uuml", "\u{fc}"),
    ("uuml;", "\u{fc}"),
    ("weierp;", "\u{2118}"),
    ("xi;", "\u{3be}"),
    ("yacute", "\u{fd}"),
    ("yacute;", "\u{fd}"),
    ("yen", "\u{a5}"),
    ("yen;", "\u{a5}"),
    ("yuml", "\u{ff}"),
    ("yuml;", "\u{ff}"),
    ("zeta;", "\u{3b6}"),
    ("zwj;", "\u{200d}"),
    ("zwnj;", "\u{200c}"),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// `html.unescape` on the same inputs (values printed by CPython 3.12).
    const UNESCAPE: [(&str, &str); 15] = [
        ("plain", "plain"),
        ("&amp;&lt;&gt;&quot;&#39;&apos;", "&<>\"''"),
        ("&amp;lt;", "&lt;"),
        ("&ampfoo bar", "&foo bar"),
        ("&notit; &notin;", "\u{ac}it; \u{2209}"),
        ("&copy2026 &COPY; &AMP", "\u{a9}2026 \u{a9} &"),
        ("AT&T &T; & ;", "AT&T &T; & ;"),
        ("&#x41;&#X42;&#67&#x;&#;", "ABC&#x;&#;"),
        (
            "&#0;&#13;&#128;&#129;&#150;&#159;&#127;&#11;&#1;",
            "\u{fffd}\u{d}\u{20ac}\u{81}\u{2013}\u{178}",
        ),
        (
            "&#xD800;&#x110000;&#99999999999999999999;&#xFFFE;&#xFDD0;",
            "\u{fffd}\u{fffd}\u{fffd}",
        ),
        (
            "&nbsp;&hellip;&middot;&mdash;&ndash;&lsquo;&rsquo;&ldquo;&rdquo;",
            "\u{a0}\u{2026}\u{b7}\u{2014}\u{2013}\u{2018}\u{2019}\u{201c}\u{201d}",
        ),
        (
            "&hearts;&euro;&trade;&bull;&laquo;&raquo;",
            "\u{2665}\u{20ac}\u{2122}\u{2022}\u{ab}\u{bb}",
        ),
        (
            "&unknownentity; &abcdefghijklmnopqrstuvwxyzabcdefghij;",
            "&unknownentity; &abcdefghijklmnopqrstuvwxyzabcdefghij;",
        ),
        (
            "<b>\u{c0bc}\u{c131}\u{c804}\u{c790}</b> &quot;\u{c2e4}\u{c801}&quot; \u{bc1c}\u{d45c}",
            "<b>\u{c0bc}\u{c131}\u{c804}\u{c790}</b> \"\u{c2e4}\u{c801}\" \u{bc1c}\u{d45c}",
        ),
        ("&\u{9}&\u{a}&<&&amp;", "&\u{9}&\u{a}&<&&"),
    ];

    /// `parsedate_to_datetime(text).isoformat()` (`naive:` = no zone, `!` = Python raised).
    const DATES: [(&str, &str); 21] = [
        (
            "Tue, 02 Jun 2026 22:16:00 +0900",
            "2026-06-02T22:16:00+09:00",
        ),
        ("Thu, 20 Aug 2026 12:00:00 GMT", "2026-08-20T12:00:00+00:00"),
        ("Wed, 23 Sep 2026 18:00:00 GMT", "2026-09-23T18:00:00+00:00"),
        ("Tue, 02 Jun 2026 22:00:00", "naive:2026-06-02T22:00:00"),
        (
            "Tue, 02 Jun 2026 22:00:00 -0000",
            "naive:2026-06-02T22:00:00",
        ),
        (
            "Tue, 02 Jun 2026 22:00:00 +0000",
            "2026-06-02T22:00:00+00:00",
        ),
        ("not-a-date", "!ValueError"),
        ("02 Jun 2026 22:00 EST", "2026-06-02T22:00:00-05:00"),
        ("Tue,02 Jun 2026 22:00:00 PDT", "2026-06-02T22:00:00-07:00"),
        ("Jun 02 2026 22:00:00 +0530", "2026-06-02T22:00:00+05:30"),
        ("Tue, 2 Jun 26 22:00:00 -0430", "2026-06-02T22:00:00-04:30"),
        (
            "Tuesday, 02-Jun-26 22:00:00 UT",
            "2026-06-02T22:00:00+00:00",
        ),
        (
            "Tue, 02 Jun 2026 22.00.00 +0100",
            "2026-06-02T22:00:00+01:00",
        ),
        ("Tue, 32 Jun 2026 22:00:00 +0900", "!ValueError"),
        ("Tue, 02 Jun 2026 24:00:00 +0900", "!ValueError"),
        ("Tue, 02 Jun 2026 22:00:00 +2400", "!ValueError"),
        (
            "Tue, 02 Jun 2026 22:00:00 +09:00",
            "naive:2026-06-02T22:00:00",
        ),
        ("Tue, 02 Jun 2026 22:00:00 XYZ", "naive:2026-06-02T22:00:00"),
        ("", "!ValueError"),
        ("   ", "!ValueError"),
        ("2026-06-02T22:00:00+09:00", "!ValueError"),
    ];

    /// Every reference form `html.unescape` handles, as CPython answers it.
    #[test]
    fn html_unescape_as_cpython() {
        for (input, expected) in UNESCAPE {
            assert_eq!(html_unescape(input), expected, "{input:?}");
        }
        assert!(NAMED.windows(2).all(|pair| pair[0].0 < pair[1].0), "sorted");
    }

    /// RFC 2822 dates as `email.utils.parsedate_to_datetime` reads them.
    #[test]
    fn parsedate_as_cpython() {
        for (input, expected) in DATES {
            let got = match parsedate_to_datetime(input) {
                None => "!ValueError".to_owned(),
                Some(moment) if moment.offset_secs.is_none() => {
                    format!("naive:{}", moment.isoformat())
                }
                Some(moment) => moment.isoformat(),
            };
            assert_eq!(got, expected, "{input:?}");
        }
    }

    /// The tag strip, the whitespace runs and `int()`.
    #[test]
    fn tag_strip_space_runs_and_int() {
        assert_eq!(strip_tags("<b>코스피</b> 상승", ""), "코스피 상승");
        assert_eq!(strip_tags("a <> b <a<b> c <", " "), "a <> b   c <");
        assert_eq!(replace_space_runs(" a \u{a0}\t b ", " "), " a b ");
        assert_eq!(py_split("  a\u{3000}b  "), ["a", "b"]);
        assert_eq!(py_int(" +0_9 "), Some(9));
        assert_eq!(py_int("1__0"), None);
        assert_eq!(py_int("-0000"), Some(0));
        assert_eq!(py_int("+09:00"), None);
    }
}
