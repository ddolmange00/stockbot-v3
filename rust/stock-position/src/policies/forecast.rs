//! The multi-axis exit forecast — the only producer of [`ForecastLean`].
//!
//! Port of `stockbot/position/exit_forecast.py::compute_exit_forecast` (the
//! Python original's design notes: `flow_V2/manage/plan.md` §4). The lean it
//! returns is read by three rungs of `STRATEGY.md` §7-1 and by nothing else:
//!
//! * ③.42 역신호 — an `EXIT` lean on a loser whose entry structure broke
//!   ([`crate::policies::giveback::should_reverse_signal_exit`]);
//! * ⑥ 트레일 — an `ADD` lean may defer one runner raise outside the danger band
//!   ([`crate::policies::trail::should_defer_trail_raise`]);
//! * ⑥.5 피라미딩 — "conviction ≥ 1.2 게이트": an add is proposed only on an
//!   `ADD` lean, which is `score ≥ add_thr` with `add_thr = 1.2`
//!   ([`crate::policies::pyramid`]).
//!
//! It never sizes, never sells and never moves a stop: a lean is a judgement,
//! and every rung that reads it keeps its own hard clamps.
//!
//! # Axes
//!
//! | axis | input | contribution in `[-1, 1]` | weight |
//! |---|---|---|---|
//! | ① structure | price vs VWAP, vs the entry-frozen structure level, position in the day's range | sum of the parts, clamped | 1.0 |
//! | ② momentum | Wilder RSI | `(rsi − 50) / 25`, clamped | 0.7 |
//! | ③ volume | RVOL | dry-up `−0.5` below 0.5, surge `+0.4` at or above 2.0, else 0 | 0.5 |
//!
//! `raw = 1.0·structure + 0.7·momentum + 0.5·volume`, then additive biases
//! (regime ±, thesis ≤ 0, catalyst ≥ 0, sector ±) and a clamp to `±3.0`:
//! `EXIT` at or below `−0.8`, `ADD` at or above `1.2`, `HOLD` between — and
//! `HOLD` whenever fewer than two of the three axes had data, unless the
//! thesis channel itself is negative. An absent axis contributes 0 and is not
//! counted; an absent bias is 0 — the Python's "honest degradation".
//!
//! # Numbers
//!
//! The forecast is a weighted **statistic** of floats (an RSI, an RVOL, a
//! position in a range), so it is computed in `f64` with the Python operation
//! order: every two-term expression evaluates left to right, and every Python
//! `sum()` is [`py_sum`] (CPython ≥ 3.12 sums floats with Neumaier's
//! compensation). The lean is then decided by `<=`/`>=` against the same
//! literals, so a case on a threshold lands where the Python put it — pinned by
//! `tests/golden_forecast_pyramid.rs` against
//! `tests/fixtures/manage_grid_parity.json`.
//!
//! # Not ported
//!
//! The Python's LLM interpretation channel (`interpretation_catalyst_severity`
//! × `interpretation_catalyst_max`, OR-merged into the catalyst bias) has no
//! input here. `AGENTS.md` §3 gives an LLM the interpretation and explanation
//! of filings only — never selection, entry or sizing — and a catalyst bias
//! raises the score toward `ADD`, which is the gate of a new pyramid order.
//! Leaving the channel out is the Python with that input absent (`None`), which
//! the Python treats as "no contribution".

use stock_data::screen::pyf::py_sum;

use crate::policies::ForecastLean;

code_enum! {
    /// The market regime the manage path reads (Python `ctx.regime_state`, the
    /// `KospiRegimeState` value strings). Anything else — sideways, unknown,
    /// absent — is no bias.
    pub enum ForecastRegime {
        /// `regime_bias_bull`.
        Bull => "bull",
        /// `regime_bias_bear`.
        Bear => "bear",
        /// No bias (the demote-only contract: never more aggressive than bull).
        Sideways => "sideways",
    }
}

/// The forecast's knobs — `ExitForecastParams` defaults, value for value.
///
/// The Python manage path built these with every default except `add_thr`,
/// which it passed as `ManageParams.pyramid_conviction_add_thr` — default
/// `1.2`, the same number. `STRATEGY.md` §7-1 names that one ("conviction ≥ 1.2
/// 게이트"); the rest are the original's documented priors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExitForecastParams {
    /// Structure axis weight.
    pub w_structure: f64,
    /// Momentum axis weight.
    pub w_momentum: f64,
    /// Volume axis weight.
    pub w_volume: f64,
    /// Price above VWAP `+`, below `−`.
    pub vwap_weight: f64,
    /// Price below the entry structure level.
    pub structure_lo_break: f64,
    /// Price at or above the entry structure level.
    pub structure_lo_hold: f64,
    /// Upper/lower third of the day's range.
    pub day_range_weight: f64,
    /// Range position at or above which the part is `+`.
    pub day_range_hi: f64,
    /// Range position at or below which the part is `−`.
    pub day_range_lo: f64,
    /// RSI neutral point.
    pub rsi_neutral: f64,
    /// RSI distance that saturates the axis.
    pub rsi_scale: f64,
    /// RVOL below this is a dry-up.
    pub dryup_floor: f64,
    /// Dry-up contribution.
    pub dryup_penalty: f64,
    /// RVOL at or above this is a surge.
    pub surge_thr: f64,
    /// Surge contribution.
    pub surge_bonus: f64,
    /// Bull regime bias.
    pub regime_bias_bull: f64,
    /// Bear regime bias.
    pub regime_bias_bear: f64,
    /// `EXIT` at or below this score.
    pub exit_thr: f64,
    /// `ADD` at or above this score (`STRATEGY.md` §7-1 "conviction ≥ 1.2").
    pub add_thr: f64,
    /// The score's clamp.
    pub score_clip: f64,
    /// Axes with data needed for `EXIT`/`ADD`.
    pub min_axes_for_action: u8,
    /// Anticipatory-break progress weight (thesis channel).
    pub thesis_anticipatory_weight: f64,
    /// Dead-money progress weight (thesis channel).
    pub thesis_time_weight: f64,
    /// Bars of stall at which the dead-money progress saturates.
    pub thesis_time_stall_bars: u32,
    /// Excursion below which a held lot is dead money, in R.
    pub thesis_time_min_mfe_r: f64,
    /// Severity normalisation of the catalyst channel.
    pub catalyst_severity_scale: f64,
    /// Catalyst weight.
    pub w_catalyst: f64,
    /// Catalyst cap.
    pub catalyst_cap: f64,
    /// Severity a fresh news-velocity surge maps to; `0` turns the channel off.
    pub velocity_catalyst_severity: f64,
    /// Oldest article age, in seconds, a velocity surge may have.
    pub velocity_catalyst_max_age_sec: f64,
    /// Sector-strength weight.
    pub w_sector: f64,
    /// Sector-strength cap (both signs).
    pub sector_cap: f64,
}

impl ExitForecastParams {
    /// `ExitForecastParams()` — the Python defaults.
    pub const fn canonical() -> ExitForecastParams {
        ExitForecastParams {
            w_structure: 1.0,
            w_momentum: 0.7,
            w_volume: 0.5,
            vwap_weight: 0.5,
            structure_lo_break: -1.0,
            structure_lo_hold: 0.3,
            day_range_weight: 0.3,
            day_range_hi: 0.66,
            day_range_lo: 0.34,
            rsi_neutral: 50.0,
            rsi_scale: 25.0,
            dryup_floor: 0.5,
            dryup_penalty: -0.5,
            surge_thr: 2.0,
            surge_bonus: 0.4,
            regime_bias_bull: 0.4,
            regime_bias_bear: -0.5,
            exit_thr: -0.8,
            add_thr: 1.2,
            score_clip: 3.0,
            min_axes_for_action: 2,
            thesis_anticipatory_weight: 1.5,
            thesis_time_weight: 0.8,
            thesis_time_stall_bars: 5,
            thesis_time_min_mfe_r: 0.5,
            catalyst_severity_scale: 30.0,
            w_catalyst: 0.4,
            catalyst_cap: 0.4,
            velocity_catalyst_severity: 10.0,
            velocity_catalyst_max_age_sec: 23_400.0,
            w_sector: 0.3,
            sector_cap: 0.3,
        }
    }
}

/// Everything one forecast reads: the lot's entry geometry and the caller's
/// axes. `None` is unknown — the axis contributes nothing and is not counted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastInputs {
    /// The decision price.
    pub last_price: f64,
    /// Session VWAP.
    pub vwap: Option<f64>,
    /// The entry-frozen structural level.
    pub structure_lo: Option<f64>,
    /// Session high so far.
    pub day_high: Option<f64>,
    /// Session low so far.
    pub day_low: Option<f64>,
    /// Wilder RSI.
    pub rsi: Option<f64>,
    /// Relative volume.
    pub rvol: Option<f64>,
    /// Market regime.
    pub regime: Option<ForecastRegime>,
    /// Consecutive observations below the structure level (the §7-1 ①
    /// anticipatory exit's streak).
    pub anticipatory_below_streak: Option<u32>,
    /// Observations that confirm the anticipatory break; `0` reads as the
    /// Python's fallback `3`.
    pub anticipatory_confirm_polls: u32,
    /// Bars held.
    pub bars_held: Option<u32>,
    /// Cost basis per share.
    pub entry_price: f64,
    /// `entry − risk anchor`, the R the lot is managed in.
    pub per_share_risk: f64,
    /// Highest mark seen.
    pub high_water: f64,
    /// Severity of the best positive filing of the day, `[0, 30]`.
    pub positive_catalyst_severity: Option<f64>,
    /// A news-velocity surge was observed.
    pub news_velocity_surge: bool,
    /// Age of the article behind the surge, seconds.
    pub news_catalyst_age_sec: Option<f64>,
    /// Sector relative strength, `[-1, 1]`.
    pub sector_strength: Option<f64>,
}

/// One forecast with its attribution (Python `ExitForecast`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExitForecast {
    /// The lean.
    pub lean: ForecastLean,
    /// Effective score: biases added and clamped.
    pub score: f64,
    /// Weighted sum of the axes, before the biases.
    pub raw_score: f64,
    /// Structure axis, before its weight.
    pub structure: f64,
    /// Momentum axis, before its weight.
    pub momentum: f64,
    /// Volume axis, before its weight.
    pub volume: f64,
    /// Regime bias.
    pub regime_bias: f64,
    /// Axes that had data (of the three).
    pub n_axes_present: u8,
    /// Thesis-invalidation bias, `≤ 0`.
    pub thesis_bias: f64,
    /// Catalyst bias, `≥ 0`.
    pub catalyst_bias: f64,
    /// Sector bias.
    pub sector_bias: f64,
}

/// Python `_clamp(v, lo, hi) = max(lo, min(hi, v))`.
fn clamp(value: f64, lo: f64, hi: f64) -> f64 {
    py_max(lo, py_min(hi, value))
}

/// Python `min(a, b)` on floats: the first of equals, `b` only when strictly
/// smaller.
fn py_min(a: f64, b: f64) -> f64 {
    if b < a { b } else { a }
}

/// Python `max(a, b)` on floats: the first of equals, `b` only when strictly
/// larger.
fn py_max(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}

fn present(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite())
}

/// ① price vs VWAP, the entry structure level and the day's range.
fn structure_axis(inputs: &ForecastInputs, p: &ExitForecastParams) -> (f64, bool) {
    let price = inputs.last_price;
    let mut parts: Vec<f64> = Vec::with_capacity(3);
    let mut have = false;
    if let Some(vwap) = present(inputs.vwap).filter(|v| *v > 0.0) {
        have = true;
        parts.push(if price > vwap {
            p.vwap_weight
        } else {
            -p.vwap_weight
        });
    }
    if let Some(level) = present(inputs.structure_lo) {
        have = true;
        parts.push(if price < level {
            p.structure_lo_break
        } else {
            p.structure_lo_hold
        });
    }
    if let (Some(high), Some(low)) = (present(inputs.day_high), present(inputs.day_low))
        && high > low
    {
        have = true;
        let pos_in_range = (price - low) / (high - low);
        if pos_in_range >= p.day_range_hi {
            parts.push(p.day_range_weight);
        } else if pos_in_range <= p.day_range_lo {
            parts.push(-p.day_range_weight);
        }
    }
    if !have {
        return (0.0, false);
    }
    (clamp(py_sum(parts), -1.0, 1.0), true)
}

/// ② Wilder RSI.
fn momentum_axis(inputs: &ForecastInputs, p: &ExitForecastParams) -> (f64, bool) {
    match present(inputs.rsi) {
        None => (0.0, false),
        Some(rsi) => (clamp((rsi - p.rsi_neutral) / p.rsi_scale, -1.0, 1.0), true),
    }
}

/// ③ RVOL dry-up or surge.
fn volume_axis(inputs: &ForecastInputs, p: &ExitForecastParams) -> (f64, bool) {
    let Some(rvol) = present(inputs.rvol).filter(|v| *v >= 0.0) else {
        return (0.0, false);
    };
    if rvol < p.dryup_floor {
        return (clamp(p.dryup_penalty, -1.0, 1.0), true);
    }
    if rvol >= p.surge_thr {
        return (clamp(p.surge_bonus, -1.0, 1.0), true);
    }
    (0.0, true)
}

/// ④ regime bias.
fn regime_bias(inputs: &ForecastInputs, p: &ExitForecastParams) -> f64 {
    match inputs.regime {
        Some(ForecastRegime::Bull) => p.regime_bias_bull,
        Some(ForecastRegime::Bear) => p.regime_bias_bear,
        Some(ForecastRegime::Sideways) | None => 0.0,
    }
}

/// Thesis invalidation (`≤ 0`): anticipatory-break progress and dead money.
fn thesis_bias(inputs: &ForecastInputs, p: &ExitForecastParams) -> f64 {
    let mut parts: Vec<f64> = Vec::with_capacity(2);
    if let Some(streak) = inputs.anticipatory_below_streak.filter(|s| *s > 0) {
        let conf = if inputs.anticipatory_confirm_polls < 1 {
            3
        } else {
            inputs.anticipatory_confirm_polls
        };
        let progress = py_min(1.0, f64::from(streak) / f64::from(conf));
        parts.push(-p.thesis_anticipatory_weight * progress);
    }
    if let Some(bars) = inputs.bars_held.filter(|b| *b > 0) {
        let r = inputs.per_share_risk;
        if r > 0.0 && inputs.last_price.is_finite() {
            let hw = py_max(inputs.high_water, inputs.last_price);
            let mfe_r = if hw > inputs.entry_price {
                (hw - inputs.entry_price) / r
            } else {
                0.0
            };
            if mfe_r < p.thesis_time_min_mfe_r {
                let tprog = py_min(1.0, f64::from(bars) / f64::from(p.thesis_time_stall_bars));
                parts.push(-p.thesis_time_weight * tprog);
            }
        }
    }
    if parts.is_empty() {
        return 0.0;
    }
    clamp(py_sum(parts), -p.score_clip, 0.0)
}

/// Positive catalyst (`≥ 0`): a filing's severity, OR-merged with a fresh
/// news-velocity surge. Never toward `EXIT`, never opens the axis gate.
fn catalyst_bias(inputs: &ForecastInputs, p: &ExitForecastParams) -> f64 {
    let mut severity = present(inputs.positive_catalyst_severity).filter(|s| *s > 0.0);
    if p.velocity_catalyst_severity > 0.0
        && inputs.news_velocity_surge
        && let Some(age) = present(inputs.news_catalyst_age_sec)
        && (0.0..=p.velocity_catalyst_max_age_sec).contains(&age)
    {
        let velocity = p.velocity_catalyst_severity;
        severity = Some(match severity {
            None => velocity,
            Some(filed) => py_max(filed, velocity),
        });
    }
    let Some(severity) = severity else {
        return 0.0;
    };
    let norm = clamp(severity / p.catalyst_severity_scale, 0.0, 1.0);
    clamp(norm * p.w_catalyst, 0.0, p.catalyst_cap)
}

/// Sector relative strength (±), never opens the axis gate.
fn sector_bias(inputs: &ForecastInputs, p: &ExitForecastParams) -> f64 {
    match present(inputs.sector_strength) {
        None => 0.0,
        Some(strength) => clamp(
            clamp(strength, -1.0, 1.0) * p.w_sector,
            -p.sector_cap,
            p.sector_cap,
        ),
    }
}

/// `compute_exit_forecast`: the axes, the biases, the clamp and the lean.
///
/// Pure and total: every input is either a finite number or absent (a
/// non-finite one reads as absent, as the Python's `math.isfinite` guards do).
pub fn compute_exit_forecast(inputs: &ForecastInputs, p: &ExitForecastParams) -> ExitForecast {
    let (s_val, s_have) = structure_axis(inputs, p);
    let (m_val, m_have) = momentum_axis(inputs, p);
    let (v_val, v_have) = volume_axis(inputs, p);
    let n_present = u8::from(s_have) + u8::from(m_have) + u8::from(v_have);

    let raw = p.w_structure * s_val + p.w_momentum * m_val + p.w_volume * v_val;
    let bias = regime_bias(inputs, p);
    let thesis = thesis_bias(inputs, p);
    let catalyst = catalyst_bias(inputs, p);
    let sector = sector_bias(inputs, p);
    let eff = clamp(
        raw + bias + thesis + catalyst + sector,
        -p.score_clip,
        p.score_clip,
    );

    let action_ok = n_present >= p.min_axes_for_action || thesis < 0.0;
    let lean = if !action_ok {
        ForecastLean::Hold
    } else if eff <= p.exit_thr {
        ForecastLean::Exit
    } else if eff >= p.add_thr {
        ForecastLean::Add
    } else {
        ForecastLean::Hold
    };

    ExitForecast {
        lean,
        score: eff,
        raw_score: raw,
        structure: s_val,
        momentum: m_val,
        volume: v_val,
        regime_bias: bias,
        n_axes_present: n_present,
        thesis_bias: thesis,
        catalyst_bias: catalyst,
        sector_bias: sector,
    }
}
