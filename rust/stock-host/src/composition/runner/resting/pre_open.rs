//! The pre-open read (OVERHAUL-1103 D10; 정민님 2026-11-03 18:xx "진짜 트레이더처럼 시장을 읽고 종목을
//! 읽고 차트를 읽고 데이터를 읽고 판단해서"): from the morning batch to the open each seated resting
//! candidate is judged on the freshest estimate of its open — at the batch (KR 08:45, the US 08:25
//! ET), not only at the gap-down check (KR 08:55, the US 09:25 ET) — and every verdict is recorded
//! with its read.
//!
//! # The read ([`PreOpenInput`])
//!
//! * `P` — the instrument's open estimate (`ExtendedTapeBook::open_estimate`): KR NXT's pre-market
//!   last traded minute until the KRX opening call answers (08:54:30), then the call's expected
//!   price; the US the pre-market's last traded minute. Fresh = knowable and at most
//!   `OPEN_ESTIMATE_MAX_AGE_NS` old. The collector reads it for the seated candidates: the runner
//!   names them in `hot_demand.v1` `pre_open_seats` from KR 08:00 / US 08:00 ET to the open.
//! * The gap — `P` against the session before's completed D1 close, in bp and in thousandths of
//!   the instrument's D1 ATR (signed: a gap down is negative). A close of another session (the
//!   morning's D1 not in yet) is no close.
//! * The market's gap ([`market_gap_bp`]) — the median gap of the market's instruments the
//!   extended book reads with a fresh estimate (the lots and the seated candidates), from
//!   [`MARKET_MIN_NAMES`] of them; fewer = unknown. The runner reads no index future (the KOSPI200
//!   night future is the desk's collector's, not the runner's lake): the cross-section of the
//!   names it watches is its market read, stated as such.
//! * An overnight filing — a polled filing (KR DART, the US 8-K) first known after the session
//!   before's close; unknown without that close.
//!
//! # The verdict ([`decide`])
//!
//! | `P` | verdict | what the pass does |
//! |---|---|---|
//! | none fresh, no `X` under `E`, or not on `E`'s scale | `CANDIDATE_PREOPEN_NOT_JUDGED` | as before (the limit at `E`) |
//! | `P ≥ E` | `CANDIDATE_PREOPEN_AS_PLANNED` | the limit at `E` |
//! | `X < P < E` | `CANDIDATE_PREOPEN_BELOW_E` | the limit at `E`: the opening auction fills it at its price, about `P` |
//! | `P ≤ X` | `LADDER_ENTRY_OPEN_GAP_BELOW_X` | not placed (one already placed the clock withdraws at the gap check, ladder w3g) |
//!
//! Measured 11-03 (the lead, `research/gap1103/`; KR 53,728 · US 174,401 uptrend gap-down events,
//! date-clustered intervals, the cost model's costs): between `X` and `E` buying the open at `E`
//! equals moving the first tranche to the next rung before costs in every cell (market-wide or the
//! stock's own, 0.3–3 ATR, both markets) and skipping has no support — so no other action exists;
//! at or under `X` buying the open loses (KR −0.05 to −0.13 R, the US −0.27 to −0.42 R) and the
//! early hold is worth about +0.03 R (KR) / +0.09 R (US) a case. The read is recorded for the
//! same measurement on the runner's own candidates.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use serde::Serialize;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_features::{OpenEstimate, OpenEstimateGap};

use super::super::super::extended_tape::{NxtFloor, OPEN_ESTIMATE_MAX_AGE_NS};

/// The pre-open read's settings: the deploy's `runner.pre_open` (`shadow_config.rs`), [`Default`]
/// absent — on (정민님 2026-11-03 "켜"), NXT's default floor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct PreOpenPolicy {
    /// Whether the batch reads the estimate; off = the gap check alone (FIX-1025 D6, 08:55 /
    /// 09:25 ET), as before D10.
    pub enabled: bool,
    /// How much NXT's pre-market must have traded to be a KR estimate.
    pub nxt_floor: NxtFloor,
}

impl Default for PreOpenPolicy {
    fn default() -> PreOpenPolicy {
        PreOpenPolicy {
            enabled: true,
            nxt_floor: NxtFloor::default(),
        }
    }
}

/// The fewest names with a fresh estimate the market's gap is read from `[U]`.
pub const MARKET_MIN_NAMES: usize = 5;

/// When the read judged (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum PreOpenPhase {
    /// The morning batch, before the gap-down check (KR 08:45, the US 08:25 ET): a hold is judged
    /// again the next tick.
    #[serde(rename = "BATCH")]
    Batch,
    /// The gap-down check's span (KR 08:55, the US 09:25 ET, to the open): a hold is the
    /// session's.
    #[serde(rename = "GAP_CHECK")]
    GapCheck,
}

/// The verdict (module doc, "The verdict").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum PreOpenOutcome {
    /// Not judged (why): placed as before.
    NotJudged(&'static str),
    /// `P ≥ E`.
    AsPlanned,
    /// `X < P < E`: placed at `E`, the open fills it about `P`.
    BelowE,
    /// `P ≤ X`: not placed.
    BelowX,
}

/// [`PreOpenOutcome::NotJudged`]'s code.
pub const PREOPEN_NOT_JUDGED: &str = "CANDIDATE_PREOPEN_NOT_JUDGED";
/// [`PreOpenOutcome::NotJudged`]'s why when NXT's pre-market traded under the deploy's floor
/// ([`OpenEstimateGap::BelowFloor`]) — apart from `NO_ESTIMATE`, no traded minute or no answer (O-29).
pub const NXT_BELOW_FLOOR: &str = "NXT_BELOW_FLOOR";
/// [`PreOpenOutcome::AsPlanned`]'s code.
pub const PREOPEN_AS_PLANNED: &str = "CANDIDATE_PREOPEN_AS_PLANNED";
/// [`PreOpenOutcome::BelowE`]'s code.
pub const PREOPEN_BELOW_E: &str = "CANDIDATE_PREOPEN_BELOW_E";
/// [`PreOpenOutcome::BelowX`]'s code: the gap-down check's own (FIX-1025 D6).
pub const OPEN_GAP_BELOW_X: &str = "LADDER_ENTRY_OPEN_GAP_BELOW_X";

impl PreOpenOutcome {
    /// Contract string.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            PreOpenOutcome::NotJudged(_) => PREOPEN_NOT_JUDGED,
            PreOpenOutcome::AsPlanned => PREOPEN_AS_PLANNED,
            PreOpenOutcome::BelowE => PREOPEN_BELOW_E,
            PreOpenOutcome::BelowX => OPEN_GAP_BELOW_X,
        }
    }

    /// Whether it judged a fresh read.
    #[must_use]
    pub const fn judged(self) -> bool {
        !matches!(self, PreOpenOutcome::NotJudged(_))
    }
}

/// What one candidate's pre-open read took in (module doc, "The read").
#[derive(Clone, Debug)]
pub struct PreOpenInput {
    /// The scenario's `E`.
    pub entry: Price,
    /// Its `X` (the structure floor under `E`), when it states one.
    pub floor: Option<Price>,
    /// The open estimate, or why none.
    pub estimate: Result<OpenEstimate, OpenEstimateGap>,
    /// The instant judged.
    pub now: i64,
    /// The session before's completed D1 close.
    pub prev_close: Option<Price>,
    /// The instrument's D1 ATR, in price units.
    pub atr: Option<f64>,
    /// The market's gap (bp), and from how many names.
    pub market_gap: (Option<i64>, usize),
    /// An overnight filing; `None` = unknown.
    pub disclosure: Option<bool>,
}

/// One candidate's verdict and read, as the tick line and its draft's capital link record it
/// (module doc).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PreOpenDecision {
    /// The candidate.
    pub candidate: String,
    /// When.
    pub phase: PreOpenPhase,
    /// The verdict.
    pub outcome: PreOpenOutcome,
    /// Its code.
    pub code: &'static str,
    /// The estimate `P` (raw, scale).
    pub p: Option<(i64, u8)>,
    /// `P`'s source (`OpenEstimateSource::code`).
    pub source: Option<&'static str>,
    /// `P`'s as-of instant, Unix ns.
    pub p_as_of_ns: Option<i64>,
    /// `P`'s volume (KR NXT the session's shares, the call's expected volume; the US the minute's).
    pub p_volume: Option<i64>,
    /// Why there is no `P` to judge (the estimate's gap, its age).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_p: Option<String>,
    /// `E` (raw, scale).
    pub e: (i64, u8),
    /// `X` (raw, at `E`'s scale).
    pub x: Option<i64>,
    /// The session before's close (raw, at `E`'s scale).
    pub prev_close: Option<i64>,
    /// The stock's gap in bp of that close.
    pub gap_bp: Option<i64>,
    /// The same gap in thousandths of ATR.
    pub gap_atr_milli: Option<i64>,
    /// The market's gap in bp.
    pub market_gap_bp: Option<i64>,
    /// The names it was read from.
    pub market_names: usize,
    /// An overnight filing.
    pub disclosure: Option<bool>,
    /// A verdict of an earlier fresh read, carried while the estimate is stale (KR: the minutes
    /// between NXT's last pre-market minute and the KRX call's first answer).
    pub carried: bool,
}

impl PreOpenDecision {
    /// The notes a draft carries to its capital link (`plan.rs`: scale-0 numbers).
    #[must_use]
    pub fn notes(&self) -> Vec<(&'static str, i128)> {
        let mut notes: Vec<(&'static str, i128)> = vec![(
            match self.outcome {
                PreOpenOutcome::NotJudged(_) => "pre_open_not_judged",
                PreOpenOutcome::AsPlanned => "pre_open_as_planned",
                PreOpenOutcome::BelowE => "pre_open_below_e",
                PreOpenOutcome::BelowX => "pre_open_below_x",
            },
            1,
        )];
        if let Some((raw, scale)) = self.p {
            notes.push(("pre_open_p_raw", i128::from(raw)));
            notes.push(("pre_open_p_scale", i128::from(scale)));
        }
        let optional = [
            ("pre_open_gap_bp", self.gap_bp),
            ("pre_open_gap_atr_milli", self.gap_atr_milli),
            ("pre_open_market_gap_bp", self.market_gap_bp),
            ("pre_open_disclosure", self.disclosure.map(i64::from)),
        ];
        notes.extend(
            optional
                .into_iter()
                .filter_map(|(label, value)| value.map(|value| (label, i128::from(value)))),
        );
        notes
    }
}

/// `price` on `scale` (raw), when it can be.
fn on_scale(price: Price, scale: u8) -> Option<i64> {
    price.normalize_to(scale).ok().map(|price| price.raw())
}

/// `moved` (raw at `scale`) in thousandths of `atr` (price units), rounded; `None` for an ATR that
/// is not a positive number.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
fn atr_milli(moved: i128, scale: u8, atr: f64) -> Option<i64> {
    if !atr.is_finite() || atr <= 0.0 {
        return None;
    }
    let milli = ((moved as f64) / 10_f64.powi(i32::from(scale)) / atr * 1_000.0).round();
    (milli.is_finite() && milli.abs() < 1e15).then_some(milli as i64)
}

/// `p` against `close` in bp of `close` (raw, one scale); `None` for a close at or under zero.
#[must_use]
pub fn gap_bp(p: i64, close: i64) -> Option<i64> {
    if close <= 0 {
        return None;
    }
    i64::try_from((i128::from(p) - i128::from(close)) * 10_000 / i128::from(close)).ok()
}

/// The verdict on a read (module doc, "The verdict") for `candidate` in `phase`.
#[must_use]
pub fn decide(candidate: &str, phase: PreOpenPhase, input: &PreOpenInput) -> PreOpenDecision {
    let scale = input.entry.scale();
    let mut decision = PreOpenDecision {
        candidate: candidate.to_owned(),
        phase,
        outcome: PreOpenOutcome::NotJudged("NO_ESTIMATE"),
        code: PREOPEN_NOT_JUDGED,
        p: None,
        source: None,
        p_as_of_ns: None,
        p_volume: None,
        no_p: None,
        e: (input.entry.raw(), scale),
        x: input.floor.and_then(|floor| on_scale(floor, scale)),
        prev_close: input.prev_close.and_then(|close| on_scale(close, scale)),
        gap_bp: None,
        gap_atr_milli: None,
        market_gap_bp: input.market_gap.0,
        market_names: input.market_gap.1,
        disclosure: input.disclosure,
        carried: false,
    };
    let estimate = match &input.estimate {
        Ok(estimate) => estimate,
        Err(gap) => {
            decision.no_p = Some(format!("{gap:?}"));
            // O-29: NXT traded under the floor is its own reason, not "no estimate".
            if matches!(gap, OpenEstimateGap::BelowFloor { .. }) {
                decision.outcome = PreOpenOutcome::NotJudged(NXT_BELOW_FLOOR);
            }
            return decision;
        }
    };
    decision.source = Some(estimate.source.code());
    decision.p_as_of_ns = Some(estimate.as_of_ns);
    decision.p_volume = estimate.volume;
    decision.p = Some((estimate.price.raw(), estimate.price.scale()));
    if !estimate.fresh_at(input.now, OPEN_ESTIMATE_MAX_AGE_NS) {
        // Words that hold over the ticks of one estimate (the tick line logs a change only).
        decision.no_p = Some(match estimate.age_ns(input.now) {
            Some(_) => format!("stale: older than {OPEN_ESTIMATE_MAX_AGE_NS} ns"),
            None => format!("not knowable yet (received {})", estimate.received_ns),
        });
        decision.outcome = PreOpenOutcome::NotJudged("STALE");
        return decision;
    }
    let Some(p) = on_scale(estimate.price, scale) else {
        decision.outcome = PreOpenOutcome::NotJudged("SCALE");
        return decision;
    };
    if let Some(close) = decision.prev_close {
        decision.gap_bp = gap_bp(p, close);
        decision.gap_atr_milli = input
            .atr
            .and_then(|atr| atr_milli(i128::from(p) - i128::from(close), scale, atr));
    }
    decision.outcome = if p >= input.entry.raw() {
        PreOpenOutcome::AsPlanned
    } else {
        match decision.x {
            None => PreOpenOutcome::NotJudged("NO_X"),
            Some(x) if p <= x => PreOpenOutcome::BelowX,
            Some(_) => PreOpenOutcome::BelowE,
        }
    };
    decision.code = decision.outcome.code();
    decision
}

/// The median of `gaps` (bp) when there are at least [`MARKET_MIN_NAMES`] of them (module doc),
/// and how many there are.
#[must_use]
pub fn market_gap_bp(mut gaps: Vec<i64>) -> (Option<i64>, usize) {
    let names = gaps.len();
    if names < MARKET_MIN_NAMES {
        return (None, names);
    }
    gaps.sort_unstable();
    let middle = names / 2;
    let median = if names % 2 == 1 {
        gaps[middle]
    } else {
        (gaps[middle - 1] + gaps[middle]) / 2
    };
    (Some(median), names)
}

/// How long before its market's regular open the runner names the seated candidates to the
/// collector (module doc): KR from NXT's 08:00 pre-market (the AI selection's 08:33 read takes
/// their prices), the US from 08:00 ET.
#[must_use]
pub const fn watch_lead_ns(market: MarketId) -> i64 {
    const MINUTE: i64 = 60_000_000_000;
    match market {
        MarketId::Kr => 60 * MINUTE,
        MarketId::Us => 90 * MINUTE,
    }
}

/// What the read keeps across ticks (the runner's; not restored — a restart reads again).
#[derive(Debug, Default)]
pub(in crate::composition::runner) struct PreOpenState {
    /// Per market code: the market, its session date and regular open, and the instruments
    /// seated before that open, grown over the span (a seat taken once stays named until the
    /// open: the collector's poll and the extended book do not churn on the seats' reshuffles).
    pub(super) watched: BTreeMap<&'static str, (MarketId, NaiveDate, i64, BTreeSet<String>)>,
    /// Per candidate: the session, scenario revision and verdict of its last fresh read.
    pub(super) last: BTreeMap<String, (NaiveDate, u32, PreOpenDecision)>,
}

#[cfg(test)]
mod tests {
    use stock_features::OpenEstimateSource;

    use super::*;

    const NOW: i64 = 1_800_000_000_000_000_000;

    fn p(raw: i64) -> Price {
        Price::new(raw, 0).expect("a price")
    }

    fn estimate(raw: i64, age_ns: i64) -> Result<OpenEstimate, OpenEstimateGap> {
        Ok(OpenEstimate {
            price: p(raw),
            volume: Some(5_000),
            as_of_ns: NOW - age_ns,
            received_ns: NOW - age_ns,
            source: OpenEstimateSource::NxtPreMinute,
        })
    }

    /// `E` 10 000, `X` 9 500, the close 10 200, ATR 200: a read of `P`.
    fn input(raw: i64) -> PreOpenInput {
        PreOpenInput {
            entry: p(10_000),
            floor: Some(p(9_500)),
            estimate: estimate(raw, 30_000_000_000),
            now: NOW,
            prev_close: Some(p(10_200)),
            atr: Some(200.0),
            market_gap: (Some(-150), 12),
            disclosure: Some(false),
        }
    }

    /// `P ≥ E` is as planned; `X < P < E` is placed at `E` too (the open fills it about `P`) —
    /// each with its read: the gap against the close in bp and ATR, the market's gap, the source.
    #[test]
    fn an_estimate_over_x_places_the_entry_at_e() {
        for raw in [10_000, 10_150] {
            let decision = decide("C", PreOpenPhase::Batch, &input(raw));
            assert_eq!(decision.outcome, PreOpenOutcome::AsPlanned, "{raw}");
            assert_eq!(decision.code, PREOPEN_AS_PLANNED);
        }
        let decision = decide("C", PreOpenPhase::Batch, &input(9_800));
        assert_eq!(decision.outcome, PreOpenOutcome::BelowE);
        assert_eq!(decision.code, PREOPEN_BELOW_E);
        assert_eq!(decision.gap_bp, Some(-392), "(9 800 − 10 200) / 10 200");
        assert_eq!(decision.gap_atr_milli, Some(-2_000), "−400 / 200");
        assert_eq!(
            (decision.market_gap_bp, decision.market_names),
            (Some(-150), 12)
        );
        assert_eq!(decision.source, Some("NXT_PRE_MINUTE"));
        assert_eq!(decision.p_volume, Some(5_000));
        let notes = decision.notes();
        assert!(notes.contains(&("pre_open_below_e", 1)), "{notes:?}");
        assert!(
            notes.contains(&("pre_open_gap_atr_milli", -2_000)),
            "{notes:?}"
        );
        assert!(notes.contains(&("pre_open_disclosure", 0)), "{notes:?}");
    }

    /// Every note a draft carries is one its capital link records (`plan.rs` states each at scale
    /// 0 — a label it refused would refuse the draft).
    #[test]
    fn every_note_is_a_capital_link_number() {
        for raw in [10_000, 9_800, 9_300] {
            for (label, value) in decide("C", PreOpenPhase::Batch, &input(raw)).notes() {
                stock_runtime::tape::NumericObservation::new(label, value, 0)
                    .unwrap_or_else(|error| panic!("{label} {value}: {error:?}"));
            }
        }
    }

    /// `P ≤ X` holds with the gap check's own code, at `X` too, at the batch as at the check.
    #[test]
    fn an_estimate_at_or_under_x_holds_from_the_batch_on() {
        for (raw, phase) in [
            (9_500, PreOpenPhase::Batch),
            (9_300, PreOpenPhase::GapCheck),
        ] {
            let decision = decide("C", phase, &input(raw));
            assert_eq!(decision.outcome, PreOpenOutcome::BelowX, "{raw}");
            assert_eq!(decision.code, OPEN_GAP_BELOW_X);
            assert_eq!(decision.phase, phase);
        }
    }

    /// A stale, not yet knowable or absent estimate is not judged — placed as before — and so is
    /// a read without `X` under `E`.
    #[test]
    fn a_stale_or_absent_estimate_is_not_judged() {
        let stale = PreOpenInput {
            estimate: estimate(9_300, OPEN_ESTIMATE_MAX_AGE_NS + 1),
            ..input(9_300)
        };
        let decision = decide("C", PreOpenPhase::GapCheck, &stale);
        assert_eq!(decision.outcome, PreOpenOutcome::NotJudged("STALE"));
        assert_eq!(decision.code, PREOPEN_NOT_JUDGED);
        assert!(!decision.outcome.judged());
        let future = PreOpenInput {
            estimate: estimate(9_300, -1),
            ..input(9_300)
        };
        assert_eq!(
            decide("C", PreOpenPhase::Batch, &future).outcome,
            PreOpenOutcome::NotJudged("STALE")
        );
        let absent = PreOpenInput {
            estimate: Err(OpenEstimateGap::NotObserved),
            ..input(9_300)
        };
        let decision = decide("C", PreOpenPhase::Batch, &absent);
        assert_eq!(decision.outcome, PreOpenOutcome::NotJudged("NO_ESTIMATE"));
        assert_eq!(decision.no_p.as_deref(), Some("NotObserved"));
        // O-29: NXT traded under the floor is told apart, with what it traded.
        let thin = PreOpenInput {
            estimate: Err(OpenEstimateGap::BelowFloor {
                minutes: 2,
                volume: 119,
            }),
            ..input(9_300)
        };
        let decision = decide("C", PreOpenPhase::Batch, &thin);
        assert_eq!(decision.outcome, PreOpenOutcome::NotJudged(NXT_BELOW_FLOOR));
        assert_eq!(decision.code, PREOPEN_NOT_JUDGED);
        assert_eq!(
            decision.no_p.as_deref(),
            Some("BelowFloor { minutes: 2, volume: 119 }")
        );
        let no_x = PreOpenInput {
            floor: None,
            ..input(9_300)
        };
        assert_eq!(
            decide("C", PreOpenPhase::Batch, &no_x).outcome,
            PreOpenOutcome::NotJudged("NO_X")
        );
    }

    /// The US (the same depth): a pre-market minute on its own scale judged against `E` and `X`
    /// on theirs.
    #[test]
    fn a_us_pre_market_minute_is_judged_on_the_scenarios_scale() {
        let us = |raw: i64| Price::new(raw, 4).expect("a price");
        let read = |cents: i64| PreOpenInput {
            entry: us(1_000_000),
            floor: Some(us(950_000)),
            estimate: Ok(OpenEstimate {
                price: Price::new(cents, 2).expect("a price"),
                volume: Some(300),
                as_of_ns: NOW - 60_000_000_000,
                received_ns: NOW - 50_000_000_000,
                source: OpenEstimateSource::UsPreMinute,
            }),
            now: NOW,
            prev_close: Some(us(1_020_000)),
            atr: Some(2.0),
            market_gap: (None, 2),
            disclosure: None,
        };
        let decision = decide("C", PreOpenPhase::GapCheck, &read(9_800));
        assert_eq!(decision.outcome, PreOpenOutcome::BelowE);
        assert_eq!(
            decision.gap_atr_milli,
            Some(-2_000),
            "$98 against $102, ATR $2"
        );
        assert_eq!(decision.source, Some("US_PRE_MINUTE"));
        assert_eq!(
            decide("C", PreOpenPhase::Batch, &read(9_500)).outcome,
            PreOpenOutcome::BelowX,
            "$95.00 at X"
        );
    }

    /// The market's gap is the median of five or more names.
    #[test]
    fn the_market_gap_is_a_median_of_enough_names() {
        assert_eq!(
            market_gap_bp(vec![-100, -300, -200, 50, -150]),
            (Some(-150), 5)
        );
        assert_eq!(
            market_gap_bp(vec![-100, -300, -200, -150, -120, -400]),
            (Some(-175), 6)
        );
        assert_eq!(market_gap_bp(vec![-100, -300]), (None, 2));
        assert_eq!(gap_bp(9_800, 10_200), Some(-392));
        assert_eq!(gap_bp(9_800, 0), None);
    }
}
