//! The human read model (`plan/impl/IMP-60-HUMAN-OPS.md` §5).
//!
//! §5 lists twelve minimum fields for a card. Eleven of them are things the
//! read model may or may not know, and this module's rule is that not knowing
//! is said out loud: every one of those eleven is a [`CardAxis`], which is
//! `Present`, `Stale` (with its age) or `Missing` (with the
//! [`stock_domain::quality::Quality`] code that says why). There is no fourth
//! shape in which an absent axis becomes a zero, an empty string or "healthy"
//! — that is the `STRATEGY.md` §9 / `IMP-CODE-RULES` §12 rule
//! (`missing data => 0.0` is a forbidden pattern), applied to the screen.
//!
//! The twelfth, `ReleaseBundle id`, is a plain required field: the process
//! rendering the card is the one the bundle identifies, so an absent value
//! there would be an invented absence rather than a reported one.
//!
//! [`HumanCard::completeness`] names the missing and stale axes, so a caller
//! can show "what this screen does not know" instead of leaving it to the
//! reader to notice.
//!
//! # Time
//!
//! Staleness is computed once, by [`CardAxis::observe`], from an explicit
//! `now_ns`. The card then records `rendered_at_ns`, and [`HumanCard::new`]
//! refuses any axis observed after the card was rendered or whose stated age
//! does not equal `rendered_at_ns - as_of_ns` — an age that does not follow
//! from its own timestamps is how a stale screen passes for a fresh one.

use std::collections::BTreeMap;

use stock_domain::execution::OrderState;
use stock_domain::numeric::{Money, Qty};
use stock_domain::quality::Quality;

use crate::command::EntityRef;
use crate::error::{SurfaceError, non_blank, positive_ns};

surface_id!(
    /// Identity of the release bundle that rendered this card.
    ReleaseBundleId,
    "human_card.release_bundle_id"
);

// ── freshness ────────────────────────────────────────────────────────────────

/// A positive epoch-nanosecond observation time.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "i64")]
pub struct AsOf(i64);

impl TryFrom<i64> for AsOf {
    type Error = SurfaceError;

    fn try_from(value: i64) -> Result<AsOf, SurfaceError> {
        Ok(AsOf(positive_ns("card_axis.as_of_ns", value)?))
    }
}

impl AsOf {
    /// The validated timestamp.
    pub const fn ns(self) -> i64 {
        self.0
    }
}

/// A positive age in nanoseconds.
///
/// Zero is not an age a `Stale` axis can have: an axis observed at this very
/// nanosecond is `Present`, and a "stale by 0ns" reading would be a label
/// without a fact behind it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "i64")]
pub struct AgeNs(i64);

impl TryFrom<i64> for AgeNs {
    type Error = SurfaceError;

    fn try_from(value: i64) -> Result<AgeNs, SurfaceError> {
        if value <= 0 {
            return Err(SurfaceError::invalid_field(
                "card_axis.age_ns",
                "must be a positive nanosecond duration",
            ));
        }
        Ok(AgeNs(value))
    }
}

impl AgeNs {
    /// The validated duration.
    pub const fn ns(self) -> i64 {
        self.0
    }
}

/// Why an axis carries no value.
///
/// Wraps [`Quality`] rather than restating it, and admits only the three codes
/// that mean "there is nothing here": `HEALTHY` and `DEGRADED` describe a value
/// that exists, and `STALE` is the [`CardAxis::Stale`] variant, which keeps its
/// value.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "Quality")]
pub struct Absence(Quality);

impl TryFrom<Quality> for Absence {
    type Error = SurfaceError;

    fn try_from(quality: Quality) -> Result<Absence, SurfaceError> {
        match quality {
            Quality::Missing | Quality::Unsupported | Quality::Conflicted => Ok(Absence(quality)),
            Quality::Healthy | Quality::Degraded | Quality::Stale => {
                Err(SurfaceError::invalid_field(
                    "card_axis.absence",
                    "must be MISSING, UNSUPPORTED or CONFLICTED",
                ))
            }
        }
    }
}

impl Absence {
    /// The quality code behind the absence.
    pub const fn quality(self) -> Quality {
        self.0
    }
}

/// One axis of the card: a value with its freshness, or a stated absence.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CardAxis<T> {
    /// Observed within tolerance.
    Present {
        /// What was observed.
        value: T,
        /// When.
        as_of: AsOf,
    },
    /// Observed, but older than its tolerance. The value is kept and labelled,
    /// never dropped: an operator deciding on a stale price must see the price
    /// *and* the age.
    Stale {
        /// What was observed.
        value: T,
        /// When.
        as_of: AsOf,
        /// How old it is at render time.
        age: AgeNs,
    },
    /// Nothing was observed.
    Missing {
        /// Why.
        absence: Absence,
    },
}

impl<T> CardAxis<T> {
    /// Classifies an observation against its tolerance.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] for a non-positive timestamp, a negative
    /// tolerance, or `now_ns` before `as_of_ns` — a reading from the future is
    /// a clock incident, and calling it "fresh" would hide it.
    pub fn observe(
        value: T,
        as_of_ns: i64,
        now_ns: i64,
        tolerance_ns: i64,
    ) -> Result<CardAxis<T>, SurfaceError> {
        let as_of = AsOf::try_from(as_of_ns)?;
        let now_ns = positive_ns("card_axis.now_ns", now_ns)?;
        if tolerance_ns < 0 {
            return Err(SurfaceError::invalid_field(
                "card_axis.tolerance_ns",
                "must not be negative",
            ));
        }
        if now_ns < as_of.ns() {
            return Err(SurfaceError::invalid_field(
                "card_axis.now_ns",
                "must not be before as_of_ns",
            ));
        }
        let age_ns = now_ns - as_of.ns();
        if age_ns > tolerance_ns {
            return Ok(CardAxis::Stale {
                value,
                as_of,
                age: AgeNs::try_from(age_ns)?,
            });
        }
        Ok(CardAxis::Present { value, as_of })
    }

    /// States that this axis has no value, and why.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] when `quality` describes a value that
    /// exists (see [`Absence`]).
    pub fn missing(quality: Quality) -> Result<CardAxis<T>, SurfaceError> {
        Ok(CardAxis::Missing {
            absence: Absence::try_from(quality)?,
        })
    }

    /// The value, for the two variants that have one.
    pub const fn value(&self) -> Option<&T> {
        match self {
            CardAxis::Present { value, .. } | CardAxis::Stale { value, .. } => Some(value),
            CardAxis::Missing { .. } => None,
        }
    }

    /// Whether this axis states an absence.
    pub const fn is_missing(&self) -> bool {
        matches!(self, CardAxis::Missing { .. })
    }

    /// Whether this axis carries a value that is past its tolerance.
    pub const fn is_stale(&self) -> bool {
        matches!(self, CardAxis::Stale { .. })
    }

    /// Observation time, for the variants that have one.
    pub const fn as_of_ns(&self) -> Option<i64> {
        match self {
            CardAxis::Present { as_of, .. } | CardAxis::Stale { as_of, .. } => Some(as_of.ns()),
            CardAxis::Missing { .. } => None,
        }
    }

    /// Age at render time, for a stale axis.
    pub const fn age_ns(&self) -> Option<i64> {
        match self {
            CardAxis::Stale { age, .. } => Some(age.ns()),
            CardAxis::Present { .. } | CardAxis::Missing { .. } => None,
        }
    }

    /// The absence code, for a missing axis.
    pub const fn absence(&self) -> Option<Absence> {
        match self {
            CardAxis::Missing { absence } => Some(*absence),
            CardAxis::Present { .. } | CardAxis::Stale { .. } => None,
        }
    }
}

/// Refuses an axis whose timestamps contradict the card's render time.
fn check_axis<T>(field: &str, axis: &CardAxis<T>, rendered_at_ns: i64) -> Result<(), SurfaceError> {
    match axis {
        CardAxis::Missing { .. } => Ok(()),
        CardAxis::Present { as_of, .. } => {
            if as_of.ns() > rendered_at_ns {
                return Err(SurfaceError::invalid_field(
                    field,
                    "was observed after the card was rendered",
                ));
            }
            Ok(())
        }
        CardAxis::Stale { as_of, age, .. } => {
            if as_of.ns() > rendered_at_ns {
                return Err(SurfaceError::invalid_field(
                    field,
                    "was observed after the card was rendered",
                ));
            }
            if age.ns() != rendered_at_ns - as_of.ns() {
                return Err(SurfaceError::invalid_field(
                    field,
                    "stale age must equal rendered_at_ns - as_of_ns",
                ));
            }
            Ok(())
        }
    }
}

// ── axis payloads ────────────────────────────────────────────────────────────

/// §5 "current state + revision".
///
/// `state_code` is the target's own vocabulary — [`OrderState`] for an order,
/// the entry state machine for a scenario — carried verbatim rather than
/// re-typed here, because one card type serves every [`EntityRef`] kind.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "StateSnapshotWire")]
pub struct StateSnapshot {
    state_code: String,
    revision: u64,
}

/// Untrusted wire shape of [`StateSnapshot`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StateSnapshotWire {
    state_code: String,
    revision: u64,
}

impl TryFrom<StateSnapshotWire> for StateSnapshot {
    type Error = SurfaceError;

    fn try_from(wire: StateSnapshotWire) -> Result<StateSnapshot, SurfaceError> {
        StateSnapshot::new(wire.state_code, wire.revision)
    }
}

impl StateSnapshot {
    /// Builds the snapshot.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] for a blank state code.
    pub fn new(
        state_code: impl Into<String>,
        revision: u64,
    ) -> Result<StateSnapshot, SurfaceError> {
        Ok(StateSnapshot {
            state_code: non_blank("human_card.state.state_code", state_code.into())?,
            revision,
        })
    }

    /// The target's state code.
    pub fn state_code(&self) -> &str {
        &self.state_code
    }

    /// The revision a [`crate::command::HumanCommand`] must echo (IN-0037).
    pub const fn revision(&self) -> u64 {
        self.revision
    }
}

/// §5 "strategy package/version/hash".
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "PackageRefWire")]
pub struct PackageRef {
    strategy_package_id: String,
    package_version: String,
    package_hash: String,
}

/// Untrusted wire shape of [`PackageRef`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PackageRefWire {
    strategy_package_id: String,
    package_version: String,
    package_hash: String,
}

impl TryFrom<PackageRefWire> for PackageRef {
    type Error = SurfaceError;

    fn try_from(wire: PackageRefWire) -> Result<PackageRef, SurfaceError> {
        PackageRef::new(
            wire.strategy_package_id,
            wire.package_version,
            wire.package_hash,
        )
    }
}

impl PackageRef {
    /// Builds the reference.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] for a blank id or version, or a hash
    /// that is not 64 lower-case hex characters — the shape
    /// `stock_domain::package`'s package hash emits. A card that shows a
    /// package hash the registry cannot contain is worse than one that shows
    /// none.
    pub fn new(
        strategy_package_id: impl Into<String>,
        package_version: impl Into<String>,
        package_hash: impl Into<String>,
    ) -> Result<PackageRef, SurfaceError> {
        let package_hash = package_hash.into();
        let looks_right = package_hash.len() == 64
            && package_hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !looks_right {
            return Err(SurfaceError::invalid_field(
                "human_card.package.package_hash",
                "must be 64 lower-case hex characters",
            ));
        }
        Ok(PackageRef {
            strategy_package_id: non_blank(
                "human_card.package.strategy_package_id",
                strategy_package_id.into(),
            )?,
            package_version: non_blank(
                "human_card.package.package_version",
                package_version.into(),
            )?,
            package_hash,
        })
    }

    /// Package id.
    pub fn strategy_package_id(&self) -> &str {
        &self.strategy_package_id
    }

    /// Package version.
    pub fn package_version(&self) -> &str {
        &self.package_version
    }

    /// Package content hash.
    pub fn package_hash(&self) -> &str {
        &self.package_hash
    }
}

/// §5 "scenario id/revision".
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ScenarioRefWire")]
pub struct ScenarioRef {
    scenario_id: String,
    scenario_revision: u32,
}

/// Untrusted wire shape of [`ScenarioRef`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ScenarioRefWire {
    scenario_id: String,
    scenario_revision: u32,
}

impl TryFrom<ScenarioRefWire> for ScenarioRef {
    type Error = SurfaceError;

    fn try_from(wire: ScenarioRefWire) -> Result<ScenarioRef, SurfaceError> {
        ScenarioRef::new(wire.scenario_id, wire.scenario_revision)
    }
}

impl ScenarioRef {
    /// Builds the reference.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] for a blank scenario id.
    pub fn new(
        scenario_id: impl Into<String>,
        scenario_revision: u32,
    ) -> Result<ScenarioRef, SurfaceError> {
        Ok(ScenarioRef {
            scenario_id: non_blank("human_card.scenario.scenario_id", scenario_id.into())?,
            scenario_revision,
        })
    }

    /// Scenario id.
    pub fn scenario_id(&self) -> &str {
        &self.scenario_id
    }

    /// Immutable scenario revision.
    pub const fn scenario_revision(&self) -> u32 {
        self.scenario_revision
    }
}

/// §5 "decision reason".
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "DecisionReasonWire")]
pub struct DecisionReason {
    code: String,
    detail: Option<String>,
}

/// Untrusted wire shape of [`DecisionReason`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionReasonWire {
    code: String,
    detail: Option<String>,
}

impl TryFrom<DecisionReasonWire> for DecisionReason {
    type Error = SurfaceError;

    fn try_from(wire: DecisionReasonWire) -> Result<DecisionReason, SurfaceError> {
        DecisionReason::new(wire.code, wire.detail)
    }
}

impl DecisionReason {
    /// Builds the reason.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] for a blank code, or a `detail` that is
    /// present but blank — absence is `None`, not `""`.
    pub fn new(
        code: impl Into<String>,
        detail: Option<String>,
    ) -> Result<DecisionReason, SurfaceError> {
        Ok(DecisionReason {
            code: non_blank("human_card.decision_reason.code", code.into())?,
            detail: detail
                .map(|text| non_blank("human_card.decision_reason.detail", text))
                .transpose()?,
        })
    }

    /// Reason code.
    pub fn code(&self) -> &str {
        &self.code
    }

    /// Longer explanation, if the producer had one.
    pub fn detail(&self) -> Option<&str> {
        self.detail.as_deref()
    }
}

/// One gate that refused, and why (§5 "why-not").
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "WhyNotEntryWire")]
pub struct WhyNotEntry {
    gate: String,
    reason: String,
}

/// Untrusted wire shape of [`WhyNotEntry`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct WhyNotEntryWire {
    gate: String,
    reason: String,
}

impl TryFrom<WhyNotEntryWire> for WhyNotEntry {
    type Error = SurfaceError;

    fn try_from(wire: WhyNotEntryWire) -> Result<WhyNotEntry, SurfaceError> {
        WhyNotEntry::new(wire.gate, wire.reason)
    }
}

impl WhyNotEntry {
    /// Builds the entry.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] for a blank gate or reason.
    pub fn new(
        gate: impl Into<String>,
        reason: impl Into<String>,
    ) -> Result<WhyNotEntry, SurfaceError> {
        Ok(WhyNotEntry {
            gate: non_blank("human_card.why_not.gate", gate.into())?,
            reason: non_blank("human_card.why_not.reason", reason.into())?,
        })
    }

    /// Which gate refused.
    pub fn gate(&self) -> &str {
        &self.gate
    }

    /// Why it refused.
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

/// Every gate that refused (§5 "why-not").
///
/// An empty list is a legitimate, *present* fact — nothing blocked this
/// decision. "We do not know what blocked it" is [`CardAxis::Missing`], which
/// is a different screen.
#[derive(Clone, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct WhyNot(Vec<WhyNotEntry>);

impl WhyNot {
    /// Builds the list; an empty one means nothing was blocking.
    pub fn new(entries: Vec<WhyNotEntry>) -> WhyNot {
        WhyNot(entries)
    }

    /// The entries.
    pub fn entries(&self) -> &[WhyNotEntry] {
        &self.0
    }

    /// Whether nothing was blocking.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Freshness of one capability (§5 "data quality/capability freshness").
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "CapabilityFreshnessWire")]
pub struct CapabilityFreshness {
    quality: Quality,
    age_ns: Option<i64>,
}

/// Untrusted wire shape of [`CapabilityFreshness`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CapabilityFreshnessWire {
    quality: Quality,
    age_ns: Option<i64>,
}

impl TryFrom<CapabilityFreshnessWire> for CapabilityFreshness {
    type Error = SurfaceError;

    fn try_from(wire: CapabilityFreshnessWire) -> Result<CapabilityFreshness, SurfaceError> {
        CapabilityFreshness::new(wire.quality, wire.age_ns)
    }
}

impl CapabilityFreshness {
    /// Builds the reading.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] when the age and the quality contradict
    /// each other: a capability that delivered something (`HEALTHY`,
    /// `DEGRADED`, `STALE`) must say how old that something is, or the word
    /// "healthy" carries no freshness at all; a capability that delivered
    /// nothing (`MISSING`, `UNSUPPORTED`, `CONFLICTED`) has no age to state,
    /// and a number there would be an invented observation. A negative age is
    /// refused outright.
    pub fn new(quality: Quality, age_ns: Option<i64>) -> Result<CapabilityFreshness, SurfaceError> {
        if let Some(age_ns) = age_ns
            && age_ns < 0
        {
            return Err(SurfaceError::invalid_field(
                "human_card.data_quality.age_ns",
                "must not be negative",
            ));
        }
        let delivered = matches!(
            quality,
            Quality::Healthy | Quality::Degraded | Quality::Stale
        );
        match (delivered, age_ns.is_some()) {
            (true, false) => Err(SurfaceError::invalid_field(
                "human_card.data_quality.age_ns",
                "a delivered capability must state its age",
            )),
            (false, true) => Err(SurfaceError::invalid_field(
                "human_card.data_quality.age_ns",
                "an undelivered capability has no age",
            )),
            _ => Ok(CapabilityFreshness { quality, age_ns }),
        }
    }

    /// Quality code.
    pub const fn quality(self) -> Quality {
        self.quality
    }

    /// Age of the last delivery, when there was one.
    pub const fn age_ns(self) -> Option<i64> {
        self.age_ns
    }
}

/// Capability freshness by capability name (§5).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(
    into = "BTreeMap<String, CapabilityFreshness>",
    try_from = "BTreeMap<String, CapabilityFreshness>"
)]
pub struct CapabilityReport(BTreeMap<String, CapabilityFreshness>);

impl From<CapabilityReport> for BTreeMap<String, CapabilityFreshness> {
    fn from(report: CapabilityReport) -> BTreeMap<String, CapabilityFreshness> {
        report.0
    }
}

impl TryFrom<BTreeMap<String, CapabilityFreshness>> for CapabilityReport {
    type Error = SurfaceError;

    fn try_from(
        entries: BTreeMap<String, CapabilityFreshness>,
    ) -> Result<CapabilityReport, SurfaceError> {
        CapabilityReport::new(entries)
    }
}

impl CapabilityReport {
    /// Builds the report.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] for a blank capability name or an empty
    /// report. An empty report is not "everything is fine" — it is "no
    /// capability was assessed", which is [`CardAxis::Missing`].
    pub fn new(
        entries: BTreeMap<String, CapabilityFreshness>,
    ) -> Result<CapabilityReport, SurfaceError> {
        if entries.is_empty() {
            return Err(SurfaceError::invalid_field(
                "human_card.data_quality",
                "an empty report is an absent axis, not a healthy one",
            ));
        }
        for name in entries.keys() {
            if name.trim().is_empty() {
                return Err(SurfaceError::invalid_field(
                    "human_card.data_quality",
                    "capability names must not be blank",
                ));
            }
        }
        Ok(CapabilityReport(entries))
    }

    /// Reading for one capability.
    pub fn get(&self, capability: &str) -> Option<CapabilityFreshness> {
        self.0.get(capability).copied()
    }

    /// Every reading, ordered by capability name.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &CapabilityFreshness)> {
        self.0.iter()
    }
}

/// One capital refusal (§5 "capital denial").
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "CapitalDenialWire")]
pub struct CapitalDenial {
    reason_code: String,
    requested: Money,
    granted: Money,
}

/// Untrusted wire shape of [`CapitalDenial`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CapitalDenialWire {
    reason_code: String,
    requested: Money,
    granted: Money,
}

impl TryFrom<CapitalDenialWire> for CapitalDenial {
    type Error = SurfaceError;

    fn try_from(wire: CapitalDenialWire) -> Result<CapitalDenial, SurfaceError> {
        CapitalDenial::new(wire.reason_code, wire.requested, wire.granted)
    }
}

impl CapitalDenial {
    /// Builds the denial.
    ///
    /// The reason code is the capital brain's own vocabulary, carried verbatim
    /// — this crate does not own that list and will not invent a closed one.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] for a blank reason, a non-positive
    /// request, two amounts at different scales (they would not be comparable)
    /// or a grant larger than the request.
    pub fn new(
        reason_code: impl Into<String>,
        requested: Money,
        granted: Money,
    ) -> Result<CapitalDenial, SurfaceError> {
        if requested.scale() != granted.scale() {
            return Err(SurfaceError::invalid_field(
                "human_card.capital_denial",
                "requested and granted must share one scale",
            ));
        }
        if requested.raw() <= 0 {
            return Err(SurfaceError::invalid_field(
                "human_card.capital_denial.requested",
                "must be greater than zero",
            ));
        }
        if granted.raw() < 0 || granted.raw() > requested.raw() {
            return Err(SurfaceError::invalid_field(
                "human_card.capital_denial.granted",
                "must be within 0..=requested",
            ));
        }
        Ok(CapitalDenial {
            reason_code: non_blank("human_card.capital_denial.reason_code", reason_code.into())?,
            requested,
            granted,
        })
    }

    /// Why capital was refused or cut.
    pub fn reason_code(&self) -> &str {
        &self.reason_code
    }

    /// What was asked for.
    pub const fn requested(&self) -> Money {
        self.requested
    }

    /// What was granted.
    pub const fn granted(&self) -> Money {
        self.granted
    }
}

/// Every capital refusal behind this card (§5).
///
/// Empty means nothing was refused — a present fact, like an empty [`WhyNot`].
#[derive(Clone, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct CapitalDenials(Vec<CapitalDenial>);

impl CapitalDenials {
    /// Builds the list.
    pub fn new(denials: Vec<CapitalDenial>) -> CapitalDenials {
        CapitalDenials(denials)
    }

    /// The denials.
    pub fn entries(&self) -> &[CapitalDenial] {
        &self.0
    }

    /// Whether capital refused nothing.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// One broker order as the read model knows it (§5 "broker order state").
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "BrokerOrderViewWire")]
pub struct BrokerOrderView {
    order_id: String,
    state: OrderState,
}

/// Untrusted wire shape of [`BrokerOrderView`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BrokerOrderViewWire {
    order_id: String,
    state: OrderState,
}

impl TryFrom<BrokerOrderViewWire> for BrokerOrderView {
    type Error = SurfaceError;

    fn try_from(wire: BrokerOrderViewWire) -> Result<BrokerOrderView, SurfaceError> {
        BrokerOrderView::new(wire.order_id, wire.state)
    }
}

impl BrokerOrderView {
    /// Builds the view. The state is [`OrderState`], the execution crate's
    /// authoritative vocabulary, not a display string.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] for a blank order id.
    pub fn new(
        order_id: impl Into<String>,
        state: OrderState,
    ) -> Result<BrokerOrderView, SurfaceError> {
        Ok(BrokerOrderView {
            order_id: non_blank("human_card.broker_order_state.order_id", order_id.into())?,
            state,
        })
    }

    /// Broker order id.
    pub fn order_id(&self) -> &str {
        &self.order_id
    }

    /// Authoritative order state.
    pub const fn state(&self) -> OrderState {
        self.state
    }
}

/// Every known broker order for this target (§5).
///
/// Empty is a present fact: this position has no working orders.
#[derive(Clone, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct BrokerOrderStates(Vec<BrokerOrderView>);

impl BrokerOrderStates {
    /// Builds the list.
    pub fn new(orders: Vec<BrokerOrderView>) -> BrokerOrderStates {
        BrokerOrderStates(orders)
    }

    /// The orders.
    pub fn entries(&self) -> &[BrokerOrderView] {
        &self.0
    }

    /// Whether there are no working orders.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// How much of the position a protective order actually covers (§5
/// "protection coverage").
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ProtectionCoverageWire")]
pub struct ProtectionCoverage {
    protected_qty: Qty,
    position_qty: Qty,
}

/// Untrusted wire shape of [`ProtectionCoverage`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ProtectionCoverageWire {
    protected_qty: Qty,
    position_qty: Qty,
}

impl TryFrom<ProtectionCoverageWire> for ProtectionCoverage {
    type Error = SurfaceError;

    fn try_from(wire: ProtectionCoverageWire) -> Result<ProtectionCoverage, SurfaceError> {
        ProtectionCoverage::new(wire.protected_qty, wire.position_qty)
    }
}

impl ProtectionCoverage {
    /// Builds the coverage.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] for a negative quantity, two scales that
    /// cannot be compared, or protection exceeding the position — which would
    /// mean a protective order for shares that are not held.
    pub fn new(protected_qty: Qty, position_qty: Qty) -> Result<ProtectionCoverage, SurfaceError> {
        if protected_qty.scale() != position_qty.scale() {
            return Err(SurfaceError::invalid_field(
                "human_card.protection_coverage",
                "protected and position quantities must share one scale",
            ));
        }
        if protected_qty.raw() < 0 || position_qty.raw() < 0 {
            return Err(SurfaceError::invalid_field(
                "human_card.protection_coverage",
                "quantities must not be negative",
            ));
        }
        if protected_qty.raw() > position_qty.raw() {
            return Err(SurfaceError::invalid_field(
                "human_card.protection_coverage.protected_qty",
                "must not exceed the position quantity",
            ));
        }
        Ok(ProtectionCoverage {
            protected_qty,
            position_qty,
        })
    }

    /// Shares a protective order covers.
    pub const fn protected_qty(&self) -> Qty {
        self.protected_qty
    }

    /// Shares held.
    pub const fn position_qty(&self) -> Qty {
        self.position_qty
    }

    /// Whether every held share is covered.
    pub const fn is_full(&self) -> bool {
        self.protected_qty.raw() == self.position_qty.raw()
    }
}

/// Last gap-free feed sequence number (§5 "last contiguous feed seq").
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct FeedSeq(u64);

impl FeedSeq {
    /// Builds the sequence number.
    pub const fn new(seq: u64) -> FeedSeq {
        FeedSeq(seq)
    }

    /// The value.
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// The read-model generation this card was rendered from (§5 "last update
/// age" — the age is the axis's own).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadModelStamp {
    /// Snapshot generation of the read model.
    pub revision: u64,
}

// ── the card ─────────────────────────────────────────────────────────────────

code_enum! {
    /// The eleven axes [`HumanCard::completeness`] reports on.
    ///
    /// `ReleaseBundle id`, the twelfth §5 field, is required rather than an
    /// axis, so it cannot be missing and is not named here.
    pub enum CardField {
        /// Current state + revision.
        State => "STATE",
        /// Strategy package id/version/hash.
        Package => "PACKAGE",
        /// Scenario id/revision.
        Scenario => "SCENARIO",
        /// Decision reason.
        DecisionReason => "DECISION_REASON",
        /// Why-not list.
        WhyNot => "WHY_NOT",
        /// Data quality / capability freshness.
        DataQuality => "DATA_QUALITY",
        /// Capital denial.
        CapitalDenial => "CAPITAL_DENIAL",
        /// Broker order state.
        BrokerOrderState => "BROKER_ORDER_STATE",
        /// Protection coverage.
        ProtectionCoverage => "PROTECTION_COVERAGE",
        /// Last contiguous feed sequence.
        LastContiguousFeedSeq => "LAST_CONTIGUOUS_FEED_SEQ",
        /// Last read-model update.
        LastUpdate => "LAST_UPDATE",
    }
}

/// What the card does not know (`IMP-60` §5).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Completeness {
    /// Axes with no value, in [`CardField`] declaration order.
    pub missing: Vec<CardField>,
    /// Axes whose value is past its tolerance, in declaration order.
    pub stale: Vec<CardField>,
}

impl Completeness {
    /// Whether every axis carries a fresh value.
    pub fn is_complete(&self) -> bool {
        self.missing.is_empty() && self.stale.is_empty()
    }
}

/// Everything needed to build a [`HumanCard`], before cross-field validation.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HumanCardDraft {
    /// What the card is about.
    pub subject: EntityRef,
    /// When the card was rendered.
    pub rendered_at_ns: i64,
    /// §5 current state + revision.
    pub state: CardAxis<StateSnapshot>,
    /// §5 strategy package/version/hash.
    pub package: CardAxis<PackageRef>,
    /// §5 scenario id/revision.
    pub scenario: CardAxis<ScenarioRef>,
    /// §5 decision reason.
    pub decision_reason: CardAxis<DecisionReason>,
    /// §5 why-not.
    pub why_not: CardAxis<WhyNot>,
    /// §5 data quality / capability freshness.
    pub data_quality: CardAxis<CapabilityReport>,
    /// §5 capital denial.
    pub capital_denial: CardAxis<CapitalDenials>,
    /// §5 broker order state.
    pub broker_order_state: CardAxis<BrokerOrderStates>,
    /// §5 protection coverage.
    pub protection_coverage: CardAxis<ProtectionCoverage>,
    /// §5 last contiguous feed seq.
    pub last_contiguous_feed_seq: CardAxis<FeedSeq>,
    /// §5 last update (age = render time − observation time).
    pub last_update: CardAxis<ReadModelStamp>,
    /// §5 ReleaseBundle id.
    pub release_bundle_id: ReleaseBundleId,
}

/// The §5 human read model for one entity.
///
/// Fields are private and serde deserialises through [`HumanCard::new`], so a
/// card whose axes contradict its render time cannot arrive from a socket.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "HumanCardDraft")]
pub struct HumanCard {
    subject: EntityRef,
    rendered_at_ns: i64,
    state: CardAxis<StateSnapshot>,
    package: CardAxis<PackageRef>,
    scenario: CardAxis<ScenarioRef>,
    decision_reason: CardAxis<DecisionReason>,
    why_not: CardAxis<WhyNot>,
    data_quality: CardAxis<CapabilityReport>,
    capital_denial: CardAxis<CapitalDenials>,
    broker_order_state: CardAxis<BrokerOrderStates>,
    protection_coverage: CardAxis<ProtectionCoverage>,
    last_contiguous_feed_seq: CardAxis<FeedSeq>,
    last_update: CardAxis<ReadModelStamp>,
    release_bundle_id: ReleaseBundleId,
}

impl TryFrom<HumanCardDraft> for HumanCard {
    type Error = SurfaceError;

    fn try_from(draft: HumanCardDraft) -> Result<HumanCard, SurfaceError> {
        HumanCard::new(draft)
    }
}

impl HumanCard {
    /// Builds a card, checking every axis against the render time.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] for a non-positive `rendered_at_ns`, an
    /// axis observed after the card was rendered, or a stale age that does not
    /// equal `rendered_at_ns - as_of_ns`.
    pub fn new(draft: HumanCardDraft) -> Result<HumanCard, SurfaceError> {
        let rendered_at_ns = positive_ns("human_card.rendered_at_ns", draft.rendered_at_ns)?;
        check_axis("human_card.state", &draft.state, rendered_at_ns)?;
        check_axis("human_card.package", &draft.package, rendered_at_ns)?;
        check_axis("human_card.scenario", &draft.scenario, rendered_at_ns)?;
        check_axis(
            "human_card.decision_reason",
            &draft.decision_reason,
            rendered_at_ns,
        )?;
        check_axis("human_card.why_not", &draft.why_not, rendered_at_ns)?;
        check_axis(
            "human_card.data_quality",
            &draft.data_quality,
            rendered_at_ns,
        )?;
        check_axis(
            "human_card.capital_denial",
            &draft.capital_denial,
            rendered_at_ns,
        )?;
        check_axis(
            "human_card.broker_order_state",
            &draft.broker_order_state,
            rendered_at_ns,
        )?;
        check_axis(
            "human_card.protection_coverage",
            &draft.protection_coverage,
            rendered_at_ns,
        )?;
        check_axis(
            "human_card.last_contiguous_feed_seq",
            &draft.last_contiguous_feed_seq,
            rendered_at_ns,
        )?;
        check_axis("human_card.last_update", &draft.last_update, rendered_at_ns)?;
        Ok(HumanCard {
            subject: draft.subject,
            rendered_at_ns,
            state: draft.state,
            package: draft.package,
            scenario: draft.scenario,
            decision_reason: draft.decision_reason,
            why_not: draft.why_not,
            data_quality: draft.data_quality,
            capital_denial: draft.capital_denial,
            broker_order_state: draft.broker_order_state,
            protection_coverage: draft.protection_coverage,
            last_contiguous_feed_seq: draft.last_contiguous_feed_seq,
            last_update: draft.last_update,
            release_bundle_id: draft.release_bundle_id,
        })
    }

    /// Which axes have no value, and which are stale.
    ///
    /// A `Missing` axis is reported as missing — it is never counted as
    /// present with a default value, which is the whole reason the type has
    /// three shapes instead of an `Option` and a zero.
    pub fn completeness(&self) -> Completeness {
        let axes: [(CardField, bool, bool); 11] = [
            (
                CardField::State,
                self.state.is_missing(),
                self.state.is_stale(),
            ),
            (
                CardField::Package,
                self.package.is_missing(),
                self.package.is_stale(),
            ),
            (
                CardField::Scenario,
                self.scenario.is_missing(),
                self.scenario.is_stale(),
            ),
            (
                CardField::DecisionReason,
                self.decision_reason.is_missing(),
                self.decision_reason.is_stale(),
            ),
            (
                CardField::WhyNot,
                self.why_not.is_missing(),
                self.why_not.is_stale(),
            ),
            (
                CardField::DataQuality,
                self.data_quality.is_missing(),
                self.data_quality.is_stale(),
            ),
            (
                CardField::CapitalDenial,
                self.capital_denial.is_missing(),
                self.capital_denial.is_stale(),
            ),
            (
                CardField::BrokerOrderState,
                self.broker_order_state.is_missing(),
                self.broker_order_state.is_stale(),
            ),
            (
                CardField::ProtectionCoverage,
                self.protection_coverage.is_missing(),
                self.protection_coverage.is_stale(),
            ),
            (
                CardField::LastContiguousFeedSeq,
                self.last_contiguous_feed_seq.is_missing(),
                self.last_contiguous_feed_seq.is_stale(),
            ),
            (
                CardField::LastUpdate,
                self.last_update.is_missing(),
                self.last_update.is_stale(),
            ),
        ];
        Completeness {
            missing: axes
                .iter()
                .filter(|(_, missing, _)| *missing)
                .map(|(field, _, _)| *field)
                .collect(),
            stale: axes
                .iter()
                .filter(|(_, _, stale)| *stale)
                .map(|(field, _, _)| *field)
                .collect(),
        }
    }

    /// The revision a command against this card must carry (IN-0037).
    ///
    /// `None` when the state axis is missing: without a revision there is
    /// nothing for [`crate::command::CommandLedger::intake`] to compare, and
    /// inventing `0` would make every command look current.
    pub fn expected_revision(&self) -> Option<u64> {
        self.state.value().map(StateSnapshot::revision)
    }

    /// Age of the read-model snapshot at render time (§5 "last update age").
    pub fn last_update_age_ns(&self) -> Option<i64> {
        self.last_update
            .as_of_ns()
            .map(|as_of_ns| self.rendered_at_ns - as_of_ns)
    }

    /// What the card is about.
    pub const fn subject(&self) -> &EntityRef {
        &self.subject
    }

    /// When it was rendered.
    pub const fn rendered_at_ns(&self) -> i64 {
        self.rendered_at_ns
    }

    /// §5 current state + revision.
    pub const fn state(&self) -> &CardAxis<StateSnapshot> {
        &self.state
    }

    /// §5 strategy package.
    pub const fn package(&self) -> &CardAxis<PackageRef> {
        &self.package
    }

    /// §5 scenario.
    pub const fn scenario(&self) -> &CardAxis<ScenarioRef> {
        &self.scenario
    }

    /// §5 decision reason.
    pub const fn decision_reason(&self) -> &CardAxis<DecisionReason> {
        &self.decision_reason
    }

    /// §5 why-not.
    pub const fn why_not(&self) -> &CardAxis<WhyNot> {
        &self.why_not
    }

    /// §5 data quality / capability freshness.
    pub const fn data_quality(&self) -> &CardAxis<CapabilityReport> {
        &self.data_quality
    }

    /// §5 capital denial.
    pub const fn capital_denial(&self) -> &CardAxis<CapitalDenials> {
        &self.capital_denial
    }

    /// §5 broker order state.
    pub const fn broker_order_state(&self) -> &CardAxis<BrokerOrderStates> {
        &self.broker_order_state
    }

    /// §5 protection coverage.
    pub const fn protection_coverage(&self) -> &CardAxis<ProtectionCoverage> {
        &self.protection_coverage
    }

    /// §5 last contiguous feed seq.
    pub const fn last_contiguous_feed_seq(&self) -> &CardAxis<FeedSeq> {
        &self.last_contiguous_feed_seq
    }

    /// §5 last read-model update.
    pub const fn last_update(&self) -> &CardAxis<ReadModelStamp> {
        &self.last_update
    }

    /// §5 ReleaseBundle id.
    pub const fn release_bundle_id(&self) -> &ReleaseBundleId {
        &self.release_bundle_id
    }
}
