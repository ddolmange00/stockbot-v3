//! Statistical uncertainty of a closed-trade cohort (`plan/impl/IMP-70-VALIDATION.md`
//! §14, `STRATEGY.md` §11).
//!
//! §14 is a list of things that must be read *together*:
//!
//! ```text
//! raw n뿐 아니라:
//! - effective n
//! - overlapping holding
//! - same-symbol repeats
//! - sector clustering
//! - top trade share
//! - CI
//! - DSR
//! - PBO
//! 를 같이 본다.
//! ```
//!
//! So this module produces one [`UncertaintyReport`] carrying every entry of
//! that list, and no API that hands out a single number on its own. A promotion
//! reading `raw_n = 120` without [`ClusterProfile::max_concurrency`] is exactly
//! the reading §14 was written to stop.
//!
//! `IN-0088` adds four more entries to that same "read together" list and one
//! piece of provenance:
//!
//! ```text
//! headline 평균보다 median, p10/p90, CI, tail loss를 함께 표시.
//! uncertainty 계산 method/version을 evidence에 기록.
//! ```
//!
//! [`UncertaintyReport::median_r`], [`UncertaintyReport::p10_r`],
//! [`UncertaintyReport::p90_r`] and [`UncertaintyReport::tail_loss`] are those
//! four, and every report carries [`UNCERTAINTY_METHOD_VERSION`] — the identity
//! of the rules below — so a bundle assembled under one rule set can never be
//! read as though it had been produced under another. `STRATEGY.md` §11's
//! *중앙값·p10/p90 병기, 평균 헤드라인 금지* is why the distribution summary
//! travels inside the report rather than beside it: a caller holding the mean
//! is holding the four numbers §11 forbids it to be read without.
//!
//! # What is measured and what is an input
//!
//! Everything except PBO is computed here from the trades. PBO is **not**:
//! combinatorially-symmetric cross-validation needs the whole configuration
//! family and the back-test harness that ran it, which is not in this crate and
//! could not be reconstructed from closed trades. [`Pbo`] therefore validates
//! the range §11 gates on and carries the value; it does not invent it.
//!
//! # Determinism
//!
//! `f64` addition is not associative, so "order-independent" has to be built,
//! not assumed. Every sum below runs over the samples in one canonical order —
//! `(closed_at_ns, instrument_id, sector_id, open_ns, close_ns, r_multiple)`,
//! with [`f64::total_cmp`] on the last — and every per-group aggregation walks a
//! [`BTreeMap`], so two callers holding the same trades in different orders get
//! bit-identical reports.
//!
//! # Floats
//!
//! `IMP-CODE-RULES` §3 permits `f64` for statistics and forbids it for money and
//! quantity. Nothing here is money: an R-multiple is a ratio, a share is a
//! ratio, and a probability is a probability. NaN and infinity are refused at
//! [`TradeSample`], [`Pbo`] and [`DsrInput`] construction, so no NaN can reach a
//! comparison and silently answer `false` to every gate.
//!
//! Purity matches the rest of the crate: no clock, no I/O. Every instant is an
//! `_ns` argument.

use std::collections::BTreeMap;

use stock_domain::instrument::InstrumentId;

use crate::error::TrialError;

// ── constants ────────────────────────────────────────────────────────────────

/// Shrinkage constant `k` (`STRATEGY.md` §11 *shrinkage k=10*).
///
/// §11 fixes `k = 10` for cohort shrinkage. The effective-sample-size rule
/// documented on [`ClusterProfile`] reuses the same constant for its two
/// clustering stages rather than introducing a second tuning number, so there is
/// one `k` in the strategy contract and one in the code. The *reuse* is a
/// choice, not a measurement — see the `[U]` note there.
pub const SHRINKAGE_K: f64 = 10.0;

/// Two-sided 95 % normal quantile, `Φ⁻¹(0.975)`.
///
/// Pinned as a named constant so the confidence interval does not silently
/// change if [`standard_normal_quantile`] is ever re-implemented; a golden
/// asserts the two agree.
pub const CI_Z_95: f64 = 1.959_963_984_540_054;

/// Euler–Mascheroni constant γ, as it appears in the Bailey–López de Prado
/// expected-maximum-Sharpe expression.
pub const EULER_MASCHERONI: f64 = 0.577_215_664_901_532_9;

/// Identity of the calculation rules every [`UncertaintyReport`] in this crate
/// was produced under (`IN-0088`: *uncertainty 계산 method/version을 evidence에
/// 기록*).
///
/// # What the version covers
///
/// The string names the whole rule set a report's numbers depend on, not one
/// formula:
///
/// - the three-stage effective-sample rule and its [`SHRINKAGE_K`]
///   ([`ClusterProfile`]),
/// - the confidence interval's `Φ⁻¹(0.975)·s/√effective_n` half-width,
/// - the quantile rule behind [`UncertaintyReport::median_r`],
///   [`UncertaintyReport::p10_r`] and [`UncertaintyReport::p90_r`],
/// - the lower-decile mean behind [`UncertaintyReport::tail_loss`],
/// - the moment estimators and the Deflated Sharpe expression
///   [`UncertaintyReport::compute`] documents.
///
/// # When it is bumped
///
/// Changing any of those — including replacing the `[U]` effective-n prior on
/// [`ClusterProfile`] with a measured rule — bumps the string to
/// `uncertainty.v2`. A document carrying any other value is **refused** by
/// [`UncertaintyReport::try_from`] rather than re-interpreted: the numbers in a
/// promotion bundle are only comparable to another bundle's if the same rules
/// produced both, and §11's Tier 2 gate compares a `ci_low` against zero without
/// being able to ask which rule computed it.
pub const UNCERTAINTY_METHOD_VERSION: &str = "uncertainty.v1";

/// The rule set an [`UncertaintyReport`] was produced under — a type with
/// exactly one value, [`UNCERTAINTY_METHOD_VERSION`].
///
/// A unit type rather than a string field, for two reasons. A report this build
/// produced can only have been produced by this build's rules, so the legal
/// value is one and the type says so; and [`UncertaintyReport`] is `Copy`,
/// which an owned `String` would end and a `&'static str` would make
/// deserialisable only from `'static` input. The wire shape still carries the
/// version as an owned string — that is where another rule set's document
/// arrives, and [`MethodVersion::parse`] is what refuses it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MethodVersion;

impl MethodVersion {
    /// The contract string, [`UNCERTAINTY_METHOD_VERSION`].
    pub const fn code(self) -> &'static str {
        UNCERTAINTY_METHOD_VERSION
    }

    /// Accepts the one version this build computes, and refuses every other.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] naming `uncertainty_report.method_version`
    /// and the value that arrived.
    pub fn parse(value: &str) -> Result<MethodVersion, TrialError> {
        if value != UNCERTAINTY_METHOD_VERSION {
            return Err(TrialError::invalid(
                "uncertainty_report.method_version",
                &format!("must be {UNCERTAINTY_METHOD_VERSION}, not {value}"),
            ));
        }
        Ok(MethodVersion)
    }
}

impl serde::Serialize for MethodVersion {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(UNCERTAINTY_METHOD_VERSION)
    }
}

impl core::fmt::Display for MethodVersion {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(UNCERTAINTY_METHOD_VERSION)
    }
}

// ── identifiers ──────────────────────────────────────────────────────────────

/// The sector a trade's instrument was classified into at the time of the trade
/// (`IMP-70` §14 *sector clustering*).
///
/// A validated string rather than an enum: §14 fixes no sector taxonomy, and
/// hard-coding one here would force every market's classification into a list
/// written before the classifications existed. Blank is refused — an unlabelled
/// sector would make every unlabelled trade one cluster, which is the opposite
/// of what the axis measures.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct SectorId(String);

impl SectorId {
    /// Rejects a blank `sector_id`.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] for an empty or whitespace-only value.
    pub fn new(value: impl Into<String>) -> Result<SectorId, TrialError> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(TrialError::invalid(
                "trade_sample.sector_id",
                "must not be blank",
            ));
        }
        Ok(SectorId(value))
    }

    /// The validated value.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for SectorId {
    type Error = TrialError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        SectorId::new(value)
    }
}

impl<'de> serde::Deserialize<'de> for SectorId {
    fn deserialize<D>(deserializer: D) -> Result<SectorId, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        SectorId::new(raw).map_err(serde::de::Error::custom)
    }
}

impl core::fmt::Display for SectorId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

// ── trade sample ─────────────────────────────────────────────────────────────

/// Named, unvalidated inputs for a [`TradeSample`] — and its wire shape.
///
/// A struct literal rather than a six-argument constructor, for the reason
/// [`crate::availability::RowAvailabilityDraft`] gives: three of the six fields
/// are `i64` nanosecond instants, and positional construction is exactly the
/// shape where `open_ns` lands in `close_ns` and the sample still looks well
/// formed.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TradeSampleDraft {
    /// When the trade was booked closed, epoch nanoseconds.
    pub closed_at_ns: i64,
    /// The instrument traded.
    pub instrument_id: InstrumentId,
    /// The sector it was classified into.
    pub sector_id: SectorId,
    /// Realised result in R multiples, net.
    pub r_multiple: f64,
    /// Start of the holding period, epoch nanoseconds.
    pub open_ns: i64,
    /// End of the holding period, epoch nanoseconds.
    pub close_ns: i64,
}

/// One closed trade, as §14 needs to read it.
///
/// Fields are private and [`TradeSample::try_from`] is the only way to build one
/// — including from serde. Three invariants:
///
/// 1. `r_multiple` is finite. A NaN compares `false` against every threshold, so
///    a cohort carrying one would pass a gate by being unmeasurable.
/// 2. `close_ns >= open_ns` — a holding period that runs backwards names no
///    holding at all, and the overlap count is a statement about that interval.
/// 3. `closed_at_ns >= close_ns` — the ledger cannot have booked the trade
///    closed before its holding period ended.
///
/// The holding period is half-open `[open_ns, close_ns)`, the same convention
/// [`crate::trial::TimeRange`] uses.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "TradeSampleDraft")]
pub struct TradeSample {
    closed_at_ns: i64,
    instrument_id: InstrumentId,
    sector_id: SectorId,
    r_multiple: f64,
    open_ns: i64,
    close_ns: i64,
}

impl TryFrom<TradeSampleDraft> for TradeSample {
    type Error = TrialError;

    /// # Errors
    ///
    /// [`TrialError::InvalidField`] for a non-finite `r_multiple`, a holding
    /// period that runs backwards, or a close stamp that precedes it.
    fn try_from(draft: TradeSampleDraft) -> Result<Self, Self::Error> {
        if !draft.r_multiple.is_finite() {
            return Err(TrialError::invalid(
                "trade_sample.r_multiple",
                "must be finite: NaN and infinity are not results",
            ));
        }
        if draft.close_ns < draft.open_ns {
            return Err(TrialError::invalid(
                "trade_sample.close_ns",
                "must not precede open_ns",
            ));
        }
        if draft.closed_at_ns < draft.close_ns {
            return Err(TrialError::invalid(
                "trade_sample.closed_at_ns",
                "must not precede close_ns",
            ));
        }
        Ok(TradeSample {
            closed_at_ns: draft.closed_at_ns,
            instrument_id: draft.instrument_id,
            sector_id: draft.sector_id,
            r_multiple: draft.r_multiple,
            open_ns: draft.open_ns,
            close_ns: draft.close_ns,
        })
    }
}

impl TradeSample {
    /// When the trade was booked closed, epoch nanoseconds.
    ///
    /// Read for one purpose: it is the primary key of the canonical order every
    /// sum in this module runs in, which is what makes the report independent of
    /// the order the caller assembled the trades in.
    pub const fn closed_at_ns(&self) -> i64 {
        self.closed_at_ns
    }

    /// The instrument traded (§14 *same-symbol repeats*).
    pub const fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// The sector it was classified into (§14 *sector clustering*).
    pub const fn sector_id(&self) -> &SectorId {
        &self.sector_id
    }

    /// Realised result in R multiples, net.
    pub const fn r_multiple(&self) -> f64 {
        self.r_multiple
    }

    /// Start of the holding period, epoch nanoseconds.
    pub const fn open_ns(&self) -> i64 {
        self.open_ns
    }

    /// End of the holding period, epoch nanoseconds.
    pub const fn close_ns(&self) -> i64 {
        self.close_ns
    }

    /// Whether the two holding periods were open at the same time
    /// (§14 *overlapping holding*).
    ///
    /// Half-open `[open, close)`: two trades that merely touch — one closing at
    /// the instant the other opens — were never concurrent, and a zero-length
    /// holding overlaps nothing, not even itself.
    pub const fn overlaps(&self, other: &TradeSample) -> bool {
        self.open_ns < other.close_ns && other.open_ns < self.close_ns
    }

    /// Total order used to canonicalise a cohort before summing.
    fn canonical_cmp(&self, other: &TradeSample) -> core::cmp::Ordering {
        self.closed_at_ns
            .cmp(&other.closed_at_ns)
            .then_with(|| {
                self.instrument_id
                    .as_str()
                    .cmp(other.instrument_id.as_str())
            })
            .then_with(|| self.sector_id.as_str().cmp(other.sector_id.as_str()))
            .then_with(|| self.open_ns.cmp(&other.open_ns))
            .then_with(|| self.close_ns.cmp(&other.close_ns))
            .then_with(|| self.r_multiple.total_cmp(&other.r_multiple))
    }
}

// ── normal distribution ──────────────────────────────────────────────────────

/// The error function, by its confluent (all-positive-terms) series.
///
/// `erf(x) = (2/√π)·x·e^{-x²}·Σₙ (2x²)ⁿ / (2n+1)!!`
///
/// The alternating Taylor series cancels catastrophically past `|x| ≈ 2`; this
/// form does not, because every term is positive. Beyond `|x| = 6` the
/// complement is below `2.2e-17` and `1.0` is the correctly rounded answer.
///
/// No table of fitted constants: every number in the body is a term index. That
/// matters here because a mistyped digit in a rational approximation would move
/// a promotion gate without failing to compile.
fn erf(x: f64) -> f64 {
    let magnitude = x.abs();
    if magnitude > 6.0 {
        return if x.is_sign_negative() { -1.0 } else { 1.0 };
    }
    let growth = 2.0 * x * x;
    let mut term = 1.0_f64;
    let mut sum = 1.0_f64;
    for n in 1..400_u32 {
        term *= growth / (2.0 * f64::from(n) + 1.0);
        sum += term;
        if term <= sum * f64::EPSILON {
            break;
        }
    }
    core::f64::consts::FRAC_2_SQRT_PI * x * (-x * x).exp() * sum
}

/// The standard normal CDF `Φ(z)`.
///
/// Absolute error is within `1.4e-15` over `|z| ≤ 7` (measured against the
/// platform `erf` on a 0.01 grid). Far in the lower tail the *relative* error
/// grows — `Φ(-8)` is right to about one digit — because the value is computed
/// as `(1 + erf)/2` and the addition loses the small term. Every threshold this
/// crate gates on lives near the middle of the distribution, so the absolute
/// bound is the one that matters; a caller needing tail probabilities below
/// `1e-15` needs a different routine, not this one.
pub fn standard_normal_cdf(z: f64) -> f64 {
    0.5 * (1.0 + erf(z * core::f64::consts::FRAC_1_SQRT_2))
}

/// The standard normal quantile `Φ⁻¹(p)`, by bisection on
/// [`standard_normal_cdf`].
///
/// Bisection rather than a fitted rational approximation, for the same reason
/// the error-function implementation carries no table of fitted constants: the
/// inverse is then exactly the inverse of the CDF this module actually uses, and
/// there is no second set of constants that could disagree with the first. One
/// hundred halvings of `[-40, 40]` reach the last representable step long before
/// they run out.
///
/// # Errors
///
/// [`TrialError::InvalidField`] for a non-finite `p` or one outside `(0, 1)`
/// exclusive — `Φ⁻¹(0)` and `Φ⁻¹(1)` are infinities, and returning one would put
/// an infinity into a promotion gate.
pub fn standard_normal_quantile(p: f64) -> Result<f64, TrialError> {
    if !p.is_finite() || p <= 0.0 || p >= 1.0 {
        return Err(TrialError::invalid(
            "standard_normal_quantile.p",
            "must be a finite probability strictly inside (0, 1)",
        ));
    }
    let mut low = -40.0_f64;
    let mut high = 40.0_f64;
    for _ in 0..100 {
        let mid = 0.5 * (low + high);
        if standard_normal_cdf(mid) < p {
            low = mid;
        } else {
            high = mid;
        }
    }
    Ok(0.5 * (low + high))
}

// ── PBO ──────────────────────────────────────────────────────────────────────

/// Probability of back-test overfitting (`IMP-70` §14, `STRATEGY.md` §11 *PBO
/// 보고*).
///
/// Carried, not computed. CSCV needs the whole configuration family and the
/// harness that evaluated it; deriving a number from closed trades alone would
/// be an invention wearing the name of a published statistic. What this type
/// does is the part that can be done here: refuse anything that is not a
/// probability, so a gate can never be passed by a NaN.
#[derive(Copy, Clone, Debug, PartialEq, PartialOrd, serde::Serialize)]
#[serde(transparent)]
pub struct Pbo(f64);

impl Pbo {
    /// Rejects anything outside `[0, 1]`.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] for a non-finite value or one outside
    /// `[0, 1]`.
    pub fn new(value: f64) -> Result<Pbo, TrialError> {
        if !value.is_finite() || !(0.0..=1.0).contains(&value) {
            return Err(TrialError::invalid(
                "pbo",
                "must be a finite probability in [0, 1]",
            ));
        }
        Ok(Pbo(value))
    }

    /// The validated probability.
    pub const fn value(self) -> f64 {
        self.0
    }
}

impl<'de> serde::Deserialize<'de> for Pbo {
    fn deserialize<D>(deserializer: D) -> Result<Pbo, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = f64::deserialize(deserializer)?;
        Pbo::new(raw).map_err(serde::de::Error::custom)
    }
}

// ── DSR input ────────────────────────────────────────────────────────────────

/// Untrusted on-the-wire shape of [`DsrInput`].
#[derive(Copy, Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DsrInputWire {
    /// `N` — distinct executions the family registered.
    pub trials: u32,
    /// `V[SR]` — variance of the Sharpe estimates across that family.
    pub trial_sr_variance: f64,
}

/// The two multiplicity facts the Deflated Sharpe Ratio needs from outside the
/// cohort (`STRATEGY.md` §11 *선택 전략은 DSR 로 디플레이트*, Bailey–Borwein–López
/// de Prado–Zhu 2014).
///
/// `trials` is [`crate::trial::TrialRegistry::distinct_trials`] — the `N` §11's
/// overfitting gate counts, which is the execution identity and not the row
/// count. `trial_sr_variance` is `V[SR]`, the variance of the Sharpe estimates
/// across the family that `N` counts: it cannot be recovered from the winning
/// cohort alone, because the winner's own returns say nothing about the spread
/// of the siblings it beat. Passing it in is what keeps
/// [`DsrInput::expected_max_sharpe`] the published expression rather than a
/// local approximation of it.
#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "DsrInputWire")]
pub struct DsrInput {
    trials: u32,
    trial_sr_variance: f64,
}

impl TryFrom<DsrInputWire> for DsrInput {
    type Error = TrialError;

    fn try_from(wire: DsrInputWire) -> Result<Self, Self::Error> {
        DsrInput::new(wire.trials, wire.trial_sr_variance)
    }
}

impl DsrInput {
    /// Rejects a family of zero trials or a variance that is not a variance.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] when `trials == 0` — a cohort produced by no
    /// registered execution does not exist (`STRATEGY.md` §11: *등록되지 않은
    /// 실행은 존재하지 않는 것으로 본다*) — or when `trial_sr_variance` is
    /// non-finite or negative.
    pub fn new(trials: u32, trial_sr_variance: f64) -> Result<DsrInput, TrialError> {
        if trials == 0 {
            return Err(TrialError::invalid(
                "dsr_input.trials",
                "must count at least one registered execution",
            ));
        }
        if !trial_sr_variance.is_finite() || trial_sr_variance < 0.0 {
            return Err(TrialError::invalid(
                "dsr_input.trial_sr_variance",
                "must be a finite, non-negative variance",
            ));
        }
        Ok(DsrInput {
            trials,
            trial_sr_variance,
        })
    }

    /// `N`, the number of distinct executions.
    pub const fn trials(self) -> u32 {
        self.trials
    }

    /// `V[SR]`, the cross-trial variance of the Sharpe estimates.
    pub const fn trial_sr_variance(self) -> f64 {
        self.trial_sr_variance
    }

    /// `SR₀`, the Sharpe ratio a zero-skill family of this size is expected to
    /// produce by search alone.
    ///
    /// ```text
    /// SR₀ = √V[SR] · [ (1 − γ)·Φ⁻¹(1 − 1/N) + γ·Φ⁻¹(1 − 1/(N·e)) ]
    /// ```
    ///
    /// `N = 1` returns `0`: the expression is the expected *maximum* of `N`
    /// draws from the null, and the maximum of one draw from a zero-mean null is
    /// zero. It is not a limit of the formula — `Φ⁻¹(1 − 1/1) = Φ⁻¹(0)` is `−∞`
    /// — which is why the case is written out rather than left to the general
    /// branch.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] if either quantile argument leaves `(0, 1)`,
    /// which `N ≥ 2` cannot cause but a future caller's arithmetic could.
    pub fn expected_max_sharpe(self) -> Result<f64, TrialError> {
        if self.trials <= 1 {
            return Ok(0.0);
        }
        let n = f64::from(self.trials);
        let upper = standard_normal_quantile(1.0 - 1.0 / n)?;
        let euler = standard_normal_quantile(1.0 - 1.0 / (n * core::f64::consts::E))?;
        Ok(self.trial_sr_variance.sqrt()
            * ((1.0 - EULER_MASCHERONI) * upper + EULER_MASCHERONI * euler))
    }
}

// ── cluster profile ──────────────────────────────────────────────────────────

/// Untrusted on-the-wire shape of [`ClusterProfile`].
#[derive(Copy, Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClusterProfileWire {
    /// §14 *overlapping holding*: the largest number of trades open at once.
    pub max_concurrency: u32,
    /// §14 *same-symbol repeats*: the largest trade count on one instrument.
    pub max_instrument_repeats: u32,
    /// §14 *sector clustering*: the largest share of trades in one sector.
    pub max_sector_share: f64,
    /// Stage 1 of the rule on [`ClusterProfile`].
    pub concurrency_weighted_n: f64,
    /// Stage 2 of that rule.
    pub instrument_shrunk_n: f64,
    /// Stage 3 — the effective sample size itself.
    pub effective_n: f64,
}

/// §14's three clustering axes and the effective sample size they produce.
///
/// The three raw axes are reported next to the number derived from them because
/// §14 asks for all four. A single `effective_n` cannot distinguish a cohort of
/// 100 trades on 100 symbols held one at a time from 100 trades on four symbols
/// all held simultaneously, and those are different findings.
///
/// # How `effective_n` is derived
///
/// ```text
/// 1. overlapping holding   wᵢ = 1 / |{ j : holdingⱼ ∩ holdingᵢ ≠ ∅ }|
/// 2. same-symbol repeats   per (sector, instrument) group: shrink(Σ wᵢ)
/// 3. sector clustering     per sector:                     shrink(Σ stage 2)
/// ```
///
/// with `shrink(w) = w·k / (k + w − 1)` for `w > 1` and the identity below
/// ([`SHRINKAGE_K`]). Stage 1 is inverse-concurrency weighting: `n` trades all
/// held over the same window each count `1/n`, so the group is worth one
/// observation — "겹치는 보유 구간은 1 표본". Stages 2 and 3 apply the shrinkage
/// at the two grouping levels §14 names, so no single symbol and no single
/// sector can ever be worth more than `k` independent trades. A cohort that is
/// one symbol in one sector is shrunk at both levels, deliberately: it is both
/// repeat-concentrated and sector-concentrated, and those are two dependencies
/// rather than one counted twice.
///
/// **`[U]` — this rule is a prior, not a measurement.** §14 names the three axes
/// and does not give a formula; nothing in `STRATEGY.md` §11 fixes one either.
/// The choices made here (inverse concurrency; [`SHRINKAGE_K`] borrowed from
/// §11's cohort shrinkage; the two levels composed multiplicatively) have not
/// been calibrated against realised dispersion. They are monotone, bounded by
/// `1 ≤ effective_n ≤ raw_n`, and deterministic, which is what makes them
/// replaceable by a measured rule later without changing any caller.
///
/// Fields are private; [`ClusterProfile::try_from`] re-checks the relations on
/// the way in from the wire, so a deserialized profile cannot claim an
/// `effective_n` its own stages contradict.
#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ClusterProfileWire")]
pub struct ClusterProfile {
    max_concurrency: u32,
    max_instrument_repeats: u32,
    max_sector_share: f64,
    concurrency_weighted_n: f64,
    instrument_shrunk_n: f64,
    effective_n: f64,
}

impl TryFrom<ClusterProfileWire> for ClusterProfile {
    type Error = TrialError;

    /// # Errors
    ///
    /// [`TrialError::InvalidField`] for a non-finite or non-positive stage, a
    /// `max_sector_share` outside `(0, 1]`, or stages that do not decrease.
    fn try_from(wire: ClusterProfileWire) -> Result<Self, Self::Error> {
        for (field, value) in [
            ("cluster_profile.max_sector_share", wire.max_sector_share),
            (
                "cluster_profile.concurrency_weighted_n",
                wire.concurrency_weighted_n,
            ),
            (
                "cluster_profile.instrument_shrunk_n",
                wire.instrument_shrunk_n,
            ),
            ("cluster_profile.effective_n", wire.effective_n),
        ] {
            if !value.is_finite() || value <= 0.0 {
                return Err(TrialError::invalid(field, "must be finite and positive"));
            }
        }
        if wire.max_sector_share > 1.0 {
            return Err(TrialError::invalid(
                "cluster_profile.max_sector_share",
                "must not exceed 1",
            ));
        }
        if wire.max_concurrency == 0 || wire.max_instrument_repeats == 0 {
            return Err(TrialError::invalid(
                "cluster_profile.max_concurrency",
                "a cohort with a trade in it has at least one of each count",
            ));
        }
        if wire.instrument_shrunk_n > wire.concurrency_weighted_n
            || wire.effective_n > wire.instrument_shrunk_n
        {
            return Err(TrialError::invalid(
                "cluster_profile.effective_n",
                "each shrinkage stage must not increase the sample size",
            ));
        }
        Ok(ClusterProfile {
            max_concurrency: wire.max_concurrency,
            max_instrument_repeats: wire.max_instrument_repeats,
            max_sector_share: wire.max_sector_share,
            concurrency_weighted_n: wire.concurrency_weighted_n,
            instrument_shrunk_n: wire.instrument_shrunk_n,
            effective_n: wire.effective_n,
        })
    }
}

impl ClusterProfile {
    /// §14 *overlapping holding*: the largest number of trades whose holding
    /// periods were open at the same instant, counting the trade itself.
    pub const fn max_concurrency(self) -> u32 {
        self.max_concurrency
    }

    /// §14 *same-symbol repeats*: the largest number of trades on one
    /// `(sector, instrument)` pair.
    pub const fn max_instrument_repeats(self) -> u32 {
        self.max_instrument_repeats
    }

    /// §14 *sector clustering*: the largest share of the cohort's trades falling
    /// in one sector, in `(0, 1]`.
    pub const fn max_sector_share(self) -> f64 {
        self.max_sector_share
    }

    /// Stage 1 of the rule above: trades weighted by the inverse of their
    /// concurrency.
    pub const fn concurrency_weighted_n(self) -> f64 {
        self.concurrency_weighted_n
    }

    /// Stage 2 of the rule above: stage 1 after the per-instrument shrinkage.
    pub const fn instrument_shrunk_n(self) -> f64 {
        self.instrument_shrunk_n
    }

    /// Stage 3 of the rule above: §14's *effective n*.
    pub const fn effective_n(self) -> f64 {
        self.effective_n
    }
}

/// Shrinks a group weight toward `k` (`STRATEGY.md` §11 *shrinkage k=10*).
///
/// `shrink(w) = w·k / (k + w − 1)` for `w > 1`, identity below: the expression
/// would *raise* a weight under 1, and no clustering rule may manufacture
/// samples. `shrink(1) = 1`, so the two branches meet, and `shrink(w) → k` as
/// `w → ∞` — one group can never be worth more than `k` independent
/// observations.
fn shrink(weight: f64) -> f64 {
    if weight <= 1.0 {
        weight
    } else {
        weight * SHRINKAGE_K / (SHRINKAGE_K + weight - 1.0)
    }
}

/// Computes §14's three clustering axes and the effective sample size, from
/// trades already in canonical order.
///
/// The rule, its three stages and the `[U]` note on where it came from are
/// documented on [`ClusterProfile`], which is what a caller reads.
fn effective_sample_size(ordered: &[&TradeSample]) -> ClusterProfile {
    let raw_n = ordered.len();

    let mut max_concurrency = 1_u32;
    let mut weights = Vec::with_capacity(raw_n);
    for (index, sample) in ordered.iter().enumerate() {
        let mut concurrent = 1_u32;
        for (other_index, other) in ordered.iter().enumerate() {
            if other_index != index && sample.overlaps(other) {
                concurrent += 1;
            }
        }
        max_concurrency = max_concurrency.max(concurrent);
        weights.push(1.0 / f64::from(concurrent));
    }

    let mut per_instrument: BTreeMap<(&str, &str), (f64, u32)> = BTreeMap::new();
    let mut per_sector_count: BTreeMap<&str, u32> = BTreeMap::new();
    let mut concurrency_weighted_n = 0.0_f64;
    for (sample, weight) in ordered.iter().zip(&weights) {
        let key = (sample.sector_id().as_str(), sample.instrument_id().as_str());
        let slot = per_instrument.entry(key).or_insert((0.0, 0));
        slot.0 += *weight;
        slot.1 += 1;
        *per_sector_count
            .entry(sample.sector_id().as_str())
            .or_insert(0) += 1;
        concurrency_weighted_n += *weight;
    }

    let mut per_sector_weight: BTreeMap<&str, f64> = BTreeMap::new();
    let mut instrument_shrunk = 0.0_f64;
    let mut max_instrument_repeats = 1_u32;
    for ((sector, _instrument), (weight, count)) in &per_instrument {
        let shrunk = shrink(*weight);
        *per_sector_weight.entry(*sector).or_insert(0.0) += shrunk;
        instrument_shrunk += shrunk;
        max_instrument_repeats = max_instrument_repeats.max(*count);
    }

    let mut sector_shrunk = 0.0_f64;
    for weight in per_sector_weight.values() {
        sector_shrunk += shrink(*weight);
    }

    // Each stage is bounded by the one before it. The three stages are already
    // non-increasing by construction; the `min` chain makes that a fact rather
    // than an argument, so accumulated rounding can never produce a profile its
    // own wire validation would refuse. `1 ≤ effective_n` holds mathematically
    // for a non-empty cohort and is deliberately *not* clamped: forcing a floor
    // could push `effective_n` above the stage it descends from.
    let raw_count = f64::from(u32::try_from(raw_n).unwrap_or(u32::MAX));
    let concurrency_weighted_n = concurrency_weighted_n.min(raw_count);
    let instrument_shrunk_n = instrument_shrunk.min(concurrency_weighted_n);
    let effective_n = sector_shrunk.min(instrument_shrunk_n);

    let max_sector_share = per_sector_count
        .values()
        .copied()
        .max()
        .map_or(1.0, |count| f64::from(count) / raw_count);

    ClusterProfile {
        max_concurrency,
        max_instrument_repeats,
        max_sector_share,
        concurrency_weighted_n,
        instrument_shrunk_n,
        effective_n,
    }
}

// ── distribution summary ─────────────────────────────────────────────────────

/// The `p`-quantile of an ascending R series, by linear interpolation between
/// the two neighbouring order statistics (`IN-0088` *median, p10/p90*).
///
/// ```text
/// h = (n − 1)·p          x_p = r[⌊h⌋] + (h − ⌊h⌋)·(r[⌊h⌋+1] − r[⌊h⌋])
/// ```
///
/// **`SPEC_CONFLICT` — which quantile rule.** `IN-0088` and `STRATEGY.md` §11
/// (*중앙값·p10/p90 병기*) name the quantiles and fix no estimator, and the
/// published definitions disagree: on `R = {0, 1, 2, 3}` the p10 is `0.0` by
/// nearest-rank and `0.3` by this interpolation. Chosen: linear interpolation on
/// `h = (n−1)p`, the rule whose `p = 0.5` case *is* the ordinary median — the
/// mean of the two middle values at even `n` — so the three quantiles and the
/// median a reader computes by hand agree with one estimator rather than two.
/// Rejected: nearest-rank, which would report a median that jumps by a whole
/// order statistic when one trade is added, and would make `median_r` disagree
/// with the median every other tool prints.
///
/// `p` is a caller-fixed constant here (`0.1`, `0.5`, `0.9`), `sorted` is
/// non-empty, and the index is derived from `⌊h⌋ ≤ n − 1`, so no branch can
/// index out of range.
fn quantile(sorted: &[f64], p: f64) -> f64 {
    let last = sorted.len() - 1;
    let height = last as f64 * p;
    let lower = height.floor();
    let index = (lower as usize).min(last);
    if index == last {
        return sorted[last];
    }
    let fraction = height - lower;
    sorted[index] + fraction * (sorted[index + 1] - sorted[index])
}

/// The mean of the worst decile of an ascending R series — `IN-0088`'s *tail
/// loss*.
///
/// ```text
/// m = max(1, ⌊n/10⌋)     tail_loss = (1/m)·Σ_{i<m} r[i]
/// ```
///
/// **`SPEC_CONFLICT` — what "tail loss" is.** `IN-0088` lists it beside median
/// and p10/p90 and defines nothing; `STRATEGY.md` §11 uses the same words for a
/// calibration axis (*기대 net R·tail loss·trigger 확률*) and likewise fixes no
/// estimator. Chosen: the conditional mean of the lowest `⌊n/10⌋` results — a
/// count-based CVaR₁₀ — because a quantile the cohort already reports
/// (`p10_r`) says where the tail starts and says nothing about how far past it
/// the cohort went, which is the question a tail statistic is read for. The
/// count is `⌊n/10⌋` rather than an interpolated one so the number is a plain
/// mean of named trades that a reviewer can recompute. Rejected: (a) the single
/// worst observation, which is one trade's luck rather than a tail summary and
/// is already visible through [`UncertaintyReport::top_trade_share`]; (b) an
/// interpolated CVaR, which would make the number depend on a second quantile
/// convention on top of `quantile`'s.
///
/// Reported in R multiples with the cohort's own sign, not as a positive loss
/// magnitude: a cohort whose worst decile still made money reports a positive
/// `tail_loss`, and flipping the sign would hide that. `m ≥ 1` holds for every
/// cohort [`UncertaintyReport::compute`] accepts (`raw_n ≥ 2`), so the mean is
/// never `0/0`.
fn lower_decile_mean(sorted: &[f64]) -> f64 {
    let count = (sorted.len() / 10).max(1);
    let mut total = 0.0_f64;
    for value in &sorted[..count] {
        total += *value;
    }
    total / count as f64
}

// ── report ───────────────────────────────────────────────────────────────────

/// Untrusted on-the-wire shape of [`UncertaintyReport`].
///
/// `Clone` but not `Copy`, unlike the report it validates into: the document
/// carries its `method_version` as an owned [`String`], because a wire shape
/// that could only hold a `&'static str` could not represent the one thing it
/// exists to catch — a document written under a rule set this build does not
/// know.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UncertaintyReportWire {
    /// Closed trades in the cohort.
    pub raw_n: u32,
    /// The three §14 clustering axes and the effective sample size.
    pub clusters: ClusterProfileWire,
    /// Mean R multiple.
    pub mean_r: f64,
    /// `IN-0088` median R multiple.
    pub median_r: f64,
    /// `IN-0088` 10th percentile of the R series.
    pub p10_r: f64,
    /// `IN-0088` 90th percentile of the R series.
    pub p90_r: f64,
    /// `IN-0088` tail loss: the mean of the worst decile.
    pub tail_loss: f64,
    /// Per-trade Sharpe ratio of the R series.
    pub sharpe: f64,
    /// Skewness of the R series.
    pub skewness: f64,
    /// Kurtosis of the R series, not excess.
    pub kurtosis: f64,
    /// §14 *top trade share*.
    pub top_trade_share: f64,
    /// Lower bound of the 95 % confidence interval on the mean R.
    pub ci_low: f64,
    /// Upper bound of that interval.
    pub ci_high: f64,
    /// Deflated Sharpe Ratio.
    pub dsr: f64,
    /// Probability of back-test overfitting, as supplied.
    pub pbo: f64,
    /// Which rule set produced these numbers — must be
    /// [`UNCERTAINTY_METHOD_VERSION`].
    pub method_version: String,
}

/// Everything `IMP-70` §14 and `IN-0088` say must be read together, for one
/// closed-trade cohort — and the [`UNCERTAINTY_METHOD_VERSION`] the numbers were
/// produced under.
///
/// Built only by [`UncertaintyReport::compute`] or by re-validating a wire
/// document; there is no field-by-field constructor, because the fields are not
/// independent — a `dsr` next to someone else's `sharpe` would be a number with
/// no cohort behind it, and a distribution summary next to another rule set's
/// `method_version` would be a number nobody can reproduce.
#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "UncertaintyReportWire")]
pub struct UncertaintyReport {
    raw_n: u32,
    clusters: ClusterProfile,
    mean_r: f64,
    median_r: f64,
    p10_r: f64,
    p90_r: f64,
    tail_loss: f64,
    sharpe: f64,
    skewness: f64,
    kurtosis: f64,
    top_trade_share: f64,
    ci_low: f64,
    ci_high: f64,
    dsr: f64,
    pbo: f64,
    method_version: MethodVersion,
}

impl TryFrom<UncertaintyReportWire> for UncertaintyReport {
    type Error = TrialError;

    /// # Errors
    ///
    /// [`TrialError::InvalidField`] for a `method_version` other than
    /// [`UNCERTAINTY_METHOD_VERSION`], a cohort under two trades, a non-finite
    /// statistic, a share or probability outside `[0, 1]`, an interval that runs
    /// backwards, a distribution summary that is not ordered `tail_loss ≤ p10 ≤
    /// median ≤ p90`, or an `effective_n` above `raw_n`.
    fn try_from(wire: UncertaintyReportWire) -> Result<Self, Self::Error> {
        // First, before any number is read: a document produced under other
        // rules is not a report with worse numbers, it is numbers this crate
        // cannot say anything about.
        let method_version = MethodVersion::parse(&wire.method_version)?;
        if wire.raw_n < 2 {
            return Err(TrialError::invalid(
                "uncertainty_report.raw_n",
                "a dispersion statistic needs at least two trades",
            ));
        }
        let clusters = ClusterProfile::try_from(wire.clusters)?;
        if clusters.effective_n() > f64::from(wire.raw_n) {
            return Err(TrialError::invalid(
                "uncertainty_report.clusters.effective_n",
                "must not exceed raw_n",
            ));
        }
        for (field, value) in [
            ("uncertainty_report.mean_r", wire.mean_r),
            ("uncertainty_report.median_r", wire.median_r),
            ("uncertainty_report.p10_r", wire.p10_r),
            ("uncertainty_report.p90_r", wire.p90_r),
            ("uncertainty_report.tail_loss", wire.tail_loss),
            ("uncertainty_report.sharpe", wire.sharpe),
            ("uncertainty_report.skewness", wire.skewness),
            ("uncertainty_report.kurtosis", wire.kurtosis),
            ("uncertainty_report.ci_low", wire.ci_low),
            ("uncertainty_report.ci_high", wire.ci_high),
        ] {
            if !value.is_finite() {
                return Err(TrialError::invalid(field, "must be finite"));
            }
        }
        for (field, value) in [
            ("uncertainty_report.top_trade_share", wire.top_trade_share),
            ("uncertainty_report.dsr", wire.dsr),
            ("uncertainty_report.pbo", wire.pbo),
        ] {
            if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                return Err(TrialError::invalid(
                    field,
                    "must be a finite ratio in [0, 1]",
                ));
            }
        }
        if wire.ci_high < wire.ci_low {
            return Err(TrialError::invalid(
                "uncertainty_report.ci_high",
                "must not precede ci_low",
            ));
        }
        // The four distribution summaries are order statistics of one series,
        // so their order is a fact about the series and not a preference: the
        // worst decile's mean is at or below the tenth percentile, which is at
        // or below the median, which is at or below the ninetieth. A document
        // that breaks the chain describes no cohort.
        for (field, lower, upper) in [
            ("uncertainty_report.p10_r", wire.tail_loss, wire.p10_r),
            ("uncertainty_report.median_r", wire.p10_r, wire.median_r),
            ("uncertainty_report.p90_r", wire.median_r, wire.p90_r),
        ] {
            if upper < lower {
                return Err(TrialError::invalid(
                    field,
                    "the distribution summary must run tail_loss ≤ p10 ≤ median ≤ p90",
                ));
            }
        }
        Ok(UncertaintyReport {
            raw_n: wire.raw_n,
            clusters,
            mean_r: wire.mean_r,
            median_r: wire.median_r,
            p10_r: wire.p10_r,
            p90_r: wire.p90_r,
            tail_loss: wire.tail_loss,
            sharpe: wire.sharpe,
            skewness: wire.skewness,
            kurtosis: wire.kurtosis,
            top_trade_share: wire.top_trade_share,
            ci_low: wire.ci_low,
            ci_high: wire.ci_high,
            dsr: wire.dsr,
            pbo: wire.pbo,
            method_version,
        })
    }
}

impl UncertaintyReport {
    /// Reads §14's whole list off one cohort of closed trades.
    ///
    /// Deterministic in the strong sense: the trades are put in one canonical
    /// order — `(closed_at_ns, instrument_id, sector_id, open_ns, close_ns,
    /// r_multiple)` — before any float is added, so the report is bit-identical
    /// however the caller ordered them.
    ///
    /// What each statistic is:
    ///
    /// - **mean / sharpe / skewness / kurtosis** — method-of-moments estimates
    ///   over the R series, `sharpe = mean / √m₂` with the population second
    ///   moment, `skewness = m₃/m₂^{3/2}`, `kurtosis = m₄/m₂²` (**not** excess).
    ///   These are the estimators the Deflated Sharpe expression is written in.
    /// - **median / p10 / p90** — `IN-0088`'s distribution summary, by
    ///   `quantile`'s linear interpolation on the ascending R series.
    /// - **tail loss** — `IN-0088`'s tail statistic, by `lower_decile_mean`.
    ///   Clamped to at most `p10_r`: the two are ordered by construction, and
    ///   the clamp keeps accumulated rounding from producing a report this
    ///   module's own wire validation would refuse — the same reason
    ///   `effective_sample_size` chains its stages through `min`.
    /// - **top trade share** — `max|R| / Σ|R|`, §11's *top trade share*.
    /// - **CI** — `mean ± Φ⁻¹(0.975)·s/√effective_n`, with `s` the Bessel-
    ///   corrected sample standard deviation. The standard error divides by the
    ///   **effective** sample size, not the raw one: an interval that assumed
    ///   independence across overlapping holdings is precisely the false
    ///   precision §14 lists effective n to prevent.
    /// - **DSR** —
    ///   `Φ( (SR − SR₀)·√(T−1) / √(1 − γ₃·SR + ((γ₄−1)/4)·SR²) )` with
    ///   `T = raw_n` and `SR₀` from [`DsrInput::expected_max_sharpe`]. `T` is the
    ///   raw count because that is the observation count the published estimator
    ///   is defined on; effective n is reported beside it rather than substituted
    ///   into it.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] when the cohort has fewer than two trades,
    /// when every R is identical (no dispersion — a Sharpe ratio would divide by
    /// zero, and a cohort of all-zero results is refused here rather than
    /// reported as unconcentrated), when the Sharpe estimator's variance term is
    /// non-positive (degenerate moments), or when more than `u32::MAX` trades
    /// are supplied.
    pub fn compute(
        samples: &[TradeSample],
        dsr_input: DsrInput,
        pbo: Pbo,
    ) -> Result<UncertaintyReport, TrialError> {
        let raw_n = u32::try_from(samples.len()).map_err(|_| {
            TrialError::invalid("uncertainty_report.raw_n", "cohort exceeds u32::MAX trades")
        })?;
        if raw_n < 2 {
            return Err(TrialError::invalid(
                "uncertainty_report.raw_n",
                "a dispersion statistic needs at least two trades",
            ));
        }

        let mut ordered: Vec<&TradeSample> = samples.iter().collect();
        ordered.sort_by(|left, right| left.canonical_cmp(right));

        let count = f64::from(raw_n);
        let mut total = 0.0_f64;
        for sample in &ordered {
            total += sample.r_multiple();
        }
        let mean_r = total / count;

        let (mut m2, mut m3, mut m4) = (0.0_f64, 0.0_f64, 0.0_f64);
        for sample in &ordered {
            let deviation = sample.r_multiple() - mean_r;
            let squared = deviation * deviation;
            m2 += squared;
            m3 += squared * deviation;
            m4 += squared * squared;
        }
        let sum_squares = m2;
        m2 /= count;
        m3 /= count;
        m4 /= count;
        if m2 <= 0.0 || !m2.is_finite() {
            return Err(TrialError::invalid(
                "uncertainty_report.sharpe",
                "every R multiple is identical: the cohort has no dispersion to measure",
            ));
        }
        let deviation = m2.sqrt();
        let sharpe = mean_r / deviation;
        let skewness = m3 / (m2 * deviation);
        let kurtosis = m4 / (m2 * m2);

        // `m2 > 0` above already proves at least one R multiple differs from the
        // mean, so `absolute_total` is strictly positive here and the share is
        // never `0/0`. A cohort of all-zero results is refused one step earlier,
        // as a cohort with no dispersion — not reported as unconcentrated.
        let mut absolute_total = 0.0_f64;
        let mut absolute_max = 0.0_f64;
        for sample in &ordered {
            let magnitude = sample.r_multiple().abs();
            absolute_total += magnitude;
            absolute_max = absolute_max.max(magnitude);
        }
        let top_trade_share = (absolute_max / absolute_total).clamp(0.0, 1.0);

        // `IN-0088`'s distribution summary. The series is sorted out of the
        // canonical order with `total_cmp`, so the order statistics are a
        // function of the multiset of results alone — as bit-identical across
        // caller orderings as every sum above.
        let mut ascending: Vec<f64> = ordered.iter().map(|sample| sample.r_multiple()).collect();
        ascending.sort_by(|left, right| left.total_cmp(right));
        let median_r = quantile(&ascending, 0.5);
        let p10_r = quantile(&ascending, 0.1);
        let p90_r = quantile(&ascending, 0.9);
        let tail_loss = lower_decile_mean(&ascending).min(p10_r);

        let clusters = effective_sample_size(&ordered);
        let sample_deviation = (sum_squares / (count - 1.0)).sqrt();
        let half_width = CI_Z_95 * sample_deviation / clusters.effective_n().sqrt();
        let ci_low = mean_r - half_width;
        let ci_high = mean_r + half_width;

        let variance_term = 1.0 - skewness * sharpe + (kurtosis - 1.0) / 4.0 * sharpe * sharpe;
        if variance_term <= 0.0 || !variance_term.is_finite() {
            return Err(TrialError::invalid(
                "uncertainty_report.dsr",
                "the Sharpe estimator's variance term is not positive: the moment estimates are degenerate",
            ));
        }
        let expected_max = dsr_input.expected_max_sharpe()?;
        let dsr = standard_normal_cdf(
            (sharpe - expected_max) * (count - 1.0).sqrt() / variance_term.sqrt(),
        )
        .clamp(0.0, 1.0);

        Ok(UncertaintyReport {
            raw_n,
            clusters,
            mean_r,
            median_r,
            p10_r,
            p90_r,
            tail_loss,
            sharpe,
            skewness,
            kurtosis,
            top_trade_share,
            ci_low,
            ci_high,
            dsr,
            pbo: pbo.value(),
            method_version: MethodVersion,
        })
    }

    /// §14's *raw n*: closed trades in the cohort.
    pub const fn raw_n(self) -> u32 {
        self.raw_n
    }

    /// §14's three clustering axes and the effective sample size.
    pub const fn clusters(self) -> ClusterProfile {
        self.clusters
    }

    /// §14's *effective n*.
    pub const fn effective_n(self) -> f64 {
        self.clusters.effective_n()
    }

    /// Mean R multiple over the cohort.
    ///
    /// Not the headline: `STRATEGY.md` §11 writes *중앙값·p10/p90 병기, 평균
    /// 헤드라인 금지*, so a surface showing this number shows
    /// [`UncertaintyReport::median_r`], [`UncertaintyReport::p10_r`] and
    /// [`UncertaintyReport::p90_r`] with it.
    pub const fn mean_r(self) -> f64 {
        self.mean_r
    }

    /// `IN-0088`'s median R multiple — the `p = 0.5` case of `quantile`, so
    /// the mean of the two middle results at even `raw_n`.
    pub const fn median_r(self) -> f64 {
        self.median_r
    }

    /// `IN-0088`'s 10th percentile of the R series.
    pub const fn p10_r(self) -> f64 {
        self.p10_r
    }

    /// `IN-0088`'s 90th percentile of the R series.
    pub const fn p90_r(self) -> f64 {
        self.p90_r
    }

    /// `IN-0088`'s *tail loss*: the mean of the worst `⌊raw_n/10⌋` results, in R
    /// multiples with the cohort's own sign (`lower_decile_mean`).
    pub const fn tail_loss(self) -> f64 {
        self.tail_loss
    }

    /// Which rule set produced this report — always
    /// [`UNCERTAINTY_METHOD_VERSION`] for a report this crate built or accepted
    /// (`IN-0088`: *uncertainty 계산 method/version을 evidence에 기록*).
    ///
    /// Carried on the report rather than looked up by the reader because the
    /// report travels inside `IMP-70` §16's evidence bundle: a bundle read back
    /// years later answers *under which rules* from its own bytes, and does not
    /// have to trust that the crate reading it is the crate that wrote it.
    pub const fn method_version(self) -> &'static str {
        self.method_version.code()
    }

    /// Per-trade Sharpe ratio of the R series, `mean / √m₂`.
    ///
    /// This is the `SR` the Deflated Sharpe expression is evaluated at. It is
    /// **not** the annualised Sharpe `STRATEGY.md` §11's Tier 2 gate names — that
    /// one arrives on [`crate::promotion::RiskMetrics`], because §11 does not
    /// state which normalisation it means and substituting this one would be a
    /// guess wearing a gate's name.
    pub const fn sharpe(self) -> f64 {
        self.sharpe
    }

    /// Skewness `γ₃ = m₃/m₂^{3/2}` of the R series.
    pub const fn skewness(self) -> f64 {
        self.skewness
    }

    /// Kurtosis `γ₄ = m₄/m₂²` of the R series — not excess kurtosis.
    pub const fn kurtosis(self) -> f64 {
        self.kurtosis
    }

    /// §14's *top trade share*: `max|R| / Σ|R|`.
    pub const fn top_trade_share(self) -> f64 {
        self.top_trade_share
    }

    /// Lower bound of the 95 % confidence interval on the mean R.
    pub const fn ci_low(self) -> f64 {
        self.ci_low
    }

    /// Upper bound of that interval.
    pub const fn ci_high(self) -> f64 {
        self.ci_high
    }

    /// The Deflated Sharpe Ratio.
    pub const fn dsr(self) -> f64 {
        self.dsr
    }

    /// The probability of back-test overfitting that was supplied.
    pub const fn pbo(self) -> f64 {
        self.pbo
    }
}
