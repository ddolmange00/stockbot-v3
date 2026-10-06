//! The KR liquidity floor of `STRATEGY.md` §2 as the runner applies it: the
//! intraday cumulative turnover floor `SESSION.ACTIVITY` publishes for the
//! §5-1 X-1 confirmation (`derive.rs`) and the §2 floor a KR discovery must
//! clear (`runner.rs`, the universe gate) — the legacy recalibration's "one
//! value for every consumer" (`krx_universe.py` 2026-09-06: universe floor,
//! X-1, desk methodology).
//!
//! The rule is [`stock_strategy::universe`] — the legacy constants and
//! estimator, verbatim; this module finds its inputs at an instant.
//!
//! # Anchor
//!
//! A reading is for the latest completed session `L` it knows. Its floor is
//! the one of the samples ending at the first session of `L`'s month
//! ([`month_anchor`]): the legacy ledger was recomputed by the first scan that
//! saw a session of a new month, over the samples ending at that session, and
//! read for the rest of the month (the 2026-09 value 28.07억 is the rule's
//! output on 2026-08-04 … 09-01). `SESSION.ACTIVITY` of session `S` reads with
//! `L` = the session before `S`; a discovery made on the `D1` bar of session
//! `L` reads with that `L`.
//!
//! # The cross-section of a session
//!
//! Every instrument of the market's universe (benchmarks left out) with a
//! completed `D1` bar of that session knowable at the cutoff:
//!
//! * its official traded value — the bar's own `turnover` (KRX `ACC_TRDVAL`
//!   of the board rows), else, for a bar of a trade without one, the value
//!   observed beside it and knowable at the cutoff (`daily_values.rs`, the
//!   KRX board's `ACC_TRDVAL`, `KRX_ONLY`); a bar of no trade states 0
//!   (dropped by the estimator, as a non-positive value always was); a bar
//!   neither states has none, never `close × volume`;
//! * its market cap as of the session — the newest knowable
//!   `krx_openapi_daily` row on or before it, else the KIS value master's
//!   ([`ReferenceBook::latest_on_or_before`]; the legacy
//!   `KrLakeDailyBars.official_cross_section` over
//!   `stock_analysis::market_breadth::kr_membership`), within the rows the
//!   book holds (`derive_reference.rs`, its 62-day window): a session past it
//!   has no cap, so no cohort, and is skipped and counted.
//!
//! The sessions read are the calendar's open days ending at the anchor, newest
//! first, at most `3 × LOOKBACK_SESSIONS` of them (`collect_samples`). The
//! legacy walked its *collected* days, so a session nobody collected did not
//! count toward the sixty; here it does (it has fewer than
//! `MIN_CROSS_SECTION` rows and is skipped): a long collection gap reaches
//! back less far — fewer usable sessions, never another estimator.
//!
//! # Cutoff
//!
//! Bars (`available_at_ns`) and reference rows (`knowable_ns`) knowable at the
//! cutoff only. The session floor is read at the session's regular open
//! ([`session_cutoff`]): one value per session — the same for a running host,
//! a restarted one and a journal replay of the session, whatever arrived after
//! the open. A discovery reads at its decision instant.

use std::collections::HashMap;

use chrono::{Datelike, NaiveDate};
use serde::Serialize;
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_strategy::universe::{
    CrossRow, LIQUIDITY_FLOOR_RULE, LOOKBACK_SESSIONS, LiquidityFloor, anchor_session,
    collect_samples, compute_liquidity_floor,
};

use super::BarStore;
use super::daily_values::{DailyValueBook, bar_value, filled};
use super::derive_acc::walk;
use super::derive_reference::{ReferenceBook, ReferenceSource};

/// The cap sources of a KR session's cross-section, in the order the legacy
/// reads them (`kr_membership` `CAP_SOURCES`).
pub const KR_CAP_SOURCES: [ReferenceSource; 2] = [
    ReferenceSource::KrxOpenapiDaily,
    ReferenceSource::KisValueMaster,
];

/// Sessions the floor may read: the legacy's `3 × lookback`.
const SESSIONS_READ: usize = 3 * LOOKBACK_SESSIONS;

/// One reading of the KR floor (module doc).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct KrFloorReading {
    /// The latest completed session the reading is for.
    pub latest: NaiveDate,
    /// The first session of `latest`'s month; `None` when the calendar does
    /// not know a day of it (the floor is then the fixed fallback).
    pub anchor: Option<NaiveDate>,
    /// What was knowable: bars and reference rows at or before it.
    pub cutoff_ns: i64,
    /// Instruments of the universe read (benchmarks left out).
    pub instruments: usize,
    /// [`LIQUIDITY_FLOOR_RULE`].
    pub rule: &'static str,
    /// The floor and its lineage.
    pub floor: LiquidityFloor,
}

/// The first open session of `latest`'s month, on or before `latest`
/// (module doc, "Anchor"); `None` when the calendar does not know a day of the
/// month up to `latest`.
pub fn month_anchor(calendar: &dyn MarketCalendar, latest: NaiveDate) -> Option<NaiveDate> {
    let mut sessions = Vec::new();
    let mut day = latest.with_day(1)?;
    while day <= latest {
        if calendar.is_open_day(day)? {
            sessions.push(day);
        }
        day = day.succ_opt()?;
    }
    anchor_session(&sessions)
}

/// The regular open of `session` — the cutoff of its `SESSION.ACTIVITY`
/// floor (module doc, "Cutoff"); `None` when the calendar has no session that
/// day.
pub fn session_cutoff(calendar: &dyn MarketCalendar, session: NaiveDate) -> Option<i64> {
    session_interval(Timeframe::D1, calendar, session)
        .ok()
        .flatten()
        .map(|interval| interval.start_ns)
}

/// The session before `session` on `calendar` — the latest completed session
/// a decision of `session` knows.
pub fn previous_session(calendar: &dyn MarketCalendar, session: NaiveDate) -> Option<NaiveDate> {
    walk(calendar, session, false)
}

fn local_date(market: MarketId, at_ns: i64) -> NaiveDate {
    local_datetime(at_ns, market_tz(market)).date_naive()
}

/// The market cap of `instrument` as of `session`, knowable at `cutoff_ns`
/// (module doc, "The cross-section of a session").
pub fn cap_as_of(
    refs: &ReferenceBook,
    instrument: &str,
    session: NaiveDate,
    cutoff_ns: i64,
) -> Option<f64> {
    KR_CAP_SOURCES.iter().find_map(|source| {
        refs.latest_on_or_before(*source, instrument, session, cutoff_ns)
            .and_then(|fact| fact.market_cap)
    })
}

/// The KR floor for the latest completed session `latest`, reading `universe`
/// (the market's instruments, benchmarks left out) from `bars`, `refs` and
/// `values` as knowable at `cutoff_ns` (module doc).
pub fn kr_floor(
    bars: &BarStore,
    refs: &ReferenceBook,
    values: &DailyValueBook,
    calendar: &dyn MarketCalendar,
    universe: &[&str],
    latest: NaiveDate,
    cutoff_ns: i64,
) -> KrFloorReading {
    let anchor = month_anchor(calendar, latest);
    let mut sessions: Vec<NaiveDate> = Vec::new();
    if let Some(anchor) = anchor {
        sessions.push(anchor);
        while sessions.len() < SESSIONS_READ {
            let Some(before) = sessions.last().and_then(|day| walk(calendar, *day, false)) else {
                break;
            };
            sessions.push(before);
        }
    }
    let index: HashMap<NaiveDate, usize> = sessions
        .iter()
        .enumerate()
        .map(|(position, day)| (*day, position))
        .collect();
    let mut cross: Vec<Vec<CrossRow>> = vec![Vec::new(); sessions.len()];
    if !sessions.is_empty() {
        for instrument in universe {
            for completed in bars
                .completed(instrument, Timeframe::D1)
                .filter(|completed| completed.provenance.available_at_ns <= cutoff_ns)
            {
                let day = local_date(MarketId::Kr, completed.bar.ts_ns());
                let Some(&position) = index.get(&day) else {
                    continue;
                };
                let bar = completed.bar;
                let turnover = bar_value(bar).or_else(|| {
                    values
                        .value(MarketId::Kr, instrument, day, cutoff_ns)
                        .and_then(|value| filled(bar, &value))
                        .and_then(|valued| bar_value(&valued))
                });
                cross[position].push(CrossRow {
                    turnover,
                    market_cap: cap_as_of(refs, instrument, day, cutoff_ns),
                });
            }
        }
    }
    let (samples, skipped) = collect_samples(sessions.into_iter().zip(cross));
    KrFloorReading {
        latest,
        anchor,
        cutoff_ns,
        instruments: universe.len(),
        rule: LIQUIDITY_FLOOR_RULE,
        floor: compute_liquidity_floor(&samples, skipped),
    }
}
