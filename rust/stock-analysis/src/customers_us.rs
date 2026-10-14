//! US customers and suppliers as the 10-K's own concentration disclosure names them (RPT-N8, first
//! party — beside Sampoq's third-party extraction `sampoq_sc`, never merged into it):
//! `relations.v1` edges of `source_id` [`SOURCE_ID`], availability `EXACT` (the acceptance).
//!
//! * The fetcher (`stock-filings sec-10k`) keeps, from the documents it downloads anyway, every
//!   `ix:nonFraction` of [`CONCEPTS`] whose context names a counterparty on one of
//!   [`COUNTERPARTY_AXES`] ([`concentration_facts`]): its concentration type and benchmark, its
//!   other dimensions, its period, its printed value, and the disclosure's own words around it —
//!   the table row it sits in (`row`, the cells) or its sentence (`quote`, the value marked
//!   `⟦ ⟧`). 13 of 15 sampled 2025–26 10-Ks (one through its annual-report exhibit) name a
//!   customer or supplier this way; one tags only its three largest customers together, one has
//!   none.
//! * The counterparty ([`party`]): the first cell of the table row the fact sits in, else the
//!   member's local name, its words split (`AppleIncMember` → `Apple Inc`, `Amazon.comInc.Member`
//!   → `Amazon.com Inc.`). Words that only number or qualify a generic party (`Customer A`,
//!   `VendorOne`, `UndisclosedCustomer`, `Company`) are an anonymous party; a plural head
//!   (`Customers`, `Carriers`), `Largest` / `Top` / `Other`, or two parties joined by `And` are
//!   a group (the ten largest customers, the cellular carriers) — not one counterparty, no edge.
//! * Kind: a revenue or sales benchmark is a customer's share, a purchases or cost benchmark a
//!   supplier's; otherwise a vendor, supplier or manufacturer is a `SUPPLIER`, and the type
//!   (customer or credit concentration → `CUSTOMER`, supplier concentration → `SUPPLIER`) or, with
//!   none, the axis (the supplier axis → `SUPPLIER`, else `CUSTOMER`) says.
//! * Weight: the share exactly as printed (`scale` −2: as printed), on the relation's own
//!   benchmark only (revenue for a customer, purchases for a supplier); a share of receivables
//!   stays in the locators. Among a counterparty's facts of one period, one without other
//!   dimensions (a segment, a related party) is preferred.
//! * Resolution ([`Registry`]): a named counterparty whose normalized name ([`name_key`]) is
//!   exactly one SEC filer's in the `sec_company_tickers` reference is `sec:<cik>`, its instrument
//!   when the filer has exactly one; two filers = ambiguous, none = `name:<as written>`. An
//!   anonymous party is `anonymous:<filer cik>/<member>`. The filer itself is not its own
//!   counterparty.
//! * One edge per filer instrument, kind, counterparty and period (`source_edge_id`
//!   `<accession>:<instrument>:<kind>:<period>:<dst>`), every fact of it in `attrs.locators`.
//! * Observation only (weight 0): no selection, sizing or score reads it.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::error::{Result, invalid};
use crate::ixbrl::{Fact, plain};
use crate::ownership::day_after_ns;
use crate::relations_lake::{EdgeWrite, RelationDraft};
use crate::segments_kr::printed;

/// The `relations.v1` source.
pub const SOURCE_ID: &str = "sec_xbrl_concentration";

/// The rules' revision.
pub const PARSER_REVISION: &str = "sec-xbrl-concentration.2026-10-15.1";

/// The commit's writer.
pub const WRITER_ID: &str = "stock_analysis_customers_us";

/// The concepts kept.
pub const CONCEPTS: [&str; 2] = [
    "us-gaap:ConcentrationRiskPercentage1",
    "us-gaap:ConcentrationRiskPercentage2",
];

/// The axes a counterparty is named on (the supplier one as filers use it).
pub const COUNTERPARTY_AXES: [&str; 3] = [
    "srt:MajorCustomersAxis",
    "srt:CounterpartyNameAxis",
    "us-gaap:ShareBasedGoodsAndNonemployeeServicesTransactionBySupplierAxis",
];

const TYPE_AXIS: &str = "us-gaap:ConcentrationRiskByTypeAxis";
const BENCHMARK_AXIS: &str = "us-gaap:ConcentrationRiskByBenchmarkAxis";

/// A quote's most characters.
const QUOTE_LIMIT: usize = 700;
/// How far back a fact's block opening is looked for, bytes.
const BLOCK_BACK: usize = 20_000;
/// The block's span when no opening or closing tag is found, bytes.
const BLOCK_FALLBACK: usize = 2_000;

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|e| panic!("customers_us regex {pattern:?}: {e}"))
}

static CELL: LazyLock<Regex> = LazyLock::new(|| re(r"(?is)<t[dh]\b[^>]*>(.*?)</t[dh]>"));
static OPEN: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)<(div|p|td|th|li)\b"));
static CLOSE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)</(div|p|td|th|li)>"));

/// Abbreviations a full stop does not end a sentence after.
const ABBREVIATIONS: [&str; 21] = [
    "inc", "co", "corp", "ltd", "no", "u.s", "s.a", "n.v", "l.p", "llc", "plc", "jr", "sr", "st",
    "vs", "approx", "e.g", "i.e", "etc", "mr", "ms",
];

/// The largest char boundary of `text` at or before `at`.
fn floor_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The sentence of `before ⟦fact⟧ after` holding the fact: from the boundary before it to the
/// one after — a `.` `;` `:` followed by white space and an upper-case letter, `(` or a quote,
/// the `.` not ending an abbreviation or a single letter — at most [`QUOTE_LIMIT`] characters.
pub fn sentence(before: &str, fact: &str, after: &str) -> String {
    let text = format!("{before} \u{27e6}{fact}\u{27e7} {after}");
    let at = before.len();
    let mut starts = vec![0];
    for (i, c) in text.char_indices() {
        if !matches!(c, '.' | ';' | ':') {
            continue;
        }
        let rest = &text[i + 1..];
        let gap = rest.len() - rest.trim_start().len();
        if gap == 0 {
            continue;
        }
        let Some(next) = rest[gap..].chars().next() else {
            continue;
        };
        if !(next.is_ascii_uppercase() || matches!(next, '(' | '\u{201c}' | '"')) {
            continue;
        }
        if c == '.' {
            let word_start = text[..i]
                .char_indices()
                .rev()
                .find(|(_, ch)| !(ch.is_ascii_alphabetic() || *ch == '.'))
                .map_or(0, |(j, ch)| j + ch.len_utf8());
            let word = &text[word_start..i];
            if !word.is_empty()
                && (word.len() == 1 || ABBREVIATIONS.contains(&word.to_ascii_lowercase().as_str()))
            {
                continue;
            }
        }
        starts.push(i + 1 + gap);
    }
    let begin = starts
        .iter()
        .copied()
        .filter(|s| *s <= at)
        .max()
        .unwrap_or(0);
    let end = starts
        .iter()
        .copied()
        .filter(|s| *s > at)
        .min()
        .unwrap_or(text.len());
    text[begin..end].trim().chars().take(QUOTE_LIMIT).collect()
}

/// The disclosure's own words around `fact` in `document` (`lower` = it in lower case): the
/// cells of the table row it sits in (`%`, `$` and `)` cells dropped), or the sentence of the
/// block (`div`, `p`, `td`, `th`, `li`) it sits in.
fn words_around(
    document: &str,
    lower: &str,
    fact: &Fact<'_>,
) -> (Option<String>, Option<Vec<String>>) {
    let (start, end) = (fact.start, fact.end);
    let row_open = lower[..start].rfind("<tr");
    let row_close = lower[..start].rfind("</tr>");
    if let Some(open) = row_open.filter(|open| row_close.is_none_or(|close| *open > close)) {
        let close = lower[end..]
            .find("</tr>")
            .map_or(document.len(), |i| end + i);
        let cells = CELL
            .captures_iter(&document[open..close])
            .map(|c| plain(&c[1]))
            .filter(|c| !c.is_empty() && !matches!(c.as_str(), "%" | "$" | ")"))
            .collect();
        return (None, Some(cells));
    }
    let from = floor_boundary(document, start.saturating_sub(BLOCK_BACK));
    let block_start = OPEN.find_iter(&document[from..start]).last().map_or_else(
        || floor_boundary(document, start.saturating_sub(BLOCK_FALLBACK)),
        |m| from + m.start(),
    );
    let block_end = CLOSE.find(&document[end..]).map_or_else(
        || floor_boundary(document, end + BLOCK_FALLBACK),
        |m| end + m.start(),
    );
    let quote = sentence(
        &plain(&document[block_start..start]),
        &plain(fact.inner),
        &plain(&document[end..block_end]),
    );
    (Some(quote), None)
}

/// The concentration facts of a 10-K's inline XBRL (module doc), each as the fetcher keeps it:
/// `concept`, `context`, `axis`, `member`, `type`, `benchmark`, `other` (the context's other
/// dimensions, `[axis, member]`), `start` / `end` or `instant`, `text`, `scale`, `sign`,
/// `decimals`, `format`, and `quote` or `row`.
pub fn concentration_facts(document: &str) -> Vec<Value> {
    let contexts = crate::ixbrl::contexts(document);
    let mut lower: Option<String> = None;
    let mut out = Vec::new();
    for fact in crate::ixbrl::facts(document) {
        let (Some(name), Some(context_ref)) = (fact.attr("name"), fact.attr("contextRef")) else {
            continue;
        };
        if !CONCEPTS.contains(&name) {
            continue;
        }
        let Some(context) = contexts.get(context_ref).filter(|c| !c.typed) else {
            continue;
        };
        let Some((axis, member)) = context
            .dims
            .iter()
            .find(|(axis, _)| COUNTERPARTY_AXES.contains(&axis.as_str()))
        else {
            continue;
        };
        let other: Vec<[&str; 2]> = context
            .dims
            .iter()
            .filter(|(a, _)| a != axis && a != TYPE_AXIS && a != BENCHMARK_AXIS)
            .map(|(a, m)| [a.as_str(), m.as_str()])
            .collect();
        let lower = lower.get_or_insert_with(|| document.to_ascii_lowercase());
        let (quote, row) = words_around(document, lower, &fact);
        out.push(json!({
            "concept": name,
            "context": context_ref,
            "axis": axis,
            "member": member,
            "type": context.member(TYPE_AXIS),
            "benchmark": context.member(BENCHMARK_AXIS),
            "other": other,
            "start": context.start,
            "end": context.end,
            "instant": context.instant,
            "text": fact.text(),
            "scale": fact.attr("scale"),
            "sign": fact.attr("sign"),
            "decimals": fact.attr("decimals"),
            "format": fact.attr("format"),
            "quote": quote,
            "row": row,
        }));
    }
    out
}

/// A member's local name in words (module doc): `Member` dropped, split before an upper-case
/// letter that follows a lower-case one, a digit or a `.`, and before a digit that follows a
/// letter.
pub fn member_words(member: &str) -> Vec<String> {
    let local = member.split_once(':').map_or(member, |(_, l)| l);
    let local = local.strip_suffix("Member").unwrap_or(local);
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut previous: Option<char> = None;
    for c in local.chars() {
        let split = previous.is_some_and(|p| {
            (c.is_ascii_uppercase() && (p.is_ascii_lowercase() || p.is_ascii_digit() || p == '.'))
                || (c.is_ascii_digit() && p.is_ascii_alphabetic())
        });
        if split && !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
        current.push(c);
        previous = Some(c);
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

/// A generic party's head words (singular).
const HEADS: [&str; 22] = [
    "customer",
    "client",
    "vendor",
    "supplier",
    "manufacturer",
    "distributor",
    "counterparty",
    "company",
    "party",
    "entity",
    "carrier",
    "retailer",
    "licensee",
    "partner",
    "wholesaler",
    "payer",
    "payor",
    "reseller",
    "operator",
    "purchaser",
    "buyer",
    "contractor",
];

/// Words that only number or qualify a generic party.
const QUALIFIERS: [&str; 46] = [
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "first",
    "second",
    "third",
    "fourth",
    "fifth",
    "sixth",
    "seventh",
    "eighth",
    "ninth",
    "tenth",
    "undisclosed",
    "unnamed",
    "unrelated",
    "unaffiliated",
    "single",
    "major",
    "significant",
    "large",
    "direct",
    "indirect",
    "contract",
    "end",
    "key",
    "principal",
    "domestic",
    "foreign",
    "international",
    "commercial",
    "individual",
    "certain",
    "a",
    "an",
    "no",
    "number",
];

/// Words that make a group.
const GROUP_WORDS: [&str; 8] = [
    "largest",
    "top",
    "other",
    "others",
    "all",
    "combined",
    "aggregate",
    "remaining",
];

/// Words an `And` may join to one party (`Walmart Inc. and Affiliates`).
const AND_TAILS: [&str; 7] = [
    "affiliates",
    "affiliate",
    "subsidiaries",
    "subsidiary",
    "its",
    "their",
    "consolidated",
];

/// What a counterparty is (module doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Party {
    /// Named: its name as written.
    Named(String),
    /// A party the filing does not name: its words as written (`Customer A`).
    Anonymous(String),
    /// Several parties together.
    Group,
}

/// The singular of a generic head's plural (`Customers`, `Parties`), or `None`.
fn plural_head(word: &str) -> bool {
    let candidates = [
        word.strip_suffix("ies").map(|s| format!("{s}y")),
        word.strip_suffix("es").map(str::to_owned),
        word.strip_suffix('s').map(str::to_owned),
    ];
    candidates
        .into_iter()
        .flatten()
        .any(|singular| HEADS.contains(&singular.as_str()))
}

/// The party `words` name (module doc).
fn classify(words: &[String]) -> Party {
    let keys: Vec<String> = words
        .iter()
        .map(|w| {
            w.trim_matches(|c: char| matches!(c, '.' | ',' | '(' | ')' | '"' | '\''))
                .to_ascii_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect();
    if keys.is_empty() {
        return Party::Group;
    }
    if keys
        .iter()
        .any(|k| plural_head(k) || GROUP_WORDS.contains(&k.as_str()))
    {
        return Party::Group;
    }
    if let Some(at) = keys.iter().position(|k| k == "and" || k == "&")
        && !keys[at + 1..]
            .iter()
            .all(|k| AND_TAILS.contains(&k.as_str()))
    {
        return Party::Group;
    }
    let name = words.join(" ");
    let generic = |k: &String| {
        HEADS.contains(&k.as_str())
            || QUALIFIERS.contains(&k.as_str())
            || k.chars().all(|c| c.is_ascii_digit())
            || (k.len() == 1 && k.chars().all(|c| c.is_ascii_alphabetic()))
    };
    if keys.iter().all(generic) {
        Party::Anonymous(name)
    } else {
        Party::Named(name)
    }
}

/// Words a measure's row label has, not a party's (`Net revenue`, `% of total`).
const MEASURE_WORDS: [&str; 10] = [
    "revenue",
    "revenues",
    "sales",
    "receivable",
    "receivables",
    "percent",
    "percentage",
    "total",
    "fiscal",
    "year",
];

/// The counterparty of a fact on `member`, its table row's first cell `row_label` naming it
/// when it does not name a measure (module doc).
pub fn party(member: &str, row_label: Option<&str>) -> Party {
    if let Some(label) = row_label.map(str::trim).filter(|l| !l.is_empty()) {
        let words: Vec<String> = label.split_whitespace().map(str::to_owned).collect();
        let measure = label.contains('%')
            || words.iter().any(|w| {
                MEASURE_WORDS.contains(
                    &w.trim_matches(|c: char| !c.is_ascii_alphabetic())
                        .to_ascii_lowercase()
                        .as_str(),
                )
            });
        if !measure {
            return classify(&words);
        }
    }
    classify(&member_words(member))
}

/// A benchmark's basis: `REVENUE`, `PURCHASES`, `RECEIVABLE` or `OTHER`.
pub fn basis(benchmark: Option<&str>) -> &'static str {
    let local = benchmark
        .map(|b| b.split_once(':').map_or(b, |(_, l)| l))
        .unwrap_or_default()
        .to_ascii_lowercase();
    if local.contains("receivable") {
        "RECEIVABLE"
    } else if local.contains("revenue") || local.contains("sales") {
        "REVENUE"
    } else if local.contains("purchase") || local.contains("cost") {
        "PURCHASES"
    } else {
        "OTHER"
    }
}

/// The relation a fact states (module doc), or `None` (a product or geography concentration).
pub fn kind_of(fact: &Value, party_words: &str) -> Option<&'static str> {
    match basis(fact["benchmark"].as_str()) {
        "REVENUE" => return Some("CUSTOMER"),
        "PURCHASES" => return Some("SUPPLIER"),
        _ => {}
    }
    let words = party_words.to_ascii_lowercase();
    if ["vendor", "supplier", "manufacturer"]
        .iter()
        .any(|w| words.contains(w))
    {
        return Some("SUPPLIER");
    }
    let local = |v: &Value| {
        v.as_str()
            .map(|t| t.split_once(':').map_or(t, |(_, l)| l).to_owned())
    };
    match local(&fact["type"]).as_deref() {
        Some("CustomerConcentrationRiskMember" | "CreditConcentrationRiskMember") => {
            Some("CUSTOMER")
        }
        Some("SupplierConcentrationRiskMember") => Some("SUPPLIER"),
        Some(_) => None,
        None => match fact["axis"].as_str() {
            Some("us-gaap:ShareBasedGoodsAndNonemployeeServicesTransactionBySupplierAxis") => {
                Some("SUPPLIER")
            }
            Some(_) => Some("CUSTOMER"),
            None => None,
        },
    }
}

/// A kept fact's share in percent exactly as printed (module doc); `None` when the text is not a
/// number (a share in words, `ixt-sec:numwordsen`).
pub fn percent(fact: &Value) -> Option<(i64, u8)> {
    let (digits, places, negative) = printed(fact["text"].as_str()?)?;
    if negative {
        return None;
    }
    let scale: i32 = fact["scale"].as_str().unwrap_or("0").trim().parse().ok()?;
    let exponent = scale + 2 - i32::try_from(places).ok()?;
    let (raw, out_places) = if exponent >= 0 {
        let shift = u32::try_from(exponent).ok()?;
        (digits.checked_mul(10_i128.checked_pow(shift)?)?, 0)
    } else {
        (digits, -exponent)
    };
    Some((i64::try_from(raw).ok()?, u8::try_from(out_places).ok()?))
}

/// `raw` × 10^−`scale` as decimal text (`631`, 1 → `63.1`).
pub fn decimal(raw: i64, scale: u8) -> String {
    if scale == 0 {
        return raw.to_string();
    }
    let scale = usize::from(scale);
    let digits = format!("{:0>width$}", raw.unsigned_abs(), width = scale + 1);
    let (whole, fraction) = digits.split_at(digits.len() - scale);
    format!("{}{whole}.{fraction}", if raw < 0 { "-" } else { "" })
}

/// A company name's comparison key: upper case, a trailing `and (its) affiliates / subsidiaries`
/// and corporate suffix (`Inc`, `Corp`, `Co`, `Ltd` …) dropped, letters and digits only
/// (`Walmart Inc. and Affiliates` → `WALMART`, `AMAZON COM INC` → `AMAZONCOM`).
pub fn name_key(name: &str) -> String {
    let upper = name.to_ascii_uppercase().replace('&', " AND ");
    let mut words: Vec<&str> = upper
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if let Some(at) = words.iter().position(|w| *w == "AND")
        && words[at + 1..].iter().all(|w| {
            matches!(
                *w,
                "AFFILIATES"
                    | "AFFILIATE"
                    | "SUBSIDIARIES"
                    | "SUBSIDIARY"
                    | "ITS"
                    | "THEIR"
                    | "CONSOLIDATED"
            )
        })
        && at + 1 < words.len()
    {
        words.truncate(at);
    }
    while words.len() > 1
        && matches!(
            *words.last().unwrap_or(&""),
            "INC"
                | "INCORPORATED"
                | "CORP"
                | "CORPORATION"
                | "CO"
                | "COMPANY"
                | "LTD"
                | "LIMITED"
                | "LLC"
                | "PLC"
                | "LP"
                | "NV"
                | "SA"
                | "AG"
                | "SE"
        )
    {
        words.pop();
    }
    if words.first() == Some(&"THE") && words.len() > 1 {
        words.remove(0);
    }
    words.concat()
}

/// The SEC filers by name key ([`name_key`]), and each filer's instruments and tickers.
#[derive(Clone, Debug, Default)]
pub struct Registry {
    by_key: HashMap<String, Vec<i64>>,
    instruments: HashMap<i64, Vec<String>>,
    tickers: HashMap<i64, Vec<String>>,
}

/// How a named counterparty resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    /// One filer: its CIK and instruments.
    Filer(i64, Vec<String>),
    /// Several filers share the name.
    Ambiguous,
    /// No filer of the name.
    Unknown,
}

impl Registry {
    /// A registry of `(name, cik, instrument)` rows (an instrument = the filer's symbol-master
    /// id).
    pub fn new(rows: impl IntoIterator<Item = (String, i64, Option<String>)>) -> Registry {
        Registry::with_tickers(
            rows.into_iter()
                .map(|(name, cik, instrument)| (name, cik, instrument, None)),
        )
    }

    /// A registry of `(name, cik, instrument, ticker)` rows.
    pub fn with_tickers(
        rows: impl IntoIterator<Item = (String, i64, Option<String>, Option<String>)>,
    ) -> Registry {
        let mut registry = Registry::default();
        for (name, cik, instrument, ticker) in rows {
            if let Some(ticker) = ticker {
                let held = registry.tickers.entry(cik).or_default();
                if !held.contains(&ticker) {
                    held.push(ticker);
                }
            }
            let key = name_key(&name);
            if !key.is_empty() {
                let ciks = registry.by_key.entry(key).or_default();
                if !ciks.contains(&cik) {
                    ciks.push(cik);
                }
            }
            let held = registry.instruments.entry(cik).or_default();
            if let Some(instrument) = instrument
                && !held.contains(&instrument)
            {
                held.push(instrument);
            }
        }
        registry
    }

    /// A filer's tickers.
    pub fn tickers(&self, cik: i64) -> &[String] {
        self.tickers
            .get(&cik)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// `name`'s filer (module doc).
    pub fn resolve(&self, name: &str) -> Resolved {
        match self.by_key.get(&name_key(name)).map(Vec::as_slice) {
            Some([cik]) => {
                Resolved::Filer(*cik, self.instruments.get(cik).cloned().unwrap_or_default())
            }
            Some([_, _, ..]) => Resolved::Ambiguous,
            _ => Resolved::Unknown,
        }
    }
}

/// One kept 10-K's filer: its CIK and instruments (symbol-master ids).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filer {
    /// SEC CIK.
    pub cik: i64,
    /// Its instruments.
    pub instruments: Vec<String>,
}

/// One counterparty's facts of one period, before the edge is made.
struct Claim<'a> {
    kind: &'static str,
    member: &'a str,
    period: String,
    facts: Vec<&'a Value>,
}

/// A fact's table row's first cell.
fn row_label(fact: &Value) -> Option<&str> {
    fact["row"]
        .as_array()
        .and_then(|cells| cells.first())
        .and_then(Value::as_str)
}

/// The edges of one kept 10-K (`record` = the `tenk_` entry's JSON: `accession`, `form`,
/// `filed`, `accepted`, `customer_facts`) for each instrument of `filer`, and the facts not
/// made into an edge, by why.
pub fn drafts(
    record: &Value,
    filer: &Filer,
    registry: &Registry,
    ingested_at_ns: i64,
) -> (Vec<RelationDraft>, BTreeMap<&'static str, usize>) {
    let mut out = Vec::new();
    let mut skipped: BTreeMap<&'static str, usize> = BTreeMap::new();
    let field = |name: &str| {
        record[name]
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
    };
    let (Some(accession), Some(filed)) = (field("accession"), field("filed")) else {
        *skipped.entry("RECORD").or_default() += 1;
        return (out, skipped);
    };
    let Ok(filed_on) = crate::time::parse_date(filed.get(..10).unwrap_or(filed)) else {
        *skipped.entry("RECORD").or_default() += 1;
        return (out, skipped);
    };
    let available_at_ns = field("accepted")
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .and_then(|t| t.timestamp_nanos_opt())
        .unwrap_or_else(|| day_after_ns(filed_on));
    let form = field("form").unwrap_or("10-K");
    // Each counterparty's facts of each period and kind, in document order.
    let mut claims: Vec<Claim<'_>> = Vec::new();
    for fact in record["customer_facts"].as_array().into_iter().flatten() {
        let Some(member) = fact["member"].as_str() else {
            *skipped.entry("RECORD").or_default() += 1;
            continue;
        };
        let label = row_label(fact);
        if party(member, label) == Party::Group {
            *skipped.entry("GROUP").or_default() += 1;
            continue;
        }
        let words = format!(
            "{} {}",
            member_words(member).join(" "),
            label.unwrap_or_default()
        );
        let Some(kind) = kind_of(fact, &words) else {
            *skipped.entry("NOT_A_COUNTERPARTY").or_default() += 1;
            continue;
        };
        let Some(period) = fact["end"]
            .as_str()
            .or_else(|| fact["instant"].as_str())
            .and_then(|d| d.get(..10))
            .filter(|d| crate::time::parse_date(d).is_ok())
        else {
            *skipped.entry("PERIOD").or_default() += 1;
            continue;
        };
        match claims
            .iter_mut()
            .find(|c| c.kind == kind && c.member == member && c.period == period)
        {
            Some(claim) => claim.facts.push(fact),
            None => claims.push(Claim {
                kind,
                member,
                period: period.to_owned(),
                facts: vec![fact],
            }),
        }
    }
    let member_local = |member: &str| member.split_once(':').map_or(member, |(_, l)| l).to_owned();
    for claim in claims {
        // The name a table row gives, else the member's.
        let label = claim.facts.iter().copied().find_map(row_label);
        let party = party(claim.member, label);
        let (as_written, evidence) = match &party {
            Party::Named(name) | Party::Anonymous(name) => (
                name.clone(),
                if label.is_some() {
                    "TABLE_ROW"
                } else {
                    "MEMBER"
                },
            ),
            Party::Group => continue,
        };
        let (dst_node, dst_cik, dst_instruments, status, reason) = match &party {
            Party::Anonymous(_) => (
                format!("anonymous:{}/{}", filer.cik, member_local(claim.member)),
                None,
                Vec::new(),
                "ANONYMOUS",
                Some("공시가 이름을 밝히지 않았다".to_owned()),
            ),
            _ => match registry.resolve(&as_written) {
                Resolved::Filer(cik, _) if cik == filer.cik => {
                    *skipped.entry("OWN").or_default() += claim.facts.len();
                    continue;
                }
                Resolved::Filer(cik, instruments) => {
                    let status = match instruments.len() {
                        0 => "FILER_UNLISTED",
                        1 => "LISTED",
                        _ => "LISTED_SHARE_CLASSES",
                    };
                    (format!("sec:{cik}"), Some(cik), instruments, status, None)
                }
                Resolved::Ambiguous => (
                    format!("name:{as_written}"),
                    None,
                    Vec::new(),
                    "AMBIGUOUS",
                    Some("같은 정규화 이름의 SEC 제출사가 둘 이상 — 고르지 않는다".to_owned()),
                ),
                Resolved::Unknown => (
                    format!("name:{as_written}"),
                    None,
                    Vec::new(),
                    "NOT_IN_REGISTRY",
                    Some(
                        "SEC 종목 목록에 정확히 같은 이름이 없다(미국 비상장·해외·표기 차이)"
                            .to_owned(),
                    ),
                ),
            },
        };
        let own_basis = if claim.kind == "CUSTOMER" {
            "REVENUE"
        } else {
            "PURCHASES"
        };
        // The weight: the relation's own benchmark, a fact without other dimensions first.
        let weight_fact = claim
            .facts
            .iter()
            .copied()
            .filter(|f| basis(f["benchmark"].as_str()) == own_basis)
            .min_by_key(|f| f["other"].as_array().map_or(0, Vec::len));
        let weight = weight_fact.and_then(percent);
        if weight_fact.is_some() && weight.is_none() {
            *skipped.entry("NOT_A_NUMBER").or_default() += 1;
        }
        let locators: Vec<Value> = claim
            .facts
            .iter()
            .map(|f| {
                json!({
                    "concept": f["concept"],
                    "type": f["type"],
                    "benchmark": f["benchmark"],
                    "basis": basis(f["benchmark"].as_str()),
                    "other": f["other"],
                    "text": f["text"],
                    "percent": percent(f).map(|(raw, scale)| decimal(raw, scale)),
                    "quote": f["quote"],
                    "row": f["row"],
                })
            })
            .collect();
        let attrs = json!({
            "basis": "XBRL_CONCENTRATION",
            "provenance": "DISCLOSURE",
            "disclosed_by": format!("sec:{}", filer.cik),
            "filing": {
                "market": "US",
                "accession": accession,
                "form": form,
                "filed": crate::time::date_label(filed_on),
                "accepted": field("accepted"),
            },
            "counterparty_as_written": as_written,
            "member": claim.member,
            "evidence": evidence,
            "resolution": {
                "status": status,
                "cik": dst_cik,
                "tickers": dst_cik.map(|cik| registry.tickers(cik)),
                "reason": reason,
            },
            "weight_unit": weight.map(|_| "PERCENT"),
            "share_basis": weight.map(|_| own_basis),
            "locators": locators,
            "parser_revision": PARSER_REVISION,
        })
        .to_string();
        let dst_instrument = (dst_instruments.len() == 1).then(|| dst_instruments[0].clone());
        let source_kind = claim.facts[0]["type"].as_str().map(str::to_owned);
        for instrument in &filer.instruments {
            out.push(RelationDraft {
                source_id: SOURCE_ID,
                source_edge_id: format!(
                    "{accession}:{instrument}:{}:{}:{dst_node}",
                    claim.kind, claim.period
                ),
                relation_kind: claim.kind,
                source_relation_kind: source_kind.clone(),
                src_node: format!("sec:{}", filer.cik),
                src_instrument_id: Some(instrument.clone()),
                dst_node: dst_node.clone(),
                dst_instrument_id: dst_instrument.clone(),
                period: claim.period.clone(),
                weight,
                available_at_ns: Some(available_at_ns),
                available_date: None,
                availability_policy: "EXACT",
                ingested_at_ns,
                attrs_json: attrs.clone(),
            });
        }
    }
    (out, skipped)
}

/// The cache key of a US filer's last 10-K ask (`stock-filings sec-10k`: the day, the outcome
/// `KEPT` · `HELD` · `NONE` · `NO_CONTENT`, the latest 10-K's `accession`, `form`, `filed`,
/// `accepted`, `item_1a`, `segment_facts` and `customer_facts` counts).
pub fn asked_key(cik: i64) -> String {
    format!("tenkcik_{cik}")
}

/// `cik`'s last 10-K ask in the analysis lake `lake`, or `None` when it was never asked (one
/// cache bucket read).
///
/// # Errors
///
/// A partition that cannot be read, or a record that does not parse.
pub fn asked(lake: &Path, cik: i64) -> Result<Option<Value>> {
    let key = asked_key(cik);
    let Some(row) =
        crate::provider_cache::get(lake, "sec", std::slice::from_ref(&key))?.remove(&key)
    else {
        return Ok(None);
    };
    serde_json::from_str(&row.record)
        .map(Some)
        .map_err(|e| invalid(format!("{key}: {e}")))
}

/// What [`produce`] did.
#[derive(Clone, Debug, Default)]
pub struct CustomersRun {
    /// 10-K entries in the cache.
    pub documents: usize,
    /// Entries kept before customer facts were kept.
    pub without_facts: usize,
    /// Entries of a filer no instrument names, or whose instruments the master does not resolve.
    pub unmapped: usize,
    /// Facts not made into an edge, by why.
    pub skipped: BTreeMap<String, usize>,
    /// Edges made.
    pub edges: usize,
    /// The partitions' writes.
    pub writes: Vec<EdgeWrite>,
}

/// The SEC filers of the `sec_company_tickers` reference rows known at `now_ns`: (name, CIK,
/// ticker) of each instrument's latest row.
fn filers(analysis: &Path, now_ns: i64) -> Result<Vec<(String, i64, String)>> {
    let tz = crate::time::market_tz("US")?;
    let Some(day) = crate::time::session_date(tz, now_ns).map(crate::time::date32) else {
        return Ok(Vec::new());
    };
    let mut latest: BTreeMap<String, (i32, u32, i64, String)> = BTreeMap::new();
    for row in crate::compute::read_references(
        analysis,
        "US",
        &crate::compute::reference_months(day, day),
    )? {
        if row.source_id != crate::statements::us::CIK_SOURCE || row.as_of_date > day {
            continue;
        }
        let (Some(cik), Some(name)) = (
            row.text("issuer_code")
                .and_then(|code| code.trim().parse::<i64>().ok())
                .filter(|cik| *cik > 0),
            row.text("name").map(str::trim).filter(|n| !n.is_empty()),
        ) else {
            continue;
        };
        if latest
            .get(&row.instrument_id)
            .is_none_or(|held| (row.as_of_date, row.revision) > (held.0, held.1))
        {
            latest.insert(
                row.instrument_id.clone(),
                (row.as_of_date, row.revision, cik, name.to_owned()),
            );
        }
    }
    Ok(latest
        .into_iter()
        .map(|(ticker, (_, _, cik, name))| (name, cik, ticker))
        .collect())
}

/// The US run (module doc): every kept 10-K of the analysis lake `analysis`, its edges committed
/// onto the canonical lake `canonical` when `commit_rows`; instruments as of `now_ns`.
///
/// # Errors
///
/// An unreadable partition or symbol master, or a commit the lake refused.
pub fn produce(
    analysis: &Path,
    canonical: &Path,
    now_ns: i64,
    commit_rows: bool,
) -> Result<CustomersRun> {
    use stock_domain::market::MarketId;
    use stock_symbol::{ResolveQuery, Resolver};

    let master = stock_symbol::arrow_io::load_committed(canonical, MarketId::Us)
        .map_err(|e| invalid(format!("US symbol master: {e}")))?;
    let resolve = |ticker: &str| {
        master
            .resolve(&ResolveQuery::any_venue("kis", ticker, now_ns))
            .instrument()
            .map(|id| id.as_str().to_owned())
    };
    let mut of_cik: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    let mut rows = Vec::new();
    for (name, cik, ticker) in filers(analysis, now_ns)? {
        let instrument = resolve(&ticker);
        if let Some(id) = &instrument {
            of_cik.entry(cik).or_default().push(id.clone());
        }
        rows.push((name, cik, instrument, Some(ticker)));
    }
    let registry = Registry::with_tickers(rows);
    let mut run = CustomersRun::default();
    let mut edges = Vec::new();
    for entry in crate::provider_cache::entries(analysis, "sec", "tenk") {
        let entry = entry?;
        run.documents += 1;
        let Ok(record) = serde_json::from_str::<Value>(&entry.record) else {
            *run.skipped.entry("JSON".to_owned()).or_default() += 1;
            continue;
        };
        if !record["customer_facts"].is_array() {
            run.without_facts += 1;
            continue;
        }
        let Some(cik) = entry
            .cache_key
            .split('_')
            .nth(1)
            .and_then(|cik| cik.parse::<i64>().ok())
        else {
            run.unmapped += 1;
            continue;
        };
        let Some(instruments) = of_cik.get(&cik).filter(|i| !i.is_empty()) else {
            run.unmapped += 1;
            continue;
        };
        let filer = Filer {
            cik,
            instruments: instruments.clone(),
        };
        let (made, skipped) = drafts(&record, &filer, &registry, entry.written_at_ns);
        for (reason, n) in skipped {
            *run.skipped.entry(reason.to_owned()).or_default() += n;
        }
        run.edges += made.len();
        edges.extend(made);
    }
    let source_revisions = vec![
        format!("parser:{PARSER_REVISION}"),
        "source:sec 10-K inline XBRL".to_owned(),
    ];
    run.writes = crate::relations_lake::commit(
        canonical,
        &edges,
        WRITER_ID,
        &source_revisions,
        !commit_rows,
    )?;
    Ok(run)
}

#[cfg(test)]
mod tests;
