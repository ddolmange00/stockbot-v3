//! Five-axis confluence grade (A/B/C) for a scan candidate — the KR/US kernel.
//!
//! Port of `stockbot/shared/quant/candidate_grade.py`. The reasoning it carries
//! — why the market vocabulary is injected rather than held here, why the cut is
//! an absolute hit count instead of a coverage-normalized one, and why a
//! *missing* axis is not a zero axis — lives in that docstring. Two rules matter
//! for anyone reading a grade:
//!
//! * the grade is **weight 0**: it never enters ranking, sizing or an entry
//!   gate. Display and forward measurement only;
//! * an axis that could not be measured lands in `axes_missing` and leaves the
//!   hit count, because demoting "not measured" to "0 points" quietly pushes
//!   data-poor names to C and turns a measurement failure into a quality claim.
//!
//! **The env read is gone.** Python resolves the cutoffs from
//! `CANDIDATE_GRADE_*` environment variables at call time, which makes the same
//! arguments produce different grades in different processes. A kernel may not
//! read the environment (`plan/impl/IMP-CODE-RULES.md` §12), so the three cuts
//! arrive as [`GradeCuts`] and [`GradeCuts::default_prior`] holds exactly the
//! Python defaults. The fail-loud validation Python performed while parsing
//! those variables moved to [`GradeCuts::new`]; resolving a value from the
//! environment is the caller's job, at the process edge.
//!
//! The cuts that decided a grade travel with it in
//! [`GradeMeasurementContract::rule_version`], so a settlement pass can never
//! mix observations made under different rules.

use std::collections::BTreeSet;

use crate::error::KernelError;

/// Minimum number of classified setup types for the `CANDIDATE_TYPES` axis.
pub const GRADE_TYPES_MIN: usize = 3;
/// Minimum number of support confluence zones for the `SUPPORT_CONFLUENCE` axis.
pub const GRADE_SUPPORT_ZONE_MIN: i64 = 2;
/// Prior cut for the playbook-score axis: 50.0 = the B cut's 2-of-4 ratio.
pub const GRADE_PLAYBOOK_SCORE_MIN: f64 = 50.0;

/// One of the five confluence axes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum GradeAxis {
    /// At least one named screener matched.
    #[serde(rename = "SCREENER_HIT")]
    ScreenerHit,
    /// Several setup types classified at once (overlapping setups).
    #[serde(rename = "CANDIDATE_TYPES")]
    CandidateTypes,
    /// Support confluence zones clustered.
    #[serde(rename = "SUPPORT_CONFLUENCE")]
    SupportConfluence,
    /// Cross-sectional relative-strength / counter-trend leadership.
    #[serde(rename = "LEADERSHIP")]
    Leadership,
    /// Per-playbook score at or above the cut.
    #[serde(rename = "PLAYBOOK_SCORE")]
    PlaybookScore,
}

impl GradeAxis {
    /// Stable contract string, identical to the Python constant.
    pub const fn code(self) -> &'static str {
        match self {
            GradeAxis::ScreenerHit => "SCREENER_HIT",
            GradeAxis::CandidateTypes => "CANDIDATE_TYPES",
            GradeAxis::SupportConfluence => "SUPPORT_CONFLUENCE",
            GradeAxis::Leadership => "LEADERSHIP",
            GradeAxis::PlaybookScore => "PLAYBOOK_SCORE",
        }
    }
}

/// The axis set, in evaluation order. Its length is stamped into the rule
/// version, so adding an axis changes every grade's provenance string.
pub const GRADE_AXES: [GradeAxis; 5] = [
    GradeAxis::ScreenerHit,
    GradeAxis::CandidateTypes,
    GradeAxis::SupportConfluence,
    GradeAxis::Leadership,
    GradeAxis::PlaybookScore,
];

/// Confluence grade. Absolute hit counts, never coverage-normalized.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Grade {
    /// Hit count at or above the A cut.
    #[serde(rename = "A")]
    A,
    /// Hit count at or above the B cut.
    #[serde(rename = "B")]
    B,
    /// Everything else.
    #[serde(rename = "C")]
    C,
}

impl Grade {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            Grade::A => "A",
            Grade::B => "B",
            Grade::C => "C",
        }
    }
}

/// What the grade rests on. One variant today, matching Python's `GRADE_BASES`:
/// the cuts are priors whose forward edge has not been measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum GradeBasis {
    /// Prior cuts, forward edge unmeasured.
    #[serde(rename = "UNMEASURED_PRIOR")]
    UnmeasuredPrior,
}

impl GradeBasis {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            GradeBasis::UnmeasuredPrior => "UNMEASURED_PRIOR",
        }
    }
}

/// The three cuts a grade is decided by.
///
/// `b_cut` is clamped to `a_cut` at construction: a B cut above the A cut would
/// invert the grades, so the inversion is blocked structurally rather than
/// checked at every use site (Python clamps the same way, inside
/// `grade_cutoffs`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradeCuts {
    a_cut: usize,
    b_cut: usize,
    playbook_cut: f64,
}

impl GradeCuts {
    /// Builds a cut set, refusing a zero axis cut or a playbook cut outside
    /// `0..=100`, and clamping `b_cut` to `a_cut`.
    ///
    /// # Errors
    ///
    /// [`KernelError::InvalidParameter`] for a zero cut or an out-of-range
    /// score; [`KernelError::NonFinite`] for a NaN/inf score.
    pub fn new(a_cut: usize, b_cut: usize, playbook_cut: f64) -> Result<GradeCuts, KernelError> {
        for (name, cut) in [("a_cut", a_cut), ("b_cut", b_cut)] {
            if cut == 0 {
                return Err(KernelError::InvalidParameter {
                    name,
                    reason: "must be a positive axis count".to_string(),
                });
            }
        }
        if !playbook_cut.is_finite() {
            return Err(KernelError::NonFinite("playbook_cut"));
        }
        if !(0.0..=100.0).contains(&playbook_cut) {
            return Err(KernelError::InvalidParameter {
                name: "playbook_cut",
                reason: format!("must be a 0~100 score, got {playbook_cut}"),
            });
        }
        Ok(GradeCuts {
            a_cut,
            b_cut: b_cut.min(a_cut),
            playbook_cut,
        })
    }

    /// Python's priors: A at 3 axes, B at 2, playbook score at 50.0.
    pub const fn default_prior() -> GradeCuts {
        GradeCuts {
            a_cut: 3,
            b_cut: 2,
            playbook_cut: GRADE_PLAYBOOK_SCORE_MIN,
        }
    }

    /// Hit count at or above which the grade is A.
    pub const fn a_cut(&self) -> usize {
        self.a_cut
    }
    /// Hit count at or above which the grade is B (never above [`GradeCuts::a_cut`]).
    pub const fn b_cut(&self) -> usize {
        self.b_cut
    }
    /// Playbook score at or above which that axis counts as a hit.
    pub const fn playbook_cut(&self) -> f64 {
        self.playbook_cut
    }
}

/// The pre-registered settlement contract frozen next to every grade.
///
/// It is fixed before the results are seen: rank-IC (Spearman) between grades
/// over a 21-trading-day `NEXT_OPEN_TO_CLOSE` horizon, twelve independent
/// monthly observations, and no verdict in either direction until the mean IC
/// reaches `|t| >= 2`. Shipping it inside the candidate file is what stops a
/// later pass from switching metrics after the fact.
#[derive(Clone, Debug, PartialEq)]
pub struct GradeMeasurementContract {
    /// Settlement statistic.
    pub metric: &'static str,
    /// Forward horizon in trading days.
    pub horizon_days: u32,
    /// Return basis the horizon is measured on.
    pub basis: &'static str,
    /// Unit of an independent observation.
    pub observation_unit: &'static str,
    /// Observations required before any verdict.
    pub min_observations: u32,
    /// `|t|` the mean IC must reach.
    pub min_abs_t: f64,
    /// Identifier of the rule (axis set + cuts) that produced the grade.
    pub rule_version: String,
}

impl GradeMeasurementContract {
    /// The frozen contract, stamped with the rule version that decided a grade.
    pub fn with_rule_version(rule_version: String) -> GradeMeasurementContract {
        GradeMeasurementContract {
            metric: "rank_ic_spearman",
            horizon_days: 21,
            basis: "NEXT_OPEN_TO_CLOSE",
            observation_unit: "MONTH",
            min_observations: 12,
            min_abs_t: 2.0,
            rule_version,
        }
    }
}

/// A candidate's grade, its axis coverage and the contract it will be settled
/// under. Trade-inert.
#[derive(Clone, Debug, PartialEq)]
pub struct CandidateGrade {
    /// A, B or C.
    pub grade: Grade,
    /// Axes that hit, in evaluation order.
    pub axes_hit: Vec<GradeAxis>,
    /// Axes that could not be measured — not zero-scoring axes.
    pub axes_missing: Vec<GradeAxis>,
    /// What the cuts rest on.
    pub basis: GradeBasis,
    /// The frozen settlement contract.
    pub measurement_contract: GradeMeasurementContract,
}

/// Exactly the facts [`compute_candidate_grade`] reads.
///
/// Python takes the same seven values as arguments and pulls its output types
/// from `stockbot/shared/contracts/candidate_schema.py`; this struct is that
/// argument list, so the kernel still holds no market vocabulary of its own.
///
/// The `Option`s are the "could not be measured" cases and each is a different
/// fact from an empty slice: `screener_tags: None` means the market has no
/// screener layer at all, while `Some(&[])` means the layer exists and matched
/// nothing — a miss, not a missing axis.
#[derive(Clone, Copy, Debug)]
pub struct GradeInputs<'a> {
    /// Engine/screener tags actually carried by this candidate.
    pub votes: &'a [String],
    /// Classified setup types; only the count is read.
    pub candidate_types: &'a [String],
    /// Support confluence zones, or `None` when zones were not produced.
    pub support_zone_count: Option<i64>,
    /// Whether a cross-sectional rating existed on this pass at all.
    pub leadership_measured: bool,
    /// This market's screener vocabulary, or `None` when it has no such layer.
    pub screener_tags: Option<&'a [String]>,
    /// This market's leader-tag vocabulary.
    pub leader_tags: &'a [String],
    /// Playbook score, or `None` when no playbook was scoreable.
    pub playbook_score: Option<f64>,
}

/// Five-axis confluence grade. Deterministic and side-effect free.
///
/// A non-finite `playbook_score` counts as *not measured*, exactly as in
/// Python: it lands in `axes_missing` rather than raising, because a broken
/// score is a measurement failure and not a candidate defect.
pub fn compute_candidate_grade(inputs: &GradeInputs, cuts: &GradeCuts) -> CandidateGrade {
    let vote_set: BTreeSet<&str> = inputs.votes.iter().map(String::as_str).collect();
    let mut hit: Vec<GradeAxis> = Vec::with_capacity(GRADE_AXES.len());
    let mut missing: Vec<GradeAxis> = Vec::with_capacity(GRADE_AXES.len());

    match inputs.screener_tags {
        None => missing.push(GradeAxis::ScreenerHit),
        Some(tags) if tags.iter().any(|tag| vote_set.contains(tag.as_str())) => {
            hit.push(GradeAxis::ScreenerHit);
        }
        Some(_) => {}
    }
    if inputs.candidate_types.len() >= GRADE_TYPES_MIN {
        hit.push(GradeAxis::CandidateTypes);
    }
    match inputs.support_zone_count {
        None => missing.push(GradeAxis::SupportConfluence),
        Some(count) if count >= GRADE_SUPPORT_ZONE_MIN => hit.push(GradeAxis::SupportConfluence),
        Some(_) => {}
    }
    if inputs.leadership_measured {
        if inputs
            .leader_tags
            .iter()
            .any(|tag| vote_set.contains(tag.as_str()))
        {
            hit.push(GradeAxis::Leadership);
        }
    } else {
        missing.push(GradeAxis::Leadership); // no cross-sectional rating = unmeasurable
    }
    match inputs.playbook_score {
        Some(score) if score.is_finite() => {
            if score >= cuts.playbook_cut {
                hit.push(GradeAxis::PlaybookScore);
            }
        }
        _ => missing.push(GradeAxis::PlaybookScore),
    }

    let n = hit.len();
    let grade = if n >= cuts.a_cut {
        Grade::A
    } else if n >= cuts.b_cut {
        Grade::B
    } else {
        Grade::C
    };
    CandidateGrade {
        grade,
        axes_hit: hit,
        axes_missing: missing,
        basis: GradeBasis::UnmeasuredPrior,
        // The cuts that actually decided this grade are frozen into the
        // contract: settling old candidate files under a newer rule would mix
        // two rules into one rank-IC sample.
        measurement_contract: GradeMeasurementContract::with_rule_version(grade_rule_version(cuts)),
    }
}

/// Identifier of the rule (axis set + cuts) a grade was decided by — the key a
/// settlement pass uses to keep two rules out of one sample.
///
/// Byte-identical to Python's `grade_rule_version`, down to the `%g` rendering
/// of the playbook cut: `axes5:a3:b2:pb50`. The `b_cut` it prints is the clamped
/// one, as in Python, where the caller has already been through `grade_cutoffs`.
pub fn grade_rule_version(cuts: &GradeCuts) -> String {
    let axes = GRADE_AXES.len();
    let a = cuts.a_cut;
    let b = cuts.b_cut;
    let playbook = format_significant(cuts.playbook_cut, 6);
    format!("axes{axes}:a{a}:b{b}:pb{playbook}")
}

// --- C `%g` formatting -----------------------------------------------------
//
// Rust has no `{:g}`, and the rule version and the reap details are strings
// other systems compare byte for byte. One implementation serves both; it lives
// here because the rule version is the contract that forces it.

/// Formats `value` the way C's `%g` (and Python's `format(v, 'g')`) does with
/// `precision` significant digits: fixed notation while the decimal exponent is
/// in `-4..precision`, scientific with a two-digit exponent outside it, and
/// trailing zeros (and a bare trailing point) trimmed either way.
pub(crate) fn format_significant(value: f64, precision: usize) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    if value.is_infinite() {
        return if value < 0.0 { "-inf" } else { "inf" }.to_string();
    }
    if value == 0.0 {
        return if value.is_sign_negative() { "-0" } else { "0" }.to_string();
    }
    // Above 17 significant digits an `f64` has nothing left to say, and the
    // clamp is what makes the `i32`/`usize` arithmetic below provably in range.
    let precision = precision.clamp(1, 17);
    // `{:.*e}` rounds to `precision` significant digits and reports the exponent
    // of the *rounded* value, which is what `%g` branches on.
    let scientific = format!("{:.*e}", precision - 1, value);
    let Some((mantissa, exponent)) = split_scientific(&scientific) else {
        return scientific;
    };
    let precision_exp = precision as i32; // 1..=17
    if (-4..precision_exp).contains(&exponent) {
        // `exponent < precision_exp`, so the digit count cannot go negative.
        let decimals = (precision_exp - 1 - exponent) as usize;
        return trim_trailing_zeros(&format!("{value:.decimals$}"));
    }
    let sign = if exponent < 0 { '-' } else { '+' };
    let mantissa = trim_trailing_zeros(mantissa);
    format!("{mantissa}e{sign}{:02}", exponent.unsigned_abs())
}

/// Splits a `{:e}`/`{:.*e}` rendering into its mantissa and decimal exponent.
///
/// `None` is unreachable for `f64` — `LowerExp` always emits `…e<int>` — and the
/// callers answer it by returning that same scientific spelling, so no branch
/// ever invents a number.
pub(crate) fn split_scientific(text: &str) -> Option<(&str, i32)> {
    let (mantissa, exponent) = text.split_once('e')?;
    Some((mantissa, exponent.parse::<i32>().ok()?))
}

/// Drops trailing fractional zeros, and the decimal point if nothing follows it.
/// An integer rendering (no point) is left alone.
fn trim_trailing_zeros(text: &str) -> String {
    if !text.contains('.') {
        return text.to_string();
    }
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}
