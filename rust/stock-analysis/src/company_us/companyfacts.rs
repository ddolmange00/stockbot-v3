//! One filer's SEC companyfacts as the Python held them (`SecCompanyFacts`, `sec_edgar_client.py`)
//! — the `us-gaap` facts of `sec_facts.v1` ([`crate::sec_facts`], `stock-filings sec-facts`) of the
//! instrument, as of a cutoff — for the capital observations of `governance`
//! ([`capital_observations`], `normalize_sec_capital_observations`) and `us_research.capital_quality`.
//!
//! * As of the cutoff = the Python's `fetch_companyfacts(filed_before=<cutoff UTC day>)`: a fact
//!   filed **before** the cutoff's UTC day, filtered before the de-duplication so an amendment filed
//!   later leaves the value it amended (`_parse_unit_rows`).
//! * Per tag and unit, one fact per period `(start, end)`: the latest filed (equal days: the larger
//!   accession — the Python kept the later-listed one; SEC lists a period's filings in filing
//!   order); sorted by end, then start (`sorted(key=(end, start or end))`).
//! * `_merged_facts` (one fact per period over candidate tags, the first tag winning), `_fye_month`,
//!   `sec_financial_period_end` and `_period_fact` are the Python's.
//! * Which tags the collector keeps is [`crate::sec_facts::kept`]: a tag it does not keep is not
//!   "not filed" — [`not_kept`] names the ones a reader needs and lacks (the caller states them).

use std::collections::{BTreeMap, HashMap};

use chrono::{Datelike, NaiveDate};

use crate::py_compat::PyValue;
use crate::sec_facts::{FactRow, kept};
use crate::statements::us::{fiscal_quarter, fiscal_year};
use crate::time::date_label;

/// `_REVENUE_TAGS`.
pub const REVENUE_TAGS: [&str; 4] = [
    "RevenueFromContractWithCustomerExcludingAssessedTax",
    "RevenueFromContractWithCustomerIncludingAssessedTax",
    "Revenues",
    "SalesRevenueNet",
];
/// `_NET_INCOME_TAGS`.
pub const NET_INCOME_TAGS: [&str; 1] = ["NetIncomeLoss"];
/// `_OCF_TAGS`.
pub const OCF_TAGS: [&str; 2] = [
    "NetCashProvidedByUsedInOperatingActivities",
    "NetCashProvidedByUsedInOperatingActivitiesContinuingOperations",
];
/// `_DILUTED_SHARES_TAGS`.
pub const DILUTED_SHARES_TAGS: [&str; 2] = [
    "WeightedAverageNumberOfDilutedSharesOutstanding",
    "WeightedAverageNumberOfShareOutstandingBasicAndDiluted",
];
/// `_REPURCHASE_AMOUNT_TAG`.
pub const REPURCHASE_AMOUNT_TAG: &str = "PaymentsForRepurchaseOfCommonStock";
/// `_REPURCHASE_SHARES_TAG`.
pub const REPURCHASE_SHARES_TAG: &str = "StockRepurchasedAndRetiredDuringPeriodShares";
/// `_BASIC_SHARES_TAG`.
pub const BASIC_SHARES_TAG: &str = "WeightedAverageNumberOfSharesOutstandingBasic";
/// `_ANTIDILUTIVE_TAG`.
pub const ANTIDILUTIVE_TAG: &str =
    "AntidilutiveSecuritiesExcludedFromComputationOfEarningsPerShareAmount";
/// The tags [`capital_observations`] reads.
pub const CAPITAL_TAGS: [&str; 6] = [
    REPURCHASE_AMOUNT_TAG,
    REPURCHASE_SHARES_TAG,
    BASIC_SHARES_TAG,
    DILUTED_SHARES_TAGS[0],
    DILUTED_SHARES_TAGS[1],
    ANTIDILUTIVE_TAG,
];
/// `_QUARTER_MIN`, `_QUARTER_MAX`.
pub const QUARTER_DAYS: (i32, i32) = (80, 100);
/// `_ANNUAL_MIN`, `_ANNUAL_MAX`.
pub const ANNUAL_DAYS: (i32, i32) = (350, 385);
/// Rows of each capital observation kept (`limit=8`).
pub const CAPITAL_LIMIT: usize = 8;

/// The cause of a tag the collector does not keep.
pub const TAG_NOT_KEPT: &str = "SEC_FACTS_TAG_NOT_KEPT";

/// One fact (`SecFact`).
#[derive(Clone, Debug, PartialEq)]
pub struct Fact {
    /// `start` (Date32; `None` for an instant).
    pub start: Option<i32>,
    /// `end` (Date32).
    pub end: i32,
    /// `val`.
    pub value: f64,
    /// `filed` (Date32).
    pub filed: i32,
    /// `accn`.
    pub accn: String,
}

impl Fact {
    /// `duration_days`.
    pub fn duration(&self) -> Option<i32> {
        self.start.map(|start| self.end - start)
    }
}

/// One filer's facts (module doc).
#[derive(Clone, Debug, Default)]
pub struct Facts {
    /// The filer.
    pub cik: i64,
    /// `(tag, unit)` → its facts, one per period, sorted (module doc).
    pub by: HashMap<(String, String), Vec<Fact>>,
}

fn day(date32: i32) -> Option<NaiveDate> {
    NaiveDate::from_num_days_from_ce_opt(date32.checked_add(719_163)?)
}

impl Facts {
    /// The facts of `instrument` among `rows` filed before the cutoff's UTC day
    /// ([`crate::sec_facts::filed_before`]); `None` when the lake has no row of the instrument
    /// (never fetched).
    pub fn of_rows(rows: &[FactRow], instrument: &str, cutoff_ns: i64) -> Option<Facts> {
        let mine: Vec<&FactRow> = rows
            .iter()
            .filter(|r| r.instrument_id == instrument)
            .collect();
        let cik = mine.first()?.cik;
        let mut best: BTreeMap<(String, String, Option<i32>, i32), &FactRow> = BTreeMap::new();
        for row in mine {
            if row.taxonomy != "us-gaap" || !crate::sec_facts::filed_before(row, cutoff_ns) {
                continue;
            }
            let key = (row.tag.clone(), row.unit.clone(), row.start, row.end);
            let newer = best
                .get(&key)
                .is_none_or(|held| (row.filed, &row.accn) >= (held.filed, &held.accn));
            if newer {
                best.insert(key, row);
            }
        }
        let mut by: HashMap<(String, String), Vec<Fact>> = HashMap::new();
        for ((tag, unit, start, end), row) in best {
            by.entry((tag, unit)).or_default().push(Fact {
                start,
                end,
                value: row.value,
                filed: row.filed,
                accn: row.accn.clone(),
            });
        }
        for facts in by.values_mut() {
            facts.sort_by_key(|f| (f.end, f.start.unwrap_or(f.end)));
        }
        Some(Facts { cik, by })
    }

    /// One tag's facts of `unit` (`facts.us_gaap[tag][unit]`).
    pub fn rows(&self, tag: &str, unit: &str) -> &[Fact] {
        self.by
            .get(&(tag.to_string(), unit.to_string()))
            .map_or(&[], Vec::as_slice)
    }

    /// `_facts(facts, tags, unit)`: every tag's facts, in tag order.
    pub fn concat(&self, tags: &[&str], unit: &str) -> Vec<&Fact> {
        tags.iter().flat_map(|tag| self.rows(tag, unit)).collect()
    }

    /// `_merged_facts(taxonomy, tags, unit)`: one fact per period, the first tag that states it
    /// winning, sorted by end (equal ends in first-insertion order).
    pub fn merged(&self, tags: &[&str], unit: &str) -> Vec<&Fact> {
        let mut order: Vec<(Option<i32>, i32)> = Vec::new();
        let mut held: HashMap<(Option<i32>, i32), &Fact> = HashMap::new();
        for tag in tags.iter().rev() {
            for fact in self.rows(tag, unit) {
                let key = (fact.start, fact.end);
                if held.insert(key, fact).is_none() {
                    order.push(key);
                }
            }
        }
        let mut out: Vec<&Fact> = order.iter().filter_map(|k| held.get(k).copied()).collect();
        out.sort_by_key(|f| f.end);
        out
    }

    /// The anchors of the fiscal calendar, in `sec_financial_period_end`'s order (revenue, net
    /// income, operating cash flow — USD).
    fn anchors(&self) -> [Vec<&Fact>; 3] {
        [
            self.merged(&REVENUE_TAGS, "USD"),
            self.merged(&NET_INCOME_TAGS, "USD"),
            self.merged(&OCF_TAGS, "USD"),
        ]
    }

    /// `_fye_month(*anchors)`: the most common end month of the annual periods, a tie to the month
    /// counted first.
    pub fn year_end_month(&self) -> Option<u32> {
        let mut counts: Vec<(u32, usize)> = Vec::new();
        for list in self.anchors() {
            for fact in list {
                let Some(d) = fact.duration() else { continue };
                if !(ANNUAL_DAYS.0..=ANNUAL_DAYS.1).contains(&d) {
                    continue;
                }
                let Some(month) = day(fact.end).map(|e| e.month()) else {
                    continue;
                };
                match counts.iter_mut().find(|(m, _)| *m == month) {
                    Some((_, n)) => *n += 1,
                    None => counts.push((month, 1)),
                }
            }
        }
        let best = counts.iter().map(|(_, n)| *n).max()?;
        counts.into_iter().find(|(_, n)| *n == best).map(|(m, _)| m)
    }

    /// `sec_financial_period_end(facts, fiscal_year=…, fiscal_quarter=…)` (Date32).
    pub fn period_end(&self, fy: i32, fq: Option<i32>) -> Option<i32> {
        let fye = self.year_end_month()?;
        let mut out: Option<i32> = None;
        for list in self.anchors() {
            for fact in list {
                let (Some(d), Some(end)) = (fact.duration(), day(fact.end)) else {
                    continue;
                };
                if fiscal_year(end, fye) != fy {
                    continue;
                }
                let fits = match fq {
                    None => (ANNUAL_DAYS.0..=ANNUAL_DAYS.1).contains(&d) && end.month() == fye,
                    Some(q) => {
                        (QUARTER_DAYS.0..=QUARTER_DAYS.1).contains(&d)
                            && fiscal_quarter(end, fye) == q
                    }
                };
                if fits {
                    out = Some(out.map_or(fact.end, |held| held.max(fact.end)));
                }
            }
        }
        out
    }
}

/// `_period_fact(rows, period_end=…, period_type=…)`: of the facts ending `end` whose length is in
/// the period's band (annual 350–385, else 80–100 days), the nearest to 365 / 91 days, then the
/// latest filed (the first such in `rows`' order).
pub fn period_fact<'a>(rows: &[&'a Fact], end: i32, annual: bool) -> Option<&'a Fact> {
    let (low, high, target) = if annual {
        (350, 385, 365)
    } else {
        (80, 100, 91)
    };
    let mut best: Option<(&Fact, (i32, i64))> = None;
    for fact in rows.iter().copied().filter(|f| f.end == end) {
        let Some(d) = fact.duration().filter(|d| (low..=high).contains(d)) else {
            continue;
        };
        let filed = day(fact.filed).map_or(19_000_101, |f| {
            i64::from(f.year()) * 10_000 + i64::from(f.month()) * 100 + i64::from(f.day())
        });
        let key = ((d - target).abs(), -filed);
        if best.is_none_or(|(_, held)| key < held) {
            best = Some((fact, key));
        }
    }
    best.map(|(fact, _)| fact)
}

/// The tags of `tags` the collector does not keep ([`crate::sec_facts::kept`]).
pub fn not_kept<'a>(tags: &[&'a str]) -> Vec<&'a str> {
    tags.iter()
        .copied()
        .filter(|tag| !kept("us-gaap", tag))
        .collect()
}

/// The words of tags not kept (`None` when every tag is kept).
pub fn not_kept_note(tags: &[&str]) -> Option<String> {
    let missing = not_kept(tags);
    (!missing.is_empty()).then(|| {
        format!(
            "{TAG_NOT_KEPT}: sec_facts.v1 이 아직 {} 를 수집하지 않음 (stock-filings sec-facts 태그 확장)",
            missing.join(", ")
        )
    })
}

/// `RepurchasePeriod.to_dict()` and `DilutionProxy.to_dict()` rows of the facts
/// (`normalize_sec_capital_observations(facts, limit=8)`), newest filed first.
pub fn capital_observations(facts: &Facts) -> (Vec<PyValue>, Vec<PyValue>) {
    let periodic = |rows: &[Fact]| -> BTreeMap<(i32, i32), Fact> {
        rows.iter()
            .filter_map(|f| Some(((f.start?, f.end), f.clone())))
            .collect()
    };
    let non_negative =
        |rows: &[Fact]| -> Vec<Fact> { rows.iter().filter(|f| f.value >= 0.0).cloned().collect() };
    let amounts = periodic(&non_negative(facts.rows(REPURCHASE_AMOUNT_TAG, "USD")));
    let shares = periodic(&non_negative(facts.rows(REPURCHASE_SHARES_TAG, "shares")));
    let mut keys: Vec<(i32, i32)> = amounts.keys().chain(shares.keys()).copied().collect();
    keys.sort_unstable();
    keys.dedup();
    let mut repurchases: Vec<((i32, i32, i32), PyValue)> = Vec::new();
    for key in keys.iter().rev() {
        let (amount, share) = (amounts.get(key), shares.get(key));
        // `max(rows, key=filed)`: the amount on a tie.
        let source = match (amount, share) {
            (Some(a), Some(s)) if s.filed > a.filed => s,
            (Some(a), _) => a,
            (None, Some(s)) => s,
            (None, None) => continue,
        };
        let mut d = crate::py_compat::PyDict::new();
        d.set("period_start", date_label(key.0));
        d.set("period_end", date_label(key.1));
        d.set("filed_date", date_label(source.filed));
        d.set("accession_number", source.accn.as_str());
        d.set("amount", PyValue::from(amount.map(|a| a.value)));
        d.set("shares", PyValue::from(share.map(|s| s.value)));
        d.set("currency", "USD");
        d.set(
            "amount_tag",
            amount.map_or(PyValue::Null, |_| PyValue::from(REPURCHASE_AMOUNT_TAG)),
        );
        d.set(
            "shares_tag",
            share.map_or(PyValue::Null, |_| PyValue::from(REPURCHASE_SHARES_TAG)),
        );
        repurchases.push(((source.filed, key.1, key.0), PyValue::Dict(d)));
    }
    let basic = periodic(facts.rows(BASIC_SHARES_TAG, "shares"));
    let diluted: BTreeMap<(i32, i32), Fact> = facts
        .merged(&DILUTED_SHARES_TAGS, "shares")
        .into_iter()
        .filter_map(|f| Some(((f.start?, f.end), f.clone())))
        .collect();
    let anti = periodic(facts.rows(ANTIDILUTIVE_TAG, "shares"));
    let mut proxies: Vec<((i32, i32, i32), PyValue)> = Vec::new();
    for (key, b) in basic.iter().rev() {
        let Some(dl) = diluted.get(key) else { continue };
        if b.value <= 0.0 || dl.value < b.value {
            continue;
        }
        let incremental = dl.value - b.value;
        let mut d = crate::py_compat::PyDict::new();
        d.set("period_start", date_label(key.0));
        d.set("period_end", date_label(key.1));
        d.set("filed_date", date_label(dl.filed));
        d.set("accession_number", dl.accn.as_str());
        d.set("basic_weighted_average_shares", b.value);
        d.set("diluted_weighted_average_shares", dl.value);
        d.set("incremental_dilutive_shares", incremental);
        d.set("dilution_pct", incremental / b.value * 100.0);
        d.set(
            "antidilutive_excluded_shares",
            PyValue::from(anti.get(key).map(|a| a.value)),
        );
        proxies.push(((dl.filed, key.1, key.0), PyValue::Dict(d)));
    }
    // `sort(key=(filed_date, period_end, period_start), reverse=True)` — stable over the
    // newest-period-first order above.
    let newest = |rows: &mut Vec<((i32, i32, i32), PyValue)>| {
        rows.sort_by_key(|row| std::cmp::Reverse(row.0));
        rows.truncate(CAPITAL_LIMIT);
        rows.drain(..).map(|(_, v)| v).collect::<Vec<_>>()
    };
    (newest(&mut repurchases), newest(&mut proxies))
}

/// The instrument's `sec_facts.v1` rows (its bucket).
///
/// # Errors
///
/// The bucket cannot be read.
pub fn read(
    analysis: &std::path::Path,
    instrument: &str,
) -> crate::error::Result<Option<Vec<FactRow>>> {
    crate::sec_facts::read_instrument(analysis, instrument)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn d(text: &str) -> i32 {
        crate::time::parse_date(text).expect("a date")
    }

    /// 00:00 UTC of a day, ns (a cutoff on that day).
    pub(crate) fn at(text: &str) -> i64 {
        i64::from(d(text)) * 86_400_000_000_000
    }

    /// A `sec_facts.v1` row of AAPL.
    pub(crate) fn fact(
        tag: &str,
        unit: &str,
        start: Option<&str>,
        end: &str,
        value: f64,
        filed: &str,
        accn: &str,
    ) -> FactRow {
        FactRow {
            instrument_id: "AAPL".into(),
            cik: 320_193,
            taxonomy: "us-gaap".into(),
            tag: tag.into(),
            unit: unit.into(),
            start: start.map(d),
            end: d(end),
            value,
            fy: None,
            fp: None,
            form: "10-K".into(),
            filed: d(filed),
            accn: accn.into(),
            frame: None,
            fetched_at_ns: 0,
        }
    }

    /// Filed before the cutoff day only (an amendment filed later leaves the amended value); one
    /// fact per period, the latest filed; the fiscal calendar and a period's end.
    #[test]
    fn facts_are_the_pythons_as_of_the_cutoff() {
        let rows = vec![
            fact(
                "NetIncomeLoss",
                "USD",
                Some("2024-09-29"),
                "2025-09-27",
                100.0,
                "2025-10-31",
                "a1",
            ),
            fact(
                "NetIncomeLoss",
                "USD",
                Some("2024-09-29"),
                "2025-09-27",
                90.0,
                "2026-01-30",
                "a2",
            ),
            fact(
                "NetIncomeLoss",
                "USD",
                Some("2025-06-29"),
                "2025-09-27",
                25.0,
                "2025-10-31",
                "a1",
            ),
            fact(
                "Revenues",
                "USD",
                Some("2023-10-01"),
                "2024-09-28",
                400.0,
                "2024-11-01",
                "a0",
            ),
            fact(
                "NetIncomeLoss",
                "USD",
                Some("2025-09-28"),
                "2025-12-27",
                30.0,
                "2026-01-30",
                "a2",
            ),
        ];
        let facts = Facts::of_rows(&rows, "AAPL", at("2026-01-30")).expect("facts");
        let ni = facts.rows("NetIncomeLoss", "USD");
        assert_eq!(ni.len(), 2, "the 2026-01-30 filings are not known yet");
        // Sorted by end, then start: the year (start 2024-09-29) before its last quarter.
        assert_eq!((ni[0].value, ni[1].value), (100.0, 25.0));
        assert_eq!(facts.year_end_month(), Some(9));
        assert_eq!(facts.period_end(2025, None), Some(d("2025-09-27")));
        assert_eq!(facts.period_end(2025, Some(4)), Some(d("2025-09-27")));
        assert_eq!(facts.period_end(2024, None), Some(d("2024-09-28")));
        let later = Facts::of_rows(&rows, "AAPL", at("2026-01-31")).expect("facts");
        assert_eq!(
            later.rows("NetIncomeLoss", "USD")[0].value,
            90.0,
            "the later filing wins"
        );
        assert!(Facts::of_rows(&rows, "MSFT", at("2026-01-31")).is_none());
        let refs: Vec<&Fact> = later.concat(&["NetIncomeLoss"], "USD");
        assert_eq!(
            period_fact(&refs, d("2025-09-27"), true).map(|f| f.value),
            Some(90.0)
        );
        assert_eq!(
            period_fact(&refs, d("2025-09-27"), false).map(|f| f.value),
            Some(25.0)
        );
    }

    /// Repurchases of either tag per period (the later-filed one's filing), dilution where
    /// diluted ≥ basic > 0; newest filed first.
    #[test]
    fn capital_observations_are_the_pythons() {
        let rows = vec![
            fact(
                REPURCHASE_AMOUNT_TAG,
                "USD",
                Some("2025-06-29"),
                "2025-09-27",
                5e9,
                "2025-10-31",
                "a1",
            ),
            fact(
                REPURCHASE_SHARES_TAG,
                "shares",
                Some("2025-06-29"),
                "2025-09-27",
                2e7,
                "2025-11-05",
                "a3",
            ),
            fact(
                REPURCHASE_AMOUNT_TAG,
                "USD",
                Some("2025-03-30"),
                "2025-06-28",
                -1.0,
                "2025-08-01",
                "a0",
            ),
            fact(
                BASIC_SHARES_TAG,
                "shares",
                Some("2025-06-29"),
                "2025-09-27",
                100.0,
                "2025-10-31",
                "a1",
            ),
            fact(
                DILUTED_SHARES_TAGS[0],
                "shares",
                Some("2025-06-29"),
                "2025-09-27",
                102.0,
                "2025-10-31",
                "a1",
            ),
            fact(
                DILUTED_SHARES_TAGS[1],
                "shares",
                Some("2025-06-29"),
                "2025-09-27",
                999.0,
                "2025-10-31",
                "a1",
            ),
            fact(
                BASIC_SHARES_TAG,
                "shares",
                Some("2025-03-30"),
                "2025-06-28",
                100.0,
                "2025-08-01",
                "a0",
            ),
            fact(
                DILUTED_SHARES_TAGS[1],
                "shares",
                Some("2025-03-30"),
                "2025-06-28",
                99.0,
                "2025-08-01",
                "a0",
            ),
        ];
        let facts = Facts::of_rows(&rows, "AAPL", at("2026-01-30")).expect("facts");
        let (repurchases, proxies) = capital_observations(&facts);
        assert_eq!(repurchases.len(), 1, "a negative amount is no repurchase");
        let text = crate::company_us::compact_sorted(&repurchases[0]);
        assert_eq!(
            text,
            r#"{"accession_number":"a3","amount":5000000000.0,"amount_tag":"PaymentsForRepurchaseOfCommonStock","currency":"USD","filed_date":"2025-11-05","period_end":"2025-09-27","period_start":"2025-06-29","shares":20000000.0,"shares_tag":"StockRepurchasedAndRetiredDuringPeriodShares"}"#
        );
        assert_eq!(proxies.len(), 1, "diluted below basic is no proxy");
        let proxy = proxies[0].as_dict().expect("dict");
        assert_eq!(
            proxy.get("diluted_weighted_average_shares"),
            Some(&PyValue::Float(102.0))
        );
        assert_eq!(proxy.get("dilution_pct"), Some(&PyValue::Float(2.0)));
        assert_eq!(
            proxy.get("antidilutive_excluded_shares"),
            Some(&PyValue::Null)
        );
    }
}
