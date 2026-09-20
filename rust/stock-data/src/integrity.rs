//! Pure port of `stockbot/{market_data,shared/contracts}/bar_integrity.py`.
//! Exchange-local dates come from Bar timestamps; calendars and clocks are inputs.
//! Bar inputs must be strictly ordered, unlike Python's sorting adapters.

use crate::bar::{Bar, check_series, to_f64};
use crate::calendar::TradingDayVerdict;
use crate::calendar::session::{
    KR_CONTINUOUS_CLOSE, KR_CONTINUOUS_OPEN, KR_SESSION_COMPLETE, LocalMinute, US_EARLY_CLOSE,
    US_REGULAR_CLOSE, US_REGULAR_OPEN, UsSessionPhase, local_datetime, local_minute, market_tz,
    us_session_phase,
};
use crate::error::KernelError;
use chrono::{Duration, NaiveDate, NaiveDateTime, Timelike};
use serde::{Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet};
use stock_domain::{market::MarketId, numeric::Price};

pub const BAR_INTEGRITY_SCHEMA_VERSION: &str = "bar_integrity.v1";
pub const MISSING_SAMPLE_CAP: usize = 10;
pub const CROSS_TF_MIN_OVERLAP_SESSIONS: usize = 3;
pub const CROSS_TF_MATERIAL_DEV_PCT: f64 = 0.5;
pub const CROSS_TF_CONSTANT_BAND_PP: f64 = 0.1;
pub const SUSPECT_CA_PRECISION_FLOOR: f64 = 0.80;
pub const SUSPECT_CA_RECONCILE_HORIZON_SESSIONS: i64 = 5;
pub const PRICE_BASIS_ADJUSTED: &str = "adjusted";
pub const PRICE_BASIS_RAW: &str = "raw";
pub const PRICE_BASIS_UNKNOWN: &str = "unknown";
pub const PRICE_BASES: [&str; 3] = [PRICE_BASIS_ADJUSTED, PRICE_BASIS_RAW, PRICE_BASIS_UNKNOWN];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BarIntegrityVerdict {
    Complete,
    Gapped,
    Stale,
    Misaligned,
    SuspectCa,
    Lookahead,
    Unknown,
}

pub const fn verdict_severity(verdict: BarIntegrityVerdict) -> u8 {
    match verdict {
        BarIntegrityVerdict::Complete => 0,
        BarIntegrityVerdict::Unknown => 1,
        BarIntegrityVerdict::Gapped => 2,
        BarIntegrityVerdict::Stale => 3,
        BarIntegrityVerdict::Misaligned => 4,
        BarIntegrityVerdict::SuspectCa => 5,
        BarIntegrityVerdict::Lookahead => 6,
    }
}

pub fn worst_verdict(verdicts: &[BarIntegrityVerdict]) -> BarIntegrityVerdict {
    match verdicts
        .iter()
        .copied()
        .max_by_key(|v| verdict_severity(*v))
    {
        Some(verdict) => verdict,
        None => BarIntegrityVerdict::Unknown,
    }
}

/// Complete Python CODE_* vocabulary, including the three opening-range codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum IntegrityCode {
    SessionBarsMissing,
    InteriorBarMissing,
    SeriesBehindLatestSession,
    AsOfAgeExceeded,
    BarLabelOffGrid,
    SessionMixUntagged,
    PriceBasisBoundaryCrossed,
    CrossTfConstantBasisDeviation,
    CrossTfVaryingDeviation,
    BarAfterPitCutoff,
    ExpectedBarsUnknown,
    CrossTfInsufficientOverlap,
    PriceBasisUnknown,
    InsufficientCompletedBars,
    MissingOpeningBar,
    IncompleteOpeningRange,
}

impl IntegrityCode {
    pub const fn code(self) -> &'static str {
        match self {
            Self::SessionBarsMissing => "SESSION_BARS_MISSING",
            Self::InteriorBarMissing => "INTERIOR_BAR_MISSING",
            Self::SeriesBehindLatestSession => "SERIES_BEHIND_LATEST_SESSION",
            Self::AsOfAgeExceeded => "AS_OF_AGE_EXCEEDED",
            Self::BarLabelOffGrid => "BAR_LABEL_OFF_GRID",
            Self::SessionMixUntagged => "SESSION_MIX_UNTAGGED",
            Self::PriceBasisBoundaryCrossed => "PRICE_BASIS_BOUNDARY_CROSSED",
            Self::CrossTfConstantBasisDeviation => "CROSS_TF_CONSTANT_BASIS_DEVIATION",
            Self::CrossTfVaryingDeviation => "CROSS_TF_VARYING_DEVIATION",
            Self::BarAfterPitCutoff => "BAR_AFTER_PIT_CUTOFF",
            Self::ExpectedBarsUnknown => "EXPECTED_BARS_UNKNOWN",
            Self::CrossTfInsufficientOverlap => "CROSS_TF_INSUFFICIENT_OVERLAP",
            Self::PriceBasisUnknown => "PRICE_BASIS_UNKNOWN",
            Self::InsufficientCompletedBars => "INSUFFICIENT_COMPLETED_BARS",
            Self::MissingOpeningBar => "MISSING_OPENING_BAR",
            Self::IncompleteOpeningRange => "INCOMPLETE_OPENING_RANGE",
        }
    }
}

/// Adapter must represent non-booleans as None, never coerce them.
pub const fn price_basis_of(adjusted: Option<bool>) -> &'static str {
    match adjusted {
        Some(true) => PRICE_BASIS_ADJUSTED,
        Some(false) => PRICE_BASIS_RAW,
        None => PRICE_BASIS_UNKNOWN,
    }
}

fn invalid(name: &'static str, reason: &str) -> KernelError {
    KernelError::InvalidParameter {
        name,
        reason: reason.to_owned(),
    }
}
fn finite(value: Option<f64>, name: &'static str) -> Result<(), KernelError> {
    if value.is_some_and(|v| !v.is_finite()) {
        return Err(KernelError::NonFinite(name));
    }
    Ok(())
}
fn count(n: usize) -> Result<i64, KernelError> {
    i64::try_from(n).map_err(|_| KernelError::Overflow)
}
fn serialize_sample<S: Serializer>(v: &[String], s: S) -> Result<S::Ok, S::Error> {
    if v.is_empty() {
        s.serialize_none()
    } else {
        v.serialize(s)
    }
}
fn serialize_mix<S: Serializer>(v: &BTreeMap<String, i64>, s: S) -> Result<S::Ok, S::Error> {
    if v.is_empty() {
        s.serialize_none()
    } else {
        v.serialize(s)
    }
}

/// Untrusted constructor input; validated records expose only a shared reference.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct BarIntegrityMetrics {
    pub expected_bars: Option<i64>,
    pub observed_bars: i64,
    pub gap_count: Option<i64>,
    pub coverage: Option<f64>,
    pub max_gap_bars: Option<i64>,
    pub age_seconds: Option<f64>,
    #[serde(serialize_with = "serialize_mix")]
    pub session_mix: BTreeMap<String, i64>,
    #[serde(serialize_with = "serialize_sample")]
    pub missing_sample: Vec<String>,
    pub price_basis: Option<String>,
    pub cross_tf_dev_pct: Option<f64>,
}

/// Immutable value. Serialize matches Python to_dict, including explicit nulls.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BarIntegrity {
    schema_version: &'static str,
    verdict: BarIntegrityVerdict,
    codes: Vec<IntegrityCode>,
    #[serde(flatten)]
    metrics: BarIntegrityMetrics,
}
impl BarIntegrity {
    pub fn new(
        verdict: BarIntegrityVerdict,
        codes: Vec<IntegrityCode>,
        metrics: BarIntegrityMetrics,
    ) -> Result<Self, KernelError> {
        if (verdict == BarIntegrityVerdict::Complete) != codes.is_empty() {
            return Err(invalid("codes", "COMPLETE iff codes are empty"));
        }
        if codes.iter().collect::<BTreeSet<_>>().len() != codes.len() {
            return Err(invalid("codes", "codes must be unique"));
        }
        for (name, value) in [
            ("expected_bars", metrics.expected_bars),
            ("observed_bars", Some(metrics.observed_bars)),
            ("gap_count", metrics.gap_count),
            ("max_gap_bars", metrics.max_gap_bars),
        ] {
            if value.is_some_and(|n| n < 0) {
                return Err(invalid(name, "must be non-negative"));
            }
        }
        finite(metrics.coverage, "coverage")?;
        finite(metrics.age_seconds, "age_seconds")?;
        finite(metrics.cross_tf_dev_pct, "cross_tf_dev_pct")?;
        if metrics.coverage.is_some_and(|v| !(0.0..=1.0).contains(&v)) {
            return Err(invalid("coverage", "must be in [0, 1]"));
        }
        if metrics
            .price_basis
            .as_deref()
            .is_some_and(|v| !PRICE_BASES.contains(&v))
        {
            return Err(invalid("price_basis", "unsupported price basis"));
        }
        if metrics
            .session_mix
            .iter()
            .any(|(tag, n)| tag.trim().is_empty() || *n < 0)
        {
            return Err(invalid(
                "session_mix",
                "non-blank tags and non-negative counts required",
            ));
        }
        let sample = &metrics.missing_sample;
        if sample.len() > MISSING_SAMPLE_CAP
            || sample.iter().any(|v| v.trim().is_empty())
            || sample.iter().collect::<BTreeSet<_>>().len() != sample.len()
        {
            return Err(invalid(
                "missing_sample",
                "unique non-blank labels, at most MISSING_SAMPLE_CAP",
            ));
        }
        Ok(Self {
            schema_version: BAR_INTEGRITY_SCHEMA_VERSION,
            verdict,
            codes,
            metrics,
        })
    }
    pub const fn verdict(&self) -> BarIntegrityVerdict {
        self.verdict
    }
    pub fn codes(&self) -> &[IntegrityCode] {
        &self.codes
    }
    pub const fn metrics(&self) -> &BarIntegrityMetrics {
        &self.metrics
    }
    pub fn is_complete(&self) -> bool {
        self.verdict == BarIntegrityVerdict::Complete
    }
    pub fn session_mix_map(&self) -> &BTreeMap<String, i64> {
        &self.metrics.session_mix
    }
    pub const fn schema_version(&self) -> &'static str {
        self.schema_version
    }

    /// Left-biased optional facts, maximum observed count, stable code union.
    pub fn merged_with(&self, other: &Self) -> Result<Self, KernelError> {
        let mut codes = self.codes.clone();
        for code in &other.codes {
            if !codes.contains(code) {
                codes.push(*code);
            }
        }
        let (a, b) = (&self.metrics, &other.metrics);
        Self::new(
            worst_verdict(&[self.verdict, other.verdict]),
            codes,
            BarIntegrityMetrics {
                expected_bars: a.expected_bars.or(b.expected_bars),
                observed_bars: a.observed_bars.max(b.observed_bars),
                gap_count: a.gap_count.or(b.gap_count),
                coverage: a.coverage.or(b.coverage),
                max_gap_bars: a.max_gap_bars.or(b.max_gap_bars),
                age_seconds: a.age_seconds.or(b.age_seconds),
                session_mix: if a.session_mix.is_empty() {
                    b.session_mix.clone()
                } else {
                    a.session_mix.clone()
                },
                missing_sample: if a.missing_sample.is_empty() {
                    b.missing_sample.clone()
                } else {
                    a.missing_sample.clone()
                },
                price_basis: a.price_basis.clone().or_else(|| b.price_basis.clone()),
                cross_tf_dev_pct: a.cross_tf_dev_pct.or(b.cross_tf_dev_pct),
            },
        )
    }
}

#[derive(Default)]
struct Findings {
    verdicts: Vec<BarIntegrityVerdict>,
    codes: Vec<IntegrityCode>,
}
impl Findings {
    fn add(&mut self, verdict: BarIntegrityVerdict, code: IntegrityCode) {
        self.verdicts.push(verdict);
        if !self.codes.contains(&code) {
            self.codes.push(code);
        }
    }
    fn finish(self, metrics: BarIntegrityMetrics) -> Result<BarIntegrity, KernelError> {
        let verdict = if self.verdicts.is_empty() {
            BarIntegrityVerdict::Complete
        } else {
            worst_verdict(&self.verdicts)
        };
        BarIntegrity::new(verdict, self.codes, metrics)
    }
    fn basis(&mut self, basis: Option<&str>) {
        if basis == Some(PRICE_BASIS_UNKNOWN) {
            self.add(
                BarIntegrityVerdict::Unknown,
                IntegrityCode::PriceBasisUnknown,
            );
        }
    }
}

/// Adapter for Python's two label formats; Bar itself carries no date strings.
pub fn parse_bar_label(label: &str) -> Result<NaiveDateTime, KernelError> {
    let text = label.trim();
    if text.len() == "YYYY-MM-DD HH:MM".len() {
        NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M")
            .map_err(|_| invalid("label", "unparseable minute label"))
    } else {
        let date = NaiveDate::parse_from_str(text, "%Y-%m-%d")
            .map_err(|_| invalid("label", "unparseable date label"))?;
        Ok(date.and_time(chrono::NaiveTime::MIN))
    }
}

/// Inclusive range; a reversed range is empty, matching Python.
pub fn expected_sessions_between(
    first: NaiveDate,
    last: NaiveDate,
    calendar: &dyn TradingDayVerdict,
) -> Result<Option<Vec<NaiveDate>>, KernelError> {
    let mut cursor = first;
    let mut sessions = Vec::new();
    while cursor <= last {
        match calendar.is_open_day(cursor) {
            None => return Ok(None),
            Some(true) => sessions.push(cursor),
            Some(false) => {}
        }
        if cursor == last {
            break;
        }
        cursor = cursor.succ_opt().ok_or(KernelError::Overflow)?;
    }
    Ok(Some(sessions))
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionCoverage {
    pub expected_bars: i64,
    pub observed_bars: i64,
    pub gap_count: i64,
    pub coverage: f64,
    pub max_gap_bars: i64,
    pub missing: Vec<NaiveDate>,
}
fn longest_missing<T: Ord>(expected: &BTreeSet<T>, observed: &BTreeSet<T>) -> usize {
    let (mut run, mut worst) = (0, 0);
    for slot in expected {
        if observed.contains(slot) {
            run = 0;
        } else {
            run += 1;
            worst = worst.max(run);
        }
    }
    worst
}
pub fn interior_session_coverage(
    observed: &[NaiveDate],
    expected: &[NaiveDate],
) -> Result<SessionCoverage, KernelError> {
    let obs: BTreeSet<_> = observed.iter().copied().collect();
    let exp: BTreeSet<_> = match (obs.first(), obs.last()) {
        (Some(first), Some(last)) => expected
            .iter()
            .copied()
            .filter(|d| first <= d && d <= last)
            .collect(),
        _ => BTreeSet::new(),
    };
    let missing: Vec<_> = exp.difference(&obs).copied().collect();
    Ok(SessionCoverage {
        expected_bars: count(exp.len())?,
        observed_bars: count(obs.len())?,
        gap_count: count(missing.len())?,
        coverage: if exp.is_empty() {
            0.0
        } else {
            (obs.len() as f64 / exp.len() as f64).min(1.0)
        },
        max_gap_bars: count(longest_missing(&exp, &obs))?,
        missing,
    })
}

#[derive(Clone, Debug, Default)]
pub struct DailyIntegritySpec {
    pub latest_completed_session: Option<NaiveDate>,
    /// Date-only comparison after conversion to the exchange zone, as in Python.
    pub pit_cutoff_ns: Option<i64>,
    pub price_basis: Option<String>,
    pub price_basis_boundary: bool,
    pub age_seconds: Option<f64>,
    pub max_age_seconds: Option<f64>,
}

pub fn daily_series_integrity(
    bars: &[Bar],
    market: MarketId,
    calendar: Option<&dyn TradingDayVerdict>,
    spec: &DailyIntegritySpec,
) -> Result<BarIntegrity, KernelError> {
    check_series(bars)?;
    finite(spec.max_age_seconds, "max_age_seconds")?;
    let obs: BTreeSet<_> = bars
        .iter()
        .map(|b| local_datetime(b.ts_ns(), market_tz(market)).date_naive())
        .collect();
    let expected = match (calendar, obs.first(), obs.last()) {
        (Some(cal), Some(first), Some(last)) => expected_sessions_between(*first, *last, cal)?,
        (Some(_), _, _) => Some(Vec::new()),
        (None, _, _) => None,
    };
    let mut facts = BarIntegrityMetrics {
        observed_bars: count(obs.len())?,
        price_basis: spec.price_basis.clone(),
        age_seconds: spec.age_seconds,
        ..Default::default()
    };
    let mut findings = Findings::default();
    if let Some(expected) = expected {
        let c = interior_session_coverage(&obs.iter().copied().collect::<Vec<_>>(), &expected)?;
        facts.expected_bars = Some(c.expected_bars);
        facts.gap_count = Some(c.gap_count);
        facts.coverage = Some(c.coverage);
        facts.max_gap_bars = Some(c.max_gap_bars);
        facts.missing_sample = c
            .missing
            .iter()
            .take(MISSING_SAMPLE_CAP)
            .map(compact)
            .collect();
        if c.gap_count > 0 {
            findings.add(
                BarIntegrityVerdict::Gapped,
                IntegrityCode::SessionBarsMissing,
            );
        }
    } else {
        findings.add(
            BarIntegrityVerdict::Unknown,
            IntegrityCode::ExpectedBarsUnknown,
        );
    }
    if let Some(last) = obs.last() {
        if spec
            .latest_completed_session
            .is_some_and(|latest| *last < latest)
        {
            findings.add(
                BarIntegrityVerdict::Stale,
                IntegrityCode::SeriesBehindLatestSession,
            );
        }
        if spec
            .pit_cutoff_ns
            .is_some_and(|cutoff| *last > local_datetime(cutoff, market_tz(market)).date_naive())
        {
            findings.add(
                BarIntegrityVerdict::Lookahead,
                IntegrityCode::BarAfterPitCutoff,
            );
        }
    }
    if let (Some(age), Some(max)) = (spec.age_seconds, spec.max_age_seconds)
        && age > max
    {
        findings.add(BarIntegrityVerdict::Stale, IntegrityCode::AsOfAgeExceeded);
    }
    if spec.price_basis_boundary {
        findings.add(
            BarIntegrityVerdict::Misaligned,
            IntegrityCode::PriceBasisBoundaryCrossed,
        );
    }
    findings.basis(spec.price_basis.as_deref());
    findings.finish(facts)
}
fn compact(date: &NaiveDate) -> String {
    date.format("%Y%m%d").to_string()
}

/// Signed age, including future timestamps, as permitted by the Python record.
pub fn as_of_age_seconds(now_ns: i64, as_of_ns: i64) -> f64 {
    (i128::from(now_ns) - i128::from(as_of_ns)) as f64 / 1_000_000_000.0
}
fn check_minutes(minutes: u16) -> Result<(), KernelError> {
    if minutes == 0 || 60 % minutes != 0 {
        return Err(invalid("minutes", "must divide 60"));
    }
    Ok(())
}
fn grid_starts(
    open: LocalMinute,
    close: LocalMinute,
    minutes: u16,
) -> Result<Vec<LocalMinute>, KernelError> {
    check_minutes(minutes)?;
    let mut cursor = open.minutes_since_midnight() / minutes * minutes;
    let mut out = Vec::new();
    while cursor < close.minutes_since_midnight() {
        out.push(LocalMinute::new((cursor / 60) as u8, (cursor % 60) as u8)?);
        cursor += minutes;
    }
    Ok(out)
}
pub fn expected_kr_minute_starts(minutes: u16) -> Result<Vec<LocalMinute>, KernelError> {
    let mut starts = grid_starts(KR_CONTINUOUS_OPEN, KR_CONTINUOUS_CLOSE, minutes)?;
    let auction = LocalMinute::new(
        KR_SESSION_COMPLETE.hour(),
        (u16::from(KR_SESSION_COMPLETE.minute()) / minutes * minutes) as u8,
    )?;
    if !starts.contains(&auction) {
        starts.push(auction);
    }
    Ok(starts)
}
pub fn expected_us_minute_starts(
    minutes: u16,
    early_close: bool,
) -> Result<Vec<LocalMinute>, KernelError> {
    grid_starts(
        US_REGULAR_OPEN,
        if early_close {
            US_EARLY_CLOSE
        } else {
            US_REGULAR_CLOSE
        },
        minutes,
    )
}
pub fn us_minute_session_tag(stamp_ns: i64, early_close: bool) -> &'static str {
    match us_session_phase(
        local_minute(stamp_ns, market_tz(MarketId::Us)),
        true,
        early_close,
    ) {
        UsSessionPhase::Pre => "PRE",
        UsSessionPhase::Regular => "REGULAR",
        UsSessionPhase::After => "AFTER",
        UsSessionPhase::Closed => "CLOSED",
    }
}

#[derive(Clone, Debug)]
pub struct IntradayIntegritySpec {
    pub market: MarketId,
    pub minutes: u16,
    pub cutoff_ns: Option<i64>,
    pub early_close_sessions: BTreeSet<NaiveDate>,
    pub require_regular_only: bool,
    pub price_basis: Option<String>,
    pub age_seconds: Option<f64>,
}
pub fn intraday_series_integrity(
    bars: &[Bar],
    calendar: &dyn TradingDayVerdict,
    spec: &IntradayIntegritySpec,
) -> Result<BarIntegrity, KernelError> {
    check_series(bars)?;
    check_minutes(spec.minutes)?;
    let tz = market_tz(spec.market);
    let observed: BTreeSet<_> = bars
        .iter()
        .map(|b| local_datetime(b.ts_ns(), tz).naive_local())
        .collect();
    let mut facts = BarIntegrityMetrics {
        observed_bars: count(observed.len())?,
        price_basis: spec.price_basis.clone(),
        age_seconds: spec.age_seconds,
        ..Default::default()
    };
    let mut findings = Findings::default();
    let (Some(first), Some(last)) = (observed.first(), observed.last()) else {
        findings.add(
            BarIntegrityVerdict::Unknown,
            IntegrityCode::ExpectedBarsUnknown,
        );
        return findings.finish(facts);
    };
    if spec.market == MarketId::Us {
        for b in bars {
            let date = local_datetime(b.ts_ns(), tz).date_naive();
            let tag = us_minute_session_tag(b.ts_ns(), spec.early_close_sessions.contains(&date));
            *facts.session_mix.entry(tag.to_owned()).or_insert(0) += 1;
        }
    }
    let cutoff = spec
        .cutoff_ns
        .map(|ns| local_datetime(ns, tz).naive_local());
    let span = Duration::minutes(i64::from(spec.minutes));
    let mut expected = BTreeSet::new();
    let mut known = true;
    for session in observed.iter().map(|s| s.date()).collect::<BTreeSet<_>>() {
        // Python constructs the grid on every observed date, including
        // closed dates. Calendar injection adds unknown propagation only.
        if calendar.is_open_day(session).is_none() {
            known = false;
            continue;
        }
        let starts = match spec.market {
            MarketId::Kr => expected_kr_minute_starts(spec.minutes)?,
            MarketId::Us => expected_us_minute_starts(
                spec.minutes,
                spec.early_close_sessions.contains(&session),
            )?,
        };
        for start in starts {
            let slot = session
                .and_hms_opt(u32::from(start.hour()), u32::from(start.minute()), 0)
                .ok_or(KernelError::Overflow)?;
            if slot < *first {
                continue;
            }
            if let Some(cutoff) = cutoff {
                if slot.checked_add_signed(span).ok_or(KernelError::Overflow)? > cutoff {
                    continue;
                }
            } else if slot > *last {
                continue;
            }
            expected.insert(slot);
        }
    }
    // Late slots cannot be expected, even when the calendar is unknown.
    if let Some(cutoff) = cutoff {
        for stamp in &observed {
            if stamp
                .checked_add_signed(span)
                .ok_or(KernelError::Overflow)?
                > cutoff
            {
                findings.add(
                    BarIntegrityVerdict::Lookahead,
                    IntegrityCode::BarAfterPitCutoff,
                );
                break;
            }
        }
    }
    if observed
        .iter()
        .any(|s| s.minute() % u32::from(spec.minutes) != 0)
    {
        findings.add(
            BarIntegrityVerdict::Misaligned,
            IntegrityCode::BarLabelOffGrid,
        );
    }
    if known {
        let missing: Vec<_> = expected.difference(&observed).collect();
        if !missing.is_empty() {
            findings.add(
                BarIntegrityVerdict::Gapped,
                IntegrityCode::InteriorBarMissing,
            );
        }
        facts.expected_bars = Some(count(expected.len())?);
        facts.gap_count = Some(count(missing.len())?);
        facts.coverage = if expected.is_empty() {
            None
        } else {
            Some(expected.intersection(&observed).count() as f64 / expected.len() as f64)
        };
        facts.max_gap_bars = Some(count(longest_missing(&expected, &observed))?);
        facts.missing_sample = missing
            .into_iter()
            .take(MISSING_SAMPLE_CAP)
            .map(|s| s.format("%Y-%m-%d %H:%M").to_string())
            .collect();
    } else {
        findings.add(
            BarIntegrityVerdict::Unknown,
            IntegrityCode::ExpectedBarsUnknown,
        );
    }
    if spec.require_regular_only && facts.session_mix.keys().any(|tag| tag != "REGULAR") {
        findings.add(
            BarIntegrityVerdict::Misaligned,
            IntegrityCode::SessionMixUntagged,
        );
    }
    findings.basis(spec.price_basis.as_deref());
    findings.finish(facts)
}

pub fn session_last_close(
    bars: &[Bar],
    market: MarketId,
    early_close_sessions: &BTreeSet<NaiveDate>,
    regular_only: bool,
) -> Result<BTreeMap<NaiveDate, Price>, KernelError> {
    check_series(bars)?;
    let mut out = BTreeMap::new();
    for bar in bars {
        if bar.close().raw() <= 0 {
            continue;
        }
        let date = local_datetime(bar.ts_ns(), market_tz(market)).date_naive();
        if market == MarketId::Us
            && regular_only
            && us_minute_session_tag(bar.ts_ns(), early_close_sessions.contains(&date)) != "REGULAR"
        {
            continue;
        }
        out.insert(date, bar.close());
    }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CrossTfBasis {
    pub verdict: BarIntegrityVerdict,
    pub code: Option<IntegrityCode>,
    pub overlap_sessions: usize,
    pub dev_pct_median: Option<f64>,
    pub dev_pct_spread_pp: Option<f64>,
    pub per_session: Vec<(String, f64)>,
}
impl CrossTfBasis {
    pub fn as_integrity(&self, price_basis: Option<&str>) -> Result<BarIntegrity, KernelError> {
        BarIntegrity::new(
            self.verdict,
            self.code.into_iter().collect(),
            BarIntegrityMetrics {
                observed_bars: count(self.overlap_sessions)?,
                cross_tf_dev_pct: self.dev_pct_median,
                price_basis: price_basis.map(str::to_owned),
                ..Default::default()
            },
        )
    }
}
#[derive(Clone, Copy, Debug)]
pub struct CrossTfSpec {
    pub min_overlap_sessions: usize,
    pub material_dev_pct: f64,
    pub constant_band_pp: f64,
}
impl Default for CrossTfSpec {
    fn default() -> Self {
        Self {
            min_overlap_sessions: CROSS_TF_MIN_OVERLAP_SESSIONS,
            material_dev_pct: CROSS_TF_MATERIAL_DEV_PCT,
            constant_band_pp: CROSS_TF_CONSTANT_BAND_PP,
        }
    }
}
pub fn cross_tf_basis_deviation(
    lower: &BTreeMap<NaiveDate, Price>,
    upper: &BTreeMap<NaiveDate, Price>,
    spec: &CrossTfSpec,
) -> Result<CrossTfBasis, KernelError> {
    if spec.min_overlap_sessions == 0 {
        return Err(KernelError::InvalidWindow);
    }
    for (name, value) in [
        ("material_dev_pct", spec.material_dev_pct),
        ("constant_band_pp", spec.constant_band_pp),
    ] {
        finite(Some(value), name)?;
        if value < 0.0 {
            return Err(invalid(name, "must be non-negative"));
        }
    }
    let mut scale = None;
    for price in lower.values().chain(upper.values()) {
        if let Some(left) = scale
            && left != price.scale()
        {
            return Err(KernelError::MixedScale {
                left,
                right: price.scale(),
            });
        }
        scale = Some(price.scale());
    }
    let mut per_session = Vec::new();
    for (date, lo) in lower {
        if let Some(hi) = upper.get(date)
            && lo.raw() > 0
            && hi.raw() > 0
        {
            let dev = (to_f64(*hi) / to_f64(*lo) - 1.0) * 100.0;
            finite(Some(dev), "cross_tf deviation")?;
            per_session.push((compact(date), dev));
        }
    }
    let mut result = CrossTfBasis {
        verdict: BarIntegrityVerdict::Unknown,
        code: Some(IntegrityCode::CrossTfInsufficientOverlap),
        overlap_sessions: per_session.len(),
        dev_pct_median: None,
        dev_pct_spread_pp: None,
        per_session,
    };
    let mut values: Vec<_> = result.per_session.iter().map(|(_, v)| *v).collect();
    if values.is_empty() {
        return Ok(result);
    }
    values.sort_by(f64::total_cmp);
    let n = values.len();
    let spread = values[n - 1] - values[0];
    let mid = if n % 2 == 0 {
        (values[n / 2 - 1] + values[n / 2]) / 2.0
    } else {
        values[n / 2]
    };
    result.dev_pct_median = Some(mid);
    result.dev_pct_spread_pp = Some(spread);
    if values.iter().all(|v| v.abs() < spec.material_dev_pct) {
        result.verdict = BarIntegrityVerdict::Complete;
        result.code = None;
    } else if n < spec.min_overlap_sessions { /* Statistics retained with UNKNOWN. */
    } else if values.iter().all(|v| v.abs() >= spec.material_dev_pct)
        && spread <= spec.constant_band_pp
    {
        result.verdict = BarIntegrityVerdict::SuspectCa;
        result.code = Some(IntegrityCode::CrossTfConstantBasisDeviation);
    } else {
        result.verdict = BarIntegrityVerdict::Misaligned;
        result.code = Some(IntegrityCode::CrossTfVaryingDeviation);
    }
    Ok(result)
}

#[derive(Clone, Debug, PartialEq)]
pub struct SuspectCaPrecision {
    pub flagged: usize,
    pub confirmed: usize,
    pub precision: Option<f64>,
    pub unmatched: Vec<(String, String)>,
    pub horizon_sessions: i64,
    pub distance_basis: &'static str,
    pub floor: f64,
}
impl SuspectCaPrecision {
    pub fn meets_floor(&self) -> bool {
        self.precision.is_some_and(|p| p >= self.floor)
    }
}
impl Serialize for SuspectCaPrecision {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut s = serializer.serialize_struct("SuspectCaPrecision", 8)?;
        s.serialize_field("flagged", &self.flagged)?;
        s.serialize_field("confirmed", &self.confirmed)?;
        s.serialize_field("precision", &self.precision)?;
        s.serialize_field("unmatched", &self.unmatched)?;
        s.serialize_field("horizon_sessions", &self.horizon_sessions)?;
        s.serialize_field("distance_basis", &self.distance_basis)?;
        s.serialize_field("precision_floor", &self.floor)?;
        s.serialize_field("meets_floor", &self.meets_floor())?;
        s.end()
    }
}
pub fn reconcile_suspect_ca(
    flags: &[(String, NaiveDate)],
    events: &[(String, NaiveDate)],
    sessions: Option<&[NaiveDate]>,
    horizon_sessions: i64,
    precision_floor: f64,
) -> Result<SuspectCaPrecision, KernelError> {
    if horizon_sessions < 0 {
        return Err(invalid("horizon_sessions", "must be non-negative"));
    }
    finite(Some(precision_floor), "precision_floor")?;
    if !(0.0..=1.0).contains(&precision_floor) {
        return Err(invalid("precision_floor", "must be in [0, 1]"));
    }
    let index: BTreeMap<_, _> = match sessions {
        Some(s) => s
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .enumerate()
            .map(|(i, d)| (d, i))
            .collect(),
        None => BTreeMap::new(),
    };
    let mut confirmed = 0;
    let mut unmatched = Vec::new();
    for (symbol, when) in flags {
        let matched = events.iter().any(|(other, event)| {
            if symbol != other {
                return false;
            }
            if index.is_empty() {
                i128::from((*when - *event).num_days().abs()) <= i128::from(horizon_sessions) * 2
            } else {
                match (index.get(when), index.get(event)) {
                    (Some(a), Some(b)) => a.abs_diff(*b) as u128 <= horizon_sessions as u128,
                    _ => false,
                }
            }
        });
        if matched {
            confirmed += 1;
        } else {
            unmatched.push((symbol.clone(), compact(when)));
        }
    }
    Ok(SuspectCaPrecision {
        flagged: flags.len(),
        confirmed,
        precision: if flags.is_empty() {
            None
        } else {
            Some(confirmed as f64 / flags.len() as f64)
        },
        unmatched,
        horizon_sessions,
        distance_basis: if index.is_empty() {
            "CALENDAR_DAYS"
        } else {
            "SESSIONS"
        },
        floor: precision_floor,
    })
}

/// Three opening-range refusals from `us_intraday.py:178-191`, in order.
/// Python's completion filter has no close-time check; this preserves that fact.
/// None means all checks passed, not UNKNOWN. No strategy or prior prices here.
pub fn opening_range_check(
    bars: &[Bar],
    now_ns: i64,
) -> Result<Option<IntegrityCode>, KernelError> {
    check_series(bars)?;
    let tz = market_tz(MarketId::Us);
    let now = local_datetime(now_ns, tz).naive_local();
    let current_minute = now
        .with_second(0)
        .and_then(|d| d.with_nanosecond(0))
        .ok_or(KernelError::Overflow)?;
    let mut completed = Vec::new();
    for bar in bars {
        let start = local_datetime(bar.ts_ns(), tz).naive_local();
        if start.date() != now.date() || local_minute(bar.ts_ns(), tz) < US_REGULAR_OPEN {
            continue;
        }
        if start
            .checked_add_signed(Duration::minutes(1))
            .ok_or(KernelError::Overflow)?
            <= current_minute
        {
            completed.push(start);
        }
    }
    if completed.len() < 15 {
        return Ok(Some(IntegrityCode::InsufficientCompletedBars));
    }
    let first = completed[0];
    if first.hour() != u32::from(US_REGULAR_OPEN.hour())
        || first.minute() != u32::from(US_REGULAR_OPEN.minute())
        || first.second() != 0
    {
        return Ok(Some(IntegrityCode::MissingOpeningBar));
    }
    for width in [5, 15] {
        let end = first
            .checked_add_signed(Duration::minutes(width))
            .ok_or(KernelError::Overflow)?;
        if completed.iter().filter(|start| **start < end).count() != width as usize {
            return Ok(Some(IntegrityCode::IncompleteOpeningRange));
        }
    }
    Ok(None)
}
