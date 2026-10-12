//! Playbook score → grade → one risk tier (`plan/impl/STR-32-playbooks.md`
//! §0-2, 정민님 2026-10-13 03:2x; rule [`SCORE_RULE`]).
//!
//! §0-1 removed every multiplicative size reduction and every AND-stacked
//! entry filter. The indicators those filters read are not dropped: each
//! playbook gathers them into **one weighted score**, the score gives **one
//! grade**, and the grade gives **one risk tier**. Nothing here gates an
//! entry — a triggered entry is taken at whatever grade it has, and the lowest
//! tier is half the base, never zero.
//!
//! # Arithmetic (all integer, millionths)
//!
//! * Each indicator row has a weight `w` in ppm and a normalization [`Norm`]
//!   from its raw value to `f ∈ [0, 1]`, carried as `f_ppm ∈ 0..=1_000_000`.
//! * `score_ppm = ⌊Σ w·f_ppm / Σ w⌋`, both sums over the **known** rows only.
//!   An unknown row is neither 0 nor "normal": it leaves the denominator and
//!   shows in `coverage_ppm = ⌊Σ w(known) · 10⁶ / Σ w(all)⌋` (AGENTS §3).
//! * Grade: A ≥ 0.75 · B ≥ 0.55 · C ≥ 0.35 · D otherwise [U]. The floor in
//!   `score_ppm` keeps the boundaries exact (`⌊x⌋ ≥ 750_000 ⇔ x ≥ 750_000`).
//! * Coverage below 0.5 sets the grade to **B** — the base risk — and says so
//!   (`coverage_low`), whatever the score (STR-32 §0-2 amended, lead 46
//!   2026-10-13: most producers do not exist yet, and a C cap would cut every
//!   entry to 0.75 — a hidden reduction against decision h). No known row at
//!   all is coverage 0: no score, grade B, `coverage_low`.
//! * Tier: A 1.25 · B 1.00 · C 0.75 · D 0.50 of the base [U]. The base is what
//!   sizing uses today (B = today): the package `risk_bp` for single entries,
//!   NAV 4 % = 400 bp for the PB-PULL ladder (so A 500 · B 400 · C 300 · D 200).
//!   [`ScoreCard::apply_tier`] is the only sizing hook. Position caps (30 %
//!   per name, ADV, cash) still cut from above — they are feasibility, not
//!   scoring.
//!
//! Only `f_ppm` uses floating point (one clamped linear map and one rounding
//! per row, IEEE-deterministic); everything after it is integer. A raw value
//! that is not finite (NaN, ±∞) is unknown and flagged
//! [`IndicatorStatus::NonFinite`] — it never reaches the arithmetic.
//!
//! # Tables
//!
//! §0-2 defines tables for PB-BRK (VCP included), PB-BRK-PB, PB-PULL, PB-REV and
//! PB-MOM. It defines **none for PB-RET or PB-EVT**: [`table`] and [`score`]
//! return `None` for them, and the caller keeps the base risk (= tier B)
//! unchanged. Giving them grade D (no known indicator) would halve their risk
//! for a table nobody wrote — that is a lead decision, not a kernel default.
//!
//! A §0-2 indicator that names several measures (e.g. PB-BRK "base quality =
//! contraction count · last contraction width · volume dry-up") is split into
//! one row per measure, the §0-2 weight shared equally among them (`group` =
//! the §0-2 indicator, `id` = the measure). Each row is known or unknown on its
//! own, so a missing measure costs only its share of coverage. The equal share
//! is itself [U].
//!
//! Every anchor and every split is **[U] — preregistered initial values**,
//! recalibrated on Shadow forward n ≥ 100 per playbook (§0-2). Changing any of
//! them is a new [`SCORE_RULE`] and a new package version (§11 trial).

use std::cmp::Ordering;

use super::Playbook;
use crate::policy_params::PPM;

/// Rule version of this module (bump on any change of a table, anchor,
/// boundary or tier).
pub const SCORE_RULE: &str = "playbook_score.2026-10-13.5";

/// Grade boundaries in ppm of score [U].
pub const GRADE_A_MIN_PPM: u32 = 750_000;
/// See [`GRADE_A_MIN_PPM`].
pub const GRADE_B_MIN_PPM: u32 = 550_000;
/// See [`GRADE_A_MIN_PPM`].
pub const GRADE_C_MIN_PPM: u32 = 350_000;
/// Coverage under this sets the grade to B (the base risk), `coverage_low`.
pub const COVERAGE_CAP_PPM: u32 = 500_000;

/// The entry threshold (STR-32 §0-3 5, 정민님 2026-10-13 05:3x "일정 수치 이상이면
/// 진입" = 0.35, the grade-D boundary): a card under it does not enter — the
/// planner records the score instead (`score_below_threshold`). The one
/// filter the score is; a card with coverage under 0.5 is B and enters.
pub const ENTRY_THRESHOLD_PPM: u32 = GRADE_C_MIN_PPM;

/// Risk tier per grade in ppm of the base [U].
pub const TIER_A_PPM: u32 = 1_250_000;
/// See [`TIER_A_PPM`].
pub const TIER_B_PPM: u32 = 1_000_000;
/// See [`TIER_A_PPM`].
pub const TIER_C_PPM: u32 = 750_000;
/// See [`TIER_A_PPM`].
pub const TIER_D_PPM: u32 = 500_000;

/// A normalization from a raw value to `f_ppm ∈ 0..=1_000_000`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Norm {
    /// Clamped linear: `f = 0` at or beyond `zero_at`, `f = 1` at or beyond
    /// `one_at`, linear in between. `zero_at < one_at` = higher is better,
    /// `zero_at > one_at` = lower is better. A 0/1 flag is
    /// `Linear { zero_at: 0.0, one_at: 1.0 }`.
    Linear {
        /// Raw value scoring 0 (and everything on its far side).
        zero_at: f64,
        /// Raw value scoring 1 (and everything on its far side).
        one_at: f64,
    },
}

impl Norm {
    /// `f_ppm` of a finite raw value; `None` for NaN or ±∞.
    pub fn f_ppm(self, raw: f64) -> Option<u32> {
        if !raw.is_finite() {
            return None;
        }
        match self {
            Norm::Linear { zero_at, one_at } => {
                let t = ((raw - zero_at) / (one_at - zero_at)).clamp(0.0, 1.0);
                // t ∈ [0, 1] and finite (the table's anchors differ), so the
                // product is in [0, 10⁶] and the cast is exact after rounding.
                Some((t * f64::from(PPM)).round() as u32)
            }
        }
    }

    /// `true` when a higher raw value scores higher.
    pub fn higher_is_better(self) -> bool {
        match self {
            Norm::Linear { zero_at, one_at } => one_at > zero_at,
        }
    }
}

/// One row of a playbook's table.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Indicator {
    /// The §0-2 indicator this row belongs to (`rvol_tod`, `base_quality`, …).
    pub group: &'static str,
    /// The measure this row reads: the input id the caller supplies.
    pub id: &'static str,
    /// Weight in ppm; a playbook's rows sum to exactly 1_000_000.
    pub weight_ppm: u32,
    /// Raw → `f` (anchors [U]).
    pub norm: Norm,
}

const fn row(
    group: &'static str,
    id: &'static str,
    weight_ppm: u32,
    zero_at: f64,
    one_at: f64,
) -> Indicator {
    Indicator {
        group,
        id,
        weight_ppm,
        norm: Norm::Linear { zero_at, one_at },
    }
}

// Input ids. The same id means the same measure in every playbook; its
// anchors may differ per playbook (a row property).

/// Time-of-day RVOL: volume cumulated to this minute ÷ the mean cumulated
/// volume at the same offset of past sessions (`stock_data::intraday_levels`).
pub const RVOL_TOD: &str = "rvol_tod";
/// Contractions in the base (count, VCP T-count).
pub const BASE_CONTRACTIONS: &str = "base_contractions";
/// Depth of the base's last contraction, % of its high.
pub const BASE_LAST_CONTRACTION_PCT: &str = "base_last_contraction_pct";
/// Mean volume of the base's last contraction ÷ the 50-session mean volume.
pub const BASE_VOLUME_DRYUP_RATIO: &str = "base_volume_dryup_ratio";
/// 3-month (63-session) return minus the market index's, percentage points.
pub const RS_3M_VS_MARKET_PP: &str = "rs_3m_vs_market_pp";
/// 3-month (63-session) return minus the sector index's, percentage points.
pub const RS_3M_VS_SECTOR_PP: &str = "rs_3m_vs_sector_pp";
/// Market index close ÷ its SMA200 − 1, %.
pub const REGIME_INDEX_VS_SMA200_PCT: &str = "regime_index_vs_sma200_pct";
/// Share of the market's members closing above their SMA50, %.
pub const BREADTH_ABOVE_SMA50_PCT: &str = "breadth_above_sma50_pct";
/// Breakout bar close location `(close − low) / (high − low)`, 0..1.
pub const BREAKOUT_CLOSE_LOCATION: &str = "breakout_close_location";
/// Entry price ÷ pivot − 1, % (the chase cap is 5 %).
pub const ENTRY_PIVOT_DISTANCE_PCT: &str = "entry_pivot_distance_pct";
/// Breakout session volume ÷ 50-session mean volume.
pub const BREAKOUT_VOLUME_MULTIPLE: &str = "breakout_volume_multiple";
/// Mean volume of the pullback sessions ÷ 50-session mean volume.
pub const PULLBACK_VOLUME_RATIO: &str = "pullback_volume_ratio";
/// Pullback depth from the post-breakout high, in D1 ATR.
pub const PULLBACK_DEPTH_ATR: &str = "pullback_depth_atr";
/// M5 reclaim close minus the reclaimed level (the prior M5 high or the
/// broken low), in M5 ATR.
pub const M5_RECLAIM_STRENGTH_ATR: &str = "m5_reclaim_strength_atr";
/// Independent levels (engines) overlapping the zone (`level_confluence`
/// count).
pub const ZONE_EVIDENCE_COUNT: &str = "zone_evidence_count";
/// Distinct timeframes (M15, H1, D1, W1) among the zone's levels.
pub const ZONE_TIMEFRAME_COUNT: &str = "zone_timeframe_count";
/// D1 structure is higher highs and higher lows: 1, else 0.
pub const TREND_D1_HH_HL: &str = "trend_d1_hh_hl";
/// W1 structure is higher highs and higher lows: 1, else 0.
pub const TREND_W1_HH_HL: &str = "trend_w1_hh_hl";
/// SMA50 change over the last 20 sessions, %.
pub const TREND_SMA50_SLOPE_PCT: &str = "trend_sma50_slope_pct";
/// Distance from entry to the next resistance zone ÷ risk per share (R).
pub const NEXT_RESISTANCE_R: &str = "next_resistance_r";
/// Capitulation (spring) session volume ÷ 50-session mean volume.
pub const CAPITULATION_VOLUME_MULTIPLE: &str = "capitulation_volume_multiple";
/// Rank on the market's intraday gainers list (1 = top).
pub const INTRADAY_RANK: &str = "intraday_rank";
/// Change from the previous close, %.
pub const INTRADAY_CHANGE_PCT: &str = "intraday_change_pct";
/// Rank of (own return − sector index return) within the sector (1 = leader).
pub const SECTOR_LEADER_RANK: &str = "sector_leader_rank";
/// An approved disclosure or news fact dated today: 1, none: 0. A fact, not
/// an LLM judgement — the LLM has no sizing role (AGENTS §3).
pub const CATALYST_TODAY: &str = "catalyst_today";
/// The atlas sector's cap-weighted change today, % (02 `score_inputs.rs`; in session the rank
/// lines' or the HOT M1s', out of session the latest session's D1).
pub const SECTOR_RETURN_TODAY_PCT: &str = "sector_return_today_pct";
/// The sector's members on a fresh rank list or up 25 % or more (02).
pub const SECTOR_HOT_COUNT: &str = "sector_hot_count";
/// The sector's 20-session cap-weighted return over the market's, ranked to [−1, 1] (02,
/// `sector_rs`; 1 = the strongest sector).
pub const SECTOR_RS_STRENGTH: &str = "sector_rs_strength";
/// (price − session VWAP) ÷ the session VWAP σ.
pub const VWAP_POSITION_SIGMA: &str = "vwap_position_sigma";

/// PB-BRK (VCP included). §0-2: time-of-day RVOL 0.25 · base quality 0.20 ·
/// RS vs market and sector 3M 0.20 · regime and breadth 0.15 · breakout bar
/// close location 0.10 · entry's distance from the pivot (closer better) 0.10.
pub static BRK: [Indicator; 13] = [
    // [U] 1.0× = an ordinary minute, 3.0× = a full-conviction breakout.
    row("rvol_tod", RVOL_TOD, 212_500, 1.0, 3.0),
    // [U] one contraction = no tightening, four = a complete VCP.
    row("base_quality", BASE_CONTRACTIONS, 56_667, 1.0, 4.0),
    // [U] 15 % last contraction = loose, 3 % = tight.
    row("base_quality", BASE_LAST_CONTRACTION_PCT, 56_667, 15.0, 3.0),
    // [U] last contraction at average volume = no dry-up, 0.4× = dried up.
    row("base_quality", BASE_VOLUME_DRYUP_RATIO, 56_666, 1.0, 0.4),
    // [U] in line with the market = 0, +20 pp over 3M = 1.
    row("relative_strength", RS_3M_VS_MARKET_PP, 85_000, 0.0, 20.0),
    // [U] in line with the sector = 0, +10 pp over 3M = 1.
    row("relative_strength", RS_3M_VS_SECTOR_PP, 85_000, 0.0, 10.0),
    // [U] index 5 % under its SMA200 = 0, 5 % over = 1.
    row(
        "regime_breadth",
        REGIME_INDEX_VS_SMA200_PCT,
        63_750,
        -5.0,
        5.0,
    ),
    // [U] 30 % of members over SMA50 = 0, 70 % = 1.
    row(
        "regime_breadth",
        BREADTH_ABOVE_SMA50_PCT,
        63_750,
        30.0,
        70.0,
    ),
    // [U] mid-bar close = 0, close at the high = 1 (upper third ≈ 0.33).
    row("close_location", BREAKOUT_CLOSE_LOCATION, 85_000, 0.5, 1.0),
    // [U] at the pivot = 1, the 5 % chase cap = 0.
    row("pivot_distance", ENTRY_PIVOT_DISTANCE_PCT, 85_000, 5.0, 0.0),
    // §0-3 sector heat (정민님 2026-10-13 05:3x, 02's producers): every playbook,
    // 0.15 in all, the other rows scaled by 0.85 [U].
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 50_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 50_000, 0.0, 3.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 50_000, -1.0, 1.0),
];

/// PB-BRK-PB. §0-2: breakout volume multiple 0.25 · pullback volume dry-up
/// 0.20 · RS 0.20 · pullback depth (shallower better) 0.15 · M5 reclaim
/// strength 0.10 · regime 0.10.
pub static BRK_PB: [Indicator; 10] = [
    // [U] average volume = 0, 3× the 50-session mean = 1 (arm floor 1.4×).
    row(
        "breakout_volume",
        BREAKOUT_VOLUME_MULTIPLE,
        212_500,
        1.0,
        3.0,
    ),
    // [U] pullback at average volume = 0, 0.4× = 1.
    row(
        "pullback_volume_dryup",
        PULLBACK_VOLUME_RATIO,
        170_000,
        1.0,
        0.4,
    ),
    // [U] as PB-BRK.
    row("relative_strength", RS_3M_VS_MARKET_PP, 85_000, 0.0, 20.0),
    // [U] as PB-BRK.
    row("relative_strength", RS_3M_VS_SECTOR_PP, 85_000, 0.0, 10.0),
    // [U] 0.5 ATR off the high = 1, 2.5 ATR = 0.
    row("pullback_depth", PULLBACK_DEPTH_ATR, 127_500, 2.5, 0.5),
    // [U] a close just at the reclaimed level = 0, 1 M5 ATR over = 1.
    row(
        "reclaim_strength",
        M5_RECLAIM_STRENGTH_ATR,
        85_000,
        0.0,
        1.0,
    ),
    // [U] as PB-BRK.
    row("regime", REGIME_INDEX_VS_SMA200_PCT, 85_000, -5.0, 5.0),
    // §0-3 sector heat (정민님 2026-10-13 05:3x, 02's producers): every playbook,
    // 0.15 in all, the other rows scaled by 0.85 [U].
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 50_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 50_000, 0.0, 3.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 50_000, -1.0, 1.0),
];

/// PB-PULL. §0-2: zone strength = overlapping evidence and timeframes 0.30 ·
/// trend quality = D1·W1 HH/HL and MA slope 0.20 · pullback volume dry-up
/// 0.15 · RS 0.15 · distance to the next resistance ÷ risk 0.10 · regime 0.10.
pub static PULL: [Indicator; 13] = [
    // [U] a single level = 0, four overlapping = 1.
    row("zone_strength", ZONE_EVIDENCE_COUNT, 127_500, 1.0, 4.0),
    // [U] one timeframe = 0, three = 1.
    row("zone_strength", ZONE_TIMEFRAME_COUNT, 127_500, 1.0, 3.0),
    // [U] flag.
    row("trend_quality", TREND_D1_HH_HL, 56_667, 0.0, 1.0),
    // [U] flag.
    row("trend_quality", TREND_W1_HH_HL, 56_667, 0.0, 1.0),
    // [U] flat SMA50 = 0, +5 % over 20 sessions = 1.
    row("trend_quality", TREND_SMA50_SLOPE_PCT, 56_666, 0.0, 5.0),
    // [U] as PB-BRK-PB.
    row(
        "pullback_volume_dryup",
        PULLBACK_VOLUME_RATIO,
        127_500,
        1.0,
        0.4,
    ),
    // [U] as PB-BRK.
    row("relative_strength", RS_3M_VS_MARKET_PP, 63_750, 0.0, 20.0),
    // [U] as PB-BRK.
    row("relative_strength", RS_3M_VS_SECTOR_PP, 63_750, 0.0, 10.0),
    // [U] 1R of room = 0, 3R = 1.
    row("resistance_room", NEXT_RESISTANCE_R, 85_000, 1.0, 3.0),
    // [U] as PB-BRK.
    row("regime", REGIME_INDEX_VS_SMA200_PCT, 85_000, -5.0, 5.0),
    // §0-3 sector heat (정민님 2026-10-13 05:3x, 02's producers): every playbook,
    // 0.15 in all, the other rows scaled by 0.85 [U].
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 50_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 50_000, 0.0, 3.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 50_000, -1.0, 1.0),
];

/// PB-REV. §0-2: capitulation volume 0.30 · reclaim strength 0.20 · zone
/// strength at the spring 0.20 · regime and breadth 0.15 · RS 0.15.
pub static REV: [Indicator; 11] = [
    // [U] 1.5× the 50-session mean = 0, 4× = 1.
    row(
        "capitulation_volume",
        CAPITULATION_VOLUME_MULTIPLE,
        255_000,
        1.5,
        4.0,
    ),
    // [U] as PB-BRK-PB.
    row(
        "reclaim_strength",
        M5_RECLAIM_STRENGTH_ATR,
        170_000,
        0.0,
        1.0,
    ),
    // [U] as PB-PULL.
    row("zone_strength", ZONE_EVIDENCE_COUNT, 85_000, 1.0, 4.0),
    // [U] as PB-PULL.
    row("zone_strength", ZONE_TIMEFRAME_COUNT, 85_000, 1.0, 3.0),
    // [U] as PB-BRK.
    row(
        "regime_breadth",
        REGIME_INDEX_VS_SMA200_PCT,
        63_750,
        -5.0,
        5.0,
    ),
    // [U] as PB-BRK.
    row(
        "regime_breadth",
        BREADTH_ABOVE_SMA50_PCT,
        63_750,
        30.0,
        70.0,
    ),
    // [U] as PB-BRK.
    row("relative_strength", RS_3M_VS_MARKET_PP, 63_750, 0.0, 20.0),
    // [U] as PB-BRK.
    row("relative_strength", RS_3M_VS_SECTOR_PP, 63_750, 0.0, 10.0),
    // §0-3 sector heat (정민님 2026-10-13 05:3x, 02's producers): every playbook,
    // 0.15 in all, the other rows scaled by 0.85 [U].
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 50_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 50_000, 0.0, 3.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 50_000, -1.0, 1.0),
];

/// PB-BRK in a `RANGE` regime (STR-32 §0-3 4, 정민님 05:1x: "돌파의 거래량 가중은 상승추세 0.25·박스
/// 0.35"): the breakout volume 0.2975 (0.35 × 0.85), the two RS rows giving it up [U].
pub static BRK_RANGE: [Indicator; 13] = [
    // [U] 1.0× = an ordinary minute, 3.0× = a full-conviction breakout.
    row("rvol_tod", RVOL_TOD, 297_500, 1.0, 3.0),
    // [U] one contraction = no tightening, four = a complete VCP.
    row("base_quality", BASE_CONTRACTIONS, 56_667, 1.0, 4.0),
    // [U] 15 % last contraction = loose, 3 % = tight.
    row("base_quality", BASE_LAST_CONTRACTION_PCT, 56_667, 15.0, 3.0),
    // [U] last contraction at average volume = no dry-up, 0.4× = dried up.
    row("base_quality", BASE_VOLUME_DRYUP_RATIO, 56_666, 1.0, 0.4),
    // [U] in line with the market = 0, +20 pp over 3M = 1.
    row("relative_strength", RS_3M_VS_MARKET_PP, 42_500, 0.0, 20.0),
    // [U] in line with the sector = 0, +10 pp over 3M = 1.
    row("relative_strength", RS_3M_VS_SECTOR_PP, 42_500, 0.0, 10.0),
    // [U] index 5 % under its SMA200 = 0, 5 % over = 1.
    row(
        "regime_breadth",
        REGIME_INDEX_VS_SMA200_PCT,
        63_750,
        -5.0,
        5.0,
    ),
    // [U] 30 % of members over SMA50 = 0, 70 % = 1.
    row(
        "regime_breadth",
        BREADTH_ABOVE_SMA50_PCT,
        63_750,
        30.0,
        70.0,
    ),
    // [U] mid-bar close = 0, close at the high = 1 (upper third ≈ 0.33).
    row("close_location", BREAKOUT_CLOSE_LOCATION, 85_000, 0.5, 1.0),
    // [U] at the pivot = 1, the 5 % chase cap = 0.
    row("pivot_distance", ENTRY_PIVOT_DISTANCE_PCT, 85_000, 5.0, 0.0),
    // §0-3 sector heat (정민님 2026-10-13 05:3x, 02's producers): every playbook,
    // 0.15 in all, the other rows scaled by 0.85 [U].
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 50_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 50_000, 0.0, 3.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 50_000, -1.0, 1.0),
];

/// PB-REV in a `DOWNTREND` regime (§0-3 4: "반등의 투매 거래량은 하락추세에서 올린다"): the
/// capitulation volume 0.34, the two zone rows giving it up [U].
pub static REV_DOWNTREND: [Indicator; 11] = [
    // [U] 1.5× the 50-session mean = 0, 4× = 1.
    row(
        "capitulation_volume",
        CAPITULATION_VOLUME_MULTIPLE,
        340_000,
        1.5,
        4.0,
    ),
    // [U] as PB-BRK-PB.
    row(
        "reclaim_strength",
        M5_RECLAIM_STRENGTH_ATR,
        170_000,
        0.0,
        1.0,
    ),
    // [U] as PB-PULL.
    row("zone_strength", ZONE_EVIDENCE_COUNT, 42_500, 1.0, 4.0),
    // [U] as PB-PULL.
    row("zone_strength", ZONE_TIMEFRAME_COUNT, 42_500, 1.0, 3.0),
    // [U] as PB-BRK.
    row(
        "regime_breadth",
        REGIME_INDEX_VS_SMA200_PCT,
        63_750,
        -5.0,
        5.0,
    ),
    // [U] as PB-BRK.
    row(
        "regime_breadth",
        BREADTH_ABOVE_SMA50_PCT,
        63_750,
        30.0,
        70.0,
    ),
    // [U] as PB-BRK.
    row("relative_strength", RS_3M_VS_MARKET_PP, 63_750, 0.0, 20.0),
    // [U] as PB-BRK.
    row("relative_strength", RS_3M_VS_SECTOR_PP, 63_750, 0.0, 10.0),
    // §0-3 sector heat (정민님 2026-10-13 05:3x, 02's producers): every playbook,
    // 0.15 in all, the other rows scaled by 0.85 [U].
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 50_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 50_000, 0.0, 3.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 50_000, -1.0, 1.0),
];

/// PB-MOM. §0-2: volume surge = time-of-day RVOL 0.25 · rank and change 0.20 ·
/// sector leader 0.20 · catalyst = today's disclosure or news 0.20 · position
/// over VWAP 0.15.
pub static MOM: [Indicator; 9] = [
    // [U] 2× = 0, 6× = 1 (a promoted name is already active).
    row("rvol_tod", RVOL_TOD, 212_500, 2.0, 6.0),
    // [U] rank 30 = 0, rank 1 = 1.
    row("rank_change", INTRADAY_RANK, 85_000, 30.0, 1.0),
    // [U] +3 % = 0, +15 % = 1 (one anchor for KR and US).
    row("rank_change", INTRADAY_CHANGE_PCT, 85_000, 3.0, 15.0),
    // [U] fifth in the sector = 0, the leader = 1.
    row("sector_leader", SECTOR_LEADER_RANK, 170_000, 5.0, 1.0),
    // [U] flag.
    row("catalyst", CATALYST_TODAY, 170_000, 0.0, 1.0),
    // [U] at VWAP = 0, 1 σ over = 1.
    row("vwap_position", VWAP_POSITION_SIGMA, 127_500, 0.0, 1.0),
    // §0-3 sector heat (정민님 2026-10-13 05:3x, 02's producers): every playbook,
    // 0.15 in all, the other rows scaled by 0.85 [U].
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 50_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 50_000, 0.0, 3.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 50_000, -1.0, 1.0),
];

/// The §0-2 table of `playbook`; `None` for PB-RET and PB-EVT, which §0-2
/// does not score (the caller keeps the base risk, tier B).
pub fn table(playbook: Playbook) -> Option<&'static [Indicator]> {
    table_in(playbook, None)
}

/// A market regime bucket (STR-32 §0-3 4; 02's `regime_bucket` from
/// `REGIME.COMPOSITE`: volatility elevated or panic = `HIGH_VOL`, else the trend).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RegimeBucket {
    /// `UPTREND`.
    Uptrend,
    /// `RANGE`.
    Range,
    /// `DOWNTREND`.
    Downtrend,
    /// `HIGH_VOL`.
    HighVol,
}

impl RegimeBucket {
    /// The fact's code; `None` for another spelling.
    pub fn parse(code: &str) -> Option<RegimeBucket> {
        Some(match code {
            "UPTREND" => RegimeBucket::Uptrend,
            "RANGE" => RegimeBucket::Range,
            "DOWNTREND" => RegimeBucket::Downtrend,
            "HIGH_VOL" => RegimeBucket::HighVol,
            _ => return None,
        })
    }

    /// Stable code.
    pub const fn code(self) -> &'static str {
        match self {
            RegimeBucket::Uptrend => "UPTREND",
            RegimeBucket::Range => "RANGE",
            RegimeBucket::Downtrend => "DOWNTREND",
            RegimeBucket::HighVol => "HIGH_VOL",
        }
    }
}

/// The table `playbook` is scored by in `regime` (STR-32 §0-3 4): the base
/// table, except the two variants §0-3 names — PB-BRK in a `RANGE`
/// ([`BRK_RANGE`]) and PB-REV in a `DOWNTREND` ([`REV_DOWNTREND`]). No bucket
/// (`None`, the regime not known) is the base table. Every table sums to 10⁶;
/// the buckets start from the base and are recalibrated on the Shadow forward
/// (every 100 trades, each search counted).
pub fn table_in(playbook: Playbook, regime: Option<RegimeBucket>) -> Option<&'static [Indicator]> {
    match (playbook, regime) {
        (Playbook::Brk, Some(RegimeBucket::Range)) => return Some(&BRK_RANGE[..]),
        (Playbook::Rev, Some(RegimeBucket::Downtrend)) => return Some(&REV_DOWNTREND[..]),
        _ => {}
    }
    table_base(playbook)
}

fn table_base(playbook: Playbook) -> Option<&'static [Indicator]> {
    match playbook {
        Playbook::Brk => Some(&BRK[..]),
        Playbook::BrkPb => Some(&BRK_PB[..]),
        Playbook::Pull => Some(&PULL[..]),
        Playbook::Rev => Some(&REV[..]),
        Playbook::Mom => Some(&MOM[..]),
        Playbook::Ret | Playbook::Evt => None,
    }
}

/// A grade. Ordered best first (`A < B < C < D`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Grade {
    /// score ≥ 0.75.
    A,
    /// 0.55 ≤ score < 0.75.
    B,
    /// 0.35 ≤ score < 0.55.
    C,
    /// score < 0.35, or no known indicator.
    D,
}

impl Grade {
    /// The grade of a score (before the coverage cap).
    pub const fn of_score_ppm(score_ppm: u32) -> Grade {
        if score_ppm >= GRADE_A_MIN_PPM {
            Grade::A
        } else if score_ppm >= GRADE_B_MIN_PPM {
            Grade::B
        } else if score_ppm >= GRADE_C_MIN_PPM {
            Grade::C
        } else {
            Grade::D
        }
    }

    /// Risk tier in ppm of the base.
    pub const fn tier_ppm(self) -> u32 {
        match self {
            Grade::A => TIER_A_PPM,
            Grade::B => TIER_B_PPM,
            Grade::C => TIER_C_PPM,
            Grade::D => TIER_D_PPM,
        }
    }

    /// Stable code, the decision rows' spelling.
    pub const fn code(self) -> &'static str {
        match self {
            Grade::A => "A",
            Grade::B => "B",
            Grade::C => "C",
            Grade::D => "D",
        }
    }
}

/// Why a row counts or does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IndicatorStatus {
    /// A finite raw value, scored.
    Known,
    /// Supplied as `None`: the producer ran and does not know.
    Unknown,
    /// Not supplied at all (no producer wired).
    NotSupplied,
    /// Supplied as NaN or ±∞: treated as unknown and flagged.
    NonFinite,
    /// Supplied more than once: ambiguous, treated as unknown.
    Duplicate,
    /// Known as a state, not a measured value — its producer's code and the
    /// `f` the state means (`next_resistance_r` with no band above:
    /// `NO_BAND_ABOVE`, f = 1). No raw value is made up for it.
    Stated(&'static str),
}

/// One scored row of a [`ScoreCard`].
#[derive(Clone, Debug, PartialEq)]
pub struct IndicatorReading {
    /// The §0-2 indicator.
    pub group: &'static str,
    /// The measure (input id).
    pub id: &'static str,
    /// The raw value when finite and unambiguous, else `None`.
    pub raw: Option<f64>,
    /// `f` in millionths, `Some` exactly when `status` is `Known` or `Stated`.
    pub f_ppm: Option<u32>,
    /// `f` as a fraction (`f_ppm / 10⁶`), the readable view.
    pub f: Option<f64>,
    /// Weight in ppm.
    pub weight_ppm: u32,
    /// Known, or why not.
    pub status: IndicatorStatus,
}

/// A playbook's score, grade and risk tier, with every row behind them (§0-2:
/// the decision row records all of it).
#[derive(Clone, Debug, PartialEq)]
pub struct ScoreCard {
    /// [`SCORE_RULE`] that produced the card.
    pub rule: &'static str,
    /// The scored playbook.
    pub playbook: Playbook,
    /// One reading per table row, in table order.
    pub per_indicator: Vec<IndicatorReading>,
    /// `⌊Σ w·f / Σ w⌋` over the known rows, ppm; `None` when no row is known.
    pub score_ppm: Option<u32>,
    /// `score_ppm / 10⁶`, the readable view.
    pub score: Option<f64>,
    /// Known weight ÷ all weight, ppm.
    pub coverage_ppm: u32,
    /// `coverage_ppm / 10⁶`, the readable view.
    pub coverage: f64,
    /// The grade: the score's, or B when coverage is under 0.5.
    pub grade: Grade,
    /// Coverage was under 0.5: the grade is B, the base risk, whatever the
    /// score said.
    pub coverage_low: bool,
    /// [`Grade::tier_ppm`] of `grade`.
    pub risk_tier_ppm: u32,
    /// Supplied ids no row of this table reads (wiring typos surface here),
    /// sorted and deduplicated.
    pub unrecognized: Vec<String>,
}

impl ScoreCard {
    /// Whether the card enters: its grade is above D ([`ENTRY_THRESHOLD_PPM`]);
    /// a coverage-low card is B and enters. Grade D's tier is recorded only.
    pub fn enters(&self) -> bool {
        self.grade != Grade::D
    }

    /// The risk of this entry: `⌊base_risk × risk_tier_ppm / 10⁶⌋` — the only
    /// sizing hook of §0-2. `base_risk` is today's base in any integer unit
    /// (the package `risk_bp`, or 400 bp = NAV 4 % for the PB-PULL ladder).
    /// Rounds down (never above the tier's exact value); cannot overflow.
    pub fn apply_tier(&self, base_risk: u32) -> u64 {
        u64::from(base_risk) * u64::from(self.risk_tier_ppm) / u64::from(PPM)
    }
}

/// Relative allocation order (§0-2): higher grade first, then higher score
/// (a card without a score last). `Equal` leaves the tie to the caller's own
/// deterministic key.
pub fn allocation_order(a: &ScoreCard, b: &ScoreCard) -> Ordering {
    a.grade
        .cmp(&b.grade)
        .then_with(|| match (a.score_ppm, b.score_ppm) {
            (Some(x), Some(y)) => y.cmp(&x),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        })
}

/// Score `playbook` on `inputs` (`(id, raw)` pairs; `None` = the producer
/// does not know). `None` when §0-2 has no table for the playbook (PB-RET,
/// PB-EVT): the caller keeps the base risk.
///
/// The table is iterated, never the inputs, so the result does not depend on
/// the inputs' order.
pub fn score(playbook: Playbook, inputs: &[(&str, Option<f64>)]) -> Option<ScoreCard> {
    score_with_states(playbook, inputs, &[])
}

/// [`score`] with readings known as a state (`(id, code, f_ppm)`, f clamped
/// to 10⁶): such a row is known at that `f` with no raw value
/// ([`IndicatorStatus::Stated`]); a row also supplied a raw value is
/// [`IndicatorStatus::Duplicate`].
pub fn score_with_states(
    playbook: Playbook,
    inputs: &[(&str, Option<f64>)],
    states: &[(&str, &'static str, u32)],
) -> Option<ScoreCard> {
    score_in(playbook, None, inputs, states)
}

/// [`score_with_states`] on the table of `regime` ([`table_in`]).
pub fn score_in(
    playbook: Playbook,
    regime: Option<RegimeBucket>,
    inputs: &[(&str, Option<f64>)],
    states: &[(&str, &'static str, u32)],
) -> Option<ScoreCard> {
    let rows = table_in(playbook, regime)?;

    let mut per_indicator = Vec::with_capacity(rows.len());
    let mut weight_all: u64 = 0;
    let mut weight_known: u64 = 0;
    let mut weighted_f: u64 = 0;
    for indicator in rows {
        weight_all += u64::from(indicator.weight_ppm);
        let mut supplied = inputs.iter().filter(|(id, _)| *id == indicator.id);
        let state = states.iter().find(|(id, _, _)| *id == indicator.id);
        let (raw, f_ppm, status) = match (supplied.next(), supplied.next(), state) {
            (None, _, Some((_, code, f_ppm))) => (
                None,
                Some((*f_ppm).min(PPM)),
                IndicatorStatus::Stated(*code),
            ),
            (Some(_), _, Some(_)) => (None, None, IndicatorStatus::Duplicate),
            (None, _, None) => (None, None, IndicatorStatus::NotSupplied),
            (Some(_), Some(_), None) => (None, None, IndicatorStatus::Duplicate),
            (Some((_, None)), None, None) => (None, None, IndicatorStatus::Unknown),
            (Some((_, Some(raw))), None, None) => match indicator.norm.f_ppm(*raw) {
                Some(f_ppm) => (Some(*raw), Some(f_ppm), IndicatorStatus::Known),
                None => (None, None, IndicatorStatus::NonFinite),
            },
        };
        if let Some(f_ppm) = f_ppm {
            weight_known += u64::from(indicator.weight_ppm);
            weighted_f += u64::from(indicator.weight_ppm) * u64::from(f_ppm);
        }
        per_indicator.push(IndicatorReading {
            group: indicator.group,
            id: indicator.id,
            raw,
            f_ppm,
            f: f_ppm.map(ppm_fraction),
            weight_ppm: indicator.weight_ppm,
            status,
        });
    }

    // Σ w·f ≤ Σ w · 10⁶, so the quotient is ≤ 10⁶ and fits a u32.
    let score_ppm = (weight_known > 0).then(|| (weighted_f / weight_known) as u32);
    let coverage_ppm = if weight_all == 0 {
        0
    } else {
        (weight_known * u64::from(PPM) / weight_all) as u32
    };
    let coverage_low = coverage_ppm < COVERAGE_CAP_PPM;
    let grade = if coverage_low {
        Grade::B
    } else {
        score_ppm.map_or(Grade::B, Grade::of_score_ppm)
    };

    let mut unrecognized: Vec<String> = inputs
        .iter()
        .map(|(id, _)| *id)
        .chain(states.iter().map(|(id, _, _)| *id))
        .filter(|id| !rows.iter().any(|row| row.id == *id))
        .map(str::to_owned)
        .collect();
    unrecognized.sort();
    unrecognized.dedup();

    Some(ScoreCard {
        rule: SCORE_RULE,
        playbook,
        per_indicator,
        score_ppm,
        score: score_ppm.map(ppm_fraction),
        coverage_ppm,
        coverage: ppm_fraction(coverage_ppm),
        grade,
        coverage_low,
        risk_tier_ppm: grade.tier_ppm(),
        unrecognized,
    })
}

fn ppm_fraction(ppm: u32) -> f64 {
    f64::from(ppm) / f64::from(PPM)
}
