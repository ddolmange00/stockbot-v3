//! `stock-research l2-daily` — the daily (`BAR_ONLY`) L2 harness
//! (`docs/research/2026-10-11-full-path-sim/README.md` §4, PM decision
//! 2026-10-11): a preregistered candidate file walked through a daily entry
//! trigger and the package's `SWING_PM_V4` lattice on the market's adjusted
//! `D1` view, net of the venue's fee schedule and slippage. Read-only:
//! the lake and the package are read, everything written lies under `--out`.
//!
//! # What is the runner's here
//!
//! | piece | source |
//! |---|---|
//! | the lattice (③ stop, stage 1′ break-even, stage 2 structure raise) | `stock_position::StrategyPolicy::evaluate` with the package's `SWING_PM_V4` thresholds, through the runner's own `manage::ladder_params` |
//! | the daily higher low | the runner's `manage::daily_higher_low` over the lane's completed bars, pivots from the entry's session on, the pivot window reaching back before it as the runner's does |
//! | the structural add (§7-1b) | `stock_position::policies::ladder::propose_structural_add`, its facts as `manage.rs` `ladder_facts` builds them: the prior swing high since the entry (or the last add's pivot), the daily close, EMA20, D1 Wilder ATR14 |
//! | the stop after an add | the reducer's raise `max(stop, tick_ceil(ceil((cost′ − 1R) / qty′)))`, the management R re-anchored at it |
//! | `X` confirmation → EXIT_BY_AVG | the package's `invalidation_confirm_bars` · `invalidation_confirm_buffer_bps` |
//! | `H = X − cushion × ATR` | `SWING_SCENARIO_FACTORY_V2`'s rounding: the delta up onto the price grid, `H` down onto the tick grid |
//! | fills, fees | `counterfactual` (`d1_bar_fill.v1`): a LIMIT fills only when the session traded through it, every fill pays `FeeSchedule::fill_fee` rounded up; slippage is the harness's [`SlipPolicy`] (below) |
//!
//! # What is approximated or off (`BAR_ONLY`)
//!
//! | runner | here |
//! |---|---|
//! | `X` judged on the KR closing-call print / US 15:55 ET | the daily close; the EXIT_BY_AVG sell fills at that close |
//! | the add, a `LIMIT DAY` at a bar decision's mark | decided at the next session's open on the previous close's facts, filled at that open |
//! | `H` touched by a print | the session's low (an open at or below it fills at the open) |
//! | the daily ATR over the bar store's window | Wilder over the lane's segment (the seed is forgotten within a few dozen bars) |
//! | stage 1 (H1 break-even), ① 선제손절, ③.42 역신호, X-1/X-3 entry gates, VI, spread, ADV, cash | off — no intraday history (KR M1 from 2026-08-20) |
//! | starter + ladder legs (`SWING_INVALIDATION_LADDER_V1`) | off — one tranche of 1R |
//! | ⑤ block disclosure exit, A11/A16 | off |
//! | slippage: the counterfactual's `slipped` — the cost model's rate, then the next tick against the order, on every MARKET fill | [`SlipPolicy`] `l2_slip.v2` (default): the rate exactly, to the price's unit, on a marketable fill inside the session (an intraday stop, a buy-stop, a line cross); none on the open or the close call or a resting limit. `--slip-policy v1` = the counterfactual's |
//! | a resting limit at a print equal to it | not filled (through only); `--t4-touch` fills a T4 limit at a touch (sensitivity) |
//!
//! # Ambiguity (`STRATEGY.md` §11)
//!
//! An intraday buy-stop fill on a session whose low also reached `H` cannot be
//! ordered from the bar. The row's result reads the stop after the fill (stop
//! first, as `counterfactual` does) and its `*_alt` columns the other order
//! (the entry session's stop not read); the row is flagged `ambiguous_entry`.
//!
//! # Outcomes
//!
//! `CLOSED` (every share sold) · `NOT_ENTERED` (no fill in the window, an
//! invalidation before it, a fill at or below `H`) · `REFUSED` (no bar, no
//! ATR, no `X`, `STOP_TOO_WIDE`, …) · `CENSORED` (a price cut in the view, the
//! lane's data ended, the data's end, the session guard) — a censored row is
//! never forced to a result; its mark at the last close is stated beside it.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use arrow::array::{
    Array, ArrayRef, BooleanArray, Float64Array, Int32Array, Int64Array, StringArray,
};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use chrono::NaiveDate;
use parquet::arrow::ArrowWriter;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::WriterProperties;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use stock_data::bar::Bar;
use stock_data::calendar::{local_datetime, market_tz};
use stock_data::cost::{KrCostModel, UsCostModel};
use stock_data::indicators::{AtrValue, ema_series, wilder_atr_prefixes};
use stock_data::tick::round_to_market_tick;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money, Price, Qty, RoundMode};
use stock_execution::FeeSchedule;
use stock_position::policies::Fired;
use stock_position::policies::ladder::{LadderAddFacts, LadderFacts, propose_structural_add};
use stock_position::policies::pyramid::{PyramidInputs, PyramidVerdict};
use stock_position::{
    LadderStage, ManageFacts, ManageFactsInput, PositionEvent, Proposal, Ratio, Side,
    StrategyParams, StrategyPolicy,
};
use stock_strategy::policy_params::{PPM, PositionPolicyParams, position_policy_params};

use crate::composition::counterfactual::{arm_state, fee_raw, key, slipped};
use crate::composition::manage::{daily_higher_low, ladder_params};

/// The harness: one identity for the triggers, the fill rule and the
/// management rule together — a change of any is a new version.
pub const GENERATOR: &str = "l2_daily.v1";
/// The daily fill rule (module doc).
pub const FILL_RULE: &str = "d1_trigger_fill.v1";
/// The daily management rule (module doc).
pub const PM_RULE: &str = "swing_ladder_d1.v1";
/// Evidence precision (`IMP-80` §5).
pub const PRECISION_TIER: &str = "BAR_ONLY";
/// The candidate file's schema.
pub const CANDIDATES_SCHEMA: &str = "l2_candidates.v1";
/// The trade file's schema.
pub const TRADES_SCHEMA: &str = "l2_trades.v1";
/// The manifest's schema.
pub const MANIFEST_SCHEMA: &str = "l2_manifest.v1";
/// Shares of the nominal 1R unit (`counterfactual::NOMINAL_R_SHARES`): R is a
/// ratio, only rounding depends on it.
pub const NOMINAL_R_SHARES: i64 = 1_000;
/// Sessions a lot may be followed before it is censored `HORIZON_CAP` — a
/// guard (ten years), not a holding rule (`STRATEGY.md` §7 has none).
pub const MAX_SESSIONS: usize = 2_520;
/// A lane whose last bar is this many calendar days older than the market's
/// newest session has ended (`counterfactual::SERIES_GAP_DAYS`).
pub const DATA_END_DAYS: i64 = 20;
/// The breakout chase cap `plan.rs` gives a breakout Family — the
/// `LINE_CROSS` trigger's limit.
pub const LINE_CROSS_CHASE_BP: i64 = 300;
/// Wilder ATR period (`FEATURE.atr_14`).
const ATR_PERIOD: usize = 14;
/// EMA window of the structural add's overheat line (`manage.rs`).
const EMA_WINDOW: usize = 20;
const BP: i128 = 10_000;

// ── vocabulary ───────────────────────────────────────────────────────────────

/// How a candidate enters (the preregistration's trigger axis).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Trigger {
    /// `MARKET` at the open of the first session after `T`.
    NextOpen,
    /// Buy-stop at the previous session's high on each session of the window;
    /// an open at or above it fills at the open.
    PriorHighStop,
    /// At the close of the first session of the window that closes above the
    /// previous session's high with its low above `X`.
    ReversalClose,
    /// Buy-stop at the entry line, its limit the breakout chase cap.
    LineCross,
    /// Resting `LIMIT` at the entry line.
    LimitAtLine,
    /// At the first close at or above the entry line.
    CloseConfirm,
    /// At `T`'s own close.
    AtClose,
    /// STR-31 §4 T3: once a completed session closes at or above the line
    /// (and `X` holds), the next session's `DAY LIMIT` at the chase cap.
    T3NextSession,
    /// STR-31 §4 T6: the first session after `T` only, a `DAY LIMIT` at the
    /// chase cap.
    T6OneShot,
}

impl Trigger {
    /// Every trigger.
    pub const ALL: [Trigger; 9] = [
        Trigger::NextOpen,
        Trigger::PriorHighStop,
        Trigger::ReversalClose,
        Trigger::LineCross,
        Trigger::LimitAtLine,
        Trigger::CloseConfirm,
        Trigger::AtClose,
        Trigger::T3NextSession,
        Trigger::T6OneShot,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            Trigger::NextOpen => "NEXT_OPEN",
            Trigger::PriorHighStop => "PRIOR_HIGH_STOP",
            Trigger::ReversalClose => "REVERSAL_CLOSE",
            Trigger::LineCross => "LINE_CROSS",
            Trigger::LimitAtLine => "LIMIT_AT_LINE",
            Trigger::CloseConfirm => "CLOSE_CONFIRM",
            Trigger::AtClose => "AT_CLOSE",
            Trigger::T3NextSession => "T3_NEXT_SESSION",
            Trigger::T6OneShot => "T6_ONE_SHOT",
        }
    }

    /// The trigger a code names.
    pub fn from_code(code: &str) -> Option<Trigger> {
        Trigger::ALL.into_iter().find(|t| t.code() == code)
    }

    /// Whether the trigger reads the entry line.
    pub const fn needs_line(self) -> bool {
        matches!(
            self,
            Trigger::LineCross
                | Trigger::LimitAtLine
                | Trigger::CloseConfirm
                | Trigger::T3NextSession
                | Trigger::T6OneShot
        )
    }
}

/// How `X` is found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum XRule {
    /// The lowest low of the sessions `from..=to` (both at or before `T`).
    RangeLow {
        /// First session.
        from: NaiveDate,
        /// Last session.
        to: NaiveDate,
    },
    /// The lowest low of the last `n` sessions ending at `T` (`T` included).
    LastNLow(u32),
    /// A level the file states, rounded to the nearest price unit.
    Given(f64),
}

/// One preregistered candidate (`l2_candidates.v1`).
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    /// Unique within the file.
    pub candidate_id: String,
    /// The lane.
    pub instrument: String,
    /// The decision session `T`: everything up to its close is known.
    pub decided: NaiveDate,
    /// The candidate set.
    pub source: String,
    /// The preregistered variant label (trigger × anchor).
    pub variant: String,
    /// How it enters.
    pub trigger: Trigger,
    /// Sessions after `T` the trigger may fill in.
    pub window: u32,
    /// The entry line, for the triggers that read one.
    pub entry_line: Option<f64>,
    /// How `X` is found.
    pub x_rule: XRule,
    /// `LINE_CROSS`'s chase cap in bp of the line; `None` = the runner's
    /// breakout cap ([`LINE_CROSS_CHASE_BP`]). The scan-setups catalog's own
    /// is 500 (`setups::CHASE_CAP`).
    pub chase_bp: Option<u32>,
    /// The setup's signal completed on `T` (`SetupHit::fired`): a
    /// `CLOSE_CONFIRM` candidate fills at `T`'s close (`setups::track`).
    pub fired: bool,
}

/// How a row ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Status {
    /// Every share sold.
    Closed,
    /// No fill.
    NotEntered,
    /// The plan could not be made.
    Refused,
    /// Never forced to a result.
    Censored,
}

impl Status {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            Status::Closed => "CLOSED",
            Status::NotEntered => "NOT_ENTERED",
            Status::Refused => "REFUSED",
            Status::Censored => "CENSORED",
        }
    }
}

/// The management variant a run states (the preregistration's management
/// and cap axes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Variant {
    /// `STOP_TOO_WIDE`: the widest `anchor − H`, ppm of the anchor; `None` =
    /// no cap (R stays one fixed unit).
    pub stop_width_cap_ppm: Option<u32>,
    /// Stage 1′ (MFE fallback break-even) on.
    pub fallback_breakeven: bool,
    /// §7-1b structural adds on (the runner adds in KR only).
    pub adds: bool,
}

/// How a fill pays slippage (E1 preregistration v2.3, audit ce3cb708 item 1).
///
/// `l2_slip.v1` is the runner counterfactual's `slipped` on every fill: the
/// MARKET rate, then the next tick against the order — about three times the
/// declared 5 bp on KR lanes, and charged on the open and close single-price
/// calls too. `l2_slip.v2` charges the declared rate exactly (to the price's
/// own unit, nearest) on a marketable fill inside the session (an intraday
/// stop, a buy-stop or line cross) and nothing on an auction fill (the open or
/// the close call: a next-open entry, a gap stop, an `X` close exit, a mark)
/// or a resting limit. The runner's own `slipped` is untouched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum SlipPolicy {
    #[serde(rename = "l2_slip.v1")]
    V1,
    #[serde(rename = "l2_slip.v2")]
    V2,
}

impl SlipPolicy {
    /// The manifest's id.
    pub const fn id(self) -> &'static str {
        match self {
            SlipPolicy::V1 => "l2_slip.v1",
            SlipPolicy::V2 => "l2_slip.v2",
        }
    }
}

/// A fill in the open or the close single-price call, or a resting limit's.
fn auction_fill(plan: &ManagePlan, price: Price, side: Side) -> Option<Price> {
    match plan.slip {
        SlipPolicy::V1 => slipped(plan.market, price, plan.slippage, side),
        SlipPolicy::V2 => Some(price),
    }
}

/// A marketable fill inside the session.
fn session_fill(plan: &ManagePlan, price: Price, side: Side) -> Option<Price> {
    match plan.slip {
        SlipPolicy::V1 => slipped(plan.market, price, plan.slippage, side),
        SlipPolicy::V2 => exact_slip(price, plan.slippage, side),
    }
}

/// `price × (1 ± rate)` to the price's own unit, nearest — no tick rounding.
fn exact_slip(price: Price, rate: Fixed, side: Side) -> Option<Price> {
    let unit = 10_i128.checked_pow(u32::from(rate.scale()))?;
    let factor = match side {
        Side::Buy => unit.checked_add(i128::from(rate.raw()))?,
        Side::Sell => unit.checked_sub(i128::from(rate.raw()))?,
    };
    let product = i128::from(price.raw()).checked_mul(factor)?;
    let raw = product.checked_add(unit / 2)?.div_euclid(unit);
    let moved = Price::new(i64::try_from(raw).ok()?, price.scale()).ok()?;
    (moved.raw() > 0).then_some(moved)
}

/// The lattice and the package values one run manages by.
#[derive(Clone, Debug)]
pub struct ManagePlan {
    /// The market.
    pub market: MarketId,
    /// The package's thresholds (`ladder_params`), the variant applied.
    pub params: StrategyParams,
    /// Pivot bars each side of a confirmed low.
    pub pivot_bars: usize,
    /// `H = X − cushion × ATR`, the cushion in ppm.
    pub hard_stop_cushion_ppm: u32,
    /// Closes in a row under `X` that confirm the break.
    pub confirm_bars: u32,
    /// How far under `X`, in bp of it.
    pub confirm_buffer_bps: u32,
    /// The lot's `X` close-confirm exit (`EXIT_BY_AVG`) on; off only in a
    /// research variant (`--no-x-exit`, E2 §3 (e)) — the pre-entry `X`
    /// invalidation stays either way.
    pub x_exit: bool,
    /// How fills pay slippage (`l2_slip.v2` unless asked otherwise).
    pub slip: SlipPolicy,
    /// A T4 limit fills when the low touches the line (sensitivity, audit
    /// item 3); off = only when the low trades through it (the preregistered
    /// rule).
    pub t4_touch: bool,
    /// A catalog pair's random control (`R0_<setup>:<timing>`, `X` = the last
    /// `n` sessions' low) whose fill lies in `(H, X]` takes the last `N`
    /// sessions' low as `X` instead — known at the decision (audit item 5,
    /// preregistration v2.3); `None` = refused as before. A fill at or under
    /// `H` stays `OPEN_AT_OR_BELOW_STOP`; the anchor study's controls and
    /// every non-control row are untouched.
    pub control_x_fallback: Option<u32>,
    /// The variant.
    pub variant: Variant,
    /// The venue's fee schedule.
    pub fees: FeeSchedule,
    /// The MARKET slippage rate.
    pub slippage: Fixed,
}

/// One sell.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Exit {
    /// Session (`YYYY-MM-DD`).
    pub date: String,
    /// Fill price.
    pub price: String,
    /// Shares.
    pub qty: i64,
    /// Why.
    pub cause: String,
}

/// One add.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Add {
    /// Session (`YYYY-MM-DD`).
    pub date: String,
    /// Fill price.
    pub price: String,
    /// Shares.
    pub qty: i64,
    /// The stop the fill left.
    pub stop_after: String,
}

/// What a managed lot came to.
#[derive(Clone, Debug, PartialEq)]
pub struct LotResult {
    /// `Closed` or `Censored`.
    pub status: Status,
    /// The closing cause or the censoring reason.
    pub reason: String,
    /// Sells.
    pub exits: Vec<Exit>,
    /// Adds.
    pub adds: Vec<Add>,
    /// Sessions held, the entry's included.
    pub sessions: usize,
    /// Last session read.
    pub last_date: NaiveDate,
    /// Σ buy notional, raw at the price scale.
    pub cost: i128,
    /// Σ sell notional.
    pub proceeds: i128,
    /// Σ fees.
    pub fees: i128,
    /// Highest high from the entry's session on.
    pub high: Price,
    /// Lowest low from the entry's session on.
    pub low: Price,
    /// The stop at the end.
    pub final_stop: Price,
    /// A censored lot's mark at its last close — every share sold there as a
    /// MARKET order: `(proceeds, fees)`.
    pub mark: Option<(i128, i128)>,
    /// Longest calendar gap between two held sessions, days.
    pub max_gap_days: i64,
}

/// One row of `l2_trades.v1`.
#[derive(Clone, Debug, PartialEq)]
pub struct Trade {
    /// The candidate.
    pub candidate: Candidate,
    /// How it ended.
    pub status: Status,
    /// Why (a refusal, a non-entry, an exit cause or a censoring reason).
    pub reason: String,
    /// `X`.
    pub x: Option<Price>,
    /// `H`.
    pub hard_stop: Option<Price>,
    /// ATR(14) at `T`, a price delta rounded up.
    pub atr: Option<Price>,
    /// The level `STOP_TOO_WIDE` reads `anchor − H` against.
    pub anchor: Option<Price>,
    /// Fill session.
    pub fill_date: Option<NaiveDate>,
    /// Fill price.
    pub fill: Option<Price>,
    /// Shares of the first fill.
    pub qty: Option<i64>,
    /// The 1R unit, raw at the price scale.
    pub budget: Option<i128>,
    /// The lot.
    pub lot: Option<LotResult>,
    /// The intraday fill shared its session with a touch of `H`.
    pub ambiguous_entry: bool,
    /// The lot under the other reading of that session.
    pub lot_alt: Option<LotResult>,
    /// The view moved bars past its last date (`AdjustedSeries::lookahead_risk`).
    pub lookahead_risk: bool,
    /// The view's factor revision.
    pub factor_revision: String,
}

// ── arithmetic ───────────────────────────────────────────────────────────────

fn ratio_bp(numerator: i128, denominator: i128) -> Option<i64> {
    if denominator <= 0 {
        return None;
    }
    i64::try_from(numerator.checked_mul(BP)?.div_euclid(denominator)).ok()
}

fn ceil_div(numerator: i128, denominator: i128) -> Option<i128> {
    if denominator <= 0 {
        return None;
    }
    Some(numerator.div_euclid(denominator) + i128::from(numerator.rem_euclid(denominator) != 0))
}

fn decimal(raw: i128, scale: u8) -> String {
    crate::composition::valuation::decimal(raw, scale)
}

fn text(value: Fixed) -> String {
    decimal(i128::from(value.raw()), value.scale())
}

fn date_of(bar: &Bar, market: MarketId) -> NaiveDate {
    local_datetime(bar.ts_ns(), market_tz(market)).date_naive()
}

/// `value` at `scale`, rounded to the nearest unit (an exact half up) — the
/// runner's `to_price` of a statistic (`manage.rs` `ladder_facts`).
fn price_of(value: f64, scale: u8) -> Option<Price> {
    let scaled = (value * 10f64.powi(i32::from(scale))).round();
    if !scaled.is_finite() || scaled <= 0.0 || scaled >= 9.0e15 {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)]
    let raw = scaled as i64;
    Price::new(raw, scale).ok()
}

/// `X − cushion × ATR` (`SWING_SCENARIO_FACTORY_V2` `hard_stop`): the delta
/// rounded up onto the price grid, `H` down onto the tick grid, `0 < H < X`.
pub fn hard_stop(market: MarketId, x: Price, atr: AtrValue, cushion_ppm: u32) -> Option<Price> {
    let cushion = f64::from(cushion_ppm) / f64::from(PPM);
    let delta = AtrValue::new(cushion * atr.stat(), atr.price_scale())
        .ok()?
        .to_price_delta(RoundMode::Up)
        .ok()?;
    if delta.scale() != x.scale() {
        return None;
    }
    let raw = x.raw().checked_sub(delta.raw())?;
    if raw <= 0 {
        return None;
    }
    let h = round_to_market_tick(market, Price::new(raw, x.scale()).ok()?, RoundMode::Down).ok()?;
    (h.raw() > 0 && h.raw() < x.raw()).then_some(h)
}

/// `close < X × (1 − buffer)`, exactly.
fn below_x(close: Price, x: Price, buffer_bps: u32) -> bool {
    i128::from(close.raw()) * BP < i128::from(x.raw()) * (BP - i128::from(buffer_bps))
}

// ── the lot ──────────────────────────────────────────────────────────────────

/// What [`manage_lot`] reads beyond the plan.
pub struct LotInput<'a> {
    /// The lane's bars of the segment the entry lies in, oldest first.
    pub bars: &'a [Bar],
    /// Wilder ATR(14) of each prefix of `bars` (`wilder_atr_prefixes`).
    pub atr: &'a [Option<AtrValue>],
    /// EMA(20) of the closes of each prefix of `bars`.
    pub ema20: &'a [Option<f64>],
    /// Index of the fill session in `bars`.
    pub entry_index: usize,
    /// The fill was at that session's close (the session's low came before it).
    pub fill_at_close: bool,
    /// The entry session's stop is not read (the ambiguous reading's other order).
    pub skip_entry_stop: bool,
    /// Fill price.
    pub fill: Price,
    /// Shares.
    pub qty: i64,
    /// `X`.
    pub x: Price,
    /// `H`.
    pub hard_stop: Price,
    /// The 1R unit, raw at the price scale.
    pub budget: i128,
    /// The segment ends at a cut of the view.
    pub cut_after: bool,
    /// The lane ended before its market's newest session.
    pub lane_ended: bool,
}

/// The facts the structural add reads at a decision on `bars[..=index]`
/// (`manage.rs` `ladder_facts`): the latest daily higher low since the entry,
/// when its pivot is newer than the last add's; the highest high from the
/// entry (or the bar after the last add's pivot) to it; the close; EMA20.
fn add_facts(
    bars: &[Bar],
    index: usize,
    entry_index: usize,
    last_add_pivot: Option<usize>,
    pivot_bars: usize,
    ema20: Option<f64>,
) -> Option<(LadderAddFacts, usize)> {
    let start = entry_index.saturating_sub(pivot_bars);
    let (pivot, _) = daily_higher_low(&bars[start..=index], entry_index - start, pivot_bars)?;
    let pivot = pivot + start;
    if last_add_pivot.is_some_and(|used| pivot <= used) {
        return None;
    }
    let from = last_add_pivot.map_or(entry_index, |used| used + 1);
    let high = (from..=pivot)
        .map(|i| bars[i].high())
        .max_by_key(|p| p.raw())?;
    let close = bars[index].close();
    Some((
        LadderAddFacts {
            prior_swing_high: high,
            daily_close: close,
            ema20: ema20.and_then(|value| price_of(value, close.scale())),
        },
        pivot,
    ))
}

/// The lot's books while it is managed.
struct Books {
    held: i64,
    cost: i128,
    proceeds: i128,
    fees: i128,
    exits: Vec<Exit>,
    adds: Vec<Add>,
}

/// Manages one lot from its fill (module doc). `None` = arithmetic or the
/// lattice refused.
#[allow(clippy::too_many_lines)]
pub fn manage_lot(plan: &ManagePlan, input: &LotInput<'_>) -> Option<LotResult> {
    let market = plan.market;
    let bars = input.bars;
    let scale = input.fill.scale();
    let instrument = InstrumentId::new("L2:SIM").ok()?;
    let ladder = plan.params.ladder?;
    let fee = |side: Side, price: Price, qty: i64| fee_raw(&plan.fees, side, price, qty, scale);
    let entry = &bars[input.entry_index];
    let mut books = Books {
        held: input.qty,
        cost: i128::from(input.fill.raw()).checked_mul(i128::from(input.qty))?,
        proceeds: 0,
        fees: fee(Side::Buy, input.fill, input.qty)?,
        exits: Vec::new(),
        adds: Vec::new(),
    };
    let base_qty = input.qty;
    let mut stop = input.hard_stop;
    let mut anchor: Option<Price> = None;
    let mut high_water: Option<Price> = None;
    let mut high = entry.high();
    let mut low = entry.low();
    let mut last_add_qty: Option<i64> = None;
    let mut last_add_pivot: Option<usize> = None;
    let mut pending_add: Option<(LadderAddFacts, usize)> = None;
    let mut pending_exit: Option<String> = None;
    let mut below: u32 = 0;
    let mut sessions = 0_usize;
    let mut seq = 0_u64;
    let mut max_gap_days = 0_i64;

    let sell_all = |books: &mut Books, date: NaiveDate, price: Price, cause: &str| -> Option<()> {
        let qty = books.held;
        books.proceeds = books
            .proceeds
            .checked_add(i128::from(price.raw()).checked_mul(i128::from(qty))?)?;
        books.fees = books.fees.checked_add(fee(Side::Sell, price, qty)?)?;
        books.exits.push(Exit {
            date: date.to_string(),
            price: text(price),
            qty,
            cause: cause.to_owned(),
        });
        books.held = 0;
        Some(())
    };
    let result = |books: Books,
                  status: Status,
                  reason: &str,
                  index: usize,
                  range: (Price, Price),
                  stop: Price,
                  mark: Option<(i128, i128)>,
                  sessions: usize,
                  max_gap_days: i64| LotResult {
        status,
        reason: reason.to_owned(),
        exits: books.exits,
        adds: books.adds,
        sessions,
        last_date: date_of(&bars[index], market),
        cost: books.cost,
        proceeds: books.proceeds,
        fees: books.fees,
        high: range.0,
        low: range.1,
        final_stop: stop,
        mark,
        max_gap_days,
    };

    for index in input.entry_index..bars.len() {
        let bar = &bars[index];
        let date = date_of(bar, market);
        let entry_session = index == input.entry_index;
        if !entry_session {
            let gap = (date - date_of(&bars[index - 1], market)).num_days();
            max_gap_days = max_gap_days.max(gap);
        }
        sessions += 1;
        let (open, bar_high, bar_low, close) = (bar.open(), bar.high(), bar.low(), bar.close());
        if bar_high.raw() > high.raw() {
            high = bar_high;
        }
        if bar_low.raw() < low.raw() {
            low = bar_low;
        }
        if !entry_session {
            // An exit the lattice decided at the previous close sells at this open.
            if let Some(cause) = pending_exit.take() {
                let price = auction_fill(plan, open, Side::Sell)?;
                sell_all(&mut books, date, price, &cause)?;
                return Some(result(
                    books,
                    Status::Closed,
                    &cause,
                    index,
                    (high, low),
                    stop,
                    None,
                    sessions,
                    max_gap_days,
                ));
            }
            // A stop the open is already through sells there.
            if open.raw() <= stop.raw() {
                let price = auction_fill(plan, open, Side::Sell)?;
                sell_all(&mut books, date, price, "PROTECTIVE_STOP_GAP")?;
                return Some(result(
                    books,
                    Status::Closed,
                    "PROTECTIVE_STOP_GAP",
                    index,
                    (high, low),
                    stop,
                    None,
                    sessions,
                    max_gap_days,
                ));
            }
            // The add decided on the previous close's facts, at this open.
            if let Some((facts, pivot)) = pending_add.take() {
                let held = books.held;
                let avg_raw = i64::try_from(ceil_div(books.cost, i128::from(held))?).ok()?;
                let avg = Price::new(avg_raw, scale).ok()?;
                let per_share_risk = avg.raw() - anchor.unwrap_or(input.hard_stop).raw();
                let daily_atr = input.atr[index - 1].and_then(|atr| price_of(atr.stat(), scale));
                if per_share_risk > 0 {
                    let inputs = PyramidInputs {
                        market,
                        mark: open,
                        prior_high_water: high_water.unwrap_or(avg),
                        entry: avg,
                        per_share_risk: Price::new(per_share_risk, scale).ok()?,
                        current_stop: stop,
                        qty_open: Qty::new(held, 0).ok()?,
                        cost_basis: Money::new(i64::try_from(books.cost).ok()?, scale).ok()?,
                        risk_1r: Money::new(i64::try_from(input.budget).ok()?, scale).ok()?,
                        base_qty: Qty::new(base_qty, 0).ok()?,
                        last_add_qty: last_add_qty.map(|q| Qty::new(q, 0)).transpose().ok()?,
                        adds_taken: u32::try_from(books.adds.len()).ok()?,
                        lean: None,
                    };
                    if let Ok(PyramidVerdict::Add { qty, limit, .. }) =
                        propose_structural_add(&inputs, &facts, daily_atr, &ladder)
                    {
                        let add = qty.raw();
                        books.held += add;
                        books.cost = books
                            .cost
                            .checked_add(i128::from(limit.raw()).checked_mul(i128::from(add))?)?;
                        books.fees = books.fees.checked_add(fee(Side::Buy, limit, add)?)?;
                        // The reducer's raise on the add's fill.
                        let required = ceil_div(books.cost - input.budget, i128::from(books.held))?;
                        if required > 0 {
                            let raised = round_to_market_tick(
                                market,
                                Price::new(i64::try_from(required).ok()?, scale).ok()?,
                                RoundMode::Up,
                            )
                            .ok()?;
                            if raised.raw() > stop.raw() {
                                stop = raised;
                            }
                        }
                        anchor = Some(stop);
                        last_add_qty = Some(add);
                        last_add_pivot = Some(pivot);
                        books.adds.push(Add {
                            date: date.to_string(),
                            price: text(limit),
                            qty: add,
                            stop_after: text(stop),
                        });
                    }
                }
            }
        }
        // The protective stop inside the session.
        let read_stop = !(entry_session && (input.fill_at_close || input.skip_entry_stop));
        if read_stop && bar_low.raw() <= stop.raw() {
            let price = session_fill(plan, stop, Side::Sell)?;
            sell_all(&mut books, date, price, "PROTECTIVE_STOP")?;
            return Some(result(
                books,
                Status::Closed,
                "PROTECTIVE_STOP",
                index,
                (high, low),
                stop,
                None,
                sessions,
                max_gap_days,
            ));
        }
        let held = books.held;
        let avg_raw = i64::try_from(ceil_div(books.cost, i128::from(held))?).ok()?;
        let avg = Price::new(avg_raw, scale).ok()?;
        // X on the close → EXIT_BY_AVG at that close.
        if below_x(close, input.x, plan.confirm_buffer_bps) {
            below += 1;
        } else {
            below = 0;
        }
        if plan.x_exit && below >= plan.confirm_bars.max(1) {
            let price = auction_fill(plan, close, Side::Sell)?;
            let cause = if close.raw() < avg.raw() {
                "EXIT_BY_AVG_STOP_LOSS"
            } else {
                "EXIT_BY_AVG_TAKE_PROFIT"
            };
            sell_all(&mut books, date, price, cause)?;
            return Some(result(
                books,
                Status::Closed,
                cause,
                index,
                (high, low),
                stop,
                None,
                sessions,
                max_gap_days,
            ));
        }
        // The lattice at the close (`counterfactual::simulate`'s reading of
        // the high water: the entry session's close, then each session's high).
        let seen = if entry_session { close } else { bar_high };
        high_water = Some(match high_water {
            Some(h) if h.raw() >= seen.raw() => h,
            _ => seen,
        });
        let start = input.entry_index.saturating_sub(plan.pivot_bars);
        let higher_low = daily_higher_low(
            &bars[start..=index],
            input.entry_index - start,
            plan.pivot_bars,
        )
        .map(|(_, price)| price);
        let daily_atr = input.atr[index].and_then(|atr| price_of(atr.stat(), scale));
        let facts_input = ManageFactsInput {
            market,
            stage: LadderStage::InitialRisk,
            high_water,
            atr_at_entry: None,
            bars_held: None,
            trading_days_held: None,
            entry_structure_lo: None,
            target_at_entry: None,
            lean: None,
            forecast_axes: 0,
            risk_anchor_stop: anchor,
            pyramid: None,
            ladder: Some(LadderFacts {
                daily_higher_low: higher_low,
                daily_atr,
                intraday_low: None,
                add: None,
                playbook: None,
            }),
        };
        // A raise, then once more: the runner's next decision on the same
        // daily facts sees the raised stop.
        for _ in 0..2 {
            let state = arm_state(&instrument, held, avg, input.hard_stop, stop, input.budget)?;
            let facts = ManageFacts::new(facts_input.clone()).ok()?;
            seq += 1;
            let event = PositionEvent::MarketData {
                ordering: key(seq),
                last: close,
                structure_low: None,
            };
            match StrategyPolicy::with_facts(plan.params, facts).evaluate(&state, &event) {
                Ok(Some(Fired {
                    proposal: Proposal::RaiseStop { to },
                    ..
                })) => {
                    if to.raw() > stop.raw() {
                        stop = to;
                    } else {
                        break;
                    }
                }
                Ok(Some(Fired {
                    rule,
                    proposal: Proposal::Exit { .. },
                })) => {
                    pending_exit = Some(rule.code().to_owned());
                    break;
                }
                Ok(_) => break,
                Err(_) => return None,
            }
        }
        // The structural add's facts for the next open.
        pending_add = None;
        if plan.variant.adds && pending_exit.is_none() && stop.raw() >= avg.raw() {
            pending_add = add_facts(
                bars,
                index,
                input.entry_index,
                last_add_pivot,
                plan.pivot_bars,
                input.ema20[index],
            );
        }
        if sessions >= MAX_SESSIONS {
            let mark = mark_at(plan, close, books.held, scale);
            return Some(result(
                books,
                Status::Censored,
                "HORIZON_CAP",
                index,
                (high, low),
                stop,
                mark,
                sessions,
                max_gap_days,
            ));
        }
    }
    let last = bars.len() - 1;
    let reason = if input.cut_after {
        "SERIES_CUT"
    } else if input.lane_ended {
        "DATA_ENDED"
    } else {
        "OPEN_AT_DATA_END"
    };
    let mark = mark_at(plan, bars[last].close(), books.held, scale);
    Some(result(
        books,
        Status::Censored,
        reason,
        last,
        (high, low),
        stop,
        mark,
        sessions,
        max_gap_days,
    ))
}

/// A censored lot's mark: every share sold at `close` as a MARKET order.
fn mark_at(plan: &ManagePlan, close: Price, held: i64, scale: u8) -> Option<(i128, i128)> {
    let price = auction_fill(plan, close, Side::Sell)?;
    let proceeds = i128::from(price.raw()).checked_mul(i128::from(held))?;
    let fees = fee_raw(&plan.fees, Side::Sell, price, held, scale)?;
    Some((proceeds, fees))
}

/// Net and gross R of a lot in bp of the 1R unit; a censored lot's are its
/// mark's.
pub fn lot_r(lot: &LotResult, budget: i128) -> (Option<i64>, Option<i64>) {
    let (proceeds, fees) = match (lot.status, lot.mark) {
        (Status::Closed, _) => (lot.proceeds, lot.fees),
        (_, Some((mark, mark_fees))) => (lot.proceeds + mark, lot.fees + mark_fees),
        _ => return (None, None),
    };
    let gross = proceeds - lot.cost;
    (ratio_bp(gross - fees, budget), ratio_bp(gross, budget))
}

// ── the entry ────────────────────────────────────────────────────────────────

/// Where and how a candidate filled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fill {
    index: usize,
    price: Price,
    /// At the session's close (its low came before the fill).
    at_close: bool,
    /// Intraday after the open: a touch of `H` that session is ambiguous.
    intraday: bool,
    /// The level the width cap reads.
    anchor: Price,
}

/// Why no fill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NoFill {
    /// The window passed.
    Expired,
    /// A close confirmed `X` broken before any fill.
    Invalidated,
    /// The window runs past the segment (a cut or the data's end).
    Unfinished,
    /// Arithmetic refused.
    Arithmetic,
}

/// The buy-stop limit `tick_floor(line × (1 + chase))` (`plan.rs` sizing).
fn chase_limit(market: MarketId, line: Price, chase_bp: u32) -> Option<Price> {
    let raw = (i128::from(line.raw()) * (BP + i128::from(chase_bp))).div_euclid(BP);
    round_to_market_tick(
        market,
        Price::new(i64::try_from(raw).ok()?, line.scale()).ok()?,
        RoundMode::Down,
    )
    .ok()
}

/// The trigger walk over `bars[t+1..]` (module doc). `line` is the entry line
/// on the tick grid when the trigger reads one.
#[allow(clippy::too_many_lines)]
fn find_fill(
    plan: &ManagePlan,
    bars: &[Bar],
    t: usize,
    candidate: &Candidate,
    line: Option<Price>,
    x: Price,
) -> Result<Fill, NoFill> {
    let market = plan.market;
    let (trigger, window) = (candidate.trigger, candidate.window);
    // An auction fill (the open or the close call) and a marketable fill
    // inside the session (`SlipPolicy`).
    let buy = |price: Price| auction_fill(plan, price, Side::Buy);
    let cross = |price: Price| session_fill(plan, price, Side::Buy);
    // A close confirmation already complete at `T` fills at its close.
    if trigger == Trigger::CloseConfirm
        && candidate.fired
        && let Some(line) = line
        && bars[t].close().raw() >= line.raw()
    {
        let price = buy(bars[t].close()).ok_or(NoFill::Arithmetic)?;
        return Ok(Fill {
            index: t,
            price,
            at_close: true,
            intraday: false,
            anchor: line,
        });
    }
    if trigger == Trigger::AtClose {
        let price = buy(bars[t].close()).ok_or(NoFill::Arithmetic)?;
        return Ok(Fill {
            index: t,
            price,
            at_close: true,
            intraday: false,
            anchor: price,
        });
    }
    let cap = match (trigger, line) {
        (Trigger::LineCross | Trigger::T3NextSession | Trigger::T6OneShot, Some(line)) => Some(
            chase_limit(
                market,
                line,
                candidate
                    .chase_bp
                    .unwrap_or(u32::try_from(LINE_CROSS_CHASE_BP).unwrap_or(300)),
            )
            .ok_or(NoFill::Arithmetic)?,
        ),
        _ => None,
    };
    // STR-31 §4: a `DAY LIMIT` at `cap` placed at the open — marketable when
    // the open is at or under it (the open plus slippage, never above the
    // cap), else resting at the cap and filled only through it.
    let day_limit =
        |index: usize, open: Price, low: Price, cap: Price| -> Result<Option<Fill>, NoFill> {
            if open.raw() <= cap.raw() {
                let price = buy(open).ok_or(NoFill::Arithmetic)?;
                let price = if price.raw() <= cap.raw() { price } else { cap };
                return Ok(Some(Fill {
                    index,
                    price,
                    at_close: false,
                    intraday: false,
                    anchor: line.unwrap_or(price),
                }));
            }
            Ok((low.raw() < cap.raw()).then_some(Fill {
                index,
                price: cap,
                at_close: false,
                intraday: false,
                anchor: line.unwrap_or(cap),
            }))
        };
    let window = if trigger == Trigger::T6OneShot {
        1
    } else {
        usize::try_from(window.max(1)).unwrap_or(usize::MAX)
    };
    let mut below: u32 = 0;
    for index in t + 1..=t.saturating_add(window) {
        let Some(bar) = bars.get(index) else {
            return Err(NoFill::Unfinished);
        };
        let previous = &bars[index - 1];
        let (open, high, low, close) = (bar.open(), bar.high(), bar.low(), bar.close());
        let filled = match (trigger, line) {
            (Trigger::NextOpen, _) => Some(Fill {
                index,
                price: buy(open).ok_or(NoFill::Arithmetic)?,
                at_close: false,
                intraday: false,
                anchor: buy(open).ok_or(NoFill::Arithmetic)?,
            }),
            (Trigger::PriorHighStop, _) => {
                let level = previous.high();
                if open.raw() >= level.raw() {
                    Some(Fill {
                        index,
                        price: buy(open).ok_or(NoFill::Arithmetic)?,
                        at_close: false,
                        intraday: false,
                        anchor: level,
                    })
                } else if high.raw() >= level.raw() {
                    Some(Fill {
                        index,
                        price: cross(level).ok_or(NoFill::Arithmetic)?,
                        at_close: false,
                        intraday: true,
                        anchor: level,
                    })
                } else {
                    None
                }
            }
            (Trigger::ReversalClose, _) => {
                if close.raw() > previous.high().raw() && low.raw() > x.raw() {
                    let price = buy(close).ok_or(NoFill::Arithmetic)?;
                    Some(Fill {
                        index,
                        price,
                        at_close: true,
                        intraday: false,
                        anchor: price,
                    })
                } else {
                    None
                }
            }
            (Trigger::LineCross, Some(line)) => {
                let Some(cap) = cap else {
                    return Err(NoFill::Arithmetic);
                };
                if open.raw() >= line.raw() {
                    // Fired at the open: the DAY LIMIT at the cap.
                    day_limit(index, open, low, cap)?
                } else if high.raw() >= line.raw() {
                    // Fired inside the session: marketable at the line.
                    let price = cross(line).ok_or(NoFill::Arithmetic)?;
                    Some(Fill {
                        index,
                        price: if price.raw() <= cap.raw() { price } else { cap },
                        at_close: false,
                        intraday: true,
                        anchor: line,
                    })
                } else {
                    None
                }
            }
            (Trigger::LimitAtLine, Some(line)) => (low.raw() < line.raw()
                || (plan.t4_touch && low.raw() == line.raw()))
            .then(|| Fill {
                index,
                price: if open.raw() < line.raw() { open } else { line },
                at_close: false,
                intraday: false,
                anchor: line,
            }),
            (Trigger::CloseConfirm, Some(line)) => {
                if close.raw() >= line.raw() && !below_x(close, x, plan.confirm_buffer_bps) {
                    Some(Fill {
                        index,
                        price: buy(close).ok_or(NoFill::Arithmetic)?,
                        at_close: true,
                        intraday: false,
                        anchor: line,
                    })
                } else {
                    None
                }
            }
            (Trigger::T3NextSession, Some(line)) => {
                let confirmed = previous.close();
                match cap {
                    Some(cap)
                        if confirmed.raw() >= line.raw()
                            && !below_x(confirmed, x, plan.confirm_buffer_bps) =>
                    {
                        day_limit(index, open, low, cap)?
                    }
                    Some(_) => None,
                    None => return Err(NoFill::Arithmetic),
                }
            }
            (Trigger::T6OneShot, Some(_)) => match cap {
                Some(cap) => day_limit(index, open, low, cap)?,
                None => return Err(NoFill::Arithmetic),
            },
            _ => return Err(NoFill::Arithmetic),
        };
        if let Some(fill) = filled {
            return Ok(fill);
        }
        if below_x(close, x, plan.confirm_buffer_bps) {
            below += 1;
            if below >= plan.confirm_bars.max(1) {
                return Err(NoFill::Invalidated);
            }
        } else {
            below = 0;
        }
    }
    Err(NoFill::Expired)
}

/// One segment of a lane (between two cuts of the view) and what every
/// candidate in it reads: Wilder ATR(14) and EMA(20) of each prefix.
#[derive(Clone, Debug)]
pub struct Segment {
    /// First bar.
    pub start: usize,
    /// One past the last bar.
    pub end: usize,
    /// `wilder_atr_prefixes` over `bars[start..end]`.
    pub atr: Vec<Option<AtrValue>>,
    /// `ema_series(closes, 20)` over `bars[start..end]`.
    pub ema20: Vec<Option<f64>>,
}

/// One lane's bars on the view, as the harness reads them.
#[derive(Clone, Debug)]
pub struct Lane {
    /// Bars, oldest first.
    pub bars: Vec<Bar>,
    /// Their sessions.
    pub dates: Vec<NaiveDate>,
    /// The segments, in order; together they cover every bar.
    pub segments: Vec<Segment>,
    /// The view's flag.
    pub lookahead_risk: bool,
    /// The view's factor revision.
    pub factor_revision: String,
    /// The lane ended before the market's newest session.
    pub ended: bool,
}

impl Lane {
    /// The lane of `bars`, cut before each index of `cut_starts`, with every
    /// segment's ATR and EMA computed once. `None` when a kernel refuses a
    /// segment (mixed scales, unordered bars).
    pub fn new(
        bars: Vec<Bar>,
        dates: Vec<NaiveDate>,
        cut_starts: &[usize],
        lookahead_risk: bool,
        factor_revision: String,
        ended: bool,
    ) -> Option<Lane> {
        let mut bounds: Vec<usize> = cut_starts
            .iter()
            .copied()
            .filter(|&start| start > 0 && start < bars.len())
            .collect();
        bounds.sort_unstable();
        bounds.dedup();
        let mut segments = Vec::with_capacity(bounds.len() + 1);
        let mut start = 0;
        for end in bounds.into_iter().chain(std::iter::once(bars.len())) {
            if end <= start {
                continue;
            }
            let slice = &bars[start..end];
            let closes: Vec<Price> = slice.iter().map(Bar::close).collect();
            // A segment a kernel refuses (mixed scales, a non-positive price)
            // reads as unknown — its candidates are refused `NO_ATR` — and
            // the lane's other segments stay usable.
            segments.push(Segment {
                start,
                end,
                atr: wilder_atr_prefixes(slice, ATR_PERIOD)
                    .unwrap_or_else(|_| vec![None; slice.len()]),
                ema20: ema_series(&closes, EMA_WINDOW).unwrap_or_else(|_| vec![None; slice.len()]),
            });
            start = end;
        }
        Some(Lane {
            bars,
            dates,
            segments,
            lookahead_risk,
            factor_revision,
            ended,
        })
    }
}

fn row(candidate: &Candidate, status: Status, reason: &str) -> Trade {
    Trade {
        candidate: candidate.clone(),
        status,
        reason: reason.to_owned(),
        x: None,
        hard_stop: None,
        atr: None,
        anchor: None,
        fill_date: None,
        fill: None,
        qty: None,
        budget: None,
        lot: None,
        ambiguous_entry: false,
        lot_alt: None,
        lookahead_risk: false,
        factor_revision: String::new(),
    }
}

/// Simulates one candidate on its lane (module doc).
#[allow(clippy::too_many_lines)]
pub fn simulate(plan: &ManagePlan, lane: &Lane, candidate: &Candidate) -> Trade {
    let mut trade = row(candidate, Status::Refused, "");
    trade.lookahead_risk = lane.lookahead_risk;
    trade.factor_revision.clone_from(&lane.factor_revision);
    let stop_with = |mut trade: Trade, status: Status, reason: &str| {
        trade.status = status;
        reason.clone_into(&mut trade.reason);
        trade
    };
    let Ok(at) = lane.dates.binary_search(&candidate.decided) else {
        return stop_with(trade, Status::Refused, "NO_BAR_AT_DECISION");
    };
    // The segment holding `T`.
    let Some(segment) = lane
        .segments
        .iter()
        .find(|segment| segment.start <= at && at < segment.end)
    else {
        return stop_with(trade, Status::Refused, "NO_SEGMENT");
    };
    let (seg_start, seg_end) = (segment.start, segment.end);
    let bars = &lane.bars[seg_start..seg_end];
    let dates = &lane.dates[seg_start..seg_end];
    let cut_after = seg_end < lane.bars.len();
    let t = at - seg_start;
    let scale = bars[t].close().scale();
    let (atr, ema20) = (&segment.atr, &segment.ema20);
    let Some(atr_t) = atr[t] else {
        return stop_with(trade, Status::Refused, "NO_ATR");
    };
    trade.atr = atr_t.to_price_delta(RoundMode::Up).ok();
    let x = match candidate.x_rule {
        XRule::RangeLow { from, to } => {
            if to > candidate.decided || from > to {
                return stop_with(trade, Status::Refused, "X_RANGE_INVALID");
            }
            // A range reaching before the segment would read across a cut.
            if seg_start > 0 && from < dates[0] {
                return stop_with(trade, Status::Refused, "X_RANGE_ACROSS_CUT");
            }
            (0..=t)
                .filter(|&i| dates[i] >= from && dates[i] <= to)
                .map(|i| bars[i].low())
                .min_by_key(|p| p.raw())
        }
        XRule::LastNLow(n) => {
            let n = usize::try_from(n).unwrap_or(usize::MAX);
            if n == 0 {
                return stop_with(trade, Status::Refused, "X_RANGE_INVALID");
            }
            // Fewer sessions in the segment than asked would read across a cut
            // (or before the lane's first bar).
            if t + 1 < n {
                return stop_with(trade, Status::Refused, "X_RANGE_ACROSS_CUT");
            }
            bars[t + 1 - n..=t]
                .iter()
                .map(Bar::low)
                .min_by_key(|p| p.raw())
        }
        XRule::Given(value) => price_of(value, scale)
            .and_then(|raw| round_to_market_tick(plan.market, raw, RoundMode::Down).ok()),
    };
    let Some(x) = x else {
        return stop_with(trade, Status::Refused, "NO_X");
    };
    trade.x = Some(x);
    let Some(h) = hard_stop(plan.market, x, atr_t, plan.hard_stop_cushion_ppm) else {
        return stop_with(trade, Status::Refused, "DEGENERATE_STOP");
    };
    trade.hard_stop = Some(h);
    let line = match (candidate.trigger.needs_line(), candidate.entry_line) {
        (true, Some(value)) => {
            // `SETUP_SCENARIO_FACTORY_V1` (STR-31 §3): up for a breakout-type
            // line, down for a resting limit.
            let mode = if candidate.trigger == Trigger::LimitAtLine {
                RoundMode::Down
            } else {
                RoundMode::Up
            };
            let rounded = price_of(value, scale)
                .and_then(|raw| round_to_market_tick(plan.market, raw, mode).ok());
            match rounded {
                Some(line) if line.raw() > x.raw() => Some(line),
                Some(_) => return stop_with(trade, Status::Refused, "X_NOT_BELOW_ENTRY"),
                None => return stop_with(trade, Status::Refused, "NO_ENTRY_LINE"),
            }
        }
        (true, None) => return stop_with(trade, Status::Refused, "NO_ENTRY_LINE"),
        (false, _) => None,
    };
    if below_x(bars[t].close(), x, plan.confirm_buffer_bps) {
        return stop_with(trade, Status::Refused, "INVALIDATED_AT_DECISION");
    }
    let fill = match find_fill(plan, bars, t, candidate, line, x) {
        Ok(fill) => fill,
        Err(NoFill::Expired) => return stop_with(trade, Status::NotEntered, "EXPIRED"),
        Err(NoFill::Invalidated) => {
            return stop_with(trade, Status::NotEntered, "INVALIDATED_BEFORE_FILL");
        }
        Err(NoFill::Unfinished) => {
            let reason = if cut_after {
                "WINDOW_ACROSS_CUT"
            } else {
                "WINDOW_PAST_DATA"
            };
            return stop_with(trade, Status::Censored, reason);
        }
        Err(NoFill::Arithmetic) => return stop_with(trade, Status::Refused, "ARITHMETIC"),
    };
    trade.anchor = Some(fill.anchor);
    trade.fill_date = Some(dates[fill.index]);
    // Audit item 5: a catalog control opening in `(H, X]` re-anchors on a
    // longer low known at the decision, or stays refused below.
    let catalog_control = candidate.source.starts_with("R0_") && candidate.source.contains(':');
    let (x, h) = match (plan.control_x_fallback, candidate.x_rule) {
        (Some(n), XRule::LastNLow(_))
            if catalog_control && h.raw() < fill.price.raw() && fill.price.raw() <= x.raw() =>
        {
            let n = usize::try_from(n).unwrap_or(usize::MAX);
            let longer = (n > 0 && t + 1 >= n)
                .then(|| {
                    bars[t + 1 - n..=t]
                        .iter()
                        .map(Bar::low)
                        .min_by_key(|p| p.raw())
                })
                .flatten();
            match longer
                .filter(|low| low.raw() < fill.price.raw())
                .and_then(|low| {
                    hard_stop(plan.market, low, atr_t, plan.hard_stop_cushion_ppm)
                        .map(|stop| (low, stop))
                }) {
                Some((low, stop)) => {
                    trade.x = Some(low);
                    trade.hard_stop = Some(stop);
                    (low, stop)
                }
                None => (x, h),
            }
        }
        _ => (x, h),
    };
    if fill.price.raw() <= h.raw() {
        return stop_with(trade, Status::NotEntered, "OPEN_AT_OR_BELOW_STOP");
    }
    if fill.price.raw() <= x.raw() {
        return stop_with(trade, Status::Refused, "X_NOT_BELOW_FILL");
    }
    let width = i128::from(fill.anchor.raw()) - i128::from(h.raw());
    if width <= 0 {
        return stop_with(trade, Status::Refused, "DEGENERATE_GEOMETRY");
    }
    if let Some(cap) = plan.variant.stop_width_cap_ppm
        && width * i128::from(PPM) > i128::from(cap) * i128::from(fill.anchor.raw())
    {
        return stop_with(trade, Status::Refused, "STOP_TOO_WIDE");
    }
    let budget = width * i128::from(NOMINAL_R_SHARES);
    let risk = i128::from(fill.price.raw()) - i128::from(h.raw());
    let Ok(qty) = i64::try_from(budget.div_euclid(risk)) else {
        return stop_with(trade, Status::Refused, "ARITHMETIC");
    };
    if qty < 1 {
        return stop_with(trade, Status::Refused, "BELOW_ONE_SHARE");
    }
    trade.fill = Some(fill.price);
    trade.qty = Some(qty);
    trade.budget = Some(budget);
    let lane_ended = lane.ended && !cut_after;
    let input = |skip_entry_stop: bool| LotInput {
        bars,
        atr,
        ema20,
        entry_index: fill.index,
        fill_at_close: fill.at_close,
        skip_entry_stop,
        fill: fill.price,
        qty,
        x,
        hard_stop: h,
        budget,
        cut_after,
        lane_ended,
    };
    let Some(lot) = manage_lot(plan, &input(false)) else {
        return stop_with(trade, Status::Refused, "LATTICE_REFUSED");
    };
    trade.ambiguous_entry = fill.intraday && bars[fill.index].low().raw() <= h.raw();
    if trade.ambiguous_entry {
        trade.lot_alt = manage_lot(plan, &input(true));
    }
    trade.status = lot.status;
    trade.reason.clone_from(&lot.reason);
    trade.lot = Some(lot);
    trade
}

// ── the run ──────────────────────────────────────────────────────────────────

/// Why a run stopped.
#[derive(Debug, thiserror::Error)]
pub enum L2Error {
    /// The request or an input is refused.
    #[error("l2-daily refused: {0}")]
    Refused(String),
    /// A file could not be read or written.
    #[error("{path}: {error}")]
    Io {
        /// The file.
        path: String,
        /// What failed.
        error: std::io::Error,
    },
}

fn refused(reason: impl Into<String>) -> L2Error {
    L2Error::Refused(reason.into())
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> L2Error + '_ {
    move |error| L2Error::Io {
        path: path.display().to_string(),
        error,
    }
}

/// What one run is asked.
#[derive(Clone, Debug, Serialize)]
pub struct L2Request {
    /// The market code.
    pub market: String,
    /// The canonical lake.
    pub lake_root: PathBuf,
    /// `l2_candidates.v1`.
    pub candidates: PathBuf,
    /// The package's `strategy.toml`.
    pub package: PathBuf,
    /// The output directory; must not exist.
    pub out: PathBuf,
    /// The view's instant (ns).
    pub known_at_ns: i64,
    /// D1 months read, newest first.
    pub months: usize,
    /// `STOP_TOO_WIDE` cap override in ppm; `None` = the package's.
    pub stop_width_cap_ppm: Option<u32>,
    /// No cap at all (wins over the above).
    pub no_cap: bool,
    /// Stage 1′ on.
    pub fallback_breakeven: bool,
    /// Structural adds; `None` = the runner's (KR on, US off).
    pub adds: Option<bool>,
    /// The lot's `X` close-confirm exit off (E2 §3 (e)).
    pub no_x_exit: bool,
    /// The hard stop's cushion, ppm of ATR, instead of the package's (E2 §3
    /// (e)); `None` = the package's.
    pub cushion_ppm: Option<u32>,
    /// How fills pay slippage.
    pub slip_policy: SlipPolicy,
    /// T4 fills on a touch of the line (sensitivity).
    pub t4_touch: bool,
    /// The random controls' longer-low fallback (sessions).
    pub control_x_fallback: Option<u32>,
    /// Lanes to leave out (one id per line, or a CSV's first column).
    pub exclude_lanes: Option<PathBuf>,
    /// Worker threads.
    pub threads: usize,
}

/// `l2_manifest.v1`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    /// [`MANIFEST_SCHEMA`].
    pub schema: String,
    /// [`GENERATOR`].
    pub generator: String,
    /// [`FILL_RULE`].
    pub fill_rule: String,
    /// [`PM_RULE`].
    pub pm_rule: String,
    /// [`PRECISION_TIER`].
    pub precision_tier: String,
    /// [`TRADES_SCHEMA`].
    pub trades_schema: String,
    /// The view's price policy (`stock_data::adjust::view::PRICE_POLICY_RULE`).
    pub price_policy: String,
    /// The request.
    pub request: serde_json::Value,
    /// sha256 of the candidate file.
    pub candidates_sha256: String,
    /// sha256 of the package source as compiled (CRLF folded to LF).
    pub package_sha256: String,
    /// The compiled package hash.
    pub package_hash: String,
    /// The package's fingerprint PM axis (`pm_policy_version`): the `pm` key of
    /// a capital-priority row (STR-31 §5) measured with the package's own
    /// management. A variant run records what it changed in `manage`.
    pub pm_axis: String,
    /// sha256 of the running executable.
    pub engine_build: String,
    /// The management applied.
    pub manage: serde_json::Value,
    /// D1 partitions read: `period=YYYY-MM` → committed generation.
    pub d1_generations: BTreeMap<String, u64>,
    /// Rows by `status reason`.
    pub counts: BTreeMap<String, usize>,
    /// Rows written.
    pub rows: usize,
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The package's `SWING_PM_V4` as a [`ManagePlan`], its package hash and its
/// fingerprint PM axis (`pm_policy_version`).
///
/// # Errors
///
/// [`L2Error::Refused`] when the package does not compile or does not manage
/// by `SWING_PM_V4`.
pub fn manage_plan(
    market: MarketId,
    source: &str,
    variant: Variant,
) -> Result<(ManagePlan, String, String), L2Error> {
    let ctx = crate::packages::context(0).map_err(|e| refused(format!("compile context: {e}")))?;
    let compiled =
        stock_strategy::compile(source, &ctx).map_err(|e| refused(format!("package: {e}")))?;
    let declared = position_policy_params(&compiled.frozen.ir)
        .map_err(|e| refused(format!("position policy: {e}")))?;
    let PositionPolicyParams::Ladder(declared) = declared else {
        return Err(refused("the package does not manage by SWING_PM_V4"));
    };
    let mut params =
        ladder_params(&declared).map_err(|e| refused(format!("ladder params: {e}")))?;
    if !variant.fallback_breakeven
        && let Some(ladder) = params.ladder.as_mut()
    {
        // Stage 1′ off: an excursion no lot reaches.
        ladder.breakeven_fallback_mfe_r =
            Ratio::new(1_000_000, 1).map_err(|e| refused(e.to_string()))?;
    }
    let v3 = declared.v3();
    let pivot_bars = usize::try_from(declared.pivot_bars())
        .map_err(|_| refused("ladder_pivot_bars does not fit"))?;
    let (fees, slippage) = match market {
        MarketId::Kr => {
            let model = KrCostModel::default_2026().map_err(|e| refused(e.to_string()))?;
            let slippage = model.slippage_rate();
            (FeeSchedule::Kr(model), slippage)
        }
        MarketId::Us => {
            let model = UsCostModel::default_2026().map_err(|e| refused(e.to_string()))?;
            let slippage = model.slippage_rate();
            (FeeSchedule::Us(model), slippage)
        }
    };
    let plan = ManagePlan {
        market,
        params,
        pivot_bars,
        hard_stop_cushion_ppm: v3.hard_stop_cushion_atr_ppm(),
        confirm_bars: v3.invalidation_confirm_bars(),
        confirm_buffer_bps: v3.invalidation_confirm_buffer_bps(),
        x_exit: true,
        slip: SlipPolicy::V2,
        t4_touch: false,
        control_x_fallback: None,
        variant: Variant {
            stop_width_cap_ppm: variant.stop_width_cap_ppm.or(Some(v3.stop_width_cap_ppm())),
            ..variant
        },
        fees,
        slippage,
    };
    Ok((plan, compiled.package_hash, compiled.abi.pm_policy_version))
}

fn column<'b, A: 'static>(batch: &'b RecordBatch, name: &str) -> Result<&'b A, L2Error> {
    batch
        .column_by_name(name)
        .and_then(|array| array.as_any().downcast_ref::<A>())
        .ok_or_else(|| {
            refused(format!(
                "{CANDIDATES_SCHEMA}: column {name} missing or mistyped"
            ))
        })
}

/// `YYYYMMDD` as a date.
fn ymd(value: i32) -> Option<NaiveDate> {
    let month = u32::try_from(value / 100 % 100).ok()?;
    let day = u32::try_from(value % 100).ok()?;
    NaiveDate::from_ymd_opt(value / 10_000, month, day)
}

/// Reads `l2_candidates.v1` and returns its rows with the file's bytes.
///
/// # Errors
///
/// [`L2Error`] for an unreadable file, a missing or mistyped column, a
/// repeated `candidate_id` or a value outside its vocabulary.
pub fn read_candidates(path: &Path) -> Result<(Vec<Candidate>, Vec<u8>), L2Error> {
    let bytes = fs::read(path).map_err(io(path))?;
    let file = fs::File::open(path).map_err(io(path))?;
    let reader = ParquetRecordBatchReaderBuilder::try_new(file)
        .and_then(|builder| builder.build())
        .map_err(|e| refused(format!("{}: {e}", path.display())))?;
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for batch in reader {
        let batch = batch.map_err(|e| refused(format!("{}: {e}", path.display())))?;
        let id = column::<StringArray>(&batch, "candidate_id")?;
        let instrument = column::<StringArray>(&batch, "instrument")?;
        let decided = column::<Int32Array>(&batch, "decided")?;
        let source = column::<StringArray>(&batch, "source")?;
        let variant = column::<StringArray>(&batch, "variant")?;
        let trigger = column::<StringArray>(&batch, "trigger")?;
        let window = column::<Int32Array>(&batch, "window")?;
        let entry_line = column::<Float64Array>(&batch, "entry_line")?;
        let x_rule = column::<StringArray>(&batch, "x_rule")?;
        let x_from = column::<Int32Array>(&batch, "x_from")?;
        let x_to = column::<Int32Array>(&batch, "x_to")?;
        let x_given = column::<Float64Array>(&batch, "x_given")?;
        // Optional: only `LAST_N_LOW` reads it.
        let x_sessions = batch
            .column_by_name("x_sessions")
            .and_then(|array| array.as_any().downcast_ref::<Int32Array>());
        // Optional: the setup's chase cap and its "fired at T".
        let chase_bp = batch
            .column_by_name("chase_bp")
            .and_then(|array| array.as_any().downcast_ref::<Int32Array>());
        let fired = batch
            .column_by_name("fired")
            .and_then(|array| array.as_any().downcast_ref::<BooleanArray>());
        for i in 0..batch.num_rows() {
            let candidate_id = id.value(i).to_owned();
            if !seen.insert(candidate_id.clone()) {
                return Err(refused(format!("candidate_id {candidate_id} repeats")));
            }
            let bad = |what: &str| refused(format!("{candidate_id}: {what}"));
            let decided = ymd(decided.value(i)).ok_or_else(|| bad("decided is not YYYYMMDD"))?;
            let trigger =
                Trigger::from_code(trigger.value(i)).ok_or_else(|| bad("unknown trigger"))?;
            let window = u32::try_from(window.value(i)).map_err(|_| bad("window is negative"))?;
            let entry_line = (!entry_line.is_null(i)).then(|| entry_line.value(i));
            let x_rule = match x_rule.value(i) {
                "RANGE_LOW" => {
                    if x_from.is_null(i) || x_to.is_null(i) {
                        return Err(bad("RANGE_LOW needs x_from and x_to"));
                    }
                    XRule::RangeLow {
                        from: ymd(x_from.value(i)).ok_or_else(|| bad("x_from is not YYYYMMDD"))?,
                        to: ymd(x_to.value(i)).ok_or_else(|| bad("x_to is not YYYYMMDD"))?,
                    }
                }
                "LAST_N_LOW" => {
                    let n = x_sessions
                        .filter(|column| !column.is_null(i))
                        .map(|column| column.value(i))
                        .ok_or_else(|| bad("LAST_N_LOW needs x_sessions"))?;
                    XRule::LastNLow(u32::try_from(n).map_err(|_| bad("x_sessions is negative"))?)
                }
                "GIVEN" => {
                    if x_given.is_null(i) {
                        return Err(bad("GIVEN needs x_given"));
                    }
                    XRule::Given(x_given.value(i))
                }
                _ => return Err(bad("unknown x_rule")),
            };
            let chase_bp = chase_bp
                .filter(|column| !column.is_null(i))
                .map(|column| u32::try_from(column.value(i)))
                .transpose()
                .map_err(|_| bad("chase_bp is negative"))?;
            let fired = fired.is_some_and(|column| !column.is_null(i) && column.value(i));
            out.push(Candidate {
                candidate_id,
                instrument: instrument.value(i).to_owned(),
                decided,
                source: source.value(i).to_owned(),
                variant: variant.value(i).to_owned(),
                trigger,
                window,
                entry_line,
                x_rule,
                chase_bp,
                fired,
            });
        }
    }
    Ok((out, bytes))
}

/// The ids a lane-exclusion file names: one per line, or a CSV's first column
/// (a header naming `instrument`, `ticker` or `lane` is skipped).
fn read_exclusions(path: &Path) -> Result<HashSet<String>, L2Error> {
    let text = fs::read_to_string(path).map_err(io(path))?;
    Ok(text
        .lines()
        .filter_map(|line| line.split(',').next())
        .map(|id| id.trim().trim_matches('"').to_owned())
        .filter(|id| !id.is_empty() && !matches!(id.as_str(), "instrument" | "ticker" | "lane"))
        .collect())
}

/// The D1 partitions `load` read and their committed generations.
fn d1_generations(
    root: &Path,
    code: &str,
    months: &[String],
) -> Result<BTreeMap<String, u64>, L2Error> {
    let mut generations = BTreeMap::new();
    for month in months {
        let partition = format!("market={code}/tf=D1/{month}");
        let dir =
            stock_lake::layout::partition_dir(root, stock_analysis::bars::BARS_DATASET, &partition)
                .map_err(|e| refused(format!("{partition}: {e}")))?;
        let generation = stock_lake::layout::read_current(&dir)
            .map_err(|e| refused(format!("{partition}: {e}")))?
            .unwrap_or(0);
        generations.insert(month.clone(), generation);
    }
    Ok(generations)
}

/// One lane on the market's view (`edge::instrument_view`, the scan's view),
/// or the reason it cannot be read.
fn lane_of(
    id: &str,
    market: MarketId,
    load: &stock_analysis::bars::BarsLoad,
    basis: &stock_analysis::edge::MarketBasis,
    newest: Option<NaiveDate>,
) -> Result<Lane, &'static str> {
    let tz = market_tz(market);
    let raw = load.series.get(id).ok_or("NO_LANE")?;
    let (view, _) = stock_analysis::edge::instrument_view(id, tz, raw, &load.sources, basis)
        .map_err(|_| "VIEW_REFUSED")?;
    let bars = view.kernel_bars();
    let dates: Vec<NaiveDate> = bars.iter().map(|bar| date_of(bar, market)).collect();
    let ended = match (raw.last(), newest) {
        (Some(last), Some(newest)) => {
            (newest - local_datetime(last.ts_ns, tz).date_naive()).num_days() > DATA_END_DAYS
        }
        _ => false,
    };
    let cuts: Vec<usize> = view.cuts.iter().map(|cut| cut.index).collect();
    Lane::new(
        bars,
        dates,
        &cuts,
        view.lookahead_risk,
        view.factor_revision.clone(),
        ended,
    )
    .ok_or("LANE_REFUSED")
}

/// Runs `request` (module doc): reads the candidates, then each lane they name
/// on the market's view as of `known_at_ns` (one lane at a time per worker),
/// simulates every row, writes `trades.parquet` and `manifest.json` under
/// `out`.
///
/// # Errors
///
/// [`L2Error`] for a refused request, an unreadable input or an output that
/// cannot be written.
pub fn run(request: &L2Request) -> Result<Manifest, L2Error> {
    let market = MarketId::from_code(&request.market).map_err(|e| refused(e.to_string()))?;
    if request.out.exists() {
        return Err(refused(format!("{} exists already", request.out.display())));
    }
    let source = fs::read_to_string(&request.package)
        .map_err(io(&request.package))?
        .replace("\r\n", "\n");
    let variant = Variant {
        stop_width_cap_ppm: request.stop_width_cap_ppm,
        fallback_breakeven: request.fallback_breakeven,
        adds: request.adds.unwrap_or(market == MarketId::Kr),
    };
    let (mut plan, package_hash, pm_axis) = manage_plan(market, &source, variant)?;
    if request.no_cap {
        plan.variant.stop_width_cap_ppm = None;
    }
    if request.no_x_exit {
        plan.x_exit = false;
    }
    if let Some(ppm) = request.cushion_ppm {
        plan.hard_stop_cushion_ppm = ppm;
    }
    plan.slip = request.slip_policy;
    plan.t4_touch = request.t4_touch;
    plan.control_x_fallback = request.control_x_fallback;
    let t4_fill = if plan.t4_touch { "touch" } else { "through" };
    let (candidates, candidate_bytes) = read_candidates(&request.candidates)?;
    let excluded = match &request.exclude_lanes {
        Some(path) => read_exclusions(path)?,
        None => HashSet::new(),
    };
    let root = &request.lake_root;
    let code = market.code();
    let load = stock_analysis::bars::load_d1(root, code, request.months)
        .map_err(|e| refused(format!("bars: {e}")))?;
    let generations = d1_generations(root, code, &load.months)?;
    let basis = stock_analysis::edge::MarketBasis::load(root, market, &load, request.known_at_ns)
        .map_err(|e| refused(format!("price basis: {e}")))?;
    let tz = market_tz(market);
    let newest = load
        .series
        .values()
        .filter_map(|series| series.last().map(|bar| bar.ts_ns))
        .max()
        .map(|ns| local_datetime(ns, tz).date_naive());
    let mut by_lane: BTreeMap<&str, Vec<&Candidate>> = BTreeMap::new();
    for candidate in &candidates {
        by_lane
            .entry(candidate.instrument.as_str())
            .or_default()
            .push(candidate);
    }
    let groups: Vec<(&str, Vec<&Candidate>)> = by_lane.into_iter().collect();
    let next = AtomicUsize::new(0);
    let collected: Mutex<Vec<Trade>> = Mutex::new(Vec::with_capacity(candidates.len()));
    let lane_counts: Mutex<BTreeMap<&'static str, usize>> = Mutex::new(BTreeMap::new());
    let (plan_ref, load_ref, basis_ref, excluded_ref) = (&plan, &load, &basis, &excluded);
    std::thread::scope(|scope| {
        for _ in 0..request.threads.max(1) {
            scope.spawn(|| {
                let mut local: Vec<Trade> = Vec::new();
                let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((id, group)) = groups.get(i) else {
                        break;
                    };
                    if excluded_ref.contains(*id) {
                        *counts.entry("LANE_EXCLUDED").or_default() += 1;
                        local.extend(
                            group
                                .iter()
                                .map(|c| row(c, Status::Refused, "LANE_EXCLUDED")),
                        );
                        continue;
                    }
                    match lane_of(id, market, load_ref, basis_ref, newest) {
                        Ok(lane) => {
                            *counts.entry("READ").or_default() += 1;
                            local.extend(group.iter().map(|c| simulate(plan_ref, &lane, c)));
                        }
                        Err(reason) => {
                            *counts.entry(reason).or_default() += 1;
                            local.extend(group.iter().map(|c| row(c, Status::Refused, reason)));
                        }
                    }
                }
                collected
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend(local);
                let mut total = lane_counts.lock().unwrap_or_else(PoisonError::into_inner);
                for (reason, n) in counts {
                    *total.entry(reason).or_default() += n;
                }
            });
        }
    });
    let mut trades = collected
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    let lane_counts = lane_counts
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    if trades.len() != candidates.len() {
        return Err(refused("a worker failed"));
    }
    trades.sort_by(|a, b| a.candidate.candidate_id.cmp(&b.candidate.candidate_id));
    fs::create_dir_all(&request.out).map_err(io(&request.out))?;
    write_trades(&trades, &request.out.join("trades.parquet"))?;
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for trade in &trades {
        *counts
            .entry(format!("{} {}", trade.status.code(), trade.reason))
            .or_default() += 1;
    }
    let exe = std::env::current_exe().map_err(io(Path::new("current_exe")))?;
    let engine_build = sha256_hex(&fs::read(&exe).map_err(io(&exe))?);
    let manifest = Manifest {
        schema: MANIFEST_SCHEMA.to_owned(),
        generator: GENERATOR.to_owned(),
        fill_rule: FILL_RULE.to_owned(),
        pm_rule: PM_RULE.to_owned(),
        precision_tier: PRECISION_TIER.to_owned(),
        trades_schema: TRADES_SCHEMA.to_owned(),
        price_policy: stock_data::adjust::view::PRICE_POLICY_RULE.to_owned(),
        request: serde_json::to_value(request).map_err(|e| refused(e.to_string()))?,
        candidates_sha256: sha256_hex(&candidate_bytes),
        package_sha256: sha256_hex(source.as_bytes()),
        package_hash,
        pm_axis,
        engine_build,
        manage: serde_json::json!({
            "pivot_bars": plan.pivot_bars,
            "hard_stop_cushion_ppm": plan.hard_stop_cushion_ppm,
            "confirm_bars": plan.confirm_bars,
            "confirm_buffer_bps": plan.confirm_buffer_bps,
            "x_exit": plan.x_exit,
            "slip_policy": plan.slip.id(),
            "t4_fill": t4_fill,
            "control_x_fallback": plan.control_x_fallback,
            "stop_width_cap_ppm": plan.variant.stop_width_cap_ppm,
            "fallback_breakeven": plan.variant.fallback_breakeven,
            "adds": plan.variant.adds,
            "slippage_rate": text(plan.slippage),
            "fee_schedule": match &plan.fees {
                FeeSchedule::Kr(model) => model.version().as_str().to_owned(),
                FeeSchedule::Us(model) => model.version().as_str().to_owned(),
            },
            "line_cross_chase_bp": LINE_CROSS_CHASE_BP,
            "nominal_r_shares": NOMINAL_R_SHARES,
            "max_sessions": MAX_SESSIONS,
            "data_end_days": DATA_END_DAYS,
            "lanes": lane_counts,
        }),
        d1_generations: generations,
        counts,
        rows: trades.len(),
    };
    let manifest_path = request.out.join("manifest.json");
    fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&manifest).map_err(|e| refused(e.to_string()))?,
    )
    .map_err(io(&manifest_path))?;
    Ok(manifest)
}

/// Writes `l2_trades.v1`: one row per candidate, prices as decimal strings at
/// the lane's scale, R in bp of the row's 1R unit.
fn write_trades(trades: &[Trade], path: &Path) -> Result<(), L2Error> {
    type Strings<'f> = &'f dyn Fn(&Trade) -> Option<String>;
    type Ints<'f> = &'f dyn Fn(&Trade) -> Option<i64>;
    type Bools<'f> = &'f dyn Fn(&Trade) -> Option<bool>;
    let s = |f: Strings<'_>| -> ArrayRef {
        Arc::new(StringArray::from(trades.iter().map(f).collect::<Vec<_>>()))
    };
    let n = |f: Ints<'_>| -> ArrayRef {
        Arc::new(Int64Array::from(trades.iter().map(f).collect::<Vec<_>>()))
    };
    let b = |f: Bools<'_>| -> ArrayRef {
        Arc::new(BooleanArray::from(trades.iter().map(f).collect::<Vec<_>>()))
    };
    let r = |t: &Trade, alt: bool| -> (Option<i64>, Option<i64>) {
        let lot = if alt {
            t.lot_alt.as_ref()
        } else {
            t.lot.as_ref()
        };
        match (lot, t.budget) {
            (Some(lot), Some(budget)) => lot_r(lot, budget),
            _ => (None, None),
        }
    };
    let excursion = |t: &Trade, up: bool| -> Option<i64> {
        let (lot, fill, h) = (t.lot.as_ref()?, t.fill?, t.hard_stop?);
        let extreme = if up { lot.high } else { lot.low };
        ratio_bp(
            i128::from(extreme.raw()) - i128::from(fill.raw()),
            i128::from(fill.raw()) - i128::from(h.raw()),
        )
    };
    let columns: Vec<(&str, DataType, ArrayRef)> = vec![
        (
            "candidate_id",
            DataType::Utf8,
            s(&|t| Some(t.candidate.candidate_id.clone())),
        ),
        (
            "instrument",
            DataType::Utf8,
            s(&|t| Some(t.candidate.instrument.clone())),
        ),
        (
            "decided",
            DataType::Utf8,
            s(&|t| Some(t.candidate.decided.to_string())),
        ),
        (
            "source",
            DataType::Utf8,
            s(&|t| Some(t.candidate.source.clone())),
        ),
        (
            "variant",
            DataType::Utf8,
            s(&|t| Some(t.candidate.variant.clone())),
        ),
        (
            "trigger",
            DataType::Utf8,
            s(&|t| Some(t.candidate.trigger.code().to_owned())),
        ),
        (
            "status",
            DataType::Utf8,
            s(&|t| Some(t.status.code().to_owned())),
        ),
        ("reason", DataType::Utf8, s(&|t| Some(t.reason.clone()))),
        ("x", DataType::Utf8, s(&|t| t.x.map(text))),
        ("hard_stop", DataType::Utf8, s(&|t| t.hard_stop.map(text))),
        ("atr", DataType::Utf8, s(&|t| t.atr.map(text))),
        ("anchor", DataType::Utf8, s(&|t| t.anchor.map(text))),
        (
            "fill_date",
            DataType::Utf8,
            s(&|t| t.fill_date.map(|d| d.to_string())),
        ),
        ("fill", DataType::Utf8, s(&|t| t.fill.map(text))),
        ("qty", DataType::Int64, n(&|t| t.qty)),
        (
            "budget_1r",
            DataType::Utf8,
            s(&|t| Some(decimal(t.budget?, t.fill?.scale()))),
        ),
        ("r_net_bp", DataType::Int64, n(&|t| r(t, false).0)),
        ("r_gross_bp", DataType::Int64, n(&|t| r(t, false).1)),
        ("mfe_r_bp", DataType::Int64, n(&|t| excursion(t, true))),
        ("mae_r_bp", DataType::Int64, n(&|t| excursion(t, false))),
        (
            "sessions",
            DataType::Int64,
            n(&|t| {
                t.lot
                    .as_ref()
                    .and_then(|lot| i64::try_from(lot.sessions).ok())
            }),
        ),
        (
            "exit_date",
            DataType::Utf8,
            s(&|t| t.lot.as_ref().map(|lot| lot.last_date.to_string())),
        ),
        (
            "final_stop",
            DataType::Utf8,
            s(&|t| t.lot.as_ref().map(|lot| text(lot.final_stop))),
        ),
        (
            "adds",
            DataType::Int64,
            n(&|t| {
                t.lot
                    .as_ref()
                    .and_then(|lot| i64::try_from(lot.adds.len()).ok())
            }),
        ),
        (
            "max_gap_days",
            DataType::Int64,
            n(&|t| t.lot.as_ref().map(|lot| lot.max_gap_days)),
        ),
        (
            "ambiguous_entry",
            DataType::Boolean,
            b(&|t| Some(t.ambiguous_entry)),
        ),
        (
            "status_alt",
            DataType::Utf8,
            s(&|t| t.lot_alt.as_ref().map(|lot| lot.status.code().to_owned())),
        ),
        (
            "reason_alt",
            DataType::Utf8,
            s(&|t| t.lot_alt.as_ref().map(|lot| lot.reason.clone())),
        ),
        ("r_net_bp_alt", DataType::Int64, n(&|t| r(t, true).0)),
        (
            "lookahead_risk",
            DataType::Boolean,
            b(&|t| Some(t.lookahead_risk)),
        ),
        (
            "factor_revision",
            DataType::Utf8,
            s(&|t| Some(t.factor_revision.clone())),
        ),
        (
            "events",
            DataType::Utf8,
            s(&|t| {
                t.lot.as_ref().map(|lot| {
                    serde_json::json!({"exits": lot.exits, "adds": lot.adds}).to_string()
                })
            }),
        ),
    ];
    let schema = Arc::new(Schema::new(
        columns
            .iter()
            .map(|(name, kind, _)| Field::new(*name, kind.clone(), true))
            .collect::<Vec<_>>(),
    ));
    let batch = RecordBatch::try_new(
        Arc::clone(&schema),
        columns.into_iter().map(|(_, _, array)| array).collect(),
    )
    .map_err(|e| refused(format!("trades: {e}")))?;
    let file = fs::File::create(path).map_err(io(path))?;
    let props = WriterProperties::builder()
        .set_compression(Compression::ZSTD(
            ZstdLevel::try_new(3).map_err(|e| refused(e.to_string()))?,
        ))
        .build();
    let mut writer = ArrowWriter::try_new(file, schema, Some(props))
        .map_err(|e| refused(format!("trades: {e}")))?;
    writer
        .write(&batch)
        .map_err(|e| refused(format!("trades: {e}")))?;
    writer
        .close()
        .map_err(|e| refused(format!("trades: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    //! Hand-computed KR fixtures (prices on the 10-won tick band, every true
    //! range 200 won so Wilder's ATR is exactly 200) and the parity with
    //! `counterfactual::simulate` with this harness's additions off.

    use super::*;
    use crate::composition::counterfactual::{
        ArmLeg, LegBasis, SimInput, SimOutcome, simulate as arm_simulate,
    };
    use crate::composition::valuation::ForwardBar;

    const S04_1_4_0: &str =
        include_str!("../../../strategies/packages/S04_SWING_BREAKOUT/1.4.0/strategy.toml");

    fn px(raw: i64) -> Price {
        Price::new(raw, 0).unwrap()
    }

    /// `strategies/capital/setup_priority.v1.json` names the seven M15 setup
    /// packages' PM axis by recomputing the compiler's digest
    /// (`fingerprint.rs` `pm_policy_version`); their position body is S04
    /// 1.4.0's verbatim, so the compiled 1.4.0 axis must be that token.
    #[test]
    fn s04_1_4_0_pm_axis_is_the_priority_tables_m15_token() {
        let ctx = crate::packages::context(0).unwrap();
        let source = S04_1_4_0.replace("\r\n", "\n");
        let compiled = stock_strategy::compile(&source, &ctx).unwrap();
        assert_eq!(
            compiled.abi.pm_policy_version,
            "4.0.0+SWING_PM_V4@1.0.0#1f1c5c0d99ba4ecd05bd1c25b603ce709bf758321d6867760d24676142173f10"
        );
    }

    fn plan(adds: bool) -> ManagePlan {
        let variant = Variant {
            stop_width_cap_ppm: None,
            fallback_breakeven: true,
            adds,
        };
        let mut plan = manage_plan(MarketId::Kr, &S04_1_4_0.replace("\r\n", "\n"), variant)
            .unwrap()
            .0;
        // The hand-computed tests below and the counterfactual parity are
        // `l2_slip.v1` (the runner's `slipped`).
        plan.slip = SlipPolicy::V1;
        plan
    }

    /// `l2_slip.v2`: the next-open entry and the `X` close exit are auction
    /// fills at their prices (10 000, 9 340), where v1 paid 10 010 and 9 330.
    #[test]
    fn v2_auction_fills_pay_no_slippage() {
        let mut plan = plan(true);
        plan.slip = SlipPolicy::V2;
        let lane = lane(&[
            (10_000, 10_150, 9_950, 10_100),
            (10_100, 10_150, 9_310, 9_340),
        ]);
        let trade = simulate(
            &plan,
            &lane,
            &candidate(Trigger::NextOpen, XRule::Given(9_400.0)),
        );
        assert_eq!(trade.fill, Some(px(10_000)), "{trade:?}");
        assert_eq!(trade.reason, "EXIT_BY_AVG_STOP_LOSS");
        assert_eq!(trade.lot.as_ref().unwrap().exits[0].price, "9340");
    }

    /// `l2_slip.v2`: an intraday stop at `H` 9 300 pays exactly 5 bp —
    /// 9 300 × 0.9995 = 9 295.35 → 9 295 (v1: down to the 10 tick, 9 290).
    #[test]
    fn v2_an_intraday_stop_pays_exactly_five_bp() {
        let mut plan = plan(true);
        plan.slip = SlipPolicy::V2;
        let lane = lane(&[
            (10_000, 10_150, 9_950, 10_100),
            (10_100, 10_150, 9_250, 9_400),
        ]);
        let trade = simulate(
            &plan,
            &lane,
            &candidate(Trigger::NextOpen, XRule::Given(9_400.0)),
        );
        assert_eq!(trade.reason, "PROTECTIVE_STOP", "{trade:?}");
        assert_eq!(trade.lot.as_ref().unwrap().exits[0].price, "9295");
    }

    /// A T4 limit at 9 950 whose session low is exactly 9 950: through-only
    /// leaves it unfilled, the touch sensitivity fills it at the line.
    #[test]
    fn t4_touch_fills_where_the_low_meets_the_line() {
        let mut plan = plan(true);
        let lane = lane(&[(10_000, 10_100, 9_950, 10_050)]);
        let mut c = candidate(Trigger::LimitAtLine, XRule::Given(9_800.0));
        c.entry_line = Some(9_950.0);
        assert_eq!(simulate(&plan, &lane, &c).fill, None);
        plan.t4_touch = true;
        assert_eq!(simulate(&plan, &lane, &c).fill, Some(px(9_950)));
    }

    /// A catalog control decided at 22 (`X` = the 2-session low 9 950; ATR
    /// ≈ 205.4 → `H` = 9 950 − 103 = 9 847 → 9 840) opens at 9 900 at 23,
    /// filled at 9 910 (v1): refused, unless the fallback re-anchors on the
    /// 20-session low 9 700 (20's). An anchor-study control (no `:`) stays
    /// refused; an open under `H` stays `OPEN_AT_OR_BELOW_STOP`.
    #[test]
    fn the_control_fallback_reanchors_a_catalog_control_opening_between_h_and_x() {
        let gapped = |open: i64| {
            lane(&[
                (10_000, 10_100, 9_700, 10_000),
                (10_000, 10_100, 9_950, 10_000),
                (10_000, 10_100, 9_950, 10_000),
                (open, open + 50, open - 50, open + 20),
            ])
        };
        let control = |source: &str| Candidate {
            source: source.to_owned(),
            decided: session(22).0,
            ..candidate(Trigger::NextOpen, XRule::LastNLow(2))
        };
        let mut plan = plan(true);
        let refused = simulate(&plan, &gapped(9_900), &control("R0_TEST:T2"));
        assert_eq!(
            (refused.reason.as_str(), refused.hard_stop),
            ("X_NOT_BELOW_FILL", Some(px(9_840))),
            "{refused:?}"
        );
        plan.control_x_fallback = Some(20);
        let traded = simulate(&plan, &gapped(9_900), &control("R0_TEST:T2"));
        assert_eq!(traded.x, Some(px(9_700)), "{traded:?}");
        assert_ne!(traded.status, Status::Refused);
        let anchor_study = simulate(&plan, &gapped(9_900), &control("R0_TEST"));
        assert_eq!(anchor_study.reason, "X_NOT_BELOW_FILL", "{anchor_study:?}");
        let through_h = simulate(&plan, &gapped(9_800), &control("R0_TEST:T2"));
        assert_eq!(through_h.reason, "OPEN_AT_OR_BELOW_STOP", "{through_h:?}");
    }

    /// Weekday `n` from Monday 2026-01-05, its session label (09:00 KST =
    /// 00:00 UTC).
    fn session(n: usize) -> (NaiveDate, i64) {
        let mut date = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        let mut left = n;
        while left > 0 {
            date = date.succ_opt().unwrap();
            if chrono::Datelike::weekday(&date).num_days_from_monday() < 5 {
                left -= 1;
            }
        }
        let ts = date
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_nanos_opt()
            .unwrap();
        (date, ts)
    }

    /// Twenty flat sessions (open = close = 10 000, range 9 900–10 100) and
    /// then `rest` as `(open, high, low, close)`.
    fn lane(rest: &[(i64, i64, i64, i64)]) -> Lane {
        let mut ohlc: Vec<(i64, i64, i64, i64)> = vec![(10_000, 10_100, 9_900, 10_000); 20];
        ohlc.extend_from_slice(rest);
        let mut bars = Vec::new();
        let mut dates = Vec::new();
        for (n, (o, h, l, c)) in ohlc.into_iter().enumerate() {
            let (date, ts) = session(n);
            bars.push(Bar::new(ts, px(o), px(h), px(l), px(c), 1_000).unwrap());
            dates.push(date);
        }
        Lane::new(bars, dates, &[], false, String::new(), false).unwrap()
    }

    /// The breakout and its higher low: entry 20, pivot low 23 (10 100)
    /// confirmed at 25's close, a gap-up add at 26, a gap down at 27.
    const PATH: [(i64, i64, i64, i64); 8] = [
        (10_000, 10_150, 9_950, 10_150),
        (10_150, 10_350, 10_150, 10_350),
        (10_350, 10_400, 10_200, 10_250),
        (10_250, 10_300, 10_100, 10_150),
        (10_150, 10_350, 10_150, 10_300),
        (10_300, 10_450, 10_250, 10_450),
        (10_450, 10_550, 10_350, 10_500),
        (9_900, 10_000, 9_800, 9_950),
    ];

    fn candidate(trigger: Trigger, x: XRule) -> Candidate {
        Candidate {
            candidate_id: "c1".to_owned(),
            instrument: "000001".to_owned(),
            decided: session(19).0,
            source: "TEST".to_owned(),
            variant: "TEST".to_owned(),
            trigger,
            window: 3,
            entry_line: None,
            x_rule: x,
            chase_bp: None,
            fired: false,
        }
    }

    #[test]
    fn the_hard_stop_rounds_like_the_v2_factory() {
        // 0.5 × ATR 200 = 100; 9 400 − 100 = 9 300 on the 10-won band.
        let atr = AtrValue::new(200.0, 0).unwrap();
        assert_eq!(
            hard_stop(MarketId::Kr, px(9_400), atr, 500_000),
            Some(px(9_300))
        );
        // 0.5 × 201 = 100.5 → 101 up; 9 400 − 101 = 9 299 → 9 290 down.
        let atr = AtrValue::new(201.0, 0).unwrap();
        assert_eq!(
            hard_stop(MarketId::Kr, px(9_400), atr, 500_000),
            Some(px(9_290))
        );
    }

    #[test]
    fn x_confirmation_is_strictly_below_the_buffer() {
        // 9 400 × (1 − 50 bp) = 9 353.
        assert!(!below_x(px(9_353), px(9_400), 50));
        assert!(below_x(px(9_352), px(9_400), 50));
    }

    /// Entry at 20's open 10 000 → 10 005 slipped → 10 010 on the grid; `H` =
    /// 9 300; 1R = 710 × 1 000 shares. The higher low 10 100 − ceil(0.3 ×
    /// 200) = 10 040 at 25's close (stop ≥ average 10 010); the add at 26's
    /// open: ⌊1 000 × 0.5⌋ = 500 at 10 450 (prior swing high 10 400 < 10 450,
    /// EMA20 + 3 ATR ≈ 10 729 above the close 10 450); the reducer's stop
    /// ⌈(15 235 000 − 710 000) / 1 500⌉ = 9 684 → 9 690 stays under 10 040;
    /// 26's close: average ⌈15 235 000 / 1 500⌉ = 10 157, R = 10 157 −
    /// 10 040 = 117, MFE 10 550 − 10 157 = 393 ≥ 1.5R → break-even 10 157 +
    /// ⌈30.471⌉ = 10 188 → 10 180; 27 opens 9 900 under it → 9 900 × 0.9995
    /// = 9 895 → 9 890. Fees: 1 502 + 784 + ⌈14 835 000 × 0.215 %⌉ =
    /// 31 896. Net = 14 835 000 − 15 235 000 − 34 182 = −434 182 →
    /// ⌊−434 182 / 710 000 × 10⁴⌋ = −6 116 bp.
    #[test]
    fn a_kr_lot_raises_adds_and_gaps_out_by_hand() {
        let plan = plan(true);
        let lane = lane(&PATH);
        let trade = simulate(
            &plan,
            &lane,
            &candidate(Trigger::NextOpen, XRule::Given(9_400.0)),
        );
        assert_eq!(trade.status, Status::Closed, "{trade:?}");
        assert_eq!(trade.reason, "PROTECTIVE_STOP_GAP");
        assert_eq!(trade.hard_stop, Some(px(9_300)));
        assert_eq!(trade.fill, Some(px(10_010)));
        assert_eq!(trade.qty, Some(1_000));
        assert_eq!(trade.budget, Some(710_000));
        let lot = trade.lot.as_ref().unwrap();
        assert_eq!(lot.adds.len(), 1);
        assert_eq!(
            (
                lot.adds[0].price.as_str(),
                lot.adds[0].qty,
                lot.adds[0].stop_after.as_str()
            ),
            ("10450", 500, "10040")
        );
        assert_eq!(lot.final_stop, px(10_180));
        assert_eq!(lot.exits.len(), 1);
        assert_eq!(
            (lot.exits[0].price.as_str(), lot.exits[0].qty),
            ("9890", 1_500)
        );
        assert_eq!(
            (lot.cost, lot.proceeds, lot.fees),
            (15_235_000, 14_835_000, 34_182)
        );
        assert_eq!(lot_r(lot, 710_000), (Some(-6_116), Some(-5_634)));
        assert!(!trade.ambiguous_entry);
    }

    /// 21 closes at 9 340 < 9 400 × 0.995 = 9 353 with its low 9 310 above
    /// `H` 9 300: EXIT_BY_AVG under the average at 9 340 × 0.9995 → 9 330.
    /// Net = 9 330 000 − 10 010 000 − 1 502 − ⌈20 059.5⌉ = −701 562 → −9 882 bp.
    #[test]
    fn a_confirmed_x_break_exits_by_the_average_at_the_close() {
        let plan = plan(true);
        let lane = lane(&[
            (10_000, 10_150, 9_950, 10_100),
            (10_100, 10_150, 9_310, 9_340),
        ]);
        let trade = simulate(
            &plan,
            &lane,
            &candidate(Trigger::NextOpen, XRule::Given(9_400.0)),
        );
        assert_eq!(trade.status, Status::Closed, "{trade:?}");
        assert_eq!(trade.reason, "EXIT_BY_AVG_STOP_LOSS");
        let lot = trade.lot.as_ref().unwrap();
        assert_eq!(lot.exits[0].price, "9330");
        assert_eq!(lot_r(lot, 710_000), (Some(-9_882), Some(-9_578)));
    }

    /// The same bars as above with the `X` close-confirm exit off (E2 §3 (e)):
    /// the close under `X` sells nothing, the low stays above `H`, and the
    /// lot is still open where the data ends.
    #[test]
    fn with_the_x_exit_off_a_close_under_x_sells_nothing() {
        let mut plan = plan(true);
        plan.x_exit = false;
        let lane = lane(&[
            (10_000, 10_150, 9_950, 10_100),
            (10_100, 10_150, 9_310, 9_340),
        ]);
        let trade = simulate(
            &plan,
            &lane,
            &candidate(Trigger::NextOpen, XRule::Given(9_400.0)),
        );
        assert_eq!(trade.status, Status::Censored, "{trade:?}");
        assert!(!trade.reason.starts_with("EXIT_BY_AVG"), "{trade:?}");
    }

    /// A buy-stop at 19's high 10 100 fills inside 20 (open 10 000) at
    /// 10 100 × 1.0005 → 10 110; 20's low 9 290 reaches `H` 9 300 too: stop
    /// first (9 300 × 0.9995 → 9 290), the other order holds to the data's
    /// end. Width 10 100 − 9 300 = 800 → 1R 800 000, ⌊800 000 / 810⌋ = 987.
    #[test]
    fn an_intraday_fill_beside_a_stop_touch_is_ambiguous() {
        let plan = plan(true);
        let lane = lane(&[
            (10_000, 10_150, 9_290, 10_100),
            (10_100, 10_250, 10_050, 10_200),
        ]);
        let trade = simulate(
            &plan,
            &lane,
            &candidate(Trigger::PriorHighStop, XRule::Given(9_400.0)),
        );
        assert!(trade.ambiguous_entry);
        assert_eq!(
            (trade.fill, trade.qty, trade.budget),
            (Some(px(10_110)), Some(987), Some(800_000))
        );
        assert_eq!(
            (trade.status, trade.reason.as_str()),
            (Status::Closed, "PROTECTIVE_STOP")
        );
        let lot = trade.lot.as_ref().unwrap();
        assert_eq!(lot.exits[0].price, "9290");
        let alt = trade.lot_alt.as_ref().unwrap();
        assert_eq!(
            (alt.status, alt.reason.as_str()),
            (Status::Censored, "OPEN_AT_DATA_END")
        );
    }

    fn setup_candidate(trigger: Trigger, line: f64, window: u32) -> Candidate {
        Candidate {
            window,
            entry_line: Some(line),
            chase_bp: Some(100),
            ..candidate(trigger, XRule::Given(9_400.0))
        }
    }

    /// STR-31 T3: `T` closes 10 000 ≥ E 10 000 → 20's DAY LIMIT at
    /// ⌊10 000 × 1.01⌋ = 10 100; 20 opens 10 000 → 10 005 → 10 010 on the grid.
    /// With E 10 050 `T` does not confirm; 20 closes 10 150 ≥ 10 050 → 21's limit
    /// at ⌊10 150.5⌋ → 10 150; 21 opens 10 150 → 10 156 → 10 160 > the cap →
    /// filled at the cap 10 150.
    #[test]
    fn t3_buys_the_session_after_a_confirming_close() {
        let plan = plan(true);
        let lane = lane(&PATH);
        let trade = simulate(
            &plan,
            &lane,
            &setup_candidate(Trigger::T3NextSession, 10_000.0, 5),
        );
        assert_eq!(
            (trade.fill_date, trade.fill),
            (Some(session(20).0), Some(px(10_010)))
        );
        assert_eq!(trade.anchor, Some(px(10_000)));
        let later = simulate(
            &plan,
            &lane,
            &setup_candidate(Trigger::T3NextSession, 10_050.0, 5),
        );
        assert_eq!(
            (later.fill_date, later.fill),
            (Some(session(21).0), Some(px(10_150)))
        );
    }

    /// STR-31 T6 and the DAY LIMIT resting at the cap: E 10 000, cap 10 100; 20
    /// opens 10 200 above it and trades down to 10 050 → filled at 10 100. T6 is
    /// one shot: a first session that never reaches the cap expires it.
    #[test]
    fn t6_is_one_day_limit_resting_at_the_cap() {
        let plan = plan(true);
        let through = lane(&[
            (10_200, 10_300, 10_050, 10_250),
            (10_250, 10_300, 10_000, 10_100),
        ]);
        let trade = simulate(
            &plan,
            &through,
            &setup_candidate(Trigger::T6OneShot, 10_000.0, 1),
        );
        assert_eq!(
            (trade.fill_date, trade.fill),
            (Some(session(20).0), Some(px(10_100)))
        );
        let away = lane(&[
            (10_200, 10_300, 10_150, 10_250),
            (10_250, 10_300, 10_000, 10_100),
        ]);
        let missed = simulate(
            &plan,
            &away,
            &setup_candidate(Trigger::T6OneShot, 10_000.0, 5),
        );
        assert_eq!(
            (missed.status, missed.reason.as_str()),
            (Status::NotEntered, "EXPIRED")
        );
    }

    #[test]
    fn the_last_n_low_reads_the_sessions_ending_at_t() {
        // 18 and 19 are flat (low 9 900): X = 9 900, H = 9 900 − 100 = 9 800.
        let plan = plan(true);
        let lane = lane(&PATH);
        let trade = simulate(
            &plan,
            &lane,
            &candidate(Trigger::NextOpen, XRule::LastNLow(2)),
        );
        assert_eq!(
            (trade.x, trade.hard_stop),
            (Some(px(9_900)), Some(px(9_800)))
        );
        let short = simulate(
            &plan,
            &lane,
            &candidate(Trigger::NextOpen, XRule::LastNLow(21)),
        );
        assert_eq!(
            (short.status, short.reason.as_str()),
            (Status::Refused, "X_RANGE_ACROSS_CUT")
        );
    }

    #[test]
    fn the_package_cap_refuses_a_wide_stop_and_no_cap_takes_it() {
        // X 9 000 → H 8 900: (10 010 − 8 900) / 10 010 = 11.1 % > 8 %.
        let mut capped = plan(true);
        capped.variant.stop_width_cap_ppm = Some(80_000);
        let lane = lane(&PATH);
        let wide = candidate(Trigger::NextOpen, XRule::Given(9_000.0));
        let trade = simulate(&capped, &lane, &wide);
        assert_eq!(
            (trade.status, trade.reason.as_str()),
            (Status::Refused, "STOP_TOO_WIDE")
        );
        let mut uncapped = plan(true);
        uncapped.variant.stop_width_cap_ppm = None;
        let trade = simulate(&uncapped, &lane, &wide);
        assert_eq!(trade.status, Status::Closed);
    }

    /// Adds off and nothing the harness adds can fire (`X` far below, no pivot
    /// at the entry or the session after it, every ATR 200): the lot must be
    /// `counterfactual::simulate`'s, bit for bit.
    #[test]
    fn with_its_additions_off_the_lot_is_the_counterfactual_arms_lot() {
        let plan = plan(false);
        let lane = lane(&PATH);
        let trade = simulate(
            &plan,
            &lane,
            &candidate(Trigger::NextOpen, XRule::Given(9_400.0)),
        );
        let lot = trade.lot.as_ref().unwrap();
        assert!(lot.adds.is_empty());
        let path: Vec<ForwardBar> = lane.bars[20..]
            .iter()
            .map(|bar| ForwardBar {
                bar: *bar,
                available_at_ns: bar.ts_ns() + 7 * 3_600_000_000_000,
            })
            .collect();
        let refs: Vec<&ForwardBar> = path.iter().collect();
        let legs = [ArmLeg {
            at_ns: lane.bars[20].ts_ns(),
            price: px(10_010),
            qty: 1_000,
            basis: LegBasis::OpenMarket,
        }];
        let outcome = arm_simulate(&SimInput {
            market: MarketId::Kr,
            legs: &legs,
            stop: px(9_300),
            target: None,
            atr: Some(px(200)),
            budget: 710_000,
            params: &plan.params,
            fees: &plan.fees,
            slippage: plan.slippage,
            path: &refs,
            market_newest_ns: None,
            playbook: None,
            sessions: &refs,
        });
        let SimOutcome::Done(arm) = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(arm.reason, lot.reason);
        assert_eq!(
            (arm.cost, arm.proceeds, arm.fees),
            (lot.cost, lot.proceeds, lot.fees)
        );
        assert_eq!(arm.final_stop, lot.final_stop);
        assert_eq!(arm.exits.len(), lot.exits.len());
        for (a, b) in arm.exits.iter().zip(&lot.exits) {
            assert_eq!(
                (text(a.price), a.qty, a.cause.as_str()),
                (b.price.clone(), b.qty, b.cause.as_str())
            );
        }
        assert_eq!(arm.sessions, lot.sessions);
    }
}
