//! The fiscal calendar of filed periods: a period's end from its labels, and a KR instrument's
//! next periodic-report filing (G7, the company report's calendar).
//!
//! **A period's end.** The markets label a period differently, measured on the lake's periods
//! (2026-10-14): DART's business year is the calendar year the period ends in (a September filer's
//! `2025 Q1` ends 2025-12-31, its `2025 Q2` 2025-03-31, its `2025FY` 2025-09-30; a March filer's
//! `2025 1Q` ends 2025-06-30), SEC's fiscal year the year the fiscal year ends in (Apple's
//! `2026 Q1` ends in December 2025). Both are month ends (a 52/53-week year's few days off are not
//! read). A December year reads the same either way.
//!
//! **The fiscal month** ([`fiscal_month_of`]): the one the reference states (KR, the KIS master's
//! 결산월), else the most common end month of the annual periods' SEC receipts (US — the SEC
//! normalizer's `_fye_month` rule, so a 52/53-week year's end counts in its month by majority; a
//! tie goes to the latest year's).
//!
//! **The next filing (KR).** The periodic reports' receipt days (`fundamental_periods`
//! `available_date`, each period's earliest) against their periods' ends:
//!
//! * the target = the period after the latest filed one — an overdue report stays the target, its
//!   deadline past;
//! * the annual report (the period ending in the fiscal month, 90 days) and the others (45 days)
//!   are separate buckets, the target's bucket's median offset of the last two years taken (a
//!   mixed median is biased), never past the deadline;
//! * fewer than two samples, or a pattern day already past, → the deadline itself;
//! * a receipt more than [`FILING_WINDOW_DAYS`] after its period's end is no sample: the lake dates
//!   a backfilled year by the later report it came from (035720's 2020–2022 years all 2024-03-20).
//!
//! These are the periodic reports — not the preliminary results (잠정실적) or the IR notices,
//! which are not loaded. The statutory days are [`stock_data::event_windows`]' (자본시장법
//! §159–160). The Python `stockbot.markets.kr.sources.kr_earnings_calendar.estimate_next_earnings`
//! is the legacy desk cache's calendar-quarter version of this rule.

use std::collections::BTreeMap;

use chrono::{Datelike, Duration, NaiveDate};
use stock_data::calendar::session::{local_datetime, market_tz};
use stock_data::event_windows::{STATUTORY_ANNUAL_DAYS, STATUTORY_QUARTER_DAYS};
use stock_domain::market::MarketId;

use crate::staging::PeriodRow;
use crate::time::date_of;

/// The filings the pattern reads: the last two years'.
pub const LOOKBACK_DAYS: i64 = 730;
/// Samples below this make no pattern.
pub const MIN_PATTERN_SAMPLES: usize = 2;
/// A receipt this many days after its period's end at most is a sample of the pattern.
pub const FILING_WINDOW_DAYS: i64 = STATUTORY_ANNUAL_DAYS + 30;

/// The last day of `month` of `year`.
pub fn month_end(year: i32, month: u32) -> Option<NaiveDate> {
    if !(1..=12).contains(&month) {
        return None;
    }
    let next = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    }?;
    next.pred_opt()
}

/// The month end `months` after `day`'s month.
pub(crate) fn months_after(day: NaiveDate, months: i32) -> Option<NaiveDate> {
    let index = day.year() * 12 + i32::try_from(day.month0()).ok()? + months;
    month_end(
        index.div_euclid(12),
        u32::try_from(index.rem_euclid(12) + 1).ok()?,
    )
}

/// The end of the period labelled `fiscal_year` / `fiscal_quarter` (`None` or 4 = the year) of a
/// fiscal year ending in `fiscal_month`, by `market`'s labelling (module doc).
pub fn period_end(
    market: &str,
    fiscal_year: i32,
    fiscal_quarter: Option<i32>,
    fiscal_month: u32,
) -> Option<NaiveDate> {
    let year_end = month_end(fiscal_year, fiscal_month)?;
    match fiscal_quarter {
        None | Some(4) => Some(year_end),
        Some(q @ 1..=3) if market == "KR" => {
            let month = (fiscal_month - 1 + 3 * u32::try_from(q).ok()?) % 12 + 1;
            month_end(fiscal_year, month)
        }
        Some(q @ 1..=3) => months_after(year_end, -3 * (4 - q)),
        Some(_) => None,
    }
}

/// The fiscal year's last month of an instrument (module doc): `stated` (1–12) when its reference
/// states one, else from its annual `periods`' receipts; none without either.
pub fn fiscal_month_of(stated: Option<i32>, periods: &[&PeriodRow]) -> Option<u32> {
    if let Some(month) = stated
        .and_then(|m| u32::try_from(m).ok())
        .filter(|m| (1..=12).contains(m))
    {
        return Some(month);
    }
    let mut counts = [0_usize; 13];
    let mut latest: Option<(i32, usize)> = None;
    for period in periods.iter().filter(|p| p.period_type == "ANNUAL") {
        let Some(month) = receipt_end_month(period) else {
            continue;
        };
        counts[month] += 1;
        if latest.is_none_or(|(year, _)| period.fiscal_year > year) {
            latest = Some((period.fiscal_year, month));
        }
    }
    let latest_month = latest.map(|(_, month)| month);
    let best = (1..=12).max_by_key(|m| (counts[*m], latest_month == Some(*m)))?;
    (counts[best] > 0)
        .then(|| u32::try_from(best).ok())
        .flatten()
}

/// The end month of an annual period's SEC receipt (its fields' end date).
fn receipt_end_month(period: &PeriodRow) -> Option<usize> {
    let fields = period
        .flow_receipt
        .as_ref()?
        .value()
        .get("fields")?
        .as_object()?;
    fields.values().find_map(|field| {
        let end = field.get("end")?.as_str()?;
        end.get(5..7)?
            .parse::<usize>()
            .ok()
            .filter(|m| (1..=12).contains(m))
    })
}

/// The quarter of the fiscal year a period ending on `period_end` is (0 = the year).
fn fiscal_quarter_of(period_end: NaiveDate, fiscal_month: u32) -> u32 {
    (period_end.month() + 12 - fiscal_month) % 12 / 3
}

/// A filed period: its end and its report's earliest receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Filing {
    /// The period's end.
    pub period_end: NaiveDate,
    /// The receipt day.
    pub on: NaiveDate,
}

/// Each period's earliest receipt among `periods` (the caller's, known at its instant), at its
/// [`period_end`]; a receipt not after its period's end is not its filing.
pub fn filings(periods: &[&PeriodRow], fiscal_month: u32) -> Vec<Filing> {
    let mut first: BTreeMap<NaiveDate, NaiveDate> = BTreeMap::new();
    for p in periods {
        let end = period_end(&p.market, p.fiscal_year, p.fiscal_quarter, fiscal_month);
        let (Some(end), Some(on)) = (end, p.available_date.and_then(date_of)) else {
            continue;
        };
        if on > end {
            first
                .entry(end)
                .and_modify(|held| *held = (*held).min(on))
                .or_insert(on);
        }
    }
    first
        .into_iter()
        .map(|(period_end, on)| Filing { period_end, on })
        .collect()
}

/// How the shown day was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basis {
    /// The bucket's median offset.
    Pattern,
    /// The statutory deadline.
    Statutory,
}

/// The next filing's estimate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NextFiling {
    /// The period the report is of.
    pub period_end: NaiveDate,
    /// Its quarter of the fiscal year (0 = the annual report).
    pub quarter: u32,
    /// The statutory deadline.
    pub deadline: NaiveDate,
    /// The bucket's median offset after the period's end, days, with two samples or more.
    pub offset_days: Option<i64>,
    /// The bucket's samples.
    pub samples: usize,
    /// The pattern's day (the median offset, never past the deadline), with two samples or more.
    pub pattern_on: Option<NaiveDate>,
    /// The day shown: the pattern's when it is not past, else the deadline.
    pub on: NaiveDate,
    /// Which of the two `on` is.
    pub basis: Basis,
}

/// A KR instrument's next periodic report as of an instant ([`next_kr_filing`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KrFiling {
    /// Its day is ahead: the pattern's, or the deadline.
    Ahead(NextFiling),
    /// Its deadline passed with no receipt known by the instant.
    Overdue(NextFiling),
    /// No periodic report received by the instant (or no fiscal month 1–12).
    NoFilings,
}

/// The next periodic report of `periods` (every revision; those known by `as_of_ns`,
/// [`PeriodRow::available_ns`]) as of the instant's Seoul date — a statutory deadline is a KRX
/// calendar day, so 00–09 KST is already the next day — the one computation the company report's
/// calendar and the desk's KR earnings calendar share (module doc).
pub fn next_kr_filing(periods: &[PeriodRow], fiscal_month: u32, as_of_ns: i64) -> KrFiling {
    let today = local_datetime(as_of_ns, market_tz(MarketId::Kr)).date_naive();
    let known: Vec<&PeriodRow> = periods
        .iter()
        .filter(|p| p.available_ns() <= as_of_ns)
        .collect();
    match next_filing(&filings(&known, fiscal_month), fiscal_month, today) {
        None => KrFiling::NoFilings,
        Some(next) if next.deadline < today => KrFiling::Overdue(next),
        Some(next) => KrFiling::Ahead(next),
    }
}

impl NextFiling {
    /// The report the filing is, in DART's words: 사업보고서 (the year), 반기보고서 (the half), 분기보고서
    /// (1분기 / 3분기) — the report calendar's and the desk's one naming.
    pub fn report(&self) -> String {
        match self.quarter {
            0 => "사업보고서".to_owned(),
            2 => "반기보고서".to_owned(),
            q => format!("분기보고서 ({q}분기)"),
        }
    }
}

/// The next filing after the `filings` as of `today` (module doc); none without a filing or a
/// fiscal month (1–12).
pub fn next_filing(filings: &[Filing], fiscal_month: u32, today: NaiveDate) -> Option<NextFiling> {
    if !(1..=12).contains(&fiscal_month) {
        return None;
    }
    let latest = filings.iter().map(|f| f.period_end).max()?;
    let period_end = months_after(latest, 3)?;
    let quarter = fiscal_quarter_of(period_end, fiscal_month);
    let days = if quarter == 0 {
        STATUTORY_ANNUAL_DAYS
    } else {
        STATUTORY_QUARTER_DAYS
    };
    let deadline = period_end + Duration::days(days);
    let mut offsets: Vec<i64> = filings
        .iter()
        .filter(|f| {
            (today - f.on).num_days() <= LOOKBACK_DAYS
                && (fiscal_quarter_of(f.period_end, fiscal_month) == 0) == (quarter == 0)
        })
        .map(|f| (f.on - f.period_end).num_days())
        .filter(|offset| *offset <= FILING_WINDOW_DAYS)
        .collect();
    offsets.sort_unstable();
    let offset_days = (offsets.len() >= MIN_PATTERN_SAMPLES).then(|| offsets[offsets.len() / 2]);
    let pattern_on = offset_days.map(|m| (period_end + Duration::days(m)).min(deadline));
    let (on, basis) = match pattern_on.filter(|day| *day >= today) {
        Some(day) => (day, Basis::Pattern),
        None => (deadline, Basis::Statutory),
    };
    Some(NextFiling {
        period_end,
        quarter,
        deadline,
        offset_days,
        samples: offsets.len(),
        pattern_on,
        on,
        basis,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).expect("day")
    }

    /// (year, month, day).
    type Ymd = (i32, u32, u32);

    fn filed(rows: &[(Ymd, Ymd)]) -> Vec<Filing> {
        rows.iter()
            .map(|&((y, m, d), (fy, fm, fd))| Filing {
                period_end: day(y, m, d),
                on: day(fy, fm, fd),
            })
            .collect()
    }

    /// The lake's labels (module doc): DART by the calendar year the period ends in, SEC by the
    /// fiscal year; a December year the same.
    #[test]
    fn a_period_ends_by_its_markets_labelling() {
        assert_eq!(period_end("KR", 2025, Some(1), 9), Some(day(2025, 12, 31)));
        assert_eq!(period_end("KR", 2025, Some(2), 9), Some(day(2025, 3, 31)));
        assert_eq!(period_end("KR", 2025, None, 9), Some(day(2025, 9, 30)));
        assert_eq!(period_end("KR", 2025, Some(1), 3), Some(day(2025, 6, 30)));
        assert_eq!(period_end("US", 2026, Some(1), 9), Some(day(2025, 12, 31)));
        assert_eq!(period_end("US", 2027, Some(1), 5), Some(day(2026, 8, 31)));
        for market in ["KR", "US"] {
            assert_eq!(
                period_end(market, 2026, Some(2), 12),
                Some(day(2026, 6, 30))
            );
            assert_eq!(period_end(market, 2026, None, 12), Some(day(2026, 12, 31)));
        }
    }

    /// A December filer of the 14th of the second month after a quarter and of 3-17 for the year:
    /// in October the Q3 report is due 11-14; once it is filed, the annual one 3-17.
    #[test]
    fn the_pattern_takes_its_buckets_median_and_moves_on_after_a_filing() {
        let mut past = filed(&[
            ((2024, 9, 30), (2024, 11, 14)),
            ((2024, 12, 31), (2025, 3, 17)),
            ((2025, 3, 31), (2025, 5, 15)),
            ((2025, 6, 30), (2025, 8, 14)),
            ((2025, 9, 30), (2025, 11, 14)),
            ((2025, 12, 31), (2026, 3, 17)),
            ((2026, 3, 31), (2026, 5, 15)),
            ((2026, 6, 30), (2026, 8, 14)),
        ]);
        let q3 = next_filing(&past, 12, day(2026, 10, 14)).expect("next");
        assert_eq!((q3.period_end, q3.quarter), (day(2026, 9, 30), 3));
        assert_eq!((q3.on, q3.deadline), (day(2026, 11, 14), day(2026, 11, 14)));
        assert_eq!((q3.basis, q3.samples), (Basis::Pattern, 6));
        past.extend(filed(&[((2026, 9, 30), (2026, 11, 13))]));
        let annual = next_filing(&past, 12, day(2026, 11, 20)).expect("next");
        assert_eq!((annual.period_end, annual.quarter), (day(2026, 12, 31), 0));
        assert_eq!(
            (annual.on, annual.deadline),
            (day(2027, 3, 17), day(2027, 3, 31))
        );
        assert_eq!((annual.basis, annual.samples), (Basis::Pattern, 2));
    }

    /// A March filer: its June quarter is the first (45 days), its March year-end the annual
    /// report (90 days), which the calendar-quarter rule had as a quarter.
    #[test]
    fn a_non_december_year_takes_its_own_annual_deadline() {
        let past = filed(&[
            ((2025, 3, 31), (2025, 6, 19)),
            ((2025, 6, 30), (2025, 8, 13)),
            ((2025, 9, 30), (2025, 11, 14)),
            ((2025, 12, 31), (2026, 2, 13)),
            ((2026, 3, 31), (2026, 6, 18)),
            ((2026, 6, 30), (2026, 8, 14)),
        ]);
        let half = next_filing(&past, 3, day(2026, 10, 14)).expect("next");
        assert_eq!((half.period_end, half.quarter), (day(2026, 9, 30), 2));
        assert_eq!(half.deadline, day(2026, 11, 14));
        let mut later = past;
        later.extend(filed(&[
            ((2026, 9, 30), (2026, 11, 13)),
            ((2026, 12, 31), (2027, 2, 12)),
        ]));
        let annual = next_filing(&later, 3, day(2027, 3, 2)).expect("next");
        assert_eq!((annual.period_end, annual.quarter), (day(2027, 3, 31), 0));
        assert_eq!(annual.deadline, day(2027, 6, 29));
        assert_eq!((annual.on, annual.samples), (day(2027, 6, 19), 2));
    }

    fn receipt(fy: i32, quarter: Option<i32>, y: i32, m: u32, d: u32) -> PeriodRow {
        PeriodRow {
            instrument_id: "005930".into(),
            market: "KR".into(),
            period: String::new(),
            period_type: if quarter.is_none() {
                "ANNUAL"
            } else {
                "QUARTERLY"
            }
            .into(),
            fiscal_year: fy,
            fiscal_quarter: quarter,
            statement_scope: "CONSOLIDATED".into(),
            currency: "KRW".into(),
            unit: 1,
            income_basis: None,
            cash_flow_basis: None,
            flow_receipt: None,
            cash_flow_derivation: None,
            coverage: 1.0,
            proxy_fields: Vec::new(),
            numbers: Vec::new(),
            source_id: "opendart_full_financial".into(),
            source_revision: "r".into(),
            available_date: Some(crate::time::date32(day(y, m, d))),
            ingested_at_ns: 0,
            quality: "HEALTHY".into(),
            revision: 0,
        }
    }

    fn utc_ns(y: i32, m: u32, d: u32, hour: u32) -> i64 {
        day(y, m, d)
            .and_hms_opt(hour, 0, 0)
            .and_then(|t| t.and_utc().timestamp_nanos_opt())
            .expect("instant")
    }

    /// The shared computation: a receipt counts from the UTC day after it (the 08-14 half-year
    /// report is unknown at 08-14 12:00 UTC, so the half year is the target — due that day, not
    /// overdue); known, the third quarter is next; its deadline 11-14 has passed at 11-14 16:00
    /// UTC (01:00 KST the 15th) and by 11-20; no receipt at all is none.
    #[test]
    fn next_kr_filing_reads_the_receipts_known_by_the_instant() {
        let periods = [
            receipt(2025, Some(3), 2025, 11, 14),
            receipt(2025, None, 2026, 3, 17),
            receipt(2026, Some(1), 2026, 5, 15),
            receipt(2026, Some(2), 2026, 8, 14),
        ];
        let half = next_kr_filing(&periods, 12, utc_ns(2026, 8, 14, 12));
        assert!(
            matches!(half, KrFiling::Ahead(next) if next.period_end == day(2026, 6, 30) && next.deadline == day(2026, 8, 14)),
            "{half:?}"
        );
        let q3 = next_kr_filing(&periods, 12, utc_ns(2026, 10, 14, 0));
        assert!(
            matches!(q3, KrFiling::Ahead(next) if next.period_end == day(2026, 9, 30) && next.on == day(2026, 11, 14)),
            "{q3:?}"
        );
        let seoul_next_day = next_kr_filing(&periods, 12, utc_ns(2026, 11, 14, 16));
        assert!(
            matches!(seoul_next_day, KrFiling::Overdue(next) if next.deadline == day(2026, 11, 14)),
            "{seoul_next_day:?}"
        );
        let late = next_kr_filing(&periods, 12, utc_ns(2026, 11, 20, 0));
        assert!(
            matches!(late, KrFiling::Overdue(next) if next.period_end == day(2026, 9, 30)),
            "{late:?}"
        );
        assert_eq!(
            next_kr_filing(&periods, 12, utc_ns(2025, 11, 14, 12)),
            KrFiling::NoFilings
        );
    }

    /// A US annual period whose SEC receipt ends on `end`.
    fn annual_receipt(fy: i32, end: &str) -> PeriodRow {
        use sha2::{Digest, Sha256};
        let source = format!(
            "{{\"schema\":\"financial_flow_receipt.v1\",\"rule_version\":\"sec-financial-flow.v3.fiscal_calendar_yoy\",\"publication_clock\":\"SEC_FILED_DATE_NOT_SYSTEM_AVAILABILITY\",\"fields\":{{\"revenue\":{{\"end\":\"{end}\"}}}}}}"
        );
        let sha = hex::encode(Sha256::digest(source.as_bytes()));
        let mut row = receipt(fy, None, fy, 11, 1);
        row.market = "US".into();
        row.flow_receipt = Some(
            crate::staging::PeriodReceipt::from_source(source, sha, "flow_receipt")
                .expect("receipt"),
        );
        row
    }

    /// The stated month stands; else the annual receipts' most common end month (Apple's 52/53-week
    /// September); a tie goes to the latest year's (a retailer's January and February ends); a
    /// quarter's receipt or no receipt states none.
    #[test]
    fn the_fiscal_month_is_stated_or_the_annual_receipts_majority() {
        let apple = [
            annual_receipt(2025, "2025-09-27"),
            annual_receipt(2024, "2024-09-28"),
            annual_receipt(2023, "2023-09-30"),
        ];
        let refs: Vec<&PeriodRow> = apple.iter().collect();
        assert_eq!(fiscal_month_of(None, &refs), Some(9));
        assert_eq!(fiscal_month_of(Some(3), &refs), Some(3));
        let retail = [
            annual_receipt(2025, "2025-02-01"),
            annual_receipt(2026, "2026-01-31"),
        ];
        let refs: Vec<&PeriodRow> = retail.iter().collect();
        assert_eq!(fiscal_month_of(None, &refs), Some(1));
        let mut quarter = annual_receipt(2026, "2026-06-30");
        quarter.period_type = "QUARTERLY".into();
        quarter.fiscal_quarter = Some(3);
        let plain = receipt(2025, None, 2026, 3, 17);
        assert_eq!(fiscal_month_of(None, &[&quarter, &plain]), None);
        assert_eq!(fiscal_month_of(Some(13), &[]), None);
    }

    /// One sample is no pattern; a pattern day already past and a late filer's are the deadline;
    /// a receipt years after its period (a backfill's date) is no sample.
    #[test]
    fn the_deadline_stands_in_when_the_pattern_cannot() {
        let thin = filed(&[((2026, 6, 30), (2026, 8, 10))]);
        let one = next_filing(&thin, 12, day(2026, 10, 14)).expect("next");
        assert_eq!(
            (one.on, one.basis, one.samples),
            (day(2026, 11, 14), Basis::Statutory, 1)
        );
        let early = filed(&[
            ((2025, 9, 30), (2025, 11, 3)),
            ((2026, 3, 31), (2026, 5, 4)),
            ((2026, 6, 30), (2026, 8, 3)),
        ]);
        let past_day = next_filing(&early, 12, day(2026, 11, 6)).expect("next");
        assert_eq!(past_day.pattern_on, Some(day(2026, 11, 3)));
        assert_eq!(
            (past_day.on, past_day.basis),
            (day(2026, 11, 14), Basis::Statutory)
        );
        let late = filed(&[
            ((2025, 9, 30), (2025, 11, 29)),
            ((2026, 3, 31), (2026, 5, 30)),
            ((2026, 6, 30), (2026, 8, 29)),
            ((2022, 9, 30), (2026, 3, 20)),
        ]);
        let clamped = next_filing(&late, 12, day(2026, 10, 14)).expect("next");
        assert_eq!(
            (clamped.on, clamped.basis),
            (clamped.deadline, Basis::Pattern)
        );
        assert_eq!((clamped.offset_days, clamped.samples), (Some(60), 3));
    }
}
