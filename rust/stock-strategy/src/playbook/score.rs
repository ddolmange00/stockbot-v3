//! Playbook score → grade → one risk tier (`plan/impl/STR-32-playbooks.md`
//! §0-2, 정민님 2026-10-13 03:2x; rule [`SCORE_RULE`]).
//!
//! §0-1 removed every multiplicative size reduction and every AND-stacked
//! entry filter. The indicators those filters read are not dropped: each
//! playbook gathers them into **one weighted score**, the score gives **one
//! grade**, and the grade gives **one risk tier**. The one gate the score is: a card under
//! [`ENTRY_THRESHOLD_PPM`] (grade D) does not enter (STR-32 §0-3 5) — the lowest tier is
//! recorded for it, never traded.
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
//! * The grade is the score's alone (rule .8, lead 46 C2 review 4: the forced B under half
//!   coverage hid the score and let a 0.35 card through — a fallback that hides the
//!   symptom). Coverage under 0.5 is recorded (`coverage_low`), never a grade. No known
//!   row at all is coverage 0: no score, so no grade can be read — grade D, and the
//!   caller refuses the entry by its own cause (`SCORE_COVERAGE_LOW`, not the threshold;
//!   [`ScoreCard::scored`]).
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
//! # Tables — the literature priors (rule `.6`, `.7` the structure rows)
//!
//! The weights are the preregistered priors of `docs/research/2026-10-13-weight-priors-literature.md`
//! (a2bba1062, adopted by lead 46 on 정민님's 05:3x "가중치는 이미 연구된 것, 전문가 근거로 —
//! 결과는 Shadow로 판정"): §4-1's base table per playbook and §4-2's set per regime bucket
//! (`UPTREND` · `RANGE` · `DOWNTREND` · `HIGH_VOL`), 5 × (1 + 4) tables, each summing to 10⁶.
//! Inside a set the market regime is not a row (§4-0-2: the set already is the regime — counting
//! it twice would be the hidden reduction decision h forbids), so `regime_index_vs_sma200_pct` is
//! in no table; breadth stays a row. A set's group is split over its rows in §4-1's ratios; where
//! §4-1's rows disagree with its group (PB-BRK-PB relative strength 0.151 for 0.150, PB-REV sector
//! heat 0.149 for 0.150) the largest row absorbs the difference (`rs_3m_vs_market_pp` 0.082,
//! `sector_return_today_pct` 0.061). PB-PULL's `DOWNTREND` set keeps `high52w_nearness` at 0.060
//! and halves the rest of relative strength over the two RS rows (§4-2's end: the new rows
//! without a producer stay ≤ 0.10 per table). No group is over 0.25 (§4-0-1).
//!
//! **PB-RET** is scored on PB-BRK-PB's tables (§4-6, lead decision: a retest is the same
//! structure); its card names PB-RET. **PB-EVT** has no table — [`table`] and [`score`] return
//! `None` and the caller keeps the base risk (grade B).
//!
//! The breakout volume and PB-MOM's change are [`Norm::Band`] (§4-4: a moderate surge is the
//! signal, the extreme is not — KR 5× and over is negative); every other row is linear, its
//! anchors §4-4's where it moves them (BRK-PB breakout multiple 1.4→2.0, pivot distance 3→0,
//! `high52w_nearness` 0.70→1.00) and as before otherwise.
//!
//! **Rule `.7`** (lead 46 2026-10-13, STR-32 §0-3 1·2, af `STRUCTURE.TIERS` and the confluence
//! hold): [`TIERS_ALIGNMENT_RANK`] joins `trend_quality` in PB-BRK, PB-BRK-PB and PB-PULL — inside
//! the group, its sum kept: PB-BRK takes 2/7 of the group (the SMA50 slope and the W1 structure
//! keep 5/7 each of theirs), PB-BRK-PB and PB-PULL half of `trend_d1_hh_hl` (the alignment reads
//! the D1 structure, so the D1 row would count it twice). PB-BRK reads the rank linearly (a base
//! breakout is a D1 `RANGE`, not 0); PB-BRK-PB and PB-PULL peak at `PULLBACK_IN_UPTREND` (the
//! long tier up, a lower one pulling back — Elder's triple screen) with `ALIGNED_UP` at 0.5. Not in
//! PB-REV (its D1 is down by definition: a constant) nor PB-MOM (no source; the intraday rows
//! read the lower timeframes). [`ZONE_HOLD_AT_E`] joins PB-PULL's `zone_strength` at 0.30 of the
//! group (evidence and timeframes 0.35 each). Not in PB-REV: the hold's approach volume presses
//! toward a break, where a capitulation's volume (C08) is the reversal's sign.
//!
//! Every weight, split and anchor is **[U] — preregistered initial values**, recalibrated on the
//! Shadow forward n ≥ 100 per playbook (§0-2; §4-0-5 caps a step by confidence). Changing any of
//! them is a new [`SCORE_RULE`] and a new package version (§11 trial).
//!
//! # The combined score (rule `.9`, `plan/impl/FLOW-1018.md` §1-3)
//!
//! A card is the playbook score `P` of these tables and the story score `S`
//! ([`super::story`]: the information that is not the price, weighed per context by the same
//! arithmetic — [`weigh`], the one scorer). [`score_combined`]: `C = w·S + (1 − w)·P`, `w` the
//! context's story weight, when the story is in force (its coverage ≥ 0.5 and it has a score);
//! else `C = P` (an item no producer states yet never hides in the grade). `C` is the card's
//! `score_ppm`: the grade, the risk tier, the entry threshold and the capital order read it; `P`
//! stays as [`ScoreCard::playbook_score_ppm`]. A playbook row the story counts — [`MOVED_ROWS`]:
//! `no_news_window` as `adverse_clear` — leaves `P` only while the story is in force and its item
//! known ([`IndicatorStatus::CountedInStory`]): one signal is counted in one place.
//!
//! # Versioned table sets (FIX-1025 C6, 정민님 2026-10-25 "등급은 그 셋업이 중요하게 보는 지표 +
//! 종목 자체 등급")
//!
//! The tables above are [`ScoreTables::V1`] — frozen, rule [`SCORE_RULE`] `.9`, what every
//! package that pins no table set is scored on, so its fingerprint is the one it was stored with
//! (`fingerprint.rs` reads the rule tokens from [`ScoreTables::of`], never a global). A package
//! that pins [`crate::registry::policy::PLAYBOOK_SCORE_V2`] (`scenario.score_policy_ref`) is
//! scored on [`ScoreTables::V2`], rule [`SCORE_RULE_V2`]: per playbook one table of the setup's
//! key indicators only, the indicators at equal weight [U] (10⁶ ÷ the indicators, an indicator's
//! weight split equally over its rows; a remainder ppm on the first) until the A·B record is
//! measured, one table for every regime (equal weights leave a regime set nothing to move), a
//! PB-EVT table (the catalyst's freshness — `catalyst_today` —, the event day's volume surge —
//! `rvol_tod` — and the gap held — `vwap_position_sigma`; a news count's surge alone decides
//! nothing, 정민님 10-18 ②, and no producer states one); `S` is the stock's own grade (story
//! [`super::story::StoryContext::Stock`]: earnings growth and quality, the surprise, the smart
//! money, the catalyst and the adverse filings), the same for every setup, and `w` is the table's
//! column ([`TableV2::w_story_ppm`]: the context's weights of rule `.9`, [U]). The grade cuts,
//! the threshold and the tiers are the same in both sets.
//!
//! # The V3 set (2026-10-26, 정민님 "모르는건 중립이 맞고 왜 모르는지 파악해보자")
//!
//! [`ScoreTables::V3`], rule [`SCORE_RULE_V3`], pinned by
//! [`crate::registry::policy::PLAYBOOK_SCORE_V3`]:
//!
//! * **An unknown row is neutral** ([`UnknownRule::Neutral`]): a row that is unknown, not
//!   supplied, not finite or supplied twice counts at `f = 0.5` ([`NEUTRAL_F_PPM`]) with its whole
//!   weight — the card no longer climbs on the few rows it knows (10-26: 93 KR cards on the known
//!   rows alone, 0 of them B or better at `f = 0` for the unknown, the renormalized grade saying
//!   nothing about the rows behind it). Its status stays on the card and in `coverage_ppm`; a card
//!   with no known row still has no score. The story `S` is weighed the same way and is always in
//!   force when it has a score (a neutral item pulls `S` to 0.5, which is the honest middle).
//! * **Rows that run against the measurement leave** (S2, `docs/research/2026-10-26-setup-stories/
//!   RESULTS.md`, KR 2011–2024 against same-day same-volatility random names): the 3-month RS
//!   on a pullback or a retest (its increment −0.019 … −0.036, t ≈ −4 on four setups) — PB-PULL
//!   and PB-BRK-PB/PB-RET read [`SMA200_EXTENSION_PCT`] in its place (the pullback that has not run
//!   far over its SMA200: 0–20 % +0.08 … +0.11, t 4–6; over 30 % −0.03 — the band's anchors
//!   −10 / 0 / 15 / 35 % are read off those DEV bins, a post-hoc prior [U], not preregistered);
//!   PB-BRK keeps the 52-week nearness and drops the RS (A1 with RS −0.036 t −3.4 against the
//!   setup alone); the large holders' 20-session net buying leaves `S` (SM20 −0.013 t −3.4,
//!   bought while the price stood −0.024 t −3.8); KR's EPS surprise leaves KR's `S` (KIS states
//!   FY estimates only from 2025-10: no surprise can be read before the FY2026 results).
//! * PB-REV, PB-MOM and PB-EVT read their V2 tables.
//!
//! # The V4 set (2026-10-29, lead — the grade diagnosis's G2)
//!
//! [`ScoreTables::V4`], rule [`SCORE_RULE_V4`], pinned by
//! [`crate::registry::policy::PLAYBOOK_SCORE_V4`]: the V3 tables row for row (unknown =
//! neutral, the same playbook tables and `w`), and the stock's own story `S` without the
//! up/down volume (`super::story::stock_story_v4`, rule `story::STORY_RULE_V4`): KR earnings
//! growth and quality 1/2 · the catalyst and the adverse filings 1/2; US earnings growth and
//! quality 1/3 · the surprise 1/3 · the catalyst and the adverse filings 1/3. Measured on `S`
//! alone (the top tercile less the bottom over five sessions, `scratchpad gradecheck\us\g23_out.txt`):
//! US fit −0.31 → +0.00 %p (t 0.03), holdout +0.22 → +1.22 %p (t 3.93); KR fit −0.47 → +1.22 %p
//! (t 4.14), holdout +0.50 → +0.81 %p (t 1.91) — not a clean holdout (the item ICs had been
//! looked at before the variant was chosen); the live records re-check it weekly.

use std::cmp::Ordering;

use stock_domain::market::MarketId;

use super::Playbook;
use crate::policy_params::PPM;

/// Rule version of this module (bump on any change of a table, anchor,
/// boundary or tier).
pub const SCORE_RULE: &str = "playbook_score.2026-10-18.9";

/// Rule version of the [`ScoreTables::V2`] set (module doc, "Versioned table sets"): the next
/// revision of the score rule, read only by a package that pins it.
pub const SCORE_RULE_V2: &str = "playbook_score.2026-10-25.10";

/// Rule version of the [`ScoreTables::V3`] set (module doc, "The V3 set").
pub const SCORE_RULE_V3: &str = "playbook_score.2026-10-26.11";

/// Rule version of the [`ScoreTables::V4`] set (module doc, "The V4 set").
pub const SCORE_RULE_V4: &str = "playbook_score.2026-10-29.12";

/// The `f` an unknown row counts at under [`UnknownRule::Neutral`] (module doc, "The V3 set").
pub const NEUTRAL_F_PPM: u32 = 500_000;

/// What [`weigh_with`] makes of a row it cannot read (unknown, not supplied, not finite,
/// supplied twice).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UnknownRule {
    /// Out of both sums (V1, V2): the score is the known rows' alone.
    Excluded,
    /// In both sums at [`NEUTRAL_F_PPM`] (V3, V4).
    Neutral,
}

/// Which table set a playbook package's cards are scored on (module doc, "Versioned table
/// sets"): its `scenario.score_policy_ref` pin, none = [`ScoreTables::V1`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScoreTables {
    /// The frozen tables of rule [`SCORE_RULE`] `.9` and story rule `story::STORY_RULE`.
    #[default]
    V1,
    /// The per-setup tables of rule [`SCORE_RULE_V2`] and story rule `story::STORY_RULE_V2`.
    V2,
    /// The tables of rule [`SCORE_RULE_V3`] and story rule `story::STORY_RULE_V3` (module doc,
    /// "The V3 set"): unknown = neutral.
    V3,
    /// V3's tables under rule [`SCORE_RULE_V4`] and story rule `story::STORY_RULE_V4` (module
    /// doc, "The V4 set"): the stock story without the up/down volume.
    V4,
}

impl ScoreTables {
    /// The set the package `ir` pins (`scenario.score_policy`); none = [`ScoreTables::V1`].
    pub fn of(ir: &crate::ir::NormalizedStrategyIr) -> ScoreTables {
        Self::of_pin(ir.scenario.score_policy.as_ref())
    }

    /// The set a score pin names: [`crate::registry::policy::PLAYBOOK_SCORE_V2`] = V2,
    /// [`crate::registry::policy::PLAYBOOK_SCORE_V3`] = V3,
    /// [`crate::registry::policy::PLAYBOOK_SCORE_V4`] = V4, none = V1 (the resolver admits no
    /// other id of the kind).
    pub fn of_pin(pin: Option<&crate::registry::policy::PolicyRef>) -> ScoreTables {
        match pin {
            Some(pin) if pin.id == crate::registry::policy::PLAYBOOK_SCORE_V2 => ScoreTables::V2,
            Some(pin) if pin.id == crate::registry::policy::PLAYBOOK_SCORE_V3 => ScoreTables::V3,
            Some(pin) if pin.id == crate::registry::policy::PLAYBOOK_SCORE_V4 => ScoreTables::V4,
            _ => ScoreTables::V1,
        }
    }

    /// The set a card's [`ScoreCard::rule`] names ([`SCORE_RULE_V2`] = V2, [`SCORE_RULE_V3`] =
    /// V3, [`SCORE_RULE_V4`] = V4, else V1).
    pub fn of_rule(rule: &str) -> ScoreTables {
        if rule == SCORE_RULE_V2 {
            ScoreTables::V2
        } else if rule == SCORE_RULE_V3 {
            ScoreTables::V3
        } else if rule == SCORE_RULE_V4 {
            ScoreTables::V4
        } else {
            ScoreTables::V1
        }
    }

    /// What the set makes of a row it cannot read.
    pub const fn unknown_rule(self) -> UnknownRule {
        match self {
            ScoreTables::V1 | ScoreTables::V2 => UnknownRule::Excluded,
            ScoreTables::V3 | ScoreTables::V4 => UnknownRule::Neutral,
        }
    }

    /// The score rule of the set — the fingerprint's token and the card's [`ScoreCard::rule`].
    pub const fn rule(self) -> &'static str {
        match self {
            ScoreTables::V1 => SCORE_RULE,
            ScoreTables::V2 => SCORE_RULE_V2,
            ScoreTables::V3 => SCORE_RULE_V3,
            ScoreTables::V4 => SCORE_RULE_V4,
        }
    }

    /// The story rule of the set — the fingerprint's token.
    pub const fn story_rule(self) -> &'static str {
        match self {
            ScoreTables::V1 => super::story::STORY_RULE,
            ScoreTables::V2 => super::story::STORY_RULE_V2,
            ScoreTables::V3 => super::story::STORY_RULE_V3,
            ScoreTables::V4 => super::story::STORY_RULE_V4,
        }
    }

    /// The table `playbook` is scored by in `regime` under this set ([`table_in`] for V1, the
    /// playbook's one [`TableV2`] for V2, V3 and V4 — V4 reads V3's, every playbook has one);
    /// `None` = no table (PB-EVT under V1).
    pub fn table(
        self,
        playbook: Playbook,
        regime: Option<RegimeBucket>,
    ) -> Option<&'static [Indicator]> {
        match self {
            ScoreTables::V1 => table_in(playbook, regime),
            ScoreTables::V2 => Some(table_v2(playbook).rows),
            ScoreTables::V3 | ScoreTables::V4 => Some(table_v3(playbook).rows),
        }
    }
}

/// Grade boundaries in ppm of score [U].
pub const GRADE_A_MIN_PPM: u32 = 750_000;
/// See [`GRADE_A_MIN_PPM`].
pub const GRADE_B_MIN_PPM: u32 = 550_000;
/// See [`GRADE_A_MIN_PPM`].
pub const GRADE_C_MIN_PPM: u32 = 350_000;
/// Coverage under this is recorded (`coverage_low`); it never sets the grade (rule .8).
pub const COVERAGE_CAP_PPM: u32 = 500_000;

/// The entry threshold (STR-32 §0-3 5, 정민님 2026-10-13 05:3x "일정 수치 이상이면
/// 진입" = 0.35, the grade-D boundary): a card under it does not enter — the
/// planner records the score instead (`score_below_threshold`). The one
/// filter the score is. Coverage under 0.5 is recorded only (rule .8): the grade is the
/// score's.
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
    /// A tent with a plateau (weight priors §4-4, lead 46: the moderate value is best, the
    /// extreme falls off): `f = 0` at or under `zero_at`, linear up to `f = 1` at `full_from`,
    /// `1` through `full_to`, linear down to `floor` at `floor_at`, and `floor` beyond.
    /// `zero_at < full_from ≤ full_to < floor_at`, `floor ∈ [0, 1]`.
    Band {
        /// Raw value scoring 0 (and everything under it).
        zero_at: f64,
        /// Where the plateau `f = 1` starts.
        full_from: f64,
        /// Where the plateau ends and the fall starts.
        full_to: f64,
        /// Where the fall reaches `floor` (and stays).
        floor_at: f64,
        /// `f` at and beyond `floor_at`, ppm.
        floor_ppm: u32,
    },
}

impl Norm {
    /// `f_ppm` of a finite raw value; `None` for NaN or ±∞.
    pub fn f_ppm(self, raw: f64) -> Option<u32> {
        if !raw.is_finite() {
            return None;
        }
        let f = match self {
            Norm::Linear { zero_at, one_at } => {
                ((raw - zero_at) / (one_at - zero_at)).clamp(0.0, 1.0)
            }
            Norm::Band {
                zero_at,
                full_from,
                full_to,
                floor_at,
                floor_ppm,
            } => {
                let floor = f64::from(floor_ppm.min(PPM)) / f64::from(PPM);
                if raw <= full_from {
                    ((raw - zero_at) / (full_from - zero_at)).clamp(0.0, 1.0)
                } else if raw <= full_to {
                    1.0
                } else {
                    let t = ((raw - full_to) / (floor_at - full_to)).clamp(0.0, 1.0);
                    1.0 - (1.0 - floor) * t
                }
            }
        };
        // f ∈ [0, 1] and finite (the table's anchors differ), so the product is in [0, 10⁶]
        // and the cast is exact after rounding.
        Some((f * f64::from(PPM)).round() as u32)
    }

    /// `true` when a higher raw value scores higher — for a [`Norm::Band`], on its rising side
    /// (under `full_from`).
    pub fn higher_is_better(self) -> bool {
        match self {
            Norm::Linear { zero_at, one_at } => one_at > zero_at,
            Norm::Band { .. } => true,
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

pub(crate) const fn row(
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

#[allow(clippy::too_many_arguments)]
const fn band(
    group: &'static str,
    id: &'static str,
    weight_ppm: u32,
    zero_at: f64,
    full_from: f64,
    full_to: f64,
    floor_at: f64,
    floor_ppm: u32,
) -> Indicator {
    Indicator {
        group,
        id,
        weight_ppm,
        norm: Norm::Band {
            zero_at,
            full_from,
            full_to,
            floor_at,
            floor_ppm,
        },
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
/// The latest completed D1 close ÷ the highest high of the 252 completed D1 sessions before it
/// (weight priors §4-3, George-Hwang 2004; the judged day excluded, so a new-high day reads
/// over 1 and f saturates at the 1.00 anchor).
pub const HIGH52W_NEARNESS: &str = "high52w_nearness";
/// The pullback since the breakout day held that day's low: 1, broke it: 0 (§4-3, Bulkowski
/// ThrowPull).
pub const PULLBACK_HOLDS_BREAKOUT_LOW: &str = "pullback_holds_breakout_low";
/// No material disclosure in the pullback (or decline) window: 1, one or more: 0 — its sign not
/// judged (§4-3, Da-Liu-Schaumburg 2014; AGENTS §3).
pub const NO_NEWS_WINDOW: &str = "no_news_window";
/// `STRUCTURE.TIERS` `tiers_alignment` as a rank (rule `.7`, STR-32 §0-3 1, af `tiers::alignment`):
/// `COUNTER_TREND` 0 · `RANGE` 1 · `PULLBACK_IN_UPTREND` 2 · `ALIGNED_UP` 3.
pub const TIERS_ALIGNMENT_RANK: &str = "tiers_alignment_rank";
/// The `STRUCTURE.CONFLUENCE` hold score (`sup<k>_hold`, af `level_engine::hold_score`, 0..1, over
/// one half = the band outweighs the pressure) of the band at the draft's `E` (rule `.7`, §0-3 2).
pub const ZONE_HOLD_AT_E: &str = "zone_hold_at_e";
/// The latest completed D1 close ÷ the SMA200 of the 200 completed D1 closes through it, − 1, %
/// (the V3 pullback tables, S2 2026-10-26: how far over its SMA200 the pullback stands).
pub const SMA200_EXTENSION_PCT: &str = "sma200_extension_pct";

/// PB-BRK (VCP included), the base table (weight priors §4-1; the regime unknown): rvol 0.15 (Band) · base 0.12 · RS with 52w nearness 0.22 · trend 0.07 · breadth 0.08 · close 0.04 · pivot 0.12 · sector 0.20.
pub static BRK: [Indicator; 16] = [
    band("rvol_tod", RVOL_TOD, 150_000, 1.0, 1.5, 5.0, 10.0, 300_000),
    row("base_quality", BASE_CONTRACTIONS, 30_000, 1.0, 4.0),
    row("base_quality", BASE_LAST_CONTRACTION_PCT, 60_000, 15.0, 3.0),
    row("base_quality", BASE_VOLUME_DRYUP_RATIO, 30_000, 1.0, 0.4),
    row("relative_strength", RS_3M_VS_MARKET_PP, 77_000, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 55_000, 0.0, 10.0),
    row("relative_strength", HIGH52W_NEARNESS, 88_000, 0.7, 1.0),
    row("trend_quality", TREND_SMA50_SLOPE_PCT, 30_000, 0.0, 5.0),
    row("trend_quality", TREND_W1_HH_HL, 20_000, 0.0, 1.0),
    row("trend_quality", TIERS_ALIGNMENT_RANK, 20_000, 0.0, 3.0),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 80_000, 30.0, 70.0),
    row("close_location", BREAKOUT_CLOSE_LOCATION, 40_000, 0.5, 1.0),
    row(
        "pivot_distance",
        ENTRY_PIVOT_DISTANCE_PCT,
        120_000,
        3.0,
        0.0,
    ),
    row("sector_heat", SECTOR_RS_STRENGTH, 100_000, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 50_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 50_000, 0.0, 3.0),
];

/// PB-BRK (VCP included) in a `UPTREND` regime (weight priors §4-2).
pub static BRK_UPTREND: [Indicator; 16] = [
    band("rvol_tod", RVOL_TOD, 148_000, 1.0, 1.5, 5.0, 10.0, 300_000),
    row("base_quality", BASE_CONTRACTIONS, 29_500, 1.0, 4.0),
    row("base_quality", BASE_LAST_CONTRACTION_PCT, 59_000, 15.0, 3.0),
    row("base_quality", BASE_VOLUME_DRYUP_RATIO, 29_500, 1.0, 0.4),
    row("relative_strength", RS_3M_VS_MARKET_PP, 87_500, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 62_500, 0.0, 10.0),
    row("relative_strength", HIGH52W_NEARNESS, 100_000, 0.7, 1.0),
    row("trend_quality", TREND_SMA50_SLOPE_PCT, 38_571, 0.0, 5.0),
    row("trend_quality", TREND_W1_HH_HL, 25_714, 0.0, 1.0),
    row("trend_quality", TIERS_ALIGNMENT_RANK, 25_715, 0.0, 3.0),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 40_000, 30.0, 70.0),
    row("close_location", BREAKOUT_CLOSE_LOCATION, 39_000, 0.5, 1.0),
    row(
        "pivot_distance",
        ENTRY_PIVOT_DISTANCE_PCT,
        118_000,
        3.0,
        0.0,
    ),
    row("sector_heat", SECTOR_RS_STRENGTH, 98_500, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 49_250, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 49_250, 0.0, 3.0),
];

/// PB-BRK (VCP included) in a `RANGE` regime (weight priors §4-2).
pub static BRK_RANGE: [Indicator; 16] = [
    band("rvol_tod", RVOL_TOD, 150_000, 1.0, 1.5, 5.0, 10.0, 300_000),
    row("base_quality", BASE_CONTRACTIONS, 35_000, 1.0, 4.0),
    row("base_quality", BASE_LAST_CONTRACTION_PCT, 70_000, 15.0, 3.0),
    row("base_quality", BASE_VOLUME_DRYUP_RATIO, 35_000, 1.0, 0.4),
    row("relative_strength", RS_3M_VS_MARKET_PP, 66_500, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 47_500, 0.0, 10.0),
    row("relative_strength", HIGH52W_NEARNESS, 76_000, 0.7, 1.0),
    row("trend_quality", TREND_SMA50_SLOPE_PCT, 21_429, 0.0, 5.0),
    row("trend_quality", TREND_W1_HH_HL, 14_286, 0.0, 1.0),
    row("trend_quality", TIERS_ALIGNMENT_RANK, 14_285, 0.0, 3.0),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 80_000, 30.0, 70.0),
    row("close_location", BREAKOUT_CLOSE_LOCATION, 40_000, 0.5, 1.0),
    row(
        "pivot_distance",
        ENTRY_PIVOT_DISTANCE_PCT,
        150_000,
        3.0,
        0.0,
    ),
    row("sector_heat", SECTOR_RS_STRENGTH, 100_000, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 50_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 50_000, 0.0, 3.0),
];

/// PB-BRK (VCP included) in a `DOWNTREND` regime (weight priors §4-2).
pub static BRK_DOWNTREND: [Indicator; 16] = [
    band("rvol_tod", RVOL_TOD, 171_000, 1.0, 1.5, 5.0, 10.0, 300_000),
    row("base_quality", BASE_CONTRACTIONS, 34_000, 1.0, 4.0),
    row("base_quality", BASE_LAST_CONTRACTION_PCT, 68_000, 15.0, 3.0),
    row("base_quality", BASE_VOLUME_DRYUP_RATIO, 34_000, 1.0, 0.4),
    row("relative_strength", RS_3M_VS_MARKET_PP, 63_000, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 45_000, 0.0, 10.0),
    row("relative_strength", HIGH52W_NEARNESS, 72_000, 0.7, 1.0),
    row("trend_quality", TREND_SMA50_SLOPE_PCT, 21_429, 0.0, 5.0),
    row("trend_quality", TREND_W1_HH_HL, 14_286, 0.0, 1.0),
    row("trend_quality", TIERS_ALIGNMENT_RANK, 14_285, 0.0, 3.0),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 40_000, 30.0, 70.0),
    row("close_location", BREAKOUT_CLOSE_LOCATION, 45_000, 0.5, 1.0),
    row(
        "pivot_distance",
        ENTRY_PIVOT_DISTANCE_PCT,
        150_000,
        3.0,
        0.0,
    ),
    row("sector_heat", SECTOR_RS_STRENGTH, 114_000, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 57_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 57_000, 0.0, 3.0),
];

/// PB-BRK (VCP included) in a `HIGH_VOL` (market volatility) regime (weight priors §4-2).
pub static BRK_HIGH_VOL: [Indicator; 16] = [
    band("rvol_tod", RVOL_TOD, 158_000, 1.0, 1.5, 5.0, 10.0, 300_000),
    row("base_quality", BASE_CONTRACTIONS, 31_500, 1.0, 4.0),
    row("base_quality", BASE_LAST_CONTRACTION_PCT, 63_000, 15.0, 3.0),
    row("base_quality", BASE_VOLUME_DRYUP_RATIO, 31_500, 1.0, 0.4),
    row("relative_strength", RS_3M_VS_MARKET_PP, 63_000, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 45_000, 0.0, 10.0),
    row("relative_strength", HIGH52W_NEARNESS, 72_000, 0.7, 1.0),
    row("trend_quality", TREND_SMA50_SLOPE_PCT, 31_714, 0.0, 5.0),
    row("trend_quality", TREND_W1_HH_HL, 21_143, 0.0, 1.0),
    row("trend_quality", TIERS_ALIGNMENT_RANK, 21_143, 0.0, 3.0),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 60_000, 30.0, 70.0),
    row("close_location", BREAKOUT_CLOSE_LOCATION, 42_000, 0.5, 1.0),
    row(
        "pivot_distance",
        ENTRY_PIVOT_DISTANCE_PCT,
        150_000,
        3.0,
        0.0,
    ),
    row("sector_heat", SECTOR_RS_STRENGTH, 105_000, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 52_500, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 52_500, 0.0, 3.0),
];

/// PB-BRK-PB (and PB-RET, §4-6), the base table (weight priors §4-1; the regime unknown): breakout volume 0.15 · pullback dry-up 0.08 · depth and holds-the-breakout-low 0.20 · RS 0.15 · trend 0.10 · reclaim 0.07 · breadth 0.05 · sector 0.20.
pub static BRK_PB: [Indicator; 14] = [
    row(
        "breakout_volume",
        BREAKOUT_VOLUME_MULTIPLE,
        150_000,
        1.4,
        2.0,
    ),
    row(
        "pullback_volume_dryup",
        PULLBACK_VOLUME_RATIO,
        80_000,
        1.0,
        0.4,
    ),
    row("pullback_depth", PULLBACK_DEPTH_ATR, 120_000, 2.5, 0.5),
    row(
        "pullback_depth",
        PULLBACK_HOLDS_BREAKOUT_LOW,
        80_000,
        0.0,
        1.0,
    ),
    row("relative_strength", RS_3M_VS_MARKET_PP, 82_000, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 68_000, 0.0, 10.0),
    row("trend_quality", TREND_SMA50_SLOPE_PCT, 60_000, 0.0, 5.0),
    row("trend_quality", TREND_D1_HH_HL, 20_000, 0.0, 1.0),
    band(
        "trend_quality",
        TIERS_ALIGNMENT_RANK,
        20_000,
        0.0,
        2.0,
        2.0,
        3.0,
        500_000,
    ),
    row(
        "reclaim_strength",
        M5_RECLAIM_STRENGTH_ATR,
        70_000,
        0.0,
        1.0,
    ),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 50_000, 30.0, 70.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 100_000, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 50_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 50_000, 0.0, 3.0),
];

/// PB-BRK-PB (and PB-RET, §4-6) in a `UPTREND` regime (weight priors §4-2).
pub static BRK_PB_UPTREND: [Indicator; 14] = [
    row(
        "breakout_volume",
        BREAKOUT_VOLUME_MULTIPLE,
        146_000,
        1.4,
        2.0,
    ),
    row(
        "pullback_volume_dryup",
        PULLBACK_VOLUME_RATIO,
        78_000,
        1.0,
        0.4,
    ),
    row("pullback_depth", PULLBACK_DEPTH_ATR, 116_400, 2.5, 0.5),
    row(
        "pullback_depth",
        PULLBACK_HOLDS_BREAKOUT_LOW,
        77_600,
        0.0,
        1.0,
    ),
    row("relative_strength", RS_3M_VS_MARKET_PP, 98_400, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 81_600, 0.0, 10.0),
    row("trend_quality", TREND_SMA50_SLOPE_PCT, 72_000, 0.0, 5.0),
    row("trend_quality", TREND_D1_HH_HL, 24_000, 0.0, 1.0),
    band(
        "trend_quality",
        TIERS_ALIGNMENT_RANK,
        24_000,
        0.0,
        2.0,
        2.0,
        3.0,
        500_000,
    ),
    row(
        "reclaim_strength",
        M5_RECLAIM_STRENGTH_ATR,
        68_000,
        0.0,
        1.0,
    ),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 20_000, 30.0, 70.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 97_000, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 48_500, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 48_500, 0.0, 3.0),
];

/// PB-BRK-PB (and PB-RET, §4-6) in a `RANGE` regime (weight priors §4-2).
pub static BRK_PB_RANGE: [Indicator; 14] = [
    row(
        "breakout_volume",
        BREAKOUT_VOLUME_MULTIPLE,
        150_000,
        1.4,
        2.0,
    ),
    row(
        "pullback_volume_dryup",
        PULLBACK_VOLUME_RATIO,
        80_000,
        1.0,
        0.4,
    ),
    row("pullback_depth", PULLBACK_DEPTH_ATR, 138_000, 2.5, 0.5),
    row(
        "pullback_depth",
        PULLBACK_HOLDS_BREAKOUT_LOW,
        92_000,
        0.0,
        1.0,
    ),
    row("relative_strength", RS_3M_VS_MARKET_PP, 65_600, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 54_400, 0.0, 10.0),
    row("trend_quality", TREND_SMA50_SLOPE_PCT, 60_000, 0.0, 5.0),
    row("trend_quality", TREND_D1_HH_HL, 20_000, 0.0, 1.0),
    band(
        "trend_quality",
        TIERS_ALIGNMENT_RANK,
        20_000,
        0.0,
        2.0,
        2.0,
        3.0,
        500_000,
    ),
    row(
        "reclaim_strength",
        M5_RECLAIM_STRENGTH_ATR,
        70_000,
        0.0,
        1.0,
    ),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 50_000, 30.0, 70.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 100_000, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 50_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 50_000, 0.0, 3.0),
];

/// PB-BRK-PB (and PB-RET, §4-6) in a `DOWNTREND` regime (weight priors §4-2).
pub static BRK_PB_DOWNTREND: [Indicator; 14] = [
    row(
        "breakout_volume",
        BREAKOUT_VOLUME_MULTIPLE,
        165_000,
        1.4,
        2.0,
    ),
    row(
        "pullback_volume_dryup",
        PULLBACK_VOLUME_RATIO,
        88_000,
        1.0,
        0.4,
    ),
    row("pullback_depth", PULLBACK_DEPTH_ATR, 138_000, 2.5, 0.5),
    row(
        "pullback_depth",
        PULLBACK_HOLDS_BREAKOUT_LOW,
        92_000,
        0.0,
        1.0,
    ),
    row("relative_strength", RS_3M_VS_MARKET_PP, 65_600, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 54_400, 0.0, 10.0),
    row("trend_quality", TREND_SMA50_SLOPE_PCT, 48_000, 0.0, 5.0),
    row("trend_quality", TREND_D1_HH_HL, 16_000, 0.0, 1.0),
    band(
        "trend_quality",
        TIERS_ALIGNMENT_RANK,
        16_000,
        0.0,
        2.0,
        2.0,
        3.0,
        500_000,
    ),
    row(
        "reclaim_strength",
        M5_RECLAIM_STRENGTH_ATR,
        77_000,
        0.0,
        1.0,
    ),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 20_000, 30.0, 70.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 110_000, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 55_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 55_000, 0.0, 3.0),
];

/// PB-BRK-PB (and PB-RET, §4-6) in a `HIGH_VOL` (market volatility) regime (weight priors §4-2).
pub static BRK_PB_HIGH_VOL: [Indicator; 14] = [
    row(
        "breakout_volume",
        BREAKOUT_VOLUME_MULTIPLE,
        150_000,
        1.4,
        2.0,
    ),
    row(
        "pullback_volume_dryup",
        PULLBACK_VOLUME_RATIO,
        80_000,
        1.0,
        0.4,
    ),
    row("pullback_depth", PULLBACK_DEPTH_ATR, 138_000, 2.5, 0.5),
    row(
        "pullback_depth",
        PULLBACK_HOLDS_BREAKOUT_LOW,
        92_000,
        0.0,
        1.0,
    ),
    row("relative_strength", RS_3M_VS_MARKET_PP, 65_600, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 54_400, 0.0, 10.0),
    row("trend_quality", TREND_SMA50_SLOPE_PCT, 60_000, 0.0, 5.0),
    row("trend_quality", TREND_D1_HH_HL, 20_000, 0.0, 1.0),
    band(
        "trend_quality",
        TIERS_ALIGNMENT_RANK,
        20_000,
        0.0,
        2.0,
        2.0,
        3.0,
        500_000,
    ),
    row(
        "reclaim_strength",
        M5_RECLAIM_STRENGTH_ATR,
        70_000,
        0.0,
        1.0,
    ),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 50_000, 30.0, 70.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 100_000, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 50_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 50_000, 0.0, 3.0),
];

/// PB-PULL, the base table (weight priors §4-1; the regime unknown): zone 0.20 · trend 0.22 · dry-up 0.07 · no news 0.04 · RS with 52w nearness 0.15 · room 0.06 · breadth 0.06 · sector 0.20.
pub static PULL: [Indicator; 17] = [
    row("zone_strength", ZONE_EVIDENCE_COUNT, 70_000, 1.0, 4.0),
    row("zone_strength", ZONE_TIMEFRAME_COUNT, 70_000, 1.0, 3.0),
    row("zone_strength", ZONE_HOLD_AT_E, 60_000, 0.0, 1.0),
    row("trend_quality", TREND_D1_HH_HL, 33_000, 0.0, 1.0),
    band(
        "trend_quality",
        TIERS_ALIGNMENT_RANK,
        33_000,
        0.0,
        2.0,
        2.0,
        3.0,
        500_000,
    ),
    row("trend_quality", TREND_W1_HH_HL, 66_000, 0.0, 1.0),
    row("trend_quality", TREND_SMA50_SLOPE_PCT, 88_000, 0.0, 5.0),
    row(
        "pullback_volume_dryup",
        PULLBACK_VOLUME_RATIO,
        70_000,
        1.0,
        0.4,
    ),
    row("no_news_window", NO_NEWS_WINDOW, 40_000, 0.0, 1.0),
    row("relative_strength", RS_3M_VS_MARKET_PP, 45_000, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 45_000, 0.0, 10.0),
    row("relative_strength", HIGH52W_NEARNESS, 60_000, 0.7, 1.0),
    row("resistance_room", NEXT_RESISTANCE_R, 60_000, 1.0, 3.0),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 60_000, 30.0, 70.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 100_000, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 50_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 50_000, 0.0, 3.0),
];

/// PB-PULL in a `UPTREND` regime (weight priors §4-2).
pub static PULL_UPTREND: [Indicator; 17] = [
    row("zone_strength", ZONE_EVIDENCE_COUNT, 70_000, 1.0, 4.0),
    row("zone_strength", ZONE_TIMEFRAME_COUNT, 70_000, 1.0, 3.0),
    row("zone_strength", ZONE_HOLD_AT_E, 60_000, 0.0, 1.0),
    row("trend_quality", TREND_D1_HH_HL, 37_500, 0.0, 1.0),
    band(
        "trend_quality",
        TIERS_ALIGNMENT_RANK,
        37_500,
        0.0,
        2.0,
        2.0,
        3.0,
        500_000,
    ),
    row("trend_quality", TREND_W1_HH_HL, 75_000, 0.0, 1.0),
    row("trend_quality", TREND_SMA50_SLOPE_PCT, 100_000, 0.0, 5.0),
    row(
        "pullback_volume_dryup",
        PULLBACK_VOLUME_RATIO,
        70_000,
        1.0,
        0.4,
    ),
    row("no_news_window", NO_NEWS_WINDOW, 40_000, 0.0, 1.0),
    row("relative_strength", RS_3M_VS_MARKET_PP, 45_000, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 45_000, 0.0, 10.0),
    row("relative_strength", HIGH52W_NEARNESS, 60_000, 0.7, 1.0),
    row("resistance_room", NEXT_RESISTANCE_R, 60_000, 1.0, 3.0),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 30_000, 30.0, 70.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 100_000, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 50_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 50_000, 0.0, 3.0),
];

/// PB-PULL in a `RANGE` regime (weight priors §4-2).
pub static PULL_RANGE: [Indicator; 17] = [
    row("zone_strength", ZONE_EVIDENCE_COUNT, 84_000, 1.0, 4.0),
    row("zone_strength", ZONE_TIMEFRAME_COUNT, 84_000, 1.0, 3.0),
    row("zone_strength", ZONE_HOLD_AT_E, 72_000, 0.0, 1.0),
    row("trend_quality", TREND_D1_HH_HL, 27_000, 0.0, 1.0),
    band(
        "trend_quality",
        TIERS_ALIGNMENT_RANK,
        27_000,
        0.0,
        2.0,
        2.0,
        3.0,
        500_000,
    ),
    row("trend_quality", TREND_W1_HH_HL, 54_000, 0.0, 1.0),
    row("trend_quality", TREND_SMA50_SLOPE_PCT, 72_000, 0.0, 5.0),
    row(
        "pullback_volume_dryup",
        PULLBACK_VOLUME_RATIO,
        70_000,
        1.0,
        0.4,
    ),
    row("no_news_window", NO_NEWS_WINDOW, 40_000, 0.0, 1.0),
    row("relative_strength", RS_3M_VS_MARKET_PP, 45_000, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 45_000, 0.0, 10.0),
    row("relative_strength", HIGH52W_NEARNESS, 60_000, 0.7, 1.0),
    row("resistance_room", NEXT_RESISTANCE_R, 60_000, 1.0, 3.0),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 60_000, 30.0, 70.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 100_000, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 50_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 50_000, 0.0, 3.0),
];

/// PB-PULL in a `DOWNTREND` regime (weight priors §4-2).
pub static PULL_DOWNTREND: [Indicator; 17] = [
    row("zone_strength", ZONE_EVIDENCE_COUNT, 77_000, 1.0, 4.0),
    row("zone_strength", ZONE_TIMEFRAME_COUNT, 77_000, 1.0, 3.0),
    row("zone_strength", ZONE_HOLD_AT_E, 66_000, 0.0, 1.0),
    row("trend_quality", TREND_D1_HH_HL, 28_500, 0.0, 1.0),
    band(
        "trend_quality",
        TIERS_ALIGNMENT_RANK,
        28_500,
        0.0,
        2.0,
        2.0,
        3.0,
        500_000,
    ),
    row("trend_quality", TREND_W1_HH_HL, 57_000, 0.0, 1.0),
    row("trend_quality", TREND_SMA50_SLOPE_PCT, 76_000, 0.0, 5.0),
    row(
        "pullback_volume_dryup",
        PULLBACK_VOLUME_RATIO,
        76_000,
        1.0,
        0.4,
    ),
    row("no_news_window", NO_NEWS_WINDOW, 40_000, 0.0, 1.0),
    row("relative_strength", RS_3M_VS_MARKET_PP, 51_500, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 51_500, 0.0, 10.0),
    row("relative_strength", HIGH52W_NEARNESS, 60_000, 0.7, 1.0),
    row("resistance_room", NEXT_RESISTANCE_R, 65_000, 1.0, 3.0),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 30_000, 30.0, 70.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 108_000, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 54_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 54_000, 0.0, 3.0),
];

/// PB-PULL in a `HIGH_VOL` (market volatility) regime (weight priors §4-2).
pub static PULL_HIGH_VOL: [Indicator; 17] = [
    row("zone_strength", ZONE_EVIDENCE_COUNT, 77_000, 1.0, 4.0),
    row("zone_strength", ZONE_TIMEFRAME_COUNT, 77_000, 1.0, 3.0),
    row("zone_strength", ZONE_HOLD_AT_E, 66_000, 0.0, 1.0),
    row("trend_quality", TREND_D1_HH_HL, 30_000, 0.0, 1.0),
    band(
        "trend_quality",
        TIERS_ALIGNMENT_RANK,
        30_000,
        0.0,
        2.0,
        2.0,
        3.0,
        500_000,
    ),
    row("trend_quality", TREND_W1_HH_HL, 60_000, 0.0, 1.0),
    row("trend_quality", TREND_SMA50_SLOPE_PCT, 80_000, 0.0, 5.0),
    row(
        "pullback_volume_dryup",
        PULLBACK_VOLUME_RATIO,
        70_000,
        1.0,
        0.4,
    ),
    row("no_news_window", NO_NEWS_WINDOW, 40_000, 0.0, 1.0),
    row("relative_strength", RS_3M_VS_MARKET_PP, 45_000, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 45_000, 0.0, 10.0),
    row("relative_strength", HIGH52W_NEARNESS, 60_000, 0.7, 1.0),
    row("resistance_room", NEXT_RESISTANCE_R, 60_000, 1.0, 3.0),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 60_000, 30.0, 70.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 100_000, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 50_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 50_000, 0.0, 3.0),
];

/// PB-REV, the base table (weight priors §4-1; the regime unknown): capitulation 0.25 · reclaim 0.12 · zone 0.16 · no news 0.10 · breadth 0.08 · RS 0.06 · W1 trend 0.08 · sector 0.15.
pub static REV: [Indicator; 12] = [
    row(
        "capitulation_volume",
        CAPITULATION_VOLUME_MULTIPLE,
        250_000,
        1.5,
        4.0,
    ),
    row(
        "reclaim_strength",
        M5_RECLAIM_STRENGTH_ATR,
        120_000,
        0.0,
        1.0,
    ),
    row("zone_strength", ZONE_EVIDENCE_COUNT, 80_000, 1.0, 4.0),
    row("zone_strength", ZONE_TIMEFRAME_COUNT, 80_000, 1.0, 3.0),
    row("no_news_window", NO_NEWS_WINDOW, 100_000, 0.0, 1.0),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 80_000, 30.0, 70.0),
    row("relative_strength", RS_3M_VS_MARKET_PP, 30_000, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 30_000, 0.0, 10.0),
    row("trend_quality", TREND_W1_HH_HL, 80_000, 0.0, 1.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 52_000, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 61_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 37_000, 0.0, 3.0),
];

/// PB-REV in a `UPTREND` regime (weight priors §4-2).
pub static REV_UPTREND: [Indicator; 12] = [
    row(
        "capitulation_volume",
        CAPITULATION_VOLUME_MULTIPLE,
        220_000,
        1.5,
        4.0,
    ),
    row(
        "reclaim_strength",
        M5_RECLAIM_STRENGTH_ATR,
        120_000,
        0.0,
        1.0,
    ),
    row("zone_strength", ZONE_EVIDENCE_COUNT, 95_000, 1.0, 4.0),
    row("zone_strength", ZONE_TIMEFRAME_COUNT, 95_000, 1.0, 3.0),
    row("no_news_window", NO_NEWS_WINDOW, 100_000, 0.0, 1.0),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 80_000, 30.0, 70.0),
    row("relative_strength", RS_3M_VS_MARKET_PP, 30_000, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 30_000, 0.0, 10.0),
    row("trend_quality", TREND_W1_HH_HL, 80_000, 0.0, 1.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 52_000, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 61_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 37_000, 0.0, 3.0),
];

/// PB-REV in a `RANGE` regime (weight priors §4-2).
pub static REV_RANGE: [Indicator; 12] = [
    row(
        "capitulation_volume",
        CAPITULATION_VOLUME_MULTIPLE,
        220_000,
        1.5,
        4.0,
    ),
    row(
        "reclaim_strength",
        M5_RECLAIM_STRENGTH_ATR,
        120_000,
        0.0,
        1.0,
    ),
    row("zone_strength", ZONE_EVIDENCE_COUNT, 95_000, 1.0, 4.0),
    row("zone_strength", ZONE_TIMEFRAME_COUNT, 95_000, 1.0, 3.0),
    row("no_news_window", NO_NEWS_WINDOW, 100_000, 0.0, 1.0),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 80_000, 30.0, 70.0),
    row("relative_strength", RS_3M_VS_MARKET_PP, 30_000, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 30_000, 0.0, 10.0),
    row("trend_quality", TREND_W1_HH_HL, 80_000, 0.0, 1.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 52_000, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 61_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 37_000, 0.0, 3.0),
];

/// PB-REV in a `DOWNTREND` regime (weight priors §4-2).
pub static REV_DOWNTREND: [Indicator; 12] = [
    row(
        "capitulation_volume",
        CAPITULATION_VOLUME_MULTIPLE,
        250_000,
        1.5,
        4.0,
    ),
    row(
        "reclaim_strength",
        M5_RECLAIM_STRENGTH_ATR,
        134_000,
        0.0,
        1.0,
    ),
    row("zone_strength", ZONE_EVIDENCE_COUNT, 89_500, 1.0, 4.0),
    row("zone_strength", ZONE_TIMEFRAME_COUNT, 89_500, 1.0, 3.0),
    row("no_news_window", NO_NEWS_WINDOW, 100_000, 0.0, 1.0),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 50_000, 30.0, 70.0),
    row("relative_strength", RS_3M_VS_MARKET_PP, 15_000, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 15_000, 0.0, 10.0),
    row("trend_quality", TREND_W1_HH_HL, 89_000, 0.0, 1.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 58_240, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 68_320, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 41_440, 0.0, 3.0),
];

/// PB-REV in a `HIGH_VOL` (market volatility) regime (weight priors §4-2).
pub static REV_HIGH_VOL: [Indicator; 12] = [
    row(
        "capitulation_volume",
        CAPITULATION_VOLUME_MULTIPLE,
        250_000,
        1.5,
        4.0,
    ),
    row(
        "reclaim_strength",
        M5_RECLAIM_STRENGTH_ATR,
        134_000,
        0.0,
        1.0,
    ),
    row("zone_strength", ZONE_EVIDENCE_COUNT, 89_500, 1.0, 4.0),
    row("zone_strength", ZONE_TIMEFRAME_COUNT, 89_500, 1.0, 3.0),
    row("no_news_window", NO_NEWS_WINDOW, 100_000, 0.0, 1.0),
    row("breadth", BREADTH_ABOVE_SMA50_PCT, 50_000, 30.0, 70.0),
    row("relative_strength", RS_3M_VS_MARKET_PP, 15_000, 0.0, 20.0),
    row("relative_strength", RS_3M_VS_SECTOR_PP, 15_000, 0.0, 10.0),
    row("trend_quality", TREND_W1_HH_HL, 89_000, 0.0, 1.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 58_240, -1.0, 1.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 68_320, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 41_440, 0.0, 3.0),
];

/// PB-MOM, the base table (weight priors §4-1; the regime unknown): catalyst 0.25 (the cap) · rvol 0.12 (Band) · rank and change 0.06 · leader 0.12 · VWAP 0.15 · RS 0.10 · sector 0.20.
pub static MOM: [Indicator; 11] = [
    row("catalyst", CATALYST_TODAY, 250_000, 0.0, 1.0),
    band("rvol_tod", RVOL_TOD, 120_000, 1.0, 1.5, 5.0, 10.0, 300_000),
    row("rank_change", INTRADAY_RANK, 30_000, 30.0, 1.0),
    band(
        "rank_change",
        INTRADAY_CHANGE_PCT,
        30_000,
        3.0,
        8.0,
        15.0,
        30.0,
        300_000,
    ),
    row("sector_leader", SECTOR_LEADER_RANK, 120_000, 5.0, 1.0),
    row("vwap_position", VWAP_POSITION_SIGMA, 150_000, 0.0, 1.0),
    row("relative_strength", HIGH52W_NEARNESS, 50_000, 0.7, 1.0),
    row("relative_strength", RS_3M_VS_MARKET_PP, 50_000, 0.0, 20.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 80_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 50_000, 0.0, 3.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 70_000, -1.0, 1.0),
];

/// PB-MOM in a `UPTREND` regime (weight priors §4-2).
pub static MOM_UPTREND: [Indicator; 11] = [
    row("catalyst", CATALYST_TODAY, 250_000, 0.0, 1.0),
    band("rvol_tod", RVOL_TOD, 120_000, 1.0, 1.5, 5.0, 10.0, 300_000),
    row("rank_change", INTRADAY_RANK, 25_000, 30.0, 1.0),
    band(
        "rank_change",
        INTRADAY_CHANGE_PCT,
        25_000,
        3.0,
        8.0,
        15.0,
        30.0,
        300_000,
    ),
    row("sector_leader", SECTOR_LEADER_RANK, 120_000, 5.0, 1.0),
    row("vwap_position", VWAP_POSITION_SIGMA, 130_000, 0.0, 1.0),
    row("relative_strength", HIGH52W_NEARNESS, 50_000, 0.7, 1.0),
    row("relative_strength", RS_3M_VS_MARKET_PP, 50_000, 0.0, 20.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 92_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 57_500, 0.0, 3.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 80_500, -1.0, 1.0),
];

/// PB-MOM in a `RANGE` regime (weight priors §4-2).
pub static MOM_RANGE: [Indicator; 11] = [
    row("catalyst", CATALYST_TODAY, 250_000, 0.0, 1.0),
    band("rvol_tod", RVOL_TOD, 120_000, 1.0, 1.5, 5.0, 10.0, 300_000),
    row("rank_change", INTRADAY_RANK, 20_000, 30.0, 1.0),
    band(
        "rank_change",
        INTRADAY_CHANGE_PCT,
        20_000,
        3.0,
        8.0,
        15.0,
        30.0,
        300_000,
    ),
    row("sector_leader", SECTOR_LEADER_RANK, 120_000, 5.0, 1.0),
    row("vwap_position", VWAP_POSITION_SIGMA, 170_000, 0.0, 1.0),
    row("relative_strength", HIGH52W_NEARNESS, 50_000, 0.7, 1.0),
    row("relative_strength", RS_3M_VS_MARKET_PP, 50_000, 0.0, 20.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 80_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 50_000, 0.0, 3.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 70_000, -1.0, 1.0),
];

/// PB-MOM in a `DOWNTREND` regime (weight priors §4-2).
pub static MOM_DOWNTREND: [Indicator; 11] = [
    row("catalyst", CATALYST_TODAY, 250_000, 0.0, 1.0),
    band("rvol_tod", RVOL_TOD, 90_000, 1.0, 1.5, 5.0, 10.0, 300_000),
    row("rank_change", INTRADAY_RANK, 20_000, 30.0, 1.0),
    band(
        "rank_change",
        INTRADAY_CHANGE_PCT,
        20_000,
        3.0,
        8.0,
        15.0,
        30.0,
        300_000,
    ),
    row("sector_leader", SECTOR_LEADER_RANK, 125_000, 5.0, 1.0),
    row("vwap_position", VWAP_POSITION_SIGMA, 156_000, 0.0, 1.0),
    row("relative_strength", HIGH52W_NEARNESS, 65_000, 0.7, 1.0),
    row("relative_strength", RS_3M_VS_MARKET_PP, 65_000, 0.0, 20.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 83_600, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 52_250, 0.0, 3.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 73_150, -1.0, 1.0),
];

/// PB-MOM in a `HIGH_VOL` (market volatility) regime (weight priors §4-2).
pub static MOM_HIGH_VOL: [Indicator; 11] = [
    row("catalyst", CATALYST_TODAY, 250_000, 0.0, 1.0),
    band("rvol_tod", RVOL_TOD, 90_000, 1.0, 1.5, 5.0, 10.0, 300_000),
    row("rank_change", INTRADAY_RANK, 30_000, 30.0, 1.0),
    band(
        "rank_change",
        INTRADAY_CHANGE_PCT,
        30_000,
        3.0,
        8.0,
        15.0,
        30.0,
        300_000,
    ),
    row("sector_leader", SECTOR_LEADER_RANK, 120_000, 5.0, 1.0),
    row("vwap_position", VWAP_POSITION_SIGMA, 180_000, 0.0, 1.0),
    row("relative_strength", HIGH52W_NEARNESS, 50_000, 0.7, 1.0),
    row("relative_strength", RS_3M_VS_MARKET_PP, 50_000, 0.0, 20.0),
    row("sector_heat", SECTOR_RETURN_TODAY_PCT, 80_000, 0.0, 5.0),
    row("sector_heat", SECTOR_HOT_COUNT, 50_000, 0.0, 3.0),
    row("sector_heat", SECTOR_RS_STRENGTH, 70_000, -1.0, 1.0),
];

/// A [`ScoreTables::V2`] table (module doc, "Versioned table sets"): its rows, summing to 10⁶,
/// and the story's weight `w` in `C = w·S + (1 − w)·P` — the table's column.
#[derive(Debug)]
pub struct TableV2 {
    /// The setup's key indicators.
    pub rows: &'static [Indicator],
    /// `w`, ppm [U].
    pub w_story_ppm: u32,
}

/// PB-BRK (VCP included), V2 (FIX-1025 C6(a)): its key indicators at equal weight [U], the story's
/// weight `w` 0.35 — rvol_tod 142_858 · base_quality 142_857 · relative_strength 142_857 · pivot_distance 142_857 · sector_heat 142_857 · trend_quality 142_857 · resistance_room 142_857.
pub static BRK_V2: TableV2 = TableV2 {
    rows: &[
        band("rvol_tod", RVOL_TOD, 142_858, 1.0, 1.5, 5.0, 10.0, 300_000),
        row("base_quality", BASE_CONTRACTIONS, 47_619, 1.0, 4.0),
        row("base_quality", BASE_LAST_CONTRACTION_PCT, 47_619, 15.0, 3.0),
        row("base_quality", BASE_VOLUME_DRYUP_RATIO, 47_619, 1.0, 0.4),
        row("relative_strength", RS_3M_VS_MARKET_PP, 71_429, 0.0, 20.0),
        row("relative_strength", HIGH52W_NEARNESS, 71_428, 0.7, 1.0),
        row(
            "pivot_distance",
            ENTRY_PIVOT_DISTANCE_PCT,
            142_857,
            3.0,
            0.0,
        ),
        row("sector_heat", SECTOR_RS_STRENGTH, 142_857, -1.0, 1.0),
        row("trend_quality", TIERS_ALIGNMENT_RANK, 71_429, 0.0, 3.0),
        row("trend_quality", TREND_W1_HH_HL, 71_428, 0.0, 1.0),
        row("resistance_room", NEXT_RESISTANCE_R, 142_857, 1.0, 3.0),
    ],
    w_story_ppm: 350_000,
};

/// PB-BRK-PB (and PB-RET), V2 (FIX-1025 C6(a)): its key indicators at equal weight [U], the story's
/// weight `w` 0.35 — pullback_depth 166_667 · breakout_volume 166_667 · relative_strength 166_667 · sector_heat 166_667 · pullback_volume_dryup 166_666 · reclaim_strength 166_666.
pub static BRK_PB_V2: TableV2 = TableV2 {
    rows: &[
        row("pullback_depth", PULLBACK_DEPTH_ATR, 83_334, 2.5, 0.5),
        row(
            "pullback_depth",
            PULLBACK_HOLDS_BREAKOUT_LOW,
            83_333,
            0.0,
            1.0,
        ),
        row(
            "breakout_volume",
            BREAKOUT_VOLUME_MULTIPLE,
            166_667,
            1.4,
            2.0,
        ),
        row("relative_strength", RS_3M_VS_MARKET_PP, 83_334, 0.0, 20.0),
        row("relative_strength", RS_3M_VS_SECTOR_PP, 83_333, 0.0, 10.0),
        row("sector_heat", SECTOR_RS_STRENGTH, 166_667, -1.0, 1.0),
        row(
            "pullback_volume_dryup",
            PULLBACK_VOLUME_RATIO,
            166_666,
            1.0,
            0.4,
        ),
        row(
            "reclaim_strength",
            M5_RECLAIM_STRENGTH_ATR,
            166_666,
            0.0,
            1.0,
        ),
    ],
    w_story_ppm: 350_000,
};

/// PB-PULL, V2 (FIX-1025 C6(a)): its key indicators at equal weight [U], the story's
/// weight `w` 0.30 — zone_strength 166_667 · trend_quality 166_667 · pullback_volume_dryup 166_667 · relative_strength 166_667 · no_news_window 166_666 · resistance_room 166_666.
pub static PULL_V2: TableV2 = TableV2 {
    rows: &[
        row("zone_strength", ZONE_EVIDENCE_COUNT, 55_556, 1.0, 4.0),
        row("zone_strength", ZONE_TIMEFRAME_COUNT, 55_556, 1.0, 3.0),
        row("zone_strength", ZONE_HOLD_AT_E, 55_555, 0.0, 1.0),
        row("trend_quality", TREND_D1_HH_HL, 41_667, 0.0, 1.0),
        band(
            "trend_quality",
            TIERS_ALIGNMENT_RANK,
            41_667,
            0.0,
            2.0,
            2.0,
            3.0,
            500_000,
        ),
        row("trend_quality", TREND_W1_HH_HL, 41_667, 0.0, 1.0),
        row("trend_quality", TREND_SMA50_SLOPE_PCT, 41_666, 0.0, 5.0),
        row(
            "pullback_volume_dryup",
            PULLBACK_VOLUME_RATIO,
            166_667,
            1.0,
            0.4,
        ),
        row("relative_strength", RS_3M_VS_MARKET_PP, 83_334, 0.0, 20.0),
        row("relative_strength", HIGH52W_NEARNESS, 83_333, 0.7, 1.0),
        row("no_news_window", NO_NEWS_WINDOW, 166_666, 0.0, 1.0),
        row("resistance_room", NEXT_RESISTANCE_R, 166_666, 1.0, 3.0),
    ],
    w_story_ppm: 300_000,
};

/// PB-REV, V2 (FIX-1025 C6(a)): its key indicators at equal weight [U], the story's
/// weight `w` 0.45 — capitulation_volume 250_000 · reclaim_strength 250_000 · zone_strength 250_000 · no_news_window 250_000.
pub static REV_V2: TableV2 = TableV2 {
    rows: &[
        row(
            "capitulation_volume",
            CAPITULATION_VOLUME_MULTIPLE,
            250_000,
            1.5,
            4.0,
        ),
        row(
            "reclaim_strength",
            M5_RECLAIM_STRENGTH_ATR,
            250_000,
            0.0,
            1.0,
        ),
        row("zone_strength", ZONE_EVIDENCE_COUNT, 125_000, 1.0, 4.0),
        row("zone_strength", ZONE_TIMEFRAME_COUNT, 125_000, 1.0, 3.0),
        row("no_news_window", NO_NEWS_WINDOW, 250_000, 0.0, 1.0),
    ],
    w_story_ppm: 450_000,
};

/// PB-MOM, V2 (FIX-1025 C6(a)): its key indicators at equal weight [U], the story's
/// weight `w` 0.35 — catalyst 200_000 · rvol_tod 200_000 · vwap_position 200_000 · sector_leader 200_000 · sector_heat 200_000.
pub static MOM_V2: TableV2 = TableV2 {
    rows: &[
        row("catalyst", CATALYST_TODAY, 200_000, 0.0, 1.0),
        band("rvol_tod", RVOL_TOD, 200_000, 1.0, 1.5, 5.0, 10.0, 300_000),
        row("vwap_position", VWAP_POSITION_SIGMA, 200_000, 0.0, 1.0),
        row("sector_leader", SECTOR_LEADER_RANK, 200_000, 5.0, 1.0),
        row("sector_heat", SECTOR_RETURN_TODAY_PCT, 100_000, 0.0, 5.0),
        row("sector_heat", SECTOR_HOT_COUNT, 100_000, 0.0, 3.0),
    ],
    w_story_ppm: 350_000,
};

/// PB-EVT, V2 (FIX-1025 C6(a)): its key indicators at equal weight [U], the story's
/// weight `w` 0.50 — catalyst 333_334 · rvol_tod 333_333 · vwap_position 333_333.
pub static EVT_V2: TableV2 = TableV2 {
    rows: &[
        row("catalyst", CATALYST_TODAY, 333_334, 0.0, 1.0),
        band("rvol_tod", RVOL_TOD, 333_333, 1.0, 1.5, 5.0, 10.0, 300_000),
        row("vwap_position", VWAP_POSITION_SIGMA, 333_333, 0.0, 1.0),
    ],
    w_story_ppm: 500_000,
};

/// The [`ScoreTables::V2`] table of `playbook`: PB-RET reads PB-BRK-PB's, as under V1.
pub fn table_v2(playbook: Playbook) -> &'static TableV2 {
    match playbook {
        Playbook::Brk => &BRK_V2,
        Playbook::BrkPb | Playbook::Ret => &BRK_PB_V2,
        Playbook::Pull => &PULL_V2,
        Playbook::Rev => &REV_V2,
        Playbook::Mom => &MOM_V2,
        Playbook::Evt => &EVT_V2,
    }
}

/// The SMA200 extension row of the V3 pullback tables (module doc, "The V3 set"): 0 at 10 %
/// under the SMA200, 1 from the SMA200 through 15 % over it, down to 0 at 35 % and beyond [U].
const fn extension(weight_ppm: u32) -> Indicator {
    band(
        "sma200_extension",
        SMA200_EXTENSION_PCT,
        weight_ppm,
        -10.0,
        0.0,
        15.0,
        35.0,
        0,
    )
}

/// PB-BRK, V3 (module doc, "The V3 set"): V2's indicators with `relative_strength` the 52-week
/// nearness alone, the story's weight `w` 0.35 — rvol_tod 142_858 · base_quality 142_857 ·
/// relative_strength 142_857 · pivot_distance 142_857 · sector_heat 142_857 · trend_quality
/// 142_857 · resistance_room 142_857.
pub static BRK_V3: TableV2 = TableV2 {
    rows: &[
        band("rvol_tod", RVOL_TOD, 142_858, 1.0, 1.5, 5.0, 10.0, 300_000),
        row("base_quality", BASE_CONTRACTIONS, 47_619, 1.0, 4.0),
        row("base_quality", BASE_LAST_CONTRACTION_PCT, 47_619, 15.0, 3.0),
        row("base_quality", BASE_VOLUME_DRYUP_RATIO, 47_619, 1.0, 0.4),
        row("relative_strength", HIGH52W_NEARNESS, 142_857, 0.7, 1.0),
        row(
            "pivot_distance",
            ENTRY_PIVOT_DISTANCE_PCT,
            142_857,
            3.0,
            0.0,
        ),
        row("sector_heat", SECTOR_RS_STRENGTH, 142_857, -1.0, 1.0),
        row("trend_quality", TIERS_ALIGNMENT_RANK, 71_429, 0.0, 3.0),
        row("trend_quality", TREND_W1_HH_HL, 71_428, 0.0, 1.0),
        row("resistance_room", NEXT_RESISTANCE_R, 142_857, 1.0, 3.0),
    ],
    w_story_ppm: 350_000,
};

/// PB-BRK-PB (and PB-RET), V3 (module doc, "The V3 set"): V2's indicators with the SMA200
/// extension for the relative strength, the story's weight `w` 0.35 — pullback_depth 166_667 ·
/// breakout_volume 166_667 · sma200_extension 166_667 · sector_heat 166_667 ·
/// pullback_volume_dryup 166_666 · reclaim_strength 166_666.
pub static BRK_PB_V3: TableV2 = TableV2 {
    rows: &[
        row("pullback_depth", PULLBACK_DEPTH_ATR, 83_334, 2.5, 0.5),
        row(
            "pullback_depth",
            PULLBACK_HOLDS_BREAKOUT_LOW,
            83_333,
            0.0,
            1.0,
        ),
        row(
            "breakout_volume",
            BREAKOUT_VOLUME_MULTIPLE,
            166_667,
            1.4,
            2.0,
        ),
        extension(166_667),
        row("sector_heat", SECTOR_RS_STRENGTH, 166_667, -1.0, 1.0),
        row(
            "pullback_volume_dryup",
            PULLBACK_VOLUME_RATIO,
            166_666,
            1.0,
            0.4,
        ),
        row(
            "reclaim_strength",
            M5_RECLAIM_STRENGTH_ATR,
            166_666,
            0.0,
            1.0,
        ),
    ],
    w_story_ppm: 350_000,
};

/// PB-PULL, V3 (module doc, "The V3 set"): V2's indicators with the SMA200 extension for the
/// relative strength, the story's weight `w` 0.30 — zone_strength 166_667 · trend_quality
/// 166_667 · pullback_volume_dryup 166_667 · sma200_extension 166_667 · no_news_window 166_666 ·
/// resistance_room 166_666.
pub static PULL_V3: TableV2 = TableV2 {
    rows: &[
        row("zone_strength", ZONE_EVIDENCE_COUNT, 55_556, 1.0, 4.0),
        row("zone_strength", ZONE_TIMEFRAME_COUNT, 55_556, 1.0, 3.0),
        row("zone_strength", ZONE_HOLD_AT_E, 55_555, 0.0, 1.0),
        row("trend_quality", TREND_D1_HH_HL, 41_667, 0.0, 1.0),
        band(
            "trend_quality",
            TIERS_ALIGNMENT_RANK,
            41_667,
            0.0,
            2.0,
            2.0,
            3.0,
            500_000,
        ),
        row("trend_quality", TREND_W1_HH_HL, 41_667, 0.0, 1.0),
        row("trend_quality", TREND_SMA50_SLOPE_PCT, 41_666, 0.0, 5.0),
        row(
            "pullback_volume_dryup",
            PULLBACK_VOLUME_RATIO,
            166_667,
            1.0,
            0.4,
        ),
        extension(166_667),
        row("no_news_window", NO_NEWS_WINDOW, 166_666, 0.0, 1.0),
        row("resistance_room", NEXT_RESISTANCE_R, 166_666, 1.0, 3.0),
    ],
    w_story_ppm: 300_000,
};

/// The [`ScoreTables::V3`] table of `playbook`: PB-RET reads PB-BRK-PB's; PB-REV, PB-MOM and
/// PB-EVT their V2 tables.
pub fn table_v3(playbook: Playbook) -> &'static TableV2 {
    match playbook {
        Playbook::Brk => &BRK_V3,
        Playbook::BrkPb | Playbook::Ret => &BRK_PB_V3,
        Playbook::Pull => &PULL_V3,
        Playbook::Rev => &REV_V2,
        Playbook::Mom => &MOM_V2,
        Playbook::Evt => &EVT_V2,
    }
}

/// Every [`ScoreTables::V3`] table, `(playbook, table)`, for the sum and shape checks.
pub fn all_tables_v3() -> Vec<(Playbook, &'static TableV2)> {
    Playbook::ALL
        .into_iter()
        .map(|playbook| (playbook, table_v3(playbook)))
        .collect()
}

/// Every [`ScoreTables::V2`] table, `(playbook, table)`, for the sum and shape checks.
pub fn all_tables_v2() -> Vec<(Playbook, &'static TableV2)> {
    Playbook::ALL
        .into_iter()
        .map(|playbook| (playbook, table_v2(playbook)))
        .collect()
}

/// The base table of `playbook` (the regime unknown); `None` for PB-EVT, which has no table
/// (the caller keeps the base risk, tier B).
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

/// The table `playbook` is scored by in `regime` (STR-32 §0-3 4, weight priors §4-2): the
/// bucket's set, or the base table when the regime is not known (`None`). PB-RET reads
/// PB-BRK-PB's tables (§4-6); PB-EVT has none. Every table sums to 10⁶; all are recalibrated
/// on the Shadow forward (every 100 trades, each search counted).
pub fn table_in(playbook: Playbook, regime: Option<RegimeBucket>) -> Option<&'static [Indicator]> {
    use RegimeBucket::{Downtrend, HighVol, Range, Uptrend};
    let sets: [&'static [Indicator]; 5] = match playbook {
        Playbook::Brk => [
            &BRK,
            &BRK_UPTREND,
            &BRK_RANGE,
            &BRK_DOWNTREND,
            &BRK_HIGH_VOL,
        ],
        Playbook::BrkPb | Playbook::Ret => [
            &BRK_PB,
            &BRK_PB_UPTREND,
            &BRK_PB_RANGE,
            &BRK_PB_DOWNTREND,
            &BRK_PB_HIGH_VOL,
        ],
        Playbook::Pull => [
            &PULL,
            &PULL_UPTREND,
            &PULL_RANGE,
            &PULL_DOWNTREND,
            &PULL_HIGH_VOL,
        ],
        Playbook::Rev => [
            &REV,
            &REV_UPTREND,
            &REV_RANGE,
            &REV_DOWNTREND,
            &REV_HIGH_VOL,
        ],
        Playbook::Mom => [
            &MOM,
            &MOM_UPTREND,
            &MOM_RANGE,
            &MOM_DOWNTREND,
            &MOM_HIGH_VOL,
        ],
        Playbook::Evt => return None,
    };
    Some(match regime {
        None => sets[0],
        Some(Uptrend) => sets[1],
        Some(Range) => sets[2],
        Some(Downtrend) => sets[3],
        Some(HighVol) => sets[4],
    })
}

/// Every table, `(playbook, bucket, rows)`, for the sum and shape checks.
pub fn all_tables() -> Vec<(Playbook, Option<RegimeBucket>, &'static [Indicator])> {
    let buckets = [
        None,
        Some(RegimeBucket::Uptrend),
        Some(RegimeBucket::Range),
        Some(RegimeBucket::Downtrend),
        Some(RegimeBucket::HighVol),
    ];
    Playbook::ALL
        .into_iter()
        .flat_map(|playbook| {
            buckets.into_iter().filter_map(move |bucket| {
                table_in(playbook, bucket).map(|rows| (playbook, bucket, rows))
            })
        })
        .collect()
}

/// The record rows (SB-64, TRADING-PIPELINE §18-1 ④, lead 46; c2 owns the schema): readings the
/// runner states beside the score's (`(id, value)` or `(id, (cause, number))`, the same path)
/// that enter neither the score nor the coverage — weight 0, for the forward measurement only.
/// A card states every one (`stock-host` `plan.rs` `card_record`): `score_rec_<id>` = the value
/// at its scale, or `score_rec_missing_<id>__<CAUSE>` = the cause's number (`NO_PRODUCER` for an
/// id nobody stated). `(id, scale)`, the producer's:
///
/// | ids | producer | source |
/// |---|---|---|
/// | `sector_index_intraday_*` | 5a | `SECTOR_INDEX.INTRADAY` (KR sector index vs the prior close, vs the board's composite, its age, the advancing share, limit-ups) |
/// | `foreign_*` · `institution_*` · `retail_*` · `program_*` · `short_volume_ratio` · `margin_balance_change_pct` | 02 | `FLOW.KR_INVESTOR` |
/// | `book_*` | af | the runner's quote source `book_depth` (`quotes.v3` ten-level ladder); `book_pivot_sell_depth` the planner's, PB-BRK |
/// | `flow_*` | af | the runner's quote source `session_flow` (`SESSION.FLOW`, the per-second trade flow); `flow_side_from_delta` 1 when the side came from the cumulative bid/ask volume delta (`BIVL_ASVL_DELTA`), 0 from the print's own flag (`CCLD_DVSN`) |
pub const RECORD_ROWS: [(&str, u8); 26] = [
    ("sector_index_intraday_pct", 4),
    ("sector_index_intraday_vs_market_pp", 4),
    ("sector_index_intraday_age_s", 0),
    ("sector_index_intraday_advance_pct", 4),
    ("sector_index_intraday_limit_up", 0),
    ("foreign_net_value", 0),
    ("institution_net_value", 0),
    ("retail_net_value", 0),
    ("foreign_net_ratio", 6),
    ("institution_net_ratio", 6),
    ("program_net_value", 0),
    ("program_net_ratio", 6),
    ("short_volume_ratio", 6),
    ("margin_balance_change_pct", 4),
    ("book_imbalance5", 6),
    ("book_imbalance10", 6),
    ("book_spread_ticks", 0),
    ("book_age_ms", 0),
    ("book_pivot_sell_depth", 0),
    ("flow_cttr_last", 2),
    ("flow_cttr_m1_mean", 2),
    ("flow_buy_vol_m1", 0),
    ("flow_sell_vol_m1", 0),
    ("flow_buy_ratio_session", 6),
    ("flow_age_ms", 0),
    ("flow_side_from_delta", 0),
];

/// The scale of record row `id` ([`RECORD_ROWS`]); `None` for an id that is no record row.
pub fn record_scale(id: &str) -> Option<u8> {
    RECORD_ROWS
        .iter()
        .find(|(row, _)| *row == id)
        .map(|(_, scale)| *scale)
}

/// The §0-2 indicator (`group`) a row id belongs to, for a reader that has only the id (ec,
/// the desk's §15 card: `score_w_<id>` stamps): every table states one group per id
/// (`golden_playbook_score` `every_id_has_one_group`). `None` for an id no table reads.
pub fn group_of(id: &str) -> Option<&'static str> {
    all_tables()
        .into_iter()
        .flat_map(|(_, _, rows)| rows.iter())
        .chain(
            all_tables_v2()
                .into_iter()
                .chain(all_tables_v3())
                .flat_map(|(_, table)| table.rows.iter()),
        )
        .find(|row| row.id == id)
        .map(|row| row.group)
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
    /// A playbook row the story score counts while it is in force — its story item's id
    /// ([`MOVED_ROWS`]): out of both sums of `P`, never zero (rule `.9`).
    CountedInStory(&'static str),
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
    /// The rule of the table set that produced the card ([`ScoreTables::rule`]).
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
    /// The grade: the score's (rule .8); D when no row is known.
    pub grade: Grade,
    /// Coverage was under 0.5 — recorded only (rule .8), never the grade.
    pub coverage_low: bool,
    /// [`Grade::tier_ppm`] of `grade`.
    pub risk_tier_ppm: u32,
    /// Supplied ids no row of this table reads (wiring typos surface here),
    /// sorted and deduplicated.
    pub unrecognized: Vec<String>,
    /// The playbook score `P`, ppm (rule `.9`): `score_ppm` itself unless the story is in force.
    pub playbook_score_ppm: Option<u32>,
    /// The story card beside it ([`score_combined`]); `None` for a card scored without one.
    pub story: Option<super::story::StoryCard>,
    /// The stock grade's own story card on the same readings ([`super::story::grade_story`], G2
    /// strategy audit M5 — the grade is independent of the candidate's context); `None` beside no
    /// story.
    pub grade_story: Option<super::story::StoryCard>,
}

impl ScoreCard {
    /// Whether the card enters: its grade is above D ([`ENTRY_THRESHOLD_PPM`]), whatever its
    /// coverage (rule .8). Grade D's tier is recorded only.
    pub fn enters(&self) -> bool {
        self.grade != Grade::D
    }

    /// Whether a score was read at all: some row is known (rule .8). A card without one
    /// does not enter, by the coverage, not the threshold.
    pub const fn scored(&self) -> bool {
        self.score_ppm.is_some()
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
/// does not know). `None` when the playbook has no table (PB-EVT): the caller
/// keeps the base risk.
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

/// The playbook rows the story score counts (rule `.9`, FLOW-1018 §1-3 — lead 10-18): `(playbook
/// row, story item)`. Such a row leaves `P` while the story is in force and its item is known.
/// `catalyst_today` is not one: the story's `catalyst_filing` is another measure (five sessions,
/// decayed), so it stays in `P`.
pub const MOVED_ROWS: [(&str, &str); 1] = [(NO_NEWS_WINDOW, super::story::ADVERSE_CLEAR)];

/// What [`weigh`] made of a table.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Weighed {
    /// One reading per row, in table order.
    pub(crate) per_indicator: Vec<IndicatorReading>,
    /// `⌊Σ w·f / Σ w⌋` over the known rows, ppm; `None` when none is known.
    pub(crate) score_ppm: Option<u32>,
    /// Known weight ÷ all weight, ppm (a row counted elsewhere is in neither).
    pub(crate) coverage_ppm: u32,
}

/// The one scorer (module doc, "Arithmetic"): `rows` read on `inputs` and `states`, a row of
/// `elsewhere` (`(row, the story item counting it)`) out of both sums. The playbook card's and the
/// story card's. [`weigh_with`] [`UnknownRule::Excluded`].
pub(crate) fn weigh(
    rows: &[Indicator],
    inputs: &[(&str, Option<f64>)],
    states: &[(&str, &'static str, u32)],
    elsewhere: &[(&str, &'static str)],
) -> Weighed {
    weigh_with(rows, inputs, states, elsewhere, UnknownRule::Excluded)
}

/// [`weigh`] with `unknown` deciding what a row it cannot read counts (module doc, "The V3 set"):
/// under [`UnknownRule::Neutral`] such a row is in both sums at [`NEUTRAL_F_PPM`] — its reading
/// keeps its status and no `f`, `coverage_ppm` is the known weight's either way, and a table with
/// no known row has no score either way.
pub(crate) fn weigh_with(
    rows: &[Indicator],
    inputs: &[(&str, Option<f64>)],
    states: &[(&str, &'static str, u32)],
    elsewhere: &[(&str, &'static str)],
    unknown: UnknownRule,
) -> Weighed {
    let mut per_indicator = Vec::with_capacity(rows.len());
    let mut weight_all: u64 = 0;
    let mut weight_known: u64 = 0;
    let mut weighted_f: u64 = 0;
    let mut weight_neutral: u64 = 0;
    for indicator in rows {
        if let Some((_, item)) = elsewhere.iter().find(|(row, _)| *row == indicator.id) {
            per_indicator.push(IndicatorReading {
                group: indicator.group,
                id: indicator.id,
                raw: None,
                f_ppm: None,
                f: None,
                weight_ppm: indicator.weight_ppm,
                status: IndicatorStatus::CountedInStory(item),
            });
            continue;
        }
        weight_all += u64::from(indicator.weight_ppm);
        let mut supplied = inputs.iter().filter(|(id, _)| *id == indicator.id);
        let state = states.iter().find(|(id, _, _)| *id == indicator.id);
        let (raw, f_ppm, status) = match (supplied.next(), supplied.next(), state) {
            (None, _, Some((_, code, f_ppm))) => {
                (None, Some((*f_ppm).min(PPM)), IndicatorStatus::Stated(code))
            }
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
        } else if unknown == UnknownRule::Neutral {
            weight_neutral += u64::from(indicator.weight_ppm);
            weighted_f += u64::from(indicator.weight_ppm) * u64::from(NEUTRAL_F_PPM);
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

    // Σ w·f ≤ Σ w · 10⁶, so the quotient is ≤ 10⁶ and fits a u32. The neutral rows are in the
    // denominator only under `Neutral` (`weight_neutral` is 0 otherwise).
    let score_ppm =
        (weight_known > 0).then(|| (weighted_f / (weight_known + weight_neutral)) as u32);
    let coverage_ppm = (weight_known * u64::from(PPM))
        .checked_div(weight_all)
        .map_or(0, |quotient| quotient as u32);
    Weighed {
        per_indicator,
        score_ppm,
        coverage_ppm,
    }
}

/// [`score_with_states`] on the table of `regime` ([`table_in`]).
pub fn score_in(
    playbook: Playbook,
    regime: Option<RegimeBucket>,
    inputs: &[(&str, Option<f64>)],
    states: &[(&str, &'static str, u32)],
) -> Option<ScoreCard> {
    let rows = table_in(playbook, regime)?;
    let weighed = weigh(rows, inputs, states, &[]);
    Some(card_of(
        (SCORE_RULE, playbook),
        rows,
        inputs,
        states,
        weighed,
        (None, None),
    ))
}

/// `(id, raw)` readings of a card's rows: `None` = the producer does not know.
pub type Readings<'a> = &'a [(&'a str, Option<f64>)];
/// `(id, code, f_ppm)`: a card's rows known as a state.
pub type States<'a> = &'a [(&'a str, &'static str, u32)];

/// [`score_in`] with the story score beside it (module doc, "The combined score"): the card's
/// `score_ppm` is `C`. `story_inputs` and `story_states` are the context's items
/// ([`super::story::readings`]). `None` when the playbook has no table (PB-EVT).
pub fn score_combined(
    playbook: Playbook,
    regime: Option<RegimeBucket>,
    readings: (Readings<'_>, States<'_>),
    story_readings: (Readings<'_>, States<'_>),
) -> Option<ScoreCard> {
    // V1 reads no market (its story contexts are the playbook's); the grade card beside it is
    // KR's table — a market's caller uses `score_combined_in`.
    score_combined_in(
        ScoreTables::V1,
        MarketId::Kr,
        playbook,
        regime,
        readings,
        story_readings,
    )
}

/// [`score_combined`] on the table set `tables` (module doc, "Versioned table sets"): under V1
/// the playbook's context story and the regime's table; under V2 the playbook's one table and the
/// stock's own story `S` ([`super::story::stock_story`]) at the table's `w`; under V3 the same
/// with `market`'s own story items ([`super::story::stock_story_v3`]) and every unknown row
/// neutral (module doc, "The V3 set"); under V4 V3's tables and the V4 story
/// ([`super::story::stock_story_v4`], module doc "The V4 set"). The stock grade's
/// card beside it ([`ScoreCard::grade_story`], what the trade profile is cut from) is `market`'s
/// grade table under every set: the held lot's profile reads the same table (`stock-features`
/// `held_story`). `None` when the set has no table for the playbook (PB-EVT under V1).
pub fn score_combined_in(
    tables: ScoreTables,
    market: MarketId,
    playbook: Playbook,
    regime: Option<RegimeBucket>,
    (inputs, states): (Readings<'_>, States<'_>),
    (story_inputs, story_states): (Readings<'_>, States<'_>),
) -> Option<ScoreCard> {
    let rows = tables.table(playbook, regime)?;
    let story = match tables {
        ScoreTables::V1 => super::story::story(
            super::story::StoryContext::of(playbook),
            story_inputs,
            story_states,
        ),
        ScoreTables::V2 => {
            super::story::stock_story(table_v2(playbook).w_story_ppm, story_inputs, story_states)
        }
        ScoreTables::V3 => super::story::stock_story_v3(
            market,
            table_v3(playbook).w_story_ppm,
            story_inputs,
            story_states,
        ),
        ScoreTables::V4 => super::story::stock_story_v4(
            market,
            table_v3(playbook).w_story_ppm,
            story_inputs,
            story_states,
        ),
    };
    let grade_story = super::story::grade_story(market, story_inputs, story_states);
    let elsewhere: Vec<(&str, &'static str)> = MOVED_ROWS
        .iter()
        .filter(|(_, item)| story.in_force() && story.known(item))
        .map(|(row, item)| (*row, *item))
        .collect();
    let weighed = weigh_with(rows, inputs, states, &elsewhere, tables.unknown_rule());
    Some(card_of(
        (tables.rule(), playbook),
        rows,
        inputs,
        states,
        weighed,
        (Some(story), Some(grade_story)),
    ))
}

/// The card of a weighed playbook table, `story` beside it (and the stock grade's card): `C` when
/// the story is in force, `P` otherwise.
fn card_of(
    (rule, playbook): (&'static str, Playbook),
    rows: &[Indicator],
    inputs: &[(&str, Option<f64>)],
    states: &[(&str, &'static str, u32)],
    weighed: Weighed,
    (story, grade_story): (
        Option<super::story::StoryCard>,
        Option<super::story::StoryCard>,
    ),
) -> ScoreCard {
    let Weighed {
        per_indicator,
        score_ppm: playbook_score_ppm,
        coverage_ppm,
    } = weighed;
    let score_ppm = match (&story, playbook_score_ppm) {
        (Some(story), Some(p)) if story.in_force() => story
            .score_ppm
            .map_or(Some(p), |s| Some(story.combine(s, p))),
        _ => playbook_score_ppm,
    };
    let coverage_low = coverage_ppm < COVERAGE_CAP_PPM;
    let grade = score_ppm.map_or(Grade::D, Grade::of_score_ppm);

    let mut unrecognized: Vec<String> = inputs
        .iter()
        .map(|(id, _)| *id)
        .chain(states.iter().map(|(id, _, _)| *id))
        .filter(|id| !rows.iter().any(|row| row.id == *id) && record_scale(id).is_none())
        .map(str::to_owned)
        .collect();
    unrecognized.sort();
    unrecognized.dedup();

    ScoreCard {
        rule,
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
        playbook_score_ppm,
        story,
        grade_story,
    }
}

pub(crate) fn ppm_fraction(ppm: u32) -> f64 {
    f64::from(ppm) / f64::from(PPM)
}
