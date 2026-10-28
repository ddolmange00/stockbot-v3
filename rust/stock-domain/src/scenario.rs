//! Scenario envelope — one shape for every weapon (`STRATEGY.md` §3-5, §4).
//!
//! `STRATEGY.md:195`: a scenario is an immutable, versioned object carrying
//! `scenario_id · revision · originating candidate_id · horizon · 좌표 6축 ·
//! policy_version`, and strengthen/weaken/invalidate are recorded as revision
//! events ([`ScenarioRevisionKind`]) rather than overwrites. A position entered
//! on rev1 keeps `originating_scenario_revision = 1` forever, so today's
//! scenario can never be backdated over yesterday's decision.
//!
//! `STRATEGY.md:187` names the six coordinates: **entry · stop · target ·
//! invalidation (price + vocabulary) · wait label · expiry**, all decidable
//! before entry. Five of them live in [`ScenarioCoordinates`]; the invalidation
//! axis is [`ScenarioEnvelope::invalidation`], because it is a list of typed
//! clauses rather than a single price and the rest of the system already reads
//! it there.

use crate::candidate::CandidateId;
use crate::error::DomainError;
use crate::numeric::Price;

code_enum! {
    /// Intended holding horizon.
    pub enum Horizon {
        /// Within one session.
        Intraday => "INTRADAY",
        /// Days.
        Days => "DAYS",
        /// Weeks.
        Weeks => "WEEKS",
        /// Months (ACCUMULATE territory).
        Months => "MONTHS",
    }
}

code_enum! {
    /// Why a new scenario revision exists (`STRATEGY.md:195`).
    ///
    /// A revision is appended, never an overwrite: the previous judgement stays
    /// readable so a position pinned to it can still be explained.
    pub enum ScenarioRevisionKind {
        /// New evidence supports the thesis.
        Strengthened => "SCENARIO_STRENGTHENED",
        /// Evidence erodes but the thesis stands.
        Weakened => "SCENARIO_WEAKENED",
        /// The thesis is dead; no further entry on this scenario.
        Invalidated => "SCENARIO_INVALIDATED",
    }
}

code_enum! {
    /// What kind of fact invalidates the scenario.
    pub enum InvalidationKind {
        /// Structural price stop.
        PriceStop => "PRICE_STOP",
        /// The thesis itself is contradicted.
        Thesis => "THESIS",
        /// The capital / accumulation plan no longer holds.
        CapitalPlan => "CAPITAL_PLAN",
        /// Listing, coverage or data validity failed.
        DataValidity => "DATA_VALIDITY",
    }
}

/// One invalidation clause.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Invalidation {
    /// Which axis invalidates.
    pub kind: InvalidationKind,
    /// Machine-checkable specification owned by the strategy package.
    pub spec: String,
}

/// Five of the six scenario coordinates (`STRATEGY.md:187`); the sixth,
/// invalidation, is [`ScenarioEnvelope::invalidation`] — plus, when the
/// scenario factory has one, the price of that sixth axis: the setup's
/// structural level ([`ScenarioCoordinates::structure_floor`]).
///
/// All of them must be decidable *before* entry, which is what makes a scenario
/// queueable at all. `target` may be absent (trail mode) and `stop` may be
/// absent (ACCUMULATE has no price stop) — but an absent stop shifts the burden
/// onto the invalidation clauses, which [`ScenarioEnvelope::new`] enforces.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ScenarioCoordinatesWire")]
pub struct ScenarioCoordinates {
    entry: Price,
    stop: Option<Price>,
    target: Option<Price>,
    wait_label: String,
    expiry_at_ns: i64,
    /// Absent from the document when absent, so every revision written before
    /// the field existed reads and writes exactly as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    structure_floor: Option<Price>,
    /// STR-32 `PB-PULL`: the ladder's legs below the entry on evidence bands,
    /// fixed at discovery ([`ScenarioCoordinates::with_ladder_legs`]). Absent
    /// from the document when empty, as `structure_floor`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    ladder_legs: Vec<Price>,
    /// STR-32 `PB-MOM`: when the anchor's trigger bar completed (UTC ns) —
    /// the bar the entry may fire on. Absent from the document when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    anchor_observed_at_ns: Option<i64>,
    /// TRADING-PIPELINE §7-3 (lead 46 2026-10-13): a support scenario that replaced the pair's
    /// own playbook ([`SupportRevision`]). Absent from the document when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    support: Option<SupportRevision>,
}

/// A support scenario (TRADING-PIPELINE §7-3, 정민님 §19 ⑥ and lead 46 L2, approved 2026-10-13):
/// the pair is traded as a pullback to a support band — its own playbook and trigger timing set
/// aside for `playbook` on `timing` — because its breakout structure needed a deeper `X`
/// (`SCENARIO_BREAKOUT_TO_SUPPORT`, at the attach) or its `X` broke on a D1 close before any
/// entry (`SCENARIO_NEXT_SUPPORT`, a revision). The codes are the strategy crate's
/// (`stock_strategy::playbook::Playbook::code`, `Timing::code`); `from_entry` is the `E` of the
/// definition it came from (the provenance: "found as a breakout, entered as a support"), and
/// `depth` the support revisions so far (recorded only).
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SupportRevision {
    /// `SCENARIO_BREAKOUT_TO_SUPPORT` or `SCENARIO_NEXT_SUPPORT`.
    pub cause: String,
    /// The playbook the scenario is traded by (`PB_PULL`).
    pub playbook: String,
    /// The trigger timing (`T4_LIMIT_AT_LINE`).
    pub timing: String,
    /// The `E` of the scenario definition it came from.
    pub from_entry: Price,
    /// Support revisions so far, 1 the first.
    pub depth: u32,
}

impl SupportRevision {
    /// The cause at the attach: the breakout structure needed a deeper `X`.
    pub const BREAKOUT_TO_SUPPORT: &'static str = "SCENARIO_BREAKOUT_TO_SUPPORT";
    /// The cause of a revision: `X` broke on a D1 close before any entry.
    pub const NEXT_SUPPORT: &'static str = "SCENARIO_NEXT_SUPPORT";
    /// 2026-10-28: a breakout pair before its breakout, entered by a resting limit inside its base
    /// under the pivot (`from_entry`) — the pre-breakout entry (PB-BRK on T4).
    pub const PRE_BREAKOUT: &'static str = "SCENARIO_PRE_BREAKOUT";

    /// Whether the scenario moved the entry to a support band (`SCENARIO_BREAKOUT_TO_SUPPORT`,
    /// `SCENARIO_NEXT_SUPPORT`) — not the pair's own pre-breakout line (`SCENARIO_PRE_BREAKOUT`),
    /// which is the pair's first scenario: its breakout revision, its restated basis and its next
    /// support read it as the pair's own, over its pivot ([`ScenarioCoordinates::breakout_line`]).
    pub fn is_band(&self) -> bool {
        self.cause != Self::PRE_BREAKOUT
    }
}

/// Untrusted on-the-wire shape of [`ScenarioCoordinates`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ScenarioCoordinatesWire {
    entry: Price,
    stop: Option<Price>,
    target: Option<Price>,
    wait_label: String,
    expiry_at_ns: i64,
    #[serde(default)]
    structure_floor: Option<Price>,
    #[serde(default)]
    ladder_legs: Vec<Price>,
    #[serde(default)]
    anchor_observed_at_ns: Option<i64>,
    #[serde(default)]
    support: Option<SupportRevision>,
}

impl TryFrom<ScenarioCoordinatesWire> for ScenarioCoordinates {
    type Error = DomainError;

    fn try_from(wire: ScenarioCoordinatesWire) -> Result<Self, Self::Error> {
        let coordinates = ScenarioCoordinates::new(
            wire.entry,
            wire.stop,
            wire.target,
            wire.wait_label,
            wire.expiry_at_ns,
        )?;
        let coordinates = match wire.structure_floor {
            None => coordinates,
            Some(floor) => coordinates.with_structure_floor(floor)?,
        };
        let coordinates = if wire.ladder_legs.is_empty() {
            coordinates
        } else {
            coordinates.with_ladder_legs(wire.ladder_legs)?
        };
        let coordinates = match wire.anchor_observed_at_ns {
            None => coordinates,
            Some(at) => coordinates.with_anchor_observed_at_ns(at)?,
        };
        match wire.support {
            None => Ok(coordinates),
            Some(support) => coordinates.with_support(support),
        }
    }
}

fn positive_price(field: &str, price: Price) -> Result<Price, DomainError> {
    if price.raw() <= 0 {
        return Err(DomainError::InvalidField {
            field: field.to_string(),
            reason: "must be greater than zero".to_string(),
        });
    }
    Ok(price)
}

impl ScenarioCoordinates {
    /// Builds validated coordinates.
    ///
    /// A zero or negative price is not a "missing" coordinate — it is a broken
    /// one, and it would size a position against a nonsensical distance. Absence
    /// is expressed by `None`.
    pub fn new(
        entry: Price,
        stop: Option<Price>,
        target: Option<Price>,
        wait_label: String,
        expiry_at_ns: i64,
    ) -> Result<ScenarioCoordinates, DomainError> {
        let entry = positive_price("scenario.coordinates.entry", entry)?;
        let stop = stop
            .map(|price| positive_price("scenario.coordinates.stop", price))
            .transpose()?;
        let target = target
            .map(|price| positive_price("scenario.coordinates.target", price))
            .transpose()?;
        if wait_label.trim().is_empty() {
            return Err(DomainError::InvalidField {
                field: "scenario.coordinates.wait_label".to_string(),
                reason: "must not be blank".to_string(),
            });
        }
        if expiry_at_ns <= 0 {
            return Err(DomainError::InvalidField {
                field: "scenario.coordinates.expiry_at_ns".to_string(),
                reason: "must be a positive timestamp".to_string(),
            });
        }
        Ok(ScenarioCoordinates {
            entry,
            stop,
            target,
            wait_label,
            expiry_at_ns,
            structure_floor: None,
            ladder_legs: Vec::new(),
            anchor_observed_at_ns: None,
            support: None,
        })
    }

    /// The same coordinates with a `PB-MOM` anchor's trigger-bar completion
    /// (positive). Fixed before entry like every coordinate.
    pub fn with_anchor_observed_at_ns(self, at: i64) -> Result<ScenarioCoordinates, DomainError> {
        if at <= 0 {
            return Err(DomainError::InvalidField {
                field: "scenario.coordinates.anchor_observed_at_ns".to_string(),
                reason: "must be a positive timestamp".to_string(),
            });
        }
        Ok(ScenarioCoordinates {
            anchor_observed_at_ns: Some(at),
            ..self
        })
    }

    /// The same coordinates as a support scenario ([`SupportRevision`]): its cause one of the
    /// two, its codes non-blank, its definition's `E` positive and its depth at least 1.
    pub fn with_support(
        self,
        support: SupportRevision,
    ) -> Result<ScenarioCoordinates, DomainError> {
        let refuse = |reason: &str| DomainError::InvalidField {
            field: "scenario.coordinates.support".to_string(),
            reason: reason.to_string(),
        };
        if support.cause != SupportRevision::BREAKOUT_TO_SUPPORT
            && support.cause != SupportRevision::NEXT_SUPPORT
            && support.cause != SupportRevision::PRE_BREAKOUT
        {
            return Err(refuse("an unknown cause"));
        }
        if support.playbook.trim().is_empty() || support.timing.trim().is_empty() {
            return Err(refuse("the playbook and the timing are named"));
        }
        if support.depth == 0 {
            return Err(refuse("the depth counts from 1"));
        }
        positive_price(
            "scenario.coordinates.support.from_entry",
            support.from_entry,
        )?;
        Ok(ScenarioCoordinates {
            support: Some(support),
            ..self
        })
    }

    /// The support scenario this is ([`SupportRevision`]); `None` for the pair's own.
    pub const fn support(&self) -> Option<&SupportRevision> {
        self.support.as_ref()
    }

    /// The line a breakout of this scenario is confirmed over: a pre-breakout scenario's pivot
    /// (`support.from_entry`, 2026-10-28 — its `E` rests inside the base under it), else `E`.
    pub fn breakout_line(&self) -> Price {
        match &self.support {
            Some(support) if !support.is_band() => support.from_entry,
            _ => self.entry,
        }
    }

    /// The `PB-MOM` anchor's trigger-bar completion; `None` for every other
    /// scenario.
    pub const fn anchor_observed_at_ns(&self) -> Option<i64> {
        self.anchor_observed_at_ns
    }

    /// The same coordinates with the setup's structural level: the price the
    /// stop hangs from (`STRATEGY.md` §4 "stop 소유" — the base low, the ORB
    /// low, the support zone's low) and the baseline of the structure-break
    /// invalidation (§4 무효화 어휘, `structure_break_intraday` 기준선 = 셋업
    /// 구조 레벨). Decided before entry like every coordinate; a position
    /// opened on the scenario freezes it (§7-1 ③.42 역신호, ① 선제손절).
    ///
    /// It is positive and, when the scenario has a stop, strictly above it —
    /// a structure at or under the stop could never break before the stop
    /// does. It may sit at or a fraction of a tick above the entry (a breakout
    /// level rounded down onto the tick grid); whoever freezes it decides
    /// against the price actually paid.
    pub fn with_structure_floor(self, floor: Price) -> Result<ScenarioCoordinates, DomainError> {
        let floor = positive_price("scenario.coordinates.structure_floor", floor)?;
        if let Some(stop) = self.stop {
            let scale = stop.scale().max(floor.scale());
            if stop.normalize_to(scale)?.raw() >= floor.normalize_to(scale)?.raw() {
                return Err(DomainError::InvalidField {
                    field: "scenario.coordinates.structure_floor".to_string(),
                    reason: "must be above the stop".to_string(),
                });
            }
        }
        Ok(ScenarioCoordinates {
            structure_floor: Some(floor),
            ..self
        })
    }

    /// The same coordinates with a laddered pullback's legs below the entry
    /// (STR-32 §2 `PB-PULL`, `SETUP_SCENARIO_FACTORY_V2`): one or two prices,
    /// strictly descending, each strictly below the entry and strictly above
    /// the structure floor `X` — which must be set first — so above the stop
    /// too. Fixed before entry like every coordinate.
    pub fn with_ladder_legs(self, legs: Vec<Price>) -> Result<ScenarioCoordinates, DomainError> {
        let refuse = |reason: &str| DomainError::InvalidField {
            field: "scenario.coordinates.ladder_legs".to_string(),
            reason: reason.to_string(),
        };
        let Some(floor) = self.structure_floor else {
            return Err(refuse("need the structure floor"));
        };
        if legs.is_empty() || legs.len() > 2 {
            return Err(refuse("must hold one or two legs"));
        }
        let mut above = self.entry;
        for leg in &legs {
            let leg = positive_price("scenario.coordinates.ladder_legs", *leg)?;
            let scale = leg.scale().max(above.scale()).max(floor.scale());
            let raw = leg.normalize_to(scale)?.raw();
            if raw >= above.normalize_to(scale)?.raw() {
                return Err(refuse("must descend strictly from the entry"));
            }
            if raw <= floor.normalize_to(scale)?.raw() {
                return Err(refuse("must lie above the structure floor"));
            }
            above = leg;
        }
        Ok(ScenarioCoordinates {
            ladder_legs: legs,
            ..self
        })
    }

    /// The ladder's legs below the entry ([`ScenarioCoordinates::with_ladder_legs`]);
    /// empty when the factory chose none (the planner's setup geometry then).
    pub fn ladder_legs(&self) -> &[Price] {
        &self.ladder_legs
    }

    /// Planned entry price.
    pub const fn entry(&self) -> Price {
        self.entry
    }

    /// Structural stop; `None` for ACCUMULATE.
    pub const fn stop(&self) -> Option<Price> {
        self.stop
    }

    /// Target; `None` in trail mode.
    pub const fn target(&self) -> Option<Price> {
        self.target
    }

    /// What the scenario is waiting for.
    pub fn wait_label(&self) -> &str {
        &self.wait_label
    }

    /// When the scenario expires (ns since unix epoch).
    pub const fn expiry_at_ns(&self) -> i64 {
        self.expiry_at_ns
    }

    /// The setup's structural level ([`ScenarioCoordinates::with_structure_floor`]);
    /// `None` when the scenario's factory states none.
    pub const fn structure_floor(&self) -> Option<Price> {
        self.structure_floor
    }
}

/// Common scenario envelope. Weapons compose policies into it instead of
/// subclassing it.
///
/// Fields are private and serde routes through [`ScenarioEnvelope::new`], so an
/// envelope that violates an invariant cannot exist — not from a struct literal,
/// not from a stored JSON revision.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ScenarioEnvelopeWire")]
pub struct ScenarioEnvelope {
    scenario_id: String,
    revision: u32,
    candidate_id: CandidateId,
    horizon: Horizon,
    market_sentence: String,
    entry_opportunities: Vec<String>,
    coordinates: ScenarioCoordinates,
    invalidation: Vec<Invalidation>,
    policy_version: String,
    policy_refs: Vec<String>,
}

/// Untrusted on-the-wire shape of [`ScenarioEnvelope`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ScenarioEnvelopeWire {
    scenario_id: String,
    revision: u32,
    candidate_id: CandidateId,
    horizon: Horizon,
    market_sentence: String,
    entry_opportunities: Vec<String>,
    coordinates: ScenarioCoordinates,
    invalidation: Vec<Invalidation>,
    policy_version: String,
    policy_refs: Vec<String>,
}

impl TryFrom<ScenarioEnvelopeWire> for ScenarioEnvelope {
    type Error = DomainError;

    fn try_from(wire: ScenarioEnvelopeWire) -> Result<Self, Self::Error> {
        ScenarioEnvelope::new(
            wire.scenario_id,
            wire.revision,
            wire.candidate_id,
            wire.horizon,
            wire.market_sentence,
            wire.entry_opportunities,
            wire.coordinates,
            wire.invalidation,
            wire.policy_version,
            wire.policy_refs,
        )
    }
}

impl ScenarioEnvelope {
    /// Builds a validated envelope.
    ///
    /// Invariants:
    ///
    /// * at least one invalidation clause — `price_stop: NONE` is legal, "no
    ///   invalidation at all" is not;
    /// * if the coordinates carry no stop, at least one clause must be something
    ///   other than `PRICE_STOP`, otherwise the scenario invalidates on nothing;
    /// * `policy_version` is present, because a revision that cannot say which
    ///   policy produced it cannot be replayed.
    ///
    /// The ten parameters are the envelope's own versioned identity, narrative,
    /// coordinates and policy lists; bundling them further would hide the
    /// contract that `strategy_package.v1.json` mirrors field for field.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        scenario_id: String,
        revision: u32,
        candidate_id: CandidateId,
        horizon: Horizon,
        market_sentence: String,
        entry_opportunities: Vec<String>,
        coordinates: ScenarioCoordinates,
        invalidation: Vec<Invalidation>,
        policy_version: String,
        policy_refs: Vec<String>,
    ) -> Result<ScenarioEnvelope, DomainError> {
        if invalidation.is_empty() {
            return Err(DomainError::EmptyInvalidation);
        }
        if invalidation
            .iter()
            .any(|clause| clause.spec.trim().is_empty())
        {
            // A clause with no specification can never be evaluated, so it would
            // satisfy the >= 1 rule while invalidating nothing.
            return Err(DomainError::MissingField(
                "scenario.invalidation.spec".to_string(),
            ));
        }
        if coordinates.stop().is_none()
            && !invalidation
                .iter()
                .any(|clause| clause.kind != InvalidationKind::PriceStop)
        {
            return Err(DomainError::InvalidField {
                field: "scenario.invalidation".to_string(),
                reason: "without a price stop at least one non-PRICE_STOP clause is required"
                    .to_string(),
            });
        }
        if policy_version.trim().is_empty() {
            return Err(DomainError::MissingField(
                "scenario.policy_version".to_string(),
            ));
        }
        Ok(ScenarioEnvelope {
            scenario_id,
            revision,
            candidate_id,
            horizon,
            market_sentence,
            entry_opportunities,
            coordinates,
            invalidation,
            policy_version,
            policy_refs,
        })
    }

    /// Logical opportunity id, stable across revisions.
    pub fn scenario_id(&self) -> &str {
        &self.scenario_id
    }

    /// Immutable revision number of this judgement.
    pub const fn revision(&self) -> u32 {
        self.revision
    }

    /// Candidate this scenario was built from.
    pub const fn candidate_id(&self) -> &CandidateId {
        &self.candidate_id
    }

    /// Intended horizon.
    pub const fn horizon(&self) -> Horizon {
        self.horizon
    }

    /// Market sentence (grammar of `STRATEGY.md` §3-5).
    pub fn market_sentence(&self) -> &str {
        &self.market_sentence
    }

    /// Declared entry opportunities.
    pub fn entry_opportunities(&self) -> &[String] {
        &self.entry_opportunities
    }

    /// Entry / stop / target / wait label / expiry.
    pub const fn coordinates(&self) -> &ScenarioCoordinates {
        &self.coordinates
    }

    /// The invalidation axis. At least one clause, always.
    pub fn invalidation(&self) -> &[Invalidation] {
        &self.invalidation
    }

    /// Version of the policy set that produced this revision.
    pub fn policy_version(&self) -> &str {
        &self.policy_version
    }

    /// References into the typed policy library.
    pub fn policy_refs(&self) -> &[String] {
        &self.policy_refs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-10-28: a pre-breakout scenario is the pair's own (no support band) and a breakout of
    /// it is confirmed over its pivot (`from_entry`), not over its `E` inside the base; a support
    /// band's scenario and the pair's plain one break out over `E`.
    #[test]
    fn a_pre_breakout_scenario_breaks_out_over_its_pivot() {
        let price = |raw: i64| Price::new(raw, 0).expect("a price");
        let plain = ScenarioCoordinates::new(
            price(49_100),
            Some(price(47_600)),
            None,
            "setup_entry_line".to_owned(),
            1,
        )
        .expect("coordinates");
        assert_eq!(plain.breakout_line(), price(49_100));
        let revision = |cause: &str| SupportRevision {
            cause: cause.to_owned(),
            playbook: "PB_BRK".to_owned(),
            timing: "T4_LIMIT_AT_LINE".to_owned(),
            from_entry: price(50_100),
            depth: 1,
        };
        let pre = plain
            .clone()
            .with_support(revision(SupportRevision::PRE_BREAKOUT))
            .expect("a pre-breakout scenario");
        assert!(!pre.support().expect("its revision").is_band());
        assert_eq!(pre.breakout_line(), price(50_100));
        let band = plain
            .with_support(revision(SupportRevision::BREAKOUT_TO_SUPPORT))
            .expect("a support scenario");
        assert!(band.support().expect("its revision").is_band());
        assert_eq!(band.breakout_line(), price(49_100));
    }
}
