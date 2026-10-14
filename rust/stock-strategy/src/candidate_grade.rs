//! `STRATEGY.md` §3-3 후보 등급 of a `SWING_BREAKOUT` (S04) candidate and the
//! §5-2 starter's source axis — pure, no clock and no I/O.
//!
//! # What the grade is (the canon and its legacy)
//!
//! §3-3: "채점은 스캔 방식마다 다르다 … 셋업이 자기 채점 규칙(축·가중·생산자
//! 부재)을 선언하고 채점기 1개가 그것을 읽어 플레이북 점수 0~100 + 근거 분해"
//! and "결정론 `candidate_grade` 커널: screener hit 수·candidate_types 수·
//! support_zone_count·섹터 RS + 플레이북 점수 5축 … 점수 ≥ 컷이면 적중, 컷 50.0".
//! Both are the legacy code the canon cites \[코드\]:
//!
//! * **Playbook score** ([`score_swing_breakout`]) — `score_playbook`
//!   (`stockbot/strategies/ranking/playbook_score.py`) over the axes the
//!   `S04_swing_breakout` spec declares ([`SWING_BREAKOUT_AXES`]): each axis
//!   0–100, weight 1.0, available-weight mean over the scored axes, no score
//!   below [`MIN_SCORED_AXES`] scored axes.
//! * **Grade** — `stock_data::quant::candidate_grade::compute_candidate_grade`
//!   (prior cuts A ≥ 3 hits · B ≥ 2 · playbook 50.0).
//!
//! # The producers (`stock_data::screen`)
//!
//! | grade axis | producer here | legacy |
//! |---|---|---|
//! | `SCREENER_HIT` | all 13 screeners over the tag book ([`ScreenFacts::tags`]) | `compute_screener_cohorts` |
//! | `CANDIDATE_TYPES` | `screen::confluence::candidate_types` on the scan bar (≥ 3 types) | `candidate_type_classifier.classify` |
//! | `SUPPORT_CONFLUENCE` | the nearest support confluence zone of every engine's `support` (`screen::engines`) at the scan bar | `candidate_ranker._tag_confluence_cohorts` |
//! | `LEADERSHIP` | `RS_LEADER` (RS rating) or `COUNTER_TREND_LEADER` (down-day residual momentum, `stock_data::factor`) | `RS_LEADER` · `COUNTER_TREND_LEADER` |
//! | `PLAYBOOK_SCORE` | [`score_swing_breakout`] | `score_playbook` |
//!
//! and the playbook axes: base structure (VCP · cup-and-handle · 52-week tags),
//! level strength (nearest resistance confluence zone), level distance, RVOL,
//! trend template, leadership (RS · residual · dynamic ratings), overhead room
//! (overhead supply bucket) and sector RS — all eight the legacy declares.
//!
//! # Sector RS (`plan/DAT.md` DAT-2)
//!
//! The runner matches each instrument to its sector first and aggregates the
//! sector's members (`stock_data::sector_rs::compute_sector_rs_map`,
//! cap-weighted N-session returns, ranked against the market) — the
//! cross-section is `stock-host` `composition/derive_grade.rs`; what an
//! instrument reads of it is [`SectorReading`] ([`sector_reading_of`]):
//!
//! * ranked: the legacy percentile `(n − rank)/(n − 1) × 100` — KR from two
//!   ranked sectors (`sector_rs_vote`), US from
//!   `SectorRsParams::min_sectors_for_rank` (`_build_sector_rs_pctiles`) — and
//!   `SECTOR_LEADING` when its sector leads;
//! * built, not ranked (no sector, no return, no cap, a sector below its
//!   member floor): no percentile and no tag — the legacy axis is then
//!   `_tag_present(SECTOR_LEADING)` = **0**, a decided value;
//! * not built (the membership or cap snapshot is not knowable): the axis is
//!   undecided over `[0, 100]` and `SECTOR_LEADING` unknown — never 0.
//!
//! # Decided, legacy-missing, undecided
//!
//! Each axis is a **hit**, a **miss**, **missing as the legacy would say it**
//! (the legacy kernel's `axes_missing`: the producer ran and had nothing to
//! measure — e.g. no support zone under the price) or **undecided** (an input
//! the Rust runner does not have could still make it a hit — a screener gate
//! on fundamentals, a cross-section that could not be built, a sector RS
//! cross-section without its snapshot). Undecided is never
//! a miss: [`CandidateGradeReport::a_reachable`] says whether the undecided
//! axes could still make it A, and [`CandidateGradeReport::starter_grade`]
//! then answers "unknown" to the starter.
//!
//! # The source axis (§5-2 스타터 "HIDDEN_GEM 또는 SWING_QUALITY/SEPA/MEGA 검색식")
//!
//! `HIDDEN_GEM` = the §3-2 grade A; the screeners as above. Eligible when any
//! source holds, ineligible only when every one is decided against.

use serde::Serialize;
use stock_data::quant::candidate_grade::{
    CandidateGrade, Grade, GradeAxis, GradeCuts, GradeInputs, compute_candidate_grade,
};
use stock_data::screen::confluence::{ConfluenceZone, GRADE_TYPES_MIN, ScanBar, candidate_types};
use stock_data::screen::context::OverheadBucket;
use stock_data::screen::pyf::py_sum;
use stock_data::screen::rs_rating::{RsMapMiss, RsRating, TAG_RS_LEADER};
use stock_data::screen::screeners::{
    ALL_SCREENERS, SCREENER_TAGS, STARTER_SCREENERS, ScreenContext, ScreenerVerdict, TagBook,
    TagState, evaluate_in, tags,
};
use stock_data::screen::trend_state::TrendState;
use stock_data::screen::trend_template::{TrendTemplate, TrendTemplateGrade};
use stock_data::sector_rs::{SectorRsParams, SectorRsSignal};

use crate::accumulate;
use crate::swing_ladder::StarterGrade;

/// Identity of this assembly (module doc), carried by every report. v3: the
/// sector RS axis has a producer (eight axes, as the legacy). v4: the
/// screeners read the DAT-24 input tags ([`ScreenInputs`]).
pub const GRADE_RULE_ID: &str = "s04_candidate_grade.v4";
/// The legacy playbook the axes are declared for.
pub const PLAYBOOK_SWING_BREAKOUT: &str = "SWING_BREAKOUT";
/// The package whose candidates are graded here.
pub const S04_STRATEGY_ID: &str = "S04_SWING_BREAKOUT";
/// `MIN_SCORED_AXES` (`playbook_score.py`, prior `[U]`).
pub const MIN_SCORED_AXES: usize = 3;
/// `LEVEL_PROXIMITY_ATR_SPAN` (`cheap_scout_runner.py:25`).
pub const LEVEL_PROXIMITY_ATR_SPAN: f64 = 2.0;
/// `RVOL_NORMALIZE_CAP` (`cheap_scout_runner.py:24`).
pub const RVOL_NORMALIZE_CAP: f64 = 10.0;
/// `COUNTER_TREND_LEADER` (`stockbot/market_data/factor_momentum.py`).
pub const TAG_COUNTER_TREND_LEADER: &str = "COUNTER_TREND_LEADER";

// ── the playbook score ──────────────────────────────────────────────────────

/// A playbook score axis (`playbook_score.py` `AXIS_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScoreAxis {
    BaseStructure,
    LevelStrength,
    LevelDistance,
    Rvol,
    TrendTemplate,
    Leadership,
    OverheadRoom,
    SectorRs,
}

/// `S04_swing_breakout.score_axes`, in declaration order, every weight 1.0.
pub const SWING_BREAKOUT_AXES: [ScoreAxis; 8] = [
    ScoreAxis::BaseStructure,
    ScoreAxis::LevelStrength,
    ScoreAxis::LevelDistance,
    ScoreAxis::Rvol,
    ScoreAxis::TrendTemplate,
    ScoreAxis::Leadership,
    ScoreAxis::OverheadRoom,
    ScoreAxis::SectorRs,
];

/// `AXIS_STATE_*`, plus the runner's undecided axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AxisState {
    /// The axis has a score.
    Scored,
    /// Declared, but this candidate's input is not there — absent in the
    /// legacy too (out of the denominator).
    AbsentData,
    /// No producer of the axis exists in this runner: out of the denominator,
    /// as `STRATEGY.md` §3-3 has a spec declare such an axis (`absent`).
    AbsentProducer,
    /// The runner cannot decide the axis this time: it is out of the measured
    /// score's denominator and spans [`PlaybookScore::range`].
    Undecided,
}

/// One axis of the breakdown.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AxisScore {
    pub axis: ScoreAxis,
    pub weight: f64,
    /// 0–100, rounded to 2 decimals as the legacy breakdown shows it.
    pub score: Option<f64>,
    pub state: AxisState,
    /// Why an axis has no score.
    pub why: Option<&'static str>,
}

/// The playbook score and its breakdown (`PlaybookScore.to_dict`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlaybookScore {
    pub playbook: &'static str,
    /// The score over the scored axes; `None` below [`MIN_SCORED_AXES`].
    pub score: Option<f64>,
    /// The lowest and highest score the undecided axes allow (`None` inside
    /// when some combination has too few axes); equal to `score` when no axis
    /// is undecided.
    pub range: (Option<f64>, Option<f64>),
    /// Whether some combination of the undecided axes has no score at all.
    pub range_may_lack_score: bool,
    pub axes: Vec<AxisScore>,
}

impl PlaybookScore {
    /// Axes with a score.
    pub fn scored_axes(&self) -> usize {
        self.axes
            .iter()
            .filter(|axis| axis.state == AxisState::Scored)
            .count()
    }
}

/// What one axis is for this candidate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AxisValue {
    /// A raw 0–100 value (clamped by the scorer).
    Value(f64),
    /// Absent as the legacy would have it (out of the denominator).
    Absent(&'static str),
    /// No producer in this runner (out of the denominator, module doc).
    AbsentProducer(&'static str),
    /// Undecided: the value lies in `[lo, hi]`, or the axis may be absent.
    Range {
        lo: f64,
        hi: f64,
        may_be_absent: bool,
        why: &'static str,
    },
}

/// What [`score_swing_breakout`] reads — one value per declared axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScoreInput {
    pub base_structure: AxisValue,
    pub level_strength: AxisValue,
    pub level_distance: AxisValue,
    pub rvol: AxisValue,
    pub trend_template: AxisValue,
    pub leadership: AxisValue,
    pub overhead_room: AxisValue,
    pub sector_rs: AxisValue,
}

impl ScoreInput {
    fn get(&self, axis: ScoreAxis) -> AxisValue {
        match axis {
            ScoreAxis::BaseStructure => self.base_structure,
            ScoreAxis::LevelStrength => self.level_strength,
            ScoreAxis::LevelDistance => self.level_distance,
            ScoreAxis::Rvol => self.rvol,
            ScoreAxis::TrendTemplate => self.trend_template,
            ScoreAxis::Leadership => self.leadership,
            ScoreAxis::OverheadRoom => self.overhead_room,
            ScoreAxis::SectorRs => self.sector_rs,
        }
    }
}

/// Python `round(value, 2)`.
fn round2(value: f64) -> f64 {
    format!("{value:.2}").parse().unwrap_or(value)
}

/// `score_playbook`'s mean over `values` (each `Some` = scored).
fn mean_score(values: &[Option<f64>]) -> Option<f64> {
    let scored: Vec<f64> = values
        .iter()
        .flatten()
        .copied()
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 100.0))
        .collect();
    (!scored.is_empty() && scored.len() >= MIN_SCORED_AXES)
        .then(|| round2(scored.iter().fold(0.0, |acc, v| acc + 1.0 * v) / scored.len() as f64))
}

/// `score_playbook(S04.score_axes, …)` (module doc), with the range the
/// undecided axes span.
pub fn score_swing_breakout(input: &ScoreInput) -> PlaybookScore {
    let mut axes = Vec::with_capacity(SWING_BREAKOUT_AXES.len());
    let mut measured: Vec<Option<f64>> = Vec::new();
    // Per axis, every value it may take (`None` = absent).
    let mut options: Vec<Vec<Option<f64>>> = Vec::new();
    for axis in SWING_BREAKOUT_AXES {
        match input.get(axis) {
            AxisValue::Value(raw) if raw.is_finite() => {
                let value = raw.clamp(0.0, 100.0);
                axes.push(AxisScore {
                    axis,
                    weight: 1.0,
                    score: Some(round2(value)),
                    state: AxisState::Scored,
                    why: None,
                });
                measured.push(Some(value));
                options.push(vec![Some(value)]);
            }
            AxisValue::Value(_) => {
                axes.push(AxisScore {
                    axis,
                    weight: 1.0,
                    score: None,
                    state: AxisState::AbsentData,
                    why: Some("값이 유한하지 않음"),
                });
                measured.push(None);
                options.push(vec![None]);
            }
            AxisValue::Absent(why) | AxisValue::AbsentProducer(why) => {
                axes.push(AxisScore {
                    axis,
                    weight: 1.0,
                    score: None,
                    state: if matches!(input.get(axis), AxisValue::Absent(_)) {
                        AxisState::AbsentData
                    } else {
                        AxisState::AbsentProducer
                    },
                    why: Some(why),
                });
                measured.push(None);
                options.push(vec![None]);
            }
            AxisValue::Range {
                lo,
                hi,
                may_be_absent,
                why,
            } => {
                axes.push(AxisScore {
                    axis,
                    weight: 1.0,
                    score: None,
                    state: AxisState::Undecided,
                    why: Some(why),
                });
                measured.push(None);
                let mut opts = vec![Some(lo), Some(hi)];
                if may_be_absent {
                    opts.push(None);
                }
                options.push(opts);
            }
        }
    }
    // The mean is monotone in each axis value, so the extremes of a range are
    // at its ends; enumerate them (at most 3^8, in practice a handful).
    let (mut lo, mut hi): (Option<f64>, Option<f64>) = (None, None);
    let mut may_lack = false;
    let mut choice = vec![0usize; options.len()];
    loop {
        let values: Vec<Option<f64>> = options
            .iter()
            .zip(&choice)
            .map(|(opts, &c)| opts[c])
            .collect();
        match mean_score(&values) {
            Some(s) => {
                lo = Some(lo.map_or(s, |l: f64| l.min(s)));
                hi = Some(hi.map_or(s, |h: f64| h.max(s)));
            }
            None => may_lack = true,
        }
        let mut k = 0;
        loop {
            if k == choice.len() {
                return PlaybookScore {
                    playbook: PLAYBOOK_SWING_BREAKOUT,
                    score: mean_score(&measured),
                    range: (lo, hi),
                    range_may_lack_score: may_lack,
                    axes,
                };
            }
            choice[k] += 1;
            if choice[k] < options[k].len() {
                break;
            }
            choice[k] = 0;
            k += 1;
        }
    }
}

/// `momentum_affine`: a 1–99 rating as 0–100.
pub fn momentum_affine(rating: u32) -> Option<f64> {
    (1..=99)
        .contains(&rating)
        .then(|| (f64::from(rating) - 1.0) / 98.0 * 100.0)
}

// ── the screen ──────────────────────────────────────────────────────────────

/// The instrument's RS reading at the screen's as-of session.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RsReading {
    /// Rated in the cross-section.
    Rated {
        #[serde(flatten)]
        rating: RsRating,
        /// Members ranked.
        pool: usize,
    },
    /// The cross-section exists and this instrument is not in it (outside the
    /// liquid pool or short of history): by the legacy definition it has no
    /// rating.
    Unrated { pool: usize },
    /// The cross-section could not rank.
    NoMap { miss: RsMapMiss },
    /// The cross-section ranked, and this instrument's history inside its
    /// window is cut (a price break — DAT-13 has no adjustment yet): the
    /// legacy, on adjusted closes, would have rated it.
    Undecided { why: &'static str },
    /// This market has no RS layer.
    NotProduced,
}

impl RsReading {
    fn rating(&self) -> Option<&RsRating> {
        match self {
            RsReading::Rated { rating, .. } => Some(rating),
            _ => None,
        }
    }
}

/// A residual or dynamic momentum reading (`stock_data::factor`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FactorReading {
    /// Rated in the cross-section.
    Rated {
        rating: u32,
        is_leader: bool,
        /// Residual momentum only: the down-day partition's leader flag
        /// (`COUNTER_TREND_LEADER`); `false` when the partition has no rank,
        /// as the legacy attaches no tag then.
        counter_trend_leader: bool,
        /// Whether the down-day partition was ranked.
        counter_trend_rated: bool,
        pool: usize,
    },
    /// The cross-section exists and this instrument is not in it.
    Unrated { pool: usize },
    /// No cross-section (`why`).
    NoMap { why: &'static str },
}

impl FactorReading {
    fn rating(&self) -> Option<u32> {
        match self {
            FactorReading::Rated { rating, .. } => Some(*rating),
            _ => None,
        }
    }
}

/// A confluence zone the engines decided, or could not.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ZoneReading {
    Decided { zone: Option<ConfluenceZone> },
    Undecided,
}

/// `SECTOR_LEADING` (`stockbot/strategies/signals/enrich/momentum.py`).
pub const TAG_SECTOR_LEADING: &str = tags::SECTOR_LEADING;

/// The instrument's sector RS at the screen's as-of session (module doc,
/// "Sector RS").
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SectorReading {
    /// Its sector is ranked in the market's cross-section.
    Rated {
        sector: String,
        /// 1 = strongest.
        rank: usize,
        /// Ranked sectors.
        n_sectors: usize,
        /// The sector's return minus the market's, %.
        rs_pct: f64,
        /// The legacy `sector_rs_pctile` (`None` below the market's floor).
        pctile: Option<f64>,
        is_leading: bool,
        is_lagging: bool,
        /// Members the cross-section was built from.
        members: usize,
    },
    /// The cross-section was built and does not rank this instrument (no
    /// sector, no window return, no market cap, a sector below its member
    /// floor): no percentile and no tag — decided.
    Unranked { why: &'static str },
    /// No cross-section: an input it needs is not knowable — undecided.
    NoMap { why: &'static str },
}

/// [`SectorReading`] of a member whose sector the cross-section ranked
/// (`signal`), `members` the cross-section's size: the legacy percentile and
/// tags. KR (`sector_rs_vote`): a percentile from two ranked sectors. US
/// (`_build_sector_rs_pctiles`): from `min_sectors_for_rank`.
pub fn sector_reading_of(signal: &SectorRsSignal, members: usize, us: bool) -> SectorReading {
    let n = signal.n_sectors;
    let floor = if us {
        SectorRsParams::default().min_sectors_for_rank()
    } else {
        2
    };
    let pctile = (n >= floor.max(2) && (1..=n).contains(&signal.rank))
        .then(|| (n - signal.rank) as f64 / (n - 1) as f64 * 100.0);
    SectorReading::Rated {
        sector: signal.sector.clone(),
        rank: signal.rank,
        n_sectors: n,
        rs_pct: signal.rs_pct,
        pctile,
        is_leading: signal.is_leading,
        is_lagging: signal.is_lagging,
        members,
    }
}

/// The reference facts the screen read (`stock-host`
/// `composition/derive_reference.rs`): the snapshot each came from, so a
/// missing value says whether the snapshot or the instrument was missing.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ReferenceReading {
    /// The instrument's sector in the membership snapshot.
    pub sector: Option<String>,
    /// The membership snapshot's as-of (`None` = no snapshot knowable).
    pub sector_as_of: Option<chrono::NaiveDate>,
    /// Market capitalisation (KR: the value master's, which the pool floor and
    /// `MCAP_CAP` read; US: the screener's).
    pub market_cap: Option<f64>,
    /// The cap snapshot's as-of (`None` = no snapshot knowable).
    pub market_cap_as_of: Option<chrono::NaiveDate>,
}

/// The tags the daily engine layer can decide (`stock_data::screen::engines`)
/// that the screeners and the playbook read.
pub const ENGINE_TAGS: [&str; 15] = [
    tags::VCP,
    "CUP_HANDLE_DETECTED",
    tags::MOMENTUM_52W,
    tags::VOLUME_DRYUP_PULLBACK,
    tags::VOLUME_MONEY_SURGE,
    tags::REVERSAL_CONFIRMED,
    "OVERHEAD_SUPPLY_HEAVY",
    tags::OVERHEAD_SUPPLY_LIGHT,
    tags::OVERHEAD_SUPPLY_CLEAR,
    tags::LIMIT_UP_NEAR,
    tags::LIMIT_UP_MID,
    tags::LIMIT_UP_FAR,
    tags::MPL_T1,
    tags::MPL_T2,
    tags::MPL_T3,
];

/// The engine layer's verdicts on one instrument (`stock_data::screen::engines`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EngineScreen {
    /// [`ENGINE_TAGS`] decided present.
    pub present: Vec<String>,
    /// [`ENGINE_TAGS`] the layer could not decide (a market input it lacks).
    pub undecided: Vec<String>,
    /// The engines that voted (provenance).
    pub voted: Vec<&'static str>,
    /// The nearest support confluence zone at the scan bar.
    pub support_zone: ZoneReading,
    /// The nearest resistance confluence zone at the scan bar.
    pub resistance_zone: ZoneReading,
}

impl EngineScreen {
    fn state(&self, tag: &str) -> TagState {
        if self.present.iter().any(|t| t == tag) {
            TagState::Present
        } else if self.undecided.iter().any(|t| t == tag) {
            TagState::Unknown
        } else {
            TagState::Absent
        }
    }
}

/// The screener input tags `plan/DAT.md` DAT-24 produces (`stock-analysis
/// screen-inputs`, lake features sets `scrin_fund` · `scrin_flow` ·
/// `scrin_short`): the legacy `enrich` tags the 13 screeners gate on and no
/// chart reading can decide — and the two short-surge tags of DAT-27, which no
/// screener gate reads (observed and measured by tag edge, weight 0).
pub const SCREEN_INPUT_TAGS: [&str; 7] = [
    tags::FUND_QUALITY_STRONG,
    tags::SUE_PREMIUM,
    tags::SUPPLY_STREAK,
    tags::SUPPLY_ACCEL,
    tags::SHORT_COVER,
    tags::SHORT_SURGE_RISK,
    tags::SHORT_SURGE_PROXY,
];

/// The [`SCREEN_INPUT_TAGS`] as the runner read them at the decision instant
/// (`stock-host` `composition/runner_inputs.rs`): a row the producer committed
/// and that was knowable then (`available_at ≤ decision`), its value 1
/// (present) or 0 (absent). A tag without such a row — none produced, a
/// `MISSING` row (the producer could not decide), a stale one, a variant not
/// adopted for the market — is in `undecided` with why, and the screeners read
/// it unknown, as before the producer existed. The two THEME tags have no
/// producer (`plan/DAT.md` DAT-24: no taxonomy) and stay unknown.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ScreenInputs {
    /// Decided tags: `true` = present.
    pub decided: std::collections::BTreeMap<String, bool>,
    /// Undecided tags, and why.
    pub undecided: std::collections::BTreeMap<String, String>,
}

/// One instrument's daily screen at one completed session.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ScreenFacts {
    /// The as-of daily bar (`Bar::ts_ns`, the session's label).
    pub as_of_bar_ns: i64,
    /// Its close, in price units.
    pub close: f64,
    /// The scan bar (`krx_bar_provider._build_bar`: the last 25 sessions'
    /// ATR(14), RVOL over the 20 before the last, the prior bar); `None` under
    /// 25 bars.
    pub scan: Option<ScanBar>,
    pub trend_template: Option<TrendTemplate>,
    pub trend_state: Option<TrendState>,
    /// The 52-week detector on the as-of bar: `None` = not evaluable.
    pub momentum_52w: Option<bool>,
    pub rs: RsReading,
    pub residual: FactorReading,
    pub dynamic: FactorReading,
    /// The sector RS (module doc, "Sector RS").
    pub sector: SectorReading,
    /// The sector membership and market cap read.
    pub reference: ReferenceReading,
    /// The engine layer; `None` when the history is too short for it
    /// (`stock_data::screen` `ENGINE_MIN_BARS`).
    pub engines: Option<EngineScreen>,
    /// The numbers the two numeric screeners read.
    pub context: ScreenContext,
    /// Whether this market runs the screener layer.
    pub screener_layer: bool,
    /// The DAT-24 screener input tags read at the decision instant
    /// ([`ScreenInputs`]); empty = none read, every one unknown.
    pub inputs: ScreenInputs,
    /// Why a fact above is blank, keyed `<field>_blank_reason` (`scan`, `trend_template`,
    /// `trend_state`, `market_cap`) and written beside the facts: the reason registry's text
    /// form — `SCAN_SCREEN_HISTORY_SHORT{have,need}` (sessions the screen's history holds,
    /// sessions the fact needs), `SCAN_SCREEN_WINDOW_UNREADABLE`,
    /// `SCAN_MARKET_CAP_SNAPSHOT_MISSING`, `SCAN_MARKET_CAP_NOT_LISTED{as_of}` — so the desk reads
    /// the producer's cause and writes none of its own (lead 10-14, 정민님: 원인은 백엔드 코드로). Empty where nothing is blank.
    #[serde(flatten)]
    pub blank_reasons: std::collections::BTreeMap<&'static str, String>,
}

impl ScreenFacts {
    /// The tags this screen decided ([`TagBook`]).
    pub fn tags(&self) -> TagBook {
        let mut book = TagBook::default();
        if let Some(template) = self.trend_template {
            for grade in [
                TrendTemplateGrade::Pass,
                TrendTemplateGrade::Near,
                TrendTemplateGrade::Fail,
            ] {
                book.decide(grade.tag(), template.grade == grade);
            }
        }
        if let Some(state) = self.trend_state {
            for each in [
                TrendState::Uptrend,
                TrendState::Downtrend,
                TrendState::Sideways,
            ] {
                book.decide(each.tag(), state == each);
            }
        }
        match self.rs {
            RsReading::Rated { rating, .. } => book.decide(TAG_RS_LEADER, rating.is_leader),
            RsReading::Unrated { .. } => book.decide(TAG_RS_LEADER, false),
            RsReading::NoMap { .. } | RsReading::Undecided { .. } | RsReading::NotProduced => {}
        }
        match self.residual {
            FactorReading::Rated {
                counter_trend_leader,
                ..
            } => book.decide(TAG_COUNTER_TREND_LEADER, counter_trend_leader),
            FactorReading::Unrated { .. } => book.decide(TAG_COUNTER_TREND_LEADER, false),
            FactorReading::NoMap { .. } => {}
        }
        match &self.sector {
            SectorReading::Rated { is_leading, .. } => {
                book.decide(TAG_SECTOR_LEADING, *is_leading);
            }
            SectorReading::Unranked { .. } => book.decide(TAG_SECTOR_LEADING, false),
            SectorReading::NoMap { .. } => {}
        }
        if let Some(engines) = &self.engines {
            for tag in ENGINE_TAGS {
                book.set(tag, engines.state(tag));
            }
            match engines.support_zone {
                ZoneReading::Decided { zone } => {
                    book.decide(tags::LEVEL_CONFLUENCE_PREFIX, zone.is_some());
                }
                ZoneReading::Undecided => {}
            }
        } else if let Some(fired) = self.momentum_52w {
            book.decide(tags::MOMENTUM_52W, fired);
        }
        if let Some(scan) = &self.scan
            && let Some((strong, _, _)) =
                stock_data::screen::context::close_strength(&ohlcv_of_scan(scan), scan.atr)
        {
            book.decide(tags::CLOSE_STRONG, strong);
        }
        for (tag, present) in &self.inputs.decided {
            if SCREEN_INPUT_TAGS.contains(&tag.as_str()) {
                book.decide(tag, *present);
            }
        }
        book
    }
}

fn ohlcv_of_scan(scan: &ScanBar) -> stock_data::screen::pyf::Ohlcv {
    stock_data::screen::pyf::Ohlcv {
        open: scan.open,
        high: scan.high,
        low: scan.low,
        close: scan.close,
        volume: 0.0,
    }
}

// ── the grade ───────────────────────────────────────────────────────────────

/// How one grade axis came out (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AxisOutcome {
    Hit,
    Miss,
    /// Missing as the legacy kernel would say it; cannot become a hit.
    LegacyMissing,
    /// Undecided: could still be a hit.
    Undecided,
}

/// An axis that is not a hit or a miss, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MissingAxis {
    pub axis: GradeAxis,
    pub outcome: AxisOutcome,
    pub why: String,
}

/// One screener's answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ScreenerReading {
    pub screener: &'static str,
    /// `None` = the market has no screener layer.
    pub verdict: Option<ScreenerVerdict>,
    /// `SCREENER_*_DIED_AT_*` of a death.
    pub receipt: Option<String>,
}

/// The candidate's grade, score, breakdown and sources.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CandidateGradeReport {
    pub rule: &'static str,
    /// The kernel's rule version (`axes5:a3:b2:pb50`).
    pub rule_version: String,
    pub grade: Grade,
    pub axes_hit: Vec<GradeAxis>,
    pub axes_missing: Vec<MissingAxis>,
    /// Not A, and the undecided axes could still lift it to A.
    pub a_reachable: bool,
    pub playbook: PlaybookScore,
    /// The candidate types of the scan bar (`None` = no scan bar).
    pub candidate_types: Option<Vec<&'static str>>,
    pub screen: ScreenFacts,
    /// All 13 screeners, in the legacy order.
    pub screeners: Vec<ScreenerReading>,
    /// The decided §3-2 grade, when published.
    pub hidden_gem_grade: Option<&'static str>,
    /// `HIDDEN_GEM` and the matched starter screeners.
    pub source_tags: Vec<String>,
    /// §5-2 source: any source holds / every source decided against / neither.
    pub source_eligible: Option<bool>,
}

impl CandidateGradeReport {
    /// The grade the §5-2 starter reads: A; B or C when the undecided axes
    /// cannot lift it to A; otherwise unknown.
    pub fn starter_grade(&self) -> Option<StarterGrade> {
        match self.grade {
            Grade::A => Some(StarterGrade::A),
            _ if self.a_reachable => None,
            Grade::B => Some(StarterGrade::B),
            Grade::C => Some(StarterGrade::C),
        }
    }
}

const WHY_SHORT: &str = "엔진 층 판정 불가(완료 일봉이 엔진 최소 봉 수에 못 미침)";

fn playbook_input(screen: &ScreenFacts, trigger: Option<f64>) -> ScoreInput {
    let undecided = |why| AxisValue::Range {
        lo: 0.0,
        hi: 100.0,
        may_be_absent: false,
        why,
    };
    // `_tag_present(VCP, CUP_HANDLE, MOMENTUM_52W)`.
    let base_structure = match &screen.engines {
        None => undecided(WHY_SHORT),
        Some(engines) => {
            let states =
                [tags::VCP, "CUP_HANDLE_DETECTED", tags::MOMENTUM_52W].map(|t| engines.state(t));
            if states.contains(&TagState::Present) {
                AxisValue::Value(100.0)
            } else if states.contains(&TagState::Unknown) {
                undecided("베이스 형상 태그 판정 불가")
            } else {
                AxisValue::Value(0.0)
            }
        }
    };
    // `_score_level_strength` (BREAKOUT reads the resistance zone count).
    let level_strength = match screen.engines.as_ref().map(|e| e.resistance_zone) {
        None => AxisValue::Range {
            lo: 100.0,
            hi: 100.0,
            may_be_absent: true,
            why: WHY_SHORT,
        },
        Some(ZoneReading::Decided { zone: Some(zone) }) => {
            AxisValue::Value((zone.count as f64 / 2.0).min(1.0) * 100.0)
        }
        Some(ZoneReading::Decided { zone: None }) => {
            AxisValue::Absent("현재가 위 저항 confluence zone 없음")
        }
        Some(ZoneReading::Undecided) => AxisValue::Range {
            lo: 100.0,
            hi: 100.0,
            may_be_absent: true,
            why: "저항 confluence 판정 불가(시장 입력 결손 엔진)",
        },
    };
    // `_score_level_distance`.
    let level_distance = match (screen.scan, trigger) {
        (Some(scan), Some(level))
            if scan.close.is_finite()
                && scan.close > 0.0
                && scan.atr.is_finite()
                && scan.atr > 0.0
                && level.is_finite()
                && level > 0.0 =>
        {
            let dist_atr = (scan.close - level).abs() / scan.atr;
            AxisValue::Value(
                ((LEVEL_PROXIMITY_ATR_SPAN - dist_atr) / LEVEL_PROXIMITY_ATR_SPAN).max(0.0) * 100.0,
            )
        }
        _ => AxisValue::Absent("스캔 봉·ATR·트리거 중 결손"),
    };
    // `_score_rvol`.
    let rvol = match screen.scan {
        Some(scan) if scan.rvol.is_finite() && scan.rvol > 0.0 => {
            AxisValue::Value((scan.rvol / RVOL_NORMALIZE_CAP).min(1.0) * 100.0)
        }
        _ => AxisValue::Absent("완료봉 RVOL 없음"),
    };
    // `_tag_ordinal(FAIL, NEAR, PASS)`.
    let trend_template = match screen.trend_template {
        Some(t) => AxisValue::Value(f64::from(t.grade.ordinal()) / 2.0 * 100.0),
        None => AxisValue::Absent("추세 템플릿 판정 불가(완료 일봉 252 미만·퇴화)"),
    };
    // `_score_leadership`: available mean of the three ratings.
    let known: Vec<f64> = [
        screen.rs.rating().map(|r| r.rating),
        screen.residual.rating(),
        screen.dynamic.rating(),
    ]
    .into_iter()
    .flatten()
    .filter_map(momentum_affine)
    .collect();
    let open = [
        matches!(
            screen.rs,
            RsReading::NoMap { .. } | RsReading::Undecided { .. }
        ),
        matches!(screen.residual, FactorReading::NoMap { .. }),
        matches!(screen.dynamic, FactorReading::NoMap { .. }),
    ]
    .iter()
    .filter(|b| **b)
    .count();
    let leadership = if open == 0 {
        if known.is_empty() {
            AxisValue::Absent("횡단면 rating 없음(풀 밖·이력 부족)")
        } else {
            AxisValue::Value(py_sum(known.iter().copied()) / known.len() as f64)
        }
    } else {
        // Each unbuilt map's rating is anywhere in 0–100, or absent.
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for extra in 0..=open {
            for value in [0.0, 100.0] {
                let mut v = known.clone();
                v.extend(std::iter::repeat_n(value, extra));
                if !v.is_empty() {
                    let m = py_sum(v.iter().copied()) / v.len() as f64;
                    lo = lo.min(m);
                    hi = hi.max(m);
                }
            }
        }
        AxisValue::Range {
            lo,
            hi,
            may_be_absent: known.is_empty(),
            why: "횡단면 rating 일부 산출 불가(맵 없음)",
        }
    };
    // `_tag_ordinal(HEAVY, LIGHT, CLEAR)`.
    let overhead_room = match &screen.engines {
        None => AxisValue::Range {
            lo: 0.0,
            hi: 100.0,
            may_be_absent: true,
            why: WHY_SHORT,
        },
        Some(engines) => OverheadBucket::ALL
            .iter()
            .enumerate()
            .find(|(_, b)| engines.state(b.tag()) == TagState::Present)
            .map_or(
                AxisValue::Absent("매물대 판정 불가(히스토그램 표본 부족)"),
                |(i, _)| AxisValue::Value(i as f64 / 2.0 * 100.0),
            ),
    };
    // `_score_sector_rs`: the percentile, else `_tag_present(SECTOR_LEADING)`.
    let sector_rs = match &screen.sector {
        SectorReading::Rated {
            pctile: Some(p), ..
        } if (0.0..=100.0).contains(p) => AxisValue::Value(*p),
        SectorReading::Rated { is_leading, .. } => {
            AxisValue::Value(if *is_leading { 100.0 } else { 0.0 })
        }
        SectorReading::Unranked { .. } => AxisValue::Value(0.0),
        SectorReading::NoMap { why } => AxisValue::Range {
            lo: 0.0,
            hi: 100.0,
            may_be_absent: false,
            why,
        },
    };
    ScoreInput {
        base_structure,
        level_strength,
        level_distance,
        rvol,
        trend_template,
        leadership,
        overhead_room,
        sector_rs,
    }
}

/// Grades one S04 candidate: its instrument's `screen`, the scenario's
/// `trigger` (price units) and the instrument's decided §3-2 grade.
pub fn grade_candidate(
    screen: &ScreenFacts,
    trigger: Option<f64>,
    hidden_gem: Option<accumulate::Grade>,
) -> CandidateGradeReport {
    let cuts = GradeCuts::default_prior();
    let playbook = score_swing_breakout(&playbook_input(screen, trigger));
    let book = screen.tags();

    // ── SCREENER_HIT ──
    let screeners: Vec<ScreenerReading> = ALL_SCREENERS
        .iter()
        .map(|spec| {
            if screen.screener_layer {
                let verdict = evaluate_in(spec, &book, &screen.context);
                ScreenerReading {
                    screener: spec.tag,
                    receipt: verdict.death_tag(spec),
                    verdict: Some(verdict),
                }
            } else {
                ScreenerReading {
                    screener: spec.tag,
                    verdict: None,
                    receipt: None,
                }
            }
        })
        .collect();
    let matched: Vec<String> = screeners
        .iter()
        .filter(|r| r.verdict.as_ref().and_then(ScreenerVerdict::decided) == Some(true))
        .map(|r| r.screener.to_owned())
        .collect();
    let undecided_screeners: Vec<&str> = screeners
        .iter()
        .filter(|r| r.verdict.as_ref().is_some_and(|v| v.decided().is_none()))
        .map(|r| r.screener)
        .collect();
    let screener_hit = if !screen.screener_layer {
        (
            AxisOutcome::LegacyMissing,
            "이 시장에는 검색식 층이 없음".to_owned(),
        )
    } else if !matched.is_empty() {
        (AxisOutcome::Hit, String::new())
    } else if undecided_screeners.is_empty() {
        (AxisOutcome::Miss, String::new())
    } else {
        (
            AxisOutcome::Undecided,
            format!(
                "검색식 일치 없음, 판정 불가 {}종(입력 결손): {}",
                undecided_screeners.len(),
                undecided_screeners.join(",")
            ),
        )
    };

    // ── CANDIDATE_TYPES ──
    let types = screen.scan.as_ref().map(candidate_types);
    let candidate_types_axis = match &types {
        Some(t) if t.len() >= GRADE_TYPES_MIN => (AxisOutcome::Hit, String::new()),
        Some(_) => (AxisOutcome::Miss, String::new()),
        None => (
            AxisOutcome::Undecided,
            "스캔 봉 없음(완료 일봉 25 미만)".to_owned(),
        ),
    };

    // ── SUPPORT_CONFLUENCE ──
    let support = match (&screen.engines, &screen.scan) {
        (Some(engines), Some(_)) => match engines.support_zone {
            ZoneReading::Decided { zone: Some(_) } => (AxisOutcome::Hit, String::new()),
            ZoneReading::Decided { zone: None } => (
                AxisOutcome::LegacyMissing,
                "현재가 아래 지지 confluence zone 없음(레거시도 결측)".to_owned(),
            ),
            ZoneReading::Undecided => (
                AxisOutcome::Undecided,
                "지지 confluence 판정 불가(시장 입력 결손 엔진)".to_owned(),
            ),
        },
        _ => (AxisOutcome::Undecided, WHY_SHORT.to_owned()),
    };

    // ── LEADERSHIP ──
    let rs_leader = match screen.rs {
        RsReading::Rated { rating, .. } => Some(rating.is_leader),
        // No RS layer: no RS tag, as on the legacy US.
        RsReading::Unrated { .. } | RsReading::NotProduced => Some(false),
        RsReading::NoMap { .. } | RsReading::Undecided { .. } => None,
    };
    let ct_leader = match screen.residual {
        FactorReading::Rated {
            counter_trend_leader,
            ..
        } => Some(counter_trend_leader),
        FactorReading::Unrated { .. } => Some(false),
        FactorReading::NoMap { .. } => None,
    };
    let measured = screen.rs.rating().is_some() || screen.residual.rating().is_some();
    let leadership = if rs_leader == Some(true) || ct_leader == Some(true) {
        (AxisOutcome::Hit, String::new())
    } else if rs_leader.is_none() || ct_leader.is_none() {
        (
            AxisOutcome::Undecided,
            "리더십 횡단면 일부 산출 불가(RS 또는 잔차 모멘텀 맵 없음)".to_owned(),
        )
    } else if measured {
        (AxisOutcome::Miss, String::new())
    } else {
        (
            AxisOutcome::LegacyMissing,
            "RS·잔차 모멘텀 어느 횡단면에도 없음(유동성 풀 밖·이력 부족)".to_owned(),
        )
    };

    // ── PLAYBOOK_SCORE ──
    let cut = cuts.playbook_cut();
    let playbook_axis = match playbook.range {
        (Some(lo), Some(_)) if lo >= cut && !playbook.range_may_lack_score => {
            (AxisOutcome::Hit, String::new())
        }
        (Some(_), Some(hi)) if hi < cut && !playbook.range_may_lack_score => {
            (AxisOutcome::Miss, String::new())
        }
        (None, None) => (
            AxisOutcome::LegacyMissing,
            "플레이북 점수 없음 — 채점된 축이 3 개 미만".to_owned(),
        ),
        (lo, hi) => (
            AxisOutcome::Undecided,
            format!("판정 불가 축이 점수를 컷 {cut} 양쪽에 둘 수 있음(범위 {lo:?}~{hi:?})"),
        ),
    };

    let outcomes = [
        (GradeAxis::ScreenerHit, screener_hit),
        (GradeAxis::CandidateTypes, candidate_types_axis),
        (GradeAxis::SupportConfluence, support),
        (GradeAxis::Leadership, leadership),
        (GradeAxis::PlaybookScore, playbook_axis),
    ];

    // The kernel, fed so its hits are exactly the hits above.
    let hit = |axis: GradeAxis| {
        outcomes
            .iter()
            .any(|(a, (o, _))| *a == axis && *o == AxisOutcome::Hit)
    };
    let mut votes: Vec<String> = matched.clone();
    let leader_tags = vec![
        TAG_RS_LEADER.to_owned(),
        TAG_COUNTER_TREND_LEADER.to_owned(),
    ];
    if hit(GradeAxis::Leadership) {
        if rs_leader == Some(true) {
            votes.push(TAG_RS_LEADER.to_owned());
        }
        if ct_leader == Some(true) {
            votes.push(TAG_COUNTER_TREND_LEADER.to_owned());
        }
    }
    let type_strings: Vec<String> = if hit(GradeAxis::CandidateTypes) {
        types.iter().flatten().map(|t| (*t).to_owned()).collect()
    } else {
        Vec::new()
    };
    let support_count = if hit(GradeAxis::SupportConfluence) {
        match screen.engines.as_ref().map(|e| e.support_zone) {
            Some(ZoneReading::Decided { zone: Some(z) }) => Some(z.count as i64),
            _ => None,
        }
    } else {
        None
    };
    let vocabulary: Vec<String> = SCREENER_TAGS.iter().map(|t| (*t).to_owned()).collect();
    let kernel: CandidateGrade = compute_candidate_grade(
        &GradeInputs {
            votes: &votes,
            candidate_types: &type_strings,
            support_zone_count: support_count,
            leadership_measured: hit(GradeAxis::Leadership),
            screener_tags: Some(vocabulary.as_slice()),
            leader_tags: &leader_tags,
            playbook_score: if hit(GradeAxis::PlaybookScore) {
                playbook.range.0
            } else {
                None
            },
        },
        &cuts,
    );
    debug_assert!(
        outcomes
            .iter()
            .all(|(a, (o, _))| kernel.axes_hit.contains(a) == (*o == AxisOutcome::Hit)),
        "kernel hits follow the axis outcomes"
    );

    let axes_missing: Vec<MissingAxis> = outcomes
        .iter()
        .filter(|(_, (o, _))| matches!(o, AxisOutcome::LegacyMissing | AxisOutcome::Undecided))
        .map(|(axis, (outcome, why))| MissingAxis {
            axis: *axis,
            outcome: *outcome,
            why: why.clone(),
        })
        .collect();
    let undecided = outcomes
        .iter()
        .filter(|(_, (o, _))| *o == AxisOutcome::Undecided)
        .count();
    let a_reachable = kernel.grade != Grade::A && kernel.axes_hit.len() + undecided >= cuts.a_cut();

    // ── §5-2 source ──
    let hidden_gem_a = hidden_gem.map(|grade| grade == accumulate::Grade::A);
    let mut source_tags = Vec::new();
    if hidden_gem_a == Some(true) {
        source_tags.push("HIDDEN_GEM".to_owned());
    }
    let starter_names: Vec<&str> = STARTER_SCREENERS.iter().map(|s| s.tag).collect();
    source_tags.extend(
        matched
            .iter()
            .filter(|m| starter_names.contains(&m.as_str()))
            .cloned(),
    );
    let starters_against = screen.screener_layer
        && screeners
            .iter()
            .filter(|r| starter_names.contains(&r.screener))
            .all(|r| r.verdict.as_ref().and_then(ScreenerVerdict::decided) == Some(false));
    let source_eligible = if !source_tags.is_empty() {
        Some(true)
    } else if hidden_gem_a == Some(false) && starters_against {
        Some(false)
    } else {
        None
    };

    CandidateGradeReport {
        rule: GRADE_RULE_ID,
        rule_version: kernel.measurement_contract.rule_version.clone(),
        grade: kernel.grade,
        axes_hit: kernel.axes_hit,
        axes_missing,
        a_reachable,
        playbook,
        candidate_types: types,
        screen: screen.clone(),
        screeners,
        hidden_gem_grade: hidden_gem.map(accumulate::Grade::code),
        source_tags,
        source_eligible,
    }
}
