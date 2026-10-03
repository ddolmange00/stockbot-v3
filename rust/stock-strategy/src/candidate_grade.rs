//! `STRATEGY.md` §3-3 후보 등급 of a `SWING_BREAKOUT` (S04) candidate and the
//! §5-2 starter's source axis — pure, no clock and no I/O.
//!
//! # What the grade is (the canon and its legacy)
//!
//! §3-3: "채점은 스캔 방식마다 다르다 … 셋업이 자기 채점 규칙(축·가중·생산자
//! 부재)을 선언하고 채점기 1개가 그것을 읽어 플레이북 점수 0~100 + 근거 분해"
//! and "결정론 `candidate_grade` 커널: screener hit 수·candidate_types 수·
//! support_zone_count·섹터 RS + 플레이북 점수 5축 … 점수 ≥ 컷이면 적중, 컷 50.0".
//! Both are the legacy code the canon cites [코드]:
//!
//! * **Playbook score** ([`score_swing_breakout`]) — `score_playbook`
//!   (`stockbot/strategies/ranking/playbook_score.py`) over the axes the
//!   `S04_swing_breakout` spec declares (`stockbot/strategies/strategy_spec.py`
//!   `score_axes`, [`SWING_BREAKOUT_AXES`]): each axis 0–100, weight 1.0,
//!   available-weight mean over the scored axes, no score below
//!   [`MIN_SCORED_AXES`] scored axes; the axis values, the 2-decimal rounding
//!   and every constant are the legacy's.
//! * **Grade** — `stock_data::quant::candidate_grade::compute_candidate_grade`
//!   (the port of `stockbot/shared/quant/candidate_grade.py`, prior cuts
//!   A ≥ 3 hits · B ≥ 2 · playbook 50.0): absolute hit counts, an unmeasured
//!   axis is never a hit and never a zero.
//!
//! # What this runner can measure — and what it cannot
//!
//! An axis whose producer the Rust runner does not have is **missing**, with
//! its reason ([`MissingAxis`]), never a miss:
//!
//! | grade axis | here |
//! |---|---|
//! | `SCREENER_HIT` | a hit when `SEPA_STAGE2`, `MEGA_MULTIDAY` or `SWING_QUALITY` matched; otherwise missing — 10 of the 13 screeners have no producer, so "no match" is not a measured miss |
//! | `CANDIDATE_TYPES` | missing: the legacy setup classifier (`candidate_types`) has no Rust producer |
//! | `SUPPORT_CONFLUENCE` | missing: the legacy count clusters the support coordinates of every specialist vote; that vote set has no Rust producer |
//! | `LEADERSHIP` | a hit when the RS rating is a leader (`RS_LEADER`); otherwise missing — the other leader tag (`COUNTER_TREND_LEADER`, residual momentum) has no producer in the runner |
//! | `PLAYBOOK_SCORE` | the score below, a hit at ≥ 50.0 |
//!
//! A missing axis cannot change a grade that is already A (missing is never a
//! hit, so the measured hits alone reached the cut). A B or C with missing
//! axes is a **floor**: [`CandidateGradeReport::a_reachable`] says whether the
//! missing axes could still make it A, and [`CandidateGradeReport::starter_grade`]
//! then answers "unknown" to the starter instead of "not A".
//!
//! # The source axis (§5-2 스타터 "HIDDEN_GEM 또는 SWING_QUALITY/SEPA/MEGA 검색식")
//!
//! `HIDDEN_GEM` = the §3-2 grade A (the four-condition intersection, §3-1);
//! the screeners as [`stock_data::screen::screeners`] decides them. Eligible
//! when any source holds, ineligible only when every one is decided against.

use serde::Serialize;
use stock_data::quant::candidate_grade::{
    CandidateGrade, Grade, GradeAxis, GradeCuts, GradeInputs, compute_candidate_grade,
};
use stock_data::screen::rs_rating::{RsMapMiss, RsRating, TAG_RS_LEADER};
use stock_data::screen::screeners::{
    SCREENER_TAGS, STARTER_SCREENERS, ScreenerVerdict, TagBook, evaluate, tags,
};
use stock_data::screen::trend_state::TrendState;
use stock_data::screen::trend_template::{TrendTemplate, TrendTemplateGrade};

use crate::accumulate;
use crate::swing_ladder::StarterGrade;

/// Identity of this assembly (module doc), carried by every report.
pub const GRADE_RULE_ID: &str = "s04_candidate_grade.v1";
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

/// `AXIS_STATE_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AxisState {
    /// The axis has a score.
    Scored,
    /// Declared, but this candidate's input is not there (out of the denominator).
    AbsentData,
    /// No producer of the axis exists in this runner (out of the denominator).
    AbsentProducer,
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
    /// `None` below [`MIN_SCORED_AXES`] scored axes.
    pub score: Option<f64>,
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

/// What [`score_swing_breakout`] reads — facts already measured, in price
/// units (`f64`, as the legacy scorer reads them).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScoreInput {
    /// The completed close the screen is as of (`bar.close`).
    pub price: Option<f64>,
    /// Wilder ATR(14) of the same bars (`bar.atr_14`).
    pub atr: Option<f64>,
    /// The scenario's trigger level (`trigger_chain` `resistance`).
    pub trigger: Option<f64>,
    /// The completed bar's RVOL: its volume over the mean of the 20 before it
    /// (`krx_bar_provider._build_bar`).
    pub rvol: Option<f64>,
    pub trend_template: Option<TrendTemplateGrade>,
    /// The 52-week breakout detector on the as-of bar: `None` = not evaluable.
    pub momentum_52w: Option<bool>,
    /// The RS rating (1–99), when rated.
    pub rs_rating: Option<u32>,
}

/// Python `round(value, 2)`: correctly rounded on the exact binary value,
/// which Rust's fixed-precision formatting is too.
fn round2(value: f64) -> f64 {
    format!("{value:.2}").parse().unwrap_or(value)
}

fn axis_raw(axis: ScoreAxis, input: &ScoreInput) -> Result<f64, (AxisState, &'static str)> {
    let data = |why| (AxisState::AbsentData, why);
    let producer = |why| (AxisState::AbsentProducer, why);
    match axis {
        // `_tag_present(VCP, CUP_HANDLE, MOMENTUM_52W)`.
        ScoreAxis::BaseStructure => match input.momentum_52w {
            Some(true) => Ok(100.0),
            Some(false) => Err(data(
                "52주 돌파 아님 — VCP·컵핸들 검출기가 러너에 없어 0 점으로 단정할 수 없음",
            )),
            None => Err(data("52주 돌파 검출기 판정 불가(완료 일봉 252 미만)")),
        },
        ScoreAxis::LevelStrength => Err(producer(
            "돌파 레벨 confluence(16 디텍터 resistance 좌표 군집) 생산자가 러너에 없음",
        )),
        // `_score_level_distance`: max(0, (span − |p − l| / atr) / span) × 100.
        ScoreAxis::LevelDistance => {
            let (Some(price), Some(atr), Some(level)) = (input.price, input.atr, input.trigger)
            else {
                return Err(data("종가·ATR·트리거 중 결손"));
            };
            if !(price.is_finite() && price > 0.0 && atr.is_finite() && atr > 0.0)
                || !(level.is_finite() && level > 0.0)
            {
                return Err(data("종가·ATR·트리거가 양수가 아님"));
            }
            let dist_atr = (price - level).abs() / atr;
            let span = LEVEL_PROXIMITY_ATR_SPAN;
            Ok(((span - dist_atr) / span).max(0.0) * 100.0)
        }
        // `_score_rvol`: min(rvol / cap, 1) × 100.
        ScoreAxis::Rvol => match input.rvol {
            Some(rvol) if rvol.is_finite() && rvol > 0.0 => {
                Ok((rvol / RVOL_NORMALIZE_CAP).min(1.0) * 100.0)
            }
            _ => Err(data("완료봉 RVOL 없음(이전 20봉 거래량 기준선 부족)")),
        },
        // `_tag_ordinal(FAIL, NEAR, PASS)` → ordinal_score(idx, 3).
        ScoreAxis::TrendTemplate => match input.trend_template {
            Some(grade) => Ok(f64::from(grade.ordinal()) / 2.0 * 100.0),
            None => Err(data("추세 템플릿 판정 불가(완료 일봉 252 미만·퇴화)")),
        },
        // `_score_leadership`: available mean of momentum_affine over the
        // three ratings; only `rs_rating` has a producer.
        ScoreAxis::Leadership => match input.rs_rating {
            Some(rating) if (1..=99).contains(&rating) => {
                Ok((f64::from(rating) - 1.0) / 98.0 * 100.0)
            }
            _ => Err(data("RS rating 없음(풀 밖·이력 부족·횡단면 없음)")),
        },
        ScoreAxis::OverheadRoom => Err(producer("매물대(overhead_supply) 생산자가 러너에 없음")),
        ScoreAxis::SectorRs => Err(producer(
            "SECTOR_RS.MAP 이 러너에 게시되지 않음(섹터 RS 생산자는 데스크 아틀라스에만)",
        )),
    }
}

/// `score_playbook(S04.score_axes, …)` (module doc).
pub fn score_swing_breakout(input: &ScoreInput) -> PlaybookScore {
    let mut axes = Vec::with_capacity(SWING_BREAKOUT_AXES.len());
    let (mut num, mut den) = (0.0_f64, 0.0_f64);
    for axis in SWING_BREAKOUT_AXES {
        let weight = 1.0;
        match axis_raw(axis, input) {
            Ok(raw) if raw.is_finite() => {
                let value = raw.clamp(0.0, 100.0);
                axes.push(AxisScore {
                    axis,
                    weight,
                    score: Some(round2(value)),
                    state: AxisState::Scored,
                    why: None,
                });
                num += weight * value;
                den += weight;
            }
            Ok(_) => axes.push(AxisScore {
                axis,
                weight,
                score: None,
                state: AxisState::AbsentData,
                why: Some("값이 유한하지 않음"),
            }),
            Err((state, why)) => axes.push(AxisScore {
                axis,
                weight,
                score: None,
                state,
                why: Some(why),
            }),
        }
    }
    let scored = axes
        .iter()
        .filter(|axis| axis.state == AxisState::Scored)
        .count();
    let score = (den > 0.0 && scored >= MIN_SCORED_AXES).then(|| round2(num / den));
    PlaybookScore {
        playbook: PLAYBOOK_SWING_BREAKOUT,
        score,
        axes,
    }
}

// ── the screen and the grade ────────────────────────────────────────────────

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
    /// liquid pool or short of 252 bars): by the legacy definition it is no
    /// leader.
    Unrated { pool: usize },
    /// The cross-section could not rank.
    NoMap { miss: RsMapMiss },
    /// This market has no RS layer (the legacy US has none).
    NotProduced,
}

impl RsReading {
    fn rating(&self) -> Option<&RsRating> {
        match self {
            RsReading::Rated { rating, .. } => Some(rating),
            _ => None,
        }
    }

    /// `RS_LEADER` as a decided tag: `None` without a cross-section.
    fn leader(&self) -> Option<bool> {
        match self {
            RsReading::Rated { rating, .. } => Some(rating.is_leader),
            RsReading::Unrated { .. } => Some(false),
            RsReading::NoMap { .. } | RsReading::NotProduced => None,
        }
    }
}

/// One instrument's daily screen at one completed session.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ScreenFacts {
    /// The as-of daily bar (`Bar::ts_ns`, the session's label).
    pub as_of_bar_ns: i64,
    /// Its close, in price units.
    pub close: f64,
    pub atr: Option<f64>,
    pub rvol: Option<f64>,
    pub trend_template: Option<TrendTemplate>,
    pub trend_state: Option<TrendState>,
    pub momentum_52w: Option<bool>,
    pub rs: RsReading,
    /// Whether this market has the legacy screener layer (KR only).
    pub screener_layer: bool,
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
        if let Some(fired) = self.momentum_52w {
            book.decide(tags::MOMENTUM_52W, fired);
        }
        if let Some(leader) = self.rs.leader() {
            book.decide(TAG_RS_LEADER, leader);
        }
        book
    }
}

/// An axis the grade could not measure, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MissingAxis {
    pub axis: GradeAxis,
    pub why: &'static str,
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
    /// Not A, and the missing axes could still lift it to A.
    pub a_reachable: bool,
    pub playbook: PlaybookScore,
    pub screen: ScreenFacts,
    pub screeners: Vec<ScreenerReading>,
    /// The decided §3-2 grade, when published.
    pub hidden_gem_grade: Option<&'static str>,
    /// `HIDDEN_GEM` and the matched starter screeners.
    pub source_tags: Vec<String>,
    /// §5-2 source: any source holds / every source decided against / neither.
    pub source_eligible: Option<bool>,
}

impl CandidateGradeReport {
    /// The grade the §5-2 starter reads: A; B or C when the missing axes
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

const WHY_SCREENER: &str = "검색식 13종 중 SEPA_STAGE2·MEGA_MULTIDAY·SWING_QUALITY 만 판정 가능하고 일치 없음 — 나머지 10종 생산자 없음";
const WHY_SCREENER_LAYER: &str = "이 시장에는 검색식 층이 없음(레거시 US 와 같음)";
const WHY_TYPES: &str = "후보 유형 분류기(candidate_types) 생산자가 러너에 없음";
const WHY_SUPPORT: &str = "지지 confluence(전 디텍터 지지 좌표 군집) 생산자가 러너에 없음";
const WHY_LEADER_NOT_RS: &str =
    "RS 리더 아님 — 다른 리더 태그(COUNTER_TREND_LEADER, 잔차 모멘텀) 생산자가 러너에 없음";
const WHY_LEADER_UNRATED: &str = "RS rating 없음 — 리더십을 잴 횡단면 rating 이 없음";
const WHY_PLAYBOOK: &str = "플레이북 점수 없음 — 채점된 축이 3 개 미만";

/// Grades one S04 candidate: its instrument's `screen`, the scenario's
/// `trigger` (price units) and the instrument's decided §3-2 grade.
pub fn grade_candidate(
    screen: &ScreenFacts,
    trigger: Option<f64>,
    hidden_gem: Option<accumulate::Grade>,
) -> CandidateGradeReport {
    let playbook = score_swing_breakout(&ScoreInput {
        price: Some(screen.close),
        atr: screen.atr,
        trigger,
        rvol: screen.rvol,
        trend_template: screen.trend_template.map(|t| t.grade),
        momentum_52w: screen.momentum_52w,
        rs_rating: screen.rs.rating().map(|r| r.rating),
    });

    let book = screen.tags();
    let screeners: Vec<ScreenerReading> = STARTER_SCREENERS
        .iter()
        .map(|spec| {
            if screen.screener_layer {
                let verdict = evaluate(spec, &book);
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

    // The kernel's inputs (module doc table).
    let leader = screen.rs.rating().is_some_and(|r| r.is_leader);
    let mut votes: Vec<String> = matched.clone();
    if leader {
        votes.push(TAG_RS_LEADER.to_owned());
    }
    let vocabulary: Vec<String> = SCREENER_TAGS.iter().map(|t| (*t).to_owned()).collect();
    let leader_tags = vec![TAG_RS_LEADER.to_owned()];
    let cuts = GradeCuts::default_prior();
    let kernel: CandidateGrade = compute_candidate_grade(
        &GradeInputs {
            votes: &votes,
            candidate_types: &[],
            support_zone_count: None,
            leadership_measured: leader,
            screener_tags: (!matched.is_empty()).then_some(vocabulary.as_slice()),
            leader_tags: &leader_tags,
            playbook_score: playbook.score,
        },
        &cuts,
    );
    let axes_missing: Vec<MissingAxis> = [
        GradeAxis::ScreenerHit,
        GradeAxis::CandidateTypes,
        GradeAxis::SupportConfluence,
        GradeAxis::Leadership,
        GradeAxis::PlaybookScore,
    ]
    .into_iter()
    .filter(|axis| !kernel.axes_hit.contains(axis))
    .filter_map(|axis| {
        let why = match axis {
            GradeAxis::ScreenerHit if screen.screener_layer => WHY_SCREENER,
            GradeAxis::ScreenerHit => WHY_SCREENER_LAYER,
            // Empty types reach the kernel as a miss; with no classifier it
            // is missing, and since neither is a hit the grade is the same.
            GradeAxis::CandidateTypes => WHY_TYPES,
            GradeAxis::SupportConfluence => WHY_SUPPORT,
            GradeAxis::Leadership if screen.rs.rating().is_some() => WHY_LEADER_NOT_RS,
            GradeAxis::Leadership => WHY_LEADER_UNRATED,
            GradeAxis::PlaybookScore if playbook.score.is_none() => WHY_PLAYBOOK,
            // A measured playbook score under the cut is a miss.
            GradeAxis::PlaybookScore => return None,
        };
        Some(MissingAxis { axis, why })
    })
    .collect();
    let a_reachable =
        kernel.grade != Grade::A && kernel.axes_hit.len() + axes_missing.len() >= cuts.a_cut();

    let hidden_gem_a = hidden_gem.map(|grade| grade == accumulate::Grade::A);
    let mut source_tags = Vec::new();
    if hidden_gem_a == Some(true) {
        source_tags.push("HIDDEN_GEM".to_owned());
    }
    source_tags.extend(matched);
    let screeners_against = screen.screener_layer
        && screeners
            .iter()
            .all(|r| r.verdict.as_ref().and_then(ScreenerVerdict::decided) == Some(false));
    let source_eligible = if !source_tags.is_empty() {
        Some(true)
    } else if hidden_gem_a == Some(false) && screeners_against {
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
        screen: screen.clone(),
        screeners,
        hidden_gem_grade: hidden_gem.map(accumulate::Grade::code),
        source_tags,
        source_eligible,
    }
}
