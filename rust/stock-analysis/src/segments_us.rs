//! US segment figures from the 10-K's inline XBRL (RPT-N8): `segments.v1` rows of `source_id`
//! [`SOURCE_ID`], basis `XBRL_DIMENSION`, availability `EXACT` (the filing's acceptance).
//!
//! * The fetcher (`stock-filings sec-10k`) downloads the 10-K's primary document for its Item 1A
//!   anyway; [`ixbrl_facts`] keeps, beside it, every `ix:nonFraction` of [`METRICS`] whose
//!   context names one of [`AXES`] — the business segment, the product or service, the
//!   geography — and at most `srt:ConsolidationItemsAxis` = `OperatingSegmentsMember` (`srt:` or
//!   `us-gaap:`; a reconciling or elimination column is not a segment's). Apple's FY2025 10-K: 15 segment
//!   revenues and 15 segment operating incomes (5 segments × 3 years), 18 product revenues.
//! * A fact's value is exact: the printed digits × 10^`scale`, negative with `sign="-"`; a
//!   `fixed-zero` dash is 0. Its period is its context's (a duration of about a year is `FY`, of
//!   a half `H`, of a quarter `Q`; an instant is the fiscal year's, its start its end). The
//!   currency is the unit's `iso4217` measure.
//! * The member's name: its local name without `Member` / `SegmentMember`, its words split at a
//!   lower-to-upper case change (`RestOfAsiaPacificSegmentMember` → `Rest Of Asia Pacific`,
//!   `IPhoneMember` → `IPhone`).
//! * Each instrument of the filer (two share classes are one filer) carries the figures; a
//!   restatement in a later 10-K of the same period is the figure's next revision
//!   ([`crate::segments_lake`]).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::error::{Result, invalid};
use crate::ownership::day_after_ns;
use crate::segments_kr::printed;
use crate::segments_lake::{FigureWrite, SegmentDraft};

/// The `segments.v1` source.
pub const SOURCE_ID: &str = "sec_xbrl_segments";

/// The rules' revision.
pub const PARSER_REVISION: &str = "sec-xbrl-segments.2026-10-15.1";

/// The commit's writer.
pub const WRITER_ID: &str = "stock_analysis_segments_us";

/// The concepts kept.
pub const METRICS: [&str; 10] = [
    "us-gaap:Revenues",
    "us-gaap:RevenueFromContractWithCustomerExcludingAssessedTax",
    "us-gaap:OperatingIncomeLoss",
    "us-gaap:GrossProfit",
    "us-gaap:CostOfGoodsAndServicesSold",
    "us-gaap:CostOfRevenue",
    "us-gaap:DepreciationDepletionAndAmortization",
    "us-gaap:NetIncomeLoss",
    "us-gaap:Assets",
    "us-gaap:SegmentExpenses",
];

/// The axes kept, one a fact.
pub const AXES: [&str; 3] = [
    "us-gaap:StatementBusinessSegmentsAxis",
    "srt:ProductOrServiceAxis",
    "srt:StatementGeographicalAxis",
];

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|e| panic!("segments_us regex {pattern:?}: {e}"))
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

/// The value of attribute `name` (any case) in `attrs`, double-quoted.
fn attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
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

/// The segment facts of a 10-K's inline XBRL (module doc), each as the fetcher keeps it:
/// `concept`, `context`, `axis`, `member`, `consolidation` (the consolidation-items member, if
/// any), `start` / `end` or `instant`, `measure`, `text`, `scale`, `sign`, `decimals`, `format`.
pub fn ixbrl_facts(document: &str) -> Vec<Value> {
    // The contexts that qualify: (axis, member, consolidation, start, end, instant).
    type Context = (
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let mut contexts: HashMap<String, Context> = HashMap::new();
    for caps in CONTEXT.captures_iter(document) {
        let body = &caps[2];
        if TYPED.is_match(body) {
            continue;
        }
        let mut axis = None;
        let mut consolidation = None;
        let mut other = false;
        for member in MEMBER.captures_iter(body) {
            let (dimension, value) = (member[1].to_owned(), member[2].to_owned());
            if AXES.contains(&dimension.as_str()) && axis.is_none() {
                axis = Some((dimension, value));
            } else if dimension == "srt:ConsolidationItemsAxis"
                && matches!(
                    value.as_str(),
                    "srt:OperatingSegmentsMember" | "us-gaap:OperatingSegmentsMember"
                )
            {
                consolidation = Some(value);
            } else {
                other = true;
            }
        }
        let Some((axis, member)) = axis.filter(|_| !other) else {
            continue;
        };
        let date = |pattern: &Regex| pattern.captures(body).map(|c| c[1].to_owned());
        contexts.insert(
            caps[1].to_owned(),
            (
                axis,
                member,
                consolidation,
                date(&START),
                date(&END),
                date(&INSTANT),
            ),
        );
    }
    let units: HashMap<String, String> = UNIT
        .captures_iter(document)
        .filter_map(|caps| {
            let measures: Vec<String> = MEASURE
                .captures_iter(&caps[2])
                .map(|m| m[1].to_owned())
                .collect();
            // A divide unit (USD per share) has two measures: not an amount.
            (measures.len() == 1).then(|| (caps[1].to_owned(), measures[0].clone()))
        })
        .collect();
    let mut out = Vec::new();
    for caps in FACT.captures_iter(document) {
        let attrs = &caps[1];
        let (Some(name), Some(context_ref)) = (attr(attrs, "name"), attr(attrs, "contextRef"))
        else {
            continue;
        };
        if !METRICS.contains(&name) {
            continue;
        }
        let Some((axis, member, consolidation, start, end, instant)) = contexts.get(context_ref)
        else {
            continue;
        };
        let text = TAG.replace_all(&caps[2], "");
        out.push(json!({
            "concept": name,
            "context": context_ref,
            "axis": axis,
            "member": member,
            "consolidation": consolidation,
            "start": start,
            "end": end,
            "instant": instant,
            "measure": attr(attrs, "unitRef").and_then(|u| units.get(u)),
            "text": crate::dart_tables::unescape(text.trim()),
            "scale": attr(attrs, "scale"),
            "sign": attr(attrs, "sign"),
            "decimals": attr(attrs, "decimals"),
            "format": attr(attrs, "format"),
        }));
    }
    out
}

/// A kept fact's exact value (module doc); `None` when its text is not a number.
pub fn fact_value(fact: &Value) -> Option<(i64, u8)> {
    let text = fact["text"].as_str().unwrap_or_default();
    let format = fact["format"].as_str().unwrap_or_default();
    let (digits, places) = if format.contains("zero") || matches!(text, "-" | "—" | "–") {
        (0_i128, 0_u32)
    } else {
        let (digits, places, negative) = printed(text)?;
        if negative {
            return None; // iXBRL states the sign in `sign`, never in the text
        }
        (digits, places)
    };
    let scale: i32 = fact["scale"].as_str().unwrap_or("0").trim().parse().ok()?;
    let negative = fact["sign"].as_str() == Some("-");
    let places = i32::try_from(places).ok()?;
    // digits × 10^(scale − places)
    let (raw, out_places) = if scale >= places {
        let shift = u32::try_from(scale - places).ok()?;
        (digits.checked_mul(10_i128.checked_pow(shift)?)?, 0)
    } else {
        (digits, places - scale)
    };
    let raw = i64::try_from(if negative { -raw } else { raw }).ok()?;
    Some((raw, u8::try_from(out_places).ok()?))
}

/// The member's display name (module doc).
pub fn member_name(member: &str) -> String {
    let local = member.split_once(':').map_or(member, |(_, l)| l);
    let local = local
        .strip_suffix("SegmentMember")
        .or_else(|| local.strip_suffix("Member"))
        .unwrap_or(local);
    let mut out = String::new();
    let mut previous: Option<char> = None;
    for c in local.chars() {
        if c.is_ascii_uppercase() && previous.is_some_and(|p| p.is_ascii_lowercase()) {
            out.push(' ');
        }
        out.push(c);
        previous = Some(c);
    }
    out
}

/// A period's kind by its length in days.
fn fiscal_kind(days: i32) -> Option<&'static str> {
    match days {
        300..=400 => Some("FY"),
        150..=220 => Some("H"),
        60..=120 => Some("Q"),
        _ => None,
    }
}

/// The figures of one kept 10-K (`record` = the `tenk_` entry's JSON: `accession`, `form`,
/// `filed`, `accepted`, `segment_facts`) for each of `instruments` (symbol-master ids), and the
/// facts not made into a figure, by why.
pub fn drafts(
    record: &Value,
    instruments: &[String],
    ingested_at_ns: i64,
) -> (Vec<SegmentDraft>, BTreeMap<&'static str, usize>) {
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
    let day = |name: &str, fact: &Value| {
        fact[name]
            .as_str()
            .and_then(|d| crate::time::parse_date(d.get(..10).unwrap_or(d)).ok())
    };
    for fact in record["segment_facts"].as_array().into_iter().flatten() {
        let (start, end) = match (day("start", fact), day("end", fact), day("instant", fact)) {
            // A duration's end date is the day after its last in some filings' contexts; the
            // contract stores the stated dates as they are.
            (Some(start), Some(end), _) => (start, end),
            (_, _, Some(instant)) => (instant, instant),
            _ => {
                *skipped.entry("PERIOD").or_default() += 1;
                continue;
            }
        };
        let kind = if start == end {
            Some("FY")
        } else {
            fiscal_kind(end - start)
        };
        let Some(kind) = kind else {
            *skipped.entry("PERIOD").or_default() += 1;
            continue;
        };
        let Some(currency) = fact["measure"]
            .as_str()
            .and_then(|m| m.strip_prefix("iso4217:"))
        else {
            *skipped.entry("UNIT").or_default() += 1;
            continue;
        };
        let Some(value) = fact_value(fact) else {
            *skipped.entry("NOT_A_NUMBER").or_default() += 1;
            continue;
        };
        let (Some(concept), Some(axis), Some(member)) = (
            fact["concept"].as_str(),
            fact["axis"].as_str(),
            fact["member"].as_str(),
        ) else {
            *skipped.entry("RECORD").or_default() += 1;
            continue;
        };
        let attrs = json!({
            "context": fact["context"],
            "consolidation": fact["consolidation"],
            "decimals": fact["decimals"],
            "scale": fact["scale"],
            "sign": fact["sign"],
            "format": fact["format"],
            "text": fact["text"],
            "parser_revision": PARSER_REVISION,
        })
        .to_string();
        for instrument in instruments {
            out.push(SegmentDraft {
                source_id: SOURCE_ID,
                instrument_id: instrument.clone(),
                filing_id: accession.to_owned(),
                source_revision: format!("sec:10k:{accession}"),
                form: form.to_owned(),
                fiscal_kind: kind,
                fiscal_start: start,
                fiscal_end: end,
                scope: "CONSOLIDATED",
                basis: "XBRL_DIMENSION",
                axis: axis.to_owned(),
                member_raw: member.to_owned(),
                segment_name: member_name(member),
                metric_id: concept.to_owned(),
                value,
                currency: currency.to_owned(),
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

/// What [`produce`] did.
#[derive(Clone, Debug, Default)]
pub struct SegmentsRun {
    /// 10-K entries in the cache.
    pub documents: usize,
    /// Entries kept before segment facts were kept (Item 1A only).
    pub without_facts: usize,
    /// Entries of a filer no instrument names, or whose instruments the master does not resolve.
    pub unmapped: usize,
    /// Facts not made into a figure, by why.
    pub skipped: BTreeMap<String, usize>,
    /// Figures made.
    pub figures: usize,
    /// The partitions' writes.
    pub writes: Vec<FigureWrite>,
}

/// The US run (module doc): every kept 10-K of the analysis lake `analysis`, its figures committed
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
) -> Result<SegmentsRun> {
    use stock_domain::market::MarketId;
    use stock_symbol::{ResolveQuery, Resolver};

    let master = stock_symbol::arrow_io::load_committed(canonical, MarketId::Us)
        .map_err(|e| invalid(format!("US symbol master: {e}")))?;
    let mut of_cik: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    for (ticker, cik) in crate::statements::us::ciks(analysis, now_ns)? {
        of_cik.entry(cik).or_default().push(ticker);
    }
    let mut run = SegmentsRun::default();
    let mut figures = Vec::new();
    for entry in crate::provider_cache::entries(analysis, "sec", "tenk") {
        let entry = entry?;
        run.documents += 1;
        let Ok(record) = serde_json::from_str::<Value>(&entry.record) else {
            *run.skipped.entry("JSON".to_owned()).or_default() += 1;
            continue;
        };
        if !record["segment_facts"].is_array() {
            run.without_facts += 1;
            continue;
        }
        let tickers = entry
            .cache_key
            .split('_')
            .nth(1)
            .and_then(|cik| cik.parse::<i64>().ok())
            .and_then(|cik| of_cik.get(&cik));
        let instruments: Vec<String> = tickers
            .into_iter()
            .flatten()
            .filter_map(|ticker| {
                master
                    .resolve(&ResolveQuery::any_venue("kis", ticker, now_ns))
                    .instrument()
                    .map(|id| id.as_str().to_owned())
            })
            .collect();
        if instruments.is_empty() {
            run.unmapped += 1;
            continue;
        }
        let (made, skipped) = drafts(&record, &instruments, entry.written_at_ns);
        for (reason, n) in skipped {
            *run.skipped.entry(reason.to_owned()).or_default() += n;
        }
        run.figures += made.len();
        figures.extend(made);
    }
    let source_revisions = vec![
        format!("parser:{PARSER_REVISION}"),
        "source:sec 10-K inline XBRL".to_owned(),
    ];
    run.writes = crate::segments_lake::commit(
        canonical,
        &figures,
        WRITER_ID,
        &source_revisions,
        !commit_rows,
    )?;
    Ok(run)
}

#[cfg(test)]
mod tests;
