//! JSON the way Python's `json` module reads and writes the analysis documents — what the
//! purge needs to rewrite a stored `company_analysis.v1` text without reformatting it.
//!
//! The producer writes a document with `json.dumps(doc, ensure_ascii=False, indent=2) + "\n"`
//! (`stockbot.shared.utils.atomic_json.json_document_text`) and addresses it with the sha256 of
//! `json.dumps(body, sort_keys=True, ensure_ascii=False, separators=(",", ":"))`
//! (`build_company_analysis.content_analysis_id`). A generic serializer differs from both: object
//! key order (serde's map sorts), number spelling (`1e-05` / `1e+16` / `-0.0` are Python `repr`)
//! and escapes. So this tree keeps object members in document order and every number as the
//! lexeme the producer wrote — Python wrote it with `float.__repr__` / `int.__str__`, which is
//! also what `json.dumps` writes into the content address — and re-emits strings with Python's
//! escape table. Whether that holds for a given document is never assumed: the purge re-emits
//! the original first and requires its own bytes and its own `analysis_id` back.

use sha2::{Digest, Sha256};

/// A JSON value with its members in document order and its numbers as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Json {
    /// `null`.
    Null,
    /// `true` / `false`.
    Bool(bool),
    /// A number, its lexeme verbatim.
    Number(String),
    /// A string, decoded.
    Str(String),
    /// An array.
    Array(Vec<Json>),
    /// An object, members in document order (keys unique).
    Object(Vec<(String, Json)>),
}

impl Json {
    /// Member `key` of an object.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(members) => members.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Member `key` of an object, mutable.
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Json> {
        match self {
            Json::Object(members) => members.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// The string, when this is one.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
}

/// Deepest nesting accepted (the documents are a few levels deep).
const MAX_DEPTH: usize = 256;

/// Parses `text` as one JSON value (`json.loads` grammar without its `NaN`/`Infinity`
/// extensions, which the producer never writes). A repeated object key is refused: Python would
/// keep the last one, so the text would not be what the parsed value re-emits.
pub fn parse(text: &str) -> Result<Json, String> {
    let mut parser = Parser {
        bytes: text.as_bytes(),
        text,
        at: 0,
    };
    parser.skip_ws();
    let value = parser.value(0)?;
    parser.skip_ws();
    if parser.at != parser.bytes.len() {
        return Err(format!("trailing data at byte {}", parser.at));
    }
    Ok(value)
}

struct Parser<'a> {
    bytes: &'a [u8],
    text: &'a str,
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.peek() {
            self.at += 1;
        }
    }

    fn fail<T>(&self, what: &str) -> Result<T, String> {
        Err(format!("{what} at byte {}", self.at))
    }

    fn eat(&mut self, literal: &str) -> bool {
        if self.bytes[self.at..].starts_with(literal.as_bytes()) {
            self.at += literal.len();
            true
        } else {
            false
        }
    }

    fn value(&mut self, depth: usize) -> Result<Json, String> {
        if depth > MAX_DEPTH {
            return self.fail("nesting too deep");
        }
        match self.peek() {
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => Ok(Json::Str(self.string()?)),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(b't') if self.eat("true") => Ok(Json::Bool(true)),
            Some(b'f') if self.eat("false") => Ok(Json::Bool(false)),
            Some(b'n') if self.eat("null") => Ok(Json::Null),
            _ => self.fail("expected a value"),
        }
    }

    fn object(&mut self, depth: usize) -> Result<Json, String> {
        self.at += 1;
        let mut members: Vec<(String, Json)> = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.at += 1;
            return Ok(Json::Object(members));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return self.fail("expected an object key");
            }
            let key = self.string()?;
            if members.iter().any(|(k, _)| *k == key) {
                return self.fail(&format!("repeated key {key:?}"));
            }
            self.skip_ws();
            if self.peek() != Some(b':') {
                return self.fail("expected ':'");
            }
            self.at += 1;
            self.skip_ws();
            let value = self.value(depth + 1)?;
            members.push((key, value));
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b'}') => {
                    self.at += 1;
                    return Ok(Json::Object(members));
                }
                _ => return self.fail("expected ',' or '}'"),
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<Json, String> {
        self.at += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.at += 1;
            return Ok(Json::Array(items));
        }
        loop {
            self.skip_ws();
            items.push(self.value(depth + 1)?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b']') => {
                    self.at += 1;
                    return Ok(Json::Array(items));
                }
                _ => return self.fail("expected ',' or ']'"),
            }
        }
    }

    /// Skips a run of ASCII digits; returns how many.
    fn digits(&mut self) -> usize {
        let from = self.at;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.at += 1;
        }
        self.at - from
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.at;
        if self.peek() == Some(b'-') {
            self.at += 1;
        }
        match self.peek() {
            Some(b'0') => self.at += 1,
            Some(b'1'..=b'9') => {
                self.digits();
            }
            _ => return self.fail("bad number"),
        }
        if self.peek() == Some(b'.') {
            self.at += 1;
            if self.digits() == 0 {
                return self.fail("bad fraction");
            }
        }
        if let Some(b'e' | b'E') = self.peek() {
            self.at += 1;
            if let Some(b'+' | b'-') = self.peek() {
                self.at += 1;
            }
            if self.digits() == 0 {
                return self.fail("bad exponent");
            }
        }
        Ok(Json::Number(self.text[start..self.at].to_string()))
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let Some(chunk) = self.text.get(self.at..self.at + 4) else {
            return self.fail("short \\u escape");
        };
        if !chunk.bytes().all(|b| b.is_ascii_hexdigit()) {
            return self.fail("bad \\u escape");
        }
        let value = u32::from_str_radix(chunk, 16).or_else(|_| self.fail("bad \\u escape"))?;
        self.at += 4;
        Ok(value)
    }

    fn string(&mut self) -> Result<String, String> {
        self.at += 1;
        let mut out = String::new();
        loop {
            let run = self.at;
            while let Some(b) = self.peek() {
                if b == b'"' || b == b'\\' || b < 0x20 {
                    break;
                }
                self.at += 1;
            }
            out.push_str(&self.text[run..self.at]);
            match self.peek() {
                Some(b'"') => {
                    self.at += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.at += 1;
                    let Some(escape) = self.peek() else {
                        return self.fail("unterminated escape");
                    };
                    self.at += 1;
                    match escape {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let high = self.hex4()?;
                            let code = if (0xD800..0xDC00).contains(&high) {
                                if !self.eat("\\u") {
                                    return self.fail("lone surrogate");
                                }
                                let low = self.hex4()?;
                                if !(0xDC00..0xE000).contains(&low) {
                                    return self.fail("lone surrogate");
                                }
                                0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00)
                            } else {
                                high
                            };
                            match char::from_u32(code) {
                                Some(c) => out.push(c),
                                None => return self.fail("lone surrogate"),
                            }
                        }
                        _ => return self.fail("bad escape"),
                    }
                }
                Some(_) => return self.fail("control character in string"),
                None => return self.fail("unterminated string"),
            }
        }
    }
}

/// A string as `json.dumps(..., ensure_ascii=False)` writes it: `"` `\` and the C0 controls
/// escaped (`\b \f \n \r \t` by name, the rest `\u00xx`), everything else verbatim.
fn write_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write_scalar(out: &mut String, value: &Json) {
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(true) => out.push_str("true"),
        Json::Bool(false) => out.push_str("false"),
        Json::Number(lexeme) => out.push_str(lexeme),
        Json::Str(s) => write_str(out, s),
        Json::Array(_) | Json::Object(_) => unreachable!("containers are written by their caller"),
    }
}

/// `json.dumps(value, ensure_ascii=False, indent=2)` (no trailing newline).
pub fn dumps_pretty(value: &Json) -> String {
    let mut out = String::new();
    pretty(&mut out, value, 0);
    out
}

fn indent(out: &mut String, level: usize) {
    out.push('\n');
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn pretty(out: &mut String, value: &Json, level: usize) {
    match value {
        Json::Array(items) if items.is_empty() => out.push_str("[]"),
        Json::Object(members) if members.is_empty() => out.push_str("{}"),
        Json::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                indent(out, level + 1);
                pretty(out, item, level + 1);
            }
            indent(out, level);
            out.push(']');
        }
        Json::Object(members) => {
            out.push('{');
            for (i, (key, item)) in members.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                indent(out, level + 1);
                write_str(out, key);
                out.push_str(": ");
                pretty(out, item, level + 1);
            }
            indent(out, level);
            out.push('}');
        }
        scalar => write_scalar(out, scalar),
    }
}

/// `json.dumps(value, sort_keys=True, ensure_ascii=False, separators=(",", ":"))`. Python sorts
/// `str` keys by code point, which is the byte order of their UTF-8.
pub fn dumps_sorted_compact(value: &Json) -> String {
    let mut out = String::new();
    compact(&mut out, value);
    out
}

fn compact(out: &mut String, value: &Json) {
    match value {
        Json::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                compact(out, item);
            }
            out.push(']');
        }
        Json::Object(members) => {
            let mut sorted: Vec<&(String, Json)> = members.iter().collect();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            out.push('{');
            for (i, (key, item)) in sorted.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_str(out, key);
                out.push(':');
                compact(out, item);
            }
            out.push('}');
        }
        scalar => write_scalar(out, scalar),
    }
}

/// `build_company_analysis.content_analysis_id`: `analysis_` + the first 24 hex digits of the
/// sha256 of the document's body (every member but `schema_version` and `analysis_id`) in the
/// sorted compact form. `None` when `doc` is not an object.
pub fn content_analysis_id(doc: &Json) -> Option<String> {
    let Json::Object(members) = doc else {
        return None;
    };
    let body = Json::Object(
        members
            .iter()
            .filter(|(key, _)| key != "schema_version" && key != "analysis_id")
            .cloned()
            .collect(),
    );
    let digest = hex::encode(Sha256::digest(dumps_sorted_compact(&body).as_bytes()));
    Some(format!("analysis_{}", &digest[..24]))
}

/// The stored text of `doc` as the producer writes it (`json_document_text`: LF, trailing
/// newline).
pub fn document_text(doc: &Json) -> String {
    dumps_pretty(doc) + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_member_order_number_lexemes_and_python_escapes() {
        let text = "{\n  \"b\": 1e-05,\n  \"a\": [\n    -0.0,\n    1e+16,\n    123456789012345678901234567890\n  ],\n  \"s\": \"\\\"\\\\/\\n\\u0001\\u001f\u{2028}\u{7f}📈\",\n  \"e\": {},\n  \"l\": []\n}";
        let value = parse(text).unwrap();
        assert_eq!(dumps_pretty(&value), text);
        assert_eq!(
            dumps_sorted_compact(&value),
            "{\"a\":[-0.0,1e+16,123456789012345678901234567890],\"b\":1e-05,\"e\":{},\"l\":[],\"s\":\"\\\"\\\\/\\n\\u0001\\u001f\u{2028}\u{7f}📈\"}"
        );
    }

    #[test]
    fn decodes_escapes_python_writes_differently_and_refuses_what_it_cannot_keep() {
        // `\/` and `\u00e9` decode; re-emitted they are `/` and `é` — the round-trip check of the
        // caller is what refuses a document whose text was not written by `json.dumps`.
        let value = parse("{\"k\": \"\\/\\u00e9\\ud83d\\udcc8\"}").unwrap();
        assert_eq!(value.get("k").and_then(Json::as_str), Some("/é📈"));
        assert!(parse("{\"k\": 1, \"k\": 2}").is_err());
        assert!(parse("{\"k\": \"\\ud83d\"}").is_err());
        assert!(parse("[1, 2,]").is_err());
        assert!(parse("NaN").is_err());
        assert!(parse("{} x").is_err());
        assert!(parse("01").is_err());
    }
}
