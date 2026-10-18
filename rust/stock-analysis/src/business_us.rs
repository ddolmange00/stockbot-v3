//! A US 10-K's Item 1 (Business) as the company analysis quotes it — the Rust port of
//! `stockbot/markets/us/sources/sec_company_filing.py` (`_plain_text`, `extract_item1_business`,
//! `_bounded_excerpts`) that `stock-filings sec-10k` cuts from the primary document it already reads
//! and keeps beside Item 1A (`tenk_<cik>_<accession>` → `business`, [`PARSER_REVISION`]); the
//! company analysis (`stock_analysis::company_us::business`) turns the excerpts into its business
//! facts, never re-reading the document.
//!
//! * Plain text = Python's `HTMLParser` with `convert_charrefs`: tags dropped, the block tags
//!   ([`BREAK_TAGS`]) a line break before and after, `script`/`style` content hidden, comments and
//!   declarations dropped, character references decoded (`html.unescape`: numeric, the Windows-1252
//!   remap of `&#128;`–`&#159;`, the named references SEC documents use); then per line the runs of
//!   space, tab, form feed and vertical tab one space, the line stripped, the empty lines dropped.
//!   `&nbsp;` stays U+00A0 inside a line, as in Python.
//! * Item 1 = the longest stretch between `Item 1. Business` and the next `Item 1A. Risk Factors` of
//!   at least 100 characters (the table of contents' short one rejected), `" .:-"` stripped.
//! * Excerpts: sentences (split after `.`, `!`, `?` and whitespace), packed greedily into excerpts of
//!   at most [`EXCERPT_CHARS`] characters (a longer sentence cut to it with `…`); more than
//!   [`MAX_EXCERPTS`] → that many sampled evenly over the whole section (`round` half to even), so
//!   the distribution, competition and human-capital facts of a long Item 1 are not dropped.

use std::sync::LazyLock;

use regex::Regex;

/// The cut's revision (a change re-reads the documents that carry another).
pub const PARSER_REVISION: &str = "sec_item1_business.v1";
/// Excerpts kept (`build_sec_business_facts(max_excerpts=4)`).
pub const MAX_EXCERPTS: usize = 4;
/// An excerpt's characters at most (`excerpt_chars=900`).
pub const EXCERPT_CHARS: usize = 900;
/// A section shorter than this is the table of contents' entry.
pub const MIN_SECTION_CHARS: usize = 100;

/// The tags with a line break before and after (`_TextExtractor._BREAK_TAGS`).
pub const BREAK_TAGS: [&str; 17] = [
    "address", "article", "br", "div", "h1", "h2", "h3", "h4", "h5", "h6", "li", "p", "section",
    "table", "td", "th", "tr",
];

fn is_break(tag: &str) -> bool {
    BREAK_TAGS.contains(&tag)
}

/// The first `</name` in `text`, ASCII case ignored.
fn find_end_tag(text: &str, name: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let wanted = name.as_bytes();
    let mut from = 0;
    while let Some(at) = text[from..].find("</") {
        let start = from + at + 2;
        if bytes.len() >= start + wanted.len()
            && bytes[start..start + wanted.len()].eq_ignore_ascii_case(wanted)
        {
            return Some(from + at);
        }
        from = start;
    }
    None
}

/// Windows-1252 code points of `&#128;`–`&#159;` (`html._invalid_charrefs`).
fn cp1252(code: u32) -> Option<char> {
    let mapped = match code {
        0x80 => 0x20AC,
        0x82 => 0x201A,
        0x83 => 0x0192,
        0x84 => 0x201E,
        0x85 => 0x2026,
        0x86 => 0x2020,
        0x87 => 0x2021,
        0x88 => 0x02C6,
        0x89 => 0x2030,
        0x8A => 0x0160,
        0x8B => 0x2039,
        0x8C => 0x0152,
        0x8E => 0x017D,
        0x91 => 0x2018,
        0x92 => 0x2019,
        0x93 => 0x201C,
        0x94 => 0x201D,
        0x95 => 0x2022,
        0x96 => 0x2013,
        0x97 => 0x2014,
        0x98 => 0x02DC,
        0x99 => 0x2122,
        0x9A => 0x0161,
        0x9B => 0x203A,
        0x9C => 0x0153,
        0x9E => 0x017E,
        0x9F => 0x0178,
        _ => return None,
    };
    char::from_u32(mapped)
}

/// The named references SEC filings use (HTML5 names; the first six also without `;`).
fn named(name: &str) -> Option<&'static str> {
    Some(match name {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "nbsp" => "\u{a0}",
        "copy" => "\u{a9}",
        "reg" => "\u{ae}",
        "apos" => "'",
        "rsquo" => "\u{2019}",
        "lsquo" => "\u{2018}",
        "rdquo" => "\u{201d}",
        "ldquo" => "\u{201c}",
        "sbquo" => "\u{201a}",
        "bdquo" => "\u{201e}",
        "mdash" => "\u{2014}",
        "ndash" => "\u{2013}",
        "hellip" => "\u{2026}",
        "bull" => "\u{2022}",
        "middot" => "\u{b7}",
        "trade" => "\u{2122}",
        "sect" => "\u{a7}",
        "para" => "\u{b6}",
        "deg" => "\u{b0}",
        "plusmn" => "\u{b1}",
        "times" => "\u{d7}",
        "divide" => "\u{f7}",
        "frac12" => "\u{bd}",
        "frac14" => "\u{bc}",
        "frac34" => "\u{be}",
        "cent" => "\u{a2}",
        "pound" => "\u{a3}",
        "euro" => "\u{20ac}",
        "yen" => "\u{a5}",
        "dagger" => "\u{2020}",
        "Dagger" => "\u{2021}",
        "ensp" => "\u{2002}",
        "emsp" => "\u{2003}",
        "thinsp" => "\u{2009}",
        "zwj" => "\u{200d}",
        "zwnj" => "\u{200c}",
        "shy" => "\u{ad}",
        "laquo" => "\u{ab}",
        "raquo" => "\u{bb}",
        "eacute" => "\u{e9}",
        "Eacute" => "\u{c9}",
        "egrave" => "\u{e8}",
        "aacute" => "\u{e1}",
        "agrave" => "\u{e0}",
        "ccedil" => "\u{e7}",
        "ntilde" => "\u{f1}",
        "ouml" => "\u{f6}",
        "uuml" => "\u{fc}",
        "auml" => "\u{e4}",
        "iacute" => "\u{ed}",
        "oacute" => "\u{f3}",
        "uacute" => "\u{fa}",
        "szlig" => "\u{df}",
        "micro" => "\u{b5}",
        "ordm" => "\u{ba}",
        "ordf" => "\u{aa}",
        "sup1" => "\u{b9}",
        "sup2" => "\u{b2}",
        "sup3" => "\u{b3}",
        "check" => "\u{2713}",
        _ => return None,
    })
}

/// `html.unescape(text)` for the references above.
pub fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        // Numeric: `&#123;` · `&#x7b;` (the `;` optional, as Python).
        if let Some(num) = after.strip_prefix('#') {
            let (hex, digits_at) = match num.as_bytes().first() {
                Some(b'x' | b'X') => (true, 1),
                _ => (false, 0),
            };
            let digits: String = num[digits_at..]
                .chars()
                .take_while(|c| {
                    if hex {
                        c.is_ascii_hexdigit()
                    } else {
                        c.is_ascii_digit()
                    }
                })
                .collect();
            if !digits.is_empty() {
                let code =
                    u32::from_str_radix(&digits, if hex { 16 } else { 10 }).unwrap_or(u32::MAX);
                let ch = cp1252(code).unwrap_or_else(|| {
                    if code == 0 || (0xD800..=0xDFFF).contains(&code) || code > 0x10FFFF {
                        '\u{fffd}'
                    } else {
                        char::from_u32(code).unwrap_or('\u{fffd}')
                    }
                });
                out.push(ch);
                let mut used = 1 + digits_at + digits.len();
                if after[used..].starts_with(';') {
                    used += 1;
                }
                rest = &after[used..];
                continue;
            }
        }
        // Named: with `;`, or one of the legacy six without it.
        let word: String = after
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .take(32)
            .collect();
        if !word.is_empty() {
            if after[word.len()..].starts_with(';')
                && let Some(value) = named(&word)
            {
                out.push_str(value);
                rest = &after[word.len() + 1..];
                continue;
            }
            if let Some(legacy) = ["amp", "lt", "gt", "quot", "nbsp", "copy", "reg"]
                .iter()
                .find(|name| word.starts_with(**name))
                && let Some(value) = named(legacy)
            {
                out.push_str(value);
                rest = &after[legacy.len()..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

/// The end of a tag starting at `text[0] == '<'`: the index after its `>`, quotes respected.
fn tag_end(text: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (i, b) in text.bytes().enumerate().skip(1) {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i + 1),
            None => {}
        }
    }
    None
}

/// `_plain_text(html)` (module doc).
pub fn plain_text(html: &str) -> String {
    let mut parts = String::with_capacity(html.len() / 2);
    let mut hidden = 0_usize;
    let mut rest = html;
    let mut data = String::new();
    let flush = |data: &mut String, parts: &mut String, hidden: usize| {
        if !data.is_empty() {
            if hidden == 0 {
                parts.push_str(&unescape(data));
            }
            data.clear();
        }
    };
    while !rest.is_empty() {
        let Some(at) = rest.find('<') else {
            data.push_str(rest);
            break;
        };
        data.push_str(&rest[..at]);
        let tag = &rest[at..];
        if tag.starts_with("<!--") {
            flush(&mut data, &mut parts, hidden);
            rest = tag.find("-->").map_or("", |end| &tag[end + 3..]);
            continue;
        }
        if tag.starts_with("<!") || tag.starts_with("<?") {
            flush(&mut data, &mut parts, hidden);
            rest = tag.find('>').map_or("", |end| &tag[end + 1..]);
            continue;
        }
        let closing = tag.starts_with("</");
        let name_at = if closing { 2 } else { 1 };
        let starts_name = tag[name_at..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic());
        if !starts_name {
            // Not a tag: a literal `<`.
            data.push('<');
            rest = &tag[1..];
            continue;
        }
        let Some(end) = tag_end(tag) else {
            // An unterminated tag ends the document's text.
            break;
        };
        flush(&mut data, &mut parts, hidden);
        let name: String = tag[name_at..end]
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '/' && *c != '>')
            .collect::<String>()
            .to_ascii_lowercase();
        let self_closing = !closing && tag[..end].trim_end_matches('>').ends_with('/');
        rest = &tag[end..];
        if closing {
            if (name == "script" || name == "style") && hidden > 0 {
                hidden -= 1;
            } else if is_break(&name) {
                parts.push('\n');
            }
            continue;
        }
        if (name == "script" || name == "style") && !self_closing {
            // Raw text up to its end tag (CDATA content: no tags inside), hidden.
            rest = find_end_tag(rest, &name).map_or("", |stop| &rest[stop..]);
            hidden += 1;
            continue;
        }
        if is_break(&name) {
            parts.push('\n');
            if self_closing {
                parts.push('\n');
            }
        }
    }
    flush(&mut data, &mut parts, hidden);
    // `str.splitlines()`, each line's `[ \t\f\v]+` → one space, stripped, empty lines dropped.
    let mut out = String::with_capacity(parts.len());
    for line in parts.split([
        '\n', '\r', '\u{0b}', '\u{0c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2028}',
        '\u{2029}',
    ]) {
        let mut collapsed = String::with_capacity(line.len());
        let mut space = false;
        for c in line.chars() {
            if matches!(c, ' ' | '\t') {
                if !space {
                    collapsed.push(' ');
                }
                space = true;
            } else {
                collapsed.push(c);
                space = false;
            }
        }
        let trimmed = collapsed.trim();
        if !trimmed.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(trimmed);
        }
    }
    out
}

static ITEM_1: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bItem\s+1\.\s*Business\b")
        .unwrap_or_else(|e| panic!("business_us item 1 regex: {e}"))
});
static ITEM_1A: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bItem\s+1A\.\s*Risk\s+Factors\b")
        .unwrap_or_else(|e| panic!("business_us item 1A regex: {e}"))
});

/// `extract_item1_business` on already-plain `text`.
pub fn item1_of_text(text: &str) -> Option<String> {
    let mut best: Option<&str> = None;
    for start in ITEM_1.find_iter(text) {
        let tail = &text[start.end()..];
        let Some(end) = ITEM_1A.find(tail) else {
            continue;
        };
        let section = tail[..end.start()].trim_matches(|c| matches!(c, ' ' | '.' | ':' | '-'));
        let chars = section.chars().count();
        if chars >= MIN_SECTION_CHARS && best.is_none_or(|b| chars > b.chars().count()) {
            best = Some(section);
        }
    }
    best.map(str::to_string)
}

/// `extract_item1_business(html)`.
pub fn item1_business(html: &str) -> Option<String> {
    item1_of_text(&plain_text(html))
}

/// `re.split(r"(?<=[.!?])\s+", section)`, stripped, the empty dropped.
fn sentences(section: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut prev: Option<char> = None;
    let mut chars = section.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() && matches!(prev, Some('.' | '!' | '?')) {
            // The whole whitespace run is the separator.
            while chars.peek().is_some_and(|n| n.is_whitespace()) {
                chars.next();
            }
            out.push(std::mem::take(&mut current));
            prev = None;
            continue;
        }
        current.push(c);
        prev = Some(c);
    }
    out.push(current);
    out.into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// `_bounded_excerpts(section, limit=limit, chars=chars)`.
pub fn bounded_excerpts(section: &str, limit: usize, chars: usize) -> Vec<String> {
    let mut excerpts: Vec<String> = Vec::new();
    let mut current = String::new();
    for mut sentence in sentences(section) {
        if sentence.chars().count() > chars {
            let head: String = sentence.chars().take(chars.saturating_sub(1)).collect();
            sentence = format!("{}…", head.trim_end());
        }
        let candidate = format!("{current} {sentence}").trim().to_string();
        if !current.is_empty() && candidate.chars().count() > chars {
            excerpts.push(std::mem::replace(&mut current, sentence));
        } else {
            current = candidate;
        }
    }
    if !current.is_empty() {
        excerpts.push(current);
    }
    if excerpts.len() <= limit {
        return excerpts;
    }
    if limit == 1 {
        return excerpts.into_iter().take(1).collect();
    }
    let n = excerpts.len();
    (0..limit)
        .map(|index| {
            let at = (index * (n - 1)) as f64 / (limit - 1) as f64;
            excerpts[at.round_ties_even() as usize].clone()
        })
        .collect()
}

/// The excerpts a 10-K's primary document `html` gives (`build_sec_business_facts`' cut): `None`
/// when it has no Item 1.
pub fn excerpts(html: &str) -> Option<Vec<String>> {
    let section = item1_business(html)?;
    let out = bounded_excerpts(&section, MAX_EXCERPTS, EXCERPT_CHARS);
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_keeps_the_block_lines() {
        let html = "<html><head><style>p{x}</style><script>var a='<p>';</script></head>\
            <body><p>Item&nbsp;1. <b>Business</b></p><div>Apple&#8217;s  \t products &amp; services</div>\
            <!-- note --><br/>Tail &#146;x&rsquo;</body></html>";
        assert_eq!(
            plain_text(html),
            "Item\u{a0}1. Business\nApple\u{2019}s products & services\nTail \u{2019}x\u{2019}"
        );
    }

    #[test]
    fn the_longest_item_1_and_the_sampled_excerpts() {
        let body = "The Company designs phones. It sells them worldwide! Does it compete? Yes. "
            .repeat(40);
        let text = format!(
            "Item 1. Business 3\nItem 1A. Risk Factors 9\nItem 1. Business\n{body}\nItem 1A. Risk Factors\nRisks."
        );
        let section = item1_of_text(&text).expect("item 1");
        assert!(section.starts_with("\nThe Company") || section.starts_with("The Company"));
        let out = bounded_excerpts(&section, 4, 120);
        assert_eq!(out.len(), 4);
        assert!(out.iter().all(|e| e.chars().count() <= 120));
        let long = "x".repeat(200) + ".";
        assert_eq!(bounded_excerpts(&long, 4, 120)[0].chars().count(), 120);
        assert!(bounded_excerpts(&long, 4, 120)[0].ends_with('…'));
    }
}
