//! Python's `html.parser.HTMLParser(convert_charrefs=True)` (CPython 3.12.10, the dev venv's) as
//! the inline-XBRL readers see a document: the same start tags (name and attribute names lower
//! case, values unquoted and their references decoded, a value-less attribute `None`), end tags,
//! text and positions, so a reader ported from a Python `HTMLParser` subclass sees the events
//! that subclass saw.
//!
//! * `feed(text)` then `close()` = one pass with `end` set: an unterminated construct is text up
//!   to the next `>` (or `<`), as `goahead(1)` hands it on.
//! * Start tags follow `locatestarttagend_tolerant`, `tagfind_tolerant` and `attrfind_tolerant`
//!   — the lookbehind before an attribute name, `=+`, the three value forms, and the backtracking
//!   of an unclosed quote (a space before it ends the value empty; a second `=` makes the value
//!   bare from the `=`). A start tag that does not end in `>` or `/>` is text as written. `/>`
//!   = the start tag then its end tag.
//! * `<script>` and `<style>` content is text up to `</script\s*>` (`</style\s*>`), not decoded;
//!   without that end tag the rest of the document is dropped, as in Python.
//! * Comments (`--\s*>`), `<!doctype …>`, `<? … >`, bogus comments, `</>` and marked sections
//!   (`<![CDATA[ … ]]>`, MS Office `<![if …]>`) produce no event; a marked section with an
//!   unknown keyword or no name raises `AssertionError` ([`Raised`]), as `_markupbase` does — the
//!   Python reader then fails the whole document.
//! * Position of a start tag = `getpos()` at its `<`: the line (1-based, `\n` only) and the column
//!   in code points since the last `\n` (0-based; a `\r` before `\n` stays on its line).
//! * Text is decoded with [`crate::business_us::unescape`] (`html.unescape` for the numeric
//!   references, the Windows-1252 remap and the named references SEC documents use). Assumption,
//!   not a port: SEC inline XBRL is XML, so its documents carry only the five XML entities, `&nbsp;`
//!   (browser-serialized copies) and numeric references; a numeric reference to a code point
//!   `html.unescape` drops (`&#1;`, `&#127;`, `&#xFDD0;` …) or an HTML5 name outside that list
//!   decodes differently. Names are lowered with `str::to_lowercase` (Python `str.lower`).
//! * `\s` is `str.isspace()` ([`crate::py_compat::is_py_space`]), as Python's `re` reads it.

use crate::business_us::unescape;
use crate::py_compat::{is_py_space, py_strip};

/// An exception the Python parser or its handler raises: the Python reader fails the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Raised {
    /// The Python exception class (`AssertionError`, `IndexError`, `ValueError`).
    pub class: &'static str,
    /// What raised it.
    pub why: String,
}

impl Raised {
    /// `class` raised for `why`.
    pub fn new(class: &'static str, why: impl Into<String>) -> Raised {
        Raised {
            class,
            why: why.into(),
        }
    }
}

/// What a handler returns: `Err` stops the parse (the Python handler raised).
pub type Handled = std::result::Result<(), Raised>;

/// The `handle_*` methods of an `HTMLParser` subclass.
pub trait Handler {
    /// `handle_starttag(tag, attrs)` with `getpos()` = (`line`, `column`).
    ///
    /// # Errors
    ///
    /// The handler raised.
    fn start(
        &mut self,
        tag: &str,
        attrs: &[(String, Option<String>)],
        line: usize,
        column: usize,
    ) -> Handled;

    /// `handle_endtag(tag)`.
    ///
    /// # Errors
    ///
    /// The handler raised.
    fn end(&mut self, tag: &str) -> Handled;

    /// `handle_data(text)`.
    ///
    /// # Errors
    ///
    /// The handler raised.
    fn data(&mut self, text: &str) -> Handled;
}

/// `feed(text)` + `close()` of a parser whose handlers are `handler` (module doc).
///
/// # Errors
///
/// The parser (a marked section) or a handler raised.
pub fn parse<H: Handler>(text: &str, handler: &mut H) -> Handled {
    Parser {
        raw: text,
        line: 1,
        offset: 0,
        cdata: None,
        handler,
    }
    .goahead()
}

/// The character at byte `i`.
fn char_at(text: &str, i: usize) -> Option<char> {
    text.get(i..).and_then(|rest| rest.chars().next())
}

/// The character before byte `i`.
fn char_before(text: &str, i: usize) -> Option<char> {
    text.get(..i).and_then(|head| head.chars().next_back())
}

/// The byte after the run of `\s` from `i`.
fn skip_space(text: &str, mut i: usize) -> usize {
    while let Some(c) = char_at(text, i) {
        if !is_py_space(c) {
            break;
        }
        i += c.len_utf8();
    }
    i
}

/// `(?:\s|/(?!>))*` from `i`.
fn skip_space_or_slash(text: &str, mut i: usize) -> usize {
    loop {
        match char_at(text, i) {
            Some(c) if is_py_space(c) => i += c.len_utf8(),
            Some('/') if !text[i + 1..].starts_with('>') => i += 1,
            _ => return i,
        }
    }
}

/// A character of `[^\t\n\r\f />\x00]` (a tag name after its first letter).
fn tag_name_char(c: char) -> bool {
    !matches!(c, '\t' | '\n' | '\r' | '\u{c}' | ' ' | '/' | '>' | '\0')
}

/// The byte after a tag name that starts at `i` (an ASCII letter there).
fn tag_name_end(text: &str, i: usize) -> usize {
    let mut p = i + 1;
    while let Some(c) = char_at(text, p) {
        if !tag_name_char(c) {
            break;
        }
        p += c.len_utf8();
    }
    p
}

/// `[^>\s]*` from `i`: its end.
fn bare_end(text: &str, mut i: usize) -> usize {
    while let Some(c) = char_at(text, i) {
        if c == '>' || is_py_space(c) {
            break;
        }
        i += c.len_utf8();
    }
    i
}

/// `'[^']*'|"[^"]*"|(?!['"])[^>\s]*` at `i`: the value's end.
fn value_alternatives(text: &str, i: usize) -> Option<usize> {
    match char_at(text, i) {
        Some(quote @ ('\'' | '"')) => text[i + 1..].find(quote).map(|k| i + 1 + k + 1),
        _ => Some(bare_end(text, i)),
    }
}

/// One `attrfind_tolerant` match.
struct Attr {
    /// The name's bytes.
    name: (usize, usize),
    /// The value's bytes (group 3), when the value part (group 2) matched.
    value: Option<(usize, usize)>,
    /// The match's end.
    end: usize,
}

/// `((?<=['"\s/])[^\s/>][^\s/=>]*)(\s*=+\s*('[^']*'|"[^"]*"|(?!['"])[^>\s]*))?(?:\s|/(?!>))*`
/// matched at `k` (the attribute of `locatestarttagend_tolerant` ends at the same byte).
fn attribute(text: &str, k: usize) -> Option<Attr> {
    let before = char_before(text, k)?;
    if !(matches!(before, '\'' | '"' | '/') || is_py_space(before)) {
        return None;
    }
    let first = char_at(text, k)?;
    if is_py_space(first) || matches!(first, '/' | '>') {
        return None;
    }
    let mut p = k + first.len_utf8();
    while let Some(c) = char_at(text, p) {
        if is_py_space(c) || matches!(c, '/' | '=' | '>') {
            break;
        }
        p += c.len_utf8();
    }
    let name = (k, p);
    let value = value_part(text, p);
    let end = skip_space_or_slash(text, value.map_or(p, |(_, e)| e));
    Some(Attr { name, value, end })
}

/// `\s*=+\s*(value)` at `p` with Python's backtracking: the value's bytes, or `None` when the
/// part does not match (the module doc's unclosed quote).
fn value_part(text: &str, p: usize) -> Option<(usize, usize)> {
    let a = skip_space(text, p);
    let mut b = a;
    while text[b..].starts_with('=') {
        b += 1;
    }
    if b == a {
        return None;
    }
    let c = skip_space(text, b);
    if let Some(end) = value_alternatives(text, c) {
        return Some((c, end));
    }
    // The second `\s*` gives back its last character: an empty bare value there.
    if c > b {
        let last = c - char_before(text, c).map_or(1, char::len_utf8);
        return Some((last, last));
    }
    // `=+` gives back its last `=`: a bare value from it.
    if b - a >= 2 {
        let from = b - 1;
        return Some((from, bare_end(text, from)));
    }
    None
}

/// `]\s*]\s*>` (`double`) or `]\s*>` searched from `from`: the byte after its `>`.
fn marked_close(text: &str, from: usize, double: bool) -> Option<usize> {
    let mut at = from;
    while let Some(k) = text[at..].find(']') {
        let p = at + k;
        let mut q = skip_space(text, p + 1);
        let ok = if double {
            if text[q..].starts_with(']') {
                q = skip_space(text, q + 1);
                text[q..].starts_with('>')
            } else {
                false
            }
        } else {
            text[q..].starts_with('>')
        };
        if ok {
            return Some(q + 1);
        }
        at = p + 1;
    }
    None
}

/// `--\s*>` searched from `from`: the byte after its `>`.
fn comment_close(text: &str, from: usize) -> Option<usize> {
    let mut at = from;
    while let Some(k) = text[at..].find("--") {
        let p = at + k;
        let q = skip_space(text, p + 2);
        if text[q..].starts_with('>') {
            return Some(q + 1);
        }
        at = p + 1;
    }
    None
}

/// `</\s*<elem>\s*>` (ASCII case ignored) searched from `from`: where it starts.
fn cdata_close(text: &str, from: usize, elem: &str) -> Option<usize> {
    let mut at = from;
    while let Some(k) = text[at..].find("</") {
        let p = at + k;
        let q = skip_space(text, p + 2);
        let name = text.as_bytes().get(q..q + elem.len());
        if name.is_some_and(|n| n.eq_ignore_ascii_case(elem.as_bytes())) {
            let r = skip_space(text, q + elem.len());
            if text[r..].starts_with('>') {
                return Some(p);
            }
        }
        at = p + 1;
    }
    None
}

/// `endtagfind` (`</\s*([a-zA-Z][-.a-zA-Z0-9:_]*)\s*>`) at `i`: the name, lower case.
fn end_tag_find(text: &str, i: usize) -> Option<String> {
    let start = skip_space(text, i + 2);
    let bytes = text.as_bytes();
    if !bytes.get(start).is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    let mut p = start + 1;
    while bytes
        .get(p)
        .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b':' | b'_'))
    {
        p += 1;
    }
    let q = skip_space(text, p);
    text[q..]
        .starts_with('>')
        .then(|| text[start..p].to_ascii_lowercase())
}

struct Parser<'a, H> {
    raw: &'a str,
    line: usize,
    offset: usize,
    cdata: Option<String>,
    handler: &'a mut H,
}

impl<H: Handler> Parser<'_, H> {
    /// `updatepos(i, j)`.
    fn updatepos(&mut self, i: usize, j: usize) -> usize {
        if i >= j {
            return j;
        }
        let part = &self.raw[i..j];
        let lines = part.bytes().filter(|b| *b == b'\n').count();
        if lines > 0 {
            self.line += lines;
            let last = part.rfind('\n').unwrap_or(0);
            self.offset = part[last + 1..].chars().count();
        } else {
            self.offset += part.chars().count();
        }
        j
    }

    /// `handle_data(unescape(text))` outside `script`/`style`, `handle_data(text)` inside.
    fn text(&mut self, i: usize, j: usize) -> Handled {
        let part = &self.raw[i..j];
        if self.cdata.is_none() {
            let decoded = unescape(part);
            self.handler.data(&decoded)
        } else {
            self.handler.data(part)
        }
    }

    /// `goahead(1)`.
    fn goahead(mut self) -> Handled {
        let raw = self.raw;
        let n = raw.len();
        let mut i = 0;
        while i < n {
            let j = match &self.cdata {
                None => raw[i..].find('<').map_or(n, |k| i + k),
                Some(elem) => match cdata_close(raw, i, elem) {
                    Some(j) => j,
                    None => break,
                },
            };
            if i < j {
                self.text(i, j)?;
            }
            i = self.updatepos(i, j);
            if i == n {
                break;
            }
            let rest = &raw[i..];
            let parsed = if raw
                .as_bytes()
                .get(i + 1)
                .is_some_and(u8::is_ascii_alphabetic)
            {
                self.parse_starttag(i)?
            } else if rest.starts_with("</") {
                self.parse_endtag(i)?
            } else if rest.starts_with("<!--") {
                comment_close(raw, i + 4)
            } else if rest.starts_with("<?") {
                raw[i + 2..].find('>').map(|k| i + 2 + k + 1)
            } else if rest.starts_with("<!") {
                self.parse_html_declaration(i)?
            } else if i + 1 < n {
                self.handler.data("<")?;
                Some(i + 1)
            } else {
                break;
            };
            let k = match parsed {
                Some(k) => k,
                None => {
                    let k = match raw[i + 1..].find('>') {
                        Some(gt) => i + 1 + gt + 1,
                        None => raw[i + 1..].find('<').map_or(i + 1, |lt| i + 1 + lt),
                    };
                    self.text(i, k)?;
                    k
                }
            };
            i = self.updatepos(i, k);
        }
        if i < n && self.cdata.is_none() {
            self.text(i, n)?;
            self.updatepos(i, n);
        }
        Ok(())
    }

    /// `check_for_whole_start_tag(i)`: the tag's end, `None` = incomplete (`-1`).
    fn whole_start_tag(&self, i: usize) -> Option<usize> {
        let raw = self.raw;
        // locatestarttagend_tolerant
        let name_end = tag_name_end(raw, i + 1);
        let mut q = name_end;
        while let Some(c) = char_at(raw, q) {
            if !(is_py_space(c) || c == '/') {
                break;
            }
            q += c.len_utf8();
        }
        while let Some(attr) = attribute(raw, q) {
            q = attr.end;
        }
        let j = skip_space(raw, q);
        match char_at(raw, j) {
            Some('>') => Some(j + 1),
            Some('/') => raw[j..].starts_with("/>").then_some(j + 2),
            None => None,
            Some(c) if c.is_ascii_alphabetic() || c == '=' => None,
            Some(_) => Some(if j > i { j } else { i + 1 }),
        }
    }

    /// `parse_starttag(i)`.
    fn parse_starttag(&mut self, i: usize) -> std::result::Result<Option<usize>, Raised> {
        let Some(endpos) = self.whole_start_tag(i) else {
            return Ok(None);
        };
        let raw = self.raw;
        let name_end = tag_name_end(raw, i + 1);
        let tag = raw[i + 1..name_end].to_lowercase();
        let mut k = skip_space_or_slash(raw, name_end);
        let mut attrs: Vec<(String, Option<String>)> = Vec::new();
        while k < endpos {
            let Some(attr) = attribute(raw, k) else {
                break;
            };
            let name = raw[attr.name.0..attr.name.1].to_lowercase();
            let value = attr.value.map(|(s, e)| {
                let mut value = &raw[s..e];
                let quoted =
                    |q: char| value.len() >= 2 && value.starts_with(q) && value.ends_with(q);
                // `attrvalue[:1] == q == attrvalue[-1:]`: one quote character is both ends.
                if quoted('\'') || quoted('"') || value == "'" || value == "\"" {
                    value = if value.len() >= 2 {
                        &value[1..value.len() - 1]
                    } else {
                        ""
                    };
                }
                if value.is_empty() {
                    String::new()
                } else {
                    unescape(value)
                }
            });
            attrs.push((name, value));
            k = attr.end;
        }
        let end = if k < endpos {
            py_strip(&raw[k..endpos])
        } else {
            ""
        };
        if end != ">" && end != "/>" {
            self.handler.data(&raw[i..endpos])?;
            return Ok(Some(endpos));
        }
        let (line, column) = (self.line, self.offset);
        if end.ends_with("/>") {
            self.handler.start(&tag, &attrs, line, column)?;
            self.handler.end(&tag)?;
        } else {
            self.handler.start(&tag, &attrs, line, column)?;
            if tag == "script" || tag == "style" {
                self.cdata = Some(tag);
            }
        }
        Ok(Some(endpos))
    }

    /// `parse_endtag(i)`.
    fn parse_endtag(&mut self, i: usize) -> std::result::Result<Option<usize>, Raised> {
        let raw = self.raw;
        let Some(gt) = raw[i + 1..].find('>') else {
            return Ok(None);
        };
        let gtpos = i + 1 + gt + 1;
        if let Some(elem) = end_tag_find(raw, i) {
            if let Some(cdata) = &self.cdata
                && elem != *cdata
            {
                self.handler.data(&raw[i..gtpos])?;
                return Ok(Some(gtpos));
            }
            self.handler.end(&elem)?;
            self.cdata = None;
            return Ok(Some(gtpos));
        }
        if self.cdata.is_some() {
            self.handler.data(&raw[i..gtpos])?;
            return Ok(Some(gtpos));
        }
        if !raw
            .as_bytes()
            .get(i + 2)
            .is_some_and(u8::is_ascii_alphabetic)
        {
            if raw[i..].starts_with("</>") {
                return Ok(Some(i + 3));
            }
            // parse_bogus_comment
            return Ok(raw[i + 2..].find('>').map(|k| i + 2 + k + 1));
        }
        let name_end = tag_name_end(raw, i + 2);
        let tag = raw[i + 2..name_end].to_lowercase();
        let after = skip_space_or_slash(raw, name_end);
        let gtpos = raw[after..].find('>').map_or(after, |k| after + k);
        self.handler.end(&tag)?;
        Ok(Some(gtpos + 1))
    }

    /// `parse_html_declaration(i)` (after `<!--` was ruled out).
    fn parse_html_declaration(&mut self, i: usize) -> std::result::Result<Option<usize>, Raised> {
        let raw = self.raw;
        if raw[i..].starts_with("<![") {
            return self.parse_marked_section(i);
        }
        let head = raw.as_bytes().get(i..i + 9);
        if head.is_some_and(|h| h.eq_ignore_ascii_case(b"<!doctype")) {
            return Ok(raw[i + 9..].find('>').map(|k| i + 9 + k + 1));
        }
        Ok(raw[i + 2..].find('>').map(|k| i + 2 + k + 1))
    }

    /// `parse_marked_section(i)` with `_scan_name(i + 3, i)`.
    fn parse_marked_section(&mut self, i: usize) -> std::result::Result<Option<usize>, Raised> {
        let raw = self.raw;
        let at = i + 3;
        if at == raw.len() {
            return Ok(None);
        }
        let bytes = raw.as_bytes();
        if !bytes[at].is_ascii_alphabetic() {
            let shown: String = raw[i..].chars().take(20).collect();
            return Err(Raised::new(
                "AssertionError",
                format!("expected name token at {shown:?}"),
            ));
        }
        let mut p = at + 1;
        while bytes
            .get(p)
            .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            p += 1;
        }
        let s_end = skip_space(raw, p);
        if s_end == raw.len() {
            return Ok(None);
        }
        let name = py_strip(&raw[at..s_end]).to_ascii_lowercase();
        let close = match name.as_str() {
            "temp" | "cdata" | "ignore" | "include" | "rcdata" => marked_close(raw, at, true),
            "if" | "else" | "endif" => marked_close(raw, at, false),
            _ => {
                let shown: String = raw[at..s_end].chars().collect();
                return Err(Raised::new(
                    "AssertionError",
                    format!("unknown status keyword {shown:?} in marked section"),
                ));
            }
        };
        Ok(close)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Events(Vec<String>);

    impl Handler for Events {
        fn start(
            &mut self,
            tag: &str,
            attrs: &[(String, Option<String>)],
            line: usize,
            column: usize,
        ) -> Handled {
            self.0
                .push(format!("start {tag} {line}:{column} {attrs:?}"));
            Ok(())
        }
        fn end(&mut self, tag: &str) -> Handled {
            self.0.push(format!("end {tag}"));
            Ok(())
        }
        fn data(&mut self, text: &str) -> Handled {
            match self.0.last_mut() {
                Some(last) if last.starts_with("data ") => last.push_str(text),
                _ => self.0.push(format!("data {text}")),
            }
            Ok(())
        }
    }

    fn events(text: &str) -> Vec<String> {
        let mut out = Events::default();
        parse(text, &mut out).expect("parse");
        out.0
    }

    #[test]
    fn tags_attributes_and_positions_are_pythons() {
        let got = events("<A Href='x&amp;y' b=c d>t\u{e9}<br/>\n  <I x=\"1\">&#160;</I >");
        assert_eq!(
            got,
            [
                r#"start a 1:0 [("href", Some("x&y")), ("b", Some("c")), ("d", None)]"#,
                "data t\u{e9}",
                "start br 1:26 []",
                "end br",
                "data \n  ",
                r#"start i 2:2 [("x", Some("1"))]"#,
                "data \u{a0}",
                "end i",
            ]
        );
    }

    #[test]
    fn script_comments_and_marked_sections() {
        let got = events("<script>a<b></script ><!-- <x> --><![CDATA[<y>]]><p>z");
        assert_eq!(
            got,
            [
                "start script 1:0 []",
                "data a<b>",
                "end script",
                "start p 1:49 []",
                "data z"
            ]
        );
        // `</ x>` is an end tag, `</>` nothing, a `<` before a digit text.
        assert_eq!(
            events("a < b <1 </ x> </>"),
            ["data a < b <1 ", "end x", "data  "]
        );
        let mut out = Events::default();
        let raised = parse("<![bogus[ x ]]>", &mut out).expect_err("unknown keyword");
        assert_eq!(raised.class, "AssertionError");
    }

    #[test]
    fn unclosed_quotes_backtrack_as_python() {
        // `a= "b c>`: the space before the quote ends the value empty; `"b` is the next name.
        assert_eq!(
            events("<x a= \"b c>"),
            [r#"start x 1:0 [("a", Some("")), ("\"b", None), ("c", None)]"#]
        );
        // `a=="b>`: the value is bare from the second `=`.
        assert_eq!(
            events("<x a==\"b>"),
            [r#"start x 1:0 [("a", Some("=\"b"))]"#]
        );
        // `a="b>` never closes: incomplete, then text to the `>`.
        assert_eq!(events("<x a=\"b>t"), ["data <x a=\"b>t"]);
    }
}
