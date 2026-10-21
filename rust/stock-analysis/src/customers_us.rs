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
//! * Resolution ([`Registry`]): a named counterparty whose name key ([`name_key`]: legal forms
//!   dropped) is exactly one SEC filer's (its SEC-stated name, `sec_filers.v1`; the CIKs from the
//!   `sec_company_tickers` reference) is `sec:<cik>`
//!   (`resolved_by` `EXACT`), its instrument when the filer has exactly one; two filers =
//!   ambiguous. With none, the normalized key ([`loose_key`]: also `COM`, `HOLDINGS`, `GROUP` —
//!   `Amazon` = `AMAZON COM INC`) of exactly one filer resolves it (`NORMALIZED_UNIQUE`); two or
//!   more, or none, leave `name:<as written>` with the count (`candidates`). An anonymous party
//!   is `anonymous:<filer cik>/<member>`. The filer itself is not its own counterparty.
//! * Naming (`named_by` = [`NAMED_BY`], lead 2026-10-15 — it links two statements of the same
//!   filing, it invents nothing): the fetcher also keeps the filing's sentences that state a share
//!   and speak of a customer or supplier ([`statements`]). An anonymous party's tagged share that
//!   they state — the same printed number, the fiscal year when the sentence names years — with
//!   exactly one name (a defined term, `Walmart, Inc. (“Walmart”), accounted for 24.2%`, or the
//!   subject right before the verb when the sentence speaks of a customer or supplier or the name
//!   is an SEC filer's — never a region's share that happens to equal it — and never in a
//!   `respectively` sentence) is that name (`evidence` `NAMING_SENTENCE`), both sentences quoted;
//!   several names leave it anonymous with them listed. A group's tagged share
//!   that a sentence names as a list of exactly its count of parties (`three largest customers,
//!   Walmart, Target, and Amazon, … accounted for approximately 42%`) is an edge to each, without
//!   a weight (`evidence` `GROUP_NAMING_SENTENCE`) — the group's share stays whole in
//!   `attrs.group`, never split. The filing's direct claims (`evidence` `TABLE_ROW` · `MEMBER`)
//!   come first.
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
pub const PARSER_REVISION: &str = "sec-xbrl-concentration.2026-10-15.2";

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
    let starts = boundaries(&text);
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

/// Legal forms a name key drops at its end ([`name_key`]).
const LEGAL_TAILS: [&str; 15] = [
    "INC",
    "INCORPORATED",
    "CORP",
    "CORPORATION",
    "CO",
    "COMPANY",
    "LTD",
    "LIMITED",
    "LLC",
    "PLC",
    "LP",
    "NV",
    "SA",
    "AG",
    "SE",
];

/// What the normalized key ([`loose_key`]) also drops at its end: domain and holding words
/// (lead 2026-10-15).
const LOOSE_TAILS: [&str; 4] = ["COM", "HOLDINGS", "HOLDING", "GROUP"];

/// A name's words for a key: upper case, `&` as `AND`, a trailing `and (its) affiliates /
/// subsidiaries` dropped, then trailing words of `tails` while more than one is left, then a
/// leading `THE`; letters and digits only.
fn key_words(name: &str, tails: &[&str]) -> String {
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
    while words.len() > 1 && tails.contains(words.last().unwrap_or(&"")) {
        words.pop();
    }
    if words.first() == Some(&"THE") && words.len() > 1 {
        words.remove(0);
    }
    words.concat()
}

/// A company name's comparison key: upper case, a trailing `and (its) affiliates / subsidiaries`
/// and legal form (`Inc`, `Corp`, `Co`, `Ltd` …) dropped, letters and digits only
/// (`Walmart Inc. and Affiliates` → `WALMART`, `AMAZON COM INC` → `AMAZONCOM`).
pub fn name_key(name: &str) -> String {
    key_words(name, &LEGAL_TAILS)
}

/// The normalized key, looser: also domain and holding words (`COM`, `HOLDINGS`, `GROUP`) at
/// the end (`AMAZON COM INC` → `AMAZON`, `Amazon` → `AMAZON`).
pub fn loose_key(name: &str) -> String {
    let tails: Vec<&str> = LEGAL_TAILS.iter().chain(&LOOSE_TAILS).copied().collect();
    key_words(name, &tails)
}

/// The SEC filers by name key ([`name_key`]) and by normalized key ([`loose_key`]), and each
/// filer's instruments and tickers.
#[derive(Clone, Debug, Default)]
pub struct Registry {
    by_key: HashMap<String, Vec<i64>>,
    by_loose: HashMap<String, Vec<i64>>,
    instruments: HashMap<i64, Vec<String>>,
    tickers: HashMap<i64, Vec<String>>,
}

/// The `resolved_by` of a name whose key is one filer's.
pub const RESOLVED_EXACT: &str = "EXACT";
/// The `resolved_by` of a name whose normalized key alone is one filer's.
pub const RESOLVED_NORMALIZED: &str = "NORMALIZED_UNIQUE";

/// How a named counterparty resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    /// One filer: its CIK, instruments, and how ([`RESOLVED_EXACT`], [`RESOLVED_NORMALIZED`]).
    Filer(i64, Vec<String>, &'static str),
    /// Several filers share the name's key: how many.
    Ambiguous(usize),
    /// No filer has the key; how many share the normalized key (0, or 2 and more — never
    /// chosen).
    Unknown(usize),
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
            for (key, map) in [
                (name_key(&name), &mut registry.by_key),
                (loose_key(&name), &mut registry.by_loose),
            ] {
                if !key.is_empty() {
                    let ciks = map.entry(key).or_default();
                    if !ciks.contains(&cik) {
                        ciks.push(cik);
                    }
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

    /// `name`'s filer (module doc): its key one filer's, else its normalized key one filer's.
    pub fn resolve(&self, name: &str) -> Resolved {
        let filer = |cik: &i64, by: &'static str| {
            Resolved::Filer(
                *cik,
                self.instruments.get(cik).cloned().unwrap_or_default(),
                by,
            )
        };
        match self.by_key.get(&name_key(name)).map(Vec::as_slice) {
            Some([cik]) => filer(cik, RESOLVED_EXACT),
            Some(ciks) if ciks.len() > 1 => Resolved::Ambiguous(ciks.len()),
            _ => match self.by_loose.get(&loose_key(name)).map(Vec::as_slice) {
                Some([cik]) => filer(cik, RESOLVED_NORMALIZED),
                Some(ciks) => Resolved::Unknown(ciks.len()),
                None => Resolved::Unknown(0),
            },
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

/// What a relation's own share is of.
fn own_basis(kind: &str) -> &'static str {
    if kind == "CUSTOMER" {
        "REVENUE"
    } else {
        "PURCHASES"
    }
}

/// A fact as `attrs.locators` keeps it.
fn locator(f: &Value) -> Value {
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
}

/// A fact's own words: its sentence, or its table row's cells.
fn fact_words(f: &Value) -> Option<String> {
    f["quote"].as_str().map(str::to_owned).or_else(|| {
        f["row"].as_array().map(|cells| {
            cells
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" | ")
        })
    })
}

// ── naming (SAME_FILING_PERCENT_MATCH) ────────────────────────────────────────────────────────

/// The `named_by` of an edge whose name another statement of the same filing gives.
pub const NAMED_BY: &str = "SAME_FILING_PERCENT_MATCH";

/// The statements kept a filing at most.
pub const STATEMENT_LIMIT: usize = 200;

/// Words a statement about a customer or supplier has.
const CUES: [&str; 10] = [
    "customer",
    "client",
    "accounted for",
    "represented",
    "sales to",
    "revenue from",
    "revenues from",
    "supplier",
    "vendor",
    "purchases from",
];

/// Words that make a sentence's subject a party (not a region or a product line).
const PARTY_CUES: [&str; 8] = [
    "customer",
    "client",
    "supplier",
    "vendor",
    "manufacturer",
    "distributor",
    "sales to",
    "purchases from",
];

/// The verbs that state a share.
const VERBS: [&str; 4] = ["accounted for", "represented", "comprised", "amounted to"];

/// What may stand between the verb and the share.
const APPROXIMATELY: [&str; 2] = ["approximately ", "about "];

/// Corporate suffixes a name's run of capitalized words may end with.
const SUFFIXES: [&str; 20] = [
    "inc.",
    "inc",
    "corp.",
    "corp",
    "co.",
    "ltd.",
    "ltd",
    "llc",
    "l.p.",
    "lp",
    "plc",
    "n.v.",
    "s.a.",
    "ag",
    "se",
    "limited",
    "corporation",
    "company",
    "incorporated",
    "co",
];

static HEADER: LazyLock<Regex> = LazyLock::new(|| re(r"(?is)<ix:header>.*?</ix:header>"));
static HAS_PERCENT: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)[0-9]\s?(?:%|percent)"));
static DEFINED: LazyLock<Regex> =
    LazyLock::new(|| re("\\(\\s*(?:the\\s+)?[\u{201c}\"]([^\u{201d}\"]{1,40})[\u{201d}\"]\\s*\\)"));
static GROUP_PHRASE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|[0-9]{1,2})\s+(?:largest|biggest|top|major)\s+(?:[a-z]+\s+)?customers\b",
    )
});
static LIST_SPLIT: LazyLock<Regex> = LazyLock::new(|| re(r",|\band\b"));
static ITEM_CUT: LazyLock<Regex> = LazyLock::new(|| re(r"\s+(?:at|with)\s+|\$|[0-9]"));

/// A count in words or digits (`three`, `10`).
fn number_word(word: &str) -> Option<usize> {
    let numbers = [
        "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve",
    ];
    let lower = word.to_ascii_lowercase();
    numbers
        .iter()
        .position(|n| *n == lower)
        .map(|i| i + 2)
        .or_else(|| {
            (!lower.is_empty() && lower.len() <= 2 && lower.bytes().all(|b| b.is_ascii_digit()))
                .then(|| lower.parse().ok())
                .flatten()
        })
}

/// The starts of `text`'s sentences (0 first): after a `.` `;` `:` followed by white space and
/// an upper-case letter, `(` or a quote — the `.` not ending an abbreviation or a single letter.
fn boundaries(text: &str) -> Vec<usize> {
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
    starts
}

/// The sentences of a document set (outside the inline XBRL header) that state a share and
/// speak of a customer or supplier, each once, at most [`STATEMENT_LIMIT`] — what the naming
/// reads ([`drafts`]); the fetcher keeps them beside the tagged facts.
pub fn statements(document: &str) -> Vec<String> {
    let text = plain(&HEADER.replace_all(document, " "));
    let mut starts = boundaries(&text);
    starts.push(text.len());
    let mut out: Vec<String> = Vec::new();
    for pair in starts.windows(2) {
        let s = text[pair[0]..pair[1]].trim();
        if s.is_empty() || !HAS_PERCENT.is_match(s) {
            continue;
        }
        let low = s.to_ascii_lowercase();
        if !CUES.iter().any(|c| low.contains(c)) || out.iter().any(|o| o == s) {
            continue;
        }
        out.push(s.to_owned());
        if out.len() >= STATEMENT_LIMIT {
            break;
        }
    }
    out
}

/// `printed` at `at` of `s` as a whole number followed by `%` or `percent`: the end, or `None`.
fn percent_at(s: &str, printed: &str, at: usize) -> Option<usize> {
    if s[..at]
        .chars()
        .next_back()
        .is_some_and(|p| p.is_ascii_digit() || p == '.')
    {
        return None;
    }
    let end = at + printed.len();
    let rest = s.get(end..)?;
    let gap = rest.len() - rest.trim_start_matches(' ').len();
    let tail = &rest[gap..];
    if tail.starts_with('%') {
        return Some(end + gap + 1);
    }
    tail.get(..7)
        .filter(|t| t.eq_ignore_ascii_case("percent"))
        .map(|_| end + gap + 7)
}

/// `s` states `printed` as a share.
fn percent_in(s: &str, printed: &str) -> bool {
    !printed.is_empty()
        && s.match_indices(printed)
            .any(|(at, _)| percent_at(s, printed, at).is_some())
}

/// The years `s` names (four digits, 19xx or 20xx, not inside a longer number).
fn years_in(s: &str) -> Vec<i32> {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let run = &s[start..i];
        if run.len() == 4
            && (run.starts_with("19") || run.starts_with("20"))
            && let Ok(year) = run.parse()
        {
            out.push(year);
        }
    }
    out
}

/// `s` names no year, or the fiscal year of `period` (`YYYY-MM-DD` end; a year ending in
/// January or February may be named by the year before).
fn year_fits(s: &str, period: &str) -> bool {
    let years = years_in(s);
    if years.is_empty() {
        return true;
    }
    let (Some(year), Some(month)) = (
        period.get(..4).and_then(|y| y.parse::<i32>().ok()),
        period.get(5..7).and_then(|m| m.parse::<u32>().ok()),
    ) else {
        return false;
    };
    years.contains(&year) || (month <= 2 && years.contains(&(year - 1)))
}

/// At `at` of `s`: an optional comma, a verb ([`VERBS`]), an optional `approximately` or
/// `about`, then `printed` as a share.
fn verb_then(s: &str, at: usize, printed: &str) -> bool {
    let rest = &s[at..];
    let rest = rest
        .strip_prefix(',')
        .unwrap_or(rest)
        .trim_start_matches(' ');
    for verb in VERBS {
        let head = format!("{verb} ");
        if rest
            .get(..head.len())
            .is_some_and(|h| h.eq_ignore_ascii_case(&head))
        {
            let mut tail = &rest[head.len()..];
            for a in APPROXIMATELY {
                if tail
                    .get(..a.len())
                    .is_some_and(|h| h.eq_ignore_ascii_case(a))
                {
                    tail = &tail[a.len()..];
                    break;
                }
            }
            return tail.starts_with(printed) && percent_at(tail, printed, 0).is_some();
        }
    }
    false
}

/// The run of capitalized words (and corporate suffixes) of `s` ending at `at`.
fn name_before(s: &str, at: usize) -> String {
    let mut run: Vec<&str> = Vec::new();
    for w in s[..at].trim_end().split(' ').rev() {
        let bare = w.trim_end_matches(',');
        let Some(first) = bare.chars().next() else {
            break;
        };
        if first.is_ascii_uppercase() || SUFFIXES.contains(&bare.to_ascii_lowercase().as_str()) {
            run.push(w);
        } else {
            break;
        }
    }
    run.reverse();
    run.join(" ").trim_end_matches(',').trim().to_owned()
}

/// `name`'s words name one party.
fn is_named(name: &str) -> bool {
    let words: Vec<String> = name.split_whitespace().map(str::to_owned).collect();
    !words.is_empty() && matches!(classify(&words), Party::Named(_))
}

/// The names `s` gives one party with the share `printed`, each with whether a defined term gives
/// it: a defined term (`Walmart, Inc. (“Walmart”), accounted for 24.2%`), or a subject right
/// before the verb (`Apple accounted for 22%`) — never in a `respectively` sentence, never two
/// subjects joined by `and`.
pub fn single_names(s: &str, printed: &str) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    for d in DEFINED.captures_iter(s) {
        let Some(whole) = d.get(0) else {
            continue;
        };
        if !verb_then(s, whole.end(), printed) {
            continue;
        }
        let before = name_before(s, whole.start());
        let name = if before.is_empty() {
            d[1].trim().to_owned()
        } else {
            before
        };
        if is_named(&name) {
            out.push((name, true));
        }
    }
    let low = s.to_ascii_lowercase();
    if !low.contains("respectively") {
        for verb in VERBS {
            let needle = format!(" {verb} ");
            for (at, _) in low.match_indices(&needle) {
                if !verb_then(s, at + 1, printed) {
                    continue;
                }
                let prefix = s[..at].trim_end();
                if prefix.ends_with(')') {
                    continue;
                }
                let before = prefix.trim_end_matches(',');
                let name = name_before(before, before.len());
                let head = before
                    .strip_suffix(name.as_str())
                    .unwrap_or(before)
                    .trim_end();
                if is_named(&name)
                    && !head.to_ascii_lowercase().ends_with(" and")
                    && !out.iter().any(|(n, _)| *n == name)
                {
                    out.push((name, false));
                }
            }
        }
    }
    out
}

/// The names `s` gives the `count` parties of a group with the share `printed`: the list after
/// `<count> largest customers` (in parentheses or between commas) and before the verb and the
/// share — exactly `count` names, each one party, or none.
pub fn group_names(s: &str, printed: &str, count: usize) -> Vec<Vec<String>> {
    let low = s.to_ascii_lowercase();
    let mut out = Vec::new();
    for g in GROUP_PHRASE.captures_iter(s) {
        let (Some(whole), Some(n)) = (g.get(0), g.get(1).and_then(|n| number_word(n.as_str())))
        else {
            continue;
        };
        if n != count {
            continue;
        }
        let mut cut: Option<usize> = None;
        for verb in VERBS {
            let needle = format!(" {verb} ");
            if let Some(at) = low[whole.end()..]
                .match_indices(&needle)
                .map(|(i, _)| whole.end() + i)
                .find(|at| verb_then(s, at + 1, printed))
            {
                cut = Some(cut.map_or(at, |c| c.min(at)));
            }
        }
        let Some(cut) = cut else {
            continue;
        };
        let segment = s[whole.end()..cut].replace(['(', ')'], ",");
        let names: Vec<String> = LIST_SPLIT
            .split(&segment)
            .filter_map(|item| {
                let item = ITEM_CUT
                    .split(item.trim())
                    .next()
                    .unwrap_or_default()
                    .trim();
                (item.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                    && item.split_whitespace().count() <= 6
                    && is_named(item))
                .then(|| item.to_owned())
            })
            .collect();
        if names.len() == count {
            out.push(names);
        }
    }
    out
}

/// What a filing's statements name for one tagged share.
enum Naming {
    /// Nothing.
    None,
    /// One name, and the sentence that gives it.
    One(String, String),
    /// Several — none is chosen.
    Several(Vec<String>),
}

/// The statements of the same filing stating `printed` for `period`.
fn pool<'a>(statements: &'a [&'a str], printed: &str, period: &str) -> Vec<&'a str> {
    statements
        .iter()
        .copied()
        .filter(|s| percent_in(s, printed) && year_fits(s, period))
        .collect()
}

/// The one party `statements` name with the share `printed` of `period` (module doc): a defined
/// term's name, or a subject's when the sentence speaks of a customer or supplier
/// ([`PARTY_CUES`]) or the name is an SEC filer's by its exact key (not the normalized one: a
/// region's name may meet some holding company's) — never a region's or product line's share
/// that happens to equal it.
fn name_one(statements: &[&str], printed: &str, period: &str, registry: &Registry) -> Naming {
    let mut names: Vec<(String, String)> = Vec::new();
    for s in pool(statements, printed, period) {
        let low = s.to_ascii_lowercase();
        let party_sentence = PARTY_CUES.iter().any(|c| low.contains(c));
        for (name, defined) in single_names(s, printed) {
            let party = defined
                || party_sentence
                || matches!(registry.resolve(&name), Resolved::Filer(_, _, by) if by == RESOLVED_EXACT);
            if party && !names.iter().any(|(n, _)| name_key(n) == name_key(&name)) {
                names.push((name, s.to_owned()));
            }
        }
    }
    match names.len() {
        0 => Naming::None,
        1 => {
            let (name, sentence) = names.remove(0);
            Naming::One(name, sentence)
        }
        _ => Naming::Several(names.into_iter().map(|(n, _)| n).collect()),
    }
}

/// The one list of `count` parties `statements` name with the share `printed` of `period`,
/// and the sentence; `Err(lists)` when several differ.
fn name_group(
    statements: &[&str],
    printed: &str,
    period: &str,
    count: usize,
) -> std::result::Result<Option<(Vec<String>, String)>, usize> {
    let mut lists: Vec<(Vec<String>, String)> = Vec::new();
    for s in pool(statements, printed, period) {
        for names in group_names(s, printed, count) {
            let keys: Vec<String> = names.iter().map(|n| name_key(n)).collect();
            if !lists
                .iter()
                .any(|(l, _)| l.iter().map(|n| name_key(n)).collect::<Vec<_>>() == keys)
            {
                lists.push((names, s.to_owned()));
            }
        }
    }
    match lists.len() {
        0 => Ok(None),
        1 => Ok(lists.pop()),
        n => Err(n),
    }
}

// ── edges ────────────────────────────────────────────────────────────────────────────────────

/// The filing a kept 10-K's edges come from.
struct Filing<'a> {
    accession: &'a str,
    form: &'a str,
    filed: String,
    accepted: Option<&'a str>,
    available_at_ns: i64,
    ingested_at_ns: i64,
}

/// One edge before its drafts.
struct Edge {
    kind: &'static str,
    period: String,
    party: Party,
    member: String,
    evidence: &'static str,
    weight: Option<(i64, u8)>,
    source_kind: Option<String>,
    locators: Vec<Value>,
    /// Attributes of how it was named (`named_by`, `naming_quote`, `naming`, `group`).
    extra: serde_json::Map<String, Value>,
}

/// What [`push_edge`] did.
enum Pushed {
    /// Its drafts were made.
    Made,
    /// The counterparty is the filer.
    Own,
    /// The same kind, period and counterparty already has an edge.
    Taken,
}

/// Pushes `edge`'s drafts (one per instrument of `filer`) onto `out` (module doc).
fn push_edge(
    out: &mut Vec<RelationDraft>,
    taken: &mut std::collections::HashSet<String>,
    filer: &Filer,
    registry: &Registry,
    filing: &Filing<'_>,
    edge: Edge,
) -> Pushed {
    let member_local = edge
        .member
        .split_once(':')
        .map_or(edge.member.as_str(), |(_, l)| l)
        .to_owned();
    let (as_written, anonymous) = match &edge.party {
        Party::Named(name) => (name.clone(), false),
        Party::Anonymous(name) => (name.clone(), true),
        Party::Group => return Pushed::Taken,
    };
    // (dst node, cik, instruments, status, resolved by, candidates, reason)
    let (dst_node, dst_cik, dst_instruments, status, resolved_by, candidates, reason) = if anonymous
    {
        (
            format!("anonymous:{}/{member_local}", filer.cik),
            None,
            Vec::new(),
            "ANONYMOUS",
            None,
            None,
            Some("공시가 이름을 밝히지 않았다".to_owned()),
        )
    } else {
        match registry.resolve(&as_written) {
            Resolved::Filer(cik, ..) if cik == filer.cik => return Pushed::Own,
            Resolved::Filer(cik, instruments, by) => {
                let status = match instruments.len() {
                    0 => "FILER_UNLISTED",
                    1 => "LISTED",
                    _ => "LISTED_SHARE_CLASSES",
                };
                (
                    format!("sec:{cik}"),
                    Some(cik),
                    instruments,
                    status,
                    Some(by),
                    None,
                    None,
                )
            }
            Resolved::Ambiguous(n) => (
                format!("name:{as_written}"),
                None,
                Vec::new(),
                "AMBIGUOUS",
                None,
                Some(n),
                Some(format!(
                    "같은 정규화 이름의 SEC 제출사가 {n}곳 — 고르지 않는다"
                )),
            ),
            Resolved::Unknown(n) => (
                format!("name:{as_written}"),
                None,
                Vec::new(),
                "NOT_IN_REGISTRY",
                None,
                Some(n),
                Some(if n > 1 {
                    format!(
                        "SEC 종목 목록에 같은 이름이 없고, 법인·도메인 꼬리를 뗀 이름이 같은 제출사가 {n}곳 — 고르지 않는다"
                    )
                } else {
                    "SEC 종목 목록에 같은 이름도, 법인·도메인 꼬리를 뗀 같은 이름도 없다(미국 비상장·해외·표기 차이)"
                        .to_owned()
                }),
            ),
        }
    };
    if !taken.insert(format!("{}|{}|{dst_node}", edge.kind, edge.period)) {
        return Pushed::Taken;
    }
    let mut attrs = json!({
        "basis": "XBRL_CONCENTRATION",
        "provenance": "DISCLOSURE",
        "disclosed_by": format!("sec:{}", filer.cik),
        "filing": {
            "market": "US",
            "accession": filing.accession,
            "form": filing.form,
            "filed": filing.filed,
            "accepted": filing.accepted,
        },
        "counterparty_as_written": as_written,
        "member": edge.member,
        "evidence": edge.evidence,
        "resolution": {
            "status": status,
            "cik": dst_cik,
            "tickers": dst_cik.map(|cik| registry.tickers(cik)),
            "resolved_by": resolved_by,
            "candidates": candidates,
            "reason": reason,
        },
        "weight_unit": edge.weight.map(|_| "PERCENT"),
        "share_basis": edge.weight.map(|_| own_basis(edge.kind)),
        "locators": edge.locators,
        "parser_revision": PARSER_REVISION,
    });
    if let Some(map) = attrs.as_object_mut() {
        map.extend(edge.extra);
    }
    let attrs = attrs.to_string();
    let dst_instrument = (dst_instruments.len() == 1).then(|| dst_instruments[0].clone());
    for instrument in &filer.instruments {
        out.push(RelationDraft {
            source_id: SOURCE_ID,
            source_edge_id: format!(
                "{}:{instrument}:{}:{}:{dst_node}",
                filing.accession, edge.kind, edge.period
            ),
            relation_kind: edge.kind,
            source_relation_kind: edge.source_kind.clone(),
            src_node: format!("sec:{}", filer.cik),
            src_instrument_id: Some(instrument.clone()),
            dst_node: dst_node.clone(),
            dst_instrument_id: dst_instrument.clone(),
            period: edge.period.clone(),
            weight: edge.weight,
            available_at_ns: Some(filing.available_at_ns),
            available_date: None,
            availability_policy: "EXACT",
            ingested_at_ns: filing.ingested_at_ns,
            attrs_json: attrs.clone(),
        });
    }
    Pushed::Made
}

/// The edges of one kept 10-K (`record` = the `tenk_` entry's JSON: `accession`, `form`,
/// `filed`, `accepted`, `customer_facts`, `customer_statements`) for each instrument of `filer`
/// (module doc), and the facts not made into an edge, by why. An anonymous party's tagged share
/// that one other statement of the filing names (the same printed share, the fiscal year when
/// it says one) is that name (`named_by` = [`NAMED_BY`], both statements quoted); several names
/// leave it anonymous with them. A group whose share one statement names as a list of exactly
/// its count of parties is an edge to each, without a weight — the group's share stays whole in
/// `attrs.group`. The filing's own direct claims come first: a name never takes a counterparty
/// and period a direct claim has.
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
    let filing = Filing {
        accession,
        form: field("form").unwrap_or("10-K"),
        filed: crate::time::date_label(filed_on),
        accepted: field("accepted"),
        available_at_ns: field("accepted")
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .and_then(|t| t.timestamp_nanos_opt())
            .unwrap_or_else(|| day_after_ns(filed_on)),
        ingested_at_ns,
    };
    let statements: Vec<&str> = record["customer_statements"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    // Each counterparty's facts of each period and kind, in document order; the groups apart.
    let mut claims: Vec<Claim<'_>> = Vec::new();
    let mut groups: Vec<Claim<'_>> = Vec::new();
    for fact in record["customer_facts"].as_array().into_iter().flatten() {
        let Some(member) = fact["member"].as_str() else {
            *skipped.entry("RECORD").or_default() += 1;
            continue;
        };
        let label = row_label(fact);
        let group = party(member, label) == Party::Group;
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
        if group {
            *skipped.entry("GROUP").or_default() += 1;
        }
        let into = if group { &mut groups } else { &mut claims };
        match into
            .iter_mut()
            .find(|c| c.kind == kind && c.member == member && c.period == period)
        {
            Some(claim) => claim.facts.push(fact),
            None => into.push(Claim {
                kind,
                member,
                period: period.to_owned(),
                facts: vec![fact],
            }),
        }
    }
    // (rank, edge): the filing's direct claims, then those another statement names.
    let mut edges: Vec<(u8, Edge)> = Vec::new();
    for claim in claims {
        let label = claim.facts.iter().copied().find_map(row_label);
        let mut found = party(claim.member, label);
        // The weight: the relation's own benchmark, a fact without other dimensions first.
        let weight_fact = claim
            .facts
            .iter()
            .copied()
            .filter(|f| basis(f["benchmark"].as_str()) == own_basis(claim.kind))
            .min_by_key(|f| f["other"].as_array().map_or(0, Vec::len));
        let weight = weight_fact.and_then(percent);
        if weight_fact.is_some() && weight.is_none() {
            *skipped.entry("NOT_A_NUMBER").or_default() += 1;
        }
        let mut evidence = if label.is_some() {
            "TABLE_ROW"
        } else {
            "MEMBER"
        };
        let mut extra = serde_json::Map::new();
        let mut rank = 0;
        if matches!(found, Party::Anonymous(_))
            && let Some(printed) = weight_fact.and_then(|f| f["text"].as_str())
        {
            match name_one(&statements, printed, &claim.period, registry) {
                Naming::None => {}
                Naming::One(name, sentence) => {
                    found = Party::Named(name);
                    evidence = "NAMING_SENTENCE";
                    rank = 1;
                    extra.insert("named_by".into(), json!(NAMED_BY));
                    extra.insert("naming_quote".into(), json!(sentence));
                }
                Naming::Several(candidates) => {
                    *skipped.entry("NAMING_AMBIGUOUS").or_default() += 1;
                    extra.insert(
                        "naming".into(),
                        json!({"status": "AMBIGUOUS", "candidates": candidates}),
                    );
                }
            }
        }
        edges.push((
            rank,
            Edge {
                kind: claim.kind,
                period: claim.period,
                party: found,
                member: claim.member.to_owned(),
                evidence,
                weight,
                source_kind: claim.facts[0]["type"].as_str().map(str::to_owned),
                locators: claim.facts.iter().copied().map(locator).collect(),
                extra,
            },
        ));
    }
    // A group's share that one statement names as a list of its parties: an edge to each.
    for group in groups {
        let Some(fact) = group
            .facts
            .iter()
            .copied()
            .find(|f| basis(f["benchmark"].as_str()) == own_basis(group.kind))
        else {
            continue;
        };
        let (Some(printed), Some(share)) = (fact["text"].as_str(), percent(fact)) else {
            continue;
        };
        let label = row_label(fact);
        let Some(count) = member_words(group.member)
            .iter()
            .map(String::as_str)
            .chain(label.unwrap_or_default().split_whitespace())
            .find_map(number_word)
        else {
            continue;
        };
        match name_group(&statements, printed, &group.period, count) {
            Ok(None) => {}
            Err(_) => *skipped.entry("GROUP_NAMING_AMBIGUOUS").or_default() += 1,
            Ok(Some((names, sentence))) => {
                for name in names {
                    let mut extra = serde_json::Map::new();
                    extra.insert("named_by".into(), json!(NAMED_BY));
                    extra.insert("naming_quote".into(), json!(sentence));
                    extra.insert(
                        "group".into(),
                        json!({
                            "member": group.member,
                            "count": count,
                            "share": decimal(share.0, share.1),
                            "share_basis": own_basis(group.kind),
                            "quote": fact_words(fact),
                        }),
                    );
                    edges.push((
                        2,
                        Edge {
                            kind: group.kind,
                            period: group.period.clone(),
                            party: Party::Named(name),
                            member: group.member.to_owned(),
                            evidence: "GROUP_NAMING_SENTENCE",
                            weight: None,
                            source_kind: fact["type"].as_str().map(str::to_owned),
                            locators: vec![locator(fact)],
                            extra,
                        },
                    ));
                }
            }
        }
    }
    edges.sort_by_key(|(rank, _)| *rank);
    let mut taken = std::collections::HashSet::new();
    for (_, edge) in edges {
        let facts = edge.locators.len();
        match push_edge(&mut out, &mut taken, filer, registry, &filing, edge) {
            Pushed::Made => {}
            Pushed::Own => *skipped.entry("OWN").or_default() += facts,
            Pushed::Taken => *skipped.entry("TAKEN").or_default() += facts,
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

/// The SEC filers' names as SEC states them: each CIK's latest `sec_filers.v1` read at or before
/// `now_ns` (`stock-filings sec-filings`). The `sec_company_tickers` reference rows carry the CIK
/// alone (`analysis_universe.py` writes `issuer_code` only) — until 2026-10-21 the run read the
/// name from them, found none, and left every 10-K `unmapped`.
fn filer_names(analysis: &Path, now_ns: i64) -> Result<HashMap<i64, String>> {
    let mut latest: HashMap<i64, (i64, String)> = HashMap::new();
    for bucket in 0..crate::sec_filings::BUCKETS {
        for row in crate::sec_filings::read_filers(analysis, bucket)? {
            let Some(name) = row.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) else {
                continue;
            };
            if row.read_at_ns > now_ns {
                continue;
            }
            if latest
                .get(&row.cik)
                .is_none_or(|held| row.read_at_ns > held.0)
            {
                latest.insert(row.cik, (row.read_at_ns, name.to_owned()));
            }
        }
    }
    Ok(latest
        .into_iter()
        .map(|(cik, (_, name))| (cik, name))
        .collect())
}

/// A filer's registry row: (name, CIK, instrument, ticker).
type FilerRow = (String, i64, Option<String>, Option<String>);

/// Each filer's instruments (CIK → symbol-master ids, through `resolve` of each ticker of
/// `ciks`) and the [`Registry`] rows: the filer's SEC name from `names`, or empty when none is held
/// — the filer's 10-Ks still map to its instruments; no counterparty name resolves to it.
fn filer_rows(
    ciks: &BTreeMap<String, i64>,
    names: &HashMap<i64, String>,
    resolve: impl Fn(&str) -> Option<String>,
) -> (BTreeMap<i64, Vec<String>>, Vec<FilerRow>) {
    let mut of_cik: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    let mut rows = Vec::new();
    for (ticker, cik) in ciks {
        let instrument = resolve(ticker);
        if let Some(id) = &instrument {
            of_cik.entry(*cik).or_default().push(id.clone());
        }
        let name = names.get(cik).cloned().unwrap_or_default();
        rows.push((name, *cik, instrument, Some(ticker.clone())));
    }
    (of_cik, rows)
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
    let (of_cik, rows) = filer_rows(
        &crate::statements::us::ciks(analysis, now_ns)?,
        &filer_names(analysis, now_ns)?,
        resolve,
    );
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
