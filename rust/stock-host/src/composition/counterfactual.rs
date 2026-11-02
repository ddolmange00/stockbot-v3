//! Entry-policy counterfactual arms — `STRATEGY.md` §15 U5 ("스타터 1/3 vs
//! 전량 대기 — 놓친 기회 vs 스타터 손실"), `plan/MEA.md` MEA-16 U5,
//! `runtime.sqlite` generation 14 (`stock-domain/migrations/counterfactual.sql`).
//!
//! # What this is not
//!
//! Nothing here decides, and nothing on the decision side reads what it
//! writes. The runner hands this module what it already holds — its
//! committed candidate records, its lots, its completed daily bars — after
//! the tick, from the display publisher ([`super::valuation::DisplayPublisher`]),
//! exactly as the No-Trade forward labeller is run; the rows go to their own
//! table and are never read back. Turning the arms off changes no candidate,
//! no order, no reservation and no tape link (`tests/runner.rs`
//! `the_counterfactual_arms_change_no_decision`).
//!
//! # The arms ([`ArmKind`])
//!
//! For one candidate of a `SWING` package whose first scenario carries a stop:
//!
//! | arm | entries | 1R |
//! |---|---|---|
//! | `IMMEDIATE` | one `MARKET` buy at the open of the first session that opens after both the discovery and the plan's readiness (`entry_basis = NEXT_SESSION_OPEN`), sized to 1R on that fill, `qty = ⌊U / (fill − stop)⌋`, held to the planner's notional cap (`per_instrument_ppm` ÷ the package's risk rate = 40 × U of notional; the 1 % ADV clip and the §5-3 multipliers are not applied — no ADV is read here, and the multipliers are neutral in the planner too) | `U` = [`NOMINAL_R_SHARES`] × (plan entry − plan stop) |
//! | `ACTIVE_RULE` | the runner's own buy fills for the candidate — every leg of its lot (`1.0.0` one tranche; `1.1.0` the starter, the main entry, the ladder legs), at the Shadow venue's fill prices and instants (`RUNNER_FILLS`) | the lot's frozen `initial_risk_1r` |
//! | `STARTER_ONLY` | the starter's fills alone when the runner took one (`RUNNER_STARTER_FILLS`); otherwise `⌈qty / 3⌉` of `IMMEDIATE` at its fill (`NEXT_SESSION_OPEN_THIRD`) — no main entry, no ladder either way | as its source |
//!
//! A candidate the runner never filled is `ACTIVE_RULE` `NOT_ENTERED` once the
//! candidate has ended — the "전량 대기" that never came: 0 R.
//!
//! # The fill rule ([`FILL_RULE_ID`], precision `BAR_ONLY`)
//!
//! Completed daily bars only, and the rules of the Shadow venue that a bar
//! can carry (`stock-execution` `fill_model`):
//!
//! * a `MARKET` order pays the cost model's MARKET slippage
//!   (`KrCostModel/UsCostModel::slippage_rate`, `STRATEGY.md` §10 5 bp a
//!   side) on the bar price it meets, rounded to the tick grid **against** the
//!   order;
//! * a `LIMIT` sell fills only when the bar traded **through** its price
//!   (`high > limit`) and then at its own limit — a bar that only touched it
//!   fills nothing (`touch = fill` is banned, `IMP-80` §5);
//! * every fill pays the account's fee schedule (`FeeSchedule::fill_fee`),
//!   rounded up to the price grid's minor unit as the Shadow venue charges
//!   it. The runner's own fills keep the venue's prices; their fees are
//!   charged by the same schedule.
//!
//! # Management ([`PM_RULE_ID`])
//!
//! The `STRATEGY.md` §7-1 lattice itself (`stock_position::StrategyPolicy`)
//! with the package's own `SWING_PM_V1` thresholds, run once per session:
//!
//! 1. an exit the lattice decided at the previous close sells at this open
//!    (`MARKET`);
//! 2. the protective stop: an open at or below the stop sells at the open, a
//!    low at or below it sells at the stop (`MARKET`, stop first — the order
//!    inside a bar is unknowable and stop-first is the conservative reading);
//!    on a session a runner leg filled in, the stop is read before anything
//!    else for the same reason;
//! 3. the lattice at the close (`last = close`, the high-water mark the
//!    runner keeps: each later session's high, the close of the entry's
//!    session): a raise moves the stop for the next session; a take-profit
//!    sells at its limit when the session traded through it; an exit
//!    (giveback, time stop, holding limit) sells at the next open.
//!
//! The lattice reads no swing low and no forecast here — the runner's
//! `SWINGS` capability has no producer, and the lean is a forecast this
//! module does not have — so ③.43 and ③.42 never fire, exactly as they do not
//! in the runner today. The ATR is the lot's frozen one (`ACTIVE_RULE`) or
//! Wilder's 14 on the sessions before the entry (`IMMEDIATE`).
//!
//! A `SWING_PM_V4` package (`STRATEGY.md` §7, PLAN STR-28) is managed by its
//! ladder: the arm's own completed bars from the entry's session give the
//! daily higher low (`manage::daily_higher_low`, the runner's rule) and the
//! ATR above is the cushion's unit; there is no intraday stage (no intraday
//! bars here) and no structural add (an arm never adds).
//!
//! A playbook lot's arm (lead 46 L6; [`CandidateArms::playbook`], the runner's
//! `stock_strategy::playbook::playbook_pm` package and its candidate's pair) raises by its PM
//! variant (`stock_strategy::playbook::pm`, the rule `pm_rule` names with the playbook's
//! `playbook_pm` beside it), as the runner's lot does — its break-even (every leg the arm took
//! filled, for PM-PULL) and its switch to the D1 EMA (the closes of every session up to the
//! one judged, those before the decision included) — and not by the reverse signal (§19 ⑨).
//! What a daily bar cannot show is not drawn: the M3/M15 swing trail, the zone machine (M15
//! closes, session RVOL and the `STRUCTURE.CONFLUENCE` bands of each moment) and the
//! intraday core invalidations; the row says so (`playbook_pm_daily_only`).
//!
//! # Outcomes
//!
//! * `CLOSED` — every share sold: `r_net_bp = ⌊net × 10 000 / 1R⌋`, `net` =
//!   proceeds − cost − every fee; `r_gross_bp` the same before fees.
//! * `NOT_ENTERED` — no entry: the plan's stop at or above the open
//!   (`OPEN_AT_OR_BELOW_STOP`), less than one share on the 1R
//!   (`BELOW_ONE_SHARE`), or the runner took none (the candidate's terminal
//!   reason). 0 R.
//! * `CENSORED` (IN-0087) — never forced to a win or a loss: two sessions of
//!   the instrument more than [`SERIES_GAP_DAYS`] calendar days apart
//!   (`SERIES_GAP`), the instrument's bars ending while its market's go on
//!   (`DATA_ENDED`), or [`ARMS_MAX_SESSIONS`] sessions held with no exit
//!   (`HORIZON_CAP`). No R.
//! * Still running — nothing written; the next pass reads the bars again.
//!
//! A wide stop is no reason not to enter (정민님 2026-11-03, the planner's rule: a stop over the
//! package's cap is recorded and sized on the 1R alone): `IMMEDIATE` enters on its 1R however far
//! the plan's stop lies under the fill — [`ARMS_GENERATOR_VERSION`] `entry_arms_d1.v1` left one
//! wider than 8 % of the fill `NOT_ENTERED` (`STOP_TOO_WIDE`), so its rows measure a different
//! arm. Every arm with a leg records its width, `stop_width_bp` = ⌊(first fill − stop) × 10 000 /
//! first fill⌋, so a reader splits the arms by it.
//!
//! Only bars knowable strictly after the decision are read (`available_at >
//! decided_at`), and an arm's `observed_at_ns` is the availability of the
//! last bar it read.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_data::bar::Bar;
use stock_data::calendar::{SessionHours, local_datetime, local_minute, market_tz};
use stock_data::indicators::wilder_atr;
use stock_data::tick::round_to_market_tick;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money, Price, Qty, RoundMode};
use stock_domain::package::PositionPin;
use stock_domain::time::OrderingKey;
use stock_execution::FeeSchedule;
use stock_position::policies::Fired;
use stock_position::policies::ladder::LadderFacts;
use stock_position::{
    LadderStage, ManageFacts, ManageFactsInput, PlannedLadder, PositionEvent, PositionOpen,
    PositionState, Proposal, Reservation, ReservationClass, Side, Sleeve, StrategyParams,
    StrategyPolicy,
};

use super::valuation::ForwardBar;

/// The generator (module doc): one identity for the arms, the fill rule and
/// the management rule together — a change of any is a new version. `v2` (OVERHAUL-1103): a wide
/// stop is entered on its 1R and its width recorded (`v1`: `STOP_TOO_WIDE` past 8 %).
pub const ARMS_GENERATOR_VERSION: &str = "entry_arms_d1.v2";
/// The daily-bar fill rule (module doc, "The fill rule").
pub const FILL_RULE_ID: &str = "d1_bar_fill.v1";
/// The daily-session management rule (module doc, "Management").
pub const PM_RULE_ID: &str = "swing_lattice_d1.v1";
/// The evidence precision every arm carries (`IMP-80` §5): bars only.
pub const PRECISION_TIER: &str = "BAR_ONLY";
/// Shares of the nominal 1R unit `IMMEDIATE` is sized from: `U` = this ×
/// (plan entry − plan stop). R is a ratio, so only the rounding of a partial
/// take-profit depends on it.
pub const NOMINAL_R_SHARES: i64 = 1_000;
/// Sessions an arm may hold before it is censored `HORIZON_CAP` (the §7-1
/// holding limit, 60 sessions, ends a lot well before).
pub const ARMS_MAX_SESSIONS: usize = 120;
/// Two sessions further apart than this (calendar days) break the series.
pub const SERIES_GAP_DAYS: i64 = 20;
/// How often the arms are examined (engine ns).
pub const ARMS_INTERVAL_NS: i64 = 60_000_000_000;
/// How far back a candidate is still examined: the holding limit and the
/// entry wait fit well inside the bar store's 252 sessions.
pub const ARMS_WINDOW_NS: i64 = 200 * 24 * 3_600 * 1_000_000_000;
/// Most candidates one pass examines.
pub const ARMS_BATCH: usize = 500;
const BP: i128 = 10_000;
/// Wilder ATR period (`FEATURE.atr_14`).
const ATR_PERIOD: usize = 14;

// ── vocabulary ───────────────────────────────────────────────────────────────

/// One way of entering the candidate (module doc).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ArmKind {
    /// 1R at the next session open.
    Immediate,
    /// The runner's own fills.
    ActiveRule,
    /// The starter third alone.
    StarterOnly,
}

impl ArmKind {
    /// Every arm, in table order.
    pub const ALL: [ArmKind; 3] = [
        ArmKind::Immediate,
        ArmKind::ActiveRule,
        ArmKind::StarterOnly,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            ArmKind::Immediate => "IMMEDIATE",
            ArmKind::ActiveRule => "ACTIVE_RULE",
            ArmKind::StarterOnly => "STARTER_ONLY",
        }
    }

    /// The arm a code names.
    pub fn from_code(code: &str) -> Option<ArmKind> {
        ArmKind::ALL.into_iter().find(|arm| arm.code() == code)
    }
}

/// How an arm ended.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ArmStatus {
    /// Every share sold.
    Closed,
    /// No entry: 0 R.
    NotEntered,
    /// Never forced to a result.
    Censored,
}

impl ArmStatus {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            ArmStatus::Closed => "CLOSED",
            ArmStatus::NotEntered => "NOT_ENTERED",
            ArmStatus::Censored => "CENSORED",
        }
    }

    /// The status a code names.
    pub fn from_code(code: &str) -> Option<ArmStatus> {
        [
            ArmStatus::Closed,
            ArmStatus::NotEntered,
            ArmStatus::Censored,
        ]
        .into_iter()
        .find(|s| s.code() == code)
    }
}

/// Where a leg came from.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LegBasis {
    /// A hypothetical `MARKET` buy at a session's open.
    OpenMarket,
    /// One of the runner's own Shadow fills.
    RunnerFill,
}

impl LegBasis {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            LegBasis::OpenMarket => "OPEN_MARKET",
            LegBasis::RunnerFill => "RUNNER_FILL",
        }
    }
}

/// One buy of an arm.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ArmLeg {
    /// When it filled (for an open, the bar's label instant).
    pub at_ns: i64,
    /// The fill price.
    pub price: Price,
    /// Whole shares.
    pub qty: i64,
    /// Where it came from.
    pub basis: LegBasis,
}

/// The plan the candidate carried: its first scenario's coordinates.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ArmPlan {
    /// The scenario's entry (trigger) price.
    pub entry: Price,
    /// Its stop.
    pub stop: Price,
    /// Its target, when it has one.
    pub target: Option<Price>,
}

/// What the runner did for the candidate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunnerEntry {
    /// Not decided yet: the candidate is open, or a buy is still working.
    Waiting,
    /// The candidate ended without a fill: the terminal reason and instant.
    NotEntered(String, i64),
    /// The runner filled: its lot.
    Filled(RunnerLot),
    /// Its fills cannot be followed (a code).
    Unfollowable(&'static str),
}

/// The runner's lot of the candidate, as the arms read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunnerLot {
    /// `<account>:<lot>`.
    pub position_id: String,
    /// The package version that took it.
    pub package_version: String,
    /// Every buy fill, any order.
    pub legs: Vec<ArmLeg>,
    /// The starter's fills, when the lot is a starter lot.
    pub starter_legs: Option<Vec<ArmLeg>>,
    /// The lot's initial stop.
    pub stop: Price,
    /// The lot's frozen 1R.
    pub budget_1r: Money,
    /// The lot's frozen daily ATR.
    pub atr: Option<Price>,
    /// The lot's entry-frozen target.
    pub target: Option<Price>,
}

/// Everything one candidate's arms are labelled from.
pub struct CandidateArms<'a> {
    /// The candidate.
    pub candidate_id: &'a str,
    /// Its instrument.
    pub instrument_id: &'a str,
    /// Its strategy.
    pub strategy_id: &'a str,
    /// The active package version the candidate was discovered under.
    pub package_version: &'a str,
    /// The discovery axis code.
    pub discovery_axis: &'a str,
    /// The instrument's market.
    pub market: MarketId,
    /// Discovery instant (the decision every arm is measured from).
    pub discovered_at_ns: i64,
    /// When the plan's scenario was ready.
    pub ready_at_ns: i64,
    /// The first scenario's coordinates, or why there is none to follow.
    pub plan: Result<ArmPlan, &'static str>,
    /// The package's §7-1 thresholds (`None`: the package is not loaded).
    pub params: Option<&'a StrategyParams>,
    /// The account's fee schedule.
    pub fees: &'a FeeSchedule,
    /// The cost model's MARKET slippage rate, a fraction.
    pub slippage: Fixed,
    /// The planner's notional cap in units of the 1R budget, `(num, den)`:
    /// an entry's notional is held to `U × num / den` (the account policy's
    /// `per_instrument_ppm` over the package's risk rate in ppm — 30 % ÷
    /// 0.5 % = 60 × 1R). `None`: uncapped, said on the row.
    pub notional_cap: Option<(i64, i64)>,
    /// The instrument's completed daily bars, any order.
    pub bars: &'a [ForwardBar],
    /// The newest session label any instrument of the market has.
    pub market_newest_ns: Option<i64>,
    /// What the runner did.
    pub runner: &'a RunnerEntry,
    /// Arms already written.
    pub written: &'a BTreeSet<ArmKind>,
    /// The playbook a playbook-PM package's lot of the candidate is managed by (module doc,
    /// "Management"); `None` for every other package.
    pub playbook: Option<stock_strategy::playbook::Playbook>,
}

/// What one arm concluded.
#[derive(Clone, Debug, PartialEq)]
pub enum ArmLabel {
    /// Still running, or the runner's answer is not in.
    Pending,
    /// Cannot be followed (a code).
    Unlabelable(&'static str),
    /// Decided: the row's document.
    Labeled(ArmRow),
}

/// One `counterfactual_arm` row.
#[derive(Clone, Debug, PartialEq)]
pub struct ArmRow {
    /// The candidate.
    pub candidate_id: String,
    /// The arm.
    pub arm: ArmKind,
    /// The market.
    pub market: MarketId,
    /// The strategy.
    pub strategy_id: String,
    /// How it ended.
    pub status: ArmStatus,
    /// The decision instant.
    pub decided_at_ns: i64,
    /// The availability of the last bar read.
    pub observed_at_ns: i64,
    /// When it was labelled.
    pub labeled_at_ns: i64,
    /// The document, the key fields included.
    pub doc: Value,
}

// ── arithmetic ───────────────────────────────────────────────────────────────

fn widen(value: Fixed, scale: u8) -> Option<i128> {
    let up = scale.checked_sub(value.scale())?;
    i128::from(value.raw()).checked_mul(10_i128.checked_pow(u32::from(up))?)
}

fn decimal(raw: i128, scale: u8) -> String {
    super::valuation::decimal(raw, scale)
}

fn text(value: Fixed) -> String {
    decimal(i128::from(value.raw()), value.scale())
}

fn ratio_bp(numerator: i128, denominator: i128) -> Option<i64> {
    if denominator <= 0 {
        return None;
    }
    i64::try_from(numerator.checked_mul(BP)?.div_euclid(denominator)).ok()
}

fn local_date(market: MarketId, at_ns: i64) -> NaiveDate {
    local_datetime(at_ns, market_tz(market)).date_naive()
}

/// `price × (1 ± rate)` on the tick grid, against the order: a buy up, a
/// sell down.
pub(crate) fn slipped(market: MarketId, price: Price, rate: Fixed, side: Side) -> Option<Price> {
    let unit = 10_i128.checked_pow(u32::from(rate.scale()))?;
    let factor = match side {
        Side::Buy => unit.checked_add(i128::from(rate.raw()))?,
        Side::Sell => unit.checked_sub(i128::from(rate.raw()))?,
    };
    let product = i128::from(price.raw()).checked_mul(factor)?;
    let raw = match side {
        Side::Buy => product.checked_add(unit - 1)?.div_euclid(unit),
        Side::Sell => product.div_euclid(unit),
    };
    let moved = Price::new(i64::try_from(raw).ok()?, price.scale()).ok()?;
    let mode = match side {
        Side::Buy => RoundMode::Up,
        Side::Sell => RoundMode::Down,
    };
    let rounded = round_to_market_tick(market, moved, mode).ok()?;
    (rounded.raw() > 0).then_some(rounded)
}

/// The venue's fee of one fill at the price grid's minor unit, rounded up.
pub(crate) fn fee_raw(
    fees: &FeeSchedule,
    side: Side,
    price: Price,
    qty: i64,
    scale: u8,
) -> Option<i128> {
    let fee = fees.fill_fee(side, price, Qty::new(qty, 0).ok()?).ok()?;
    let raw = i128::from(fee.raw());
    if fee.scale() <= scale {
        return widen(fee, scale);
    }
    let unit = 10_i128.checked_pow(u32::from(fee.scale() - scale))?;
    Some(raw.checked_add(unit - 1)?.div_euclid(unit))
}

/// The first completed bar whose session opens after `after_ns` (module doc).
fn session_after<'b>(
    market: MarketId,
    after_ns: i64,
    path: &[&'b ForwardBar],
) -> Option<&'b ForwardBar> {
    let tz = market_tz(market);
    let date = local_date(market, after_ns);
    let opens_after =
        local_minute(after_ns, tz) < SessionHours::standard(market, false).regular_open;
    path.iter().copied().find(|b| {
        let d = local_date(market, b.bar.ts_ns());
        d > date || (d == date && opens_after)
    })
}

/// The bars an arm may read: knowable strictly after `decided_at_ns`, one per
/// session (the newest available), oldest first.
fn readable(market: MarketId, decided_at_ns: i64, bars: &[ForwardBar]) -> Vec<&ForwardBar> {
    let mut by_date: BTreeMap<NaiveDate, &ForwardBar> = BTreeMap::new();
    for bar in bars.iter().filter(|b| b.available_at_ns > decided_at_ns) {
        let date = local_date(market, bar.bar.ts_ns());
        match by_date.get(&date) {
            Some(held) if held.available_at_ns >= bar.available_at_ns => {}
            _ => {
                by_date.insert(date, bar);
            }
        }
    }
    by_date.into_values().collect()
}

// ── the simulation ───────────────────────────────────────────────────────────

/// One sell of an arm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArmExit {
    /// The session.
    pub date: NaiveDate,
    /// The fill price.
    pub price: Price,
    /// Shares.
    pub qty: i64,
    /// Why: a §7-1 rule code, or the protective stop's `PROTECTIVE_STOP`
    /// (`_GAP` when the open was through it).
    pub cause: String,
}

/// What a simulation concluded.
#[derive(Clone, Debug, PartialEq)]
pub enum SimOutcome {
    /// Still running.
    Running {
        /// Sessions read so far.
        sessions: usize,
    },
    /// Cannot be followed (a code).
    Unfollowable(&'static str),
    /// Decided.
    Done(SimResult),
}

/// A decided simulation.
#[derive(Clone, Debug, PartialEq)]
pub struct SimResult {
    /// `CLOSED` or `CENSORED`.
    pub status: ArmStatus,
    /// The closing cause or the censoring reason.
    pub reason: String,
    /// The legs taken, in order.
    pub legs: Vec<ArmLeg>,
    /// Legs the runner filled after the simulated lot had already exited.
    pub legs_ignored: usize,
    /// The sells, in order.
    pub exits: Vec<ArmExit>,
    /// First session held.
    pub entry_date: NaiveDate,
    /// Last session read.
    pub last_date: NaiveDate,
    /// Sessions held, the entry's included.
    pub sessions: usize,
    /// Money figures at this scale (the price grid's).
    pub scale: u8,
    /// Σ buy notional.
    pub cost: i128,
    /// Σ sell notional.
    pub proceeds: i128,
    /// Σ fees.
    pub fees: i128,
    /// Highest high from the entry's session on.
    pub high: Price,
    /// Lowest low from the entry's session on.
    pub low: Price,
    /// The availability of the last bar read.
    pub observed_at_ns: i64,
    /// The stop at the end.
    pub final_stop: Price,
}

/// One arm's run (module doc, "Management").
pub struct SimInput<'a> {
    /// The market.
    pub market: MarketId,
    /// The legs, any order; at least one.
    pub legs: &'a [ArmLeg],
    /// The initial stop.
    pub stop: Price,
    /// The entry-frozen target.
    pub target: Option<Price>,
    /// The entry-frozen daily ATR.
    pub atr: Option<Price>,
    /// The 1R the lattice's reducer check is held to (raw, price scale).
    pub budget: i128,
    /// The package's thresholds.
    pub params: &'a StrategyParams,
    /// The fee schedule.
    pub fees: &'a FeeSchedule,
    /// The MARKET slippage rate.
    pub slippage: Fixed,
    /// Readable bars (knowable after the decision), oldest first.
    pub path: &'a [&'a ForwardBar],
    /// The newest session label of the market.
    pub market_newest_ns: Option<i64>,
    /// The playbook whose PM variant raises the stop (module doc, "Management").
    pub playbook: Option<stock_strategy::playbook::Playbook>,
    /// Every session's bar, one each, oldest first, whatever its availability: the D1 EMA's
    /// closes (only those up to the session judged are read).
    pub sessions: &'a [&'a ForwardBar],
}

/// The PM variant's stop for an arm's lot at the close of `date` (module doc, "Management"):
/// `pm::raise` over the average, 1 R from the initial stop, the high water, whether every leg
/// filled, no intraday trail and the variant's D1 EMA of the closes up to `date`. The arm draws no
/// protected zone (no M5 lane): it never reaches the support-confirmed break-even (FLOW-1018
/// §1-6), so its only switch is PM-BRK's 3 R one.
#[allow(clippy::too_many_arguments)]
fn arm_playbook_stop(
    market: MarketId,
    playbook: stock_strategy::playbook::Playbook,
    sessions: &[&ForwardBar],
    date: NaiveDate,
    avg: Price,
    initial_stop: Price,
    high_water: Option<Price>,
    all_legs_filled: bool,
) -> Option<stock_position::policies::ladder::PlaybookStop> {
    use stock_position::Rule;
    use stock_strategy::playbook::pm::{self, MovingAverage, PmFacts};
    let params = pm::params(pm::variant_of(playbook));
    let scale = avg.scale();
    let risk = Price::new(avg.raw().checked_sub(initial_stop.raw())?, scale).ok()?;
    let switch_ma = match params.switch_ma {
        Some(MovingAverage::D1Ema(period)) => {
            let closes: Vec<Price> = sessions
                .iter()
                .filter(|bar| local_date(market, bar.bar.ts_ns()) <= date)
                .map(|bar| bar.bar.close())
                .collect();
            let period = usize::try_from(period).ok()?;
            stock_data::indicators::ema_series(&closes, period)
                .ok()
                .and_then(|values| values.last().copied().flatten())
                .and_then(|value| {
                    let scaled = (value * 10f64.powi(i32::from(scale))).round();
                    #[allow(clippy::cast_possible_truncation)]
                    (scaled.is_finite() && scaled > 0.0 && scaled < 9.0e15)
                        .then(|| Price::new(scaled as i64, scale).ok())
                        .flatten()
                })
        }
        None => None,
    };
    let facts = PmFacts {
        average: avg,
        risk,
        high_water: high_water.unwrap_or(avg),
        all_legs_filled,
        trail_swing_low: None,
        switch_ma,
        true_breakeven_done: false,
    };
    let raised = pm::raise(&params, &facts);
    Some(stock_position::policies::ladder::PlaybookStop {
        proposal: raised.map(|(price, _)| (Rule::StructureBreakeven, price)),
        max_adds: params.max_adds,
        add_trigger: None,
    })
}

const PIN_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

pub(crate) fn arm_state(
    instrument: &InstrumentId,
    qty: i64,
    avg: Price,
    initial_stop: Price,
    stop: Price,
    budget: i128,
) -> Option<PositionState> {
    let scale = avg.scale();
    let worst = i128::from(qty).checked_mul(i128::from(avg.raw() - initial_stop.raw()))?;
    let budget = Money::new(i64::try_from(budget.max(worst)).ok()?, scale).ok()?;
    let pin = PositionPin::new(
        "COUNTERFACTUAL".to_owned(),
        PIN_HASH.to_owned(),
        "0".to_owned(),
        "arm".to_owned(),
        1,
        PM_RULE_ID.to_owned(),
        "arm".to_owned(),
        "COUNTERFACTUAL".to_owned(),
    )
    .ok()?;
    let shares = Qty::new(qty, 0).ok()?;
    let state = PositionState::open(PositionOpen {
        pin,
        instrument_id: instrument.clone(),
        qty: shares,
        avg_price: avg,
        initial_stop: Some(initial_stop),
        initial_risk_1r: budget,
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: Reservation::new(ReservationClass::HardReserved, shares, avg).ok()?,
        opened_at_seq: key(0),
        clock_ns: 0,
    })
    .ok()?;
    Some(if stop.raw() > initial_stop.raw() {
        state.with_stop(stop)
    } else {
        state
    })
}

pub(crate) fn key(seq: u64) -> OrderingKey {
    OrderingKey {
        engine_delivery_seq: seq,
        priority_class: 0,
        source_seq: 0,
        stable_id: format!("arm:{seq}"),
    }
}

/// Runs one arm over its bars (module doc).
pub fn simulate(input: &SimInput<'_>) -> SimOutcome {
    let market = input.market;
    let Ok(instrument) = InstrumentId::new("ARM:SIM") else {
        return SimOutcome::Unfollowable("ARITHMETIC");
    };
    let mut legs: Vec<ArmLeg> = input.legs.to_vec();
    legs.sort_by_key(|leg| leg.at_ns);
    let Some(first) = legs.first().copied() else {
        return SimOutcome::Unfollowable("NO_LEG");
    };
    let scale = first.price.scale();
    if input.stop.scale() != scale
        || legs
            .iter()
            .any(|leg| leg.price.scale() != scale || leg.qty <= 0)
        || input.target.is_some_and(|t| t.scale() != scale)
    {
        return SimOutcome::Unfollowable("SCALE_MISMATCH");
    }
    let atr = match input.atr {
        Some(atr) if atr.scale() == scale && atr.raw() > 0 => Some(atr),
        Some(_) => return SimOutcome::Unfollowable("SCALE_MISMATCH"),
        None => None,
    };
    let entry_date = local_date(market, first.at_ns);
    let path: Vec<&ForwardBar> = input
        .path
        .iter()
        .copied()
        .filter(|b| local_date(market, b.bar.ts_ns()) >= entry_date)
        .collect();
    if path.iter().any(|b| b.bar.close().scale() != scale) {
        return SimOutcome::Unfollowable("SCALE_MISMATCH");
    }
    let Some(entry_bar) = path.first() else {
        return SimOutcome::Running { sessions: 0 };
    };
    if local_date(market, entry_bar.bar.ts_ns()) != entry_date {
        return SimOutcome::Unfollowable("ENTRY_SESSION_MISSING");
    }
    let fee = |side: Side, price: Price, qty: i64| fee_raw(input.fees, side, price, qty, scale);
    let mut held: i64 = 0;
    let mut cost: i128 = 0;
    let mut proceeds: i128 = 0;
    let mut fees: i128 = 0;
    let mut stop = input.stop;
    let mut stage = LadderStage::InitialRisk;
    let mut high_water: Option<Price> = None;
    let mut pending_exit: Option<String> = None;
    let mut exits: Vec<ArmExit> = Vec::new();
    let mut taken: Vec<ArmLeg> = Vec::new();
    let mut next_leg = 0_usize;
    let mut high = entry_bar.bar.high();
    let mut low = entry_bar.bar.low();
    let mut prev: Option<NaiveDate> = None;
    let mut sessions = 0_usize;
    let mut seq = 0_u64;

    // The figures at the end, `status` and `reason` given.
    let finish = |status: ArmStatus,
                  reason: String,
                  taken: Vec<ArmLeg>,
                  exits: Vec<ArmExit>,
                  last: &ForwardBar,
                  sessions: usize,
                  money: (i128, i128, i128),
                  range: (Price, Price),
                  stop: Price,
                  ignored: usize| {
        SimOutcome::Done(SimResult {
            status,
            reason,
            legs: taken,
            legs_ignored: ignored,
            exits,
            entry_date,
            last_date: local_date(market, last.bar.ts_ns()),
            sessions,
            scale,
            cost: money.0,
            proceeds: money.1,
            fees: money.2,
            high: range.0,
            low: range.1,
            observed_at_ns: last.available_at_ns,
            final_stop: stop,
        })
    };

    for (index, bar) in path.iter().enumerate() {
        let date = local_date(market, bar.bar.ts_ns());
        if let Some(prev) = prev
            && (date - prev).num_days() > SERIES_GAP_DAYS
        {
            let last = path[index - 1];
            let ignored = legs.len() - next_leg;
            return finish(
                ArmStatus::Censored,
                "SERIES_GAP".to_owned(),
                taken,
                exits,
                last,
                sessions,
                (cost, proceeds, fees),
                (high, low),
                stop,
                ignored,
            );
        }
        prev = Some(date);
        sessions += 1;
        let (open, bar_high, bar_low, close) = (
            bar.bar.open(),
            bar.bar.high(),
            bar.bar.low(),
            bar.bar.close(),
        );
        if bar_high.raw() > high.raw() {
            high = bar_high;
        }
        if bar_low.raw() < low.raw() {
            low = bar_low;
        }
        // Legs on a session the bars skipped cannot be placed.
        if legs[next_leg..]
            .iter()
            .any(|leg| local_date(market, leg.at_ns) < date)
        {
            return SimOutcome::Unfollowable("LEG_SESSION_MISSING");
        }
        let today: Vec<ArmLeg> = legs[next_leg..]
            .iter()
            .copied()
            .take_while(|leg| local_date(market, leg.at_ns) == date)
            .collect();
        // ① yesterday's exit at the open.
        let sell_all = |held: &mut i64,
                        proceeds: &mut i128,
                        fees: &mut i128,
                        exits: &mut Vec<ArmExit>,
                        price: Price,
                        cause: String|
         -> Option<()> {
            let qty = *held;
            *proceeds =
                proceeds.checked_add(i128::from(price.raw()).checked_mul(i128::from(qty))?)?;
            *fees = fees.checked_add(fee(Side::Sell, price, qty)?)?;
            exits.push(ArmExit {
                date,
                price,
                qty,
                cause,
            });
            *held = 0;
            Some(())
        };
        if let Some(cause) = pending_exit.take()
            && held > 0
        {
            let Some(price) = slipped(market, open, input.slippage, Side::Sell) else {
                return SimOutcome::Unfollowable("ARITHMETIC");
            };
            if sell_all(
                &mut held,
                &mut proceeds,
                &mut fees,
                &mut exits,
                price,
                cause,
            )
            .is_none()
            {
                return SimOutcome::Unfollowable("ARITHMETIC");
            }
            let ignored = legs.len() - next_leg;
            return finish(
                ArmStatus::Closed,
                exits.last().map_or_else(String::new, |e| e.cause.clone()),
                taken,
                exits,
                bar,
                sessions,
                (cost, proceeds, fees),
                (high, low),
                stop,
                ignored,
            );
        }
        // The open legs, then the stop at the open.
        let mut intraday = false;
        let held_before = held;
        for leg in &today {
            if leg.basis == LegBasis::OpenMarket {
                held += leg.qty;
                let (Some(notional), Some(f)) = (
                    i128::from(leg.price.raw()).checked_mul(i128::from(leg.qty)),
                    fee(Side::Buy, leg.price, leg.qty),
                ) else {
                    return SimOutcome::Unfollowable("ARITHMETIC");
                };
                cost += notional;
                fees += f;
                taken.push(*leg);
                next_leg += 1;
            } else {
                intraday = true;
            }
        }
        if held_before > 0 && open.raw() <= stop.raw() {
            let Some(price) = slipped(market, open, input.slippage, Side::Sell) else {
                return SimOutcome::Unfollowable("ARITHMETIC");
            };
            if sell_all(
                &mut held,
                &mut proceeds,
                &mut fees,
                &mut exits,
                price,
                "PROTECTIVE_STOP_GAP".to_owned(),
            )
            .is_none()
            {
                return SimOutcome::Unfollowable("ARITHMETIC");
            }
            let ignored = legs.len() - next_leg;
            return finish(
                ArmStatus::Closed,
                "PROTECTIVE_STOP_GAP".to_owned(),
                taken,
                exits,
                bar,
                sessions,
                (cost, proceeds, fees),
                (high, low),
                stop,
                ignored,
            );
        }
        // The runner's legs of the session (stop read first: module doc).
        if intraday {
            for leg in legs[next_leg..]
                .iter()
                .copied()
                .take_while(|leg| local_date(market, leg.at_ns) == date)
                .collect::<Vec<_>>()
            {
                held += leg.qty;
                let (Some(notional), Some(f)) = (
                    i128::from(leg.price.raw()).checked_mul(i128::from(leg.qty)),
                    fee(Side::Buy, leg.price, leg.qty),
                ) else {
                    return SimOutcome::Unfollowable("ARITHMETIC");
                };
                cost += notional;
                fees += f;
                taken.push(leg);
                next_leg += 1;
            }
        }
        if held == 0 {
            continue;
        }
        // ② the protective stop inside the session.
        if bar_low.raw() <= stop.raw() {
            let Some(price) = slipped(market, stop, input.slippage, Side::Sell) else {
                return SimOutcome::Unfollowable("ARITHMETIC");
            };
            if sell_all(
                &mut held,
                &mut proceeds,
                &mut fees,
                &mut exits,
                price,
                "PROTECTIVE_STOP".to_owned(),
            )
            .is_none()
            {
                return SimOutcome::Unfollowable("ARITHMETIC");
            }
            let ignored = legs.len() - next_leg;
            return finish(
                ArmStatus::Closed,
                "PROTECTIVE_STOP".to_owned(),
                taken,
                exits,
                bar,
                sessions,
                (cost, proceeds, fees),
                (high, low),
                stop,
                ignored,
            );
        }
        // ③ the lattice at the close.
        let entry_session = date == entry_date;
        let seen = if entry_session { close } else { bar_high };
        high_water = Some(match high_water {
            Some(h) if h.raw() >= seen.raw() => h,
            _ => seen,
        });
        let bought: i64 = taken.iter().map(|leg| leg.qty).sum();
        let Some(avg_raw) = cost
            .checked_add(i128::from(bought) - 1)
            .map(|c| c.div_euclid(i128::from(bought)))
            .and_then(|a| i64::try_from(a).ok())
        else {
            return SimOutcome::Unfollowable("ARITHMETIC");
        };
        let Ok(avg) = Price::new(avg_raw, scale) else {
            return SimOutcome::Unfollowable("ARITHMETIC");
        };
        if avg.raw() <= input.stop.raw() {
            return SimOutcome::Unfollowable("AVERAGE_AT_OR_BELOW_STOP");
        }
        let Some(state) = arm_state(&instrument, held, avg, input.stop, stop, input.budget) else {
            return SimOutcome::Unfollowable("STATE_REFUSED");
        };
        let held_sessions = u32::try_from(sessions.saturating_sub(1)).unwrap_or(u32::MAX);
        let facts = ManageFacts::new(ManageFactsInput {
            market,
            stage,
            high_water,
            atr_at_entry: atr,
            bars_held: Some(held_sessions),
            trading_days_held: Some(held_sessions),
            entry_structure_lo: None,
            target_at_entry: input.target,
            lean: None,
            forecast_axes: 0,
            // An arm sells and raises; it never adds (⑥.5 off).
            risk_anchor_stop: None,
            pyramid: None,
            // A `SWING_PM_V4` arm reads the daily stage of the ladder from its own
            // completed bars since the entry (the runner's rule,
            // `manage::daily_higher_low`) with the entry ATR as the cushion's
            // unit; it has no intraday bars (no stage 1) and never adds.
            ladder: input.params.ladder.map(|params| LadderFacts {
                daily_higher_low: {
                    let daily: Vec<Bar> = path[..=index].iter().map(|bar| bar.bar).collect();
                    super::manage::daily_higher_low(&daily, 0, params.pivot_bars)
                        .map(|(_, low)| low)
                },
                daily_atr: atr,
                intraday_low: None,
                add: None,
                // Lead 46 L6: a playbook lot's arm raises by its PM variant (module doc).
                playbook: input.playbook.and_then(|playbook| {
                    arm_playbook_stop(
                        market,
                        playbook,
                        input.sessions,
                        date,
                        avg,
                        input.stop,
                        high_water,
                        next_leg >= legs.len(),
                    )
                }),
            }),
        });
        let Ok(facts) = facts else {
            return SimOutcome::Unfollowable("FACTS_REFUSED");
        };
        seq += 1;
        let event = PositionEvent::MarketData {
            ordering: key(seq),
            last: close,
            structure_low: None,
        };
        let fired = match StrategyPolicy::with_facts(*input.params, facts).evaluate(&state, &event)
        {
            Ok(fired) => fired,
            Err(_) => return SimOutcome::Unfollowable("LATTICE_REFUSED"),
        };
        match fired {
            // ⑥.5 is off in an arm (its facts carry no `pyramid`).
            None
            | Some(Fired {
                proposal: Proposal::Pyramid { .. },
                ..
            }) => {}
            Some(Fired {
                rule,
                proposal: Proposal::Exit { .. },
            }) => pending_exit = Some(rule.code().to_owned()),
            Some(Fired {
                proposal: Proposal::RaiseStop { to },
                ..
            }) => {
                if to.raw() > stop.raw() {
                    stop = to;
                }
            }
            Some(Fired {
                rule,
                proposal:
                    Proposal::Reduce {
                        qty,
                        limit,
                        stop_to,
                    },
            }) => {
                // A take-profit limit fills only when the session traded
                // through it (touch = fill is banned).
                let sell = qty.raw().min(held);
                if bar_high.raw() > limit.raw() && sell > 0 {
                    let (Some(notional), Some(f)) = (
                        i128::from(limit.raw()).checked_mul(i128::from(sell)),
                        fee(Side::Sell, limit, sell),
                    ) else {
                        return SimOutcome::Unfollowable("ARITHMETIC");
                    };
                    proceeds += notional;
                    fees += f;
                    held -= sell;
                    exits.push(ArmExit {
                        date,
                        price: limit,
                        qty: sell,
                        cause: rule.code().to_owned(),
                    });
                    stage = match stage {
                        LadderStage::InitialRisk => LadderStage::Tp1Locked,
                        _ => LadderStage::Runner,
                    };
                    if let Some(to) = stop_to
                        && to.raw() > stop.raw()
                    {
                        stop = to;
                    }
                    if held == 0 {
                        let ignored = legs.len() - next_leg;
                        return finish(
                            ArmStatus::Closed,
                            rule.code().to_owned(),
                            taken,
                            exits,
                            bar,
                            sessions,
                            (cost, proceeds, fees),
                            (high, low),
                            stop,
                            ignored,
                        );
                    }
                }
            }
        }
        if sessions >= ARMS_MAX_SESSIONS {
            let ignored = legs.len() - next_leg;
            return finish(
                ArmStatus::Censored,
                "HORIZON_CAP".to_owned(),
                taken,
                exits,
                bar,
                sessions,
                (cost, proceeds, fees),
                (high, low),
                stop,
                ignored,
            );
        }
    }
    let Some(last) = path.last() else {
        return SimOutcome::Running { sessions: 0 };
    };
    if let Some(newest) = input.market_newest_ns {
        let ended = (local_date(market, newest) - local_date(market, last.bar.ts_ns())).num_days();
        if ended > SERIES_GAP_DAYS {
            let ignored = legs.len() - next_leg;
            return finish(
                ArmStatus::Censored,
                "DATA_ENDED".to_owned(),
                taken,
                exits,
                last,
                sessions,
                (cost, proceeds, fees),
                (high, low),
                stop,
                ignored,
            );
        }
    }
    SimOutcome::Running { sessions }
}

// ── the arms of one candidate ────────────────────────────────────────────────

/// The `IMMEDIATE` entry: the leg, its 1R unit and the ATR, or why there is
/// no entry (`Err(Some(code))` = `NOT_ENTERED`, `Err(None)` = not yet).
struct Immediate {
    leg: ArmLeg,
    budget: i128,
    atr: Option<Price>,
}

enum ImmediateEntry {
    Taken(Immediate),
    NotEntered(&'static str, ForwardBar),
    Waiting,
    Unfollowable(&'static str),
}

fn immediate_entry(
    input: &CandidateArms<'_>,
    plan: ArmPlan,
    path: &[&ForwardBar],
    all: &[ForwardBar],
) -> ImmediateEntry {
    let market = input.market;
    let after = input.discovered_at_ns.max(input.ready_at_ns);
    let Some(bar) = session_after(market, after, path) else {
        return ImmediateEntry::Waiting;
    };
    let scale = plan.entry.scale();
    if plan.stop.scale() != scale || bar.bar.open().scale() != scale {
        return ImmediateEntry::Unfollowable("SCALE_MISMATCH");
    }
    let plan_risk = i128::from(plan.entry.raw()) - i128::from(plan.stop.raw());
    if plan_risk <= 0 {
        return ImmediateEntry::Unfollowable("DEGENERATE_GEOMETRY");
    }
    let budget = plan_risk * i128::from(NOMINAL_R_SHARES);
    let Some(fill) = slipped(market, bar.bar.open(), input.slippage, Side::Buy) else {
        return ImmediateEntry::Unfollowable("ARITHMETIC");
    };
    if bar.bar.open().raw() <= plan.stop.raw() || fill.raw() <= plan.stop.raw() {
        return ImmediateEntry::NotEntered("OPEN_AT_OR_BELOW_STOP", *bar);
    }
    // A wide stop is entered on its 1R, its width recorded (module doc).
    let risk = i128::from(fill.raw()) - i128::from(plan.stop.raw());
    let Ok(sized) = i64::try_from(budget.div_euclid(risk)) else {
        return ImmediateEntry::Unfollowable("ARITHMETIC");
    };
    // The planner's notional cap, in units of the same 1R.
    let capped = match input.notional_cap {
        Some((num, den)) if num > 0 && den > 0 => {
            let Some(cap) = budget
                .checked_mul(i128::from(num))
                .and_then(|n| n.checked_div(i128::from(den).checked_mul(i128::from(fill.raw()))?))
                .and_then(|q| i64::try_from(q).ok())
            else {
                return ImmediateEntry::Unfollowable("ARITHMETIC");
            };
            Some(cap)
        }
        _ => None,
    };
    let qty = capped.map_or(sized, |cap| sized.min(cap));
    if qty < 1 {
        return ImmediateEntry::NotEntered("BELOW_ONE_SHARE", *bar);
    }
    // Wilder's 14 on the sessions before the entry's.
    let entry_date = local_date(market, bar.bar.ts_ns());
    let mut before: Vec<Bar> = all
        .iter()
        .filter(|b| local_date(market, b.bar.ts_ns()) < entry_date)
        .map(|b| b.bar)
        .collect();
    before.sort_by_key(Bar::ts_ns);
    before.dedup_by_key(|b| local_date(market, b.ts_ns()));
    let atr = wilder_atr(&before, ATR_PERIOD)
        .ok()
        .flatten()
        .and_then(|value| value.to_price_delta(RoundMode::Up).ok())
        .filter(|atr| atr.raw() > 0 && atr.scale() == scale);
    ImmediateEntry::Taken(Immediate {
        leg: ArmLeg {
            at_ns: bar.bar.ts_ns(),
            price: fill,
            qty,
            basis: LegBasis::OpenMarket,
        },
        budget,
        atr,
    })
}

/// The document of one arm (module doc), keys the table mirrors included.
#[allow(clippy::too_many_arguments)]
fn document(
    input: &CandidateArms<'_>,
    arm: ArmKind,
    status: ArmStatus,
    reason: &str,
    entry_basis: &str,
    plan: Option<ArmPlan>,
    stop: Option<Price>,
    budget: Option<(i128, u8, &str)>,
    atr: Option<Price>,
    package_version: &str,
    sim: Option<&SimResult>,
    observed_at_ns: i64,
    labeled_at_ns: i64,
) -> ArmRow {
    let figures = sim.map(|s| {
        let gross = s.proceeds - s.cost;
        let net = gross - s.fees;
        let closed = s.status == ArmStatus::Closed;
        let r = |v: i128| {
            budget
                .and_then(|(b, _, _)| ratio_bp(v, b))
                .filter(|_| closed)
        };
        let first = s.legs.first().map(|leg| leg.price);
        let excursion = |extreme: Price| {
            let (first, stop) = (first?, stop?);
            ratio_bp(
                i128::from(extreme.raw()) - i128::from(first.raw()),
                i128::from(first.raw()) - i128::from(stop.raw()),
            )
        };
        let bought: i64 = s.legs.iter().map(|leg| leg.qty).sum();
        // The stop's width under the first fill (module doc): recorded, never a cut.
        let stop_width_bp = first.zip(stop).and_then(|(first, stop)| {
            ratio_bp(
                i128::from(first.raw()) - i128::from(stop.raw()),
                i128::from(first.raw()),
            )
        });
        json!({
            "legs": s.legs.iter().map(|leg| json!({
                "at_ns": leg.at_ns,
                "date": local_date(input.market, leg.at_ns).to_string(),
                "price": text(leg.price),
                "qty": leg.qty,
                "basis": leg.basis.code(),
            })).collect::<Vec<_>>(),
            "legs_ignored": s.legs_ignored,
            "exits": s.exits.iter().map(|e| json!({
                "date": e.date.to_string(), "price": text(e.price), "qty": e.qty, "cause": e.cause,
            })).collect::<Vec<_>>(),
            "shares": bought,
            "entry_date": s.entry_date.to_string(),
            "last_date": s.last_date.to_string(),
            "sessions": s.sessions,
            "cost": decimal(s.cost, s.scale),
            "proceeds": decimal(s.proceeds, s.scale),
            "fees": decimal(s.fees, s.scale),
            "gross": decimal(gross, s.scale),
            "net": if closed { json!(decimal(net, s.scale)) } else { Value::Null },
            "r_gross_bp": r(gross),
            "r_net_bp": r(net),
            "mfe_r_bp": excursion(s.high),
            "mae_r_bp": excursion(s.low),
            "excursion_basis": "D1_SESSION_RANGE_FROM_FIRST_FILL",
            "stop_width_bp": stop_width_bp,
            "final_stop": text(s.final_stop),
        })
    });
    let r_zero = (status == ArmStatus::NotEntered).then_some(0_i64);
    let mut doc = json!({
        "rule": ARMS_GENERATOR_VERSION,
        "fill_rule": FILL_RULE_ID,
        "pm_rule": PM_RULE_ID,
        "precision_tier": PRECISION_TIER,
        "basis": "NET_OF_FEES",
        "candidate_id": input.candidate_id,
        "arm": arm.code(),
        "market": input.market.code(),
        "instrument_id": input.instrument_id,
        "strategy_id": input.strategy_id,
        "package_version": package_version,
        "discovery_axis": input.discovery_axis,
        "decided_at_ns": input.discovered_at_ns,
        "plan_ready_at_ns": input.ready_at_ns,
        "status": status.code(),
        "reason": reason,
        "entry_basis": entry_basis,
        "plan": plan.map(|p| json!({
            "entry": text(p.entry), "stop": text(p.stop), "target": p.target.map(text),
        })),
        "stop": stop.map(text),
        "budget_1r": budget.map(|(b, s, _)| decimal(b, s)),
        "budget_basis": budget.map(|(_, _, basis)| basis),
        "atr_at_entry": atr.map(text),
        "slippage_rate": text(input.slippage),
        "notional_cap_x1r": input.notional_cap.map(|(num, den)| json!({"num": num, "den": den})),
        "observed_at_ns": observed_at_ns,
        "labeled_at_ns": labeled_at_ns,
    });
    // Lead 46 L6: a playbook lot's arm names its PM variant's rule and what a daily bar
    // cannot draw (module doc, "Management").
    if let (Value::Object(map), Some(playbook)) = (&mut doc, input.playbook) {
        map.insert("playbook".into(), json!(playbook.code()));
        map.insert(
            "playbook_pm".into(),
            json!(stock_strategy::playbook::pm::PM_RULE),
        );
        map.insert("playbook_pm_daily_only".into(), json!(true));
    }
    if let (Value::Object(map), Some(Value::Object(extra))) = (&mut doc, figures) {
        map.extend(extra);
    } else if let Value::Object(map) = &mut doc {
        for key in [
            "legs",
            "exits",
            "shares",
            "entry_date",
            "last_date",
            "sessions",
            "cost",
            "proceeds",
            "fees",
            "gross",
            "net",
            "mfe_r_bp",
            "mae_r_bp",
            "stop_width_bp",
            "final_stop",
        ] {
            map.insert(key.into(), Value::Null);
        }
        map.insert("legs_ignored".into(), json!(0));
        map.insert("r_gross_bp".into(), json!(r_zero));
        map.insert("r_net_bp".into(), json!(r_zero));
        map.insert("excursion_basis".into(), Value::Null);
    }
    ArmRow {
        candidate_id: input.candidate_id.to_owned(),
        arm,
        market: input.market,
        strategy_id: input.strategy_id.to_owned(),
        status,
        decided_at_ns: input.discovered_at_ns,
        observed_at_ns,
        labeled_at_ns,
        doc,
    }
}

/// A simulation as an arm's label.
#[allow(clippy::too_many_arguments)]
fn label_sim(
    input: &CandidateArms<'_>,
    arm: ArmKind,
    entry_basis: &str,
    plan: Option<ArmPlan>,
    stop: Price,
    budget: (i128, u8, &str),
    atr: Option<Price>,
    package_version: &str,
    outcome: SimOutcome,
    now_ns: i64,
) -> ArmLabel {
    match outcome {
        SimOutcome::Running { .. } => ArmLabel::Pending,
        SimOutcome::Unfollowable(code) => ArmLabel::Unlabelable(code),
        SimOutcome::Done(result) => {
            if result.observed_at_ns <= input.discovered_at_ns {
                return ArmLabel::Unlabelable("OBSERVED_BEFORE_DECISION");
            }
            ArmLabel::Labeled(document(
                input,
                arm,
                result.status,
                &result.reason,
                entry_basis,
                plan,
                Some(stop),
                Some(budget),
                atr,
                package_version,
                Some(&result),
                result.observed_at_ns,
                now_ns.max(result.observed_at_ns),
            ))
        }
    }
}

/// The arms of one candidate not yet written (module doc), in
/// [`ArmKind::ALL`] order.
pub fn label_arms(input: &CandidateArms<'_>, now_ns: i64) -> Vec<(ArmKind, ArmLabel)> {
    let missing: Vec<ArmKind> = ArmKind::ALL
        .into_iter()
        .filter(|arm| !input.written.contains(arm))
        .collect();
    if missing.is_empty() {
        return Vec::new();
    }
    let refuse_all = |code: &'static str| {
        missing
            .iter()
            .map(|arm| (*arm, ArmLabel::Unlabelable(code)))
            .collect::<Vec<_>>()
    };
    let plan = match input.plan {
        Ok(plan) => plan,
        Err(code) => return refuse_all(code),
    };
    let Some(params) = input.params else {
        return refuse_all("PACKAGE_NOT_LOADED");
    };
    let market = input.market;
    let path = readable(market, input.discovered_at_ns, input.bars);
    let sessions = readable(market, i64::MIN, input.bars);
    let immediate = immediate_entry(input, plan, &path, input.bars);
    let scale = plan.entry.scale();
    let mut out = Vec::with_capacity(missing.len());
    for arm in missing {
        let label = match arm {
            ArmKind::Immediate | ArmKind::StarterOnly => {
                let runner_starter = match (arm, input.runner) {
                    (ArmKind::StarterOnly, RunnerEntry::Filled(lot)) => {
                        lot.starter_legs.as_ref().map(|legs| (lot, legs))
                    }
                    _ => None,
                };
                if arm == ArmKind::StarterOnly && *input.runner == RunnerEntry::Waiting {
                    // The starter's source is the runner's answer: wait for it.
                    ArmLabel::Pending
                } else if let Some((lot, legs)) = runner_starter {
                    runner_label(
                        input,
                        arm,
                        "RUNNER_STARTER_FILLS",
                        lot,
                        legs,
                        params,
                        &path,
                        now_ns,
                    )
                } else {
                    let basis = if arm == ArmKind::Immediate {
                        "NEXT_SESSION_OPEN"
                    } else {
                        "NEXT_SESSION_OPEN_THIRD"
                    };
                    match &immediate {
                        ImmediateEntry::Waiting => ArmLabel::Pending,
                        ImmediateEntry::Unfollowable(code) => ArmLabel::Unlabelable(code),
                        ImmediateEntry::NotEntered(code, bar) => ArmLabel::Labeled(document(
                            input,
                            arm,
                            ArmStatus::NotEntered,
                            code,
                            basis,
                            Some(plan),
                            Some(plan.stop),
                            None,
                            None,
                            input.package_version,
                            None,
                            bar.available_at_ns,
                            now_ns.max(bar.available_at_ns),
                        )),
                        ImmediateEntry::Taken(entry) => {
                            let mut leg = entry.leg;
                            if arm == ArmKind::StarterOnly {
                                leg.qty = (leg.qty + 2) / 3;
                            }
                            let legs = [leg];
                            let outcome = simulate(&SimInput {
                                market,
                                legs: &legs,
                                stop: plan.stop,
                                target: plan.target,
                                atr: entry.atr,
                                budget: entry.budget,
                                params,
                                fees: input.fees,
                                slippage: input.slippage,
                                path: &path,
                                market_newest_ns: input.market_newest_ns,
                                playbook: input.playbook,
                                sessions: &sessions,
                            });
                            label_sim(
                                input,
                                arm,
                                basis,
                                Some(plan),
                                plan.stop,
                                (entry.budget, scale, "NOMINAL_1000_SHARES_AT_PLAN_RISK"),
                                entry.atr,
                                input.package_version,
                                outcome,
                                now_ns,
                            )
                        }
                    }
                }
            }
            ArmKind::ActiveRule => match input.runner {
                RunnerEntry::Waiting => ArmLabel::Pending,
                RunnerEntry::Unfollowable(code) => ArmLabel::Unlabelable(code),
                RunnerEntry::NotEntered(reason, ended_at_ns) => {
                    // Decided by the candidate's end, observed then.
                    if *ended_at_ns <= input.discovered_at_ns {
                        ArmLabel::Unlabelable("ENDED_BEFORE_DECISION")
                    } else {
                        ArmLabel::Labeled(document(
                            input,
                            arm,
                            ArmStatus::NotEntered,
                            reason,
                            "RUNNER_FILLS",
                            Some(plan),
                            Some(plan.stop),
                            None,
                            None,
                            input.package_version,
                            None,
                            *ended_at_ns,
                            now_ns.max(*ended_at_ns),
                        ))
                    }
                }
                RunnerEntry::Filled(lot) => runner_label(
                    input,
                    arm,
                    "RUNNER_FILLS",
                    lot,
                    &lot.legs,
                    params,
                    &path,
                    now_ns,
                ),
            },
        };
        out.push((arm, label));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn runner_label(
    input: &CandidateArms<'_>,
    arm: ArmKind,
    basis: &str,
    lot: &RunnerLot,
    legs: &[ArmLeg],
    params: &StrategyParams,
    path: &[&ForwardBar],
    now_ns: i64,
) -> ArmLabel {
    if legs.is_empty() {
        return ArmLabel::Unlabelable("NO_LEG");
    }
    let scale = lot.stop.scale();
    let Some(budget) = widen(lot.budget_1r, scale) else {
        return ArmLabel::Unlabelable("SCALE_MISMATCH");
    };
    let sessions = readable(input.market, i64::MIN, input.bars);
    let outcome = simulate(&SimInput {
        market: input.market,
        legs,
        stop: lot.stop,
        target: lot.target,
        atr: lot.atr,
        budget,
        params,
        fees: input.fees,
        slippage: input.slippage,
        path,
        market_newest_ns: input.market_newest_ns,
        playbook: input.playbook,
        sessions: &sessions,
    });
    label_sim(
        input,
        arm,
        basis,
        input.plan.ok(),
        lot.stop,
        (budget, scale, "LOT_INITIAL_RISK_1R"),
        lot.atr,
        &lot.package_version,
        outcome,
        now_ns,
    )
}

// ── what a pass found ────────────────────────────────────────────────────────

/// One pass of the arms (`Runner::counterfactual_arms`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArmPass {
    /// Rows decided in this pass.
    pub rows: Vec<ArmRow>,
    /// Arms still running.
    pub pending: usize,
    /// Arms that cannot be followed, by code.
    pub unlabelable: BTreeMap<&'static str, usize>,
    /// Candidates examined.
    pub candidates: usize,
}

impl ArmPass {
    /// Takes one candidate's labels.
    pub fn take(&mut self, labels: Vec<(ArmKind, ArmLabel)>) {
        for (_, label) in labels {
            match label {
                ArmLabel::Pending => self.pending += 1,
                ArmLabel::Unlabelable(code) => *self.unlabelable.entry(code).or_insert(0) += 1,
                ArmLabel::Labeled(row) => self.rows.push(row),
            }
        }
    }
}

// ── the summary a reader shows (`plan/UI.md` §18 `entry_arms`) ───────────────

/// Identity of the summary rule ([`summarize`]).
pub const SUMMARY_RULE_ID: &str = "entry_arms_summary.v1";
/// Effective paired sample a comparison's verdict needs (`STRATEGY.md` §11
/// `REVIEW` at n ≥ 30, counted as IN-0088's effective n).
pub const VERDICT_MIN_EFFECTIVE: f64 = 30.0;

/// One stored arm, as the summary reads it (`counterfactual_arm.arm_json`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArmRecord {
    /// The candidate.
    pub candidate_id: String,
    /// The arm.
    pub arm: ArmKind,
    /// `KR` or `US`.
    pub market: String,
    /// The instrument.
    pub instrument_id: String,
    /// The strategy.
    pub strategy_id: String,
    /// The package version of the arm's entries.
    pub package_version: String,
    /// The discovery axis.
    pub discovery_axis: String,
    /// The candidate's discovery, market-local date.
    pub date: NaiveDate,
    /// How it ended.
    pub status: ArmStatus,
    /// The closing cause or the not-entered / censoring reason.
    pub reason: String,
    /// Where its entries came from.
    pub entry_basis: String,
    /// R net of fees, bp (`CLOSED`; 0 for `NOT_ENTERED`; `None` censored).
    pub r_net_bp: Option<i64>,
}

impl ArmRecord {
    /// Reads one `arm_json` document; `None` for a document that does not
    /// carry the summary's fields.
    pub fn from_doc(doc: &Value) -> Option<ArmRecord> {
        let text = |key: &str| doc.get(key)?.as_str().map(str::to_owned);
        let market = text("market")?;
        let market_id = match market.as_str() {
            "KR" => MarketId::Kr,
            "US" => MarketId::Us,
            _ => return None,
        };
        let decided = doc.get("decided_at_ns")?.as_i64()?;
        let status = ArmStatus::from_code(doc.get("status")?.as_str()?)?;
        let r_net_bp = match doc.get("r_net_bp") {
            Some(Value::Number(n)) => Some(n.as_i64()?),
            Some(Value::Null) | None => None,
            Some(_) => return None,
        };
        if status != ArmStatus::Censored && r_net_bp.is_none() {
            return None;
        }
        Some(ArmRecord {
            candidate_id: text("candidate_id")?,
            arm: ArmKind::from_code(doc.get("arm")?.as_str()?)?,
            date: local_date(market_id, decided),
            market,
            instrument_id: text("instrument_id")?,
            strategy_id: text("strategy_id")?,
            package_version: text("package_version")?,
            discovery_axis: text("discovery_axis")?,
            status,
            reason: text("reason")?,
            entry_basis: text("entry_basis")?,
            r_net_bp,
        })
    }

    /// R the arm settles at: `CLOSED` its net R, `NOT_ENTERED` 0, `CENSORED`
    /// none.
    pub fn settled_r(&self) -> Option<i64> {
        match self.status {
            ArmStatus::Censored => None,
            _ => self.r_net_bp,
        }
    }
}

fn market_word(market: &str) -> &'static str {
    match market {
        "KR" => "국장",
        "US" => "미장",
        _ => "시장",
    }
}

/// `+1.23R` / `−0.40R` (bp of R, truncated to two decimals).
pub fn r_text(bp: i64) -> String {
    let sign = if bp < 0 { "−" } else { "+" };
    let abs = bp.unsigned_abs();
    format!("{sign}{}.{:02}R", abs / 10_000, (abs % 10_000) / 100)
}

/// Type-7 quantile of sorted bp values, floored to a bp.
fn quantile_bp(sorted: &[i64], p: f64) -> Option<i64> {
    if sorted.is_empty() {
        return None;
    }
    let h = (sorted.len() - 1) as f64 * p;
    let (lo, hi) = (h.floor() as usize, h.ceil() as usize);
    let v = sorted[lo] as f64 + (h - lo as f64) * (sorted[hi] - sorted[lo]) as f64;
    Some(v.floor() as i64)
}

fn arm_block(arm: ArmKind, rows: &[&ArmRecord]) -> Value {
    let count = |status: ArmStatus| rows.iter().filter(|r| r.status == status).count();
    let mut settled: Vec<i64> = rows.iter().filter_map(|r| r.settled_r()).collect();
    settled.sort_unstable();
    let closed: Vec<i64> = rows
        .iter()
        .filter(|r| r.status == ArmStatus::Closed)
        .filter_map(|r| r.r_net_bp)
        .collect();
    let mut by_basis: BTreeMap<&str, usize> = BTreeMap::new();
    let mut by_reason: BTreeMap<&str, usize> = BTreeMap::new();
    for row in rows {
        *by_basis.entry(row.entry_basis.as_str()).or_insert(0) += 1;
        *by_reason.entry(row.reason.as_str()).or_insert(0) += 1;
    }
    let n = settled.len();
    let sum: i128 = settled.iter().map(|v| i128::from(*v)).sum();
    let r_net = (n > 0).then(|| {
        json!({
            "n": n,
            "sum_bp": i64::try_from(sum).ok(),
            "mean_bp": i64::try_from(sum.div_euclid(n as i128)).ok(),
            "p25_bp": quantile_bp(&settled, 0.25),
            "median_bp": quantile_bp(&settled, 0.5),
            "p75_bp": quantile_bp(&settled, 0.75),
            "min_bp": settled.first(),
            "max_bp": settled.last(),
        })
    });
    let wins: Vec<i64> = closed.iter().copied().filter(|r| *r > 0).collect();
    let losses: Vec<i64> = closed.iter().copied().filter(|r| *r < 0).collect();
    json!({
        "arm": arm.code(),
        "rows": rows.len(),
        "closed": count(ArmStatus::Closed),
        "not_entered": count(ArmStatus::NotEntered),
        "censored": count(ArmStatus::Censored),
        "wins": wins.len(),
        "losses": losses.len(),
        "win_r_sum_bp": wins.iter().sum::<i64>(),
        "loss_r_sum_bp": losses.iter().sum::<i64>(),
        "r_net": r_net,
        "r_net_basis": "CLOSED_NET_R_AND_NOT_ENTERED_ZERO",
        "by_entry_basis": by_basis,
        "by_reason": by_reason,
    })
}

/// The verdict codes of one comparison: the first arm favoured, the second.
fn verdict_codes(a: ArmKind) -> (&'static str, &'static str) {
    match a {
        ArmKind::Immediate => ("WAITING_COSTLY", "WAITING_PROTECTIVE"),
        _ => ("STARTER_ONLY_FAVORED", "ACTIVE_RULE_FAVORED"),
    }
}

fn arm_word(arm: ArmKind) -> &'static str {
    match arm {
        ArmKind::Immediate => "즉시 진입",
        ArmKind::ActiveRule => "현행 규칙",
        ArmKind::StarterOnly => "스타터만",
    }
}

fn comparison(a: ArmKind, b: ArmKind, rows: &[&ArmRecord]) -> Value {
    use stock_data::edge::events::Outcome;
    use stock_data::edge::stats::{Observation, SampleStatus, estimate};
    let mut by_candidate: BTreeMap<&str, (Option<&ArmRecord>, Option<&ArmRecord>)> =
        BTreeMap::new();
    for row in rows {
        let slot = by_candidate.entry(row.candidate_id.as_str()).or_default();
        if row.arm == a {
            slot.0 = Some(row);
        } else if row.arm == b {
            slot.1 = Some(row);
        }
    }
    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).unwrap_or_default();
    let mut instruments: BTreeMap<&str, u64> = BTreeMap::new();
    let mut observations = Vec::new();
    let (mut a_sum, mut b_sum) = (0_i64, 0_i64);
    let (mut censored, mut a_better, mut b_better, mut ties) = (0_usize, 0_usize, 0_usize, 0_usize);
    for (left, right) in by_candidate.values() {
        let (Some(left), Some(right)) = (left, right) else {
            continue;
        };
        let (Some(ra), Some(rb)) = (left.settled_r(), right.settled_r()) else {
            censored += 1;
            continue;
        };
        let diff = ra.saturating_sub(rb);
        let outcome = if diff > 0 {
            a_better += 1;
            a_sum = a_sum.saturating_add(diff);
            Outcome::Hit
        } else if diff < 0 {
            b_better += 1;
            b_sum = b_sum.saturating_sub(diff);
            Outcome::Fail
        } else {
            ties += 1;
            Outcome::Timeout
        };
        let next = instruments.len() as u64;
        let cluster = *instruments
            .entry(left.instrument_id.as_str())
            .or_insert(next);
        let day = i32::try_from((left.date - epoch).num_days()).unwrap_or(0);
        observations.push(Observation {
            outcome,
            censor: None,
            day,
            cluster,
            cross_cluster: Some(u64::try_from(day).unwrap_or(0)),
            bars_to_outcome: None,
            mfe_atr: None,
            mae_atr: None,
        });
    }
    let refs: Vec<&Observation> = observations.iter().collect();
    let est = estimate(&refs);
    let paired = observations.len();
    let n_eff = est.n_eff.unwrap_or(0.0);
    let (favor_a, favor_b) = verdict_codes(a);
    let (verdict_code, status, severity) = if n_eff < VERDICT_MIN_EFFECTIVE {
        ("INSUFFICIENT_SAMPLE", "INSUFFICIENT_SAMPLE", "INFO")
    } else if a_sum > b_sum {
        (
            favor_a,
            "FIRED",
            if a == ArmKind::Immediate {
                "WARN"
            } else {
                "INFO"
            },
        )
    } else if b_sum > a_sum {
        (favor_b, "FIRED", "INFO")
    } else {
        ("BALANCED", "NOT_FIRED", "INFO")
    };
    let rate_text = match (est.status, est.rate, est.ci_lo, est.ci_hi) {
        (SampleStatus::NoEstimate, ..) | (_, None, ..) | (_, _, None, _) | (_, _, _, None) => {
            format!("표본 부족 — 비율 추정 안 함(유효 {n_eff:.1} < 10)")
        }
        (sample, Some(rate), Some(lo), Some(hi)) => format!(
            "{}이 나았던 비율 {:.0}% (95% CI {:.0}–{:.0}%){}",
            arm_word(a),
            rate * 100.0,
            lo * 100.0,
            hi * 100.0,
            if sample == SampleStatus::LowSample {
                " · 유효 30 미만 참고치"
            } else {
                ""
            }
        ),
    };
    // The immediate pair is U5's question in its own words: what waiting
    // missed (the immediate entry did better) against what it avoided.
    let (a_label, b_label) = if a == ArmKind::Immediate {
        ("대기로 놓친 R".to_owned(), "대기로 피한 R".to_owned())
    } else {
        (
            format!("{}이 앞선 R 합", arm_word(a)),
            format!("{}이 앞선 R 합", arm_word(b)),
        )
    };
    let text = format!(
        "{} vs {} — 짝 {paired}건(유효 {n_eff:.1}, 같음 {ties}) · {rate_text} · {a_label} {} · {b_label} {} (수수료·세금·슬리피지 후, 일봉 근사)",
        arm_word(a),
        arm_word(b),
        r_text(a_sum),
        r_text(b_sum),
    );
    let verdict_text = match status {
        "INSUFFICIENT_SAMPLE" => {
            format!("판정 보류 — 유효 표본 {n_eff:.1}/{VERDICT_MIN_EFFECTIVE:.0}")
        }
        "FIRED" => format!(
            "{}이 R 합에서 앞섰다(유효 표본 ≥ {VERDICT_MIN_EFFECTIVE:.0}) — 표시만, 규칙 변경은 MEA-15 승격 경로",
            arm_word(if verdict_code == favor_a { a } else { b })
        ),
        _ => "두 쪽 R 합이 같다".to_owned(),
    };
    json!({
        "pair": format!("{}_VS_{}", a.code(), b.code()),
        "a": a.code(),
        "b": b.code(),
        "paired": paired,
        "censored_excluded": censored,
        "a_better": a_better,
        "b_better": b_better,
        "ties": ties,
        "a_better_r_sum_bp": a_sum,
        "b_better_r_sum_bp": b_sum,
        "net_r_sum_bp": a_sum.saturating_sub(b_sum),
        "rate": {
            "n": est.n, "hits": est.hits, "n_eff": est.n_eff, "clusters": est.clusters,
            "rate": est.rate, "ci_lo": est.ci_lo, "ci_hi": est.ci_hi, "status": est.status.code(),
            "basis": "WILSON_95_ON_N_EFF_TWO_WAY_INSTRUMENT_DATE",
        },
        "verdict": {
            "code": verdict_code, "status": status, "severity": severity,
            "n_eff": est.n_eff, "required": VERDICT_MIN_EFFECTIVE, "text": verdict_text,
        },
        "text": text,
    })
}

fn group_json(
    key: String,
    market: &str,
    strategy: Option<&str>,
    axis: Option<&str>,
    rows: &[&ArmRecord],
) -> Value {
    let candidates: BTreeSet<&str> = rows.iter().map(|r| r.candidate_id.as_str()).collect();
    let versions: BTreeSet<&str> = rows.iter().map(|r| r.package_version.as_str()).collect();
    let arms: Vec<Value> = ArmKind::ALL
        .into_iter()
        .map(|arm| {
            let of: Vec<&ArmRecord> = rows.iter().copied().filter(|r| r.arm == arm).collect();
            arm_block(arm, &of)
        })
        .collect();
    json!({
        "key": key,
        "market": market,
        "market_word": market_word(market),
        "strategy_id": strategy,
        "discovery_axis": axis,
        "package_versions": versions,
        "candidates": candidates.len(),
        "arms": arms,
        "comparisons": [
            comparison(ArmKind::Immediate, ArmKind::ActiveRule, rows),
            comparison(ArmKind::StarterOnly, ArmKind::ActiveRule, rows),
        ],
    })
}

/// The summary of stored arms (any order): per market × strategy × discovery
/// axis, and per market overall — each arm's settled R distribution and two
/// paired comparisons against the active rule, each with N, the effective N
/// (two-way clustered by instrument and discovery date —
/// `stock_data::edge::stats`, MEA-16), a Wilson 95 % interval and the sample
/// rule (no rate under 10, a warning under 30). No percentage without its N
/// and interval; the sentences are the server's.
pub fn summarize(records: &[ArmRecord]) -> Value {
    let mut groups: BTreeMap<(&str, &str, &str), Vec<&ArmRecord>> = BTreeMap::new();
    let mut totals: BTreeMap<&str, Vec<&ArmRecord>> = BTreeMap::new();
    for record in records {
        groups
            .entry((
                record.market.as_str(),
                record.strategy_id.as_str(),
                record.discovery_axis.as_str(),
            ))
            .or_default()
            .push(record);
        totals
            .entry(record.market.as_str())
            .or_default()
            .push(record);
    }
    let dates: BTreeSet<NaiveDate> = records.iter().map(|r| r.date).collect();
    json!({
        "rule": SUMMARY_RULE_ID,
        "generator": ARMS_GENERATOR_VERSION,
        "fill_rule": FILL_RULE_ID,
        "pm_rule": PM_RULE_ID,
        "precision_tier": PRECISION_TIER,
        "basis": "NET_OF_FEES_D1_APPROXIMATION",
        "rows": records.len(),
        "from_date": dates.first().map(ToString::to_string),
        "to_date": dates.last().map(ToString::to_string),
        "totals": totals
            .iter()
            .map(|(market, rows)| group_json(format!("{market}||"), market, None, None, rows))
            .collect::<Vec<_>>(),
        "groups": groups
            .iter()
            .map(|((market, strategy, axis), rows)| {
                group_json(
                    format!("{market}|{strategy}|{axis}"),
                    market,
                    Some(strategy),
                    Some(axis),
                    rows,
                )
            })
            .collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_strategy::playbook::Playbook;

    fn p(raw: i64) -> Price {
        Price::new(raw, 0).expect("price")
    }

    /// Lead 46 L6 as FLOW-1018 §1-6 left it: no arm breaks even at 1 R any more (average 10,000,
    /// initial stop 9,500, high water 10,500) — PB-BRK and PB-PULL alike propose nothing — and no
    /// intraday trail is drawn.
    #[test]
    fn a_playbook_arm_raises_by_its_variant() {
        let date = NaiveDate::from_ymd_opt(2026, 10, 13).expect("date");
        let brk = arm_playbook_stop(
            MarketId::Kr,
            Playbook::Brk,
            &[],
            date,
            p(10_000),
            p(9_500),
            Some(p(10_500)),
            false,
        )
        .expect("a stop");
        assert_eq!(brk.proposal, None, "no 1 R break-even");
        let pull = arm_playbook_stop(
            MarketId::Kr,
            Playbook::Pull,
            &[],
            date,
            p(10_000),
            p(9_500),
            Some(p(10_500)),
            false,
        )
        .expect("a stop");
        assert_eq!(pull.proposal, None, "PM-PULL: no 1 R break-even either");
    }
}
