//! The `STRATEGY.md` §2 KR universe a discovery must belong to before it
//! becomes a candidate — market cap 500억 and liquidity 10억 since owner
//! decisions 2026-10-12 (`stock_strategy::universe` `KR_UNIVERSE_RULE`; before: 1,000억 and the
//! recalibrated liquidity floor),
//! no HARD designation (관리 · 투자위험 · 투자경고 · 거래정지 · 정리매매) — as the
//! runner reads it when the discovery planner signals (`runner.rs`
//! `decision_inputs`). The legacy applied it to its scan universe
//! (`krx_universe.py` `passes_kr_universe` over the official cross-section,
//! and the designation table of `stock_status.py`); the Rust discovery reads
//! every lane it holds, so the floors are applied to what it signals.
//!
//! # What is read, for a detection made on the `D1` bar of session `L`
//!
//! `L` is the latest session completed at the detection's instant
//! ([`completed_session`]) — the session of the daily bar a `D1` detector
//! fires on at that bar's completion.
//!
//! | input | reading |
//! |---|---|
//! | market cap | as of `L` — the KRX daily board's, else the KIS value master's (`liquidity_floor::cap_as_of`, the same cap the floor's cohort reads) |
//! | traded value | the mean over the 20 completed sessions through `L` (owner 2026-10-13 05:0x, `stock_strategy::universe::GATE_TURNOVER_SESSIONS`; before: `L`'s alone) of each session's official value: the bar's own (KRX `ACC_TRDVAL`), else — a bar of a trade without one — the one observed beside it (`daily_values.rs`, the KRX board's `ACC_TRDVAL`, `KRX_ONLY`); a bar of no trade states 0; never `close × volume`. Every session's value knowable at the decision; with `n` of the 20 known, `n ≥ 5` judges the mean of those `n` (a new listing, lead 46 2026-10-13) and every verdict states `TURNOVER_MEAN_N:<n>` (an admission on `TickReport::universe_admitted`), `n < 5` is `NOT_READY` with `TURNOVER_HISTORY_SHORT:<n>` (never a pass, never 0) |
//! | liquidity floor | the floor of `L` as the latest completed session (`liquidity_floor::kr_floor`) — the value `SESSION.ACTIVITY` publishes the session after `L` |
//! | designation | the latest `kr_status` observation made on or after `L` (`runner_inputs.rs`) — designations are sticky across the night a discovery is made in |
//!
//! Everything as knowable at the decision instant. The verdict
//! (`stock_strategy::universe::kr_universe`) tells a floor failed from an
//! input unknown: a floor failed or a HARD designation leaves the discovery
//! out with the reason; an input unknown leaves it out `NOT_READY` — never a
//! pass. A discovery left out signals again at the instrument's next view
//! (no candidate records it), so a later reading decides afresh.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::Serialize;
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::kr_status::Designation;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_strategy::universe::{
    GATE_TURNOVER_MIN_SESSIONS, GATE_TURNOVER_SESSIONS, KR_UNIVERSE_RULE, UniverseVerdict,
    kr_universe,
};

use stock_data::resample::session_interval;

use super::BarStore;
use super::daily_values::{DailyValueBook, bar_value, filled};
use super::derive_acc::walk;
use super::derive_reference::ReferenceBook;
use super::liquidity_floor::{KrFloorReading, cap_as_of, kr_floor, month_anchor, previous_session};
use super::runner_inputs::{DesignationReading, LakeInputs};

/// One discovery a §2 universe gate left out — this KR gate's or the US
/// floors' (`us_universe_gate.rs`) — (`runner.rs`
/// `TickReport::universe_excluded`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UniverseExclusion {
    /// The instrument.
    pub instrument: String,
    /// The strategy the discovery was for.
    pub strategy: String,
    /// The session of the detection's daily bar.
    pub session: NaiveDate,
    /// `BELOW_MARKET_CAP` · `BELOW_LIQUIDITY` · `DESIGNATED` (KR) ·
    /// `NOT_READY`.
    pub code: &'static str,
    /// What was read.
    pub detail: String,
}

/// What the gate reads (module doc).
pub struct GateInputs<'a> {
    pub bars: &'a BarStore,
    pub refs: &'a ReferenceBook,
    pub lake: &'a LakeInputs,
    /// The official traded values beside the bars that carry none.
    pub values: &'a DailyValueBook,
    pub calendar: &'a dyn MarketCalendar,
    /// The market's universe, benchmarks left out — the floor's cross-section.
    pub universe: &'a [&'a str],
}

/// The gate, with the floors it computed: one per month anchor, knowable
/// reference rows (`ReferenceBook::stamp`) and knowable official values
/// (`DailyValueBook::stamp`) — a cache, never state.
#[derive(Debug, Default)]
pub struct UniverseGate {
    floors: BTreeMap<NaiveDate, ((u64, u64), KrFloorReading)>,
    /// The readings computed since the last [`UniverseGate::take_computed`]:
    /// the §2 floor's evidence (`TickReport::liquidity_floors`).
    computed: Vec<KrFloorReading>,
}

/// The latest session of `calendar` completed at `at_ns`: the instant's own
/// session once its regular close has passed, else the one before it.
pub fn completed_session(calendar: &dyn MarketCalendar, at_ns: i64) -> Option<NaiveDate> {
    let day = local_datetime(at_ns, market_tz(calendar.market())).date_naive();
    let closed = session_interval(Timeframe::D1, calendar, day)
        .ok()
        .flatten()
        .is_some_and(|interval| interval.end_ns <= at_ns);
    if closed {
        Some(day)
    } else {
        walk(calendar, day, false)
    }
}

/// The official traded value of `instrument`'s `D1` bar of `session`,
/// knowable at `at_ns` (module doc): the bar's own statement, else the
/// value `values` holds of the session knowable then; `None` when neither
/// states it (an input unknown — `NOT_READY`).
fn session_turnover(
    bars: &BarStore,
    values: &DailyValueBook,
    instrument: &str,
    session: NaiveDate,
    at_ns: i64,
) -> Option<f64> {
    let bar = *bars
        .completed(instrument, Timeframe::D1)
        .filter(|completed| completed.provenance.available_at_ns <= at_ns)
        .filter(|completed| {
            local_datetime(completed.bar.ts_ns(), market_tz(MarketId::Kr)).date_naive() == session
        })
        .last()?
        .bar;
    bar_value(&bar).or_else(|| {
        values
            .value(MarketId::Kr, instrument, session, at_ns)
            .and_then(|value| filled(&bar, &value))
            .and_then(|valued| bar_value(&valued))
    })
}

/// The mean official traded value of `instrument` over the sessions with a value among the
/// [`GATE_TURNOVER_SESSIONS`] through `session` on `calendar` (module doc), each knowable at
/// `at_ns`: `(mean, the earliest of them, how many)`; `Err(known)` when fewer than
/// [`GATE_TURNOVER_MIN_SESSIONS`] had one.
fn mean_turnover(
    bars: &BarStore,
    values: &DailyValueBook,
    calendar: &dyn MarketCalendar,
    instrument: &str,
    session: NaiveDate,
    at_ns: i64,
) -> Result<(f64, NaiveDate, usize), usize> {
    let mut day = session;
    let mut first = session;
    let mut sum = 0.0;
    let mut known = 0;
    for read in 0..GATE_TURNOVER_SESSIONS {
        if read > 0 {
            match previous_session(calendar, day) {
                Some(before) => day = before,
                None => break,
            }
        }
        if let Some(value) = session_turnover(bars, values, instrument, day, at_ns) {
            sum += value;
            known += 1;
            first = day;
        }
    }
    if known < GATE_TURNOVER_MIN_SESSIONS {
        return Err(known);
    }
    let mean = sum / known as f64;
    Ok((mean, first, known))
}

impl UniverseGate {
    /// The floor a discovery on session `session` reads at `at_ns` (module
    /// doc).
    fn floor(
        &mut self,
        inputs: &GateInputs<'_>,
        session: NaiveDate,
        at_ns: i64,
    ) -> &KrFloorReading {
        let anchor = month_anchor(inputs.calendar, session).unwrap_or(session);
        let stamp = (
            inputs.refs.stamp(MarketId::Kr, at_ns),
            inputs.values.stamp(MarketId::Kr, at_ns),
        );
        let fresh = self
            .floors
            .get(&anchor)
            .is_some_and(|(held, reading)| *held == stamp && reading.latest == session);
        if !fresh {
            let reading = kr_floor(
                inputs.bars,
                inputs.refs,
                inputs.values,
                inputs.calendar,
                inputs.universe,
                session,
                at_ns,
            );
            self.computed.push(reading.clone());
            self.floors.insert(anchor, (stamp, reading));
            // A month's floor is read through that month; older anchors go.
            if let Some(oldest) = anchor.checked_sub_months(chrono::Months::new(2)) {
                self.floors.retain(|held, _| *held >= oldest);
            }
        }
        &self.floors[&anchor].1
    }

    /// The floor readings computed since the last call, oldest first.
    pub fn take_computed(&mut self) -> Vec<KrFloorReading> {
        std::mem::take(&mut self.computed)
    }

    /// Whether a KR discovery of `instrument` on session `session` belongs to
    /// the §2 universe at `at_ns` (module doc); `Err` = left out, with the
    /// exclusion's code and what was read.
    pub fn judge(
        &mut self,
        inputs: &GateInputs<'_>,
        instrument: &str,
        session: NaiveDate,
        at_ns: i64,
    ) -> Result<usize, (&'static str, String)> {
        let cap = cap_as_of(inputs.refs, instrument, session, at_ns);
        let turnover = mean_turnover(
            inputs.bars,
            inputs.values,
            inputs.calendar,
            instrument,
            session,
            at_ns,
        );
        let floor = self.floor(inputs, session, at_ns);
        // The gate's rule rides on every floor verdict (lead 46, 2026-10-12): a refusal in Shadow
        // says which floors it was judged under.
        let floor_text = format!(
            "floor {:.0} ({}, anchor {:?}), rule {KR_UNIVERSE_RULE}",
            floor.floor.value_krw,
            floor.floor.basis.code(),
            floor.anchor
        );
        let verdict = kr_universe(
            cap,
            turnover.ok().map(|(mean, _, _)| mean),
            floor.floor.value_krw,
        );
        if let UniverseVerdict::Below {
            floor: which,
            value,
            threshold,
        } = &verdict
        {
            if *which == "MARKET_CAP" {
                // Each exclusion names its own floor: the market cap's is the fixed §2
                // line, never the liquidity floor beside it (10-12 observations printed
                // the liquidity floor under a market-cap exclusion).
                return Err((
                    "BELOW_MARKET_CAP",
                    format!(
                        "{which} {value:.0} < {threshold:.0} on {session} — floor = the §2 \
                         market-cap line"
                    ),
                ));
            }
            // The desk's line: "<n>세션 평균 대금 x억 < 10억" (lead 46, 2026-10-13), and the
            // sessions it was the mean of.
            let (first, n) = turnover.map_or((session, 0), |(_, first, n)| (first, n));
            return Err((
                "BELOW_LIQUIDITY",
                format!(
                    "{n}세션 평균 대금 {:.1}억 < {:.0}억 ({first}~{session}) · TURNOVER_MEAN_N:{n} — \
                     {floor_text}",
                    value / 1e8,
                    threshold / 1e8
                ),
            ));
        }
        let mut unknown: Vec<String> = Vec::new();
        if let UniverseVerdict::Unknown { why } = &verdict {
            match turnover {
                // The cap was known: the traded value is what is short.
                Err(known) if cap.is_some_and(f64::is_finite) => unknown.push(format!(
                    "TURNOVER_HISTORY_SHORT:{known} — {GATE_TURNOVER_SESSIONS}세션 중 공식 거래대금 \
                     {known}세션 ({session}까지, {floor_text})"
                )),
                _ => unknown.push(format!("{why} ({session}, {floor_text})")),
            }
        }
        match inputs.lake.designation(instrument, at_ns, session) {
            DesignationReading::Decided {
                designation: Designation::Blocked { blocks, .. },
                observed_ns,
            } => {
                return Err((
                    "DESIGNATED",
                    format!(
                        "{} observed at {observed_ns}",
                        blocks
                            .iter()
                            .map(|block| block.code())
                            .collect::<Vec<_>>()
                            .join(",")
                    ),
                ));
            }
            DesignationReading::Decided {
                designation:
                    Designation::Unknown {
                        missing,
                        unknown_codes,
                    },
                observed_ns,
            } => unknown.push(format!(
                "kr_status at {observed_ns}: missing {missing:?}, outside the table {unknown_codes:?}"
            )),
            DesignationReading::Decided {
                designation: Designation::Clear { .. },
                ..
            } => {}
            DesignationReading::Unknown(why) => unknown.push(why),
        }
        if unknown.is_empty() {
            // Judged on the mean of `n` sessions (module doc): the caller states it.
            Ok(turnover.map_or(0, |(_, _, n)| n))
        } else {
            Err(("NOT_READY", unknown.join("; ")))
        }
    }
}
