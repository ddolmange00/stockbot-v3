//! Closed grammars of the `position_policy` and `exit_policy` bodies
//! (`plan/S8.md` §D; `STRATEGY.md` §3-2b, §3-5, §7-1, §7-2).
//!
//! # A grammar belongs to the policy definition
//!
//! A registered position or exit [`PolicySpec`] carries its [`PolicyGrammar`]
//! and, in `defaults`, a value for every key of that grammar (the builtin
//! values and their sources are in [`crate::registry::policy`]). The compiler
//! never matches a policy id: the pin stage 3 made at `policy_ref` selects the
//! spec, and the spec's grammar is the one applied. A new policy of an existing
//! grammar (Tier B) is a registration —
//! [`PolicyRegistry::register`](crate::registry::policy::PolicyRegistry::register)
//! refuses a grammar that does not fit the spec's kind and defaults that do not
//! read; a new grammar is code.
//!
//! # What each stage does
//!
//! * `SEMANTIC_INVARIANTS` (stage 6, [`resolved_policy_reading`]) — a body key
//!   the grammar does not declare is refused; the package's position grammar,
//!   exit grammar, capital kind and stop coordinate must be a row of the
//!   compatibility table below; the body read over the pinned defaults must
//!   meet every type, range and cross-key rule.
//! * `EXPAND_DEFAULTS` (stage 7) — each body enters the normalized IR with
//!   every key of its grammar: the declared value, else the pinned default.
//!   `STRATEGY.md` §3-5 ② holds the IR to "완전 전개 · 숨은 기본값 = 0", so the
//!   IR states every value a runtime uses.
//! * [`position_policy_params`] and [`exit_policy_priority`] read the IR alone:
//!   every key must be there, and nothing is filled in.
//!
//! # [`PositionGrammar::Swing`] (`STRATEGY.md` §7-1 grid)
//!
//! | key | type · range |
//! |---|---|
//! | `tp1_r` | R, `0 < v ≤ 10`, `< tp2_r` |
//! | `tp1_fraction` | fraction of the open lot, `0 < v < 1` |
//! | `tp2_r` | R, `0 < v ≤ 10`, `> tp1_r` |
//! | `tp2_fraction` | fraction of the remainder (§7-1 "잔여 50%"), `0 < v ≤ 1` |
//! | `trail_r` | R, `0 < v ≤ 10` |
//! | `chandelier_atr` | ATR multiple, `0 < v ≤ 10` |
//! | `stop_rule` | `RAISE_ONLY` only |
//! | `breakeven_fallback_mfe_r` | R, `0 < v ≤ 10` |
//! | `time_stop_stall_bars` | integer, `1 ≤ v ≤ 100` |
//! | `holding_limit_trading_days` | integer, `1 ≤ v ≤ 250` |
//! | `giveback_arm_r` | R, `0 < v ≤ 10` |
//! | `giveback_frac` | fraction of the excursion, `0 < v < 1` |
//! | `structure_arm_r` | R, `0 < v ≤ 10` |
//! | `structure_stop_below` | fraction of the level, `0 < v ≤ 0.08` |
//! | `breakeven_lock_r` | R, `0 ≤ v < breakeven_fallback_mfe_r` |
//! | `runner_structure_buffer_atr_mult` | ATR multiple, `0 < v ≤ 10` |
//! | `reverse_signal_min_mfe_r` | R, `0 < v ≤ 10` |
//! | `reverse_signal_min_axes` | integer, `1 ≤ v ≤ 4` |
//! | `time_stop_min_mfe_r` | R, `0 < v ≤ 10` |
//! | `trail_defer_danger_r` | R, `0 < v ≤ 10` |
//! | `tp1_anchor` | `r_multiple` or `structure_target` (the `stock-position` `Tp1Anchor` codes) |
//!
//! The bounds keep a rung from being switched off by its own parameter:
//!
//! * R `≤ 10` and ATR `≤ 10` — the widest distances the canon names are TP2
//!   3.0R (§3-2b S04) and the 3.0 ATR chandelier; ten is a ceiling that keeps a
//!   rung reachable. `[U]` prior (lead-adopted, 2026-09-24).
//! * `time_stop_stall_bars ≤ 100` and `holding_limit_trading_days ≤ 250` (about
//!   one trading year; §7-1 names 60) — `[U]` priors, same reason.
//! * `structure_stop_below ≤ 0.08` — the SWING stop-width cap of `STRATEGY.md`
//!   §6.
//! * `reverse_signal_min_axes ≤ 4` — the exit forecast has at most four axes
//!   (`stockbot/position/exit_forecast.py` "축 ≤4"); a larger count is never met.
//! * `> 0` wherever zero switches a rung off: `time_stop_min_mfe_r = 0` never
//!   fires (`MFE < 0` is impossible), `reverse_signal_min_mfe_r = 0` refuses
//!   every reverse exit, a zero arm arms at entry.
//! * `tp1_fraction < 1` — TP2 takes a fraction of what TP1 leaves; `giveback_frac
//!   < 1` — handing back the whole excursion is the break-even stop, not this
//!   rung.
//! * `tp1_r < tp2_r` — the ladder is ordered; `breakeven_lock_r <
//!   breakeven_fallback_mfe_r` — the lock sits below the excursion that arms it,
//!   or the raise-only stop would jump above the price that armed it.
//!
//! # [`PositionGrammar::SwingV2`] (`STRATEGY.md` §4-1 J · K)
//!
//! Every [`PositionGrammar::Swing`] key with its range, then eight more
//! (`SWING_PM_V2`):
//!
//! | key | type · range | §4-1 |
//! |---|---|---|
//! | `pyramid_arm_mfe_r` | R, `0 < v ≤ 10` | J "arm MFE 1.0R" |
//! | `pyramid_max_adds` | integer, `1 ≤ v ≤ 3` | J "최대 3회" — "리듀서의 최대 3회는 안전 상한으로 남고 패키지는 그 이하만 선언" |
//! | `pyramid_size_ratio` | fraction of the previous leg, `0 < v < 1` | J "직전 leg ×0.5" — an add never matches its previous leg |
//! | `pyramid_conviction_min` | exit-forecast score, `0 < v ≤ 3` | J "conviction 문턱 1.2"; `3` is the forecast's score clamp, above it nothing is ever `ADD` |
//! | `focus_band_atr` | ATR multiple, `0 < v ≤ 10` | K "근접폭 … 초기값 0.3 ATR [U]" |
//! | `anticipatory_observation_tf` | a timeframe code, `= entry.trigger_tf` | K "① … 관측 단위 … 패키지 선언" |
//! | `anticipatory_confirm_bars` | integer, `1 ≤ v ≤ 100` | K "M15 종가 3개" |
//! | `anticipatory_rvol_min` | RVOL multiple, `0 < v ≤ 10` | K "RVOL ≥ 1.5" |
//!
//! `anticipatory_observation_tf` must be the package's `entry.trigger_tf`:
//! the runner evaluates ① on the closed bars the §7-1 lattice runs on and on
//! no other series yet, so another unit is a semantic this build cannot
//! execute (`STRATEGY.md` §3-5 "미지원 execution semantic" — refused, not run
//! on the wrong bars). `SWING_PM_V1` is not changed by any of this: a package
//! pinned to it reads, expands and fingerprints exactly as before, and its
//! runtime keeps `STRATEGY.md` §7-1's literals for ⑥.5 and ①.
//!
//! # [`PositionGrammar::SwingV3`] (`STRATEGY.md` §4-1 X·H, PLAN STR-27)
//!
//! Every [`PositionGrammar::SwingV2`] key with its range, then five more
//! (`SWING_PM_V3` — the invalidation line `X` and the hard stop `H` one
//! package declares for its stop, ladder and early exits alike):
//!
//! | key | type · range | §4-1 |
//! |---|---|---|
//! | `hard_stop_cushion_atr` | ATR multiple, `0 < v ≤ 10` | H "X − 쿠션 … 초기값 0.5 ATR [U]" — `H < X` strictly, so zero is refused |
//! | `invalidation_confirm_tf` | `D1` only | 확인 이탈 "기본 D1 종가 1개 [U]": the closing judgement is the one series this build confirms on (another unit = 미지원 execution semantic) |
//! | `invalidation_confirm_bars` | integer, `1 ≤ v ≤ 5` | 확인 "봉 수" [U] — closes in a row under `X` |
//! | `invalidation_confirm_buffer_bps` | integer bp of `X`, `0 ≤ v ≤ 500` | "확인 버퍼 bp" [U]; the close must be under `X × (1 − v/10 000)` |
//! | `stop_width_cap_pct` | percent of the anchor, `0 < v ≤ 20` | "STOP_TOO_WIDE … (진입 앵커 − H) 기준, 상한은 패키지 선언(초기값 8%)" |
//!
//! A `SWING_PM_V3` package is the §4-1 model as a whole, so stage 6 holds it
//! to the policies that implement the rest of it (module doc,
//! "Compatibility"): its scenario factory is one of
//! [`X_MODEL_SCENARIO_FACTORIES`] — the breakout's
//! [`X_MODEL_SCENARIO_FACTORY`](crate::registry::policy::X_MODEL_SCENARIO_FACTORY)
//! or the setups' `SETUP_SCENARIO_FACTORY_V1` (both read
//! `hard_stop_cushion_atr` to place `H`) — its tranche policy
//! one of [`X_MODEL_TRANCHES`] and its loss definition [`X_MODEL_LOSS_DEFINITION`] —
//! and none of them may be pinned without it. `SWING_PM_V1`/`V2` packages
//! read, expand and fingerprint as before.
//!
//! # [`PositionGrammar::Accumulate`] (`STRATEGY.md` §7-2)
//!
//! | key | type · range |
//! |---|---|
//! | `stop_rule` | `NONE` only |
//! | `review_days` | **calendar** days (§7-2 "90일"), `1 ≤ v ≤ 365` — a review after the 12-month hard review is none |
//! | `hard_review_months` | exactly `12`: the exit rung is spelled `HARD_REVIEW_12M` (§7-2 ④), so another count is another policy |
//! | `trim_growth_threshold_pct` | percent, `> 0` |
//! | `trim_to_pct` | percent, `0 < v ≤ 100` |
//! | `forbidden_sell_inputs` | exactly `PORTFOLIO_RANK` and `AVG_PRICE`, any order |
//! | `deferred_tranche_catchup` | `NONE_REPLAN` only |
//!
//! The one-value keys are safety invariants stated as grammar: a swing stop
//! that may be lowered, a sell decision that reads the portfolio rank or the
//! average price, and deferred tranches bought in bulk are each a refusal, not
//! a tunable.
//!
//! # Exit grammars
//!
//! One key, `priority_order`, which must be the grammar's canonical order
//! ([`ExitPriority::order`]): [`ExitPriority::StructureFirst`] is the §7-1
//! branch priority ① `EXITED` … ⑧ `TIME_STOP`, [`ExitPriority::Accumulate`] the
//! §7-2 exit reasons ①–④.
//!
//! # [`PositionGrammar::SwingLadder`] (`STRATEGY.md` §7, owner 2026-10-06, PLAN STR-28)
//!
//! `SWING_PM_V4` — no holding-time rung and no take-profit rung: the stop is
//! raised to the chart's structure and a winner is added to only after its
//! structure confirms. The body keeps the `SWING_PM_V3` keys that still mean
//! something (the ③.42 reverse signal, the §4-1 J size and depth of an add,
//! the §4-1 K focus and ①, the §4-1 X·H model) and adds the ladder's:
//!
//! | key | range | §7 |
//! |---|---|---|
//! | `ladder_pivot_bars` | integer, `1 ≤ v ≤ 5` | 확정 저점 = a completed bar whose low is under the `v` lows before and after it |
//! | `ladder_cushion_atr` | ATR multiple, `0 < v ≤ 10` | stage 2: the stop under a daily higher low by this many D1 ATR(14) |
//! | `ladder_intraday_tf` | `M30` or `H1` | stage 1: the intraday series whose confirmed low lifts the stop to break-even only |
//! | `ladder_breakeven_fallback_mfe_r` | R, `0 < v ≤ 10` | stage 1′: break-even once MFE reaches it while no daily higher low exists |
//! | `ladder_breakeven_cost_bps` | integer bp of the average, `0 ≤ v ≤ 500` | break-even = average + this round trip |
//! | `pyramid_overheat_atr` | ATR multiple, `0 < v ≤ 10` | §7-1b: no add while the D1 close is above EMA20 + this many ATR |
//!
//! `pyramid_size_ratio` is at most `0.5` here (the reducer refuses an add
//! larger than half the previous leg). A `SWING_PM_V4` package is the §4-1
//! model as well (its scenario factory, tranche and loss definition, as
//! `SWING_PM_V3`) and its exit order is [`ExitPriority::StructureLadder`].
//!
//! # [`PositionGrammar::SwingLadderProfile`] (`STRATEGY.md` §4-1 사다리 프로필, 정민님 2026-10-12)
//!
//! `SWING_PM_V5` — every `SWING_PM_V4` key with its range, then the **ladder
//! profile** a package declares for some of its setup pairs
//! (`plan/impl/STR-31-setups.md` v1.15 §4 'C3 profile'): a governed pair enters
//! by a planned rising-quantity ladder sized by a planned loss instead of the
//! 1R, under its own stop-width and notional caps. Pairs the profile does not
//! govern keep the package's paths. The body carries exactly one profile.
//!
//! | key | type · range | §4-1 |
//! |---|---|---|
//! | `ladder_profile_pairs` | array of `"<SETUP>:<Tn>"` (a [`SETUP_TIMINGS`] pair, `Tn` its timing code's head), `1..=12` items, each once (정민님 §19 ⑤: every PB-PULL T4 pair of a package) | the pairs it governs |
//! | `ladder_profile_markets` | array of `KR` / `US`, `1..=2` items, each once | the markets it governs |
//! | `ladder_profile_amount_weights` | array of integers `1 ≤ v ≤ 10`, `1..=3` items | money per leg, top to bottom (the host planner sizes 2:1:1 whatever is declared — `PROFILE_LADDER_WEIGHTS`, 정민님 2026-10-25; the packages' `[1, 2, 2]` moves to `[2, 1, 1]` in their next versions, FIX-1025 C6(d)) |
//! | `ladder_profile_loss_pct` | percent of the sizing base, `0 < v ≤ 10` | planned loss L at `H` with every leg filled at plan |
//! | `ladder_profile_stop_width_cap_pct` | percent of the anchor, `0 < v ≤ 50` | the pair's `STOP_TOO_WIDE` cap (정민님 ④ "50퍼 밑 지지선은 의미 없음" = the ceiling) |
//! | `ladder_profile_notional_cap_pct` | percent of the sizing base, `0 < v ≤ 100` | the whole ladder's planned notional |
//! | `ladder_profile_min_leg_gap_atr` | ATR multiple, `0 ≤ v ≤ 10` | a geometry leg nearer than this to the leg above is re-placed deeper (half-way, quarter, the first tick above `X`) before it is dropped (`swing_ladder::spaced_profile_prices`); a band leg is dropped, the deepest first |
//! | `ladder_profile_leg_ttl_sessions` | integer, `1 ≤ v ≤ 60` | trading days a leg lives after leg 1's fill while `X` holds |
//! | `ladder_profile_entry_hold` | `ON` or `OBSERVE` | the T4 entry hold (STR-31 v1.15-b) holds leg 1 (`ON`) or only records its verdict |
//! | `ladder_profile_hold_zone_atr` | ATR multiple, `0 < v ≤ 10` | the hold's approach zone above `E` |
//!
//! The profile's numbers are package keys, so changing one is a new package
//! version (a new trial, `STRATEGY.md` §11); its canonical text enters the
//! fingerprint's PM axis like every other key. A `SWING_PM_V5` package is the
//! §4-1 model and its exit order is [`ExitPriority::StructureLadder`], as
//! `SWING_PM_V4`.
//!
//! # [`PositionGrammar::SwingLadderShape`] (`plan/impl/FLOW-1018.md` §1-9, the V6 package round)
//!
//! `SWING_PM_V6` — `SWING_PM_V5` with the profile reduced to its **shape**: `ladder_profile_pairs`,
//! `_markets`, `_amount_weights`, `_stop_width_cap_pct`, `_notional_cap_pct`, `_min_leg_gap_atr`
//! and `_leg_ttl_sessions` as `SWING_PM_V5` reads them. Its planned loss is the setup type table's
//! (T-III, `SETUP_TYPE_RISK_TIERS_V1` — FLOW-1018 §1-4): a `SWING_PM_V6` package pins that risk
//! budget ([`CompileError::PolicyIncompatible`] on `capital_policy.risk_budget_policy_ref`
//! otherwise). Its T4 entry hold is the package's `[entry] t4_hold` (every T4 pair of the
//! package, both markets — one owner, `ir::NormalizedEntry::t4_hold`), not the profile's. The
//! `SWING_PM_V5` keys stay readable for the versions published under them.
//!
//! # Compatibility (stage 6)
//!
//! | position grammar | capital kind | stop coordinate | exit grammar |
//! |---|---|---|---|
//! | [`PositionGrammar::Swing`], [`PositionGrammar::SwingV2`], [`PositionGrammar::SwingV3`] | `RISK_BASED` | declared | [`ExitPriority::StructureFirst`] |
//! | [`PositionGrammar::SwingLadder`], [`PositionGrammar::SwingLadderProfile`], [`PositionGrammar::SwingLadderShape`] | `RISK_BASED` | declared | [`ExitPriority::StructureLadder`] |
//! | [`PositionGrammar::Accumulate`] | `TARGET_WEIGHT` | `NONE` | [`ExitPriority::Accumulate`] |
//!
//! Any other pairing is [`CompileError::PolicyIncompatible`]: swing
//! management sizes and trails in R, which needs a risk-based 1R and a price
//! stop; accumulation has neither (`STRATEGY.md` §7-2 "stop 이 없으므로 … 1R 식을
//! 쓰지 않는다").
//!
//! The §4-1 model is one unit: [`PositionGrammar::SwingV3`] (or
//! [`PositionGrammar::SwingLadder`]) ⇔ exactly one scenario factory, one of
//! [`X_MODEL_SCENARIO_FACTORIES`] ⇔ one of the tranche policies [`X_MODEL_TRANCHES`] ⇔
//! the loss definition [`X_MODEL_LOSS_DEFINITION`] — all of them or none, else
//! [`CompileError::PolicyIncompatible`] on the axis that breaks it
//! (`scenario.policy_refs`, `capital_policy.tranche_policy_ref`,
//! `capital_policy.loss_definition_ref`). Which of the two factories a package
//! pins is its discovery rule's to decide
//! (`registry::policy::check_discovery_fit`).
//!
//! # Exact values
//!
//! Every dimensionless value — R and ATR multiples, fractions, percents — is an
//! integer count of millionths of one (`_ppm`): `0.25` is `250_000`, `3.0` R is
//! `3_000_000`, `15` % is `150_000`. No `f64` leaves this module and none is
//! computed with: a TOML float is read through its shortest round-trip decimal
//! spelling (Rust's `Display`), digit by digit, and a value finer than one
//! millionth (a percent: than 1/10 000) is refused, never rounded here. The TOML
//! parser, however, already stored the float as the nearest `f64`: a literal of
//! at most 15 significant digits comes back as itself, a longer one as the
//! decimal of that nearest `f64` (`0.2500000000000000001` reads as `0.25`).
//! That rounding is the parser's. Stage 8 re-spells `_r`, `_atr`, `_mult` and
//! `_pct` values as floats ([`crate::units`]); both spellings read to the same
//! integer.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use stock_data::screen::setups::{SETUP_TIMINGS, Timing};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;

use crate::error::CompileError;
use crate::expand::NONE_SENTINEL;
use crate::ir::{NormalizedStrategyIr, OpenSection, RawCapitalPolicy, ResolvedPackage};
use crate::registry::policy::{
    PolicyKind, PolicyRef, PolicySpec, X_MODEL_LOSS_DEFINITION, X_MODEL_SCENARIO_FACTORIES,
    X_MODEL_TRANCHES,
};
use crate::schema::render;

/// Millionths in one: the denominator of every `_ppm` value.
pub const PPM: u32 = 1_000_000;

/// The key that selects a body's grammar.
const POLICY_REF: &str = "policy_ref";
const POSITION_SECTION: &str = "position_policy";
const EXIT_SECTION: &str = "exit_policy";
/// The one key of an exit grammar.
const PRIORITY_ORDER: &str = "priority_order";

/// Decimal places a ppm value carries.
const PPM_DIGITS: u32 = 6;
/// Decimal places a percent carries: percent × 10 000 = ppm.
const PERCENT_DIGITS: u32 = 4;

/// The reducer's ceiling on ⑥.5 adds (`stock-position` `MAX_PYRAMID_ADDS`):
/// a package declares this many or fewer (`STRATEGY.md` §4-1 J).
const MAX_PYRAMID_ADDS: u32 = 3;
/// Ceiling of `pyramid_conviction_min`: the exit forecast's score clamp
/// (`stock-position` `ExitForecastParams::score_clip` = 3.0), in ppm.
const MAX_CONVICTION_PPM: u32 = 3 * PPM;
/// Ceiling of `anticipatory_confirm_bars` (`[U]` prior, as `time_stop_stall_bars`).
const MAX_CONFIRM_BARS: u32 = 100;
/// Ceiling of `invalidation_confirm_bars` (`[U]` prior): a week of closes.
const MAX_INVALIDATION_CONFIRM_BARS: u32 = 5;
/// Ceiling of `invalidation_confirm_buffer_bps` (`[U]` prior): 5 % of `X`.
const MAX_INVALIDATION_BUFFER_BPS: u32 = 500;
/// Ceiling of `stop_width_cap_pct`, in ppm (`[U]` prior): 20 % of the anchor.
const MAX_STOP_WIDTH_CAP_PPM: u32 = 200_000;

/// Ceiling of every R multiple: 10 R (module doc, `[U]` prior).
const MAX_R_PPM: u32 = 10 * PPM;
/// Ceiling of every ATR multiple: 10 ATR (module doc, `[U]` prior) — `entry.t4_hold_zone_atr`'s
/// too (`schema.rs`).
pub(crate) const MAX_ATR_PPM: u32 = 10 * PPM;
/// `structure_stop_below` ceiling: the §6 SWING stop-width cap, 8 %.
const MAX_STOP_BELOW_PPM: u32 = 80_000;
/// `time_stop_stall_bars` ceiling (`[U]` prior).
const MAX_STALL_BARS: u32 = 100;
/// `holding_limit_trading_days` ceiling, about one trading year (`[U]` prior).
const MAX_HOLDING_TRADING_DAYS: u32 = 250;
/// `reverse_signal_min_axes` ceiling: the exit forecast has at most four axes.
const MAX_FORECAST_AXES: u32 = 4;
/// `ladder_pivot_bars` ceiling (`[U]` prior): a week of bars each side.
const MAX_PIVOT_BARS: u32 = 5;
/// `ladder_breakeven_cost_bps` ceiling (`[U]` prior): 5 % of the average.
const MAX_BREAKEVEN_COST_BPS: u32 = 500;
/// `pyramid_size_ratio` ceiling under `SWING_PM_V4`: the reducer refuses an
/// add above half the previous leg.
const MAX_LADDER_SIZE_RATIO_PPM: u32 = PPM / 2;
/// `review_days` ceiling: the 12-month hard review, in calendar days.
const MAX_REVIEW_DAYS: u32 = 365;
/// The one `hard_review_months` value, bound to the `HARD_REVIEW_12M` rung.
const HARD_REVIEW_MONTHS: u32 = 12;

/// The `SWING` keys, in reading order: the ten a package declares in its
/// §3-2b row, then the eleven of the rest of the §7-1 grid.
const SWING_KEYS: [&str; 21] = [
    "tp1_r",
    "tp1_fraction",
    "tp2_r",
    "tp2_fraction",
    "trail_r",
    "chandelier_atr",
    "stop_rule",
    "breakeven_fallback_mfe_r",
    "time_stop_stall_bars",
    "holding_limit_trading_days",
    "giveback_arm_r",
    "giveback_frac",
    "structure_arm_r",
    "structure_stop_below",
    "breakeven_lock_r",
    "runner_structure_buffer_atr_mult",
    "reverse_signal_min_mfe_r",
    "reverse_signal_min_axes",
    "time_stop_min_mfe_r",
    "trail_defer_danger_r",
    "tp1_anchor",
];

/// The `ACCUMULATE` keys, in reading order.
const ACC_KEYS: [&str; 7] = [
    "stop_rule",
    "review_days",
    "hard_review_months",
    "trim_growth_threshold_pct",
    "trim_to_pct",
    "forbidden_sell_inputs",
    "deferred_tranche_catchup",
];

/// The `SWING_V2` keys, in reading order: every `SWING` key, then §4-1 J
/// (pyramiding) and K (focus, ①).
const SWING_V2_KEYS: [&str; 29] = [
    "tp1_r",
    "tp1_fraction",
    "tp2_r",
    "tp2_fraction",
    "trail_r",
    "chandelier_atr",
    "stop_rule",
    "breakeven_fallback_mfe_r",
    "time_stop_stall_bars",
    "holding_limit_trading_days",
    "giveback_arm_r",
    "giveback_frac",
    "structure_arm_r",
    "structure_stop_below",
    "breakeven_lock_r",
    "runner_structure_buffer_atr_mult",
    "reverse_signal_min_mfe_r",
    "reverse_signal_min_axes",
    "time_stop_min_mfe_r",
    "trail_defer_danger_r",
    "tp1_anchor",
    "pyramid_arm_mfe_r",
    "pyramid_max_adds",
    "pyramid_size_ratio",
    "pyramid_conviction_min",
    "focus_band_atr",
    "anticipatory_observation_tf",
    "anticipatory_confirm_bars",
    "anticipatory_rvol_min",
];

/// The `SWING_V3` keys, in reading order: every `SWING_V2` key, then §4-1
/// X·H (module doc).
const SWING_V3_KEYS: [&str; 34] = [
    "tp1_r",
    "tp1_fraction",
    "tp2_r",
    "tp2_fraction",
    "trail_r",
    "chandelier_atr",
    "stop_rule",
    "breakeven_fallback_mfe_r",
    "time_stop_stall_bars",
    "holding_limit_trading_days",
    "giveback_arm_r",
    "giveback_frac",
    "structure_arm_r",
    "structure_stop_below",
    "breakeven_lock_r",
    "runner_structure_buffer_atr_mult",
    "reverse_signal_min_mfe_r",
    "reverse_signal_min_axes",
    "time_stop_min_mfe_r",
    "trail_defer_danger_r",
    "tp1_anchor",
    "pyramid_arm_mfe_r",
    "pyramid_max_adds",
    "pyramid_size_ratio",
    "pyramid_conviction_min",
    "focus_band_atr",
    "anticipatory_observation_tf",
    "anticipatory_confirm_bars",
    "anticipatory_rvol_min",
    "hard_stop_cushion_atr",
    "invalidation_confirm_tf",
    "invalidation_confirm_bars",
    "invalidation_confirm_buffer_bps",
    "stop_width_cap_pct",
];

/// The `SWING_PM_V4` keys, in reading order (module doc,
/// [`PositionGrammar::SwingLadder`]).
const SWING_LADDER_KEYS: [&str; 20] = [
    "stop_rule",
    "reverse_signal_min_mfe_r",
    "reverse_signal_min_axes",
    "pyramid_max_adds",
    "pyramid_size_ratio",
    "focus_band_atr",
    "anticipatory_observation_tf",
    "anticipatory_confirm_bars",
    "anticipatory_rvol_min",
    "hard_stop_cushion_atr",
    "invalidation_confirm_tf",
    "invalidation_confirm_bars",
    "invalidation_confirm_buffer_bps",
    "stop_width_cap_pct",
    "ladder_pivot_bars",
    "ladder_cushion_atr",
    "ladder_intraday_tf",
    "ladder_breakeven_fallback_mfe_r",
    "ladder_breakeven_cost_bps",
    "pyramid_overheat_atr",
];

/// The key whose presence names [`PositionGrammar::SwingLadder`] in an IR
/// body: no earlier swing body carries it.
const SWING_LADDER_MARKER: &str = "ladder_pivot_bars";

/// The `SWING_PM_V5` keys, in reading order: every `SWING_PM_V4` key, then
/// the ladder profile's (module doc, [`PositionGrammar::SwingLadderProfile`]).
const SWING_LADDER_PROFILE_KEYS: [&str; 30] = [
    "stop_rule",
    "reverse_signal_min_mfe_r",
    "reverse_signal_min_axes",
    "pyramid_max_adds",
    "pyramid_size_ratio",
    "focus_band_atr",
    "anticipatory_observation_tf",
    "anticipatory_confirm_bars",
    "anticipatory_rvol_min",
    "hard_stop_cushion_atr",
    "invalidation_confirm_tf",
    "invalidation_confirm_bars",
    "invalidation_confirm_buffer_bps",
    "stop_width_cap_pct",
    "ladder_pivot_bars",
    "ladder_cushion_atr",
    "ladder_intraday_tf",
    "ladder_breakeven_fallback_mfe_r",
    "ladder_breakeven_cost_bps",
    "pyramid_overheat_atr",
    "ladder_profile_pairs",
    "ladder_profile_markets",
    "ladder_profile_amount_weights",
    "ladder_profile_loss_pct",
    "ladder_profile_stop_width_cap_pct",
    "ladder_profile_notional_cap_pct",
    "ladder_profile_min_leg_gap_atr",
    "ladder_profile_leg_ttl_sessions",
    "ladder_profile_entry_hold",
    "ladder_profile_hold_zone_atr",
];

/// The `SWING_PM_V6` keys, in reading order: every `SWING_PM_V4` key, then the
/// profile's shape (module doc, [`PositionGrammar::SwingLadderShape`]).
const SWING_LADDER_SHAPE_KEYS: [&str; 27] = [
    "stop_rule",
    "reverse_signal_min_mfe_r",
    "reverse_signal_min_axes",
    "pyramid_max_adds",
    "pyramid_size_ratio",
    "focus_band_atr",
    "anticipatory_observation_tf",
    "anticipatory_confirm_bars",
    "anticipatory_rvol_min",
    "hard_stop_cushion_atr",
    "invalidation_confirm_tf",
    "invalidation_confirm_bars",
    "invalidation_confirm_buffer_bps",
    "stop_width_cap_pct",
    "ladder_pivot_bars",
    "ladder_cushion_atr",
    "ladder_intraday_tf",
    "ladder_breakeven_fallback_mfe_r",
    "ladder_breakeven_cost_bps",
    "pyramid_overheat_atr",
    "ladder_profile_pairs",
    "ladder_profile_markets",
    "ladder_profile_amount_weights",
    "ladder_profile_stop_width_cap_pct",
    "ladder_profile_notional_cap_pct",
    "ladder_profile_min_leg_gap_atr",
    "ladder_profile_leg_ttl_sessions",
];

/// The key whose presence names a ladder profile ([`PositionGrammar::SwingLadderProfile`] or
/// [`PositionGrammar::SwingLadderShape`]) in an IR body: no `SWING_PM_V4` body carries it.
const SWING_LADDER_PROFILE_MARKER: &str = "ladder_profile_pairs";

/// The key whose presence, beside [`SWING_LADDER_PROFILE_MARKER`], names
/// [`PositionGrammar::SwingLadderProfile`]: a `SWING_PM_V6` body never carries it (its planned
/// loss is the setup type table's).
const SWING_LADDER_PROFILE_V5_MARKER: &str = "ladder_profile_loss_pct";

/// Most pairs one ladder profile governs.
pub const MAX_PROFILE_PAIRS: usize = 12;
/// Most legs a profile plans: the setup ladder's three prices
/// (`swing_ladder::setup_ladder_prices`).
pub const MAX_PROFILE_LEGS: usize = 3;
/// Ceiling of one amount weight (`[U]` prior): ten times the top leg.
const MAX_PROFILE_WEIGHT: u32 = 10;
/// Ceiling of `ladder_profile_loss_pct`, in ppm (`[U]` prior): 10 % of the base.
const MAX_PROFILE_LOSS_PPM: u32 = 100_000;
/// Ceiling of `ladder_profile_stop_width_cap_pct`, in ppm: 50 % of the anchor —
/// 정민님 ④ (2026-10-05 00:40) "50퍼 밑에 지지선 … 의미가 없거든".
const MAX_PROFILE_STOP_WIDTH_PPM: u32 = 500_000;
/// Ceiling of `ladder_profile_notional_cap_pct`, in ppm: the whole base.
const MAX_PROFILE_NOTIONAL_PPM: u32 = PPM;
/// Ceiling of `ladder_profile_leg_ttl_sessions` (`[U]` prior): three months.
const MAX_PROFILE_LEG_TTL: u32 = 60;

/// The key whose presence names [`PositionGrammar::SwingV2`] in an IR body:
/// `SWING_PM_V1` bodies never carry it (stage 6 refuses an unknown key).
const SWING_V2_MARKER: &str = "pyramid_arm_mfe_r";

/// The key whose presence names [`PositionGrammar::SwingV3`] in an IR body:
/// `SWING_PM_V1`/`V2` bodies never carry it.
const SWING_V3_MARKER: &str = "hard_stop_cushion_atr";

const EXIT_KEYS: [&str; 1] = [PRIORITY_ORDER];

// ------------------------------------------------------------------ grammars

/// The closed parameter grammar a position or exit policy definition carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PolicyGrammar {
    /// A position-management grammar.
    Position(PositionGrammar),
    /// An exit grammar: its canonical branch order.
    Exit(ExitPriority),
}

impl PolicyGrammar {
    /// The policy kind the grammar belongs to.
    pub const fn kind(self) -> PolicyKind {
        match self {
            Self::Position(_) => PolicyKind::Position,
            Self::Exit(_) => PolicyKind::Exit,
        }
    }

    /// Every key of the grammar, in reading order.
    pub const fn keys(self) -> &'static [&'static str] {
        match self {
            Self::Position(grammar) => grammar.keys(),
            Self::Exit(_) => &EXIT_KEYS,
        }
    }
}

/// The position-management grammars.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PositionGrammar {
    /// The `STRATEGY.md` §7-1 grid (`SWING_PM_V1`).
    Swing,
    /// The §7-1 grid with §4-1 J (pyramiding) and K (focus, ①) declared by
    /// the package (`SWING_PM_V2`).
    SwingV2,
    /// `SwingV2` with the §4-1 invalidation line `X`, hard stop `H`, the
    /// close confirmation and the stop-width cap declared by the package
    /// (`SWING_PM_V3`).
    SwingV3,
    /// `STRATEGY.md` §7 (owner 2026-10-06): no holding-time or take-profit
    /// rung, the structural stop ladder and structural pyramiding, with the
    /// §4-1 model (`SWING_PM_V4`, module doc).
    SwingLadder,
    /// `SwingLadder` with one ladder profile for some setup pairs
    /// (`SWING_PM_V5`, module doc).
    SwingLadderProfile,
    /// `SwingLadder` with one ladder profile's shape — the planned loss the setup type table's,
    /// the T4 entry hold the package entry's (`SWING_PM_V6`, module doc).
    SwingLadderShape,
    /// `STRATEGY.md` §7-2 (`ACC_PM_V1`).
    Accumulate,
}

impl PositionGrammar {
    /// Stable name, used in diagnostics and in the fingerprint text.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Swing => "SWING_PM",
            Self::SwingV2 => "SWING_PM_V2",
            Self::SwingV3 => "SWING_PM_V3",
            Self::SwingLadder => "SWING_PM_V4",
            Self::SwingLadderProfile => "SWING_PM_V5",
            Self::SwingLadderShape => "SWING_PM_V6",
            Self::Accumulate => "ACCUMULATE_PM",
        }
    }

    /// Every key, in reading order.
    pub const fn keys(self) -> &'static [&'static str] {
        match self {
            Self::Swing => &SWING_KEYS,
            Self::SwingV2 => &SWING_V2_KEYS,
            Self::SwingV3 => &SWING_V3_KEYS,
            Self::SwingLadder => &SWING_LADDER_KEYS,
            Self::SwingLadderProfile => &SWING_LADDER_PROFILE_KEYS,
            Self::SwingLadderShape => &SWING_LADDER_SHAPE_KEYS,
            Self::Accumulate => &ACC_KEYS,
        }
    }

    /// The capital kind, stop coordinate and exit grammar a package managed by
    /// this grammar must have (module doc, "Compatibility").
    const fn requires(self) -> (&'static str, bool, ExitPriority) {
        match self {
            Self::Swing | Self::SwingV2 | Self::SwingV3 => {
                ("RISK_BASED", true, ExitPriority::StructureFirst)
            }
            Self::SwingLadder | Self::SwingLadderProfile | Self::SwingLadderShape => {
                ("RISK_BASED", true, ExitPriority::StructureLadder)
            }
            Self::Accumulate => ("TARGET_WEIGHT", false, ExitPriority::Accumulate),
        }
    }
}

/// An exit grammar: which canonical branch order its `priority_order` is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ExitPriority {
    /// `STRATEGY.md` §7-1 branch priority (`STRUCTURE_FIRST_V1`).
    StructureFirst,
    /// `STRATEGY.md` §7-1d branch priority without holding-time and
    /// take-profit rungs (`STRUCTURE_LADDER_V1`): ③ the stop, ③.42, the
    /// structural stop raise, the break-even arm, ⑥.5, ⑥.6.
    StructureLadder,
    /// `STRATEGY.md` §7-2 exit reasons (`ACC_EXIT_V1`).
    Accumulate,
}

impl ExitPriority {
    /// Every exit grammar.
    pub const ALL: [ExitPriority; 3] = [
        ExitPriority::StructureFirst,
        ExitPriority::StructureLadder,
        ExitPriority::Accumulate,
    ];

    /// Stable name, used in diagnostics.
    pub const fn code(self) -> &'static str {
        match self {
            Self::StructureFirst => "STRUCTURE_FIRST",
            Self::StructureLadder => "STRUCTURE_LADDER",
            Self::Accumulate => "ACCUMULATE_EXIT",
        }
    }

    /// The branch order, highest priority first.
    pub const fn order(self) -> &'static [ExitRung] {
        match self {
            Self::StructureFirst => &[
                ExitRung::Exited,
                ExitRung::DataBadHold,
                ExitRung::StopHit,
                ExitRung::Giveback,
                ExitRung::ReverseSignal,
                ExitRung::StructTrail,
                ExitRung::BreakevenArm,
                ExitRung::Tp1,
                ExitRung::Tp2,
                ExitRung::Trail,
                ExitRung::Pyramid,
                ExitRung::Rescenario,
                ExitRung::HoldingLimit,
                ExitRung::TimeStop,
            ],
            Self::StructureLadder => &[
                ExitRung::Exited,
                ExitRung::DataBadHold,
                ExitRung::StopHit,
                ExitRung::ReverseSignal,
                ExitRung::StructTrail,
                ExitRung::BreakevenArm,
                ExitRung::Pyramid,
                ExitRung::Rescenario,
            ],
            Self::Accumulate => &[
                ExitRung::ThesisBreak,
                ExitRung::ExitThesisTarget,
                ExitRung::ReviewExpiredAndRankExit,
                ExitRung::HardReview12M,
            ],
        }
    }

    fn codes(self) -> Vec<String> {
        self.order()
            .iter()
            .map(|rung| rung.code().to_owned())
            .collect()
    }
}

/// One branch of an exit order, spelled as the canonical packages spell it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExitRung {
    /// §7-1 ① the lot is already closed.
    Exited,
    /// §7-1 ② data unusable: hold.
    DataBadHold,
    /// §7-1 ③ price at or below the stop.
    StopHit,
    /// §7-1 ③.4 giveback.
    Giveback,
    /// §7-1 ③.42 reverse signal.
    ReverseSignal,
    /// §7-1 ③.43 structure trail.
    StructTrail,
    /// §7-1 ③.5 break-even arm.
    BreakevenArm,
    /// §7-1 ④ TP1.
    Tp1,
    /// §7-1 ⑤ TP2.
    Tp2,
    /// §7-1 ⑥ trail.
    Trail,
    /// §7-1 ⑥.5 pyramiding.
    Pyramid,
    /// §7-1 ⑥.6 re-scenario.
    Rescenario,
    /// §7-1 ⑦ holding limit.
    HoldingLimit,
    /// §7-1 ⑧ time-stop.
    TimeStop,
    /// §7-2 ① thesis broken.
    ThesisBreak,
    /// §7-2 ② the planned target reached.
    ExitThesisTarget,
    /// §7-2 ③ review expired and ranked out.
    ReviewExpiredAndRankExit,
    /// §7-2 ④ the 12-month hard review.
    HardReview12M,
}

impl ExitRung {
    /// The authoring spelling.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Exited => "EXITED",
            Self::DataBadHold => "DATA_BAD_HOLD",
            Self::StopHit => "STOP_HIT",
            Self::Giveback => "GIVEBACK",
            Self::ReverseSignal => "REVERSE_SIGNAL",
            Self::StructTrail => "STRUCT_TRAIL",
            Self::BreakevenArm => "BREAKEVEN_ARM",
            Self::Tp1 => "TP1",
            Self::Tp2 => "TP2",
            Self::Trail => "TRAIL",
            Self::Pyramid => "PYRAMID",
            Self::Rescenario => "RESCENARIO",
            Self::HoldingLimit => "HOLDING_LIMIT",
            Self::TimeStop => "TIME_STOP",
            Self::ThesisBreak => "THESIS_BREAK",
            Self::ExitThesisTarget => "EXIT_THESIS_TARGET",
            Self::ReviewExpiredAndRankExit => "REVIEW_EXPIRED_AND_RANK_EXIT",
            Self::HardReview12M => "HARD_REVIEW_12M",
        }
    }
}

// ------------------------------------------------------------- vocabularies

/// How a position policy may move the stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StopRule {
    /// The stop only ever rises (`STRATEGY.md` §7-1 `raise_only`).
    RaiseOnly,
    /// No per-name hard stop (`STRATEGY.md` §7-2).
    NoStop,
}

impl StopRule {
    /// The authoring spelling.
    pub const fn code(self) -> &'static str {
        match self {
            Self::RaiseOnly => "RAISE_ONLY",
            Self::NoStop => "NONE",
        }
    }
}

/// Which level TP1 fires at, spelled as `stock-position` `Tp1Anchor` spells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tp1Anchor {
    /// `entry + tp1_r × R`.
    RMultiple,
    /// The entry-frozen structure target when it is closer.
    StructureTarget,
}

impl Tp1Anchor {
    /// The authoring spelling.
    pub const fn code(self) -> &'static str {
        match self {
            Self::RMultiple => "r_multiple",
            Self::StructureTarget => "structure_target",
        }
    }
}

/// An input an ACCUMULATE sell decision may never read (`STRATEGY.md` §7-2
/// 매도 하드 차단 입력).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SellInput {
    /// The holding's return rank inside the portfolio.
    PortfolioRank,
    /// The position against its average price.
    AvgPrice,
}

impl SellInput {
    /// Every forbidden input, in the order the ACCUMULATE package lists them.
    pub const ALL: [SellInput; 2] = [SellInput::PortfolioRank, SellInput::AvgPrice];

    /// The authoring spelling.
    pub const fn code(self) -> &'static str {
        match self {
            Self::PortfolioRank => "PORTFOLIO_RANK",
            Self::AvgPrice => "AVG_PRICE",
        }
    }
}

/// What happens to a tranche the plan deferred (`STRATEGY.md` §7-2 트랜치 이연).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrancheCatchup {
    /// Never bought in bulk later; the capital plan is issued again.
    NoneReplan,
}

impl TrancheCatchup {
    /// The authoring spelling.
    pub const fn code(self) -> &'static str {
        match self {
            Self::NoneReplan => "NONE_REPLAN",
        }
    }
}

// ------------------------------------------------------------------- params

/// A [`PositionGrammar::Swing`] body, read exactly.
///
/// A value exists only as the reading of a body that met the grammar, so every
/// field is in its range and the cross-key rules hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwingPmParams {
    tp1_r_ppm: u32,
    tp1_fraction_ppm: u32,
    tp2_r_ppm: u32,
    tp2_fraction_ppm: u32,
    trail_r_ppm: u32,
    chandelier_atr_ppm: u32,
    stop_rule: StopRule,
    breakeven_fallback_mfe_r_ppm: u32,
    time_stop_stall_bars: u32,
    holding_limit_trading_days: u32,
    giveback_arm_r_ppm: u32,
    giveback_frac_ppm: u32,
    structure_arm_r_ppm: u32,
    structure_stop_below_ppm: u32,
    breakeven_lock_r_ppm: u32,
    runner_structure_buffer_atr_mult_ppm: u32,
    reverse_signal_min_mfe_r_ppm: u32,
    reverse_signal_min_axes: u8,
    time_stop_min_mfe_r_ppm: u32,
    trail_defer_danger_r_ppm: u32,
    tp1_anchor: Tp1Anchor,
    /// The `SWING_PM_V2` keys; `None` under `SWING_PM_V1`.
    v2: Option<SwingV2Params>,
    /// The `SWING_PM_V3` keys; `None` under `SWING_PM_V1`/`V2` (a `V3` body
    /// always carries the `V2` keys too).
    v3: Option<SwingV3Params>,
}

/// How the §4-1 invalidation line is confirmed (`invalidation_confirm_tf`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConfirmTf {
    /// The day's close — judged on the session's closing call (the runner's
    /// closing-auction window, `stock-host` `manage.rs`).
    D1,
}

impl ConfirmTf {
    /// The authoring spelling.
    pub const fn code(self) -> &'static str {
        match self {
            Self::D1 => "D1",
        }
    }
}

/// The five keys [`PositionGrammar::SwingV3`] adds (module doc), read exactly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwingV3Params {
    hard_stop_cushion_atr_ppm: u32,
    invalidation_confirm_tf: ConfirmTf,
    invalidation_confirm_bars: u32,
    invalidation_confirm_buffer_bps: u32,
    stop_width_cap_ppm: u32,
}

impl SwingV3Params {
    /// `H = X − cushion`: the cushion in ATR, as ppm (`> 0`).
    pub const fn hard_stop_cushion_atr_ppm(&self) -> u32 {
        self.hard_stop_cushion_atr_ppm
    }

    /// The series a break of `X` is confirmed on.
    pub const fn invalidation_confirm_tf(&self) -> ConfirmTf {
        self.invalidation_confirm_tf
    }

    /// Closes in a row under `X` that confirm the break.
    pub const fn invalidation_confirm_bars(&self) -> u32 {
        self.invalidation_confirm_bars
    }

    /// How far under `X` a close must be, in basis points of `X`.
    pub const fn invalidation_confirm_buffer_bps(&self) -> u32 {
        self.invalidation_confirm_buffer_bps
    }

    /// `STOP_TOO_WIDE`: the widest `anchor − H`, as ppm of the anchor.
    pub const fn stop_width_cap_ppm(&self) -> u32 {
        self.stop_width_cap_ppm
    }

    fn pairs(&self) -> [(&'static str, String); 5] {
        let n = |value: u32| value.to_string();
        [
            ("hard_stop_cushion_atr", n(self.hard_stop_cushion_atr_ppm)),
            (
                "invalidation_confirm_tf",
                self.invalidation_confirm_tf.code().to_owned(),
            ),
            (
                "invalidation_confirm_bars",
                n(self.invalidation_confirm_bars),
            ),
            (
                "invalidation_confirm_buffer_bps",
                n(self.invalidation_confirm_buffer_bps),
            ),
            ("stop_width_cap_pct", n(self.stop_width_cap_ppm)),
        ]
    }
}

/// The eight keys [`PositionGrammar::SwingV2`] adds (module doc), read exactly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwingV2Params {
    pyramid_arm_mfe_r_ppm: u32,
    pyramid_max_adds: u32,
    pyramid_size_ratio_ppm: u32,
    pyramid_conviction_min_ppm: u32,
    focus_band_atr_ppm: u32,
    anticipatory_observation_tf: Timeframe,
    anticipatory_confirm_bars: u32,
    anticipatory_rvol_min_ppm: u32,
}

impl SwingV2Params {
    /// ⑥.5 arm: MFE in R, as ppm.
    pub const fn pyramid_arm_mfe_r_ppm(&self) -> u32 {
        self.pyramid_arm_mfe_r_ppm
    }

    /// ⑥.5 adds per lot, `1..=3`.
    pub const fn pyramid_max_adds(&self) -> u32 {
        self.pyramid_max_adds
    }

    /// ⑥.5 add size as a fraction of the previous leg, as ppm.
    pub const fn pyramid_size_ratio_ppm(&self) -> u32 {
        self.pyramid_size_ratio_ppm
    }

    /// ⑥.5 conviction threshold: the exit-forecast score at or above which the
    /// lean is `ADD`, as ppm.
    pub const fn pyramid_conviction_min_ppm(&self) -> u32 {
        self.pyramid_conviction_min_ppm
    }

    /// Half-width of every focus zone in ATR, as ppm.
    pub const fn focus_band_atr_ppm(&self) -> u32 {
        self.focus_band_atr_ppm
    }

    /// The bars ① counts (always the package's `entry.trigger_tf`).
    pub const fn anticipatory_observation_tf(&self) -> Timeframe {
        self.anticipatory_observation_tf
    }

    /// Closes in a row ① needs.
    pub const fn anticipatory_confirm_bars(&self) -> u32 {
        self.anticipatory_confirm_bars
    }

    /// The RVOL at or above which a confirmed ① exits, as ppm.
    pub const fn anticipatory_rvol_min_ppm(&self) -> u32 {
        self.anticipatory_rvol_min_ppm
    }

    fn pairs(&self) -> [(&'static str, String); 8] {
        let n = |value: u32| value.to_string();
        [
            ("pyramid_arm_mfe_r", n(self.pyramid_arm_mfe_r_ppm)),
            ("pyramid_max_adds", n(self.pyramid_max_adds)),
            ("pyramid_size_ratio", n(self.pyramid_size_ratio_ppm)),
            ("pyramid_conviction_min", n(self.pyramid_conviction_min_ppm)),
            ("focus_band_atr", n(self.focus_band_atr_ppm)),
            (
                "anticipatory_observation_tf",
                self.anticipatory_observation_tf.code().to_owned(),
            ),
            (
                "anticipatory_confirm_bars",
                n(self.anticipatory_confirm_bars),
            ),
            ("anticipatory_rvol_min", n(self.anticipatory_rvol_min_ppm)),
        ]
    }
}

impl SwingPmParams {
    /// The grammar the body was read under.
    pub const fn grammar(&self) -> PositionGrammar {
        match (self.v2, self.v3) {
            (_, Some(_)) => PositionGrammar::SwingV3,
            (Some(_), None) => PositionGrammar::SwingV2,
            (None, None) => PositionGrammar::Swing,
        }
    }

    /// The `SWING_PM_V2` keys; `None` for a `SWING_PM_V1` body.
    pub const fn v2(&self) -> Option<&SwingV2Params> {
        self.v2.as_ref()
    }

    /// The `SWING_PM_V3` keys (§4-1 X·H); `None` for a `SWING_PM_V1`/`V2`
    /// body.
    pub const fn v3(&self) -> Option<&SwingV3Params> {
        self.v3.as_ref()
    }

    /// TP1 distance in R, as ppm.
    pub const fn tp1_r_ppm(&self) -> u32 {
        self.tp1_r_ppm
    }

    /// Fraction of the open lot taken at TP1, as ppm.
    pub const fn tp1_fraction_ppm(&self) -> u32 {
        self.tp1_fraction_ppm
    }

    /// TP2 distance in R, as ppm.
    pub const fn tp2_r_ppm(&self) -> u32 {
        self.tp2_r_ppm
    }

    /// Fraction of the remainder taken at TP2, as ppm.
    pub const fn tp2_fraction_ppm(&self) -> u32 {
        self.tp2_fraction_ppm
    }

    /// Fixed-R leg of the trail, as ppm.
    pub const fn trail_r_ppm(&self) -> u32 {
        self.trail_r_ppm
    }

    /// ATR multiple of the chandelier leg of the trail, as ppm.
    pub const fn chandelier_atr_ppm(&self) -> u32 {
        self.chandelier_atr_ppm
    }

    /// Always [`StopRule::RaiseOnly`].
    pub const fn stop_rule(&self) -> StopRule {
        self.stop_rule
    }

    /// MFE at which the break-even fallback arms when no structure is valid,
    /// in R, as ppm.
    pub const fn breakeven_fallback_mfe_r_ppm(&self) -> u32 {
        self.breakeven_fallback_mfe_r_ppm
    }

    /// Bars of stall before the time-stop.
    pub const fn time_stop_stall_bars(&self) -> u32 {
        self.time_stop_stall_bars
    }

    /// Holding horizon in trading days.
    pub const fn holding_limit_trading_days(&self) -> u32 {
        self.holding_limit_trading_days
    }

    /// Excursion that arms the giveback exit, in R, as ppm.
    pub const fn giveback_arm_r_ppm(&self) -> u32 {
        self.giveback_arm_r_ppm
    }

    /// Handed-back fraction of the excursion that fires it, as ppm.
    pub const fn giveback_frac_ppm(&self) -> u32 {
        self.giveback_frac_ppm
    }

    /// Arm of the ③.43 structure break-even ladder, in R, as ppm.
    pub const fn structure_arm_r_ppm(&self) -> u32 {
        self.structure_arm_r_ppm
    }

    /// How far below the confirmed swing low the ③.43 stop sits, as a fraction
    /// of the level in ppm.
    pub const fn structure_stop_below_ppm(&self) -> u32 {
        self.structure_stop_below_ppm
    }

    /// How far above entry the break-even arm locks, in R, as ppm.
    pub const fn breakeven_lock_r_ppm(&self) -> u32 {
        self.breakeven_lock_r_ppm
    }

    /// ATR buffer of the runner trail's structure leg, as ppm.
    pub const fn runner_structure_buffer_atr_mult_ppm(&self) -> u32 {
        self.runner_structure_buffer_atr_mult_ppm
    }

    /// Excursion at or above which the ③.42 reverse signal is refused, in R,
    /// as ppm.
    pub const fn reverse_signal_min_mfe_r_ppm(&self) -> u32 {
        self.reverse_signal_min_mfe_r_ppm
    }

    /// How many forecast axes ③.42 needs.
    pub const fn reverse_signal_min_axes(&self) -> u8 {
        self.reverse_signal_min_axes
    }

    /// Excursion below which the time-stop calls the lot dead money, in R, as
    /// ppm.
    pub const fn time_stop_min_mfe_r_ppm(&self) -> u32 {
        self.time_stop_min_mfe_r_ppm
    }

    /// Danger band in which a runner trail raise is not deferred, in R, as ppm.
    pub const fn trail_defer_danger_r_ppm(&self) -> u32 {
        self.trail_defer_danger_r_ppm
    }

    /// Which level TP1 fires at.
    pub const fn tp1_anchor(&self) -> Tp1Anchor {
        self.tp1_anchor
    }

    /// `key=value` for every key, in reading order.
    fn pairs(&self) -> [(&'static str, String); 21] {
        let n = |value: u32| value.to_string();
        [
            ("tp1_r", n(self.tp1_r_ppm)),
            ("tp1_fraction", n(self.tp1_fraction_ppm)),
            ("tp2_r", n(self.tp2_r_ppm)),
            ("tp2_fraction", n(self.tp2_fraction_ppm)),
            ("trail_r", n(self.trail_r_ppm)),
            ("chandelier_atr", n(self.chandelier_atr_ppm)),
            ("stop_rule", self.stop_rule.code().to_owned()),
            (
                "breakeven_fallback_mfe_r",
                n(self.breakeven_fallback_mfe_r_ppm),
            ),
            ("time_stop_stall_bars", n(self.time_stop_stall_bars)),
            (
                "holding_limit_trading_days",
                n(self.holding_limit_trading_days),
            ),
            ("giveback_arm_r", n(self.giveback_arm_r_ppm)),
            ("giveback_frac", n(self.giveback_frac_ppm)),
            ("structure_arm_r", n(self.structure_arm_r_ppm)),
            ("structure_stop_below", n(self.structure_stop_below_ppm)),
            ("breakeven_lock_r", n(self.breakeven_lock_r_ppm)),
            (
                "runner_structure_buffer_atr_mult",
                n(self.runner_structure_buffer_atr_mult_ppm),
            ),
            (
                "reverse_signal_min_mfe_r",
                n(self.reverse_signal_min_mfe_r_ppm),
            ),
            (
                "reverse_signal_min_axes",
                n(self.reverse_signal_min_axes.into()),
            ),
            ("time_stop_min_mfe_r", n(self.time_stop_min_mfe_r_ppm)),
            ("trail_defer_danger_r", n(self.trail_defer_danger_r_ppm)),
            ("tp1_anchor", self.tp1_anchor.code().to_owned()),
        ]
    }
}

/// A [`PositionGrammar::SwingLadder`] body, read exactly (module doc).
///
/// A value exists only as the reading of a body that met the grammar, so every
/// field is in its range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwingLadderParams {
    stop_rule: StopRule,
    reverse_signal_min_mfe_r_ppm: u32,
    reverse_signal_min_axes: u8,
    pyramid_max_adds: u32,
    pyramid_size_ratio_ppm: u32,
    focus_band_atr_ppm: u32,
    anticipatory_observation_tf: Timeframe,
    anticipatory_confirm_bars: u32,
    anticipatory_rvol_min_ppm: u32,
    v3: SwingV3Params,
    pivot_bars: u32,
    cushion_atr_ppm: u32,
    intraday_tf: Timeframe,
    breakeven_fallback_mfe_r_ppm: u32,
    breakeven_cost_bps: u32,
    pyramid_overheat_atr_ppm: u32,
    /// The `SWING_PM_V5` ladder profile; `None` under `SWING_PM_V4`.
    profile: Option<LadderProfile>,
}

impl SwingLadderParams {
    /// The ladder profile (`SWING_PM_V5`); `None` for a `SWING_PM_V4` body.
    pub const fn profile(&self) -> Option<&LadderProfile> {
        self.profile.as_ref()
    }

    /// Always [`StopRule::RaiseOnly`].
    pub const fn stop_rule(&self) -> StopRule {
        self.stop_rule
    }

    /// Excursion at or above which the ③.42 reverse signal is refused, in R,
    /// as ppm.
    pub const fn reverse_signal_min_mfe_r_ppm(&self) -> u32 {
        self.reverse_signal_min_mfe_r_ppm
    }

    /// How many forecast axes ③.42 needs.
    pub const fn reverse_signal_min_axes(&self) -> u8 {
        self.reverse_signal_min_axes
    }

    /// §7-1b adds per lot, `1..=3`.
    pub const fn pyramid_max_adds(&self) -> u32 {
        self.pyramid_max_adds
    }

    /// §7-1b add size as a fraction of the previous leg, as ppm (`≤ 0.5`).
    pub const fn pyramid_size_ratio_ppm(&self) -> u32 {
        self.pyramid_size_ratio_ppm
    }

    /// Half-width of every focus zone in ATR, as ppm.
    pub const fn focus_band_atr_ppm(&self) -> u32 {
        self.focus_band_atr_ppm
    }

    /// The bars ① counts (always the package's `entry.trigger_tf`).
    pub const fn anticipatory_observation_tf(&self) -> Timeframe {
        self.anticipatory_observation_tf
    }

    /// Closes in a row ① needs.
    pub const fn anticipatory_confirm_bars(&self) -> u32 {
        self.anticipatory_confirm_bars
    }

    /// The RVOL at or above which a confirmed ① exits, as ppm.
    pub const fn anticipatory_rvol_min_ppm(&self) -> u32 {
        self.anticipatory_rvol_min_ppm
    }

    /// The §4-1 X·H keys.
    pub const fn v3(&self) -> &SwingV3Params {
        &self.v3
    }

    /// Bars each side of a confirmed low.
    pub const fn pivot_bars(&self) -> u32 {
        self.pivot_bars
    }

    /// Stage 2's cushion under a daily higher low, in D1 ATR, as ppm.
    pub const fn cushion_atr_ppm(&self) -> u32 {
        self.cushion_atr_ppm
    }

    /// Stage 1's intraday series.
    pub const fn intraday_tf(&self) -> Timeframe {
        self.intraday_tf
    }

    /// Stage 1′'s MFE, in R, as ppm.
    pub const fn breakeven_fallback_mfe_r_ppm(&self) -> u32 {
        self.breakeven_fallback_mfe_r_ppm
    }

    /// Break-even's round trip above the average, in bp.
    pub const fn breakeven_cost_bps(&self) -> u32 {
        self.breakeven_cost_bps
    }

    /// §7-1b's overheat line above EMA20, in D1 ATR, as ppm.
    pub const fn pyramid_overheat_atr_ppm(&self) -> u32 {
        self.pyramid_overheat_atr_ppm
    }

    fn pairs(&self) -> Vec<(&'static str, String)> {
        let n = |value: u32| value.to_string();
        let mut pairs = vec![
            ("stop_rule", self.stop_rule.code().to_owned()),
            (
                "reverse_signal_min_mfe_r",
                n(self.reverse_signal_min_mfe_r_ppm),
            ),
            (
                "reverse_signal_min_axes",
                n(self.reverse_signal_min_axes.into()),
            ),
            ("pyramid_max_adds", n(self.pyramid_max_adds)),
            ("pyramid_size_ratio", n(self.pyramid_size_ratio_ppm)),
            ("focus_band_atr", n(self.focus_band_atr_ppm)),
            (
                "anticipatory_observation_tf",
                self.anticipatory_observation_tf.code().to_owned(),
            ),
            (
                "anticipatory_confirm_bars",
                n(self.anticipatory_confirm_bars),
            ),
            ("anticipatory_rvol_min", n(self.anticipatory_rvol_min_ppm)),
        ];
        pairs.extend(self.v3.pairs());
        pairs.extend([
            ("ladder_pivot_bars", n(self.pivot_bars)),
            ("ladder_cushion_atr", n(self.cushion_atr_ppm)),
            ("ladder_intraday_tf", self.intraday_tf.code().to_owned()),
            (
                "ladder_breakeven_fallback_mfe_r",
                n(self.breakeven_fallback_mfe_r_ppm),
            ),
            ("ladder_breakeven_cost_bps", n(self.breakeven_cost_bps)),
            ("pyramid_overheat_atr", n(self.pyramid_overheat_atr_ppm)),
        ]);
        if let Some(profile) = &self.profile {
            pairs.extend(profile.pairs_text());
        }
        pairs
    }
}

/// A ladder profile (module doc), read exactly: every field is in its range, the pairs are
/// [`SETUP_TIMINGS`] pairs, each once — the `SWING_PM_V5` profile
/// ([`PositionGrammar::SwingLadderProfile`]) with its own planned loss and T4 entry hold, or the
/// `SWING_PM_V6` shape ([`PositionGrammar::SwingLadderShape`]) without them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LadderProfile {
    pairs: [Option<(&'static str, Timing)>; MAX_PROFILE_PAIRS],
    kr: bool,
    us: bool,
    weights: [u32; MAX_PROFILE_LEGS],
    legs: u8,
    stop_width_cap_ppm: u32,
    notional_cap_ppm: u32,
    min_leg_gap_atr_ppm: u32,
    leg_ttl_sessions: u32,
    /// The `SWING_PM_V5` profile's own keys; `None` = the `SWING_PM_V6` shape.
    v5: Option<ProfileV5>,
}

/// The keys only a `SWING_PM_V5` profile owns: its planned loss and its T4 entry hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ProfileV5 {
    loss_ppm: u32,
    entry_hold: EntryHold,
    hold_zone_atr_ppm: u32,
}

/// What the T4 entry hold does (`plan/impl/STR-31-setups.md` v1.15-b §4 'T4 entry hold'): on a
/// `SWING_PM_V5` profile's pairs, or — the package's `[entry] t4_hold`, FLOW-1018 §1-9 — on every
/// T4 pair of the package.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EntryHold {
    /// A held verdict keeps the fire back (a profile's leg 1 is not sent).
    #[serde(rename = "ON")]
    On,
    /// The verdict is recorded only.
    #[serde(rename = "OBSERVE")]
    Observe,
}

impl EntryHold {
    /// Both values.
    pub const ALL: [EntryHold; 2] = [EntryHold::On, EntryHold::Observe];

    /// The authoring spelling.
    pub const fn code(self) -> &'static str {
        match self {
            Self::On => "ON",
            Self::Observe => "OBSERVE",
        }
    }

    /// The value `code` spells, if any.
    pub fn from_code(code: &str) -> Option<EntryHold> {
        Self::ALL.into_iter().find(|hold| hold.code() == code)
    }
}

impl LadderProfile {
    /// Whether the profile governs `(setup, timing)` in `market`.
    pub fn governs(&self, setup: &str, timing: Timing, market: MarketId) -> bool {
        self.covers(market)
            && self
                .pairs()
                .any(|(name, pair_timing)| name == setup && pair_timing == timing)
    }

    /// Whether the profile governs `market` at all.
    pub const fn covers(&self, market: MarketId) -> bool {
        match market {
            MarketId::Kr => self.kr,
            MarketId::Us => self.us,
        }
    }

    /// The governed pairs, in declaration order.
    pub fn pairs(&self) -> impl Iterator<Item = (&'static str, Timing)> + '_ {
        self.pairs.iter().filter_map(|pair| *pair)
    }

    /// Money per leg, top to bottom (`1..=3` positive integers).
    pub fn amount_weights(&self) -> &[u32] {
        &self.weights[..usize::from(self.legs)]
    }

    /// Planned loss L at `H` with every leg filled at plan, as ppm of the sizing base — the
    /// `SWING_PM_V5` profile's own; `None` for the `SWING_PM_V6` shape, whose L is the setup type
    /// table's (T-III, FLOW-1018 §1-4).
    pub const fn loss_ppm(&self) -> Option<u32> {
        match &self.v5 {
            Some(v5) => Some(v5.loss_ppm),
            None => None,
        }
    }

    /// The pair's `STOP_TOO_WIDE` cap: the widest `anchor − H`, as ppm of the
    /// anchor.
    pub const fn stop_width_cap_ppm(&self) -> u32 {
        self.stop_width_cap_ppm
    }

    /// The whole ladder's planned notional cap, as ppm of the sizing base.
    pub const fn notional_cap_ppm(&self) -> u32 {
        self.notional_cap_ppm
    }

    /// The least gap between a leg and the leg above, in D1 ATR, as ppm.
    pub const fn min_leg_gap_atr_ppm(&self) -> u32 {
        self.min_leg_gap_atr_ppm
    }

    /// Trading days a leg lives after leg 1's fill while `X` holds.
    pub const fn leg_ttl_sessions(&self) -> u32 {
        self.leg_ttl_sessions
    }

    /// What the T4 entry hold does on the governed pairs — the `SWING_PM_V5` profile's own;
    /// `None` for the `SWING_PM_V6` shape (the package's `[entry] t4_hold` owns it).
    pub const fn entry_hold(&self) -> Option<EntryHold> {
        match &self.v5 {
            Some(v5) => Some(v5.entry_hold),
            None => None,
        }
    }

    /// The hold's approach zone above `E`, in D1 ATR, as ppm — the `SWING_PM_V5` profile's own;
    /// `None` for the `SWING_PM_V6` shape.
    pub const fn hold_zone_atr_ppm(&self) -> Option<u32> {
        match &self.v5 {
            Some(v5) => Some(v5.hold_zone_atr_ppm),
            None => None,
        }
    }

    /// Whether this is the `SWING_PM_V6` shape (no planned loss or entry hold of its own).
    pub const fn is_shape(&self) -> bool {
        self.v5.is_none()
    }

    fn pairs_text(&self) -> Vec<(&'static str, String)> {
        let n = |value: u32| value.to_string();
        let pairs: Vec<String> = self
            .pairs()
            .map(|(setup, timing)| format!("{setup}:{}", timing_head(timing)))
            .collect();
        let mut markets = Vec::with_capacity(2);
        if self.kr {
            markets.push(MarketId::Kr.code());
        }
        if self.us {
            markets.push(MarketId::Us.code());
        }
        let weights: Vec<String> = self
            .amount_weights()
            .iter()
            .map(|w| w.to_string())
            .collect();
        // The grammar's reading order (SWING_LADDER_PROFILE_KEYS · SWING_LADDER_SHAPE_KEYS).
        let mut text = vec![
            ("ladder_profile_pairs", pairs.join(",")),
            ("ladder_profile_markets", markets.join(",")),
            ("ladder_profile_amount_weights", weights.join(",")),
        ];
        if let Some(v5) = &self.v5 {
            text.push(("ladder_profile_loss_pct", n(v5.loss_ppm)));
        }
        text.extend([
            (
                "ladder_profile_stop_width_cap_pct",
                n(self.stop_width_cap_ppm),
            ),
            ("ladder_profile_notional_cap_pct", n(self.notional_cap_ppm)),
            (
                "ladder_profile_min_leg_gap_atr",
                n(self.min_leg_gap_atr_ppm),
            ),
            ("ladder_profile_leg_ttl_sessions", n(self.leg_ttl_sessions)),
        ]);
        if let Some(v5) = &self.v5 {
            text.extend([
                ("ladder_profile_entry_hold", v5.entry_hold.code().to_owned()),
                ("ladder_profile_hold_zone_atr", n(v5.hold_zone_atr_ppm)),
            ]);
        }
        text
    }
}

/// A timing's short spelling, `T1`..`T6`: the head of [`Timing::code`]
/// (`T4_LIMIT_AT_LINE` → `T4`), as `plan/impl/STR-31-setups.md` writes pairs.
pub fn timing_head(timing: Timing) -> &'static str {
    let code = timing.code();
    code.split_once('_').map_or(code, |(head, _)| head)
}

/// `"<SETUP>:<Tn>"` as its [`SETUP_TIMINGS`] pair.
fn setup_pair(text: &str) -> Option<(&'static str, Timing)> {
    let (setup, head) = text.split_once(':')?;
    SETUP_TIMINGS
        .iter()
        .copied()
        .find(|(name, timing)| *name == setup && timing_head(*timing) == head)
}

/// A [`PositionGrammar::Accumulate`] body, read exactly.
///
/// A value exists only as the reading of a body that met the grammar, so every
/// field is in its range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccPmParams {
    stop_rule: StopRule,
    review_days: u32,
    hard_review_months: u32,
    trim_growth_threshold_ppm: u32,
    trim_to_ppm: u32,
    deferred_tranche_catchup: TrancheCatchup,
}

impl AccPmParams {
    /// Always [`StopRule::NoStop`].
    pub const fn stop_rule(&self) -> StopRule {
        self.stop_rule
    }

    /// Calendar days to the regular review (`next_review_at`).
    pub const fn review_days(&self) -> u32 {
        self.review_days
    }

    /// Months to the forced re-examination (`hard_review_at`); always 12.
    pub const fn hard_review_months(&self) -> u32 {
        self.hard_review_months
    }

    /// Unrealised growth above which a trim may run, as ppm of one
    /// (`15` % = `150_000`).
    pub const fn trim_growth_threshold_ppm(&self) -> u32 {
        self.trim_growth_threshold_ppm
    }

    /// Weight a trim brings the holding back to, as ppm of one
    /// (`10` % = `100_000`).
    pub const fn trim_to_ppm(&self) -> u32 {
        self.trim_to_ppm
    }

    /// Always every [`SellInput`], in [`SellInput::ALL`] order: the grammar
    /// admits no other list.
    pub const fn forbidden_sell_inputs(&self) -> &'static [SellInput] {
        &SellInput::ALL
    }

    /// Always [`TrancheCatchup::NoneReplan`].
    pub const fn deferred_tranche_catchup(&self) -> TrancheCatchup {
        self.deferred_tranche_catchup
    }

    fn pairs(&self) -> [(&'static str, String); 7] {
        let inputs: Vec<&str> = SellInput::ALL.iter().map(|input| input.code()).collect();
        [
            ("stop_rule", self.stop_rule.code().to_owned()),
            ("review_days", self.review_days.to_string()),
            ("hard_review_months", self.hard_review_months.to_string()),
            (
                "trim_growth_threshold_pct",
                self.trim_growth_threshold_ppm.to_string(),
            ),
            ("trim_to_pct", self.trim_to_ppm.to_string()),
            ("forbidden_sell_inputs", inputs.join(",")),
            (
                "deferred_tranche_catchup",
                self.deferred_tranche_catchup.code().to_owned(),
            ),
        ]
    }
}

/// The parameters of the position policy a package pins.
#[allow(
    clippy::large_enum_variant,
    reason = "Copy params read once per pinned package; boxing the ladder variant would drop Copy"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositionPolicyParams {
    /// [`PositionGrammar::Swing`].
    Swing(SwingPmParams),
    /// [`PositionGrammar::SwingLadder`].
    Ladder(SwingLadderParams),
    /// [`PositionGrammar::Accumulate`].
    Accumulate(AccPmParams),
}

impl PositionPolicyParams {
    /// The grammar the parameters were read under.
    pub const fn grammar(&self) -> PositionGrammar {
        match self {
            Self::Swing(params) => params.grammar(),
            Self::Ladder(params) => match &params.profile {
                Some(profile) if profile.is_shape() => PositionGrammar::SwingLadderShape,
                Some(_) => PositionGrammar::SwingLadderProfile,
                None => PositionGrammar::SwingLadder,
            },
            Self::Accumulate(_) => PositionGrammar::Accumulate,
        }
    }

    /// The ladder profile the package declares (`SWING_PM_V5`), if any.
    pub const fn ladder_profile(&self) -> Option<&LadderProfile> {
        match self {
            Self::Ladder(params) => params.profile(),
            _ => None,
        }
    }

    /// The ladder profile governing `(setup, timing)` in `market`, if any.
    pub fn profile_for(
        &self,
        setup: &str,
        timing: Timing,
        market: MarketId,
    ) -> Option<&LadderProfile> {
        self.ladder_profile()
            .filter(|profile| profile.governs(setup, timing, market))
    }

    /// The `STOP_TOO_WIDE` cap of `(setup, timing)` in `market`, as ppm of the
    /// anchor: its profile's when one governs it, else the package's §4-1 cap;
    /// `None` without the §4-1 model (`plan/impl/STR-31-setups.md` v1.15 §3
    /// step 5 — the factory and plan gate 4 read the same value).
    pub fn stop_width_cap_ppm_for(
        &self,
        setup: &str,
        timing: Timing,
        market: MarketId,
    ) -> Option<u32> {
        match self.profile_for(setup, timing, market) {
            Some(profile) => Some(profile.stop_width_cap_ppm()),
            None => self
                .invalidation_model()
                .map(SwingV3Params::stop_width_cap_ppm),
        }
    }

    /// The §4-1 X·H model the package declares: `SWING_PM_V3` and
    /// `SWING_PM_V4` carry it, earlier grids and `ACC_PM_V1` do not.
    pub const fn invalidation_model(&self) -> Option<&SwingV3Params> {
        match self {
            Self::Swing(params) => params.v3(),
            Self::Ladder(params) => Some(params.v3()),
            Self::Accumulate(_) => None,
        }
    }

    /// `GRAMMAR;key=value;…` over every key in reading order, values exact
    /// (ppm, counts, codes): one text for one meaning, whatever the authored
    /// spelling. The fingerprint's PM axis digests it.
    pub fn canonical_text(&self) -> String {
        let pairs: Vec<(&str, String)> = match self {
            Self::Swing(params) => {
                let mut pairs: Vec<(&str, String)> = params.pairs().into();
                if let Some(v2) = &params.v2 {
                    pairs.extend(v2.pairs());
                }
                if let Some(v3) = &params.v3 {
                    pairs.extend(v3.pairs());
                }
                pairs
            }
            Self::Ladder(params) => params.pairs(),
            Self::Accumulate(params) => params.pairs().into(),
        };
        let mut text = self.grammar().code().to_owned();
        for (key, value) in pairs {
            text.push(';');
            text.push_str(key);
            text.push('=');
            text.push_str(&value);
        }
        text
    }
}

/// Stage 6's reading of a package: its position parameters and exit grammar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PolicyReading {
    /// The position body over its pinned defaults.
    pub position: PositionPolicyParams,
    /// The exit grammar, its order checked.
    pub exit: ExitPriority,
}

// ------------------------------------------------------------- front doors

/// The parameters of the position policy `ir` pins, read from the IR alone.
///
/// The body's `stop_rule` names its grammar (`RAISE_ONLY` = swing, `NONE` =
/// accumulate, the one key the two grammars share); every key of that grammar
/// must be present — [`crate::compile`] expanded them at stage 7 — and nothing
/// is filled in. An error means the IR did not come from `compile`, and
/// carries the diagnostic stage 6 would have raised.
pub fn position_policy_params(
    ir: &NormalizedStrategyIr,
) -> Result<PositionPolicyParams, CompileError> {
    let body = Body::new(POSITION_SECTION, &ir.position_policy.body);
    let pin = ir_pin(&body, &ir.policy_refs)?;
    let mut grammar = body.code(
        "stop_rule",
        &[
            (StopRule::RaiseOnly.code(), PositionGrammar::Swing),
            (StopRule::NoStop.code(), PositionGrammar::Accumulate),
        ],
    )?;
    if grammar == PositionGrammar::Swing
        && body.table.contains_key(SWING_LADDER_PROFILE_MARKER)
        && body.table.contains_key(SWING_LADDER_PROFILE_V5_MARKER)
    {
        grammar = PositionGrammar::SwingLadderProfile;
    } else if grammar == PositionGrammar::Swing
        && body.table.contains_key(SWING_LADDER_PROFILE_MARKER)
    {
        grammar = PositionGrammar::SwingLadderShape;
    } else if grammar == PositionGrammar::Swing && body.table.contains_key(SWING_LADDER_MARKER) {
        grammar = PositionGrammar::SwingLadder;
    } else if grammar == PositionGrammar::Swing && body.table.contains_key(SWING_V3_MARKER) {
        grammar = PositionGrammar::SwingV3;
    } else if grammar == PositionGrammar::Swing && body.table.contains_key(SWING_V2_MARKER) {
        grammar = PositionGrammar::SwingV2;
    }
    body.reject_unknown(pin, grammar.keys())?;
    let params = read_position(&body, grammar)?;
    check_observation_tf(&body, &params, Some(ir.entry.trigger_tf))?;
    Ok(params)
}

/// `anticipatory_observation_tf` must be the trigger timeframe (module doc,
/// [`PositionGrammar::SwingV2`]). `None` = not declared yet: stage 7 refuses
/// the package for it.
/// The published versions whose ladder profile turns the T4 entry hold `ON` while their entry
/// guard never reads it — the hold only recorded (`setup_press`), never keeping a fire back.
/// Kept compiling for the lots and replays opened on them; [`check_entry_hold`] refuses every
/// other (re-audit 2026-10-14: their 1.2.0 read the hold).
pub const ENTRY_HOLD_UNREAD_PUBLISHED: [(&str, &str); 2] = [
    ("S06_SWING_TREND_FOLLOW", "1.1.0"),
    ("S09_VALUE_PULLBACK_BUY", "1.1.0"),
];

/// The T4 entry hold's owner and reading (STR-31 v1.15-b; FLOW-1018 §1-9):
///
/// * the package's `[entry] t4_hold` holds every T4 pair of the package in both markets — it needs
///   the ladder grammar's cushion and closes (`SWING_PM_V4` or `SWING_PM_V6`; a `SWING_PM_V5`
///   profile owns its own hold, so the two never meet) and a T4 entry opportunity;
/// * a `SWING_PM_V6` profile's planned loss is the setup type table's: the package pins
///   `SETUP_TYPE_RISK_TIERS_V1`;
/// * a hold that is `ON` — the entry's or a `SWING_PM_V5` profile's — keeps a fire back only when
///   the entry guard reads it (`can_trigger` carries `NOT setup_hold`) and its session RVOL is
///   declared (`SESSION.ACTIVITY`, without which every verdict is `setup_hold_unjudged`). Otherwise
///   the package says a fire is held and fires it: refused, save the versions already published
///   ([`ENTRY_HOLD_UNREAD_PUBLISHED`]).
fn check_entry_hold(
    package: &ResolvedPackage,
    position_pin: &PolicyRef,
    params: &PositionPolicyParams,
) -> Result<(), CompileError> {
    let raw = &package.raw;
    let incompatible = |axis: &str, expected: &str, actual: String| {
        Err(CompileError::PolicyIncompatible {
            position: position_pin.pin(),
            axis: axis.to_owned(),
            expected: expected.to_owned(),
            actual,
        })
    };
    let grammar = params.grammar();
    if grammar == PositionGrammar::SwingLadderShape {
        let budget = match &raw.capital_policy {
            RawCapitalPolicy::RiskBased {
                risk_budget_policy_ref,
                ..
            } => risk_budget_policy_ref.as_str(),
            _ => NONE_SENTINEL,
        };
        if budget != crate::registry::policy::SETUP_TYPE_RISK_TIERS {
            return incompatible(
                "capital_policy.risk_budget_policy_ref",
                crate::registry::policy::SETUP_TYPE_RISK_TIERS,
                budget.to_owned(),
            );
        }
    }
    let entry_hold = raw.entry.t4_hold;
    if let Some(hold) = entry_hold {
        if !matches!(
            grammar,
            PositionGrammar::SwingLadder | PositionGrammar::SwingLadderShape
        ) {
            return incompatible(
                "entry.t4_hold",
                "a SWING_PM_V4 or SWING_PM_V6 package (a SWING_PM_V5 profile owns its own hold)",
                format!("{} ({})", position_pin.pin(), hold.code()),
            );
        }
        let t4 = raw
            .scenario
            .entry_opportunities
            .iter()
            .flatten()
            .any(|code| code == Timing::LimitAtLine.code());
        if !t4 {
            return incompatible(
                "entry.t4_hold",
                "a package with a T4_LIMIT_AT_LINE entry opportunity",
                format!("{:?}", raw.scenario.entry_opportunities),
            );
        }
    }
    let on = entry_hold == Some(EntryHold::On)
        || params.ladder_profile().and_then(LadderProfile::entry_hold) == Some(EntryHold::On);
    if !on {
        return Ok(());
    }
    let identity = (
        raw.identity.strategy_id.as_str(),
        raw.identity.version.as_str(),
    );
    if ENTRY_HOLD_UNREAD_PUBLISHED.contains(&identity) {
        return Ok(());
    }
    let tokens: Vec<&str> = raw
        .entry
        .can_trigger
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|token| !token.is_empty())
        .collect();
    let reads = tokens
        .windows(2)
        .any(|pair| pair[0] == "NOT" && pair[1] == "setup_hold");
    let declared = raw
        .data_contract
        .required
        .iter()
        .chain(raw.data_contract.optional.iter().flatten())
        .any(|requirement| requirement.capability == "SESSION.ACTIVITY");
    if reads && declared {
        return Ok(());
    }
    incompatible(
        if entry_hold.is_some() {
            "entry.t4_hold"
        } else {
            "ladder_profile_entry_hold"
        },
        "ON read by the entry guard: can_trigger with NOT setup_hold, SESSION.ACTIVITY declared",
        format!(
            "can_trigger {:?}, SESSION.ACTIVITY {}",
            raw.entry.can_trigger,
            if declared { "declared" } else { "not declared" }
        ),
    )
}

fn check_observation_tf(
    body: &Body<'_>,
    params: &PositionPolicyParams,
    trigger_tf: Option<Timeframe>,
) -> Result<(), CompileError> {
    let observation_tf = match params {
        PositionPolicyParams::Swing(SwingPmParams { v2: Some(v2), .. }) => {
            v2.anticipatory_observation_tf
        }
        PositionPolicyParams::Ladder(ladder) => ladder.anticipatory_observation_tf,
        _ => return Ok(()),
    };
    let Some(trigger_tf) = trigger_tf else {
        return Ok(());
    };
    if observation_tf != trigger_tf {
        let key = "anticipatory_observation_tf";
        return Err(body.invalid(
            key,
            body.table.get(key),
            format!(
                "= entry.trigger_tf ({}): ① runs on the lattice's closed bars only",
                trigger_tf.code()
            ),
        ));
    }
    Ok(())
}

/// The exit grammar `ir` pins, read from the IR alone: its `priority_order`
/// must be one grammar's canonical order.
pub fn exit_policy_priority(ir: &NormalizedStrategyIr) -> Result<ExitPriority, CompileError> {
    let body = Body::new(EXIT_SECTION, &ir.exit_policy.body);
    let pin = ir_pin(&body, &ir.policy_refs)?;
    body.reject_unknown(pin, &EXIT_KEYS)?;
    let order = body.order()?;
    ExitPriority::ALL
        .into_iter()
        .find(|grammar| grammar.codes() == order)
        .ok_or_else(|| {
            body.invalid(
                PRIORITY_ORDER,
                body.table.get(PRIORITY_ORDER),
                "a canonical exit order",
            )
        })
}

/// Stage 6's reading (module doc, "What each stage does"): the grammars the
/// pins select, the compatibility row, and both bodies over their pinned
/// defaults.
pub fn resolved_policy_reading(package: &ResolvedPackage) -> Result<PolicyReading, CompileError> {
    let raw = &package.raw;
    let position = Body::new(POSITION_SECTION, &raw.position_policy.body);
    let position_spec = resolved_spec(&position, package)?;
    let position_pin = &position_spec.reference;
    let Some(PolicyGrammar::Position(position_grammar)) = position_spec.grammar else {
        return Err(no_grammar(&position, position_spec, "position"));
    };
    position.reject_unknown(position_pin, position_grammar.keys())?;

    let exit = Body::new(EXIT_SECTION, &raw.exit_policy.body);
    let exit_spec = resolved_spec(&exit, package)?;
    let Some(PolicyGrammar::Exit(exit_grammar)) = exit_spec.grammar else {
        return Err(no_grammar(&exit, exit_spec, "exit"));
    };
    exit.reject_unknown(&exit_spec.reference, &EXIT_KEYS)?;

    let capital = match raw.capital_policy {
        RawCapitalPolicy::RiskBased { .. } => "RISK_BASED",
        RawCapitalPolicy::TargetWeight { .. } => "TARGET_WEIGHT",
        RawCapitalPolicy::FixedNotional { .. } => "FIXED_NOTIONAL",
    };
    let stop_declared = raw.scenario.coordinates.stop.trim() != NONE_SENTINEL;
    check_compatibility(
        position_pin,
        position_grammar,
        (capital, stop_declared),
        &exit_spec.reference,
        exit_grammar,
    )?;

    check_x_model(package, position_grammar)?;

    let merged_position = merged(&position_spec.defaults, &raw.position_policy.body);
    let merged_body = Body::new(POSITION_SECTION, &merged_position);
    let params = read_position(&merged_body, position_grammar)?;
    check_observation_tf(&merged_body, &params, raw.entry.trigger_tf)?;
    check_entry_hold(package, position_pin, &params)?;
    let merged_exit = merged(&exit_spec.defaults, &raw.exit_policy.body);
    check_order(
        &Body::new(EXIT_SECTION, &merged_exit),
        &exit_spec.reference,
        exit_grammar,
    )?;
    Ok(PolicyReading {
        position: params,
        exit: exit_grammar,
    })
}

/// Stage 6's check: [`resolved_policy_reading`] without its value.
pub(crate) fn check_bodies(package: &ResolvedPackage) -> Result<(), CompileError> {
    resolved_policy_reading(package).map(|_| ())
}

/// Stage 7: `section` with every key of the grammar its `policy_ref` pins —
/// the declared value, else the pinned default. The refusals are stage 7's own:
/// a pin stage 3 did not make, or one whose definition has no grammar of the
/// section's kind.
pub(crate) fn expanded_section(
    name: &'static str,
    section: &OpenSection,
    package: &ResolvedPackage,
) -> Result<OpenSection, CompileError> {
    let path = format!("{name}.{POLICY_REF}");
    let spec = package.policies.get(&path).ok_or_else(|| {
        CompileError::DefaultExpansionAmbiguous(format!(
            "{path} was not resolved by RESOLVE_REFS, so there is no grammar to expand"
        ))
    })?;
    let kind = if name == POSITION_SECTION {
        PolicyKind::Position
    } else {
        PolicyKind::Exit
    };
    if spec.grammar.map(PolicyGrammar::kind) != Some(kind) {
        return Err(CompileError::DefaultExpansionAmbiguous(format!(
            "{path} resolves to {}, which has no {} grammar to expand",
            spec.reference.pin(),
            kind.code()
        )));
    }
    Ok(OpenSection {
        version: section.version.clone(),
        body: merged(&spec.defaults, &section.body),
    })
}

/// A registered spec's grammar, checked against its kind and its defaults.
/// `Err` carries the reason
/// [`PolicyRegistry::register`](crate::registry::policy::PolicyRegistry::register)
/// refuses it with.
pub(crate) fn check_spec_grammar(spec: &PolicySpec) -> Result<(), String> {
    let Some(grammar) = spec.grammar else {
        return Ok(());
    };
    if grammar.kind() != spec.kind() {
        return Err(format!(
            "a {} grammar on a {} policy",
            grammar.kind().code(),
            spec.kind().code()
        ));
    }
    if spec.defaults.contains_key(POLICY_REF) {
        return Err("defaults name a policy_ref".to_owned());
    }
    let body = Body::new("defaults", &spec.defaults);
    let read = body
        .reject_unknown(&spec.reference, grammar.keys())
        .and_then(|()| match grammar {
            PolicyGrammar::Position(position) => read_position(&body, position).map(|_| ()),
            PolicyGrammar::Exit(exit) => check_order(&body, &spec.reference, exit),
        });
    read.map_err(|error| error.to_string())
}

// ------------------------------------------------------------------- pins

/// The authored `policy_ref`: required, and a string.
fn reference<'a>(body: &Body<'a>) -> Result<&'a str, CompileError> {
    let Some(value) = body.table.get(POLICY_REF) else {
        return Err(body.invalid(
            POLICY_REF,
            None,
            "required: policy_ref selects the closed grammar",
        ));
    };
    value
        .as_str()
        .ok_or_else(|| body.invalid(POLICY_REF, Some(value), "type = string"))
}

/// The definition stage 3 resolved at `<section>.policy_ref`.
fn resolved_spec<'p>(
    body: &Body<'_>,
    package: &'p ResolvedPackage,
) -> Result<&'p PolicySpec, CompileError> {
    reference(body)?;
    package
        .policies
        .get(&format!("{}.{POLICY_REF}", body.section))
        .ok_or_else(|| {
            body.invalid(
                POLICY_REF,
                body.table.get(POLICY_REF),
                "not resolved by RESOLVE_REFS",
            )
        })
}

/// The pin the IR recorded under the authored reference.
fn ir_pin<'p>(
    body: &Body<'_>,
    pins: &'p BTreeMap<String, PolicyRef>,
) -> Result<&'p PolicyRef, CompileError> {
    let reference = reference(body)?;
    pins.get(reference).ok_or_else(|| {
        body.invalid(
            POLICY_REF,
            body.table.get(POLICY_REF),
            "not pinned in policy_refs",
        )
    })
}

/// A pin whose definition has no grammar of the section's kind.
fn no_grammar(body: &Body<'_>, spec: &PolicySpec, kind: &str) -> CompileError {
    body.invalid(
        POLICY_REF,
        body.table.get(POLICY_REF),
        format!(
            "resolves to {}, whose definition has no {kind} grammar",
            spec.reference.pin()
        ),
    )
}

/// The compatibility table (module doc).
fn check_compatibility(
    position_pin: &PolicyRef,
    position: PositionGrammar,
    (capital, stop_declared): (&str, bool),
    exit_pin: &PolicyRef,
    exit: ExitPriority,
) -> Result<(), CompileError> {
    let (want_capital, want_stop, want_exit) = position.requires();
    let incompatible = |axis: &str, expected: String, actual: String| {
        Err(CompileError::PolicyIncompatible {
            position: position_pin.pin(),
            axis: axis.to_owned(),
            expected,
            actual,
        })
    };
    let stop = |declared: bool| if declared { "declared" } else { NONE_SENTINEL };
    if capital != want_capital {
        return incompatible(
            "capital_policy.kind",
            want_capital.to_owned(),
            capital.to_owned(),
        );
    }
    if stop_declared != want_stop {
        return incompatible(
            "scenario.coordinates.stop",
            stop(want_stop).to_owned(),
            stop(stop_declared).to_owned(),
        );
    }
    if exit != want_exit {
        return incompatible(
            "exit_policy.policy_ref",
            want_exit.code().to_owned(),
            format!("{} ({})", exit_pin.pin(), exit.code()),
        );
    }
    Ok(())
}

/// The §4-1 model is one unit (module doc, "Compatibility"): a
/// [`PositionGrammar::SwingV3`] or [`PositionGrammar::SwingLadder`] package
/// pins exactly one scenario factory, one of [`X_MODEL_SCENARIO_FACTORIES`],
/// and the X-model tranche policy and loss definition; no other package pins
/// any of them — but a package that discovers nothing (no `discovery.policy_ref`: its lots are
/// opened by a person's command and its scenario is that command, `HUMAN_MANUAL`, §9-3) pins
/// no factory.
fn check_x_model(package: &ResolvedPackage, grammar: PositionGrammar) -> Result<(), CompileError> {
    let want = matches!(
        grammar,
        PositionGrammar::SwingV3
            | PositionGrammar::SwingLadder
            | PositionGrammar::SwingLadderProfile
            | PositionGrammar::SwingLadderShape
    );
    let pinned = |path: &str| {
        package
            .policies
            .get(path)
            .map(|spec| spec.reference.clone())
    };
    let position = pinned(&format!("{POSITION_SECTION}.{POLICY_REF}"))
        .map_or_else(|| grammar.code().to_owned(), |pin| pin.pin());
    let incompatible = |axis: &str, expected: &str, actual: String| {
        Err(CompileError::PolicyIncompatible {
            position: position.clone(),
            axis: axis.to_owned(),
            expected: expected.to_owned(),
            actual,
        })
    };
    let factories: Vec<PolicyRef> = package
        .policies
        .iter()
        .filter(|(path, _)| path.starts_with("scenario.policy_refs["))
        .map(|(_, spec)| spec.reference.clone())
        .collect();
    let x_factory = factories
        .iter()
        .any(|pin| X_MODEL_SCENARIO_FACTORIES.contains(&pin.id.as_str()));
    let factory_text = || {
        factories
            .iter()
            .map(PolicyRef::pin)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let commanded = package.raw.discovery.policy_ref.is_none() && factories.is_empty();
    if want && !commanded && !(x_factory && factories.len() == 1) {
        return incompatible(
            "scenario.policy_refs",
            &X_MODEL_SCENARIO_FACTORIES.join(" or "),
            factory_text(),
        );
    }
    if !want && x_factory {
        return incompatible(
            "scenario.policy_refs",
            "a factory other than the SWING_PM_V3 model's",
            factory_text(),
        );
    }
    let tranches = X_MODEL_TRANCHES.join(" or ");
    for (path, ids, expected) in [
        (
            "capital_policy.tranche_policy_ref",
            &X_MODEL_TRANCHES[..],
            tranches.as_str(),
        ),
        (
            "capital_policy.loss_definition_ref",
            &[X_MODEL_LOSS_DEFINITION][..],
            X_MODEL_LOSS_DEFINITION,
        ),
    ] {
        let actual = pinned(path);
        let is_x = actual
            .as_ref()
            .is_some_and(|pin| ids.contains(&pin.id.as_str()));
        let text = actual.map_or_else(|| NONE_SENTINEL.to_owned(), |pin| pin.pin());
        if want && !is_x {
            return incompatible(path, expected, text);
        }
        if !want && is_x {
            return incompatible(path, "a policy other than the SWING_PM_V3 model's", text);
        }
    }
    Ok(())
}

/// `defaults` with `body` over it: the declared value wins, every other key of
/// the grammar keeps its default.
fn merged(defaults: &toml::Table, body: &toml::Table) -> toml::Table {
    let mut table = defaults.clone();
    for (key, value) in body {
        table.insert(key.clone(), value.clone());
    }
    table
}

// ---------------------------------------------------------------- readings

fn read_position(
    body: &Body<'_>,
    grammar: PositionGrammar,
) -> Result<PositionPolicyParams, CompileError> {
    match grammar {
        PositionGrammar::Swing => read_swing(body, false, false).map(PositionPolicyParams::Swing),
        PositionGrammar::SwingV2 => read_swing(body, true, false).map(PositionPolicyParams::Swing),
        PositionGrammar::SwingV3 => read_swing(body, true, true).map(PositionPolicyParams::Swing),
        PositionGrammar::SwingLadder => read_ladder(body, None).map(PositionPolicyParams::Ladder),
        PositionGrammar::SwingLadderProfile => {
            read_ladder(body, Some(true)).map(PositionPolicyParams::Ladder)
        }
        PositionGrammar::SwingLadderShape => {
            read_ladder(body, Some(false)).map(PositionPolicyParams::Ladder)
        }
        PositionGrammar::Accumulate => read_accumulate(body).map(PositionPolicyParams::Accumulate),
    }
}

fn read_swing(body: &Body<'_>, v2: bool, v3: bool) -> Result<SwingPmParams, CompileError> {
    let positive_r = Span::open_low(0, MAX_R_PPM);
    let positive_atr = Span::open_low(0, MAX_ATR_PPM);
    let axes = |body: &Body<'_>| -> Result<u8, CompileError> {
        let key = "reverse_signal_min_axes";
        let count = body.count(key, 1, MAX_FORECAST_AXES)?;
        u8::try_from(count).map_err(|_| body.invalid(key, body.table.get(key), "<= 255"))
    };
    let params = SwingPmParams {
        tp1_r_ppm: body.ppm("tp1_r", positive_r)?,
        tp1_fraction_ppm: body.ppm("tp1_fraction", Span::open(0, PPM))?,
        tp2_r_ppm: body.ppm("tp2_r", positive_r)?,
        tp2_fraction_ppm: body.ppm("tp2_fraction", Span::open_low(0, PPM))?,
        trail_r_ppm: body.ppm("trail_r", positive_r)?,
        chandelier_atr_ppm: body.ppm("chandelier_atr", positive_atr)?,
        stop_rule: body.code(
            "stop_rule",
            &[(StopRule::RaiseOnly.code(), StopRule::RaiseOnly)],
        )?,
        breakeven_fallback_mfe_r_ppm: body.ppm("breakeven_fallback_mfe_r", positive_r)?,
        time_stop_stall_bars: body.count("time_stop_stall_bars", 1, MAX_STALL_BARS)?,
        holding_limit_trading_days: body.count(
            "holding_limit_trading_days",
            1,
            MAX_HOLDING_TRADING_DAYS,
        )?,
        giveback_arm_r_ppm: body.ppm("giveback_arm_r", positive_r)?,
        giveback_frac_ppm: body.ppm("giveback_frac", Span::open(0, PPM))?,
        structure_arm_r_ppm: body.ppm("structure_arm_r", positive_r)?,
        structure_stop_below_ppm: body.ppm(
            "structure_stop_below",
            Span::open_low(0, MAX_STOP_BELOW_PPM),
        )?,
        breakeven_lock_r_ppm: body.ppm("breakeven_lock_r", Span::closed(0, MAX_R_PPM))?,
        runner_structure_buffer_atr_mult_ppm: body
            .ppm("runner_structure_buffer_atr_mult", positive_atr)?,
        reverse_signal_min_mfe_r_ppm: body.ppm("reverse_signal_min_mfe_r", positive_r)?,
        reverse_signal_min_axes: axes(body)?,
        time_stop_min_mfe_r_ppm: body.ppm("time_stop_min_mfe_r", positive_r)?,
        trail_defer_danger_r_ppm: body.ppm("trail_defer_danger_r", positive_r)?,
        tp1_anchor: body.code(
            "tp1_anchor",
            &[
                (Tp1Anchor::RMultiple.code(), Tp1Anchor::RMultiple),
                (
                    Tp1Anchor::StructureTarget.code(),
                    Tp1Anchor::StructureTarget,
                ),
            ],
        )?,
        v2: if v2 { Some(read_swing_v2(body)?) } else { None },
        v3: if v3 { Some(read_swing_v3(body)?) } else { None },
    };
    if params.tp2_r_ppm <= params.tp1_r_ppm {
        return Err(body.invalid(
            "tp2_r",
            body.table.get("tp2_r"),
            format!("> tp1_r ({})", decimal(params.tp1_r_ppm, PPM_DIGITS)),
        ));
    }
    if params.breakeven_lock_r_ppm >= params.breakeven_fallback_mfe_r_ppm {
        return Err(body.invalid(
            "breakeven_lock_r",
            body.table.get("breakeven_lock_r"),
            format!(
                "< breakeven_fallback_mfe_r ({})",
                decimal(params.breakeven_fallback_mfe_r_ppm, PPM_DIGITS)
            ),
        ));
    }
    Ok(params)
}

fn read_swing_v2(body: &Body<'_>) -> Result<SwingV2Params, CompileError> {
    let positive = Span::open_low(0, MAX_R_PPM);
    Ok(SwingV2Params {
        pyramid_arm_mfe_r_ppm: body.ppm("pyramid_arm_mfe_r", positive)?,
        pyramid_max_adds: body.count("pyramid_max_adds", 1, MAX_PYRAMID_ADDS)?,
        pyramid_size_ratio_ppm: body.ppm("pyramid_size_ratio", Span::open(0, PPM))?,
        pyramid_conviction_min_ppm: body.ppm(
            "pyramid_conviction_min",
            Span::open_low(0, MAX_CONVICTION_PPM),
        )?,
        focus_band_atr_ppm: body.ppm("focus_band_atr", Span::open_low(0, MAX_ATR_PPM))?,
        anticipatory_observation_tf: body.code(
            "anticipatory_observation_tf",
            &[
                (Timeframe::M1.code(), Timeframe::M1),
                (Timeframe::M5.code(), Timeframe::M5),
                (Timeframe::M15.code(), Timeframe::M15),
                (Timeframe::M30.code(), Timeframe::M30),
                (Timeframe::H1.code(), Timeframe::H1),
            ],
        )?,
        anticipatory_confirm_bars: body.count("anticipatory_confirm_bars", 1, MAX_CONFIRM_BARS)?,
        anticipatory_rvol_min_ppm: body.ppm("anticipatory_rvol_min", positive)?,
    })
}

fn read_swing_v3(body: &Body<'_>) -> Result<SwingV3Params, CompileError> {
    Ok(SwingV3Params {
        hard_stop_cushion_atr_ppm: body
            .ppm("hard_stop_cushion_atr", Span::open_low(0, MAX_ATR_PPM))?,
        invalidation_confirm_tf: body.code(
            "invalidation_confirm_tf",
            &[(ConfirmTf::D1.code(), ConfirmTf::D1)],
        )?,
        invalidation_confirm_bars: body.count(
            "invalidation_confirm_bars",
            1,
            MAX_INVALIDATION_CONFIRM_BARS,
        )?,
        invalidation_confirm_buffer_bps: body.count(
            "invalidation_confirm_buffer_bps",
            0,
            MAX_INVALIDATION_BUFFER_BPS,
        )?,
        stop_width_cap_ppm: body.percent(
            "stop_width_cap_pct",
            Span::open_low(0, MAX_STOP_WIDTH_CAP_PPM),
        )?,
    })
}

/// A `SWING_PM_V4` body (`profile` = `None`), or one with a ladder profile — the `SWING_PM_V5`
/// one (`Some(true)`, its own loss and entry hold) or the `SWING_PM_V6` shape (`Some(false)`).
fn read_ladder(body: &Body<'_>, profile: Option<bool>) -> Result<SwingLadderParams, CompileError> {
    let positive_r = Span::open_low(0, MAX_R_PPM);
    let positive_atr = Span::open_low(0, MAX_ATR_PPM);
    let axes_key = "reverse_signal_min_axes";
    let axes = body.count(axes_key, 1, MAX_FORECAST_AXES)?;
    let axes = u8::try_from(axes)
        .map_err(|_| body.invalid(axes_key, body.table.get(axes_key), "<= 255"))?;
    Ok(SwingLadderParams {
        stop_rule: body.code(
            "stop_rule",
            &[(StopRule::RaiseOnly.code(), StopRule::RaiseOnly)],
        )?,
        reverse_signal_min_mfe_r_ppm: body.ppm("reverse_signal_min_mfe_r", positive_r)?,
        reverse_signal_min_axes: axes,
        pyramid_max_adds: body.count("pyramid_max_adds", 1, MAX_PYRAMID_ADDS)?,
        pyramid_size_ratio_ppm: body.ppm(
            "pyramid_size_ratio",
            Span::open_low(0, MAX_LADDER_SIZE_RATIO_PPM),
        )?,
        focus_band_atr_ppm: body.ppm("focus_band_atr", positive_atr)?,
        anticipatory_observation_tf: body.code(
            "anticipatory_observation_tf",
            &[
                (Timeframe::M1.code(), Timeframe::M1),
                (Timeframe::M5.code(), Timeframe::M5),
                (Timeframe::M15.code(), Timeframe::M15),
                (Timeframe::M30.code(), Timeframe::M30),
                (Timeframe::H1.code(), Timeframe::H1),
            ],
        )?,
        anticipatory_confirm_bars: body.count("anticipatory_confirm_bars", 1, MAX_CONFIRM_BARS)?,
        anticipatory_rvol_min_ppm: body.ppm("anticipatory_rvol_min", positive_r)?,
        v3: read_swing_v3(body)?,
        pivot_bars: body.count("ladder_pivot_bars", 1, MAX_PIVOT_BARS)?,
        cushion_atr_ppm: body.ppm("ladder_cushion_atr", positive_atr)?,
        intraday_tf: body.code(
            "ladder_intraday_tf",
            &[
                (Timeframe::M30.code(), Timeframe::M30),
                (Timeframe::H1.code(), Timeframe::H1),
            ],
        )?,
        breakeven_fallback_mfe_r_ppm: body.ppm("ladder_breakeven_fallback_mfe_r", positive_r)?,
        breakeven_cost_bps: body.count("ladder_breakeven_cost_bps", 0, MAX_BREAKEVEN_COST_BPS)?,
        pyramid_overheat_atr_ppm: body.ppm("pyramid_overheat_atr", positive_atr)?,
        profile: match profile {
            Some(v5) => Some(read_profile(body, v5)?),
            None => None,
        },
    })
}

/// The profile keys (module doc): the `SWING_PM_V5` profile's (`v5`) or the `SWING_PM_V6`
/// shape's.
fn read_profile(body: &Body<'_>, v5: bool) -> Result<LadderProfile, CompileError> {
    let pairs = body.profile_pairs("ladder_profile_pairs")?;
    let (kr, us) = body.markets("ladder_profile_markets")?;
    let (weights, legs) = body.weights("ladder_profile_amount_weights")?;
    let own = if v5 {
        Some(ProfileV5 {
            loss_ppm: body.percent(
                "ladder_profile_loss_pct",
                Span::open_low(0, MAX_PROFILE_LOSS_PPM),
            )?,
            entry_hold: body.code(
                "ladder_profile_entry_hold",
                &[
                    (EntryHold::On.code(), EntryHold::On),
                    (EntryHold::Observe.code(), EntryHold::Observe),
                ],
            )?,
            hold_zone_atr_ppm: body.ppm(
                "ladder_profile_hold_zone_atr",
                Span::open_low(0, MAX_ATR_PPM),
            )?,
        })
    } else {
        None
    };
    Ok(LadderProfile {
        pairs,
        kr,
        us,
        weights,
        legs,
        stop_width_cap_ppm: body.percent(
            "ladder_profile_stop_width_cap_pct",
            Span::open_low(0, MAX_PROFILE_STOP_WIDTH_PPM),
        )?,
        notional_cap_ppm: body.percent(
            "ladder_profile_notional_cap_pct",
            Span::open_low(0, MAX_PROFILE_NOTIONAL_PPM),
        )?,
        min_leg_gap_atr_ppm: body.ppm(
            "ladder_profile_min_leg_gap_atr",
            Span::closed(0, MAX_ATR_PPM),
        )?,
        leg_ttl_sessions: body.count("ladder_profile_leg_ttl_sessions", 1, MAX_PROFILE_LEG_TTL)?,
        v5: own,
    })
}

fn read_accumulate(body: &Body<'_>) -> Result<AccPmParams, CompileError> {
    let stop_rule = body.code("stop_rule", &[(StopRule::NoStop.code(), StopRule::NoStop)])?;
    let review_days = body.count("review_days", 1, MAX_REVIEW_DAYS)?;
    let hard_review_months =
        body.count("hard_review_months", HARD_REVIEW_MONTHS, HARD_REVIEW_MONTHS)?;
    let trim_growth_threshold_ppm =
        body.percent("trim_growth_threshold_pct", Span::open_low(0, u32::MAX))?;
    let trim_to_ppm = body.percent("trim_to_pct", Span::open_low(0, PPM))?;
    body.sell_inputs("forbidden_sell_inputs")?;
    let deferred_tranche_catchup = body.code(
        "deferred_tranche_catchup",
        &[(
            TrancheCatchup::NoneReplan.code(),
            TrancheCatchup::NoneReplan,
        )],
    )?;
    Ok(AccPmParams {
        stop_rule,
        review_days,
        hard_review_months,
        trim_growth_threshold_ppm,
        trim_to_ppm,
        deferred_tranche_catchup,
    })
}

/// Stage 6 and registration: `priority_order` must be `grammar`'s order,
/// entry for entry.
fn check_order(
    body: &Body<'_>,
    pin: &PolicyRef,
    grammar: ExitPriority,
) -> Result<(), CompileError> {
    let actual = body.order()?;
    if actual != grammar.codes() {
        return Err(CompileError::ExitPriorityMismatch {
            policy: pin.pin(),
            expected: grammar.codes(),
            actual,
        });
    }
    Ok(())
}

// -------------------------------------------------------------------- body

/// An interval of millionths; either end may be open.
#[derive(Clone, Copy)]
struct Span {
    low: u32,
    low_open: bool,
    high: u32,
    high_open: bool,
}

impl Span {
    /// `low < v ≤ high`.
    const fn open_low(low: u32, high: u32) -> Span {
        Span {
            low,
            low_open: true,
            high,
            high_open: false,
        }
    }

    /// `low < v < high`.
    const fn open(low: u32, high: u32) -> Span {
        Span {
            low,
            low_open: true,
            high,
            high_open: true,
        }
    }

    /// `low ≤ v ≤ high`.
    const fn closed(low: u32, high: u32) -> Span {
        Span {
            low,
            low_open: false,
            high,
            high_open: false,
        }
    }

    const fn contains(self, value: u32) -> bool {
        let above = if self.low_open {
            value > self.low
        } else {
            value >= self.low
        };
        let below = if self.high_open {
            value < self.high
        } else {
            value <= self.high
        };
        above && below
    }

    /// `0 < value <= 10`, with the bounds written in `digits` decimal places.
    fn text(self, digits: u32) -> String {
        format!(
            "{} {} value {} {}",
            decimal(self.low, digits),
            if self.low_open { "<" } else { "<=" },
            if self.high_open { "<" } else { "<=" },
            decimal(self.high, digits)
        )
    }
}

/// One body under reading: the section it is, for diagnostics, and its keys.
struct Body<'a> {
    section: &'static str,
    table: &'a toml::Table,
}

impl<'a> Body<'a> {
    const fn new(section: &'static str, table: &'a toml::Table) -> Body<'a> {
        Body { section, table }
    }

    fn invalid(
        &self,
        key: &str,
        value: Option<&toml::Value>,
        constraint: impl Into<String>,
    ) -> CompileError {
        CompileError::PolicyParamInvalid {
            section: self.section.to_owned(),
            key: key.to_owned(),
            value: value.map(render).unwrap_or_default(),
            constraint: constraint.into(),
        }
    }

    /// The value of a key the grammar requires; absence is a refusal, never a
    /// default.
    fn required(&self, key: &str) -> Result<&'a toml::Value, CompileError> {
        self.table
            .get(key)
            .ok_or_else(|| self.invalid(key, None, "required"))
    }

    /// Refuses the first key, in key order, that is neither `policy_ref` nor
    /// declared by the grammar.
    fn reject_unknown(&self, pin: &PolicyRef, declared: &[&str]) -> Result<(), CompileError> {
        match self
            .table
            .keys()
            .find(|key| key.as_str() != POLICY_REF && !declared.contains(&key.as_str()))
        {
            Some(key) => Err(CompileError::PolicyParamUnknown {
                section: self.section.to_owned(),
                policy: pin.pin(),
                key: key.clone(),
            }),
            None => Ok(()),
        }
    }

    /// `value × 10^digits` as an exact `u32` inside `span`; `span` is written
    /// in `digits` decimal places when refused.
    fn scaled(&self, key: &str, digits: u32, span: Span) -> Result<u32, CompileError> {
        let value = self.required(key)?;
        let refused = |constraint: String| self.invalid(key, Some(value), constraint);
        let scaled = exact_scaled(value, digits).map_err(|fault| match fault {
            NumberFault::NotNumber => refused("type = number".to_owned()),
            NumberFault::NotFinite => refused("finite".to_owned()),
            NumberFault::Negative | NumberFault::TooLarge => refused(span.text(digits)),
            NumberFault::TooFine => refused(format!("at most {digits} decimal places")),
        })?;
        if span.contains(scaled) {
            Ok(scaled)
        } else {
            Err(refused(span.text(digits)))
        }
    }

    /// A dimensionless value as ppm.
    fn ppm(&self, key: &str, span: Span) -> Result<u32, CompileError> {
        self.scaled(key, PPM_DIGITS, span)
    }

    /// A percent as ppm of one (`15` → `150_000`); `span` is in ppm and is
    /// written as a percent when refused.
    fn percent(&self, key: &str, span: Span) -> Result<u32, CompileError> {
        self.scaled(key, PERCENT_DIGITS, span)
    }

    /// An integer count in `min ..= max`.
    fn count(&self, key: &str, min: u32, max: u32) -> Result<u32, CompileError> {
        let value = self.required(key)?;
        let Some(raw) = value.as_integer() else {
            return Err(self.invalid(key, Some(value), "type = integer"));
        };
        let range = if min == max {
            format!("= {min}")
        } else {
            format!("{min} <= value <= {max}")
        };
        u32::try_from(raw)
            .ok()
            .filter(|count| (min..=max).contains(count))
            .ok_or_else(|| self.invalid(key, Some(value), range))
    }

    /// One code of a closed vocabulary.
    fn code<T: Copy>(&self, key: &str, vocabulary: &[(&str, T)]) -> Result<T, CompileError> {
        let value = self.required(key)?;
        let Some(text) = value.as_str() else {
            return Err(self.invalid(key, Some(value), "type = string"));
        };
        vocabulary
            .iter()
            .find(|(code, _)| *code == text)
            .map(|(_, meaning)| *meaning)
            .ok_or_else(|| {
                let codes: Vec<&str> = vocabulary.iter().map(|(code, _)| *code).collect();
                self.invalid(key, Some(value), format!("one of {}", codes.join(", ")))
            })
    }

    /// `forbidden_sell_inputs`: every [`SellInput`], each once, in any order.
    fn sell_inputs(&self, key: &str) -> Result<(), CompileError> {
        let value = self.required(key)?;
        let Some(items) = value.as_array() else {
            return Err(self.invalid(key, Some(value), "type = array"));
        };
        let codes: Vec<&str> = SellInput::ALL.iter().map(|input| input.code()).collect();
        let mut seen: Vec<SellInput> = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            let path = format!("{key}[{index}]");
            let Some(text) = item.as_str() else {
                return Err(self.invalid(&path, Some(item), "type = string"));
            };
            let Some(input) = SellInput::ALL
                .into_iter()
                .find(|input| input.code() == text)
            else {
                return Err(self.invalid(
                    &path,
                    Some(item),
                    format!("one of {}", codes.join(", ")),
                ));
            };
            if seen.contains(&input) {
                return Err(self.invalid(&path, Some(item), "uniqueItems = true"));
            }
            seen.push(input);
        }
        if seen.len() != SellInput::ALL.len() {
            return Err(self.invalid(
                key,
                Some(value),
                format!("every forbidden input: {}", codes.join(", ")),
            ));
        }
        Ok(())
    }

    /// The items of a required array of `1..=max` items.
    fn items(&self, key: &str, max: usize) -> Result<&'a Vec<toml::Value>, CompileError> {
        let value = self.required(key)?;
        let Some(items) = value.as_array() else {
            return Err(self.invalid(key, Some(value), "type = array"));
        };
        if items.is_empty() || items.len() > max {
            return Err(self.invalid(key, Some(value), format!("1 <= items <= {max}")));
        }
        Ok(items)
    }

    /// `ladder_profile_pairs`: `"<SETUP>:<Tn>"` items, each a [`SETUP_TIMINGS`]
    /// pair, each once.
    fn profile_pairs(
        &self,
        key: &str,
    ) -> Result<[Option<(&'static str, Timing)>; MAX_PROFILE_PAIRS], CompileError> {
        let items = self.items(key, MAX_PROFILE_PAIRS)?;
        let mut pairs = [None; MAX_PROFILE_PAIRS];
        for (index, item) in items.iter().enumerate() {
            let path = format!("{key}[{index}]");
            let Some(text) = item.as_str() else {
                return Err(self.invalid(&path, Some(item), "type = string"));
            };
            let Some(pair) = setup_pair(text) else {
                return Err(self.invalid(
                    &path,
                    Some(item),
                    "a SETUP_TIMINGS pair as \"<SETUP>:<Tn>\"",
                ));
            };
            if pairs.contains(&Some(pair)) {
                return Err(self.invalid(&path, Some(item), "uniqueItems = true"));
            }
            pairs[index] = Some(pair);
        }
        Ok(pairs)
    }

    /// `ladder_profile_markets`: `KR` / `US`, each once.
    fn markets(&self, key: &str) -> Result<(bool, bool), CompileError> {
        let items = self.items(key, 2)?;
        let (mut kr, mut us) = (false, false);
        for (index, item) in items.iter().enumerate() {
            let path = format!("{key}[{index}]");
            let seen = match item.as_str() {
                Some(code) if code == MarketId::Kr.code() => &mut kr,
                Some(code) if code == MarketId::Us.code() => &mut us,
                Some(_) => return Err(self.invalid(&path, Some(item), "one of KR, US")),
                None => return Err(self.invalid(&path, Some(item), "type = string")),
            };
            if *seen {
                return Err(self.invalid(&path, Some(item), "uniqueItems = true"));
            }
            *seen = true;
        }
        Ok((kr, us))
    }

    /// `ladder_profile_amount_weights`: `1..=3` integers, each `1..=10`.
    fn weights(&self, key: &str) -> Result<([u32; MAX_PROFILE_LEGS], u8), CompileError> {
        let items = self.items(key, MAX_PROFILE_LEGS)?;
        let mut weights = [0; MAX_PROFILE_LEGS];
        for (index, item) in items.iter().enumerate() {
            let path = format!("{key}[{index}]");
            let weight = item
                .as_integer()
                .and_then(|raw| u32::try_from(raw).ok())
                .filter(|weight| (1..=MAX_PROFILE_WEIGHT).contains(weight))
                .ok_or_else(|| {
                    self.invalid(
                        &path,
                        Some(item),
                        format!("integer 1 <= value <= {MAX_PROFILE_WEIGHT}"),
                    )
                })?;
            weights[index] = weight;
        }
        let legs = u8::try_from(items.len())
            .map_err(|_| self.invalid(key, self.table.get(key), "<= 3 items"))?;
        Ok((weights, legs))
    }

    /// `priority_order` as its list of codes: required, an array of strings.
    fn order(&self) -> Result<Vec<String>, CompileError> {
        let value = self.required(PRIORITY_ORDER)?;
        let Some(items) = value.as_array() else {
            return Err(self.invalid(PRIORITY_ORDER, Some(value), "type = array"));
        };
        let mut codes = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            let Some(code) = item.as_str() else {
                return Err(self.invalid(
                    &format!("{PRIORITY_ORDER}[{index}]"),
                    Some(item),
                    "type = string",
                ));
            };
            codes.push(code.to_owned());
        }
        Ok(codes)
    }
}

// ------------------------------------------------------------------ numbers

/// Why a TOML value is not an exact scaled count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NumberFault {
    NotNumber,
    NotFinite,
    Negative,
    TooFine,
    TooLarge,
}

/// `value × 10^digits` as an exact `u32` (module doc, "Exact values").
fn exact_scaled(value: &toml::Value, digits: u32) -> Result<u32, NumberFault> {
    match value {
        toml::Value::Integer(raw) => {
            let magnitude = u64::try_from(*raw).map_err(|_| NumberFault::Negative)?;
            let total = 10_u64
                .checked_pow(digits)
                .and_then(|unit| magnitude.checked_mul(unit))
                .ok_or(NumberFault::TooLarge)?;
            u32::try_from(total).map_err(|_| NumberFault::TooLarge)
        }
        toml::Value::Float(number) if number.is_finite() => {
            decimal_digits(&number.to_string(), digits)
        }
        toml::Value::Float(_) => Err(NumberFault::NotFinite),
        _ => Err(NumberFault::NotNumber),
    }
}

/// A TOML number as an exact count of millionths of one (module doc, "Exact values") — the
/// schema's reading of a dimensionless value outside the open sections (`entry.t4_hold_zone_atr`,
/// FLOW-1018 §1-9); `Err` names the constraint it breaks.
pub(crate) fn exact_ppm(value: &toml::Value) -> Result<u32, &'static str> {
    exact_scaled(value, PPM_DIGITS).map_err(|fault| match fault {
        NumberFault::NotNumber => "type = number",
        NumberFault::NotFinite => "finite",
        NumberFault::Negative => "not negative",
        NumberFault::TooFine => "at most 6 decimal places",
        NumberFault::TooLarge => "at most 4294.967295",
    })
}

/// Reads a finite float's `Display` spelling — digits and at most one point,
/// never an exponent — as `value × 10^digits`.
fn decimal_digits(text: &str, digits: u32) -> Result<u32, NumberFault> {
    let (negative, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let fraction_digits = u32::try_from(fraction.len()).map_err(|_| NumberFault::TooFine)?;
    if fraction_digits > digits {
        return Err(NumberFault::TooFine);
    }
    let mut total: u64 = 0;
    for byte in whole.bytes().chain(fraction.bytes()) {
        if !byte.is_ascii_digit() {
            return Err(NumberFault::NotNumber);
        }
        total = total
            .checked_mul(10)
            .and_then(|shifted| shifted.checked_add(u64::from(byte - b'0')))
            .ok_or(NumberFault::TooLarge)?;
    }
    for _ in fraction_digits..digits {
        total = total.checked_mul(10).ok_or(NumberFault::TooLarge)?;
    }
    if negative && total != 0 {
        return Err(NumberFault::Negative);
    }
    u32::try_from(total).map_err(|_| NumberFault::TooLarge)
}

/// `value / 10^digits` as a short decimal (`10_000_000`, 6 → `10`;
/// `80_000`, 6 → `0.08`).
fn decimal(value: u32, digits: u32) -> String {
    let unit = 10_u64.pow(digits);
    let whole = u64::from(value) / unit;
    let fraction = u64::from(value) % unit;
    if fraction == 0 {
        return whole.to_string();
    }
    let padded = format!("{fraction:0width$}", width = digits as usize);
    format!("{whole}.{}", padded.trim_end_matches('0'))
}
