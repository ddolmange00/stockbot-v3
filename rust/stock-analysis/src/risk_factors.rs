//! What a company's own filings say could go wrong (`risk_factors.v1`, RPT-N6 —
//! `docs/research/2026-10-14-report-gaps-design.md` "RPT-N3–N8"): one row per risk the filing
//! names, its heading and the start of its text.
//!
//! * Sources — the provider cache the `stock-filings` fetchers keep for the instruments in scope
//!   (the runner's interest and the requested ones), each the cut section only:
//!   - KR `INVESTMENT_RISK`: the latest 증권신고서 (equity or debt) of the 365 days back, its
//!     「III. 투자위험요소」 ([`kr_section`] on [`INVESTMENT_RISKS_TITLE`]) — `riskdoc_<rcept_no>`,
//!     section [`SECTION_INVESTMENT_RISKS`]. The 핵심투자위험 summary is not read. Each boxed risk
//!     (a one-row, one-cell table whose first line is `가.` … `하.` or `가)` …, bracketed or not)
//!     of each category (`사업위험` · `회사위험` · `기타위험`, the SECTION-2 titles) is a row; the
//!     box's text after its heading is the excerpt.
//!   - KR `FINANCIAL_RISK_MANAGEMENT`, when no 증권신고서 is kept: the latest 사업보고서's
//!     「위험관리 및 파생거래」 ([`RISK_MANAGEMENT_TITLE`], section [`SECTION_RISK_MANAGEMENT`]) —
//!     how the company manages financial risk (credit, liquidity, market, capital), **not** its
//!     business risks; the report labels it so. Its headed items ([`financial_risk_management`])
//!     are rows; tables are not read into the excerpt.
//!   - US `TENK_RISK_FACTOR`: the latest 10-K's (or 10-K/A's) Item 1A ([`item_1a`]) —
//!     `tenk_<cik>_<accession>`. Each emphasized risk heading under its emphasized category
//!     heading is a row ([`item_1a_risks`]).
//! * A section that states no item (a pointer such as "기재를 생략합니다", a smaller reporting
//!   company's "Not applicable") is one row with no title: `line_no` 0, the section's words as the
//!   excerpt — never an empty answer, never presented as a risk. A 투자위험요소 section with no box
//!   read is not written (`RISK_NO_ITEMS`, counted).
//! * Text: tags removed, entities decoded, spaces collapsed. An inline tag (`SPAN`, `b`, `i`,
//!   `font`, `ix:*` …) joins its text without a space (`영향</SPAN><SPAN>을` reads `영향을`); any
//!   other tag separates words. A DART XML line break is formatting, never inside a text (measured
//!   on five documents: none of 858 line breaks fell inside a text), so it is dropped; an HTML one
//!   is a space.
//! * An excerpt is at most [`EXCERPT_CHARS`] characters, cut at the last sentence end past half of
//!   it.
//! * Available: KR from the receipt's day — the next day's 00:00 UTC; US the acceptance instant
//!   (else the same day rule on the filing date).
//! * Every instrument of the filer (a preferred share beside its common) carries the filer's rows.
//! * Partition `market=<M>/bucket=<NN>` ([`crate::statements::bucket_of`] of the instrument), the
//!   market's kept sections read into it each run (a partition replaced whole).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use arrow::array::{Date32Array, Int32Array, Int64Array, StringArray};
use arrow::record_batch::RecordBatch;
use serde_json::Value;
use stock_lake::analysis_schema::{RISK_FACTORS_DATASET, RISK_FACTORS_V1, risk_factors_schema_v1};

use crate::compute::{CommitReport, commit_one};
use crate::dart_tables::{collapse, key, unescape};
use crate::error::{Result, invalid};
use crate::ingest::read_committed;
use crate::ownership::day_after_ns;
use crate::statements::{BUCKETS, bucket_of, partition};
use crate::table::{Cell, Table, column, opt_str};

use markup::{Element, Node, is_inline};

/// The producer's rule version.
pub const RULE_VERSION: &str = "risk-factors.2026-10-14.1";

/// The columns a row is one of (the commit's key).
const KEY_COLUMNS: [&str; 4] = ["instrument_id", "kind", "receipt_no", "line_no"];

/// An excerpt's most characters.
pub const EXCERPT_CHARS: usize = 900;

/// A boxed risk's heading's most characters (a longer first line is a quotation, not a heading).
const TITLE_CHARS: usize = 120;

/// A 위험관리 heading's most characters.
const HEADING_CHARS: usize = 60;

/// An Item 1A category heading's characters are fewer.
const CATEGORY_CHARS: usize = 80;

/// The ordinals a boxed risk is numbered with (`가.` … `하.`).
const INITIALS: &str = "가나다라마바사아자차카타파하";

/// A table's cells.
const CELLS: &[&str] = &["td", "th", "te", "tu"];

/// The 증권신고서 section's title key ([`kr_section`]).
pub const INVESTMENT_RISKS_TITLE: &str = "투자위험요소";

/// The 사업보고서 section's title key ([`kr_section`]).
pub const RISK_MANAGEMENT_TITLE: &str = "위험관리및파생거래";

/// The days back a 증권신고서's 투자위험요소 is read and shown (the lead's decision: the latest of a
/// year).
pub const REGISTRATION_DAYS: i32 = 365;

/// The days back a 사업보고서's 위험관리 및 파생거래 is read and shown (a year and a quarter: a late
/// filer's included).
pub const ANNUAL_DAYS: i32 = 456;

/// The days back a 10-K's Item 1A is read and shown (a year and a half: a late filer's included).
pub const TENK_DAYS: i32 = 550;

/// A `riskdoc_` entry's `section`: the 증권신고서's 투자위험요소.
pub const SECTION_INVESTMENT_RISKS: &str = "investment_risks";

/// A `riskdoc_` entry's `section`: the 사업보고서's 위험관리 및 파생거래.
pub const SECTION_RISK_MANAGEMENT: &str = "risk_management";

/// What a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// A risk a 증권신고서's 투자위험요소 names (KR).
    InvestmentRisk,
    /// A headed item of a 사업보고서's 위험관리 및 파생거래 — financial risk management, not a
    /// business risk (KR).
    FinancialRiskManagement,
    /// A risk factor of a 10-K's Item 1A (US).
    TenKRiskFactor,
}

impl Kind {
    /// Its `kind` code.
    pub fn code(self) -> &'static str {
        match self {
            Kind::InvestmentRisk => "INVESTMENT_RISK",
            Kind::FinancialRiskManagement => "FINANCIAL_RISK_MANAGEMENT",
            Kind::TenKRiskFactor => "TENK_RISK_FACTOR",
        }
    }

    /// The kind of a `kind` code.
    pub fn from_code(code: &str) -> Option<Kind> {
        [
            Kind::InvestmentRisk,
            Kind::FinancialRiskManagement,
            Kind::TenKRiskFactor,
        ]
        .into_iter()
        .find(|kind| kind.code() == code)
    }
}

/// One item a section names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// The heading it is under (KR the category, 위험관리 the top heading, US the category).
    pub category: Option<String>,
    /// Its heading, the ordinal removed.
    pub title: String,
    /// The start of its text ([`EXCERPT_CHARS`]); `None` when it states none.
    pub excerpt: Option<String>,
}

/// What a section reads as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reading {
    /// The items it names, in its order.
    Items(Vec<Item>),
    /// A section that names no item: its words ([`EXCERPT_CHARS`]).
    Statement(String),
}

/// One row of `risk_factors.v1` (the schema's doc).
#[derive(Clone, Debug, PartialEq)]
pub struct RiskRow {
    /// Raw venue ticker (KR code, US ticker).
    pub instrument_id: String,
    /// `KR` | `US`.
    pub market: String,
    /// What the row is.
    pub kind: Kind,
    /// The filing (DART `rcept_no`, SEC accession number).
    pub receipt_no: String,
    /// The item within the filing's section, from 0 (the section's statement is 0).
    pub line_no: i32,
    /// The heading the item is under.
    pub category: Option<String>,
    /// The item's heading; `None` on a section's statement.
    pub title: Option<String>,
    /// The start of the item's text, or the statement's words.
    pub excerpt: Option<String>,
    /// The filing's name as listed (`증권신고서(지분증권)`, `사업보고서 (2025.12)`, `10-K`).
    pub document: String,
    /// The filing day.
    pub filed_on: i32,
    /// When this system could know it (module doc).
    pub available_at_ns: i64,
    /// The source (`dart_riskdoc`, `sec_tenk`).
    pub source_id: String,
    /// The cache entry it was read from.
    pub source_revision: String,
    /// [`RULE_VERSION`].
    pub rule_version: String,
    /// When the row was made.
    pub computed_at_ns: i64,
}

mod markup {
    //! A tolerant reader of DART XML and HTML into a tree: a close tag closes the nearest open
    //! element of its name (and every element opened inside it), a close tag with none open is
    //! ignored, a void or self-closed element has no children, comments and declarations are
    //! skipped. Text is kept raw (entities as written).

    /// A node.
    #[derive(Clone, Debug)]
    pub(crate) enum Node {
        /// Text, as written.
        Text(String),
        /// An element.
        Element(Element),
    }

    /// An element.
    #[derive(Clone, Debug)]
    pub(crate) struct Element {
        /// Its name, lowercase (`span`, `section-2`, `ix:nonnumeric`).
        pub(crate) name: String,
        /// Its attributes, as written.
        pub(crate) attrs: String,
        /// The byte offset of its open tag's `<`.
        pub(crate) start: usize,
        /// Its children.
        pub(crate) children: Vec<Node>,
    }

    /// The elements whose tags join text without a space.
    const INLINE: [&str; 16] = [
        "span", "a", "b", "i", "u", "font", "strong", "em", "sup", "sub", "small", "big", "s",
        "strike", "abbr", "code",
    ];

    /// The elements that never have children.
    const VOID: [&str; 12] = [
        "br", "img", "col", "hr", "meta", "input", "link", "area", "base", "wbr", "param", "source",
    ];

    /// Whether an element's tags join text without a space.
    pub(crate) fn is_inline(name: &str) -> bool {
        INLINE.contains(&name) || name.starts_with("ix:")
    }

    fn push_text(stack: &mut [Element], text: &str) {
        if let Some(top) = stack.last_mut() {
            top.children.push(Node::Text(text.to_owned()));
        }
    }

    fn close_top(stack: &mut Vec<Element>) {
        if let Some(done) = stack.pop()
            && let Some(parent) = stack.last_mut()
        {
            parent.children.push(Node::Element(done));
        }
    }

    /// The nodes of `markup`.
    pub(crate) fn parse(markup: &str) -> Vec<Node> {
        let mut stack = vec![Element {
            name: String::new(),
            attrs: String::new(),
            start: 0,
            children: Vec::new(),
        }];
        let mut pos = 0;
        while pos < markup.len() {
            let Some(lt) = markup[pos..].find('<').map(|i| pos + i) else {
                push_text(&mut stack, &markup[pos..]);
                break;
            };
            if lt > pos {
                push_text(&mut stack, &markup[pos..lt]);
            }
            if markup[lt..].starts_with("<!--") {
                match markup[lt + 4..].find("-->") {
                    Some(end) => {
                        pos = lt + 4 + end + 3;
                        continue;
                    }
                    None => break,
                }
            }
            let Some(gt) = markup[lt + 1..].find('>').map(|i| lt + 1 + i) else {
                push_text(&mut stack, &markup[lt..]);
                break;
            };
            let tag = &markup[lt + 1..gt];
            if tag.starts_with('!') || tag.starts_with('?') {
                pos = gt + 1;
                continue;
            }
            let (closing, body) = match tag.strip_prefix('/') {
                Some(rest) => (true, rest),
                None => (false, tag),
            };
            let name_len = body
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'_' | b'-'))
                .count();
            let name = body[..name_len].to_ascii_lowercase();
            if !name.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) {
                push_text(&mut stack, "<");
                pos = lt + 1;
                continue;
            }
            pos = gt + 1;
            if closing {
                if let Some(depth) = (1..stack.len()).rev().find(|&d| stack[d].name == name) {
                    while stack.len() > depth {
                        close_top(&mut stack);
                    }
                }
                continue;
            }
            let mut attrs = body[name_len..].trim();
            let self_closing = attrs.ends_with('/');
            if self_closing {
                attrs = attrs[..attrs.len() - 1].trim();
            }
            let element = Element {
                name,
                attrs: attrs.to_owned(),
                start: lt,
                children: Vec::new(),
            };
            if self_closing || VOID.contains(&element.name.as_str()) {
                if let Some(top) = stack.last_mut() {
                    top.children.push(Node::Element(element));
                }
            } else {
                stack.push(element);
            }
        }
        while stack.len() > 1 {
            close_top(&mut stack);
        }
        stack.pop().map(|root| root.children).unwrap_or_default()
    }

    /// The value of the attribute `name` (lowercase) in `attrs`, quoted with `"` or `'`.
    pub(crate) fn attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
        let lower = attrs.to_ascii_lowercase();
        let mut from = 0;
        while let Some(at) = lower[from..].find(name).map(|i| from + i) {
            from = at + name.len();
            let Some(rest) = attrs[from..].trim_start().strip_prefix('=') else {
                continue;
            };
            let rest = rest.trim_start();
            let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
                continue;
            };
            if let Some(end) = rest[1..].find(quote) {
                return Some(&rest[1..=end]);
            }
        }
        None
    }
}

/// How line breaks read (module doc "Text").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// DART XML: a line break is formatting.
    Dart,
    /// HTML: a line break is a space.
    Html,
}

fn push_raw(out: &mut String, text: &str, mode: Mode) {
    match mode {
        Mode::Dart => out.extend(text.chars().filter(|c| !matches!(c, '\r' | '\n'))),
        Mode::Html => out.push_str(text),
    }
}

fn raw(nodes: &[Node], mode: Mode, out: &mut String) {
    for node in nodes {
        match node {
            Node::Text(text) => push_raw(out, text, mode),
            Node::Element(el) => {
                let block = !is_inline(&el.name);
                if block {
                    out.push(' ');
                }
                raw(&el.children, mode, out);
                if block {
                    out.push(' ');
                }
            }
        }
    }
}

fn finish(raw: &str) -> String {
    collapse(&unescape(raw))
}

fn text_of(nodes: &[Node], mode: Mode) -> String {
    let mut out = String::new();
    raw(nodes, mode, &mut out);
    finish(&out)
}

/// A DART text node's words.
fn dart_text(text: &str) -> String {
    let mut out = String::new();
    push_raw(&mut out, text, Mode::Dart);
    finish(&out)
}

/// `text` cut to [`EXCERPT_CHARS`] (module doc).
fn cut(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= EXCERPT_CHARS {
        return text.to_owned();
    }
    let head = &chars[..EXCERPT_CHARS];
    let end = (0..EXCERPT_CHARS - 1)
        .rev()
        .find(|&i| head[i] == '.' && head[i + 1] == ' ');
    match end {
        Some(i) if i >= EXCERPT_CHARS / 2 => head[..=i].iter().collect(),
        _ => head.iter().collect(),
    }
}

fn excerpt_of(text: &str) -> Option<String> {
    let excerpt = cut(text);
    (!excerpt.is_empty()).then_some(excerpt)
}

fn descendants<'a>(nodes: &'a [Node], name: &str, into_match: bool, out: &mut Vec<&'a Element>) {
    for node in nodes {
        if let Node::Element(el) = node {
            if el.name == name {
                out.push(el);
                if !into_match {
                    continue;
                }
            }
            descendants(&el.children, name, into_match, out);
        }
    }
}

fn count_outside_tables(nodes: &[Node], names: &[&str]) -> usize {
    nodes
        .iter()
        .map(|node| match node {
            Node::Element(el) => {
                usize::from(names.contains(&el.name.as_str()))
                    + if el.name == "table" {
                        0
                    } else {
                        count_outside_tables(&el.children, names)
                    }
            }
            Node::Text(_) => 0,
        })
        .sum()
}

fn first_outside_tables<'a>(nodes: &'a [Node], names: &[&str]) -> Option<&'a Element> {
    nodes.iter().find_map(|node| match node {
        Node::Element(el) if names.contains(&el.name.as_str()) => Some(el),
        Node::Element(el) if el.name != "table" => first_outside_tables(&el.children, names),
        _ => None,
    })
}

/// `가. name` / `가) name` → `name` (at most [`TITLE_CHARS`]).
fn strip_ordinal(text: &str) -> Option<String> {
    let mut chars = text.chars();
    let first = chars.next()?;
    if !INITIALS.contains(first) {
        return None;
    }
    let rest = chars.as_str().trim_start();
    let rest = rest.strip_prefix('.').or_else(|| rest.strip_prefix(')'))?;
    let name = rest.trim();
    (!name.is_empty() && name.chars().count() <= TITLE_CHARS).then(|| name.to_owned())
}

/// `1. 사업위험` → `사업위험`.
fn strip_number(text: &str) -> String {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0
        && let Some(rest) = text[digits..].trim_start().strip_prefix('.')
    {
        return rest.trim_start().to_owned();
    }
    text.to_owned()
}

/// The element whose own text comes first: `el`, or the `SPAN`/`P` its first words are in.
fn holder_in(el: &Element) -> &Element {
    for child in &el.children {
        match child {
            Node::Text(text) => {
                if !dart_text(text).is_empty() {
                    return el;
                }
            }
            Node::Element(inner) => {
                if text_of(&inner.children, Mode::Dart).is_empty() {
                    continue;
                }
                if matches!(inner.name.as_str(), "span" | "p") {
                    return holder_in(inner);
                }
                return el;
            }
        }
    }
    el
}

fn after_holder(nodes: &[Node], holder: &Element, seen: &mut bool, out: &mut String) {
    for node in nodes {
        match node {
            Node::Text(text) => {
                if *seen {
                    push_raw(out, text, Mode::Dart);
                }
            }
            Node::Element(el) => {
                if std::ptr::eq(el, holder) {
                    *seen = true;
                    continue;
                }
                let block = !is_inline(&el.name);
                if block && *seen {
                    out.push(' ');
                }
                after_holder(&el.children, holder, seen, out);
                if block && *seen {
                    out.push(' ');
                }
            }
        }
    }
}

/// A boxed risk's heading and excerpt: the cell's first words are a `SPAN` or `P` (text directly
/// in the cell is a quotation, not a box) reading `가. …` or `[가. …]`.
fn boxed(cell: &Element) -> Option<(String, Option<String>)> {
    let mut holder = None;
    for child in &cell.children {
        match child {
            Node::Text(text) => {
                if !dart_text(text).is_empty() {
                    return None;
                }
            }
            Node::Element(el) => {
                if text_of(&el.children, Mode::Dart).is_empty() {
                    continue;
                }
                if !matches!(el.name.as_str(), "span" | "p") {
                    return None;
                }
                holder = Some(holder_in(el));
                break;
            }
        }
    }
    let holder = holder?;
    let head = text_of(&holder.children, Mode::Dart);
    let (head, extra) = match head.strip_prefix('[') {
        Some(rest) => {
            let close = rest.find(']')?;
            (rest[..close].to_owned(), rest[close + 1..].to_owned())
        }
        None => (head, String::new()),
    };
    let name = strip_ordinal(&head)?;
    let mut after = extra;
    after.push(' ');
    let mut seen = false;
    after_holder(&cell.children, holder, &mut seen, &mut after);
    Some((name, excerpt_of(&finish(&after))))
}

/// The boxed risks of a 증권신고서's 투자위험요소 section (module doc), in its order; empty when
/// none is read.
pub fn investment_risks(region: &str) -> Vec<Item> {
    let nodes = markup::parse(region);
    let mut sections = Vec::new();
    descendants(&nodes, "section-2", true, &mut sections);
    let mut items = Vec::new();
    for section in sections {
        let category = section
            .children
            .iter()
            .find_map(|node| match node {
                Node::Element(el) if el.name == "title" => Some(el),
                _ => None,
            })
            .map(|title| strip_number(&text_of(&title.children, Mode::Dart)))
            .filter(|category| !category.is_empty());
        let mut tables = Vec::new();
        descendants(&section.children, "table", false, &mut tables);
        for table in tables {
            if count_outside_tables(&table.children, &["tr"]) != 1
                || count_outside_tables(&table.children, CELLS) != 1
            {
                continue;
            }
            let Some(cell) = first_outside_tables(&table.children, CELLS) else {
                continue;
            };
            if let Some((title, excerpt)) = boxed(cell) {
                items.push(Item {
                    category: category.clone(),
                    title,
                    excerpt,
                });
            }
        }
    }
    items
}

/// A heading's numbering style; a section's levels are its styles in the order they first appear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Style {
    /// `가.`
    HangulDot,
    /// `가)`
    HangulParen,
    /// `(가)`
    HangulParens,
    /// `1.`
    DigitDot,
    /// `1)`
    DigitParen,
    /// `(1)`
    DigitParens,
    /// `①`
    Circled,
}

/// A heading's style and name.
fn marker(text: &str) -> Option<(Style, String)> {
    let named = |rest: &str, style: Style| {
        let name = rest.trim();
        (!name.is_empty()).then(|| (style, name.to_owned()))
    };
    let first = text.chars().next()?;
    if first == '(' {
        let close = text.find(')')?;
        let inner = &text[1..close];
        let style = if inner.chars().count() == 1 && INITIALS.contains(inner) {
            Style::HangulParens
        } else if !inner.is_empty() && inner.len() <= 2 && inner.bytes().all(|b| b.is_ascii_digit())
        {
            Style::DigitParens
        } else {
            return None;
        };
        return named(&text[close + 1..], style);
    }
    if ('\u{2460}'..='\u{2473}').contains(&first) {
        return named(&text[first.len_utf8()..], Style::Circled);
    }
    if INITIALS.contains(first) {
        let rest = text[first.len_utf8()..].trim_start();
        return match rest.chars().next() {
            Some('.') => named(&rest[1..], Style::HangulDot),
            Some(')') => named(&rest[1..], Style::HangulParen),
            _ => None,
        };
    }
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > 2 {
        return None;
    }
    let rest = text[digits..].trim_start();
    match rest.chars().next() {
        Some('.') if !rest[1..].starts_with(|c: char| c.is_ascii_digit()) => {
            named(&rest[1..], Style::DigitDot)
        }
        Some(')') => named(&rest[1..], Style::DigitParen),
        _ => None,
    }
}

/// Whether an element is bold by its DART `USERMARK` (`B`, `BU` …; `!B` not), else as its
/// parent.
fn bold_of(el: &Element, inherited: bool) -> bool {
    let tokens: Vec<&str> = markup::attr(&el.attrs, "usermark")
        .map(|mark| mark.split_whitespace().collect())
        .unwrap_or_default();
    if tokens.iter().any(|token| {
        !token.is_empty()
            && token.chars().all(|c| matches!(c, 'B' | 'U' | 'I'))
            && token.contains('B')
    }) {
        return true;
    }
    if tokens.contains(&"!B") {
        return false;
    }
    inherited
}

fn non_empty_children(el: &Element) -> usize {
    el.children
        .iter()
        .filter(|child| match child {
            Node::Text(text) => !dart_text(text).is_empty(),
            Node::Element(inner) => !text_of(&inner.children, Mode::Dart).is_empty(),
        })
        .count()
}

/// A 위험관리 section read in order.
enum Event {
    /// Words.
    Text(String),
    /// A heading.
    Heading(Style, String),
}

/// A heading: a `P` alone in its line, or a bold `SPAN` holding its own words, that reads as a
/// numbered heading of at most [`HEADING_CHARS`]. Tables and the section's title are skipped.
fn management_events(nodes: &[Node], bold: bool, events: &mut Vec<Event>) {
    for node in nodes {
        let el = match node {
            Node::Text(text) => {
                let mut out = String::new();
                push_raw(&mut out, text, Mode::Dart);
                events.push(Event::Text(out));
                continue;
            }
            Node::Element(el) => el,
        };
        if matches!(el.name.as_str(), "table" | "title") {
            events.push(Event::Text(" ".to_owned()));
            continue;
        }
        let bold = bold_of(el, bold);
        if matches!(el.name.as_str(), "span" | "p") {
            let text = text_of(&el.children, Mode::Dart);
            if text.chars().count() <= HEADING_CHARS
                && let Some((style, name)) = marker(&text)
            {
                let heading = if el.name == "p" {
                    non_empty_children(el) == 1
                } else {
                    std::ptr::eq(holder_in(el), el) && bold
                };
                if heading {
                    events.push(Event::Heading(style, name));
                    continue;
                }
            }
        }
        let block = !is_inline(&el.name);
        if block {
            events.push(Event::Text(" ".to_owned()));
        }
        management_events(&el.children, bold, events);
        if block {
            events.push(Event::Text(" ".to_owned()));
        }
    }
}

/// The headed items of a 사업보고서's 위험관리 및 파생거래 section (module doc): each heading with
/// no heading under it is an item, under its top heading; its text up to the next heading is the
/// excerpt (tables not read). A section with no heading is its statement; `None` when it has no
/// words.
pub fn financial_risk_management(region: &str) -> Option<Reading> {
    let mut events = Vec::new();
    management_events(&markup::parse(region), false, &mut events);
    let mut headings: Vec<(Style, String, String)> = Vec::new();
    let mut loose = String::new();
    for event in events {
        match event {
            Event::Heading(style, name) => headings.push((style, name, String::new())),
            Event::Text(text) => {
                if let Some(last) = headings.last_mut() {
                    last.2.push_str(&text);
                }
                loose.push_str(&text);
            }
        }
    }
    if headings.is_empty() {
        let text = finish(&loose);
        return (!text.is_empty()).then(|| Reading::Statement(cut(&text)));
    }
    let mut styles: Vec<Style> = Vec::new();
    for (style, ..) in &headings {
        if !styles.contains(style) {
            styles.push(*style);
        }
    }
    let level = |style: Style| styles.iter().position(|s| *s == style).unwrap_or(0) + 1;
    let mut items = Vec::new();
    let mut top: Option<String> = None;
    for (i, (style, name, body)) in headings.iter().enumerate() {
        let at = level(*style);
        if at == 1 {
            top = Some(name.clone());
        }
        if headings.get(i + 1).is_some_and(|next| level(next.0) > at) {
            continue;
        }
        items.push(Item {
            category: if at > 1 { top.clone() } else { None },
            title: name.clone(),
            excerpt: excerpt_of(&finish(body)),
        });
    }
    Some(Reading::Items(items))
}

/// An HTML block: its first open tag's offset, its words, its non-space characters and those of
/// them emphasized, and its emphasized lead (the emphasized words before its first plain ones;
/// `None` when no plain words follow).
struct Block {
    start: usize,
    text: String,
    chars: usize,
    emphasized: usize,
    lead: Option<String>,
}

/// The CSS `property` of an element's `style`, lowercase.
fn style_of(el: &Element, property: &str) -> Option<String> {
    let style = markup::attr(&el.attrs, "style")?;
    style
        .split(';')
        .filter_map(|part| part.split_once(':'))
        .rfind(|(name, _)| name.trim().eq_ignore_ascii_case(property))
        .map(|(_, value)| value.trim().to_lowercase())
}

/// An element's (bold, italic), its parent's being `bold` and `italic`.
fn emphasis_of(el: &Element, bold: bool, italic: bool) -> (bool, bool) {
    let mut bold = bold || matches!(el.name.as_str(), "b" | "strong");
    let mut italic = italic || matches!(el.name.as_str(), "i" | "em");
    if let Some(weight) = style_of(el, "font-weight") {
        if matches!(weight.as_str(), "bold" | "bolder") {
            bold = true;
        } else if !weight.is_empty() && weight.bytes().all(|b| b.is_ascii_digit()) {
            bold = weight.parse::<u32>().is_ok_and(|w| w >= 600);
        } else if matches!(weight.as_str(), "normal" | "lighter") {
            bold = false;
        }
    }
    if let Some(font_style) = style_of(el, "font-style") {
        italic = matches!(font_style.as_str(), "italic" | "oblique");
    }
    (bold, italic)
}

#[derive(Default)]
struct BlockWalk {
    out: Vec<(usize, Vec<(String, bool)>)>,
    start: usize,
    runs: Vec<(String, bool)>,
}

impl BlockWalk {
    fn flush(&mut self) {
        if !self.runs.is_empty() {
            self.out.push((self.start, std::mem::take(&mut self.runs)));
        }
    }

    fn walk(&mut self, nodes: &[Node], bold: bool, italic: bool, start: usize) {
        for node in nodes {
            match node {
                Node::Text(text) => {
                    if self.runs.is_empty() {
                        self.start = start;
                    }
                    self.runs.push((text.clone(), bold || italic));
                }
                Node::Element(el) => {
                    if style_of(el, "display").as_deref() == Some("none") {
                        continue;
                    }
                    let (bold, italic) = emphasis_of(el, bold, italic);
                    if is_inline(&el.name) {
                        self.walk(&el.children, bold, italic, start);
                    } else {
                        self.flush();
                        self.walk(&el.children, bold, italic, el.start);
                        self.flush();
                    }
                }
            }
        }
    }
}

/// The HTML blocks with words, in order (hidden elements skipped).
fn blocks(nodes: &[Node]) -> Vec<Block> {
    let mut walk = BlockWalk::default();
    walk.walk(nodes, false, false, 0);
    walk.flush();
    let count = |text: &str| finish(text).chars().filter(|c| !c.is_whitespace()).count();
    let mut out = Vec::new();
    for (start, runs) in walk.out {
        let text = finish(&runs.iter().map(|(t, _)| t.as_str()).collect::<String>());
        if text.is_empty() {
            continue;
        }
        let chars = runs.iter().map(|(t, _)| count(t.as_str())).sum();
        let emphasized = runs
            .iter()
            .filter(|(_, e)| *e)
            .map(|(t, _)| count(t.as_str()))
            .sum();
        let mut lead = String::new();
        let mut plain = false;
        for (t, e) in &runs {
            if *e {
                lead.push_str(t);
            } else if !finish(t).is_empty() {
                plain = true;
                break;
            }
        }
        out.push(Block {
            start,
            text,
            chars,
            emphasized,
            lead: plain.then(|| finish(&lead)),
        });
    }
    out
}

/// Whether `text` starts with the heading `item` (`item 1a`; any case, not `item 1ab`).
fn starts_item(text: &str, item: &str) -> bool {
    text.to_lowercase()
        .strip_prefix(item)
        .is_some_and(|rest| !rest.chars().next().is_some_and(char::is_alphanumeric))
}

/// Whether `text` starts the item after Item 1A.
fn ends_item(text: &str) -> bool {
    ["item 1b", "item 1c", "item 2"]
        .iter()
        .any(|item| starts_item(text, item))
}

/// A sentence's last characters: a body paragraph ends with one; page furniture (a running
/// footer, a page number) does not.
const SENTENCE_END: &[char] = &['.', ':', ';', '?', '!', '"', '\u{201d}', '\u{2019}', ')'];

/// The risk factors of a 10-K's Item 1A (module doc): an emphasized block (≥ 90 % of its
/// characters bold or italic) shorter than [`CATEGORY_CHARS`] and not ending with `.` is a
/// category; any other emphasized block, or a block's emphasized lead sentence (≥ 20 characters,
/// ending with `.`), is a risk; plain sentences after it are its text. A section with no risk is
/// its statement; `None` when it has no words.
pub fn item_1a_risks(region: &str) -> Option<Reading> {
    let mut rows: Vec<(Option<String>, String, Vec<String>)> = Vec::new();
    let mut category: Option<String> = None;
    let mut current: Option<usize> = None;
    let mut preamble: Vec<String> = Vec::new();
    for block in blocks(&markup::parse(region)) {
        let text = block.text;
        if starts_item(&text, "item 1a") {
            continue;
        }
        if ends_item(&text) {
            break;
        }
        if text.to_lowercase() == "table of contents" {
            continue;
        }
        if block.chars > 0 && block.emphasized * 10 >= block.chars * 9 {
            if text.chars().count() < CATEGORY_CHARS && !text.ends_with('.') {
                category = Some(text);
                current = None;
            } else {
                rows.push((category.clone(), text, Vec::new()));
                current = Some(rows.len() - 1);
            }
            continue;
        }
        if let Some(lead) = block
            .lead
            .filter(|lead| lead.chars().count() >= 20 && lead.ends_with('.'))
        {
            let rest = text
                .strip_prefix(lead.as_str())
                .map_or(text.as_str(), str::trim)
                .to_owned();
            rows.push((
                category.clone(),
                lead,
                if rest.is_empty() {
                    Vec::new()
                } else {
                    vec![rest]
                },
            ));
            current = Some(rows.len() - 1);
            continue;
        }
        if !text.ends_with(SENTENCE_END) {
            continue;
        }
        match current {
            Some(i) => rows[i].2.push(text),
            None => preamble.push(text),
        }
    }
    if rows.is_empty() {
        let text = preamble.join(" ");
        return (!text.is_empty()).then(|| Reading::Statement(cut(&text)));
    }
    Some(Reading::Items(
        rows.into_iter()
            .map(|(category, title, body)| Item {
                category,
                title,
                excerpt: excerpt_of(&body.join(" ")),
            })
            .collect(),
    ))
}

/// The DART section whose title's key, its leading numbering removed (`III.`, `5.`), is
/// `title_key` (`투자위험요소`, `위험관리및파생거래`): the `SECTION-<n>` element around the first
/// such `TITLE`, verbatim — what the fetcher keeps.
pub fn kr_section<'a>(document: &'a str, title_key: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(at) = document[from..].find("<TITLE").map(|i| from + i) {
        let gt = document[at..].find('>').map(|i| at + i)?;
        let close = document[gt..].find("</TITLE>").map(|i| gt + i)?;
        let title = key(&text_of(
            &markup::parse(&document[gt + 1..close]),
            Mode::Dart,
        ));
        let title = title.trim_start_matches(|c: char| {
            c.is_ascii_alphanumeric() || ('\u{2160}'..='\u{217F}').contains(&c)
        });
        if title == title_key {
            let start = document[..at].rfind("<SECTION-")?;
            let level: String = document[start + "<SECTION-".len()..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            let end_tag = format!("</SECTION-{level}>");
            let end = document[close..].find(&end_tag).map(|i| close + i)?;
            return document.get(start..end + end_tag.len());
        }
        from = close;
    }
    None
}

/// A 10-K's Item 1A, verbatim: from a block starting `Item 1A` to the next block starting
/// `Item 1B`, `Item 1C` or `Item 2` — of the candidates (the table of contents names the items
/// too) the one with the most words; what the fetcher keeps.
pub fn item_1a(document: &str) -> Option<&str> {
    let blocks = blocks(&markup::parse(document));
    let mut best: Option<(usize, usize, usize)> = None;
    for (i, block) in blocks.iter().enumerate() {
        if !starts_item(&block.text, "item 1a") {
            continue;
        }
        if let Some(j) = (i + 1..blocks.len()).find(|&j| ends_item(&blocks[j].text)) {
            let size: usize = blocks[i..j].iter().map(|b| b.text.chars().count()).sum();
            if best.is_none_or(|(most, _, _)| size > most) {
                best = Some((size, block.start, blocks[j].start));
            }
        }
    }
    best.and_then(|(_, from, to)| document.get(from..to))
}

/// What a kept section's rows are made of.
struct Filing<'a> {
    market: &'a str,
    kind: Kind,
    receipt_no: &'a str,
    document: &'a str,
    filed_on: i32,
    available_at_ns: i64,
    source_id: &'a str,
    source_revision: &'a str,
}

/// The rows of one read section at each of `instruments`.
fn rows_of_reading(
    filing: &Filing<'_>,
    reading: &Reading,
    instruments: &[String],
    computed_at_ns: i64,
) -> Vec<RiskRow> {
    // (category, title, excerpt) per line.
    let lines: Vec<(Option<&String>, Option<&String>, Option<&String>)> = match reading {
        Reading::Items(items) => items
            .iter()
            .map(|item| {
                (
                    item.category.as_ref(),
                    Some(&item.title),
                    item.excerpt.as_ref(),
                )
            })
            .collect(),
        Reading::Statement(text) => vec![(None, None, Some(text))],
    };
    let mut out = Vec::with_capacity(lines.len() * instruments.len());
    for instrument in instruments {
        for (line_no, (category, title, excerpt)) in lines.iter().enumerate() {
            out.push(RiskRow {
                instrument_id: instrument.clone(),
                market: filing.market.to_owned(),
                kind: filing.kind,
                receipt_no: filing.receipt_no.to_owned(),
                line_no: i32::try_from(line_no).unwrap_or(i32::MAX),
                category: category.cloned(),
                title: title.cloned(),
                excerpt: excerpt.cloned(),
                document: filing.document.to_owned(),
                filed_on: filing.filed_on,
                available_at_ns: filing.available_at_ns,
                source_id: filing.source_id.to_owned(),
                source_revision: filing.source_revision.to_owned(),
                rule_version: RULE_VERSION.to_owned(),
                computed_at_ns,
            });
        }
    }
    out
}

/// `YYYYMMDD` → Date32.
fn compact_day(text: &str) -> Option<i32> {
    let digits = text.get(..8)?;
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    crate::time::parse_date(&format!(
        "{}-{}-{}",
        &digits[..4],
        &digits[4..6],
        &digits[6..8]
    ))
    .ok()
}

fn field<'a>(record: &'a Value, name: &str) -> Option<&'a str> {
    record[name]
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

/// The rows of a kept KR section (`record` = the `riskdoc_` entry's JSON: `rcept_no`,
/// `report_nm`, `rcept_dt`, `corp_code`, `section`, `region`) at each of `instruments` (the
/// filer's), and whether the section is a statement.
///
/// # Errors
///
/// `RISK_RECORD_INCOMPLETE` (no receipt, day or region), `RISK_SECTION_UNKNOWN`,
/// `RISK_NO_ITEMS` (a 투자위험요소 with no box read), `RISK_NO_TEXT` (a section with no words).
pub fn kr_rows(
    record: &Value,
    instruments: &[String],
    revision: &str,
    computed_at_ns: i64,
) -> std::result::Result<(Vec<RiskRow>, bool), &'static str> {
    let (Some(receipt), Some(filed_on), Some(region)) = (
        field(record, "rcept_no"),
        field(record, "rcept_dt")
            .and_then(compact_day)
            .or_else(|| field(record, "rcept_no").and_then(compact_day)),
        field(record, "region"),
    ) else {
        return Err("RISK_RECORD_INCOMPLETE");
    };
    let (kind, reading, label) = match field(record, "section") {
        Some(SECTION_INVESTMENT_RISKS) => {
            let items = investment_risks(region);
            if items.is_empty() {
                return Err("RISK_NO_ITEMS");
            }
            (Kind::InvestmentRisk, Reading::Items(items), "증권신고서")
        }
        Some(SECTION_RISK_MANAGEMENT) => (
            Kind::FinancialRiskManagement,
            financial_risk_management(region).ok_or("RISK_NO_TEXT")?,
            "사업보고서",
        ),
        _ => return Err("RISK_SECTION_UNKNOWN"),
    };
    let filing = Filing {
        market: "KR",
        kind,
        receipt_no: receipt,
        document: field(record, "report_nm").unwrap_or(label),
        filed_on,
        available_at_ns: day_after_ns(filed_on),
        source_id: "dart_riskdoc",
        source_revision: revision,
    };
    let statement = matches!(reading, Reading::Statement(_));
    Ok((
        rows_of_reading(&filing, &reading, instruments, computed_at_ns),
        statement,
    ))
}

/// The rows of a kept 10-K Item 1A (`record` = the `tenk_` entry's JSON: `accession`, `form`,
/// `filed` (YYYY-MM-DD), `accepted` (RFC 3339, may be absent), `region`) at each of
/// `instruments` (the filer's), and whether the section is a statement.
///
/// # Errors
///
/// `RISK_RECORD_INCOMPLETE` (no accession, filing day or region), `RISK_NO_TEXT`.
pub fn us_rows(
    record: &Value,
    instruments: &[String],
    revision: &str,
    computed_at_ns: i64,
) -> std::result::Result<(Vec<RiskRow>, bool), &'static str> {
    let (Some(accession), Some(filed_on), Some(region)) = (
        field(record, "accession"),
        field(record, "filed")
            .and_then(|filed| crate::time::parse_date(filed.get(..10).unwrap_or(filed)).ok()),
        field(record, "region"),
    ) else {
        return Err("RISK_RECORD_INCOMPLETE");
    };
    let reading = item_1a_risks(region).ok_or("RISK_NO_TEXT")?;
    let available_at_ns = field(record, "accepted")
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .and_then(|t| t.timestamp_nanos_opt())
        .unwrap_or_else(|| day_after_ns(filed_on));
    let filing = Filing {
        market: "US",
        kind: Kind::TenKRiskFactor,
        receipt_no: accession,
        document: field(record, "form").unwrap_or("10-K"),
        filed_on,
        available_at_ns,
        source_id: "sec_tenk",
        source_revision: revision,
    };
    let statement = matches!(reading, Reading::Statement(_));
    Ok((
        rows_of_reading(&filing, &reading, instruments, computed_at_ns),
        statement,
    ))
}

/// The batch of `rows` (in the order given).
///
/// # Errors
///
/// A row the contract refuses (neither a title nor an excerpt, no document).
pub fn batch(rows: &[RiskRow]) -> Result<RecordBatch> {
    let table = Table::new(risk_factors_schema_v1());
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        if r.title.is_none() && r.excerpt.is_none() {
            return Err(invalid(format!(
                "risk_factors: {} {} line {} has neither a title nor an excerpt",
                r.instrument_id, r.receipt_no, r.line_no
            )));
        }
        if r.document.trim().is_empty() {
            return Err(invalid(format!(
                "risk_factors: {} {} names no document",
                r.instrument_id, r.receipt_no
            )));
        }
        let mut c = table.row();
        let s = |v: &str| Cell::Str(v.to_string());
        table.set(&mut c, "instrument_id", s(&r.instrument_id))?;
        table.set(&mut c, "market", s(&r.market))?;
        table.set(&mut c, "kind", s(r.kind.code()))?;
        table.set(&mut c, "receipt_no", s(&r.receipt_no))?;
        table.set(&mut c, "line_no", Cell::I32(r.line_no))?;
        table.set(&mut c, "category", Cell::opt_str(r.category.clone()))?;
        table.set(&mut c, "title", Cell::opt_str(r.title.clone()))?;
        table.set(&mut c, "excerpt", Cell::opt_str(r.excerpt.clone()))?;
        table.set(&mut c, "document", s(&r.document))?;
        table.set(&mut c, "filed_on", Cell::Date(r.filed_on))?;
        table.set(&mut c, "available_at_ns", Cell::I64(r.available_at_ns))?;
        table.set(&mut c, "source_id", s(&r.source_id))?;
        table.set(&mut c, "source_revision", s(&r.source_revision))?;
        table.set(&mut c, "rule_version", s(&r.rule_version))?;
        table.set(&mut c, "computed_at_ns", Cell::I64(r.computed_at_ns))?;
        out.push(c);
    }
    table.batch(&out)
}

/// The rows of one batch.
///
/// # Errors
///
/// A column the contract does not have, or a kind it does not know.
pub fn rows_of(batch: &RecordBatch) -> Result<Vec<RiskRow>> {
    let s = |name: &str| column::<StringArray>(batch, name);
    let (instrument, market, kind, receipt, category, title, excerpt, document) = (
        s("instrument_id")?,
        s("market")?,
        s("kind")?,
        s("receipt_no")?,
        s("category")?,
        s("title")?,
        s("excerpt")?,
        s("document")?,
    );
    let (source, revision, rule) = (s("source_id")?, s("source_revision")?, s("rule_version")?);
    let line = column::<Int32Array>(batch, "line_no")?;
    let filed = column::<Date32Array>(batch, "filed_on")?;
    let available = column::<Int64Array>(batch, "available_at_ns")?;
    let computed = column::<Int64Array>(batch, "computed_at_ns")?;
    let owned = |array: &StringArray, i: usize| opt_str(array, i).map(str::to_owned);
    let mut out = Vec::with_capacity(batch.num_rows());
    for i in 0..batch.num_rows() {
        out.push(RiskRow {
            instrument_id: instrument.value(i).to_owned(),
            market: market.value(i).to_owned(),
            kind: Kind::from_code(kind.value(i)).ok_or_else(|| {
                invalid(format!("risk_factors: unknown kind {:?}", kind.value(i)))
            })?,
            receipt_no: receipt.value(i).to_owned(),
            line_no: line.value(i),
            category: owned(category, i),
            title: owned(title, i),
            excerpt: owned(excerpt, i),
            document: document.value(i).to_owned(),
            filed_on: filed.value(i),
            available_at_ns: available.value(i),
            source_id: source.value(i).to_owned(),
            source_revision: revision.value(i).to_owned(),
            rule_version: rule.value(i).to_owned(),
            computed_at_ns: computed.value(i),
        });
    }
    Ok(out)
}

fn sort_key(row: &RiskRow) -> (&str, Kind, &str, i32) {
    (&row.instrument_id, row.kind, &row.receipt_no, row.line_no)
}

/// Commits one bucket's rows (the partition replaced whole; unchanged content, clock aside,
/// writes nothing). A line stated twice keeps the first.
///
/// # Errors
///
/// The lake refused the commit.
pub fn commit(
    lake: &Path,
    market: &str,
    bucket: u32,
    mut rows: Vec<RiskRow>,
) -> Result<CommitReport> {
    rows.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
    rows.dedup_by(|next, kept| sort_key(next) == sort_key(kept));
    commit_one(
        lake,
        RISK_FACTORS_DATASET,
        RISK_FACTORS_V1,
        &partition(market, bucket),
        batch(&rows)?,
        &KEY_COLUMNS,
        &[format!("rule:{RULE_VERSION}")],
    )
}

/// Every row of `instrument` in `market`; `None` when its bucket has none.
///
/// # Errors
///
/// The bucket cannot be read.
pub fn read(lake: &Path, market: &str, instrument: &str) -> Result<Option<Vec<RiskRow>>> {
    let Some((_, batches)) = read_committed(
        lake,
        RISK_FACTORS_DATASET,
        &partition(market, bucket_of(instrument)),
    )?
    else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for batch in &batches {
        let ids = column::<StringArray>(batch, "instrument_id")?;
        for i in 0..batch.num_rows() {
            if ids.value(i) == instrument {
                out.extend(rows_of(&batch.slice(i, 1))?);
            }
        }
    }
    Ok(Some(out))
}

/// What [`produce`] did.
#[derive(Clone, Debug, Default)]
pub struct RiskRun {
    /// Cache entries read.
    pub entries: usize,
    /// Entries of a filer no instrument names.
    pub unmapped: usize,
    /// Entries that could not be read (not JSON, an incomplete record, no item read), by why.
    pub unreadable: BTreeMap<String, usize>,
    /// Sections that name no item (their statement written).
    pub statements: usize,
    /// Instruments written.
    pub instruments: usize,
    /// Rows made.
    pub rows: usize,
    /// The bucket commits (empty on a dry run).
    pub commits: Vec<CommitReport>,
}

/// Every cache entry of `source` / `kind` of the analysis lake `lake`.
fn cached(lake: &Path, source: &str, kind: &str) -> Result<Vec<crate::provider_cache::CacheRow>> {
    let mut out = Vec::new();
    for bucket in 0..crate::provider_cache::buckets_of(kind) {
        let partition = format!("source={source}/kind={kind}/bucket={bucket:04}");
        let (_, rows) = crate::docstore::read::<crate::provider_cache::CacheRow>(
            lake,
            &crate::provider_cache::CACHE_SPEC,
            &partition,
        )?;
        out.extend(rows);
    }
    Ok(out)
}

/// The run of `market` (module doc): the kept sections of the analysis lake `lake`, each at every
/// instrument of its filer (KR the `opendart_corp_code` references, US the SEC CIK references, as
/// of `now_ns`), committed one bucket at a time when `commit_rows`.
///
/// # Errors
///
/// A market other than KR or US, a partition that cannot be read, or a commit the lake refused.
pub fn produce(market: &str, lake: &Path, now_ns: i64, commit_rows: bool) -> Result<RiskRun> {
    let mut run = RiskRun::default();
    let (source, kind, targets): (&str, &str, BTreeMap<String, Vec<String>>) = match market {
        "KR" => {
            let mut of_corp: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for (instrument, corp) in crate::statements::kr::corp_codes(lake, now_ns)? {
                of_corp.entry(corp).or_default().push(instrument);
            }
            ("dart", "riskdoc", of_corp)
        }
        "US" => {
            let mut of_cik: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for (instrument, cik) in crate::statements::us::ciks(lake, now_ns)? {
                of_cik.entry(cik.to_string()).or_default().push(instrument);
            }
            ("sec", "tenk", of_cik)
        }
        other => {
            return Err(invalid(format!(
                "risk_factors: market {other:?} is KR or US"
            )));
        }
    };
    let mut by_bucket: BTreeMap<u32, Vec<RiskRow>> = BTreeMap::new();
    let mut instruments: BTreeSet<String> = BTreeSet::new();
    for entry in cached(lake, source, kind)? {
        run.entries += 1;
        let Ok(record) = serde_json::from_str::<Value>(&entry.record) else {
            *run.unreadable.entry("JSON".to_owned()).or_default() += 1;
            continue;
        };
        // KR: the record names its company; US: `tenk_<cik>_<accession>`.
        let filer = match market {
            "KR" => field(&record, "corp_code").map(str::to_owned),
            _ => entry
                .cache_key
                .split('_')
                .nth(1)
                .and_then(|cik| cik.parse::<i64>().ok())
                .map(|cik| cik.to_string()),
        };
        let Some(of_filer) = filer.and_then(|filer| targets.get(&filer)) else {
            run.unmapped += 1;
            continue;
        };
        let made = match market {
            "KR" => kr_rows(&record, of_filer, &entry.cache_key, now_ns),
            _ => us_rows(&record, of_filer, &entry.cache_key, now_ns),
        };
        match made {
            Ok((rows, statement)) => {
                run.statements += usize::from(statement);
                for row in rows {
                    instruments.insert(row.instrument_id.clone());
                    by_bucket
                        .entry(bucket_of(&row.instrument_id))
                        .or_default()
                        .push(row);
                }
            }
            Err(why) => *run.unreadable.entry(why.to_owned()).or_default() += 1,
        }
    }
    run.instruments = instruments.len();
    for bucket in 0..BUCKETS {
        let Some(rows) = by_bucket.remove(&bucket) else {
            continue;
        };
        run.rows += rows.len();
        if commit_rows && !rows.is_empty() {
            run.commits.push(commit(lake, market, bucket, rows)?);
        }
    }
    Ok(run)
}

#[cfg(test)]
mod tests;
