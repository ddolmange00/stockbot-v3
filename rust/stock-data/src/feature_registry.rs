//! Feature registry and feature datum (`plan/impl/IMP-20-KERNEL.md` §3~§5,
//! `plan/S8.md` §C IN-0032 / IN-0067).
//!
//! The registry is the **single source of truth** for what a `feature_id`
//! means: value kind, unit, timeframe, warmup requirement, producer version
//! and staleness tolerance. The strategy compiler (S8 C) type-checks a package
//! against it and the runtime stamps every computed value with the spec it was
//! computed under. A feature that exists only in a document does not exist.
//!
//! Warmup discipline (IN-0067): a producer that has fewer observations than
//! `min_observations` emits a [`FeatureDatum`] whose `value` is `None` and
//! whose `quality` is [`Quality::Missing`] with [`MissingReason::Warmup`]. It is
//! never promoted to a "healthy" number early, and never written as `0`.
//!
//! Vocabulary note: the datum quality vocabulary is the six terms of
//! `STRATEGY.md` §9 ([`Quality`]); "missing because of warmup" is expressed as
//! `Missing` + a reason rather than a seventh quality code, so the contract enum
//! in `stock-domain` stays the SSOT.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::error::DomainError;
use stock_domain::feature::FeatureValueKind;
use stock_domain::numeric::{Fixed, Prob};
use stock_domain::quality::Quality;

use crate::error::KernelError;

/// Stable feature identifier (snake_case, non-blank).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct FeatureId(String);

impl FeatureId {
    /// Accepts `[a-z0-9_]+` only, so an id is safe as a Parquet column value,
    /// a TOML key and a Python identifier.
    pub fn new(id: &str) -> Result<FeatureId, KernelError> {
        let ok = !id.is_empty()
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !ok {
            return Err(KernelError::InvalidParameter {
                name: "feature_id",
                reason: format!("must match [a-z0-9_]+, got {id:?}"),
            });
        }
        Ok(FeatureId(id.to_string()))
    }

    /// The identifier.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for FeatureId {
    type Error = KernelError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        FeatureId::new(&s)
    }
}

impl From<FeatureId> for String {
    fn from(id: FeatureId) -> String {
        id.0
    }
}

/// Semantic version `major.minor.patch`, compared numerically.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SemVer {
    /// Breaking change to meaning or output.
    pub major: u32,
    /// Additive change.
    pub minor: u32,
    /// Bug fix with unchanged meaning.
    pub patch: u32,
}

impl SemVer {
    /// Parses `"1.2.3"`. Anything else is refused.
    pub fn parse(s: &str) -> Result<SemVer, KernelError> {
        let parts: Vec<&str> = s.split('.').collect();
        let bad = || KernelError::InvalidParameter {
            name: "semver",
            reason: format!("expected major.minor.patch, got {s:?}"),
        };
        if parts.len() != 3 {
            return Err(bad());
        }
        let num = |p: &str| p.parse::<u32>().map_err(|_| bad());
        Ok(SemVer {
            major: num(parts[0])?,
            minor: num(parts[1])?,
            patch: num(parts[2])?,
        })
    }
}

impl core::fmt::Display for SemVer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl TryFrom<String> for SemVer {
    type Error = KernelError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        SemVer::parse(&s)
    }
}

impl From<SemVer> for String {
    fn from(v: SemVer) -> String {
        v.to_string()
    }
}

/// Unit of a feature value (IN-0032). `Price`/`Money`/`Qty` are integer-tick
/// kinds; the others are dimensionless floats.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Unit {
    /// Fraction of 100 (e.g. `2.5` = 2.5 %).
    #[serde(rename = "percent")]
    Percent,
    /// Basis points (1 bp = 0.01 %).
    #[serde(rename = "bps")]
    Bps,
    /// Dimensionless ratio (RVOL, z-score, correlation).
    #[serde(rename = "ratio")]
    Ratio,
    /// Price ticks at the instrument's scale.
    #[serde(rename = "price")]
    Price,
    /// Money minor units.
    #[serde(rename = "money")]
    Money,
    /// Quantity units.
    #[serde(rename = "qty")]
    Qty,
}

impl Unit {
    /// Which value kind a unit is stored as; the registry refuses a spec
    /// whose `kind` disagrees with its `unit`.
    pub const fn kind(self) -> FeatureValueKind {
        match self {
            Unit::Percent | Unit::Bps | Unit::Ratio => FeatureValueKind::Ratio,
            Unit::Price => FeatureValueKind::Price,
            Unit::Money => FeatureValueKind::Money,
            Unit::Qty => FeatureValueKind::Qty,
        }
    }
}

/// Declared contract of one feature (IMP-20 §4).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeatureSpec {
    /// Stable id.
    pub id: FeatureId,
    /// Version of the feature *meaning*; bumped when the producer changes
    /// output for the same input (IN-0032).
    pub version: SemVer,
    /// How the value is stored.
    pub kind: FeatureValueKind,
    /// Unit of the value.
    pub unit: Unit,
    /// Timeframe the feature is computed on.
    pub timeframe: Timeframe,
    /// Minimum completed observations before a value may be emitted.
    pub min_observations: u32,
    /// Minimum completed sessions before a value may be emitted.
    pub min_sessions: u32,
    /// Version of the code that produces it.
    pub producer_version: SemVer,
    /// Oldest `available_at` the runtime may still call HEALTHY.
    pub max_staleness_ms: u64,
}

impl FeatureSpec {
    /// Refuses a spec whose `kind` and `unit` disagree, or that can never emit
    /// (`min_observations == 0` for a windowed feature is a caller bug, not a
    /// default).
    pub fn validate(&self) -> Result<(), KernelError> {
        let expected = self.unit.kind();
        let stat_ok = matches!(
            (self.kind, expected),
            (FeatureValueKind::Stat, FeatureValueKind::Ratio)
                | (FeatureValueKind::Prob, FeatureValueKind::Ratio)
        );
        if self.kind != expected && !stat_ok {
            return Err(KernelError::InvalidParameter {
                name: "kind",
                reason: format!(
                    "{} is stored as {:?} but unit {:?} implies {:?}",
                    self.id.as_str(),
                    self.kind,
                    self.unit,
                    expected
                ),
            });
        }
        if self.min_observations == 0 {
            return Err(KernelError::InvalidParameter {
                name: "min_observations",
                reason: format!("{} must require at least one observation", self.id.as_str()),
            });
        }
        if self.min_sessions == 0 {
            return Err(KernelError::InvalidParameter {
                name: "min_sessions",
                reason: format!(
                    "{} must require at least one completed session",
                    self.id.as_str()
                ),
            });
        }
        Ok(())
    }
}

/// A computed value, typed by kind (IMP-20 §3).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum FeatureValue {
    /// Dimensionless ratio.
    Ratio(f64),
    /// Statistic.
    Stat(f64),
    /// Probability.
    Probability(Prob),
    /// Integer-tick price.
    Price(Fixed),
    /// Integer minor-unit money.
    Money(Fixed),
    /// Integer quantity.
    Qty(Fixed),
}

impl FeatureValue {
    /// Kind of this value.
    pub const fn kind(&self) -> FeatureValueKind {
        match self {
            FeatureValue::Ratio(_) => FeatureValueKind::Ratio,
            FeatureValue::Stat(_) => FeatureValueKind::Stat,
            FeatureValue::Probability(_) => FeatureValueKind::Prob,
            FeatureValue::Price(_) => FeatureValueKind::Price,
            FeatureValue::Money(_) => FeatureValueKind::Money,
            FeatureValue::Qty(_) => FeatureValueKind::Qty,
        }
    }

    /// Refuses NaN/inf in the float kinds. Integer kinds are always finite.
    pub fn validate(&self) -> Result<(), KernelError> {
        match self {
            FeatureValue::Ratio(v) | FeatureValue::Stat(v) if !v.is_finite() => {
                Err(KernelError::NonFinite("feature value"))
            }
            _ => Ok(()),
        }
    }
}

/// Why a datum is `MISSING` — kept next to the quality so a warmup gap is
/// distinguishable from a provider outage without inventing a new quality code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MissingReason {
    /// Fewer observations/sessions than the spec requires.
    Warmup,
    /// The producer had no input at all.
    NoInput,
    /// The producer refused its input (malformed bar, mixed scale, ...).
    InputRejected,
}

/// One feature observation with provenance (IMP-20 §3).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FeatureDatum {
    /// Which feature.
    pub feature_id: FeatureId,
    /// Which meaning version.
    pub feature_version: SemVer,
    /// The value, or `None` when it could not be computed.
    pub value: Option<FeatureValue>,
    /// Datum quality (STRATEGY §9 vocabulary).
    pub quality: Quality,
    /// Why `value` is absent, when it is.
    pub missing_reason: Option<MissingReason>,
    /// When the value became knowable (ns since epoch).
    pub available_at_ns: i64,
    /// Observations that went into the value, when meaningful.
    pub sample_n: Option<u32>,
    /// Completed sessions the observations span, when meaningful (IN-0067).
    pub sessions_n: Option<u32>,
    /// Revision of the input data the value was computed from.
    pub source_revision: String,
}

impl FeatureDatum {
    /// A computed value. `quality` may be HEALTHY or DEGRADED; a present value
    /// with `Missing`/`Unsupported` quality is a contradiction and is refused.
    pub fn present(
        spec: &FeatureSpec,
        value: FeatureValue,
        quality: Quality,
        available_at_ns: i64,
        sample_n: u32,
        sessions_n: u32,
        source_revision: &str,
    ) -> Result<FeatureDatum, KernelError> {
        value.validate()?;
        if value.kind() != spec.kind {
            return Err(KernelError::InvalidParameter {
                name: "value",
                reason: format!(
                    "{} expects {:?}, got {:?}",
                    spec.id.as_str(),
                    spec.kind,
                    value.kind()
                ),
            });
        }
        if matches!(quality, Quality::Missing | Quality::Unsupported) {
            return Err(KernelError::InvalidParameter {
                name: "quality",
                reason: "a present value cannot be MISSING or UNSUPPORTED".to_string(),
            });
        }
        if sample_n < spec.min_observations {
            return Err(KernelError::InvalidParameter {
                name: "sample_n",
                reason: format!(
                    "{} needs {} observations, got {} — emit Missing/Warmup instead",
                    spec.id.as_str(),
                    spec.min_observations,
                    sample_n
                ),
            });
        }
        if sessions_n < spec.min_sessions {
            return Err(KernelError::InvalidParameter {
                name: "sessions_n",
                reason: format!(
                    "{} needs {} completed sessions, got {} — emit Missing/Warmup instead",
                    spec.id.as_str(),
                    spec.min_sessions,
                    sessions_n
                ),
            });
        }
        Ok(FeatureDatum {
            feature_id: spec.id.clone(),
            feature_version: spec.version,
            value: Some(value),
            quality,
            missing_reason: None,
            available_at_ns,
            sample_n: Some(sample_n),
            sessions_n: Some(sessions_n),
            source_revision: source_revision.to_string(),
        })
    }

    /// A datum that could not be computed. `value` stays `None`; the reason
    /// travels with it.
    pub fn missing(
        spec: &FeatureSpec,
        reason: MissingReason,
        available_at_ns: i64,
        sample_n: Option<u32>,
        sessions_n: Option<u32>,
        source_revision: &str,
    ) -> FeatureDatum {
        FeatureDatum {
            feature_id: spec.id.clone(),
            feature_version: spec.version,
            value: None,
            quality: Quality::Missing,
            missing_reason: Some(reason),
            available_at_ns,
            sample_n,
            sessions_n,
            source_revision: source_revision.to_string(),
        }
    }

    /// Quality the consumer should treat this datum as at `decision_at_ns`.
    ///
    /// * `available_at_ns > decision_at_ns` is look-ahead: the datum was not
    ///   knowable when the decision was taken, so this is
    ///   [`DomainError::PitOrderViolation`], never "age zero".
    /// * An over-age HEALTHY/DEGRADED datum reads as STALE.
    /// * MISSING/UNSUPPORTED/CONFLICTED/STALE stay what they are.
    pub fn effective_quality(
        &self,
        spec: &FeatureSpec,
        decision_at_ns: i64,
    ) -> Result<Quality, KernelError> {
        if self.available_at_ns > decision_at_ns {
            return Err(KernelError::Domain(DomainError::PitOrderViolation));
        }
        match self.quality {
            Quality::Healthy | Quality::Degraded => {
                let age_ns = decision_at_ns
                    .checked_sub(self.available_at_ns)
                    .ok_or(KernelError::Overflow)?;
                // A tolerance above i64::MAX ms cannot be exceeded by any i64 age.
                let max_ns = i64::try_from(spec.max_staleness_ms)
                    .map_or(i64::MAX, |ms| ms.saturating_mul(1_000_000));
                Ok(if age_ns > max_ns {
                    Quality::Stale
                } else {
                    self.quality
                })
            }
            q => Ok(q),
        }
    }
}

/// Registry of feature specs keyed by `(id, version)`. Compile-time and
/// runtime both resolve through here; there is no second table.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeatureRegistry {
    specs: BTreeMap<(FeatureId, SemVer), FeatureSpec>,
}

impl FeatureRegistry {
    /// Empty registry.
    pub fn new() -> FeatureRegistry {
        FeatureRegistry::default()
    }

    /// Adds a validated spec. Re-registering the same `(id, version)` with a
    /// different body is refused: a version's meaning is immutable.
    pub fn register(&mut self, spec: FeatureSpec) -> Result<(), KernelError> {
        spec.validate()?;
        let key = (spec.id.clone(), spec.version);
        if let Some(existing) = self.specs.get(&key) {
            if existing != &spec {
                return Err(KernelError::InvalidParameter {
                    name: "feature_spec",
                    reason: format!(
                        "{}@{} is already registered with a different body",
                        spec.id.as_str(),
                        spec.version
                    ),
                });
            }
            return Ok(());
        }
        self.specs.insert(key, spec);
        Ok(())
    }

    /// Exact `(id, version)` lookup.
    pub fn get(&self, id: &FeatureId, version: SemVer) -> Option<&FeatureSpec> {
        self.specs.get(&(id.clone(), version))
    }

    /// Highest registered version of `id`, if any.
    pub fn latest(&self, id: &FeatureId) -> Option<&FeatureSpec> {
        self.specs
            .range((id.clone(), SemVer::parse("0.0.0").ok()?)..)
            .take_while(|((k, _), _)| k == id)
            .last()
            .map(|(_, v)| v)
    }

    /// Every spec, ordered by `(id, version)`.
    pub fn iter(&self) -> impl Iterator<Item = &FeatureSpec> {
        self.specs.values()
    }

    /// Number of registered specs.
    pub fn len(&self) -> usize {
        self.specs.len()
    }

    /// Whether the registry is empty.
    pub fn is_empty(&self) -> bool {
        self.specs.is_empty()
    }

    /// Type-check used by the compiler: does `id@version` exist and carry
    /// `kind`? Missing feature and kind mismatch are different errors.
    pub fn check_kind(
        &self,
        id: &FeatureId,
        version: SemVer,
        kind: FeatureValueKind,
    ) -> Result<&FeatureSpec, KernelError> {
        let spec = self
            .get(id, version)
            .ok_or_else(|| KernelError::InvalidParameter {
                name: "feature_id",
                reason: format!("{}@{} is not registered", id.as_str(), version),
            })?;
        if spec.kind != kind {
            return Err(KernelError::InvalidParameter {
                name: "kind",
                reason: format!(
                    "{}@{} is {:?}, package expects {:?}",
                    id.as_str(),
                    version,
                    spec.kind,
                    kind
                ),
            });
        }
        Ok(spec)
    }
}

/// Specs for the kernels this crate implements today. Each entry names the
/// Rust producer and the Python original it was ported from.
///
/// This is code, not a document: `tests/golden_feature_registry.rs` asserts
/// every id here has a producer function in this crate.
pub fn builtin_registry() -> Result<FeatureRegistry, KernelError> {
    const V1: &str = "1.0.0";
    let v1 = SemVer::parse(V1)?;
    let day_ms = 24 * 60 * 60 * 1000;
    let mut reg = FeatureRegistry::new();
    let mut add = |id: &str,
                   kind: FeatureValueKind,
                   unit: Unit,
                   tf: Timeframe,
                   min_obs: u32,
                   min_sessions: u32|
     -> Result<(), KernelError> {
        reg.register(FeatureSpec {
            id: FeatureId::new(id)?,
            version: v1,
            kind,
            unit,
            timeframe: tf,
            min_observations: min_obs,
            min_sessions,
            producer_version: v1,
            max_staleness_ms: day_ms,
        })
    };
    // indicators.rs — `wilder_atr(bars, 14)`: needs period+1 bars (daily_indicators.py).
    add(
        "atr_14",
        FeatureValueKind::Stat,
        Unit::Ratio,
        Timeframe::D1,
        15,
        15,
    )?;
    // indicators.rs — `avg_volume(bars, 20)`.
    add(
        "avg_volume_20",
        FeatureValueKind::Stat,
        Unit::Ratio,
        Timeframe::D1,
        20,
        20,
    )?;
    // indicators.rs — `wilder_rsi(closes, 14)`: period+1 closes.
    add(
        "rsi_14",
        FeatureValueKind::Stat,
        Unit::Ratio,
        Timeframe::D1,
        15,
        15,
    )?;
    for (id, w) in [
        ("sma_5", 5),
        ("sma_20", 20),
        ("sma_60", 60),
        ("sma_120", 120),
        ("sma_240", 240),
    ] {
        // indicators.rs — `sma(closes, w)`.
        add(id, FeatureValueKind::Stat, Unit::Ratio, Timeframe::D1, w, w)?;
    }
    // indicators.rs — `bollinger_bands(closes, 20, 2.0)` (three values, one spec each).
    for id in ["bb_lower_20_2", "bb_mid_20_2", "bb_upper_20_2"] {
        add(
            id,
            FeatureValueKind::Stat,
            Unit::Ratio,
            Timeframe::D1,
            20,
            20,
        )?;
    }
    // regime.rs — `compute_trend_state` needs the 200-day average (market_regime.py).
    add(
        "market_trend_vote",
        FeatureValueKind::Stat,
        Unit::Ratio,
        Timeframe::D1,
        200,
        200,
    )?;
    // regime.rs — `compute_volatility_state` percentile rank needs ~1 year.
    add(
        "market_rv20_pctile",
        FeatureValueKind::Ratio,
        Unit::Percent,
        Timeframe::D1,
        264,
        264,
    )?;
    Ok(reg)
}
