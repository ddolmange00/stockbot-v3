//! The N-PORT read models the desk shows (`docs/research/2026-10-15-nport-analysis-models.md`,
//! lead 6e approved 2026-10-15): a stock's fund holders ([`stock_holders`],
//! `ui.nport_stock_holders.v1`), a fund's composition ([`fund_view`], `ui.nport_fund.v1`) and two
//! funds' overlap ([`fund_overlap`], `ui.nport_fund_overlap.v1`). The structs are the UI schema:
//! the desk renders them and computes nothing.
//!
//! Every model is as of one instant over the readers of [`crate::nport`] — each fund's report as
//! of then is its live filing (an amendment replaces its original), every number carries its
//! report date, filing date and availability, the lag is a sentence, and the data sets whose
//! parts are not in the lake yet are named (`coverage_gaps`). A value that cannot be stated is
//! `{missing, detail}` ([`MISSING_CODES`]), never a blank.
//!
//! * A fund's change is against **its own previous report** (the latest report date before its
//!   latest, as of the instant): fiscal quarters differ by fund, so a calendar quarter is not one
//!   fund's previous report. `NEW` = held now, not at the previous report; `FIRST_SEEN` = no
//!   previous report in the lake (not the same as new); `EXITED` = held at the previous report,
//!   not now. `ADDED` / `CUT` / `UNCHANGED` compare shares (balance), else the value or weight.
//! * Shares are the `UNIT` = `NS` rows; a value or share sum carries `n`, the holding rows that
//!   were numbers. A sum is exact; one whose exact form leaves the `i64` / 18-place range is
//!   rounded half-even to [`ROUNDED_SCALE`] places (never dropped).
//! * Concentration over the current positions: `top10_share` = the ten largest funds' shares /
//!   all holding funds' shares; `hhi` = 10,000 × Σ (sᵢ / S)².
//! * Shares outstanding ([`shares_outstanding`]): the analysis lake's `instrument_reference`
//!   `listed_shares` for the ticker, the newest row knowable by the instant over the instant's
//!   month and the [`SHARES_REFERENCE_MONTHS`] − 1 before: `SEC_COMMON_OUTSTANDING` (dei
//!   `EntityCommonStockSharesOutstanding`) first, then a row that declares its basis
//!   (`SEC_DILUTED_WAVG`, `COMMON_LISTED`), then an undeclared one; the basis and the date the
//!   count is of are named in the response.
//! * Overlap: `weighted_overlap_pct` = Σ over the holdings both funds hold of min(weightₐ,
//!   weight_b) (percent of net assets, `Long` positions, exact); `count_overlap` = the common
//!   holdings / the smaller fund's holdings.
//! * Tickers: the caller resolves an instrument id to its display symbol ([`Tickers`] — the
//!   desk's symbol master), so a row links to its analysis page; `null` when unresolved.
//! * A `null` field names its cause beside it: `<field>_blank_reason` = [`BlankReason`]
//!   `{code, text, …}` (the desk's SB-52 shape, stock-host `surface_http::blank` — mirrored here:
//!   stock-host depends on this crate), present exactly when the field is `null` (left out when it
//!   is not, as `blank::reason_nulls` does). A holding without an instrument id says whether it is
//!   not an equity (`NOT_APPLICABLE`) or an equity whose issuer id did not resolve
//!   (`UNJUDGEABLE`); `NEW` (not in the previous report) and `FIRST_SEEN` (no previous report)
//!   say different things. An [`Exact`] whose `raw` is `null` is explained by its `n` (no row
//!   was a number) — except a holding's `weight_pct`, whose reason sits beside it
//!   (`weight_pct_blank_reason`: an exited holding is not in the latest report). A value with a
//!   `{missing, detail}` form ([`Measured`]) says its cause there.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use chrono::{Datelike, Months, NaiveDate};
use serde::Serialize;
use stock_domain::canonical::{
    NportContributionRow, RELATIONS_DATASET, RelationRow, visit_relation_rows,
};
use stock_lake::analysis_schema::INSTRUMENT_REFERENCE_DATASET;
use stock_lake::layout;
use stock_lake::reader::{StringEq, Verify, read_partition_where};

use crate::error::{Result, invalid};
use crate::nport::{
    DecimalSum, Filing, Part, aggregate, coverage_gaps, edge_filing, exact_decimal, latest_filings,
    quarter_of_date, quarter_partitions, read_filings, read_filings_where, read_parts,
};
use crate::staging::{ReferenceRow, reference_rows};
use crate::time::date_label;

/// `ui.nport_stock_holders.v1`.
pub const STOCK_SCHEMA: &str = "ui.nport_stock_holders.v1";
/// `ui.nport_fund.v1`.
pub const FUND_SCHEMA: &str = "ui.nport_fund.v1";
/// `ui.nport_fund_overlap.v1`.
pub const OVERLAP_SCHEMA: &str = "ui.nport_fund_overlap.v1";
/// Rows a fund's lists carry by default.
pub const TOP_N: usize = 25;
/// Funds a stock's holder list carries by default (the summary counts every fund).
pub const FUNDS_LIMIT: usize = 100;
/// The places a sum is rounded to when its exact form leaves the `i64` / 18-place range (a sum of
/// thousands of parts printed to many places): cents.
pub const ROUNDED_SCALE: u8 = 2;
/// Months of `instrument_reference` a shares lookup reads, the instant's month first.
pub const SHARES_REFERENCE_MONTHS: u32 = 3;

/// Every `missing` code these models state, with its meaning (the desk's reason registry).
pub const MISSING_CODES: [(&str, &str); 17] = [
    (
        "SHARES_OUTSTANDING_UNKNOWN",
        "the analysis lake states no shares outstanding for the ticker as of the instant",
    ),
    (
        "NO_TICKER",
        "the instrument has no US ticker in the symbol master (shares outstanding are keyed by ticker)",
    ),
    (
        "SHARES_UNKNOWN",
        "no share balance of the position was a number (held in units other than shares)",
    ),
    ("NOT_HELD", "the fund no longer holds it (exited)"),
    (
        "VALUE_UNKNOWN",
        "no dollar value of the position was a number",
    ),
    (
        "NET_ASSETS_UNKNOWN",
        "the fund's filing states no net assets, or its filing row is not in the lake",
    ),
    ("NO_SHARES", "no current position states shares"),
    (
        "NO_EDGES_FOR_FUND",
        "no N-PORT holdings of this fund are knowable as of the instant (its class ticker did not resolve, or it filed none)",
    ),
    (
        "NOT_A_FUND",
        "the symbol master states a class that is not a fund (a stock, REIT, note, …)",
    ),
    (
        "NO_REPORT",
        "a fund of the pair has no report as of the instant",
    ),
    (
        "NO_LONG_HOLDINGS",
        "a fund of the pair has no Long holdings in its report",
    ),
    (
        "NO_COMMON_HOLDINGS",
        "the pair's Long holdings share no holding (no weighted overlap to sum)",
    ),
    (
        "NO_PREVIOUS_QUARTER",
        "the first quarter of the computation: no quarter before it to compare with",
    ),
    (
        "SECTOR_ABSENT_PREVIOUS",
        "the sector held no value the quarter before (no base for a change or a percentage)",
    ),
    (
        "NO_PANEL",
        "no fund reported both the quarter and the one before (no flow)",
    ),
    (
        "NO_SECTOR_VALUE",
        "no sector the taxonomy places held value in the quarter (no share)",
    ),
    (
        "NO_SECTOR_COMPUTATION",
        "no N-PORT sector computation is knowable as of the instant",
    ),
];

/// Instrument id → display ticker (`None` = unresolved).
pub type Tickers<'a> = &'a dyn Fn(&str) -> Option<String>;

// ── shared shapes ───────────────────────────────────────────────────────────────────────────

/// An exact sum: `raw / 10^scale`, `None` when no row was a number (or the sum left the exact
/// range); `n` = the holding rows that were numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Exact {
    /// Scaled integer.
    pub raw: Option<i64>,
    /// Decimal places.
    pub scale: u8,
    /// Rows that were numbers.
    pub n: i64,
}

impl Exact {
    /// From a reader's `(exact, count)`.
    pub fn of((exact, n): (Option<(i64, u8)>, i64)) -> Exact {
        Exact {
            raw: exact.map(|e| e.0),
            scale: exact.map_or(0, |e| e.1),
            n,
        }
    }

    /// A sum: exact, or — when its exact form leaves the `i64` / 18-place range — rounded
    /// half-even to [`ROUNDED_SCALE`] places.
    pub fn of_sum(sum: &DecimalSum) -> Exact {
        Exact::of((
            sum.exact().or_else(|| sum.rounded(ROUNDED_SCALE)),
            sum.count,
        ))
    }

    /// As a float (for ratios only).
    pub fn as_f64(&self) -> Option<f64> {
        self.raw
            .map(|raw| raw as f64 / 10f64.powi(i32::from(self.scale)))
    }

    fn pair(&self) -> Option<(i64, u8)> {
        self.raw.map(|raw| (raw, self.scale))
    }
}

/// A scaled integer without a count (a fact, not a sum).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Scaled {
    /// Scaled integer.
    pub raw: i64,
    /// Decimal places.
    pub scale: u8,
}

/// Why a value is not stated.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Missing {
    /// A [`MISSING_CODES`] code.
    pub missing: &'static str,
    /// What is missing, in words.
    pub detail: String,
}

impl Missing {
    pub(crate) fn new(code: &'static str, detail: impl Into<String>) -> Missing {
        debug_assert!(MISSING_CODES.iter().any(|(c, _)| *c == code), "{code}");
        Missing {
            missing: code,
            detail: detail.into(),
        }
    }
}

/// `{"value": …}` or `{"missing": CODE, "detail": …}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Measured<T> {
    /// The value.
    Known {
        /// It.
        value: T,
    },
    /// No value.
    Missing(Missing),
}

impl<T> Measured<T> {
    pub(crate) fn missing(code: &'static str, detail: impl Into<String>) -> Measured<T> {
        Measured::Missing(Missing::new(code, detail))
    }
}

/// The closed codes of a [`BlankReason`] — the same as stock-host `surface_http::blank::CODES`
/// (mirrored: stock-host depends on this crate, not the other way).
pub const BLANK_CODES: [&str; 5] = [
    "ERROR",
    "STALE",
    "NOT_READY",
    "UNJUDGEABLE",
    "NOT_APPLICABLE",
];

/// Why a field is `null` (`<field>_blank_reason`): `{code, text, …detail}` as stock-host
/// `surface_http::blank` builds it — a detail not known is left out, never `null`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BlankReason {
    /// A [`BLANK_CODES`] code.
    pub code: &'static str,
    /// The sentence.
    pub text: String,
    /// `UNJUDGEABLE`: the input the value needs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<&'static str>,
    /// `UNJUDGEABLE`: what is wrong with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<&'static str>,
}

impl BlankReason {
    /// `NOT_APPLICABLE`: the field does not apply to this row.
    pub fn not_applicable(text: impl Into<String>) -> BlankReason {
        BlankReason {
            code: "NOT_APPLICABLE",
            text: text.into(),
            input: None,
            quality: None,
        }
    }

    /// `UNJUDGEABLE`: the `input` the value needs is of `quality` (missing, unresolved, …).
    pub fn unjudgeable(
        text: impl Into<String>,
        input: &'static str,
        quality: &'static str,
    ) -> BlankReason {
        BlankReason {
            code: "UNJUDGEABLE",
            text: text.into(),
            input: Some(input),
            quality: Some(quality),
        }
    }

    /// The reason of every field a `{missing, detail}` answer leaves blank (the view has nothing
    /// to show: the fields do not apply, or their input is not there).
    pub fn of_missing(missing: &Missing) -> BlankReason {
        match missing.missing {
            "NOT_A_FUND" => BlankReason::not_applicable(
                "펀드가 아님 — 심볼 마스터가 다른 종류로 적음, N-PORT 를 읽지 않음",
            ),
            "NO_EDGES_FOR_FUND" => BlankReason::unjudgeable(
                "그 시점까지 알 수 있는 이 펀드의 N-PORT 보유 없음",
                "N-PORT 보유 간선",
                "없음",
            ),
            "NO_SECTOR_COMPUTATION" => BlankReason::unjudgeable(
                "그 시점까지 알 수 있는 N-PORT 섹터 계산 없음",
                "nport_sector_flow 계산",
                "없음",
            ),
            other => BlankReason::unjudgeable(
                format!("보일 N-PORT 값 없음 — {other}"),
                "N-PORT 보고",
                "없음",
            ),
        }
    }
}

/// `Some(why())` when `value` is `None` (a field's `_blank_reason`).
pub(crate) fn blank_if<T>(
    value: Option<&T>,
    why: impl FnOnce() -> BlankReason,
) -> Option<BlankReason> {
    value.is_none().then(why)
}

/// A fund with no previous report in the lake (`FIRST_SEEN`): nothing before to compare with.
pub(crate) fn first_seen_reason() -> BlankReason {
    BlankReason::not_applicable(
        "레이크에 이 펀드의 직전 보고 없음 — 처음 보임(직전 보고에 없던 새 보유와 다름)",
    )
}

/// A holding the fund's previous report did not hold (`NEW`).
pub(crate) fn new_holding_reason() -> BlankReason {
    BlankReason::not_applicable("직전 보고에 없던 보유")
}

/// A holding the latest report does not hold (`EXITED`).
pub(crate) fn exited_reason() -> BlankReason {
    BlankReason::not_applicable("최신 보고에 없는 보유 — 빠짐(직전 보고에는 있었음)")
}

/// An instrument id the symbol master states no US ticker for at the instant.
pub(crate) fn no_ticker_reason() -> BlankReason {
    BlankReason::unjudgeable(
        "심볼 마스터에 이 시각의 미국 티커 없음",
        "심볼 마스터 미국 상장",
        "없음",
    )
}

/// A source text the filing did not state (`what`: its name).
fn unstated(what: &'static str, input: &'static str) -> BlankReason {
    BlankReason::unjudgeable(format!("원문에 {what} 없음"), input, "없음")
}

/// A filing row without its filing date.
fn no_filing_date() -> BlankReason {
    unstated("제출일", "N-PORT 제출 행 filing_date")
}

/// A filing row without its series name.
fn no_series_name() -> BlankReason {
    unstated("시리즈(펀드) 이름", "N-PORT 제출 행 series_name")
}

/// A series that did not resolve to an instrument of the symbol master (most mutual funds:
/// no listed class ticker).
fn no_fund_instrument() -> BlankReason {
    BlankReason::unjudgeable(
        "이 펀드 시리즈가 심볼 마스터 종목에 연결되지 않음 — 상장 클래스 티커 없음(뮤추얼펀드 대부분) 또는 미해석",
        "N-PORT 시리즈 → 펀드 종목 id",
        "미해석",
    )
}

/// N-PORT `assetCat`s that are never a listed instrument: debt, loans, repurchase agreements,
/// asset-backed securities and derivatives (their name in words).
fn not_an_instrument(asset_cat: &str) -> Option<&'static str> {
    match asset_cat {
        "DBT" => Some("채권"),
        "LON" => Some("대출"),
        "RA" => Some("환매조건부 거래"),
        "DE" | "DFE" | "DCO" | "DCR" | "DIR" | "DO" => Some("파생상품"),
        cat if cat.starts_with("ABS") => Some("자산유동화증권"),
        _ => None,
    }
}

/// The issuer id a key without an instrument id is (`cusip:` · `isin:` · `lei:` · `name:`).
fn key_kind(key: &str) -> &'static str {
    match key.split_once(':').map(|(kind, _)| kind) {
        Some("cusip") => "CUSIP",
        Some("isin") => "ISIN",
        Some("lei") => "LEI",
        Some("name") => "발행사 이름",
        _ => "원천 노드",
    }
}

/// Why a holding has no instrument id (`None` when it has one): not an instrument
/// (`NOT_APPLICABLE` — debt, loans, …) or an issuer id that did not resolve to one
/// (`UNJUDGEABLE` — an equity, a fund, or an unstated category).
pub(crate) fn instrument_reason(
    instrument_id: Option<&str>,
    asset_cat: Option<&str>,
    key: &str,
) -> Option<BlankReason> {
    if instrument_id.is_some() {
        return None;
    }
    let kind = key_kind(key);
    Some(match asset_cat {
        Some(cat) => match not_an_instrument(cat) {
            Some(word) => BlankReason::not_applicable(format!(
                "{word}(asset_cat {cat}) — 종목 id 없음, {kind} 키"
            )),
            None => BlankReason::unjudgeable(
                format!("{kind} 가 심볼 마스터 종목에 연결되지 않음(asset_cat {cat}) — {kind} 키"),
                "N-PORT 발행사 식별자 → 종목 id",
                "미해석",
            ),
        },
        None => BlankReason::unjudgeable(
            format!(
                "자산 분류(asset_cat)가 적히지 않았고 {kind} 가 종목에 연결되지 않음 — {kind} 키"
            ),
            "N-PORT 발행사 식별자 → 종목 id",
            "미해석",
        ),
    })
}

/// Why a row has no display ticker (`None` when it has one): its instrument id's reason, or
/// none in the symbol master at the instant.
pub(crate) fn ticker_reason(
    ticker: Option<&str>,
    instrument_reason: Option<&BlankReason>,
) -> Option<BlankReason> {
    if ticker.is_some() {
        return None;
    }
    Some(instrument_reason.cloned().unwrap_or_else(no_ticker_reason))
}

/// A stock's shares outstanding as the analysis lake's reference rows state it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SharesFact {
    /// Shares.
    pub value: Scaled,
    /// `SEC_COMMON_OUTSTANDING` (dei `EntityCommonStockSharesOutstanding`) · `SEC_DILUTED_WAVG`
    /// · `COMMON_LISTED` · `UNDECLARED` (a legacy row that names none).
    pub basis: String,
    /// The date the count is of ([`SharesFact::as_of_kind`]).
    pub as_of: String,
    /// `SHARES_AS_OF` (the source's own date of the count) · `OBSERVED_ON` (the row names none:
    /// the date the reference was observed).
    pub as_of_kind: &'static str,
    /// When it became knowable.
    pub available_at_ns: i64,
}

/// `{value, basis, as_of, as_of_kind, available_at_ns}` or `{missing, detail}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum SharesOutstanding {
    /// The count.
    Known(SharesFact),
    /// None.
    Missing(Missing),
}

impl SharesOutstanding {
    /// [`shares_outstanding`]'s answer for `ticker`, or `NO_TICKER` when the caller has none.
    pub fn of(fact: Option<SharesFact>, ticker: Option<&str>) -> SharesOutstanding {
        match (fact, ticker) {
            (Some(fact), _) => SharesOutstanding::Known(fact),
            (None, None) => SharesOutstanding::Missing(Missing::new(
                "NO_TICKER",
                "the symbol master names no US ticker for the instrument",
            )),
            (None, Some(ticker)) => SharesOutstanding::Missing(Missing::new(
                "SHARES_OUTSTANDING_UNKNOWN",
                format!(
                    "instrument_reference states no listed_shares for {ticker} knowable as of the instant"
                ),
            )),
        }
    }

    fn shares(&self) -> Option<f64> {
        match self {
            SharesOutstanding::Known(fact) => {
                Some(fact.value.raw as f64 / 10f64.powi(i32::from(fact.value.scale)))
            }
            SharesOutstanding::Missing(_) => None,
        }
    }
}

/// A data set whose parts are not in the lake yet, and the latest report date it can touch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CoverageGap {
    /// `YYYYqN`.
    pub data_set: String,
    /// Report dates on or before this may lack its filers.
    pub affects_report_dates_through: String,
}

/// From to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DateRange {
    /// Earliest.
    pub from: String,
    /// Latest.
    pub to: String,
}

/// How many funds (or holdings) are in each state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ChangeCounts {
    /// Held now, not at the previous report.
    pub new: i64,
    /// More.
    pub added: i64,
    /// Less.
    pub cut: i64,
    /// The same.
    pub unchanged: i64,
    /// Held at the previous report, not now.
    pub exited: i64,
    /// No previous report in the lake.
    pub first_seen: i64,
}

impl ChangeCounts {
    fn count(&mut self, status: &str) {
        match status {
            "NEW" => self.new += 1,
            "ADDED" => self.added += 1,
            "CUT" => self.cut += 1,
            "UNCHANGED" => self.unchanged += 1,
            "EXITED" => self.exited += 1,
            "FIRST_SEEN" => self.first_seen += 1,
            _ => {}
        }
    }
}

/// The lake's N-PORT filing index as one load: every `FILING` row and the data sets whose parts
/// are missing. Reused across requests until the contributions' generations move.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NportIndex {
    /// [`read_filings`].
    pub filings: Vec<Filing>,
    /// [`coverage_gaps`].
    pub gaps: Vec<(String, String)>,
}

impl NportIndex {
    /// Reads the index of the canonical lake `lake`.
    ///
    /// # Errors
    ///
    /// A partition that cannot be read or did not verify.
    pub fn load(lake: &Path) -> Result<NportIndex> {
        Ok(NportIndex {
            filings: read_filings(lake)?,
            gaps: coverage_gaps(lake)?,
        })
    }

    /// The index of the filings `keep` accepts ([`read_filings_where`]).
    ///
    /// # Errors
    ///
    /// As [`NportIndex::load`].
    pub fn load_where(
        lake: &Path,
        keep: impl Fn(&NportContributionRow<'_>) -> bool,
    ) -> Result<NportIndex> {
        Ok(NportIndex {
            filings: read_filings_where(lake, keep)?,
            gaps: coverage_gaps(lake)?,
        })
    }

    /// Every filing of the holders of `parts` (a stock's holders need each one's reports,
    /// with the stock or without it).
    ///
    /// # Errors
    ///
    /// As [`NportIndex::load`].
    pub fn for_holders(lake: &Path, parts: &[Part]) -> Result<NportIndex> {
        let holders: HashSet<&str> = parts.iter().map(|p| p.holder.as_str()).collect();
        NportIndex::load_where(lake, |row| holders.contains(row.holder_key))
    }

    /// Every filing of the funds `funds` (their own instrument ids).
    ///
    /// # Errors
    ///
    /// As [`NportIndex::load`].
    pub fn for_funds(lake: &Path, funds: &[&str]) -> Result<NportIndex> {
        NportIndex::load_where(lake, |row| {
            row.fund_instrument_id.is_some_and(|id| funds.contains(&id))
        })
    }

    fn coverage(&self) -> Vec<CoverageGap> {
        self.gaps
            .iter()
            .map(|(data_set, end)| CoverageGap {
                data_set: data_set.clone(),
                affects_report_dates_through: end.clone(),
            })
            .collect()
    }

    fn filing(&self, accession: &str) -> Option<&Filing> {
        self.filings.iter().find(|f| f.accession == accession)
    }
}

fn day(iso: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(iso, "%Y-%m-%d").ok()
}

fn utc_day(ns: i64) -> NaiveDate {
    chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(ns).date_naive()
}

/// The lag sentence: the latest report date, the data set's availability and the days between.
pub fn lag_sentence(
    latest_report: Option<&str>,
    latest_available_ns: i64,
    as_of_ns: i64,
) -> String {
    match latest_report.and_then(|r| day(r).map(|d| (r, d))) {
        Some((report, report_day)) => {
            let available = utc_day(latest_available_ns);
            format!(
                "가장 늦은 보고일 {report}, 데이터셋 공개 {available}. 보고일부터 공개까지 약 {}일 늦은 자료입니다.",
                (available - report_day).num_days()
            )
        }
        None => format!("{} 기준 공개된 N-PORT 보고가 없습니다.", utc_day(as_of_ns)),
    }
}

/// Compares two exact decimals.
fn compare((a, sa): (i64, u8), (b, sb): (i64, u8)) -> Ordering {
    let scale = sa.max(sb);
    let lift = |raw: i64, s: u8| i128::from(raw) * 10_i128.pow(u32::from(scale - s));
    lift(a, sa).cmp(&lift(b, sb))
}

fn add_to(sum: &mut DecimalSum, value: Exact) {
    match value.pair() {
        Some(pair) => sum.add_exact(pair, value.n),
        None if value.n > 0 => sum.add_out_of_range(value.n),
        None => {}
    }
}

/// `a − b` exactly.
fn difference(a: Exact, b: Exact) -> Exact {
    let mut sum = DecimalSum::default();
    add_to(&mut sum, a);
    add_to(
        &mut sum,
        Exact {
            raw: b.raw.map(i64::saturating_neg),
            ..b
        },
    );
    Exact::of_sum(&sum)
}

/// `ADDED` / `CUT` / `UNCHANGED` by the first pair both sides state.
fn direction(pairs: [(Exact, Exact); 2]) -> &'static str {
    let ordering = pairs
        .iter()
        .find_map(|(now, before)| Some(compare(now.pair()?, before.pair()?)))
        .unwrap_or(Ordering::Equal);
    match ordering {
        Ordering::Greater => "ADDED",
        Ordering::Less => "CUT",
        Ordering::Equal => "UNCHANGED",
    }
}

fn ratio(numerator: Option<f64>, denominator: Option<f64>) -> Option<f64> {
    match (numerator, denominator) {
        (Some(n), Some(d)) if d > 0.0 && n.is_finite() => Some(n / d),
        _ => None,
    }
}

// ── shares outstanding ──────────────────────────────────────────────────────────────────────

fn scaled(value: f64) -> Scaled {
    for scale in 0..=6u8 {
        let lifted = value * 10f64.powi(i32::from(scale));
        if (lifted - lifted.round()).abs() < 1e-6 {
            return Scaled {
                raw: lifted.round() as i64,
                scale,
            };
        }
    }
    Scaled {
        raw: (value * 1e6).round() as i64,
        scale: 6,
    }
}

/// When a reference row became knowable: its availability, else its ingest.
fn knowable(row: &ReferenceRow) -> i64 {
    row.available_at_ns.unwrap_or(row.ingested_at_ns)
}

/// The common count over any other declared basis over an undeclared row.
fn basis_tier(row: &ReferenceRow) -> u8 {
    match row.shares_basis.as_deref() {
        Some("SEC_COMMON_OUTSTANDING") => 2,
        Some(_) => 1,
        None => 0,
    }
}

/// The shares-outstanding fact of reference `rows` as of `as_of_ns` (module doc).
pub fn pick_shares(rows: &[ReferenceRow], as_of_ns: i64) -> Option<SharesFact> {
    let usable: Vec<&ReferenceRow> = rows
        .iter()
        .filter(|r| {
            knowable(r) <= as_of_ns
                && r.number("listed_shares")
                    .is_some_and(|v| v.is_finite() && v > 0.0)
        })
        .collect();
    // A declared basis over an undeclared one (`sec_facts_compact` states the count without its
    // kind; `sec_companyfacts_book` states the same count as `SEC_DILUTED_WAVG` with its date),
    // the common count over any other; the newest within a tier.
    let row = usable
        .iter()
        .copied()
        .max_by_key(|r| (basis_tier(r), r.as_of_date, r.revision, knowable(r)))?;
    Some(SharesFact {
        value: scaled(row.number("listed_shares")?),
        basis: row
            .shares_basis
            .clone()
            .unwrap_or_else(|| "UNDECLARED".to_string()),
        as_of: date_label(row.shares_as_of.unwrap_or(row.as_of_date)),
        as_of_kind: if row.shares_as_of.is_some() {
            "SHARES_AS_OF"
        } else {
            "OBSERVED_ON"
        },
        available_at_ns: knowable(row),
    })
}

/// The shares outstanding of US `ticker` as of `as_of_ns` from the analysis lake `analysis`
/// (module doc): one row-group-pruned read per month partition.
///
/// # Errors
///
/// A partition that cannot be read or did not verify.
pub fn shares_outstanding(
    analysis: &Path,
    ticker: &str,
    as_of_ns: i64,
) -> Result<Option<SharesFact>> {
    let today = utc_day(as_of_ns);
    let mut rows: Vec<ReferenceRow> = Vec::new();
    for back in 0..SHARES_REFERENCE_MONTHS {
        let Some(month) = today.checked_sub_months(Months::new(back)) else {
            continue;
        };
        let partition = format!("market=US/period={:04}-{:02}", month.year(), month.month());
        let dir = layout::partition_dir(analysis, INSTRUMENT_REFERENCE_DATASET, &partition)?;
        if layout::read_current(&dir)?.is_none() {
            continue;
        }
        let outcome = read_partition_where(
            analysis,
            INSTRUMENT_REFERENCE_DATASET,
            &partition,
            Verify::Sha256,
            StringEq {
                column: "instrument_id",
                value: ticker,
            },
        )?;
        if let Some(q) = outcome.quarantined.first() {
            return Err(invalid(format!(
                "{INSTRUMENT_REFERENCE_DATASET}/{partition}: {} did not verify ({})",
                q.path, q.reason
            )));
        }
        for batch in &outcome.batches {
            rows.extend(reference_rows(batch)?);
        }
    }
    Ok(pick_shares(&rows, as_of_ns))
}

// ── the stock model ─────────────────────────────────────────────────────────────────────────

/// One fund's position in one report.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Position {
    /// Report date.
    pub report_date: String,
    /// Filing date.
    pub filing_date: Option<String>,
    /// Why `filing_date` is `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filing_date_blank_reason: Option<BlankReason>,
    /// When the data set became knowable.
    pub available_at_ns: i64,
    /// The filing.
    pub accession: String,
    /// Shares (`UNIT` = `NS`).
    pub shares: Exact,
    /// Dollar value.
    pub value_usd: Exact,
    /// Holding rows.
    pub holdings_n: i64,
}

/// One fund in a stock's holders.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FundPosition {
    /// Series id, else `cik:<cik>`.
    pub holder_key: String,
    /// Its name.
    pub holder_name: Option<String>,
    /// Why `holder_name` is `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holder_name_blank_reason: Option<BlankReason>,
    /// Its own instrument id (an ETF's), when resolved.
    pub fund_instrument_id: Option<String>,
    /// Why `fund_instrument_id` is `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fund_instrument_id_blank_reason: Option<BlankReason>,
    /// Its display ticker, when resolved.
    pub ticker: Option<String>,
    /// Why `ticker` is `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ticker_blank_reason: Option<BlankReason>,
    /// `NEW` · `ADDED` · `CUT` · `UNCHANGED` · `EXITED` · `FIRST_SEEN`.
    pub status: &'static str,
    /// Its position in its latest report.
    pub current: Option<Position>,
    /// Why `current` is `null` (`EXITED`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_blank_reason: Option<BlankReason>,
    /// Its position in its previous report.
    pub previous: Option<Position>,
    /// Why `previous` is `null` (`NEW`: not held then · `FIRST_SEEN`: no previous report).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_blank_reason: Option<BlankReason>,
    /// Current shares − previous shares (a fund with a previous report).
    pub shares_change: Option<Exact>,
    /// Why `shares_change` is `null` (`FIRST_SEEN`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shares_change_blank_reason: Option<BlankReason>,
    /// Current shares / shares outstanding (0–1).
    pub pct_of_outstanding: Measured<f64>,
    /// Current value / the fund's net assets (0–1).
    pub weight_in_fund: Measured<f64>,
}

/// A stock's holdings summed over the current positions.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HoldersSummary {
    /// Funds holding it now.
    pub holders: i64,
    /// Their shares.
    pub shares: Exact,
    /// Their dollar value.
    pub value_usd: Exact,
    /// Their shares / shares outstanding (0–1).
    pub pct_of_outstanding: Measured<f64>,
    /// The ten largest funds' shares / all holding funds' shares (0–1).
    pub top10_share: Measured<f64>,
    /// 10,000 × Σ (sᵢ / S)² (0–10,000).
    pub hhi: Measured<i64>,
    /// The current positions' report dates.
    pub report_dates: Option<DateRange>,
    /// Why `report_dates` is `null` (no fund holds it now).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report_dates_blank_reason: Option<BlankReason>,
    /// The latest availability among them.
    pub latest_available_at_ns: i64,
    /// Funds per state.
    pub changes: ChangeCounts,
    /// Σ (current − previous) over the funds with a previous report.
    pub net_shares_change: Exact,
}

/// A stock's holdings for one report month.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MonthAggregate {
    /// `YYYY-MM`.
    pub report_month: String,
    /// Funds.
    pub holders: i64,
    /// Shares.
    pub shares: Exact,
    /// Dollar value.
    pub value_usd: Exact,
}

/// `ui.nport_stock_holders.v1`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StockHolders {
    /// [`STOCK_SCHEMA`].
    pub schema: &'static str,
    /// `US`.
    pub market: &'static str,
    /// The stock.
    pub instrument_id: String,
    /// The instant.
    pub as_of_ns: i64,
    /// The lag in words.
    pub lag: String,
    /// The data sets the sums cannot speak for yet.
    pub coverage_gaps: Vec<CoverageGap>,
    /// Shares outstanding, with its basis and date.
    pub shares_outstanding: SharesOutstanding,
    /// The current positions summed (every fund).
    pub summary: HoldersSummary,
    /// The funds before the limit.
    pub funds_total: i64,
    /// The funds holding it now by shares, then the funds that exited.
    pub funds: Vec<FundPosition>,
    /// Report month by report month, oldest first.
    pub by_report_month: Vec<MonthAggregate>,
}

/// A stock's holders as of `as_of_ns` (module doc) from the index, this stock's parts
/// ([`crate::nport::read_parts`]) and its shares outstanding; the first `funds_limit` funds.
pub fn stock_holders(
    index: &NportIndex,
    instrument_id: &str,
    parts: &[Part],
    shares_outstanding: SharesOutstanding,
    tickers: Tickers<'_>,
    as_of_ns: i64,
    funds_limit: usize,
) -> StockHolders {
    let live = latest_filings(&index.filings, as_of_ns);
    let by_accession: HashMap<&str, &Filing> = index
        .filings
        .iter()
        .map(|f| (f.accession.as_str(), f))
        .collect();
    // This stock's position per filing (a filing may list it under two tickers).
    let mut sums: HashMap<&str, (DecimalSum, DecimalSum, i64)> = HashMap::new();
    for part in parts {
        if part.instrument_id.as_deref() != Some(instrument_id) {
            continue;
        }
        let entry = sums.entry(part.accession.as_str()).or_default();
        add_to(&mut entry.0, Exact::of(part.shares));
        add_to(&mut entry.1, Exact::of(part.value));
        entry.2 += part.holdings_n;
    }
    let position = |accession: &str| -> Option<Position> {
        let (shares, value, holdings_n) = sums.get(accession)?;
        let filing = by_accession.get(accession)?;
        Some(Position {
            report_date: filing.report_date.clone(),
            filing_date: filing.filing_date.clone(),
            filing_date_blank_reason: blank_if(filing.filing_date.as_ref(), no_filing_date),
            available_at_ns: filing.available_at_ns,
            accession: accession.to_string(),
            shares: Exact::of_sum(shares),
            value_usd: Exact::of_sum(value),
            holdings_n: *holdings_n,
        })
    };
    let outstanding = shares_outstanding.shares();
    let pct = |shares: Exact| -> Measured<f64> {
        match (shares.as_f64(), outstanding) {
            (None, _) => Measured::missing("SHARES_UNKNOWN", "no share balance was a number"),
            (Some(_), None) => Measured::missing(
                "SHARES_OUTSTANDING_UNKNOWN",
                "no shares outstanding as of the instant",
            ),
            (Some(s), Some(o)) => ratio(Some(s), Some(o)).map_or_else(
                || {
                    Measured::missing(
                        "SHARES_OUTSTANDING_UNKNOWN",
                        "shares outstanding is not positive",
                    )
                },
                |value| Measured::Known { value },
            ),
        }
    };
    // Each holder's report dates with a live filing.
    let mut reports: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for ((holder, report), accession) in &live {
        reports
            .entry(holder.as_str())
            .or_default()
            .push((report.as_str(), accession.as_str()));
    }
    let mut funds: Vec<FundPosition> = Vec::new();
    for (holder, mut dated) in reports {
        dated.sort_unstable();
        let Some(&(_, latest)) = dated.last() else {
            continue;
        };
        let previous_accession = dated.len().checked_sub(2).map(|i| dated[i].1);
        let current = position(latest);
        let previous = previous_accession.and_then(&position);
        let status = match (&current, &previous, previous_accession) {
            (None, None, _) => continue,
            (Some(_), _, None) => "FIRST_SEEN",
            (Some(_), None, Some(_)) => "NEW",
            (None, Some(_), _) => "EXITED",
            (Some(now), Some(before), _) => direction([
                (now.shares, before.shares),
                (now.value_usd, before.value_usd),
            ]),
        };
        let filing = by_accession.get(latest);
        let shares_change = previous_accession.map(|_| {
            difference(
                current.as_ref().map(|p| p.shares).unwrap_or_default(),
                previous.as_ref().map(|p| p.shares).unwrap_or_default(),
            )
        });
        let net_assets = filing
            .and_then(|f| f.net_assets)
            .map(|(raw, scale)| raw as f64 / 10f64.powi(i32::from(scale)));
        let weight_in_fund = match current.as_ref().map(|p| p.value_usd.as_f64()) {
            None => Measured::missing("NOT_HELD", "exited"),
            Some(None) => Measured::missing("VALUE_UNKNOWN", "no dollar value was a number"),
            Some(value) => ratio(value, net_assets).map_or_else(
                || {
                    Measured::missing(
                        "NET_ASSETS_UNKNOWN",
                        "the filing states no positive net assets",
                    )
                },
                |value| Measured::Known { value },
            ),
        };
        let fund_instrument_id = filing.and_then(|f| f.fund_instrument_id.clone());
        let fund_instrument_id_blank_reason =
            blank_if(fund_instrument_id.as_ref(), no_fund_instrument);
        let ticker = fund_instrument_id.as_deref().and_then(tickers);
        let holder_name = filing.and_then(|f| f.holder_name.clone());
        funds.push(FundPosition {
            holder_key: holder.to_string(),
            holder_name_blank_reason: blank_if(holder_name.as_ref(), no_series_name),
            holder_name,
            ticker_blank_reason: ticker_reason(
                ticker.as_deref(),
                fund_instrument_id_blank_reason.as_ref(),
            ),
            ticker,
            fund_instrument_id,
            fund_instrument_id_blank_reason,
            status,
            pct_of_outstanding: current.as_ref().map_or_else(
                || Measured::missing("NOT_HELD", "exited"),
                |p| pct(p.shares),
            ),
            current_blank_reason: blank_if(current.as_ref(), exited_reason),
            current,
            // No previous report (`FIRST_SEEN`), or one without this stock (`NEW`).
            previous_blank_reason: blank_if(previous.as_ref(), || {
                if previous_accession.is_none() {
                    first_seen_reason()
                } else {
                    new_holding_reason()
                }
            }),
            previous,
            shares_change_blank_reason: blank_if(shares_change.as_ref(), first_seen_reason),
            shares_change,
            weight_in_fund,
        });
    }
    let shares_of = |p: &FundPosition| -> f64 {
        p.current
            .as_ref()
            .or(p.previous.as_ref())
            .and_then(|q| q.shares.as_f64())
            .unwrap_or(0.0)
    };
    funds.sort_by(|a, b| {
        a.current
            .is_none()
            .cmp(&b.current.is_none())
            .then_with(|| shares_of(b).total_cmp(&shares_of(a)))
            .then_with(|| a.holder_key.cmp(&b.holder_key))
    });
    // The summary over every fund's current position.
    let (mut shares, mut value, mut net) = (
        DecimalSum::default(),
        DecimalSum::default(),
        DecimalSum::default(),
    );
    let mut changes = ChangeCounts::default();
    let mut held: Vec<f64> = Vec::new();
    let mut range: Option<(String, String)> = None;
    let mut latest_available = 0;
    for fund in &funds {
        changes.count(fund.status);
        if let Some(change) = fund.shares_change {
            add_to(&mut net, change);
        }
        let Some(now) = &fund.current else {
            continue;
        };
        add_to(&mut shares, now.shares);
        add_to(&mut value, now.value_usd);
        if let Some(s) = now.shares.as_f64() {
            held.push(s);
        }
        let report = &now.report_date;
        range = Some(match range {
            None => (report.clone(), report.clone()),
            Some((from, to)) => (from.min(report.clone()), to.max(report.clone())),
        });
        latest_available = latest_available.max(now.available_at_ns);
    }
    held.sort_by(|a, b| b.total_cmp(a));
    let total: f64 = held.iter().sum();
    let (top10_share, hhi) = if total > 0.0 {
        (
            Measured::Known {
                value: held.iter().take(10).sum::<f64>() / total,
            },
            Measured::Known {
                value: (held.iter().map(|s| (s / total).powi(2)).sum::<f64>() * 10_000.0).round()
                    as i64,
            },
        )
    } else {
        (
            Measured::missing("NO_SHARES", "no current position states shares"),
            Measured::missing("NO_SHARES", "no current position states shares"),
        )
    };
    let shares_sum = Exact::of_sum(&shares);
    let lag = lag_sentence(
        range.as_ref().map(|r| r.1.as_str()),
        latest_available,
        as_of_ns,
    );
    let summary = HoldersSummary {
        holders: funds.iter().filter(|f| f.current.is_some()).count() as i64,
        shares: shares_sum,
        value_usd: Exact::of_sum(&value),
        pct_of_outstanding: pct(shares_sum),
        top10_share,
        hhi,
        report_dates_blank_reason: blank_if(range.as_ref(), || {
            BlankReason::not_applicable("최신 보고에 이 종목을 든 펀드 없음")
        }),
        report_dates: range.map(|(from, to)| DateRange { from, to }),
        latest_available_at_ns: latest_available,
        changes,
        net_shares_change: Exact::of_sum(&net),
    };
    // Month by month over every live filing.
    let mut months: BTreeMap<String, (HashSet<String>, DecimalSum, DecimalSum)> = BTreeMap::new();
    for ((_, report_date), sum) in aggregate(parts, &live) {
        let entry = months
            .entry(report_date.get(..7).unwrap_or_default().to_string())
            .or_default();
        entry.0.extend(sum.parts.iter().map(|p| p.holder.clone()));
        add_to(&mut entry.1, Exact::of(sum.shares));
        add_to(&mut entry.2, Exact::of(sum.value));
    }
    let by_report_month = months
        .into_iter()
        .map(|(report_month, (holders, shares, value))| MonthAggregate {
            report_month,
            holders: holders.len() as i64,
            shares: Exact::of_sum(&shares),
            value_usd: Exact::of_sum(&value),
        })
        .collect();
    let funds_total = funds.len() as i64;
    funds.truncate(funds_limit);
    StockHolders {
        schema: STOCK_SCHEMA,
        market: "US",
        instrument_id: instrument_id.to_string(),
        as_of_ns,
        lag,
        coverage_gaps: index.coverage(),
        shares_outstanding,
        summary,
        funds_total,
        funds,
        by_report_month,
    }
}

// ── the fund model ──────────────────────────────────────────────────────────────────────────

/// One holding edge of a fund, owned (read from `relations.v1` `sec_nport`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FundEdge {
    /// The filing.
    pub accession: String,
    /// `nport_series:<id>`.
    pub holder: String,
    /// The fund's name (`series_name`).
    pub holder_name: Option<String>,
    /// Report date.
    pub report_date: String,
    /// Filing date.
    pub filing_date: Option<String>,
    /// When it became knowable.
    pub available_at_ns: i64,
    /// `dst_instrument_id`, else `dst_node`.
    pub key: String,
    /// The holding's id.
    pub instrument_id: Option<String>,
    /// The issuer's name.
    pub issuer_name: Option<String>,
    /// Percent of net assets.
    pub weight: Option<(i64, u8)>,
    /// Dollar value.
    pub value: Option<(i64, u8)>,
    /// Balance.
    pub balance: Option<(i64, u8)>,
    /// `NS`, `PA`, …
    pub unit: Option<String>,
    /// `EC`, `DBT`, …
    pub asset_cat: Option<String>,
    /// `Long` · `Short` · `N/A`.
    pub payoff: Option<String>,
}

fn attr(attrs: &serde_json::Map<String, serde_json::Value>, key: &str) -> Option<String> {
    attrs
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
}

/// A `sec_nport` edge as the fund model reads it.
pub fn fund_edge(row: &RelationRow<'_>) -> Option<FundEdge> {
    let filing = edge_filing(row)?;
    let attrs: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(row.attrs_json).ok()?;
    Some(FundEdge {
        accession: filing.accession,
        holder: filing.holder,
        holder_name: attr(&attrs, "series_name"),
        report_date: filing.report_date,
        filing_date: filing.filing_date,
        available_at_ns: filing.available_at_ns,
        key: row.dst_instrument_id.unwrap_or(row.dst_node).to_string(),
        instrument_id: row.dst_instrument_id.map(str::to_string),
        issuer_name: attr(&attrs, "issuer_name").or_else(|| attr(&attrs, "issuer_title")),
        weight: row.weight_raw.zip(row.weight_scale),
        value: attr(&attrs, "currency_value").and_then(|v| exact_decimal(&v)),
        balance: attr(&attrs, "balance").and_then(|v| exact_decimal(&v)),
        unit: attr(&attrs, "unit"),
        asset_cat: attr(&attrs, "asset_cat"),
        payoff: attr(&attrs, "payoff_profile"),
    })
}

/// The filing quarters a fund view of `fund_instrument_id` as of `as_of_ns` reads: the quarters
/// its two latest live reports were filed in (the index's `FILING` rows), and every data set
/// whose parts are missing (its filings there are not in the index). A fund the index names no
/// filing of reads the missing data sets alone: a quarter's edges and parts are written by one
/// run from one fund table, so where the parts name no filing of the fund its edges hold none.
/// `None` = every quarter (a selected filing has no filing date).
pub fn fund_quarters(
    index: &NportIndex,
    fund_instrument_id: &str,
    as_of_ns: i64,
) -> Option<BTreeSet<String>> {
    let mine: Vec<&Filing> = index
        .filings
        .iter()
        .filter(|f| f.fund_instrument_id.as_deref() == Some(fund_instrument_id))
        .collect();
    let mut quarters: BTreeSet<String> = index.gaps.iter().map(|(q, _)| q.clone()).collect();
    if mine.is_empty() {
        return Some(quarters);
    }
    let by_accession: HashMap<&str, &Filing> =
        mine.iter().map(|f| (f.accession.as_str(), *f)).collect();
    let mut reports: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for ((holder, report), accession) in latest_filings(mine.iter().copied(), as_of_ns) {
        reports.entry(holder).or_default().push((report, accession));
    }
    for dated in reports.values_mut() {
        dated.sort();
        for (_, accession) in dated.iter().rev().take(2) {
            let filed = by_accession
                .get(accession.as_str())?
                .filing_date
                .as_deref()?;
            quarters.insert(quarter_of_date(filed)?);
        }
    }
    Some(quarters)
}

/// The edges of the fund `fund_instrument_id` in the canonical lake's live `sec_nport` quarter
/// partitions (`quarters` of them; `None` = all): a row-group-pruned read of the fund's rows.
///
/// # Errors
///
/// A partition that cannot be read or did not verify.
pub fn fund_edges(
    lake: &Path,
    fund_instrument_id: &str,
    quarters: Option<&BTreeSet<String>>,
) -> Result<Vec<FundEdge>> {
    let mut out = Vec::new();
    for partition in quarter_partitions(lake, RELATIONS_DATASET)? {
        let label = partition.rsplit("period=").next().unwrap_or_default();
        if quarters.is_some_and(|q| !q.contains(label)) {
            continue;
        }
        let outcome = read_partition_where(
            lake,
            RELATIONS_DATASET,
            &partition,
            Verify::Sha256,
            StringEq {
                column: "src_instrument_id",
                value: fund_instrument_id,
            },
        )?;
        if let Some(q) = outcome.quarantined.first() {
            return Err(invalid(format!(
                "{partition}: {} did not verify ({})",
                q.path, q.reason
            )));
        }
        for batch in &outcome.batches {
            visit_relation_rows(batch, |row| {
                if let Some(edge) = fund_edge(row) {
                    out.push(edge);
                }
                Ok(())
            })
            .map_err(|e| invalid(format!("{partition}: {e}")))?;
        }
    }
    Ok(out)
}

/// [`fund_edges`] over [`fund_quarters`].
///
/// # Errors
///
/// As [`fund_edges`].
pub fn load_fund_edges(
    lake: &Path,
    index: &NportIndex,
    fund_instrument_id: &str,
    as_of_ns: i64,
) -> Result<Vec<FundEdge>> {
    fund_edges(
        lake,
        fund_instrument_id,
        fund_quarters(index, fund_instrument_id, as_of_ns).as_ref(),
    )
}

/// A report of a fund.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReportRef {
    /// Report date.
    pub report_date: String,
    /// Filing date.
    pub filing_date: Option<String>,
    /// Why `filing_date` is `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filing_date_blank_reason: Option<BlankReason>,
    /// When the data set became knowable.
    pub available_at_ns: i64,
    /// The filing.
    pub accession: String,
    /// The fund's net assets.
    pub net_assets_usd: Measured<Scaled>,
}

/// One holding of a fund.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FundHolding {
    /// `instrument_id`, else the issuer's node (`cusip:` · `isin:` · `lei:` · `name:`).
    pub key: String,
    /// The holding's id.
    pub instrument_id: Option<String>,
    /// Why `instrument_id` is `null` (not an instrument — debt, loans, … — or an issuer id
    /// that did not resolve).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instrument_id_blank_reason: Option<BlankReason>,
    /// Its display ticker, when resolved.
    pub ticker: Option<String>,
    /// Why `ticker` is `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ticker_blank_reason: Option<BlankReason>,
    /// The issuer.
    pub issuer_name: Option<String>,
    /// Why `issuer_name` is `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issuer_name_blank_reason: Option<BlankReason>,
    /// Percent of net assets (`PERCENTAGE`, as printed; lots of one key summed).
    pub weight_pct: Exact,
    /// Why `weight_pct.raw` is `null` (`EXITED`: not in the latest report · else not a number).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight_pct_blank_reason: Option<BlankReason>,
    /// At the previous report.
    pub weight_pct_previous: Option<Exact>,
    /// Why `weight_pct_previous` is `null` (`NEW`: not held then · `FIRST_SEEN`: no previous
    /// report).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight_pct_previous_blank_reason: Option<BlankReason>,
    /// Dollar value.
    pub value_usd: Exact,
    /// Balance (in `unit`).
    pub shares: Exact,
    /// Its unit.
    pub unit: Option<String>,
    /// Why `unit` is `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit_blank_reason: Option<BlankReason>,
    /// Asset category.
    pub asset_cat: Option<String>,
    /// Why `asset_cat` is `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset_cat_blank_reason: Option<BlankReason>,
    /// `NEW` · `ADDED` · `CUT` · `UNCHANGED` · `EXITED` · `FIRST_SEEN`.
    pub status: &'static str,
}

/// `ui.nport_fund.v1`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FundView {
    /// [`FUND_SCHEMA`].
    pub schema: &'static str,
    /// `US`.
    pub market: &'static str,
    /// The fund.
    pub fund_instrument_id: String,
    /// Its display ticker.
    pub ticker: Option<String>,
    /// Why `ticker` is `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ticker_blank_reason: Option<BlankReason>,
    /// `nport_series:<id>` (`null` only with `missing`).
    pub holder_key: Option<String>,
    /// Why `holder_key` is `null` (`missing`'s cause).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holder_key_blank_reason: Option<BlankReason>,
    /// Its name.
    pub holder_name: Option<String>,
    /// Why `holder_name` is `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holder_name_blank_reason: Option<BlankReason>,
    /// The instant.
    pub as_of_ns: i64,
    /// The lag in words.
    pub lag: String,
    /// Its latest report as of the instant.
    pub report: Option<ReportRef>,
    /// Why `report` is `null` (`missing`'s cause).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report_blank_reason: Option<BlankReason>,
    /// The report before.
    pub previous_report: Option<ReportRef>,
    /// Why `previous_report` is `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_report_blank_reason: Option<BlankReason>,
    /// Holdings in the latest report.
    pub holdings_n: i64,
    /// The largest by weight.
    pub top: Vec<FundHolding>,
    /// Their weights summed (percent).
    pub top_weight_sum_pct: Exact,
    /// Holdings per state.
    pub changes: ChangeCounts,
    /// The largest |weight change|s (exits included).
    pub movers: Vec<FundHolding>,
    /// Why there is nothing to show.
    pub missing: Option<Missing>,
}

impl FundView {
    fn empty(
        fund_instrument_id: &str,
        ticker: Option<String>,
        as_of_ns: i64,
        missing: Missing,
    ) -> FundView {
        let why = BlankReason::of_missing(&missing);
        FundView {
            schema: FUND_SCHEMA,
            market: "US",
            fund_instrument_id: fund_instrument_id.to_string(),
            ticker_blank_reason: blank_if(ticker.as_ref(), no_ticker_reason),
            ticker,
            holder_key: None,
            holder_key_blank_reason: Some(why.clone()),
            holder_name: None,
            holder_name_blank_reason: Some(why.clone()),
            as_of_ns,
            lag: lag_sentence(None, 0, as_of_ns),
            report: None,
            report_blank_reason: Some(why.clone()),
            previous_report: None,
            previous_report_blank_reason: Some(why),
            holdings_n: 0,
            top: Vec::new(),
            top_weight_sum_pct: Exact::default(),
            changes: ChangeCounts::default(),
            movers: Vec::new(),
            missing: Some(missing),
        }
    }

    /// The answer for an instrument whose master class is stated and is not a fund.
    pub fn not_a_fund(
        fund_instrument_id: &str,
        ticker: Option<String>,
        class: &str,
        as_of_ns: i64,
    ) -> FundView {
        FundView::empty(
            fund_instrument_id,
            ticker,
            as_of_ns,
            Missing::new(
                "NOT_A_FUND",
                format!("the symbol master states class {class}, not a fund"),
            ),
        )
    }
}

/// One report's holdings by key (lots of one key summed).
fn holdings_of<'a>(
    edges: impl Iterator<Item = &'a FundEdge>,
    tickers: Tickers<'_>,
) -> BTreeMap<String, FundHolding> {
    let mut sums: BTreeMap<&'a str, (DecimalSum, DecimalSum, DecimalSum, &'a FundEdge)> =
        BTreeMap::new();
    for edge in edges {
        let entry = sums.entry(edge.key.as_str()).or_insert_with(|| {
            (
                DecimalSum::default(),
                DecimalSum::default(),
                DecimalSum::default(),
                edge,
            )
        });
        for (sum, value) in [
            (&mut entry.0, edge.weight),
            (&mut entry.1, edge.value),
            (&mut entry.2, edge.balance),
        ] {
            if let Some(value) = value {
                sum.add_exact(value, 1);
            }
        }
    }
    sums.into_iter()
        .map(|(key, (weight, value, balance, edge))| {
            let instrument_id_blank_reason = instrument_reason(
                edge.instrument_id.as_deref(),
                edge.asset_cat.as_deref(),
                key,
            );
            let ticker = edge.instrument_id.as_deref().and_then(tickers);
            let weight_pct = Exact::of_sum(&weight);
            (
                key.to_string(),
                FundHolding {
                    key: key.to_string(),
                    instrument_id: edge.instrument_id.clone(),
                    ticker_blank_reason: ticker_reason(
                        ticker.as_deref(),
                        instrument_id_blank_reason.as_ref(),
                    ),
                    instrument_id_blank_reason,
                    ticker,
                    issuer_name: edge.issuer_name.clone(),
                    issuer_name_blank_reason: blank_if(edge.issuer_name.as_ref(), || {
                        unstated("발행사 이름", "N-PORT 보유 행 issuer_name")
                    }),
                    weight_pct_blank_reason: blank_if(weight_pct.raw.as_ref(), || {
                        unstated("숫자로 된 비중(순자산 대비 %)", "N-PORT 보유 행 PERCENTAGE")
                    }),
                    weight_pct,
                    // The report has no previous one until the caller compares (`FIRST_SEEN`).
                    weight_pct_previous: None,
                    weight_pct_previous_blank_reason: Some(first_seen_reason()),
                    value_usd: Exact::of_sum(&value),
                    shares: Exact::of_sum(&balance),
                    unit: edge.unit.clone(),
                    unit_blank_reason: blank_if(edge.unit.as_ref(), || {
                        unstated("수량 단위", "N-PORT 보유 행 unit")
                    }),
                    asset_cat: edge.asset_cat.clone(),
                    asset_cat_blank_reason: blank_if(edge.asset_cat.as_ref(), || {
                        unstated("자산 분류(asset_cat)", "N-PORT 보유 행 asset_cat")
                    }),
                    status: "FIRST_SEEN",
                },
            )
        })
        .collect()
}

/// The live reports of a fund's edges as of `as_of_ns`, oldest first: (report date, accession).
fn live_reports(edges: &[FundEdge], as_of_ns: i64) -> Vec<(String, String)> {
    let mut seen: HashMap<&str, Filing> = HashMap::new();
    for edge in edges {
        seen.entry(edge.accession.as_str())
            .or_insert_with(|| Filing {
                holder: edge.holder.clone(),
                report_date: edge.report_date.clone(),
                filing_date: edge.filing_date.clone(),
                accession: edge.accession.clone(),
                available_at_ns: edge.available_at_ns,
                ..Filing::default()
            });
    }
    let mut reports: Vec<(String, String)> = latest_filings(seen.values(), as_of_ns)
        .into_iter()
        .map(|((_, report), accession)| (report, accession))
        .collect();
    reports.sort();
    reports
}

fn report_ref(accession: &str, edges: &[FundEdge], index: &NportIndex) -> Option<ReportRef> {
    let edge = edges.iter().find(|e| e.accession == accession)?;
    Some(ReportRef {
        report_date: edge.report_date.clone(),
        filing_date: edge.filing_date.clone(),
        filing_date_blank_reason: blank_if(edge.filing_date.as_ref(), no_filing_date),
        available_at_ns: edge.available_at_ns,
        accession: accession.to_string(),
        net_assets_usd: index
            .filing(accession)
            .and_then(|f| f.net_assets)
            .map_or_else(
                || {
                    Measured::missing(
                        "NET_ASSETS_UNKNOWN",
                        "the filing's net assets are not in the lake",
                    )
                },
                |(raw, scale)| Measured::Known {
                    value: Scaled { raw, scale },
                },
            ),
    })
}

fn weight_f64(holding: &FundHolding) -> f64 {
    holding.weight_pct.as_f64().unwrap_or(0.0)
}

/// A fund's composition as of `as_of_ns` (module doc) from its edges ([`load_fund_edges`]):
/// the `top_n` largest holdings and movers.
pub fn fund_view(
    index: &NportIndex,
    fund_instrument_id: &str,
    edges: &[FundEdge],
    tickers: Tickers<'_>,
    as_of_ns: i64,
    top_n: usize,
) -> FundView {
    let ticker = tickers(fund_instrument_id);
    let reports = live_reports(edges, as_of_ns);
    let Some((latest_date, latest)) = reports.last().cloned() else {
        return FundView::empty(
            fund_instrument_id,
            ticker,
            as_of_ns,
            Missing::new(
                "NO_EDGES_FOR_FUND",
                "no N-PORT holdings of this fund are knowable as of the instant (its class \
                 ticker did not resolve, or it filed none)",
            ),
        );
    };
    let previous = reports.len().checked_sub(2).map(|i| reports[i].1.clone());
    let now = holdings_of(edges.iter().filter(|e| e.accession == latest), tickers);
    let before = previous
        .as_ref()
        .map(|p| holdings_of(edges.iter().filter(|e| e.accession == *p), tickers));
    let report = report_ref(&latest, edges, index);
    let latest_edge = edges.iter().find(|e| e.accession == latest);
    let mut changes = ChangeCounts::default();
    let mut current: Vec<FundHolding> = Vec::new();
    for (key, holding) in &now {
        let mut holding = holding.clone();
        let prior = before.as_ref().and_then(|b| b.get(key));
        holding.weight_pct_previous = prior.map(|p| p.weight_pct);
        holding.status = match (&before, prior) {
            (None, _) => "FIRST_SEEN",
            (Some(_), None) => "NEW",
            (Some(_), Some(p)) => direction([
                (holding.shares, p.shares),
                (holding.weight_pct, p.weight_pct),
            ]),
        };
        holding.weight_pct_previous_blank_reason = match (&before, prior) {
            (None, _) => Some(first_seen_reason()),
            (Some(_), None) => Some(new_holding_reason()),
            (Some(_), Some(_)) => None,
        };
        changes.count(holding.status);
        current.push(holding);
    }
    let mut gone: Vec<FundHolding> = Vec::new();
    for (key, prior) in before.iter().flatten() {
        if !now.contains_key(key) {
            let mut holding = prior.clone();
            holding.weight_pct_previous = Some(prior.weight_pct);
            holding.weight_pct_previous_blank_reason = None;
            holding.weight_pct = Exact::default();
            holding.weight_pct_blank_reason = Some(exited_reason());
            holding.status = "EXITED";
            changes.count("EXITED");
            gone.push(holding);
        }
    }
    current.sort_by(|a, b| {
        weight_f64(b)
            .total_cmp(&weight_f64(a))
            .then_with(|| a.key.cmp(&b.key))
    });
    let mut top_sum = DecimalSum::default();
    for holding in current.iter().take(top_n) {
        add_to(&mut top_sum, holding.weight_pct);
    }
    let delta = |h: &FundHolding| {
        (weight_f64(h)
            - h.weight_pct_previous
                .and_then(|p| p.as_f64())
                .unwrap_or(0.0))
        .abs()
    };
    let mut movers: Vec<FundHolding> = current
        .iter()
        .filter(|h| h.status != "FIRST_SEEN" && h.status != "UNCHANGED")
        .chain(gone.iter())
        .cloned()
        .collect();
    movers.sort_by(|a, b| {
        delta(b)
            .total_cmp(&delta(a))
            .then_with(|| a.key.cmp(&b.key))
    });
    movers.truncate(top_n);
    let holdings_n = current.len() as i64;
    current.truncate(top_n);
    let holder_key = latest_edge.map(|e| e.holder.clone());
    let holder_name = index
        .filing(&latest)
        .and_then(|f| f.holder_name.clone())
        .or_else(|| latest_edge.and_then(|e| e.holder_name.clone()));
    let previous_report = previous
        .as_deref()
        .and_then(|p| report_ref(p, edges, index));
    FundView {
        schema: FUND_SCHEMA,
        market: "US",
        fund_instrument_id: fund_instrument_id.to_string(),
        ticker_blank_reason: blank_if(ticker.as_ref(), no_ticker_reason),
        ticker,
        // The latest report's edge is there (its accession came from the edges).
        holder_key_blank_reason: blank_if(holder_key.as_ref(), || {
            unstated("시리즈 키", "N-PORT 보유 간선 holder")
        }),
        holder_key,
        holder_name_blank_reason: blank_if(holder_name.as_ref(), no_series_name),
        holder_name,
        as_of_ns,
        lag: lag_sentence(
            Some(&latest_date),
            report.as_ref().map_or(0, |r| r.available_at_ns),
            as_of_ns,
        ),
        previous_report_blank_reason: blank_if(previous_report.as_ref(), first_seen_reason),
        previous_report,
        report_blank_reason: blank_if(report.as_ref(), || {
            unstated("최신 보고의 제출 행", "N-PORT 보유 간선")
        }),
        report,
        holdings_n,
        top: current,
        top_weight_sum_pct: Exact::of_sum(&top_sum),
        changes,
        movers,
        missing: None,
    }
}

// ── the overlap model ───────────────────────────────────────────────────────────────────────

/// One holding both funds hold.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OverlapRow {
    /// The key.
    pub key: String,
    /// The holding's id.
    pub instrument_id: Option<String>,
    /// Why `instrument_id` is `null` (not an instrument — debt, loans, … — or an issuer id
    /// that did not resolve).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instrument_id_blank_reason: Option<BlankReason>,
    /// Its display ticker.
    pub ticker: Option<String>,
    /// Why `ticker` is `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ticker_blank_reason: Option<BlankReason>,
    /// The issuer.
    pub issuer_name: Option<String>,
    /// Why `issuer_name` is `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issuer_name_blank_reason: Option<BlankReason>,
    /// Weight in fund a (percent).
    pub weight_a: Exact,
    /// Weight in fund b (percent).
    pub weight_b: Exact,
}

/// One fund of a pair.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OverlapSide {
    /// The fund.
    pub fund_instrument_id: String,
    /// Its display ticker.
    pub ticker: Option<String>,
    /// Why `ticker` is `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ticker_blank_reason: Option<BlankReason>,
    /// Its name.
    pub holder_name: Option<String>,
    /// Why `holder_name` is `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holder_name_blank_reason: Option<BlankReason>,
    /// The report compared.
    pub report: Option<ReportRef>,
    /// Why `report` is `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report_blank_reason: Option<BlankReason>,
    /// Its `Long` holdings in that report.
    pub long_holdings_n: i64,
}

/// `ui.nport_fund_overlap.v1`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Overlap {
    /// [`OVERLAP_SCHEMA`].
    pub schema: &'static str,
    /// `US`.
    pub market: &'static str,
    /// The instant.
    pub as_of_ns: i64,
    /// Fund a.
    pub a: OverlapSide,
    /// Fund b.
    pub b: OverlapSide,
    /// Σ min(weightₐ, weight_b) over the common holdings (percent, exact).
    pub weighted_overlap_pct: Measured<Exact>,
    /// Common holdings / the smaller fund's holdings (0–1).
    pub count_overlap: Measured<f64>,
    /// Holdings both hold.
    pub common_n: i64,
    /// The common holdings, largest min weight first.
    pub common: Vec<OverlapRow>,
}

/// One side of [`fund_overlap`]: the fund, and its latest report's `Long` holdings.
fn overlap_side(
    index: &NportIndex,
    id: &str,
    edges: &[FundEdge],
    tickers: Tickers<'_>,
    as_of_ns: i64,
) -> (OverlapSide, Option<BTreeMap<String, FundHolding>>) {
    let latest = live_reports(edges, as_of_ns)
        .pop()
        .map(|(_, accession)| accession);
    let holdings = latest.as_ref().map(|accession| {
        holdings_of(
            edges
                .iter()
                .filter(|e| e.accession == *accession && e.payoff.as_deref() == Some("Long")),
            tickers,
        )
    });
    let holder_name = latest.as_deref().and_then(|accession| {
        index
            .filing(accession)
            .and_then(|f| f.holder_name.clone())
            .or_else(|| {
                edges
                    .iter()
                    .find(|e| e.accession == accession)
                    .and_then(|e| e.holder_name.clone())
            })
    });
    let ticker = tickers(id);
    let report = latest.as_deref().and_then(|a| report_ref(a, edges, index));
    let no_report = || {
        BlankReason::unjudgeable(
            "그 시점까지 알 수 있는 이 펀드의 N-PORT 보고 없음",
            "N-PORT 보유 간선",
            "없음",
        )
    };
    (
        OverlapSide {
            fund_instrument_id: id.to_string(),
            ticker_blank_reason: blank_if(ticker.as_ref(), no_ticker_reason),
            ticker,
            holder_name_blank_reason: blank_if(holder_name.as_ref(), || {
                if latest.is_some() {
                    no_series_name()
                } else {
                    no_report()
                }
            }),
            holder_name,
            report_blank_reason: blank_if(report.as_ref(), no_report),
            report,
            long_holdings_n: holdings.as_ref().map_or(0, |h| h.len() as i64),
        },
        holdings,
    )
}

/// Two funds' overlap as of `as_of_ns` over their latest reports' `Long` holdings (module doc).
pub fn fund_overlap(
    index: &NportIndex,
    (a_id, a_edges): (&str, &[FundEdge]),
    (b_id, b_edges): (&str, &[FundEdge]),
    tickers: Tickers<'_>,
    as_of_ns: i64,
    top_n: usize,
) -> Overlap {
    let (a, a_holdings) = overlap_side(index, a_id, a_edges, tickers, as_of_ns);
    let (b, b_holdings) = overlap_side(index, b_id, b_edges, tickers, as_of_ns);
    let mut overlap = Overlap {
        schema: OVERLAP_SCHEMA,
        market: "US",
        as_of_ns,
        a,
        b,
        weighted_overlap_pct: Measured::missing(
            "NO_REPORT",
            "a fund has no report as of the instant",
        ),
        count_overlap: Measured::missing("NO_REPORT", "a fund has no report as of the instant"),
        common_n: 0,
        common: Vec::new(),
    };
    let (Some(a), Some(b)) = (a_holdings, b_holdings) else {
        return overlap;
    };
    let smaller = a.len().min(b.len());
    if smaller == 0 {
        let missing = Missing::new(
            "NO_LONG_HOLDINGS",
            "a fund has no Long holdings in its report",
        );
        overlap.weighted_overlap_pct = Measured::Missing(missing.clone());
        overlap.count_overlap = Measured::Missing(missing);
        return overlap;
    }
    let mut weighted = DecimalSum::default();
    for (key, holding_a) in &a {
        let Some(holding_b) = b.get(key) else {
            continue;
        };
        if let (Some(wa), Some(wb)) = (holding_a.weight_pct.pair(), holding_b.weight_pct.pair()) {
            weighted.add_exact(
                if compare(wa, wb) == Ordering::Greater {
                    wb
                } else {
                    wa
                },
                1,
            );
        }
        overlap.common.push(OverlapRow {
            key: key.clone(),
            instrument_id: holding_a.instrument_id.clone(),
            instrument_id_blank_reason: holding_a.instrument_id_blank_reason.clone(),
            ticker: holding_a.ticker.clone(),
            ticker_blank_reason: holding_a.ticker_blank_reason.clone(),
            issuer_name: holding_a.issuer_name.clone(),
            issuer_name_blank_reason: holding_a.issuer_name_blank_reason.clone(),
            weight_a: holding_a.weight_pct,
            weight_b: holding_b.weight_pct,
        });
    }
    // No common holding: no weight to sum — said as its cause, not as an empty sum (the count
    // overlap is a known 0).
    overlap.weighted_overlap_pct = if overlap.common.is_empty() {
        Measured::missing(
            "NO_COMMON_HOLDINGS",
            "겹치는 보유 0건 — 두 펀드의 매수(Long) 보유에 같은 종목이 없음",
        )
    } else {
        Measured::Known {
            value: Exact::of_sum(&weighted),
        }
    };
    overlap.count_overlap = Measured::Known {
        value: overlap.common.len() as f64 / smaller as f64,
    };
    overlap.common_n = overlap.common.len() as i64;
    let least = |row: &OverlapRow| {
        row.weight_a
            .as_f64()
            .unwrap_or(0.0)
            .min(row.weight_b.as_f64().unwrap_or(0.0))
    };
    overlap.common.sort_by(|x, y| {
        least(y)
            .total_cmp(&least(x))
            .then_with(|| x.key.cmp(&y.key))
    });
    overlap.common.truncate(top_n);
    overlap
}

/// The symbol master's provider the US tickers resolve as.
pub const SYMBOL_PROVIDER: &str = "kis";

/// The US ticker of `id` at `at_ns`: its US listing valid then (of two, the one that started
/// last).
pub fn us_ticker_at(master: &stock_symbol::SymbolMaster, id: &str, at_ns: i64) -> Option<String> {
    let id = stock_symbol::CanonicalId::parse(id).ok()?;
    master
        .listings_of(&id)
        .into_iter()
        .filter(|listing| {
            listing
                .venue()
                .is_some_and(|venue| venue.market() == stock_domain::market::MarketId::Us)
                && listing.is_valid_at(at_ns)
        })
        .max_by_key(|listing| listing.valid_from_ns())
        .map(|listing| listing.symbol().to_string())
}

/// [`load_stock_holders`] of US `ticker`, resolved through the canonical lake's US symbol master
/// at `as_of_ns` (tickers of the funds likewise); `None` when the master does not know it then.
///
/// # Errors
///
/// The master or a partition that cannot be read.
pub fn load_stock_holders_by_ticker(
    lakes: Lakes<'_>,
    ticker: &str,
    as_of_ns: i64,
    funds_limit: usize,
) -> Result<Option<StockHolders>> {
    use stock_symbol::Resolver;

    let master = stock_symbol::arrow_io::load_committed_cached(
        lakes.canonical,
        stock_domain::market::MarketId::Us,
    )
    .map_err(|e| invalid(format!("US symbol master: {e}")))?;
    let Some(id) = master
        .resolve(&stock_symbol::ResolveQuery::any_venue(
            SYMBOL_PROVIDER,
            ticker,
            as_of_ns,
        ))
        .instrument()
        .map(|id| id.as_str().to_string())
    else {
        return Ok(None);
    };
    let tickers = |id: &str| us_ticker_at(&master, id, as_of_ns);
    load_stock_holders(lakes, &id, Some(ticker), &tickers, as_of_ns, funds_limit).map(Some)
}

// ── loaders (the desk's routes) ─────────────────────────────────────────────────────────────

/// The lakes the models read: the canonical lake (`relations.v1`, `nport_contributions.v1`)
/// and the analysis lake (`instrument_reference`).
#[derive(Clone, Copy, Debug)]
pub struct Lakes<'a> {
    /// `…/lake/canonical`.
    pub canonical: &'a Path,
    /// The analysis lake root.
    pub analysis: &'a Path,
}

/// [`stock_holders`] read from the lakes: the stock's parts, its holders' filings and, by
/// `ticker` (its US symbol; `None` = `NO_TICKER`), its shares outstanding.
///
/// # Errors
///
/// A partition that cannot be read or did not verify.
pub fn load_stock_holders(
    lakes: Lakes<'_>,
    instrument_id: &str,
    ticker: Option<&str>,
    tickers: Tickers<'_>,
    as_of_ns: i64,
    funds_limit: usize,
) -> Result<StockHolders> {
    let parts = read_parts(lakes.canonical, instrument_id)?;
    let index = NportIndex::for_holders(lakes.canonical, &parts)?;
    let fact = match ticker {
        Some(ticker) => shares_outstanding(lakes.analysis, ticker, as_of_ns)?,
        None => None,
    };
    Ok(stock_holders(
        &index,
        instrument_id,
        &parts,
        SharesOutstanding::of(fact, ticker),
        tickers,
        as_of_ns,
        funds_limit,
    ))
}

/// [`fund_view`] read from the canonical lake: the fund's filings and its edges of the quarters
/// [`fund_quarters`] names.
///
/// # Errors
///
/// A partition that cannot be read or did not verify.
pub fn load_fund_view(
    canonical: &Path,
    fund_instrument_id: &str,
    tickers: Tickers<'_>,
    as_of_ns: i64,
    top_n: usize,
) -> Result<FundView> {
    let index = NportIndex::for_funds(canonical, &[fund_instrument_id])?;
    let edges = load_fund_edges(canonical, &index, fund_instrument_id, as_of_ns)?;
    Ok(fund_view(
        &index,
        fund_instrument_id,
        &edges,
        tickers,
        as_of_ns,
        top_n,
    ))
}

/// [`fund_overlap`] read from the canonical lake.
///
/// # Errors
///
/// A partition that cannot be read or did not verify.
pub fn load_overlap(
    canonical: &Path,
    (a, b): (&str, &str),
    tickers: Tickers<'_>,
    as_of_ns: i64,
    top_n: usize,
) -> Result<Overlap> {
    let index = NportIndex::for_funds(canonical, &[a, b])?;
    let a_edges = load_fund_edges(canonical, &index, a, as_of_ns)?;
    let b_edges = load_fund_edges(canonical, &index, b, as_of_ns)?;
    Ok(fund_overlap(
        &index,
        (a, &a_edges),
        (b, &b_edges),
        tickers,
        as_of_ns,
        top_n,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const AAPL: &str = "US-000000015";
    const SPY: &str = "US-000000018";

    fn no_tickers(_: &str) -> Option<String> {
        None
    }

    fn ticker_of(id: &str) -> Option<String> {
        match id {
            AAPL => Some("AAPL".to_string()),
            SPY => Some("SPY".to_string()),
            _ => None,
        }
    }

    fn filing(holder: &str, report: &str, filed: &str, accession: &str, at: i64) -> Filing {
        Filing {
            holder: holder.to_string(),
            report_date: report.to_string(),
            filing_date: Some(filed.to_string()),
            accession: accession.to_string(),
            available_at_ns: at,
            holder_name: Some(format!("{holder} FUND")),
            fund_instrument_id: (holder == "S1").then(|| SPY.to_string()),
            net_assets: Some((1_000_000, 0)),
        }
    }

    fn part(holder: &str, accession: &str, report: &str, shares: i64, at: i64) -> Part {
        Part {
            holder: holder.to_string(),
            series_id: Some(holder.to_string()),
            accession: accession.to_string(),
            filing_date: None,
            report_date: report.to_string(),
            ticker: "AAPL".to_string(),
            instrument_id: Some(AAPL.to_string()),
            holdings_n: 1,
            shares: (Some((shares, 0)), 1),
            value: (Some((shares * 10, 0)), 1),
            available_at_ns: at,
        }
    }

    fn fact(shares: i64) -> SharesOutstanding {
        SharesOutstanding::Known(SharesFact {
            value: Scaled {
                raw: shares,
                scale: 0,
            },
            basis: "SEC_COMMON_OUTSTANDING".to_string(),
            as_of: "2026-07-18".to_string(),
            as_of_kind: "SHARES_AS_OF",
            available_at_ns: 1,
        })
    }

    /// S1 added (100 → 150), S2 exited (100 → none), S3 first seen (40), S4 new (none → 30),
    /// S5 amended (200, then 250 by the amendment), S6 not yet available.
    fn stock_case() -> (NportIndex, Vec<Part>) {
        let filings = vec![
            filing("S1", "2026-03-31", "2026-05-20", "a1", 10),
            filing("S1", "2026-06-30", "2026-08-20", "a2", 20),
            filing("S2", "2026-03-31", "2026-05-20", "b1", 10),
            filing("S2", "2026-06-30", "2026-08-20", "b2", 20),
            filing("S3", "2026-06-30", "2026-08-20", "c1", 20),
            filing("S4", "2026-03-31", "2026-05-20", "d1", 10),
            filing("S4", "2026-06-30", "2026-08-20", "d2", 20),
            filing("S5", "2026-06-30", "2026-08-20", "e1", 20),
            filing("S5", "2026-06-30", "2026-08-25", "e2", 25),
            filing("S6", "2026-06-30", "2026-08-20", "f1", 99),
        ];
        let parts = vec![
            part("S1", "a1", "2026-03-31", 100, 10),
            part("S1", "a2", "2026-06-30", 150, 20),
            part("S2", "b1", "2026-03-31", 100, 10),
            part("S3", "c1", "2026-06-30", 40, 20),
            part("S4", "d2", "2026-06-30", 30, 20),
            part("S5", "e1", "2026-06-30", 200, 20),
            part("S5", "e2", "2026-06-30", 250, 25),
            part("S6", "f1", "2026-06-30", 999, 99),
        ];
        (
            NportIndex {
                filings,
                gaps: vec![("2025q3".to_string(), "2025-09-30".to_string())],
            },
            parts,
        )
    }

    #[test]
    fn a_stocks_holders_compare_each_fund_with_its_own_previous_report() {
        let (index, parts) = stock_case();
        let view = stock_holders(&index, AAPL, &parts, fact(10_000), &ticker_of, 50, 100);
        let status: Vec<(&str, &str)> = view
            .funds
            .iter()
            .map(|f| (f.holder_key.as_str(), f.status))
            .collect();
        assert_eq!(
            status,
            vec![
                ("S5", "FIRST_SEEN"),
                ("S1", "ADDED"),
                ("S3", "FIRST_SEEN"),
                ("S4", "NEW"),
                ("S2", "EXITED"),
            ]
        );
        let s5 = view.funds[0].current.as_ref().unwrap();
        assert_eq!(s5.accession, "e2", "the amendment is live");
        assert_eq!(s5.shares.raw, Some(250));
        assert_eq!(view.funds[1].ticker.as_deref(), Some("SPY"));
        assert_eq!(view.funds[1].shares_change.unwrap().raw, Some(50));
        assert_eq!(view.funds[3].shares_change.unwrap().raw, Some(30));
        assert_eq!(view.funds[4].shares_change.unwrap().raw, Some(-100));
        assert_eq!(
            view.funds[4].pct_of_outstanding,
            Measured::missing("NOT_HELD", "exited")
        );
        let summary = &view.summary;
        assert_eq!(summary.holders, 4);
        assert_eq!(summary.shares.raw, Some(470));
        assert_eq!(summary.shares.n, 4);
        assert_eq!(summary.value_usd.raw, Some(4_700));
        assert_eq!(summary.pct_of_outstanding, Measured::Known { value: 0.047 });
        assert_eq!(summary.top10_share, Measured::Known { value: 1.0 });
        let hhi = ((250f64 / 470.0).powi(2)
            + (150f64 / 470.0).powi(2)
            + (40f64 / 470.0).powi(2)
            + (30f64 / 470.0).powi(2))
            * 10_000.0;
        assert_eq!(
            summary.hhi,
            Measured::Known {
                value: hhi.round() as i64
            }
        );
        assert_eq!(
            summary.changes,
            ChangeCounts {
                new: 1,
                added: 1,
                cut: 0,
                unchanged: 0,
                exited: 1,
                first_seen: 2,
            }
        );
        assert_eq!(summary.net_shares_change.raw, Some(-20), "50 + 30 − 100");
        assert_eq!(
            summary.report_dates,
            Some(DateRange {
                from: "2026-06-30".to_string(),
                to: "2026-06-30".to_string(),
            })
        );
        assert_eq!(summary.latest_available_at_ns, 25);
        assert_eq!(
            view.funds[1].weight_in_fund,
            Measured::Known { value: 0.0015 },
            "1,500 / 1,000,000"
        );
        assert_eq!(view.coverage_gaps[0].data_set, "2025q3");
        let months: Vec<(&str, i64, Option<i64>)> = view
            .by_report_month
            .iter()
            .map(|m| (m.report_month.as_str(), m.holders, m.shares.raw))
            .collect();
        assert_eq!(
            months,
            vec![("2026-03", 2, Some(200)), ("2026-06", 4, Some(470))]
        );
        let limited = stock_holders(&index, AAPL, &parts, fact(10_000), &no_tickers, 50, 2);
        assert_eq!((limited.funds_total, limited.funds.len()), (5, 2));
        assert_eq!(
            limited.summary, view.summary,
            "the summary counts every fund"
        );
        // Every null names its cause: FIRST_SEEN (no previous report) ≠ NEW (not held then).
        let (s5, s1, s4, s2) = (
            &view.funds[0],
            &view.funds[1],
            &view.funds[3],
            &view.funds[4],
        );
        assert_eq!(s5.previous_blank_reason, Some(first_seen_reason()));
        assert_eq!(s5.shares_change_blank_reason, Some(first_seen_reason()));
        assert_eq!(s4.previous_blank_reason, Some(new_holding_reason()));
        assert_eq!(s4.shares_change_blank_reason, None, "NEW: current − 0");
        assert_eq!(s2.current_blank_reason, Some(exited_reason()));
        assert_eq!(s2.previous_blank_reason, None);
        assert_eq!(
            (
                s1.fund_instrument_id_blank_reason.as_ref(),
                s1.ticker_blank_reason.as_ref()
            ),
            (None, None)
        );
        assert_eq!(
            s5.fund_instrument_id_blank_reason,
            Some(no_fund_instrument())
        );
        assert_eq!(
            s5.ticker_blank_reason,
            Some(no_fund_instrument()),
            "no fund id, so no ticker — the same cause"
        );
        assert_eq!(view.summary.report_dates_blank_reason, None);
        assert!(
            none_held(&index)
                .summary
                .report_dates_blank_reason
                .is_some()
        );
    }

    fn none_held(index: &NportIndex) -> StockHolders {
        stock_holders(
            index,
            "US-000000999",
            &[],
            SharesOutstanding::of(None, None),
            &no_tickers,
            50,
            100,
        )
    }

    #[test]
    fn a_month_with_two_report_dates_is_one_point() {
        let index = NportIndex {
            filings: vec![
                filing("S1", "2026-06-27", "2026-08-20", "a1", 1),
                filing("S2", "2026-06-30", "2026-08-20", "b1", 1),
            ],
            gaps: Vec::new(),
        };
        let parts = vec![
            part("S1", "a1", "2026-06-27", 5, 1),
            part("S2", "b1", "2026-06-30", 7, 1),
        ];
        let view = stock_holders(&index, AAPL, &parts, fact(100), &no_tickers, 10, 10);
        assert_eq!(view.by_report_month.len(), 1);
        assert_eq!(view.by_report_month[0].holders, 2);
        assert_eq!(view.by_report_month[0].shares.raw, Some(12));
        assert!(
            view.lag.starts_with("가장 늦은 보고일 2026-06-30"),
            "{}",
            view.lag
        );
    }

    #[test]
    fn missing_values_say_why() {
        let (index, parts) = stock_case();
        let view = stock_holders(
            &index,
            AAPL,
            &parts,
            SharesOutstanding::of(None, Some("AAPL")),
            &no_tickers,
            50,
            100,
        );
        assert!(matches!(
            view.summary.pct_of_outstanding,
            Measured::Missing(Missing {
                missing: "SHARES_OUTSTANDING_UNKNOWN",
                ..
            })
        ));
        let none = stock_holders(
            &index,
            "US-000000999",
            &[],
            SharesOutstanding::of(None, None),
            &no_tickers,
            50,
            100,
        );
        assert_eq!(none.summary.holders, 0);
        assert!(matches!(
            none.summary.top10_share,
            Measured::Missing(Missing {
                missing: "NO_SHARES",
                ..
            })
        ));
        assert!(matches!(
            none.shares_outstanding,
            SharesOutstanding::Missing(Missing {
                missing: "NO_TICKER",
                ..
            })
        ));
        assert!(
            none.lag.ends_with("공개된 N-PORT 보고가 없습니다."),
            "{}",
            none.lag
        );
    }

    #[test]
    fn the_json_shapes_are_the_documented_ones() {
        let known: Measured<f64> = Measured::Known { value: 0.5 };
        assert_eq!(serde_json::to_string(&known).unwrap(), r#"{"value":0.5}"#);
        let missing: Measured<f64> = Measured::missing("NO_SHARES", "x");
        assert_eq!(
            serde_json::to_string(&missing).unwrap(),
            r#"{"missing":"NO_SHARES","detail":"x"}"#
        );
        assert_eq!(
            serde_json::to_string(&fact(7)).unwrap(),
            r#"{"value":{"raw":7,"scale":0},"basis":"SEC_COMMON_OUTSTANDING","as_of":"2026-07-18","as_of_kind":"SHARES_AS_OF","available_at_ns":1}"#
        );
        assert_eq!(
            serde_json::to_string(&Exact::of((Some((15, 1)), 2))).unwrap(),
            r#"{"raw":15,"scale":1,"n":2}"#
        );
    }

    fn reference(
        as_of: &str,
        basis: Option<&str>,
        shares: f64,
        at: i64,
        revision: u32,
    ) -> ReferenceRow {
        let mut numbers = vec![None; 10];
        numbers[0] = Some(shares);
        ReferenceRow {
            instrument_id: "AAPL".to_string(),
            market: "US".to_string(),
            as_of_date: crate::time::parse_date(as_of).unwrap(),
            source_id: "sec_companyfacts".to_string(),
            source_revision: "r".to_string(),
            texts: vec![None; 9],
            numbers,
            shares_basis: basis.map(str::to_string),
            shares_as_of: Some(crate::time::parse_date("2026-07-18").unwrap()),
            equity_as_of: None,
            fiscal_month: None,
            available_at_ns: Some(at),
            ingested_at_ns: at,
            quality: "HEALTHY".to_string(),
            revision,
        }
    }

    #[test]
    fn shares_outstanding_is_the_newest_knowable_common_count() {
        let rows = vec![
            reference("2026-09-01", Some("SEC_COMMON_OUTSTANDING"), 100.0, 10, 0),
            reference("2026-09-01", Some("SEC_COMMON_OUTSTANDING"), 110.0, 12, 1),
            reference("2026-09-10", Some("SEC_DILUTED_WAVG"), 120.0, 15, 0),
            reference("2026-09-20", Some("SEC_COMMON_OUTSTANDING"), 130.0, 99, 0),
            reference("2026-09-25", None, 140.0, 20, 0),
        ];
        let picked = pick_shares(&rows, 50).unwrap();
        assert_eq!(picked.value, Scaled { raw: 110, scale: 0 });
        assert_eq!(picked.basis, "SEC_COMMON_OUTSTANDING");
        assert_eq!(picked.as_of, "2026-07-18");
        assert_eq!(picked.as_of_kind, "SHARES_AS_OF");
        assert_eq!(picked.available_at_ns, 12);
        assert_eq!(
            pick_shares(&rows, 11).unwrap().value.raw,
            100,
            "revision 1 not yet"
        );
        assert_eq!(
            pick_shares(&rows[2..3], 50).unwrap().basis,
            "SEC_DILUTED_WAVG",
            "another basis only without a common count"
        );
        let undeclared = pick_shares(&[rows[2].clone(), rows[4].clone()], 50).unwrap();
        assert_eq!(
            (undeclared.basis.as_str(), undeclared.value.raw),
            ("SEC_DILUTED_WAVG", 120),
            "a declared basis over a newer undeclared row"
        );
        assert_eq!(pick_shares(&rows[4..], 50).unwrap().basis, "UNDECLARED");
        assert_eq!(pick_shares(&rows, 5), None);
        assert_eq!(scaled(1.25), Scaled { raw: 125, scale: 2 });
    }

    fn edge(
        accession: &str,
        report: &str,
        filed: &str,
        key: &str,
        weight: i64,
        balance: i64,
        payoff: &str,
    ) -> FundEdge {
        FundEdge {
            accession: accession.to_string(),
            holder: "nport_series:S1".to_string(),
            holder_name: Some("SPDR S&P 500 ETF TRUST".to_string()),
            report_date: report.to_string(),
            filing_date: Some(filed.to_string()),
            available_at_ns: 10,
            key: key.to_string(),
            instrument_id: key.starts_with("US-").then(|| key.to_string()),
            issuer_name: Some(key.to_string()),
            weight: Some((weight, 2)),
            value: Some((balance * 3, 0)),
            balance: Some((balance, 0)),
            unit: Some("NS".to_string()),
            asset_cat: Some("EC".to_string()),
            payoff: Some(payoff.to_string()),
        }
    }

    #[test]
    fn a_funds_view_compares_its_latest_report_with_the_one_before() {
        let edges = vec![
            edge("p", "2026-03-31", "2026-05-20", AAPL, 700, 100, "Long"),
            edge("p", "2026-03-31", "2026-05-20", "US-2", 300, 50, "Long"),
            edge("p", "2026-03-31", "2026-05-20", "cusip:X", 100, 10, "Long"),
            edge("n", "2026-06-30", "2026-08-20", AAPL, 750, 120, "Long"),
            edge("n", "2026-06-30", "2026-08-20", "US-2", 200, 40, "Long"),
            // Two lots of one holding are one row.
            edge("n", "2026-06-30", "2026-08-20", "US-3", 50, 5, "Long"),
            edge("n", "2026-06-30", "2026-08-20", "US-3", 25, 5, "Long"),
        ];
        let index = NportIndex {
            filings: vec![filing("S1", "2026-06-30", "2026-08-20", "n", 10)],
            gaps: Vec::new(),
        };
        let view = fund_view(&index, SPY, &edges, &ticker_of, 50, 2);
        assert_eq!(view.ticker.as_deref(), Some("SPY"));
        assert_eq!(view.holder_key.as_deref(), Some("nport_series:S1"));
        assert_eq!(
            view.holder_name.as_deref(),
            Some("S1 FUND"),
            "the FILING row's name first"
        );
        assert_eq!(view.report.as_ref().unwrap().accession, "n");
        assert_eq!(
            view.report.as_ref().unwrap().net_assets_usd,
            Measured::Known {
                value: Scaled {
                    raw: 1_000_000,
                    scale: 0
                }
            }
        );
        assert_eq!(view.previous_report.as_ref().unwrap().accession, "p");
        assert!(matches!(
            view.previous_report.as_ref().unwrap().net_assets_usd,
            Measured::Missing(Missing {
                missing: "NET_ASSETS_UNKNOWN",
                ..
            })
        ));
        assert_eq!(view.holdings_n, 3);
        // Exact sums are normalized: 7.50 → (75, 1), 2.00 → (2, 0).
        let top: Vec<(&str, &str, Option<i64>)> = view
            .top
            .iter()
            .map(|h| (h.key.as_str(), h.status, h.weight_pct.raw))
            .collect();
        assert_eq!(
            top,
            vec![(AAPL, "ADDED", Some(75)), ("US-2", "CUT", Some(2))]
        );
        assert_eq!(view.top[0].ticker.as_deref(), Some("AAPL"));
        assert_eq!(
            view.top_weight_sum_pct,
            Exact {
                raw: Some(95),
                scale: 1,
                n: 2
            }
        );
        assert_eq!(
            view.changes,
            ChangeCounts {
                new: 1,
                added: 1,
                cut: 1,
                unchanged: 0,
                exited: 1,
                first_seen: 0,
            }
        );
        let movers: Vec<(&str, &str)> = view
            .movers
            .iter()
            .map(|h| (h.key.as_str(), h.status))
            .collect();
        assert_eq!(
            movers,
            vec![("US-2", "CUT"), ("cusip:X", "EXITED")],
            "|Δ| 1.00 and 1.00, by key"
        );
        assert_eq!(view.missing, None);
        let early = fund_view(&index, SPY, &edges, &no_tickers, 5, 25);
        assert!(matches!(
            early.missing,
            Some(Missing {
                missing: "NO_EDGES_FOR_FUND",
                ..
            })
        ));
        // Every null names its cause.
        assert_eq!(view.top[0].weight_pct_previous_blank_reason, None);
        assert_eq!(view.top[1].ticker_blank_reason, Some(no_ticker_reason()));
        assert_eq!(view.top[1].instrument_id_blank_reason, None);
        let exited = &view.movers[1];
        assert_eq!(exited.weight_pct_blank_reason, Some(exited_reason()));
        assert_eq!(exited.weight_pct_previous_blank_reason, None);
        let unresolved = exited.instrument_id_blank_reason.as_ref().unwrap();
        assert_eq!(
            (unresolved.code, unresolved.text.as_str()),
            (
                "UNJUDGEABLE",
                "CUSIP 가 심볼 마스터 종목에 연결되지 않음(asset_cat EC) — CUSIP 키"
            ),
            "an equity whose CUSIP did not resolve"
        );
        assert_eq!(exited.ticker_blank_reason.as_ref(), Some(unresolved));
        assert_eq!(view.previous_report_blank_reason, None);
        assert_eq!(
            early.report_blank_reason.as_ref().map(|r| r.code),
            Some("UNJUDGEABLE")
        );
        let stock = FundView::not_a_fund(AAPL, Some("AAPL".to_string()), "STOCK", 50);
        assert_eq!(
            stock.holder_key_blank_reason.as_ref().map(|r| r.code),
            Some("NOT_APPLICABLE")
        );
        assert_eq!(stock.ticker_blank_reason, None);
        assert_eq!(stock.missing.unwrap().missing, "NOT_A_FUND");
    }

    #[test]
    fn a_holding_without_an_id_says_whether_it_is_not_an_instrument_or_unresolved() {
        let debt = instrument_reason(None, Some("DBT"), "cusip:35908MAD2").unwrap();
        assert_eq!(
            debt,
            BlankReason::not_applicable("채권(asset_cat DBT) — 종목 id 없음, CUSIP 키")
        );
        assert_eq!(
            serde_json::to_value(&debt).unwrap(),
            serde_json::json!({"code": "NOT_APPLICABLE", "text": "채권(asset_cat DBT) — 종목 id 없음, CUSIP 키"}),
            "the desk's {{code, text}} shape (stock-host blank.rs)"
        );
        assert_eq!(ticker_reason(None, Some(&debt)), Some(debt.clone()));
        assert_eq!(
            instrument_reason(None, Some("ABS-MBS"), "isin:X")
                .unwrap()
                .text,
            "자산유동화증권(asset_cat ABS-MBS) — 종목 id 없음, ISIN 키"
        );
        let fund = instrument_reason(None, Some("STIV"), "cusip:Y").unwrap();
        assert_eq!(
            fund.code, "UNJUDGEABLE",
            "a fund holding may resolve: unresolved"
        );
        assert_eq!(
            instrument_reason(None, None, "name:ACME").map(|r| r.code),
            Some("UNJUDGEABLE")
        );
        assert_eq!(instrument_reason(Some(AAPL), Some("DBT"), AAPL), None);
        assert_eq!(ticker_reason(Some("AAPL"), None), None);
        assert_eq!(ticker_reason(None, None), Some(no_ticker_reason()));
        let unjudged = serde_json::to_value(no_ticker_reason()).unwrap();
        assert_eq!(unjudged["input"], "심볼 마스터 미국 상장");
        for reason in [
            debt,
            fund,
            first_seen_reason(),
            new_holding_reason(),
            exited_reason(),
            no_ticker_reason(),
            no_fund_instrument(),
            BlankReason::of_missing(&Missing::new("NOT_A_FUND", "x")),
        ] {
            assert!(BLANK_CODES.contains(&reason.code), "{reason:?}");
            assert!(!reason.text.trim().is_empty());
        }
    }

    #[test]
    fn overlap_is_the_exact_sum_of_the_smaller_long_weights() {
        let a = vec![
            edge("a", "2026-06-30", "2026-08-20", AAPL, 700, 1, "Long"),
            edge("a", "2026-06-30", "2026-08-20", "US-2", 300, 1, "Long"),
            edge("a", "2026-06-30", "2026-08-20", "US-3", 125, 1, "Short"),
        ];
        let mut b = vec![
            edge("b", "2026-03-31", "2026-05-20", AAPL, 400, 1, "Long"),
            edge("b", "2026-03-31", "2026-05-20", "US-3", 125, 1, "Long"),
            edge("b", "2026-03-31", "2026-05-20", "US-4", 125, 1, "Long"),
        ];
        for e in &mut b {
            e.holder = "nport_series:S9".to_string();
        }
        let index = NportIndex::default();
        let overlap = fund_overlap(&index, ("US-A", &a), ("US-B", &b), &ticker_of, 50, 25);
        assert_eq!(
            overlap.weighted_overlap_pct,
            Measured::Known {
                value: Exact {
                    raw: Some(4),
                    scale: 0,
                    n: 1
                }
            },
            "min(7.00, 4.00); the Short lot is not compared"
        );
        assert_eq!(
            overlap.count_overlap,
            Measured::Known { value: 0.5 },
            "1 / min(2, 3)"
        );
        assert_eq!(overlap.common_n, 1);
        assert_eq!(overlap.a.long_holdings_n, 2);
        assert_eq!(overlap.b.report.as_ref().unwrap().report_date, "2026-03-31");
        assert_eq!(overlap.common[0].ticker.as_deref(), Some("AAPL"));
        let none = fund_overlap(&index, ("US-A", &a), ("US-B", &[]), &no_tickers, 50, 25);
        assert!(matches!(
            none.count_overlap,
            Measured::Missing(Missing {
                missing: "NO_REPORT",
                ..
            })
        ));
        assert!(none.b.report.is_none() && none.b.report_blank_reason.is_some());
        assert!(none.b.holder_name_blank_reason.is_some());
        assert_eq!(none.a.report_blank_reason, None);
        assert_eq!(
            overlap.b.ticker_blank_reason,
            Some(no_ticker_reason()),
            "US-B"
        );
        // No common holding: the weighted overlap says why; the count overlap is a known 0.
        let other = vec![edge(
            "c",
            "2026-06-30",
            "2026-08-20",
            "US-9",
            100,
            1,
            "Long",
        )];
        let apart = fund_overlap(&index, ("US-A", &a), ("US-C", &other), &no_tickers, 50, 25);
        assert!(matches!(
            apart.weighted_overlap_pct,
            Measured::Missing(Missing {
                missing: "NO_COMMON_HOLDINGS",
                ..
            })
        ));
        assert_eq!(apart.count_overlap, Measured::Known { value: 0.0 });
        assert_eq!(apart.common_n, 0);
    }

    #[test]
    fn a_fund_reads_the_quarters_of_its_two_latest_reports_and_the_gaps() {
        let mut filings = vec![
            filing("S1", "2025-12-31", "2026-02-20", "x0", 1),
            filing("S1", "2026-03-31", "2026-05-20", "x1", 1),
            filing("S1", "2026-06-30", "2026-08-20", "x2", 1),
            filing("S2", "2026-06-30", "2026-08-20", "y1", 1),
        ];
        let mut index = NportIndex {
            filings: filings.clone(),
            gaps: vec![("2024q4".to_string(), "2024-12-31".to_string())],
        };
        let quarters = fund_quarters(&index, SPY, 50).unwrap();
        assert_eq!(
            quarters.into_iter().collect::<Vec<_>>(),
            vec!["2024q4", "2026q2", "2026q3"]
        );
        assert_eq!(
            fund_quarters(&index, "US-000000777", 50).map(|q| q.into_iter().collect::<Vec<_>>()),
            Some(vec!["2024q4".to_string()]),
            "a fund the index does not name: the missing data sets alone"
        );
        filings[2].filing_date = None;
        index.filings = filings;
        assert_eq!(fund_quarters(&index, SPY, 50), None, "an undated filing");
        assert_eq!(quarter_of_date("2026-08-20").as_deref(), Some("2026q3"));
        assert_eq!(quarter_of_date("2026-13-01"), None);
    }

    #[test]
    fn every_missing_code_is_registered_once() {
        let mut codes: Vec<&str> = MISSING_CODES.iter().map(|(c, _)| *c).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), MISSING_CODES.len());
    }
}
