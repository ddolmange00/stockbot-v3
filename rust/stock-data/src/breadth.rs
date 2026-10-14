//! Market breadth internals — the Rust port of
//! `stockbot/market_data/breadth_internals.py`.
//!
//! A completed daily panel (symbol x session) folded into one **DAY_LEVEL**
//! reading of market participation: advance/decline against the previous
//! completed session, the share of symbols trading above their 20/50/200-day
//! mean close, and 52-week new highs/new lows. It produces numbers and their
//! denominators — never a label, never a ranking, never an entry gate.
//!
//! Three properties are carried over from the Python original unchanged:
//!
//! * **no calendar, no corporate-action threshold.** The trading-day axis and
//!   the "is this jump a split?" verdict are both injected by the caller. That
//!   is why a session is an explicit [`NaiveDate`] supplied *alongside* each
//!   [`Bar`] rather than derived from [`Bar::ts_ns`]: deriving a trading day
//!   from a timestamp needs a venue time zone and a session boundary, i.e. the
//!   very calendar ownership this kernel refuses (Python read the same fact off
//!   `DailyBar.date`, an exchange-local `YYYYMMDD` string the provider had
//!   already resolved). `IMP-20-KERNEL.md` §7 forbids a hard-coded "09:00"
//!   here for the same reason.
//! * **honest absence.** An axis that could not be measured is `None` plus a
//!   [`BlankReason`], never `0`; every ratio ships the denominator that
//!   produced it (`counted`), because "40% above the mean" out of 30 symbols
//!   and out of 5,000 symbols are not the same fact.
//! * **no I/O, no clock, no env.** [`BreadthInternalsAccumulator`] is a pure
//!   struct with integer counters, so a caller may feed the panel in chunks and
//!   pay memory proportional to the session axis only.
//!
//! Float discipline: prices arrive as integer ticks and cross into `f64`
//! exactly once, through [`to_f64`], because every output here is a *statistic*
//! (a percentage or a ratio). Counts stay integers.
//!
//! Serialization is [`BreadthInternalsSnapshot::to_flat_dict`], the port of the
//! Python `to_dict`; there is deliberately no `serde` derive beside it, so the
//! crate cannot grow a second wire shape that drifts from the one the Python
//! consumers already read.
//!
//! Sources: `stockbot/market_data/breadth_internals.py`,
//! `stockbot/shared/contracts/daily_bar.py`, `plan/impl/IMP-20-KERNEL.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use chrono::NaiveDate;

use crate::bar::{Bar, to_f64};
use crate::error::KernelError;
use crate::quant::candidate_grade::GradeMeasurementContract;

/// The pre-registered settlement contract for market-breadth internals, frozen
/// before any observation exists (`BREADTH_MEASUREMENT_CONTRACT`).
///
/// It reuses the one `GradeMeasurementContract` type rather than declaring a
/// second look-alike: KR (`krx_breadth_provider`) and US (`us_breadth_provider`)
/// import the same Python object, and a copy here would be the drift this
/// module exists to prevent. `250` daily observations and `|t| >= 2` are an
/// UNMEASURED_PRIOR — they were chosen with no sample in hand.
///
/// `rule_version` is empty because breadth carries no grade-rule stamp; a
/// settlement pass must read that as *unknown*, not as `0`.
pub fn breadth_measurement_contract() -> GradeMeasurementContract {
    GradeMeasurementContract {
        metric: "spearman_ic_vs_forward_market_return",
        horizon_days: 1,
        basis: "NEXT_OPEN_TO_CLOSE",
        observation_unit: "DAY",
        min_observations: 250,
        min_abs_t: 2.0,
        rule_version: String::new(),
    }
}

/// Verdict function asking "does this window contain a corporate-action
/// discontinuity?", injected by the caller.
///
/// The input is `(session, close)` in ascending session order — the same shape
/// the Python `CaJump` alias declares, so the US provider hands over
/// `has_corporate_action_jump` with no adapter. The threshold differs by venue
/// (KR: the regulated +-30% limit; US: `|log return| >= 0.4`), which is exactly
/// why it is not a constant in this file.
pub type CaJump<'a> = &'a dyn Fn(&[(NaiveDate, f64)]) -> bool;

/// The adjacent-close log-return verdict — the port of
/// `has_corporate_action_jump` (`stockbot/markets/us/sources/us_market_daily.py`,
/// the US breadth's guard; the US core screen's own copy is
/// `stock_analysis::us_core_screen`), with the limit passed in by the caller
/// (`CORPORATE_ACTION_LOG_RETURN_LIMIT` lives with the callers; no copy here).
///
/// `true` when two adjacent positive closes are `|ln(close / previous)| >=
/// max_abs_log_return` apart; a non-positive close breaks the chain (the next
/// close has no previous), exactly as the Python loop resets `previous`.
pub fn log_return_jump(series: &[(NaiveDate, f64)], max_abs_log_return: f64) -> bool {
    let mut previous: Option<f64> = None;
    for (_, close) in series {
        if *close <= 0.0 {
            previous = None;
            continue;
        }
        if let Some(prev) = previous
            && (close / prev).ln().abs() >= max_abs_log_return
        {
            return true;
        }
        previous = Some(*close);
    }
    false
}

/// The KRX daily-limit verdict over a `(session, close)` window — the KR
/// replacement of the fixed `±31 %` ratio of the retired per-date ledger reader
/// (`krx_ohlcv_cache._has_corporate_action_gap`, `krx_breadth_provider.kr_corporate_action_jump`).
///
/// `true` when two adjacent positive closes are a move no KRX session on the later
/// date can produce ([`crate::price_limit::kr_within_limit`]: `±15 %` before
/// 2015-06-15, `±30 %` since, plus the whole-won rounding slack); a non-positive
/// close breaks the chain exactly as [`log_return_jump`] does. Differences from the
/// fixed ratio, by construction: a `±15–31 %` move before 2015-06-15 is a break here
/// (no session then could make it) and not there; a move between the limit (plus
/// slack) and `±31 %` since 2015-06-15 is a break here and not there.
pub fn kr_limit_jump(series: &[(NaiveDate, f64)]) -> bool {
    let mut previous: Option<f64> = None;
    for (session, close) in series {
        if *close <= 0.0 {
            previous = None;
            continue;
        }
        if let Some(prev) = previous
            && !crate::price_limit::kr_within_limit(*session, prev, *close, false)
        {
            return true;
        }
        previous = Some(*close);
    }
    false
}

/// A per-series verdict from the cuts of that series' corporate-action view
/// (`stock_data::adjust::AdjustedSeries::cuts`, by the date of the bar after the
/// cut): `true` when a cut falls **inside** the window — between two of its bars,
/// i.e. on any of its sessions but the first. A cut before the window's first bar
/// separates nothing the window reads.
pub fn cut_jump(cuts: &BTreeSet<NaiveDate>, series: &[(NaiveDate, f64)]) -> bool {
    series
        .iter()
        .skip(1)
        .any(|(session, _)| cuts.contains(session))
}

// ───────────────────────────────── blank reasons ─────────────────────────────

/// Why an axis is blank, or which guard did not run.
///
/// [`BlankReason::code`] is the bare Python literal, byte for byte; [`Display`]
/// renders the full string the Python f-strings produce, counts included. This
/// enum is the only place those literals exist.
///
/// [`Display`]: std::fmt::Display
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlankReason {
    /// `CA_GUARD_NOT_INJECTED` — no `ca_jump` was supplied, so the
    /// corporate-action guard was off for the whole computation. Rendered bare,
    /// without a count.
    NoCaGuard,
    /// `SUB_MIN_MEMBERS:<counted>/<required>` — too few symbols were actually
    /// measured on this axis to quote a percentage.
    SubMinMembers {
        /// Symbols that reached the axis.
        counted: usize,
        /// `params.min_members`.
        required: usize,
    },
    /// `AD_NO_PRIOR_SESSION:<symbols>` — symbols dropped from the judged
    /// session's A/D because they had no bar on the session before it.
    AdNoPriorSession {
        /// Symbols dropped.
        symbols: usize,
    },
    /// `AD_CORPORATE_ACTION_SUSPECT:<symbols>` — symbols dropped from the
    /// judged session's A/D because the close-to-close move looked like a
    /// basis change rather than a market move.
    AdCorporateAction {
        /// Symbols dropped.
        symbols: usize,
    },
    /// `SMOOTHING_WINDOW_SHORT:<used>/<required>` — fewer usable sessions than
    /// the smoothing window asks for, so no moving average is quoted.
    SmoothingWindowShort {
        /// Sessions with a defined `net_advance_pct`.
        used: usize,
        /// `params.ad_smoothing_sessions`.
        required: usize,
    },
    /// `WINDOW_SESSIONS_SHORT:<sessions>/<required>` — the session axis itself
    /// is shorter than the longest window the parameters ask for.
    WindowSessionsShort {
        /// Length of the injected axis.
        sessions: usize,
        /// `params.required_sessions()`.
        required: usize,
    },
}

impl BlankReason {
    /// The bare contract literal, identical to the Python module constant.
    pub const fn code(self) -> &'static str {
        match self {
            BlankReason::NoCaGuard => "CA_GUARD_NOT_INJECTED",
            BlankReason::SubMinMembers { .. } => "SUB_MIN_MEMBERS",
            BlankReason::AdNoPriorSession { .. } => "AD_NO_PRIOR_SESSION",
            BlankReason::AdCorporateAction { .. } => "AD_CORPORATE_ACTION_SUSPECT",
            BlankReason::SmoothingWindowShort { .. } => "SMOOTHING_WINDOW_SHORT",
            BlankReason::WindowSessionsShort { .. } => "WINDOW_SESSIONS_SHORT",
        }
    }
}

impl fmt::Display for BlankReason {
    /// The full Python string: bare code, `code:n`, or `code:a/b`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = self.code();
        match *self {
            BlankReason::NoCaGuard => f.write_str(code),
            BlankReason::AdNoPriorSession { symbols }
            | BlankReason::AdCorporateAction { symbols } => write!(f, "{code}:{symbols}"),
            BlankReason::SubMinMembers { counted, required } => {
                write!(f, "{code}:{counted}/{required}")
            }
            BlankReason::SmoothingWindowShort { used, required } => {
                write!(f, "{code}:{used}/{required}")
            }
            BlankReason::WindowSessionsShort { sessions, required } => {
                write!(f, "{code}:{sessions}/{required}")
            }
        }
    }
}

// ─────────────────────────────────── params ──────────────────────────────────

/// Windows and floors for the breadth axes — the Python
/// `BreadthInternalsParams` dataclass.
///
/// Every value is an UNMEASURED_PRIOR and a recalibration target. The window
/// lengths are the market conventions (20/50/200-day means, 52 weeks = 252
/// trading days, 10-session smoothing); `min_members` is the same `20` as
/// `MarketBreadthParams.min_members`, because one question ("can this sample
/// speak for the market?") must not have two answers.
///
/// `min_window_coverage` is the share of a window's sessions a symbol must
/// actually have a bar for before it is counted on that axis. `1.0` would
/// shrink the denominator unrealistically on a market-wide panel full of
/// halts and late listings; too low and a short history gets to claim a
/// "200-day mean". `0.9` is the line between them — drawn before measurement.
///
/// Fields are private so the `__post_init__` refusals cannot be bypassed.
#[derive(Clone, Debug, PartialEq)]
pub struct BreadthInternalsParams {
    ma_windows: Vec<usize>,
    high_low_window: usize,
    ad_smoothing_sessions: usize,
    min_members: usize,
    min_window_coverage: f64,
}

impl BreadthInternalsParams {
    /// Builds parameters, raising each `ValueError` of the Python
    /// `__post_init__` as [`KernelError::InvalidParameter`].
    pub fn new(
        ma_windows: &[usize],
        high_low_window: usize,
        ad_smoothing_sessions: usize,
        min_members: usize,
        min_window_coverage: f64,
    ) -> Result<BreadthInternalsParams, KernelError> {
        if ma_windows.is_empty() || ma_windows.iter().any(|w| *w < 2) {
            return Err(KernelError::InvalidParameter {
                name: "ma_windows",
                reason: format!("must be non-empty and every window >= 2, got {ma_windows:?}"),
            });
        }
        if !ma_windows.windows(2).all(|pair| pair[0] < pair[1]) {
            return Err(KernelError::InvalidParameter {
                name: "ma_windows",
                reason: format!("must be strictly increasing and unique, got {ma_windows:?}"),
            });
        }
        if high_low_window < 2 {
            return Err(KernelError::InvalidParameter {
                name: "high_low_window",
                reason: format!("must be >= 2, got {high_low_window}"),
            });
        }
        if ad_smoothing_sessions < 1 {
            return Err(KernelError::InvalidParameter {
                name: "ad_smoothing_sessions",
                reason: format!("must be >= 1, got {ad_smoothing_sessions}"),
            });
        }
        if min_members < 1 {
            return Err(KernelError::InvalidParameter {
                name: "min_members",
                reason: format!("must be >= 1, got {min_members}"),
            });
        }
        // A NaN fails both comparisons, so it is refused here exactly as
        // Python's `not (0.0 < nan <= 1.0)` refuses it.
        if !(min_window_coverage > 0.0 && min_window_coverage <= 1.0) {
            return Err(KernelError::InvalidParameter {
                name: "min_window_coverage",
                reason: format!("must be in (0, 1], got {min_window_coverage}"),
            });
        }
        Ok(BreadthInternalsParams {
            ma_windows: ma_windows.to_vec(),
            high_low_window,
            ad_smoothing_sessions,
            min_members,
            min_window_coverage,
        })
    }

    /// Mean-close windows, strictly increasing.
    pub fn ma_windows(&self) -> &[usize] {
        &self.ma_windows
    }

    /// Sessions in the new-high/new-low lookback (52 weeks by default).
    pub const fn high_low_window(&self) -> usize {
        self.high_low_window
    }

    /// Sessions averaged into `net_advance_pct_ma`.
    pub const fn ad_smoothing_sessions(&self) -> usize {
        self.ad_smoothing_sessions
    }

    /// Symbols an axis needs before its percentage is quoted at all.
    pub const fn min_members(&self) -> usize {
        self.min_members
    }

    /// Share of a window's sessions a symbol must have bars for.
    pub const fn min_window_coverage(&self) -> f64 {
        self.min_window_coverage
    }

    /// Shortest session axis these parameters can be fully served by: the
    /// longest window plus the one prior session A/D needs.
    pub fn required_sessions(&self) -> usize {
        let mut longest = self.high_low_window.max(self.ad_smoothing_sessions);
        for window in &self.ma_windows {
            longest = longest.max(*window);
        }
        longest + 1
    }
}

impl Default for BreadthInternalsParams {
    /// `(20, 50, 200)`, `252`, `10`, `20`, `0.9` — the Python dataclass defaults.
    fn default() -> BreadthInternalsParams {
        BreadthInternalsParams {
            ma_windows: vec![20, 50, 200],
            high_low_window: 252,
            ad_smoothing_sessions: 10,
            min_members: 20,
            min_window_coverage: 0.9,
        }
    }
}

// ─────────────────────────────────── rows ────────────────────────────────────

/// Share of measured symbols closing above their `window`-session mean close.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MovingAverageBreadth {
    /// Mean-close window in sessions.
    pub window: usize,
    /// Symbols closing above their mean.
    pub above: usize,
    /// Symbols actually measured on this axis — the denominator.
    pub counted: usize,
    /// `above / counted * 100`, rounded to 3 decimals. `None` = sample below
    /// `min_members`, never `0.0`.
    pub pct: Option<f64>,
    /// Why `pct` is absent.
    pub blank_reason: Option<BlankReason>,
}

/// 52-week (`window`-session) new highs and new lows.
///
/// A new high is the judged session's **high** exceeding the highest high of
/// the window *before* it (`>`), not a close-based comparison; new lows mirror
/// it. The judged session is excluded from the comparison on purpose: comparing
/// against a maximum that includes today with `>=` would mark a symbol whose
/// high never moved as making a new high and a new low on the same day.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NewHighLowBreadth {
    /// Lookback in sessions.
    pub window: usize,
    /// Symbols making a new high.
    pub new_highs: usize,
    /// Symbols making a new low.
    pub new_lows: usize,
    /// Symbols actually measured — the denominator.
    pub counted: usize,
    /// `new_highs / counted * 100`, 3 decimals.
    pub new_high_pct: Option<f64>,
    /// `new_lows / counted * 100`, 3 decimals.
    pub new_low_pct: Option<f64>,
    /// `(new_highs - new_lows) / counted * 100`, 3 decimals.
    pub net_new_high_pct: Option<f64>,
    /// `new_highs / (new_highs + new_lows)` in `[0, 1]`, 4 decimals. `None`
    /// when both are zero — folding that day to `0.5` would turn "nothing
    /// happened" into "exactly balanced".
    pub nh_nl_ratio: Option<f64>,
    /// Why the percentages are absent.
    pub blank_reason: Option<BlankReason>,
}

/// One session's advancing/declining counts, against the **previous completed
/// session's close**.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SessionAdvanceDecline {
    /// The session judged.
    pub session: NaiveDate,
    /// Closes above the prior close.
    pub advances: usize,
    /// Closes below the prior close.
    pub declines: usize,
    /// Closes exactly equal to the prior close.
    pub unchanged: usize,
    /// `(advances - declines) / (advances + declines) * 100`, 3 decimals.
    /// `None` when nothing moved either way.
    pub net_advance_pct: Option<f64>,
}

/// One completed session's market internals. No label — numbers, denominators
/// and the reasons a number is missing.
#[derive(Clone, Debug, PartialEq)]
pub struct BreadthInternalsSnapshot {
    /// The judged session (the last element of the injected axis).
    pub session: NaiveDate,
    /// Symbols that reached the judged session's A/D (`adv + dec + unc`).
    /// Symbols with no bar that day, with no prior bar, or dropped by the
    /// corporate-action guard are not here; each has its own counter below.
    pub member_count: usize,
    /// The judged session's A/D row.
    pub advance_decline: SessionAdvanceDecline,
    /// `advances / declines`, 3 decimals. `declines == 0` reports `advances`
    /// itself (the `compute_market_breadth` convention, so both axes read on
    /// one scale); both zero is `None`.
    pub advance_decline_ratio: Option<f64>,
    /// Mean `net_advance_pct` over the smoothing window, 3 decimals.
    pub net_advance_pct_ma: Option<f64>,
    /// `params.ad_smoothing_sessions`.
    pub smoothing_sessions: usize,
    /// Sessions in the window that actually had a defined `net_advance_pct`.
    pub smoothing_sessions_used: usize,
    /// Why `net_advance_pct_ma` is absent.
    pub smoothing_blank_reason: Option<BlankReason>,
    /// One row per `params.ma_windows` entry, in that order.
    pub moving_average: Vec<MovingAverageBreadth>,
    /// The new-high/new-low row.
    pub new_high_low: NewHighLowBreadth,
    /// Per-session raw A/D over the smoothing window, ascending.
    pub session_advance_decline: Vec<SessionAdvanceDecline>,
    /// Symbols fed into the panel — the denominator of the denominators.
    pub symbols_seen: usize,
    /// Symbols with no bar on the judged session, dropped from every axis.
    pub absent_at_session: usize,
    /// Symbols with a judged-session bar but no prior-session bar, dropped from
    /// A/D only.
    pub ad_missing_prior: usize,
    /// Symbols dropped from the judged session's A/D by the corporate-action
    /// guard.
    pub ad_corporate_action_suspect: usize,
    /// Symbols the corporate-action guard removed from **at least one** axis.
    pub corporate_action_suspect: usize,
    /// Computation-wide blank reasons, in Python emission order.
    pub blank_reasons: Vec<BlankReason>,
}

/// One value of the flat [`BreadthInternalsSnapshot::to_flat_dict`] record.
#[derive(Clone, Debug, PartialEq)]
pub enum BreadthField {
    /// The `YYYYMMDD` session key, rendered as Python wrote it.
    Session(String),
    /// A count or a window length.
    Count(u64),
    /// A ratio or percentage that may be honestly absent.
    Stat(Option<f64>),
    /// The composed blank-reason strings.
    Reasons(Vec<String>),
}

impl BreadthInternalsSnapshot {
    /// The blank-reason list Python's `to_dict` emits: the computation-wide
    /// reasons first, then the per-axis ones prefixed `ma<window>:`, `nhnl:`
    /// and `smoothing:`.
    pub fn blank_reason_lines(&self) -> Vec<String> {
        let mut out: Vec<String> = self.blank_reasons.iter().map(ToString::to_string).collect();
        for ma in &self.moving_average {
            if let Some(reason) = ma.blank_reason {
                out.push(format!("ma{}:{reason}", ma.window));
            }
        }
        if let Some(reason) = self.new_high_low.blank_reason {
            out.push(format!("nhnl:{reason}"));
        }
        if let Some(reason) = self.smoothing_blank_reason {
            out.push(format!("smoothing:{reason}"));
        }
        out
    }

    /// The port of `BreadthInternalsSnapshot.to_dict` — a flat, deterministic
    /// key order for provenance and cache records.
    ///
    /// The mean-close axes flatten to `above_ma<N>_pct`, the same field name
    /// `BoardContext.above_ma200_pct` uses, so a KR `market_context` null axis
    /// can be filled straight from here.
    pub fn to_flat_dict(&self) -> Vec<(String, BreadthField)> {
        let ad = &self.advance_decline;
        let nhl = &self.new_high_low;
        let mut out: Vec<(String, BreadthField)> = vec![
            (
                "session".to_string(),
                BreadthField::Session(session_key(self.session)),
            ),
            (
                "member_count".to_string(),
                BreadthField::Count(self.member_count as u64),
            ),
            (
                "advances".to_string(),
                BreadthField::Count(ad.advances as u64),
            ),
            (
                "declines".to_string(),
                BreadthField::Count(ad.declines as u64),
            ),
            (
                "unchanged".to_string(),
                BreadthField::Count(ad.unchanged as u64),
            ),
            (
                "advance_decline_ratio".to_string(),
                BreadthField::Stat(self.advance_decline_ratio),
            ),
            (
                "net_advance_pct".to_string(),
                BreadthField::Stat(ad.net_advance_pct),
            ),
            (
                "net_advance_pct_ma".to_string(),
                BreadthField::Stat(self.net_advance_pct_ma),
            ),
            (
                "smoothing_sessions".to_string(),
                BreadthField::Count(self.smoothing_sessions as u64),
            ),
            (
                "smoothing_sessions_used".to_string(),
                BreadthField::Count(self.smoothing_sessions_used as u64),
            ),
        ];
        for ma in &self.moving_average {
            out.push((
                format!("above_ma{}_pct", ma.window),
                BreadthField::Stat(ma.pct),
            ));
            out.push((
                format!("above_ma{}_counted", ma.window),
                BreadthField::Count(ma.counted as u64),
            ));
        }
        out.extend([
            (
                "high_low_window".to_string(),
                BreadthField::Count(nhl.window as u64),
            ),
            (
                "new_high_count".to_string(),
                BreadthField::Count(nhl.new_highs as u64),
            ),
            (
                "new_low_count".to_string(),
                BreadthField::Count(nhl.new_lows as u64),
            ),
            (
                "new_high_low_counted".to_string(),
                BreadthField::Count(nhl.counted as u64),
            ),
            (
                "new_high_pct".to_string(),
                BreadthField::Stat(nhl.new_high_pct),
            ),
            (
                "new_low_pct".to_string(),
                BreadthField::Stat(nhl.new_low_pct),
            ),
            (
                "net_new_high_pct".to_string(),
                BreadthField::Stat(nhl.net_new_high_pct),
            ),
            (
                "nh_nl_ratio".to_string(),
                BreadthField::Stat(nhl.nh_nl_ratio),
            ),
            (
                "symbols_seen".to_string(),
                BreadthField::Count(self.symbols_seen as u64),
            ),
            (
                "absent_at_session".to_string(),
                BreadthField::Count(self.absent_at_session as u64),
            ),
            (
                "ad_missing_prior".to_string(),
                BreadthField::Count(self.ad_missing_prior as u64),
            ),
            (
                "ad_corporate_action_suspect".to_string(),
                BreadthField::Count(self.ad_corporate_action_suspect as u64),
            ),
            (
                "corporate_action_suspect".to_string(),
                BreadthField::Count(self.corporate_action_suspect as u64),
            ),
        ]);
        out.push((
            "blank_reasons".to_string(),
            BreadthField::Reasons(self.blank_reason_lines()),
        ));
        out
    }
}

// ──────────────────────────────── accumulator ────────────────────────────────

/// Folds one symbol at a time into integer counters, so a market-wide panel
/// (thousands of symbols x hundreds of sessions) never has to be resident at
/// once — memory is proportional to the session axis alone.
///
/// Feeding the same symbol twice is ignored the second time: a chunk boundary
/// must not double-count. Callers holding the whole panel already get the same
/// result from [`compute_breadth_internals`].
pub struct BreadthInternalsAccumulator<'a> {
    sessions: Vec<NaiveDate>,
    params: BreadthInternalsParams,
    ca_jump: Option<CaJump<'a>>,
    index: BTreeMap<NaiveDate, usize>,
    anchor: NaiveDate,
    seen: BTreeSet<String>,
    absent: usize,
    ad_missing_prior: usize,
    ad_corporate_action_suspect: usize,
    ca_suspect: usize,
    /// Sessions of the smoothing window; the counters below are parallel to it.
    smoothing_axis: Vec<NaiveDate>,
    adv: Vec<usize>,
    dec: Vec<usize>,
    unc: Vec<usize>,
    /// Parallel to `params.ma_windows`.
    ma_above: Vec<usize>,
    ma_counted: Vec<usize>,
    new_high: usize,
    new_low: usize,
    hl_counted: usize,
}

impl<'a> BreadthInternalsAccumulator<'a> {
    /// Opens an accumulator over an ascending trading-day axis whose **last
    /// element is the judged session**.
    ///
    /// The axis must hold at least two strictly ascending, unique sessions;
    /// Python additionally checked each key was an 8-digit `YYYYMMDD` string,
    /// which [`NaiveDate`] makes a type guarantee.
    pub fn new(
        sessions: &[NaiveDate],
        params: BreadthInternalsParams,
        ca_jump: Option<CaJump<'a>>,
    ) -> Result<BreadthInternalsAccumulator<'a>, KernelError> {
        if sessions.len() < 2 {
            return Err(KernelError::InvalidParameter {
                name: "sessions",
                reason: format!(
                    "must contain at least 2 completed trading days, got {}",
                    sessions.len()
                ),
            });
        }
        if !sessions.windows(2).all(|pair| pair[0] < pair[1]) {
            return Err(KernelError::InvalidParameter {
                name: "sessions",
                reason: "must be strictly ascending and unique".to_string(),
            });
        }
        let index: BTreeMap<NaiveDate, usize> =
            sessions.iter().enumerate().map(|(i, s)| (*s, i)).collect();
        // `sessions.len() >= 2` and `ad_smoothing_sessions >= 1`, so the
        // smoothing window holds at least one session and always ends on the
        // anchor.
        let smoothing = params.ad_smoothing_sessions.min(sessions.len() - 1);
        let smoothing_axis = sessions[sessions.len() - smoothing..].to_vec();
        let anchor = sessions[sessions.len() - 1];
        let ma_len = params.ma_windows.len();
        Ok(BreadthInternalsAccumulator {
            sessions: sessions.to_vec(),
            params,
            ca_jump,
            index,
            anchor,
            seen: BTreeSet::new(),
            absent: 0,
            ad_missing_prior: 0,
            ad_corporate_action_suspect: 0,
            ca_suspect: 0,
            adv: vec![0; smoothing_axis.len()],
            dec: vec![0; smoothing_axis.len()],
            unc: vec![0; smoothing_axis.len()],
            smoothing_axis,
            ma_above: vec![0; ma_len],
            ma_counted: vec![0; ma_len],
            new_high: 0,
            new_low: 0,
            hl_counted: 0,
        })
    }

    /// The injected trading-day axis.
    pub fn sessions(&self) -> &[NaiveDate] {
        &self.sessions
    }

    /// Distinct symbols fed so far.
    pub fn symbols_seen(&self) -> usize {
        self.seen.len()
    }

    /// Folds one symbol's completed daily bars in.
    ///
    /// `bars` is `(session, bar)` pairs; bars outside the axis are ignored, as
    /// are non-positive ones (the Python finite/positive filter — finiteness is
    /// a type guarantee for integer-tick prices, positivity is not). Order does
    /// not matter, because the panel is keyed by the supplied session, and a
    /// repeated session keeps the **last** pair, both exactly as the Python
    /// `by_date` dict behaved.
    ///
    /// Returns [`KernelError::MixedScale`] if the kept bars of one symbol do
    /// not share a price scale — a Rust-side guard with no Python counterpart,
    /// where prices were plain `f64`; without it a raw-tick comparison across
    /// scales would silently compare different units.
    pub fn add(&mut self, symbol: &str, bars: &[(NaiveDate, Bar)]) -> Result<(), KernelError> {
        let guard = self.ca_jump;
        self.add_guarded(symbol, bars, guard)
    }

    /// [`Self::add`] with `guard` in place of the accumulator's own guard, for this
    /// symbol only — a verdict that belongs to one series (the cuts of that symbol's
    /// corporate-action view, [`cut_jump`]) rather than to the market.
    ///
    /// The accumulator's own guard still decides whether the snapshot reports
    /// [`BlankReason::NoCaGuard`]: a caller that judges every symbol with its own
    /// verdict opens the accumulator with the market rule ([`kr_limit_jump`]) so
    /// the report says a guard ran.
    pub fn add_guarded(
        &mut self,
        symbol: &str,
        bars: &[(NaiveDate, Bar)],
        guard: Option<CaJump<'_>>,
    ) -> Result<(), KernelError> {
        if !self.seen.insert(symbol.to_string()) {
            return Ok(());
        }
        let mut by_date: BTreeMap<NaiveDate, Bar> = BTreeMap::new();
        let mut scale: Option<u8> = None;
        for (date, bar) in bars {
            if !self.index.contains_key(date) {
                continue;
            }
            if bar.close().raw() <= 0 || bar.high().raw() <= 0 || bar.low().raw() <= 0 {
                continue;
            }
            match scale {
                None => scale = Some(bar.price_scale()),
                Some(s) if s != bar.price_scale() => {
                    return Err(KernelError::MixedScale {
                        left: s,
                        right: bar.price_scale(),
                    });
                }
                Some(_) => {}
            }
            by_date.insert(*date, *bar);
        }

        let Some(anchor_bar) = by_date.get(&self.anchor).copied() else {
            // No bar that session = not on that day's tape. The prior close is
            // not substituted (principle D).
            self.absent += 1;
            return Ok(());
        };

        self.accumulate_advance_decline(&by_date, guard);

        // Every window is a suffix ending on the anchor, so a clean longest
        // window implies clean shorter ones: check widest first and stop.
        let windows: Vec<usize> = self
            .params
            .ma_windows
            .iter()
            .copied()
            .chain([self.params.high_low_window])
            .collect::<BTreeSet<usize>>()
            .into_iter()
            .rev()
            .collect();
        let mut clean_from: Option<usize> = None;
        for window in &windows {
            if !self.window_dirty(&by_date, *window, guard) {
                clean_from = Some(*window);
                break;
            }
        }
        if clean_from != windows.first().copied() {
            // The widest window is contaminated, so this symbol drops out of at
            // least one axis (out of all of them when `clean_from` is `None`).
            self.ca_suspect += 1;
        }
        let Some(clean_from) = clean_from else {
            return Ok(());
        };

        let ma_windows = self.params.ma_windows.clone();
        for (pos, window) in ma_windows.into_iter().enumerate() {
            if window > clean_from {
                continue;
            }
            self.accumulate_moving_average(&by_date, pos, window, anchor_bar);
        }
        if self.params.high_low_window <= clean_from {
            self.accumulate_new_high_low(&by_date, anchor_bar);
        }
        Ok(())
    }

    // ── per-axis accumulation ────────────────────────────────────────────────

    /// Bars of `by_date` that fall inside the trailing `window` sessions, in
    /// ascending session order.
    fn window_bars(
        &self,
        by_date: &BTreeMap<NaiveDate, Bar>,
        window: usize,
    ) -> Vec<(NaiveDate, Bar)> {
        let start = self.sessions.len().saturating_sub(window);
        self.sessions[start..]
            .iter()
            .filter_map(|s| by_date.get(s).map(|b| (*s, *b)))
            .collect()
    }

    /// Whether a symbol has enough of the window to be counted on it.
    fn window_ok(&self, count: usize, window: usize) -> bool {
        if self.sessions.len() < window {
            // The axis itself is shorter than the window (panel history short).
            return false;
        }
        count as f64 >= self.params.min_window_coverage * window as f64
    }

    /// Whether the injected guard flags a corporate-action discontinuity inside
    /// the window. No guard injected = not dirty (and the fact is reported as
    /// [`BlankReason::NoCaGuard`], never hidden).
    fn window_dirty(
        &self,
        by_date: &BTreeMap<NaiveDate, Bar>,
        window: usize,
        guard: Option<CaJump<'_>>,
    ) -> bool {
        let Some(ca_jump) = guard else {
            return false;
        };
        let series: Vec<(NaiveDate, f64)> = self
            .window_bars(by_date, window)
            .into_iter()
            .map(|(s, b)| (s, to_f64(b.close())))
            .collect();
        !series.is_empty() && ca_jump(&series)
    }

    /// Counts advances/declines on every smoothing-window session, each against
    /// **the session before it on the axis**.
    ///
    /// A symbol with no prior-session bar (new listing, halt) drops out of that
    /// session: a close compared against one from two days ago is not a daily
    /// move. A close-to-close jump the guard calls a basis change (a 2:1 split
    /// reads as -50%) drops out too — counting it would quietly skew A/D by the
    /// number of corporate actions.
    fn accumulate_advance_decline(
        &mut self,
        by_date: &BTreeMap<NaiveDate, Bar>,
        guard: Option<CaJump<'_>>,
    ) {
        for k in 0..self.smoothing_axis.len() {
            let session = self.smoothing_axis[k];
            let Some(i) = self.index.get(&session).copied() else {
                continue;
            };
            let Some(today) = by_date.get(&session).copied() else {
                continue;
            };
            let prior_session = if i >= 1 {
                Some(self.sessions[i - 1])
            } else {
                None
            };
            let prior = prior_session.and_then(|s| by_date.get(&s).copied());
            let (Some(prior_session), Some(prior)) = (prior_session, prior) else {
                if session == self.anchor {
                    self.ad_missing_prior += 1;
                }
                continue;
            };
            if let Some(ca_jump) = guard
                && ca_jump(&[
                    (prior_session, to_f64(prior.close())),
                    (session, to_f64(today.close())),
                ])
            {
                if session == self.anchor {
                    self.ad_corporate_action_suspect += 1;
                }
                continue;
            }
            // One scale per symbol is enforced in `add`, so the raw tick
            // comparison is the exact comparison Python did on the floats.
            let (t, p) = (today.close().raw(), prior.close().raw());
            if t > p {
                self.adv[k] += 1;
            } else if t < p {
                self.dec[k] += 1;
            } else {
                self.unc[k] += 1;
            }
        }
    }

    /// Counts the symbol on one mean-close axis when it covers enough of the
    /// window. The mean is summed left to right over the ascending window, as
    /// Python's `sum(...) / len(...)` did.
    fn accumulate_moving_average(
        &mut self,
        by_date: &BTreeMap<NaiveDate, Bar>,
        pos: usize,
        window: usize,
        anchor_bar: Bar,
    ) {
        let bars = self.window_bars(by_date, window);
        if !self.window_ok(bars.len(), window) {
            return;
        }
        let closes: Vec<f64> = bars.iter().map(|(_, bar)| to_f64(bar.close())).collect();
        let mean_close = sum_py(&closes) / bars.len() as f64;
        self.ma_counted[pos] += 1;
        if to_f64(anchor_bar.close()) > mean_close {
            self.ma_above[pos] += 1;
        }
    }

    /// Counts the symbol on the new-high/new-low axis, comparing the judged
    /// session against the window **excluding** it.
    fn accumulate_new_high_low(&mut self, by_date: &BTreeMap<NaiveDate, Bar>, anchor_bar: Bar) {
        let window = self.params.high_low_window;
        let bars = self.window_bars(by_date, window);
        if !self.window_ok(bars.len(), window) {
            return;
        }
        let prior: Vec<Bar> = bars
            .iter()
            .filter(|(s, _)| *s != self.anchor)
            .map(|(_, b)| *b)
            .collect();
        if prior.is_empty() {
            return;
        }
        self.hl_counted += 1;
        let max_high = prior.iter().map(|b| b.high().raw()).max();
        let min_low = prior.iter().map(|b| b.low().raw()).min();
        if let Some(max_high) = max_high
            && anchor_bar.high().raw() > max_high
        {
            self.new_high += 1;
        }
        if let Some(min_low) = min_low
            && anchor_bar.low().raw() < min_low
        {
            self.new_low += 1;
        }
    }

    // ── output ───────────────────────────────────────────────────────────────

    /// Folds the counters into a snapshot, or `None` when the judged session's
    /// sample is below `min_members` — honest, not `0`.
    pub fn snapshot(&self) -> Option<BreadthInternalsSnapshot> {
        let last = self.smoothing_axis.len().checked_sub(1)?;
        let member_count = self.adv[last] + self.dec[last] + self.unc[last];
        if member_count < self.params.min_members {
            return None;
        }

        let rows: Vec<SessionAdvanceDecline> = (0..self.smoothing_axis.len())
            .map(|k| {
                let (a, d, u) = (self.adv[k], self.dec[k], self.unc[k]);
                let moved = a + d;
                SessionAdvanceDecline {
                    session: self.smoothing_axis[k],
                    advances: a,
                    declines: d,
                    unchanged: u,
                    net_advance_pct: if moved > 0 {
                        Some(round_py((a as f64 - d as f64) / moved as f64 * 100.0, 3))
                    } else {
                        None
                    },
                }
            })
            .collect();
        let today = rows[last];

        // A day with no decliners has an undefined ratio, so the KR
        // `compute_market_breadth` convention is reused (report `advances`), to
        // keep both axes on one scale.
        let advance_decline_ratio = if today.declines > 0 {
            Some(round_py(today.advances as f64 / today.declines as f64, 3))
        } else if today.advances > 0 {
            Some(today.advances as f64)
        } else {
            None
        };

        let usable: Vec<f64> = rows.iter().filter_map(|r| r.net_advance_pct).collect();
        let (net_advance_pct_ma, smoothing_blank_reason) =
            if usable.len() < self.params.ad_smoothing_sessions {
                (
                    None,
                    Some(BlankReason::SmoothingWindowShort {
                        used: usable.len(),
                        required: self.params.ad_smoothing_sessions,
                    }),
                )
            } else {
                (
                    Some(round_py(sum_py(&usable) / usable.len() as f64, 3)),
                    None,
                )
            };

        let moving_average: Vec<MovingAverageBreadth> = (0..self.params.ma_windows.len())
            .map(|pos| self.moving_average_row(pos))
            .collect();
        let new_high_low = self.new_high_low_row();

        let mut blank_reasons: Vec<BlankReason> = Vec::new();
        if self.ad_missing_prior > 0 {
            blank_reasons.push(BlankReason::AdNoPriorSession {
                symbols: self.ad_missing_prior,
            });
        }
        if self.ad_corporate_action_suspect > 0 {
            blank_reasons.push(BlankReason::AdCorporateAction {
                symbols: self.ad_corporate_action_suspect,
            });
        }
        if self.ca_jump.is_none() {
            blank_reasons.push(BlankReason::NoCaGuard);
        }
        let required = self.params.required_sessions();
        if self.sessions.len() < required {
            blank_reasons.push(BlankReason::WindowSessionsShort {
                sessions: self.sessions.len(),
                required,
            });
        }

        Some(BreadthInternalsSnapshot {
            session: self.anchor,
            member_count,
            advance_decline: today,
            advance_decline_ratio,
            net_advance_pct_ma,
            smoothing_sessions: self.params.ad_smoothing_sessions,
            smoothing_sessions_used: usable.len(),
            smoothing_blank_reason,
            moving_average,
            new_high_low,
            session_advance_decline: rows,
            symbols_seen: self.seen.len(),
            absent_at_session: self.absent,
            ad_missing_prior: self.ad_missing_prior,
            ad_corporate_action_suspect: self.ad_corporate_action_suspect,
            corporate_action_suspect: self.ca_suspect,
            blank_reasons,
        })
    }

    fn moving_average_row(&self, pos: usize) -> MovingAverageBreadth {
        let window = self.params.ma_windows[pos];
        let counted = self.ma_counted[pos];
        let above = self.ma_above[pos];
        if counted < self.params.min_members {
            return MovingAverageBreadth {
                window,
                above,
                counted,
                pct: None,
                blank_reason: Some(BlankReason::SubMinMembers {
                    counted,
                    required: self.params.min_members,
                }),
            };
        }
        MovingAverageBreadth {
            window,
            above,
            counted,
            pct: Some(pct(above, counted)),
            blank_reason: None,
        }
    }

    fn new_high_low_row(&self) -> NewHighLowBreadth {
        let window = self.params.high_low_window;
        let counted = self.hl_counted;
        let (nh, nl) = (self.new_high, self.new_low);
        if counted < self.params.min_members {
            return NewHighLowBreadth {
                window,
                new_highs: nh,
                new_lows: nl,
                counted,
                new_high_pct: None,
                new_low_pct: None,
                net_new_high_pct: None,
                nh_nl_ratio: None,
                blank_reason: Some(BlankReason::SubMinMembers {
                    counted,
                    required: self.params.min_members,
                }),
            };
        }
        NewHighLowBreadth {
            window,
            new_highs: nh,
            new_lows: nl,
            counted,
            new_high_pct: Some(pct(nh, counted)),
            new_low_pct: Some(pct(nl, counted)),
            net_new_high_pct: Some(round_py(
                (nh as f64 - nl as f64) / counted as f64 * 100.0,
                3,
            )),
            nh_nl_ratio: if nh + nl > 0 {
                Some(round_py(nh as f64 / (nh + nl) as f64, 4))
            } else {
                None
            },
            blank_reason: None,
        }
    }
}

/// Market-wide panel plus a trading-day axis → one snapshot, or `None` when the
/// sample is below `min_members`.
///
/// `panel` is `(symbol, bars)`; `sessions` is the ascending trading-day axis
/// whose **last element is the judged session** (the calendar belongs to the
/// caller). A slice rather than a map keeps the fold order explicit — the
/// counters are integer adds and therefore order-independent, but a fixture
/// that reads the same way twice is worth more than the convenience of a hash
/// map.
pub fn compute_breadth_internals(
    panel: &[(&str, &[(NaiveDate, Bar)])],
    sessions: &[NaiveDate],
    params: BreadthInternalsParams,
    ca_jump: Option<CaJump<'_>>,
) -> Result<Option<BreadthInternalsSnapshot>, KernelError> {
    let mut accumulator = BreadthInternalsAccumulator::new(sessions, params, ca_jump)?;
    for (symbol, bars) in panel {
        accumulator.add(symbol, bars)?;
    }
    Ok(accumulator.snapshot())
}

// ──────────────────────────────── helpers ────────────────────────────────────

/// Python `_pct`: `numerator / denominator * 100`, rounded to 3 decimals.
fn pct(numerator: usize, denominator: usize) -> f64 {
    round_py(numerator as f64 / denominator as f64 * 100.0, 3)
}

/// The `YYYYMMDD` key Python used as its session identifier.
fn session_key(date: NaiveDate) -> String {
    date.format("%Y%m%d").to_string()
}

/// CPython's built-in `sum()` over floats.
///
/// Since 3.12 that is **not** naive left-to-right addition: the float fast path
/// of `builtin_sum_impl` runs the Kahan-Babuska-Neumaier compensated sum and
/// returns `f_result + c`. The difference is load-bearing here — the ten
/// `net_advance_pct` values of the 260-session fixture sum to `82.145` under
/// compensation and `82.14500000000001` without, which rounds to `8.214` and
/// `8.215` respectively (measured 2026-09-20, CPython 3.12.10).
///
/// It is also not `math.fsum`: `quant::numeric::fsum` is Shewchuk's exact
/// expansion, a different function that merely agrees on most inputs. The
/// Python original calls the built-in, so this port does too.
pub(crate) fn sum_py(values: &[f64]) -> f64 {
    let mut total = 0.0_f64;
    let mut compensation = 0.0_f64;
    for &value in values {
        let t = total + value;
        if total.abs() >= value.abs() {
            compensation += (total - t) + value;
        } else {
            compensation += (value - t) + total;
        }
        total = t;
    }
    total + compensation
}

/// Python `round(value, ndigits)` for a float.
///
/// CPython rounds the *decimal* expansion of the double, half to even
/// (`_Py_dg_dtoa`). `(x * 10^n).round_ties_even() / 10^n` is a different
/// function: the scaling multiply can itself round `x` across a tie boundary
/// and the divide rounds a second time. Formatting at a fixed precision and
/// parsing back reproduces CPython bit for bit, because Rust's `{:.N}` also
/// emits the correctly rounded, ties-to-even decimal.
pub(crate) fn round_py(value: f64, ndigits: usize) -> f64 {
    let text = format!("{value:.ndigits$}");
    // `text` is the fixed-precision rendering of an `f64`, i.e. always a valid
    // decimal literal, so this parse cannot fail. The unreachable arm returns
    // the input unrounded rather than a fabricated constant: if the invariant
    // above ever broke, the value would lose precision, never become `0`.
    text.parse::<f64>().unwrap_or(value)
}

#[cfg(test)]
mod log_return_jump_tests {
    use super::*;

    fn s(closes: &[f64]) -> Vec<(NaiveDate, f64)> {
        let start = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        closes
            .iter()
            .enumerate()
            .map(|(i, c)| (start + chrono::Duration::days(i as i64), *c))
            .collect()
    }

    /// The US screen's rule: `|ln(c/p)| >= 0.4` between adjacent positive closes; a non-positive
    /// close breaks the chain.
    #[test]
    fn matches_has_corporate_action_jump() {
        assert!(log_return_jump(&s(&[100.0, 50.0]), 0.4)); // 2:1 split, ln 2 = 0.693
        assert!(!log_return_jump(&s(&[100.0, 70.0]), 0.4)); // ln(0.7) = -0.357
        assert!(!log_return_jump(&s(&[100.0, 0.0, 50.0]), 0.4)); // chain broken by the zero
        assert!(log_return_jump(&s(&[100.0, 0.0, 50.0, 100.0]), 0.4));
        assert!(!log_return_jump(&s(&[]), 0.4));
    }
}
