//! A 10-K's inline XBRL, parsed for the readers that keep some of its numeric facts
//! (`crate::segments_us` the segment, product and geography figures, `crate::customers_us` the
//! customer and supplier concentration): its contexts (explicit dimensions, period), its units,
//! its `ix:nonFraction` facts and where each sits in the document. Tags and attribute names in
//! any case (a browser's serialization lowercases them).
//!
//! The readers that must give what a Python `HTMLParser` reader gave — positions as line and
//! column, the namespace declarations in scope at each element, `ix:exclude` nesting, a repeated
//! context, unit or field (`crate::company_us::segment_facts`, the research bundle's dimension
//! facts) — use [`inline`] over [`html`] instead; these regex readers stay as they are for
//! `segments.v1` and the customer facts.

pub mod html;
pub mod inline;
mod pytables;

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|e| panic!("ixbrl regex {pattern:?}: {e}"))
}

static CONTEXT: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?is)<xbrli:context\b[^>]*\bid="([^"]+)"[^>]*>(.*?)</xbrli:context>"#));
static MEMBER: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?is)<xbrldi:explicitMember\b[^>]*\bdimension="([^"]+)"[^>]*>\s*([^<\s]+)\s*</xbrldi:explicitMember>"#,
    )
});
static TYPED: LazyLock<Regex> = LazyLock::new(|| re(r"(?is)<xbrldi:typedMember\b"));
static START: LazyLock<Regex> = LazyLock::new(|| re(r"(?is)<xbrli:startDate>\s*([^<\s]+)\s*<"));
static END: LazyLock<Regex> = LazyLock::new(|| re(r"(?is)<xbrli:endDate>\s*([^<\s]+)\s*<"));
static INSTANT: LazyLock<Regex> = LazyLock::new(|| re(r"(?is)<xbrli:instant>\s*([^<\s]+)\s*<"));
static UNIT: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?is)<xbrli:unit\b[^>]*\bid="([^"]+)"[^>]*>(.*?)</xbrli:unit>"#));
static MEASURE: LazyLock<Regex> = LazyLock::new(|| re(r"(?is)<xbrli:measure>\s*([^<\s]+)\s*<"));
static FACT: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?is)<ix:nonFraction\b([^>]*)>(.*?)</ix:nonFraction>"));
static TAG: LazyLock<Regex> = LazyLock::new(|| re(r"<[^>]*>"));

/// One context.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Context {
    /// Its explicit dimensions, (axis, member), in document order.
    pub dims: Vec<(String, String)>,
    /// It has a typed dimension.
    pub typed: bool,
    /// `startDate`.
    pub start: Option<String>,
    /// `endDate`.
    pub end: Option<String>,
    /// `instant`.
    pub instant: Option<String>,
}

impl Context {
    /// The member of `axis`, if the context names one.
    pub fn member(&self, axis: &str) -> Option<&str> {
        self.dims
            .iter()
            .find(|(a, _)| a == axis)
            .map(|(_, m)| m.as_str())
    }
}

/// The contexts of `document` by id.
pub fn contexts(document: &str) -> HashMap<String, Context> {
    CONTEXT
        .captures_iter(document)
        .map(|caps| {
            let body = &caps[2];
            let date = |pattern: &Regex| pattern.captures(body).map(|c| c[1].to_owned());
            let context = Context {
                dims: MEMBER
                    .captures_iter(body)
                    .map(|m| (m[1].to_owned(), m[2].to_owned()))
                    .collect(),
                typed: TYPED.is_match(body),
                start: date(&START),
                end: date(&END),
                instant: date(&INSTANT),
            };
            (caps[1].to_owned(), context)
        })
        .collect()
}

/// The units of one measure (an amount's currency, `pure`, `shares`) by id; a divide unit (USD
/// per share) is not one.
pub fn units(document: &str) -> HashMap<String, String> {
    UNIT.captures_iter(document)
        .filter_map(|caps| {
            let measures: Vec<String> = MEASURE
                .captures_iter(&caps[2])
                .map(|m| m[1].to_owned())
                .collect();
            (measures.len() == 1).then(|| (caps[1].to_owned(), measures[0].clone()))
        })
        .collect()
}

/// The value of attribute `name` (any case) in `attrs`, double-quoted.
pub fn attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let lower = attrs.to_ascii_lowercase();
    let needle = format!("{}=\"", name.to_ascii_lowercase());
    let mut from = 0;
    while let Some(at) = lower[from..].find(&needle).map(|i| from + i) {
        from = at + needle.len();
        if at > 0 && lower.as_bytes()[at - 1].is_ascii_alphanumeric() {
            continue;
        }
        let rest = &attrs[from..];
        return rest.find('"').map(|end| &rest[..end]);
    }
    None
}

/// One `ix:nonFraction`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fact<'a> {
    /// Its attributes, as written.
    pub attrs: &'a str,
    /// Its content, as written.
    pub inner: &'a str,
    /// The element's first byte in the document.
    pub start: usize,
    /// The byte after the element.
    pub end: usize,
}

impl<'a> Fact<'a> {
    /// Attribute `name` (any case).
    pub fn attr(&self, name: &str) -> Option<&'a str> {
        attr(self.attrs, name)
    }

    /// The printed text: the content without its tags, trimmed, references decoded.
    pub fn text(&self) -> String {
        crate::dart_tables::unescape(TAG.replace_all(self.inner, "").trim())
    }
}

/// The `ix:nonFraction` facts of `document`, in document order.
pub fn facts(document: &str) -> impl Iterator<Item = Fact<'_>> {
    FACT.captures_iter(document).filter_map(|caps| {
        let whole = caps.get(0)?;
        Some(Fact {
            attrs: caps.get(1)?.as_str(),
            inner: caps.get(2)?.as_str(),
            start: whole.start(),
            end: whole.end(),
        })
    })
}

/// `text` without its tags, references decoded, whitespace (and zero-width spaces) collapsed.
pub fn plain(text: &str) -> String {
    let stripped = TAG.replace_all(text, " ");
    crate::dart_tables::unescape(&stripped)
        .replace('\u{200b}', "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
