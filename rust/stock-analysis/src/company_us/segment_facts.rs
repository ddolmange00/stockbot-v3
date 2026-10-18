//! `us_research.segment_facts` — the dimensioned revenue, operating-income, backlog and unit
//! figures of the filer's latest 10-K / 10-Q primary documents, each with its source evidence
//! (`xbrl_dimension_evidence.v1`): the Rust port of `stockbot/markets/us/sources/sec_research.py`
//! (`extract_segment_records`, `build_segment_component`) and of
//! `inline_xbrl_numbers.decode_inline_number` (contract map §2.5).
//!
//! * The filings ([`select`] — the document stage's own selection): of the filer's
//!   `sec_filings.v1` rows, the 10-K, 10-K/A, 10-Q and 10-Q/A accepted by the cutoff (a row SEC
//!   stated no acceptance for is left out, as `parse_sec_filings` leaves it out), latest
//!   acceptance first, [`FILING_LIMIT`] of them; a filer whose list was never read by the cutoff is
//!   UNSUPPORTED, a short or stale list read makes the component STALE ([`assemble`]). Each one's
//!   primary document ([`Document`]: the text and the sha256 of the bytes SEC served) comes from
//!   `sec_documents.v1` ([`load`]: [`PrimaryReader`]); a filing whose document is not held is a
//!   failed fetch, as a fetch error was in Python, named with the reader's cause.
//! * A document's records ([`extract`]): its `ix:nonFraction` facts in document order whose
//!   concept names one of [`CONCEPT_WORDS`] and whose context has an explicit member on an axis
//!   naming one of [`AXIS_WORDS`] (every member with an axis and a value), an end date not after
//!   the filing day and a start not after the end; at most [`PER_DOCUMENT`] of them. Each is
//!   OBSERVED with its decoded value and unit, or NOT_READY with the first reason of: the number
//!   ([`decode_inline_number`]), an empty `format`, a repeated context, a typed dimension, a
//!   repeated context field, an instant with a start or end, a structural tag outside its XBRL
//!   namespace, a prefix declared twice, a unit that is not one ISO 4217 currency, `shares` or
//!   `pure`, an entity that is not the filer's CIK. Its QNames resolve with the declarations at
//!   their own elements (`qname_resolution`) only when every one resolves and no prefix is bound
//!   twice.
//! * What the Python constructors refuse fails the document (it is a failure, its records are
//!   dropped): a context ending after the acceptance day, an empty unit measure, explicit members
//!   and their scopes of different counts, a start date shorter than ten characters, a marked
//!   section the parser cannot read ([`crate::ixbrl::html`]).
//! * The component ([`component`]): the records of the documents in filing order, [`TOTAL`] at
//!   most; LIVE (BROKEN when every listed document failed); `coverage` = documents read /
//!   [`FILING_LIMIT`]; `revision` = `sec_segment_v2_` + sha256 of the CIK, the failures, the
//!   documents' sha256, each filing's `accession|accepted_at|url` and each record's sorted JSON.
//! * Intentional divergence from the Python producer (lead decision 2026-10-18): a currency unit
//!   is a measure in [`ISO4217_NAMESPACE`] exactly — the rule the Rust contract validator applies.
//!   The Python `re.fullmatch(r"\{http://www.xbrl.org/2003/iso4217\}[A-Z]{3}", …)` leaves its dots
//!   unescaped, so it also takes `{http://www-xbrl-org/2003/iso4217}JPY`; here that unit is
//!   `UNRESOLVED_OR_COMPOUND_UNIT` (`gen_segment_facts.py` runs the Python with the exact rule and
//!   marks the cases it changes, `ISO4217_EXACT_NAMESPACE`).
//! * Names, concepts, axes, `nil` and transformation prefixes fold as Python folds them
//!   ([`crate::ixbrl::html::casefold`] = `str.casefold`).
//! * Assumptions of the port: the entity identifier's digits ASCII (`str.isdigit` also takes
//!   other scripts' digits); a number of more than 28 significant digits rounded half-even to 28
//!   as Python's default decimal context does.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use chrono::NaiveDate;
use regex::Regex;
use sha2::{Digest, Sha256};

use crate::ixbrl::html::{Raised, casefold};
use crate::ixbrl::inline::{Context, Fact, Scope, scan};
use crate::py_compat::{PyDict, PyValue, is_py_space, isoformat_utc};
use crate::sec_documents::{self, PrimaryReader};
use crate::sec_filings::{self, FilerRow, FilingRow, WindowRead};

use super::research::{Component, labels, metric, record};
use super::{Lakes, Request, compact_sorted, revision};

/// The component.
pub const KEY: &str = "segment_facts";
/// The forms read (the document stage's periodic forms).
pub const FORMS: [&str; 4] = sec_documents::PERIODIC_FORMS;
/// Filings read (`filing_limit`; the document stage keeps as many).
pub const FILING_LIMIT: usize = sec_documents::PERIODIC_DOCUMENTS;
/// The cause of a document the parser or a record constructor refused (the Python exception's
/// class follows).
pub const CAUSE_EXTRACT_PREFIX: &str = "XBRL_EXTRACT_";
/// Records of one document at most (`limit`).
pub const PER_DOCUMENT: usize = 30;
/// Records of the component at most.
pub const TOTAL: usize = 40;
/// `xbrl_dimension.EXTRACTOR_REVISION`.
pub const EXTRACTOR_REVISION: &str = "sec-dimension.v2.units_and_context";
/// A concept is kept when its lower-case name contains one of these.
pub const CONCEPT_WORDS: [&str; 10] = [
    "revenue",
    "sales",
    "operatingincome",
    "backlog",
    "orderbook",
    "remainingperformance",
    "subscriber",
    "activeuser",
    "shipment",
    "installedbase",
];
/// A context is kept when one of its axes, lower case, contains one of these.
pub const AXIS_WORDS: [&str; 5] = ["product", "segment", "geograph", "customer", "businessunit"];
/// The SEC entity scheme.
pub const SEC_CIK_SCHEME: &str = "http://www.sec.gov/CIK";

const OBSERVED_NOTE: &str = "공시 지문·축/구성원·기간·단위 정의를 보존합니다. 지역 매출은 회사 정의이며 환노출·최종 수요·순효과를 단독 확정하지 않습니다.";
const COVERAGE_NOTE: &str = "coverage는 원문 처리 비율; 지원 계정·명시 차원만 문서당 최대30/전체40건이며 전체 기업 노출 커버리지가 아닙니다";
const NONE_NOTE: &str = "최근 공시에서 지원 가능한 dimension 매출/영업이익 자료가 없습니다";

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|e| panic!("segment_facts regex {pattern:?}: {e}"))
}

static DOT_2015: LazyLock<Regex> =
    LazyLock::new(|| re(r"\A[0-9]{1,3}(?:[, \x{a0}]?[0-9]{3})*(?:\.[0-9]+)?\z"));
static COMMA_2015: LazyLock<Regex> =
    LazyLock::new(|| re(r"\A[0-9]{1,3}(?:[. \x{a0}]?[0-9]{3})*(?:,[0-9]+)?\z"));
static DOT_LATER: LazyLock<Regex> = LazyLock::new(|| re(r"\A[0-9, \x{a0}]*(?:\.[0-9 \x{a0}]+)?\z"));
static COMMA_LATER: LazyLock<Regex> =
    LazyLock::new(|| re(r"\A[0-9. \x{a0}]*(?:,[0-9 \x{a0}]+)?\z"));
static PLAIN: LazyLock<Regex> = LazyLock::new(|| re(r"\A[+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)\z"));
static SCALE: LazyLock<Regex> = LazyLock::new(|| re(r"\A[+-]?[0-9]{1,4}\z"));
/// The ISO 4217 namespace, exactly (module doc: the intentional divergence).
pub const ISO4217_NAMESPACE: &str = "{http://www.xbrl.org/2003/iso4217}";

// ── inputs ──────────────────────────────────────────────────────────────────────────────────

/// One periodic filing (the Python `SecFiling` fields the component reads).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filing {
    /// `accession_number` (`0000320193-25-000079`).
    pub accession: String,
    /// `form` (`10-Q`).
    pub form: String,
    /// `filed_date` (`YYYY-MM-DD`).
    pub filed_date: String,
    /// `accepted_at`: Python `isoformat()` of the UTC acceptance.
    pub accepted_at: String,
    /// `archive_url` (`https://www.sec.gov/Archives/edgar/data/<cik>/<accession digits>/<doc>`).
    pub archive_url: String,
}

/// A primary document as the reader holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    /// The bytes decoded as UTF-8, an invalid sequence U+FFFD (`decode("utf-8", "replace")`).
    pub text: String,
    /// sha256 (lower-case hex) of the bytes as SEC served them.
    pub sha256: String,
}

impl Document {
    /// The document of `bytes`.
    pub fn from_bytes(bytes: &[u8]) -> Document {
        Document {
            text: String::from_utf8_lossy(bytes).into_owned(),
            sha256: hex::encode(Sha256::digest(bytes)),
        }
    }
}

/// One record made: its id, its `UsResearchRecord.to_dict()`, and whether it is NOT_READY.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// `record_id`.
    pub record_id: String,
    /// The record.
    pub record: PyValue,
    /// Its evidence is NOT_READY.
    pub not_ready: bool,
}

/// The filings of `cik` the component reads at `cutoff_ns` (module doc), from `rows` (a
/// `sec_filings.v1` bucket; other filers' rows are skipped): the document stage's own selection
/// ([`crate::sec_documents::latest`] of the periodic forms — equal acceptances, the later
/// accession first), so the component asks for exactly the files `stock-filings sec-documents`
/// keeps.
pub fn select(rows: &[FilingRow], cik: i64, cutoff_ns: i64) -> Vec<Filing> {
    sec_documents::latest(rows, cik, &FORMS, cutoff_ns, FILING_LIMIT)
        .into_iter()
        .filter_map(filing_of)
        .collect()
}

/// The [`Filing`] of a listed row (`parse_sec_filings`' fields); `None` without an acceptance or
/// a primary document (never selected).
fn filing_of(row: &FilingRow) -> Option<Filing> {
    let accepted = row.accepted_at_ns?;
    let document = sec_documents::primary_name(row.primary_document.as_deref()?);
    (!document.is_empty()).then(|| Filing {
        accession: row.accession.clone(),
        form: row.form.clone(),
        filed_date: crate::time::date_label(row.filing_date),
        accepted_at: isoformat_utc(accepted),
        archive_url: sec_documents::archive_url(row.cik, &row.accession, document),
    })
}

// ── Python helpers ──────────────────────────────────────────────────────────────────────────

/// `date.fromisoformat(text)` (CPython 3.12's C parser): `YYYY-MM-DD`, `YYYYMMDD`, `YYYY-Www[-D]`,
/// `YYYYWww[D]` of 7, 8 or 10 bytes; like the C parser it does not look past the fields it reads
/// (`20250927xy` is 2025-09-27).
pub fn fromisoformat_date(text: &str) -> Option<NaiveDate> {
    let b = text.as_bytes();
    let len = b.len();
    if !matches!(len, 7 | 8 | 10) {
        return None;
    }
    let digits = |at: usize, n: usize| -> Option<u32> {
        let part = b.get(at..at + n)?;
        part.iter()
            .all(u8::is_ascii_digit)
            .then(|| part.iter().fold(0, |v, d| v * 10 + u32::from(d - b'0')))
    };
    let year = i32::try_from(digits(0, 4)?).ok()?;
    let sep = b[4] == b'-';
    let mut p = if sep { 5 } else { 4 };
    let date = if b.get(p) == Some(&b'W') {
        p += 1;
        let week = digits(p, 2)?;
        p += 2;
        let day = if p < len {
            if sep {
                if b[p] != b'-' {
                    return None;
                }
                p += 1;
            }
            digits(p, 1)?
        } else {
            1
        };
        let weekday = match day {
            1 => chrono::Weekday::Mon,
            2 => chrono::Weekday::Tue,
            3 => chrono::Weekday::Wed,
            4 => chrono::Weekday::Thu,
            5 => chrono::Weekday::Fri,
            6 => chrono::Weekday::Sat,
            7 => chrono::Weekday::Sun,
            _ => return None,
        };
        NaiveDate::from_isoywd_opt(year, week, weekday)?
    } else {
        let month = digits(p, 2)?;
        p += 2;
        if sep {
            if b.get(p) != Some(&b'-') {
                return None;
            }
            p += 1;
        }
        let day = digits(p, 2)?;
        NaiveDate::from_ymd_opt(year, month, day)?
    };
    (1..=9999)
        .contains(&chrono::Datelike::year(&date))
        .then_some(date)
}

/// `expanded_name(name, bindings)`: `{uri}local` of a `prefix:local` QName whose prefix `uri_of`
/// binds to a URI without braces or whitespace.
fn expanded_name<'a>(name: &str, uri_of: impl Fn(&str) -> Option<&'a str>) -> Option<String> {
    let lexical = |part: &str| {
        let mut chars = part.chars();
        chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    };
    let (prefix, local) = name.split_once(':')?;
    if !lexical(prefix) || !lexical(local) {
        return None;
    }
    let uri = uri_of(prefix)?;
    if uri.is_empty()
        || uri
            .chars()
            .any(|c| matches!(c, '{' | '}') || is_py_space(c))
    {
        return None;
    }
    Some(format!("{{{uri}}}{local}"))
}

/// The transformation a registry `namespace` names `local`: dot (`true`) or comma decimal.
fn transform(namespace: &str, local: &str) -> Option<bool> {
    match namespace {
        "http://www.xbrl.org/inlineXBRL/transformation/2015-02-26" => match local {
            "numdotdecimal" => Some(true),
            "numcommadecimal" => Some(false),
            _ => None,
        },
        "http://www.xbrl.org/inlineXBRL/transformation/2020-02-12"
        | "http://www.xbrl.org/inlineXBRL/transformation/2022-02-16" => match local {
            "num-dot-decimal" => Some(true),
            "num-comma-decimal" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// `digits` × 10^`exponent` under Python's default decimal context: more than 28 significant
/// digits rounded half-even to 28. `digits` has no leading zero.
fn round_to_context(digits: &str, exponent: i64) -> (String, i64) {
    const PRECISION: usize = 28;
    if digits.len() <= PRECISION {
        return (digits.to_string(), exponent);
    }
    let dropped = digits.len() - PRECISION;
    let (keep, rest) = digits.split_at(PRECISION);
    let first = rest.as_bytes()[0];
    let beyond = rest.as_bytes()[1..].iter().any(|b| *b != b'0');
    let odd = (keep.as_bytes()[PRECISION - 1] - b'0') % 2 == 1;
    let mut out: Vec<u8> = keep.as_bytes().to_vec();
    if first > b'5' || (first == b'5' && (beyond || odd)) {
        let mut i = out.len();
        loop {
            if i == 0 {
                out.insert(0, b'1');
                break;
            }
            i -= 1;
            if out[i] == b'9' {
                out[i] = b'0';
            } else {
                out[i] += 1;
                break;
            }
        }
    }
    (
        String::from_utf8(out).unwrap_or_default(),
        exponent + i64::try_from(dropped).unwrap_or(i64::MAX),
    )
}

/// `decode_inline_number(raw, scale=, sign=, format_name=, namespaces=, nil=)`: the fact's value,
/// or why it has none (a reason code).
pub fn decode_inline_number(
    raw: &str,
    scale: &str,
    sign: &str,
    format_name: &str,
    namespaces: &HashMap<String, String>,
    nil: bool,
) -> (Option<f64>, Option<&'static str>) {
    if nil {
        return (None, Some("NIL_FACT"));
    }
    // `re.sub(r"[\t\r\n ]+", " ", raw).strip(" ")`
    let mut text = String::with_capacity(raw.len());
    let mut run = false;
    for c in raw.chars() {
        if matches!(c, '\t' | '\r' | '\n' | ' ') {
            if !run {
                text.push(' ');
            }
            run = true;
        } else {
            text.push(c);
            run = false;
        }
    }
    let mut text = text.trim_matches(' ').to_string();
    if !format_name.is_empty() {
        let mode = format_name.split_once(':').and_then(|(prefix, local)| {
            let namespace = namespaces.get(&casefold(prefix)).map_or("", String::as_str);
            transform(namespace, local).map(|dot| (dot, namespace.ends_with("/2015-02-26")))
        });
        let Some((dot, v2015)) = mode else {
            return (None, Some("UNSUPPORTED_TRANSFORMATION"));
        };
        let pattern = match (v2015, dot) {
            (true, true) => &*DOT_2015,
            (true, false) => &*COMMA_2015,
            (false, true) => &*DOT_LATER,
            (false, false) => &*COMMA_LATER,
        };
        if !pattern.is_match(&text) || !text.bytes().any(|b| b.is_ascii_digit()) {
            return (None, Some("INVALID_TRANSFORMED_NUMBER"));
        }
        text = text.replace([' ', '\u{a0}'], "");
        text = if dot {
            text.replace(',', "")
        } else {
            text.replace('.', "").replace(',', ".")
        };
    } else if !PLAIN.is_match(&text) {
        return (None, Some("INVALID_DECIMAL_WITHOUT_TRANSFORMATION"));
    }
    if !SCALE.is_match(scale) || !matches!(sign, "" | "-") {
        return (None, Some("INVALID_SCALE_OR_SIGN"));
    }
    let Ok(scale) = scale.parse::<i64>() else {
        return (None, Some("INVALID_SCALE_OR_SIGN"));
    };
    // `Decimal(text).scaleb(int(scale))`, then `float(-number if sign == "-" else number)`.
    let (negative, body) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text.as_str()),
    };
    let (whole, fraction) = body.split_once('.').unwrap_or((body, ""));
    let digits = format!("{whole}{fraction}");
    let significant = digits.trim_start_matches('0');
    let nonzero = !significant.is_empty();
    let exponent = scale - i64::try_from(fraction.len()).unwrap_or(i64::MAX);
    let magnitude = if nonzero {
        let (coefficient, exponent) = round_to_context(significant, exponent);
        format!("{coefficient}e{exponent}")
            .parse::<f64>()
            .unwrap_or(f64::INFINITY)
    } else {
        0.0
    };
    // `-Decimal(0)` is `Decimal(0)` under ROUND_HALF_EVEN; `Decimal("-0")` stays negative.
    let value = match (sign == "-", nonzero, negative) {
        (true, false, _) => 0.0,
        (true, true, true) | (false, _, false) => magnitude,
        (true, true, false) | (false, _, true) => -magnitude,
    };
    if !value.is_finite() || (value == 0.0 && nonzero) {
        return (None, Some("NONFINITE_OR_UNDERFLOW_NUMBER"));
    }
    (Some(value), None)
}

/// The unit a measure names (`USD`, `shares`, `pure`), when it is one the evidence takes.
fn resolved_unit(measure: &str) -> Option<String> {
    // The validator's `supported_unit` (`score_formulas::contract::us_research`).
    let currency = measure
        .strip_prefix(ISO4217_NAMESPACE)
        .is_some_and(|code| code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase()));
    let supported = currency
        || matches!(
            measure,
            "{http://www.xbrl.org/2003/instance}shares" | "{http://www.xbrl.org/2003/instance}pure"
        );
    supported.then(|| measure.rsplit('}').next().unwrap_or("").to_string())
}

/// The same non-negative integer (`int(a) == int(b)` of ASCII digit texts).
fn same_number(a: &str, b: &str) -> bool {
    let a = a.trim_start_matches('0');
    let b = b.trim_start_matches('0');
    a == b
}

/// The CIK of an archive URL (`/Archives/edgar/data/<digits>/`).
fn archive_cik(url: &str) -> Option<&str> {
    let at = url.find("/Archives/edgar/data/")? + "/Archives/edgar/data/".len();
    let rest = &url[at..];
    let end = rest.find(|c: char| !c.is_ascii_digit())?;
    (end > 0 && rest[end..].starts_with('/')).then(|| &rest[..end])
}

fn value_error(why: &str) -> Raised {
    Raised::new("ValueError", why)
}

fn text_or_null(value: Option<&str>) -> PyValue {
    value.map_or(PyValue::Null, PyValue::from)
}

// ── the records ─────────────────────────────────────────────────────────────────────────────

/// The records of one document (`extract_segment_records(document, filing)`, module doc).
///
/// # Errors
///
/// What the Python parser or the record constructors raise on it (module doc): the document is
/// a failure.
pub fn extract(document: &Document, filing: &Filing) -> std::result::Result<Vec<Row>, Raised> {
    let scan = scan(&document.text)?;
    let mut facts: Vec<&Fact> = scan.facts.iter().collect();
    facts.sort_by_key(|fact| (fact.line, fact.column));
    let filed = fromisoformat_date(&filing.filed_date);
    let accepted_day =
        chrono::DateTime::parse_from_rfc3339(&filing.accepted_at.replace('Z', "+00:00"))
            .ok()
            .map(|at| at.date_naive());
    let cik = archive_cik(&filing.archive_url);
    let empty = Context::default();
    let mut rows: Vec<Row> = Vec::new();
    for fact in facts {
        let concept = fact.attr("name").unwrap_or("");
        let lowered = casefold(concept);
        if !CONCEPT_WORDS.iter().any(|word| lowered.contains(word)) {
            continue;
        }
        let context_ref = fact.attr("contextref").unwrap_or("");
        let context = scan.contexts.get(context_ref).unwrap_or(&empty);
        let axes: Vec<&str> = context
            .axes
            .iter()
            .map(String::as_str)
            .filter(|axis| !axis.is_empty())
            .collect();
        let on_axis = axes.iter().any(|axis| {
            let axis = casefold(axis);
            AXIS_WORDS.iter().any(|word| axis.contains(word))
        });
        if !on_axis {
            continue;
        }
        let axis = axes.join(", ");
        let dimensions = &context.pairs;
        if dimensions.is_empty()
            || dimensions
                .iter()
                .any(|(axis, member)| axis.is_empty() || member.is_empty())
        {
            continue;
        }
        // `context.get("enddate") or context.get("instant")`; `str(context.get("startdate") or "")`.
        let Some(end) = context
            .enddate
            .as_deref()
            .filter(|end| !end.is_empty())
            .or(context.instant.as_deref())
        else {
            continue;
        };
        let start = context.startdate.as_deref().unwrap_or("");
        let (Some(end_date), Some(filed)) = (fromisoformat_date(end), filed) else {
            continue;
        };
        if end_date > filed {
            continue;
        }
        if !start.is_empty() && fromisoformat_date(start).is_none_or(|s| s > end_date) {
            continue;
        }
        let nil = fact.attrs.iter().any(|(key, item)| {
            key.ends_with(":nil") && matches!(casefold(item).as_str(), "true" | "1")
        });
        let format = fact.attr("format");
        let (value, decoded_reason) = decode_inline_number(
            &fact.text,
            fact.attr("scale").unwrap_or("0"),
            fact.attr("sign").unwrap_or(""),
            format.unwrap_or(""),
            &scan.namespaces,
            nil,
        );
        let unit_ref = fact.attr("unitref");
        let unit = unit_ref.and_then(|id| scan.units.get(id));
        let measures: Vec<String> = unit.map(|u| u.measures.clone()).unwrap_or_default();
        let resolved = match unit {
            Some(u) if measures.len() == 1 && !u.divided && !u.duplicate => {
                resolved_unit(&measures[0])
            }
            _ => None,
        };
        let filled = |field: &Option<String>| field.as_deref().is_some_and(|v| !v.is_empty());
        let mixed =
            filled(&context.instant) && (filled(&context.startdate) || filled(&context.enddate));
        let entity = context.identifier.as_deref().unwrap_or("");
        let entity_ok = cik.is_some_and(|cik| {
            !entity.is_empty()
                && entity.bytes().all(|b| b.is_ascii_digit())
                && context.entity_scheme.as_deref() == Some(SEC_CIK_SCHEME)
                && same_number(entity, cik)
        });
        let reason: Option<&'static str> = decoded_reason
            .or((format == Some("")).then_some("INVALID_EMPTY_TRANSFORMATION_ATTRIBUTE"))
            .or(context.duplicate.then_some("DUPLICATE_CONTEXT"))
            .or(context
                .unsupported_typed_dimension
                .then_some("UNSUPPORTED_TYPED_DIMENSION"))
            .or(context
                .duplicate_fields
                .then_some("DUPLICATE_CONTEXT_FIELDS"))
            .or(mixed.then_some("MIXED_PERIOD_CONTEXT"))
            .or(scan
                .invalid_structural_namespace
                .then_some("UNVERIFIED_XBRL_TAG_NAMESPACE"))
            .or((!scan.ambiguous_namespaces.is_empty()).then_some("AMBIGUOUS_NAMESPACE_BINDING"))
            .or(resolved.is_none().then_some("UNRESOLVED_OR_COMPOUND_UNIT"))
            .or((!entity_ok).then_some("CONTEXT_ENTITY_NOT_VERIFIED"));
        // The QNames, each with the declarations at its own element.
        if dimensions.len() != context.qname_bindings.len() {
            return Err(value_error(
                if dimensions.len() > context.qname_bindings.len() {
                    "zip() argument 2 is shorter than argument 1"
                } else {
                    "zip() argument 2 is longer than argument 1"
                },
            ));
        }
        let mut names: Vec<(&str, &Scope)> = vec![(concept, &fact.scope)];
        for ((axis, member), scope) in dimensions.iter().zip(&context.qname_bindings) {
            names.push((axis.as_str(), scope));
            names.push((member.as_str(), scope));
        }
        let mut bindings: BTreeMap<String, String> = BTreeMap::new();
        let mut qname_ok = scan.ambiguous_namespaces.is_empty();
        for (name, scope) in names {
            if expanded_name(name, |p| scope.get(p).map(String::as_str)).is_none() {
                qname_ok = false;
                continue;
            }
            let prefix = name.split(':').next().unwrap_or("");
            let uri = scope.get(prefix).cloned().unwrap_or_default();
            if bindings.get(prefix).is_some_and(|held| *held != uri) {
                qname_ok = false;
            }
            bindings.insert(prefix.to_string(), uri);
        }
        // `XbrlDimensionEvidence.__post_init__` and `UsResearchRecord.__post_init__`.
        if accepted_day.is_none_or(|day| end_date > day) {
            return Err(value_error(
                "XBRL reporting period requires matching context dates",
            ));
        }
        if measures.iter().any(String::is_empty) {
            return Err(value_error("XBRL unit measures require a tuple of text"));
        }
        let start_chars = start.chars().count();
        if !start.is_empty() && start_chars < 10 {
            // `UsResearchRecord.__post_init__`: its `period_start` metric is the first ten
            // characters, so a shorter start never matches the evidence's.
            return Err(Raised::new(
                "UsResearchContractError",
                "XBRL reporting period must match its source context",
            ));
        }
        let locator = fact.locator();
        let mut evidence = PyDict::new();
        evidence.set("schema", "xbrl_dimension_evidence.v1");
        evidence.set("extractor_revision", EXTRACTOR_REVISION);
        evidence.set("publication_clock_basis", "SEC_ACCEPTANCE_METADATA_ONLY");
        evidence.set("document_capture_status", "NOT_PROVIDED_BY_BYTES_LOADER");
        evidence.set("document_sha256", document.sha256.as_str());
        evidence.set("accession_number", filing.accession.as_str());
        evidence.set("accepted_at", filing.accepted_at.as_str());
        evidence.set("context_id", context_ref);
        evidence.set(
            "period_start",
            text_or_null((!start.is_empty()).then_some(start)),
        );
        evidence.set("period_end", end);
        evidence.set(
            "period_kind",
            if start.is_empty() {
                "INSTANT"
            } else {
                "DURATION"
            },
        );
        evidence.set(
            "entity_identifier",
            text_or_null(context.identifier.as_deref()),
        );
        evidence.set(
            "entity_scheme",
            text_or_null(context.entity_scheme.as_deref()),
        );
        evidence.set(
            "fact_id",
            text_or_null(fact.attr("id").filter(|id| !id.is_empty())),
        );
        evidence.set("locator", locator.as_str());
        evidence.set("concept", concept);
        evidence.set(
            "dimensions",
            dimension_list(dimensions, |name| Some(name.to_string())),
        );
        evidence.set("unit_ref", text_or_null(unit_ref));
        evidence.set("unit_measures", PyValue::str_list(&measures));
        evidence.set("raw_text", fact.text.as_str());
        evidence.set("scale", fact.attr("scale").unwrap_or("0"));
        evidence.set("sign", fact.attr("sign").unwrap_or(""));
        evidence.set("format", text_or_null(format));
        evidence.set("decimals", text_or_null(fact.attr("decimals")));
        evidence.set(
            "value_status",
            if reason.is_some() {
                "NOT_READY"
            } else {
                "OBSERVED"
            },
        );
        evidence.set("exclusion_reason", text_or_null(reason));
        evidence.set("decoded_value", value.map_or(PyValue::Null, PyValue::Float));
        if qname_ok {
            let mut resolution = PyDict::new();
            resolution.set("schema", "xbrl_source_qnames.v1");
            resolution.set("basis", "ELEMENT_NAMESPACE_DECLARATIONS");
            let mut declared = PyDict::new();
            for (prefix, uri) in &bindings {
                declared.set(prefix.as_str(), uri.as_str());
            }
            resolution.set("bindings", PyValue::Dict(declared));
            let concept_uri = expanded_name(concept, |p| bindings.get(p).map(String::as_str));
            resolution.set("concept", text_or_null(concept_uri.as_deref()));
            resolution.set(
                "dimensions",
                dimension_list(dimensions, |name| {
                    expanded_name(name, |p| bindings.get(p).map(String::as_str))
                }),
            );
            evidence.set("qname_resolution", PyValue::Dict(resolution));
        }
        let key_text = format!("{}|{locator}|{context_ref}|{concept}", document.sha256);
        let digest = hex::encode(Sha256::digest(key_text.as_bytes()));
        let record_id = format!("segment:{}:{}", filing.accession, &digest[..24]);
        let title = dimensions
            .iter()
            .map(|(_, member)| member.as_str())
            .collect::<Vec<_>>()
            .join(" / ");
        let mut metrics = vec![
            metric("concept", "XBRL 계정", PyValue::from(concept), None),
            metric("axis", "구분 축", PyValue::from(axis.as_str()), None),
        ];
        if start_chars >= 10 {
            let head: String = start.chars().take(10).collect();
            metrics.push(metric(
                "period_start",
                "기간 시작",
                PyValue::from(head),
                None,
            ));
        }
        if let Some(value) = value {
            let (key, label) = if reason.is_none() {
                ("value", "보고 값")
            } else {
                ("decoded_unusable_number", "해독한 숫자 — 비교 부적격")
            };
            metrics.push(metric(
                key,
                label,
                PyValue::Float(value),
                resolved.as_deref(),
            ));
        }
        metrics.push(metric(
            "form",
            "양식",
            PyValue::from(filing.form.as_str()),
            None,
        ));
        let note = match reason {
            None => OBSERVED_NOTE.to_string(),
            Some(reason) => format!("숫자 비교 제외: {reason}; 원문 표기와 근거는 보존합니다."),
        };
        let mut made = record(
            &record_id,
            "XBRL_DIMENSION_FACT",
            &title,
            end,
            &filing.archive_url,
            metrics,
            Some(note.as_str()),
        );
        if let PyValue::Dict(dict) = &mut made {
            dict.set("xbrl_evidence", PyValue::Dict(evidence));
        }
        rows.push(Row {
            record_id,
            record: made,
            not_ready: reason.is_some(),
        });
        if rows.len() >= PER_DOCUMENT {
            break;
        }
    }
    Ok(rows)
}

/// `[{"axis": …, "member": …}]` of `pairs`, each name through `name_of`.
fn dimension_list(pairs: &[(String, String)], name_of: impl Fn(&str) -> Option<String>) -> PyValue {
    PyValue::List(
        pairs
            .iter()
            .map(|(axis, member)| {
                let mut row = PyDict::new();
                row.set(
                    "axis",
                    name_of(axis.as_str()).map_or(PyValue::Null, PyValue::from),
                );
                row.set(
                    "member",
                    name_of(member.as_str()).map_or(PyValue::Null, PyValue::from),
                );
                PyValue::Dict(row)
            })
            .collect(),
    )
}

// ── the component ───────────────────────────────────────────────────────────────────────────

/// The component of `cik` at `pit_cutoff` from its filings, each with its document or why the
/// reader does not hold it (`build_segment_component`, module doc). Documents are read one at a
/// time.
///
/// The failure line names each failed document's cause — `원문 수집/해석 실패 1/4건
/// (0000320193-25-000079 SEC_DOCUMENT_TOO_LARGE)`: the reader's cause, or
/// [`CAUSE_EXTRACT_PREFIX`] + the Python exception class of a document the parser or a record
/// constructor refused. The Python line stops at `건` (its fetch errors were swallowed) — the
/// second intentional divergence (`gen_segment_facts.py` marks it `FAILURE_CAUSES`).
pub fn component<I>(cik: i64, pit_cutoff: &str, read: I) -> Component
where
    I: IntoIterator<Item = (Filing, std::result::Result<Document, String>)>,
{
    let mut filings: Vec<Filing> = Vec::new();
    let mut hashes: Vec<String> = Vec::new();
    let mut rows: Vec<Row> = Vec::new();
    let mut causes: Vec<String> = Vec::new();
    let mut fetched = 0_usize;
    let mut failures = 0_usize;
    for (filing, document) in read {
        match document {
            Err(cause) => {
                failures += 1;
                causes.push(format!("{} {cause}", filing.accession));
            }
            Ok(document) => {
                hashes.push(document.sha256.clone());
                match extract(&document, &filing) {
                    Ok(found) => {
                        rows.extend(found);
                        fetched += 1;
                    }
                    Err(raised) => {
                        failures += 1;
                        causes.push(format!(
                            "{} {CAUSE_EXTRACT_PREFIX}{}",
                            filing.accession, raised.class
                        ));
                    }
                }
            }
        }
        filings.push(filing);
    }
    rows.truncate(TOTAL);
    let mut parts: Vec<String> = vec![cik.to_string(), failures.to_string()];
    parts.extend(hashes);
    parts.extend(
        filings
            .iter()
            .map(|f| format!("{}|{}|{}", f.accession, f.accepted_at, f.archive_url)),
    );
    parts.extend(rows.iter().map(|row| compact_sorted(&row.record)));
    let revision_text = revision("sec_segment_v2_", &parts.join("|"));
    let unavailable = rows.iter().filter(|row| row.not_ready).count();
    let mut issues: Vec<String> = Vec::new();
    if failures > 0 {
        issues.push(format!(
            "원문 수집/해석 실패 {failures}/{}건 ({})",
            filings.len(),
            causes.join(", ")
        ));
    }
    if unavailable > 0 {
        issues.push(format!(
            "단위/숫자/문맥 비교 부적격 {unavailable}/{}건 — 원문·이유 보존",
            rows.len()
        ));
    }
    if rows.is_empty() {
        issues.push(NONE_NOTE.to_string());
    }
    issues.push(COVERAGE_NOTE.to_string());
    let broken = !filings.is_empty() && failures == filings.len();
    let (label, source, cadence) = labels(KEY);
    Component {
        key: KEY,
        label: label.to_string(),
        source: source.to_string(),
        cadence: cadence.to_string(),
        health: if broken { "BROKEN" } else { "LIVE" },
        as_of: (!broken).then(|| pit_cutoff.to_string()),
        revision: Some(revision_text),
        record_ids: rows.iter().map(|row| row.record_id.clone()).collect(),
        records: rows.into_iter().map(|row| row.record).collect(),
        blank_reason: Some(issues.join(" · ")),
        coverage: Some((fetched as f64 / FILING_LIMIT as f64).min(1.0)),
        stopped_sources: Vec::new(),
    }
}

/// The component of filer `cik` at `cutoff_ns` (`pit_cutoff` its text) from its bucket's
/// `sec_filings.v1` and `sec_filers.v1` rows, `read_document` answering each selected filing
/// (`Err` = its cause):
///
/// * the filer's list never read by the cutoff (`SEC_FILER_NOT_READ`) — what was filed is unknown,
///   not "nothing": UNSUPPORTED with that cause, no document asked for;
/// * a list read that does not reach back over the four filings' window or is older than eight
///   days before the cutoff (`SEC_LIST_WINDOW_SHORT`, `SEC_FILER_READ_STALE` —
///   [`sec_documents::list_read`]): a later periodic report may be missing, so a LIVE component is
///   STALE with the cause first in its `blank_reason`;
/// * otherwise [`component`] of [`select`].
pub fn assemble<F>(
    cik: i64,
    cutoff_ns: i64,
    pit_cutoff: &str,
    rows: &[FilingRow],
    filers: &[FilerRow],
    mut read_document: F,
) -> Component
where
    F: FnMut(i64, &Filing) -> std::result::Result<Document, String>,
{
    let chosen = sec_documents::latest(rows, cik, &FORMS, cutoff_ns, FILING_LIMIT);
    let list = sec_documents::list_read(filers, cik, &chosen, FILING_LIMIT, cutoff_ns);
    if list == WindowRead::NotRead {
        return Component::unavailable(
            KEY,
            &format!(
                "SEC 공시 목록이 {pit_cutoff} 시점까지 수집되지 않음 ({} — stock-filings sec-filings)",
                sec_filings::CAUSE_NOT_READ
            ),
            false,
        );
    }
    let filings: Vec<Filing> = chosen.into_iter().filter_map(filing_of).collect();
    let mut built = component(
        cik,
        pit_cutoff,
        filings.into_iter().map(|filing| {
            let document = read_document(cik, &filing);
            (filing, document)
        }),
    );
    if let Some(cause) = list.cause()
        && built.health == "LIVE"
    {
        built.health = "STALE";
        built.blank_reason = Some(format!(
            "SEC 공시 목록 {cause} — 더 최근 정기보고서가 빠졌을 수 있음 · {}",
            built.blank_reason.unwrap_or_default()
        ));
    }
    built
}

/// `reader`'s answer for `filing` of `cik`: the primary document, or the cause the reader kept
/// ([`PrimaryReader::missing`] — `SEC_DOCUMENT_TOO_LARGE`, `SEC_DOCUMENT_HTTP_<n>`,
/// `SEC_DOCUMENT_NOT_FETCHED` …).
pub fn read_primary(
    reader: &mut PrimaryReader<'_>,
    cik: i64,
    filing: &Filing,
) -> std::result::Result<Document, String> {
    reader.segment_document(cik, filing).ok_or_else(|| {
        reader
            .missing
            .last()
            .filter(|missed| missed.accession == filing.accession)
            .map_or_else(
                || sec_documents::CAUSE_NOT_FETCHED.to_string(),
                |missed| missed.cause.clone(),
            )
    })
}

/// The component of `request` with `read_document` the primary-document reader (module doc,
/// [`assemble`]). The filer is the ticker's CIK (`statements::us::ciks`, as the business section
/// reads it).
pub fn load_with<F>(lakes: Lakes<'_>, request: &Request, read_document: F) -> Component
where
    F: FnMut(i64, &Filing) -> std::result::Result<Document, String>,
{
    let failed =
        || Component::unavailable(KEY, "segment_facts provider failed (LakeReadError)", true);
    let Ok(ciks) = crate::statements::us::ciks(lakes.analysis, request.cutoff_ns) else {
        return failed();
    };
    let Some(cik) = ciks.get(&request.symbol).copied() else {
        return Component::unavailable(
            KEY,
            &format!("SEC 티커→CIK 맵에 {} 없음.", request.symbol),
            false,
        );
    };
    let bucket = sec_filings::bucket_of(cik);
    let (Ok(rows), Ok(filers)) = (
        sec_filings::read_filings(lakes.analysis, bucket),
        sec_filings::read_filers(lakes.analysis, bucket),
    ) else {
        return failed();
    };
    assemble(
        cik,
        request.cutoff_ns,
        &request.pit_cutoff,
        &rows,
        &filers,
        read_document,
    )
}

/// The component the analysis assembles: [`load_with`] the `sec_documents.v1` primaries of the
/// analysis lake ([`PrimaryReader`], each filer's year partitions and fetcher record read once).
pub fn load(lakes: Lakes<'_>, request: &Request) -> Component {
    let mut reader = PrimaryReader::new(lakes.analysis);
    load_with(lakes, request, |cik, filing| {
        read_primary(&mut reader, cik, filing)
    })
}

#[cfg(test)]
mod tests;
