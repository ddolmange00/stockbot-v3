//! Candidate identity and lifecycle (`STRATEGY.md` §3-5, §4).
//!
//! Candidate state is *not* entry state and *not* order state. Mixing them into
//! one field is the failure this separation exists to prevent.
//!
//! Termination is part of the contract, not a delete: §4 ends a candidate on
//! horizon expiry, structural invalidity or evidence staleness and requires the
//! reason to be durable. Deleting the row would break no-trade provenance and
//! replay; leaving it live would let a consumer reuse a stale candidate. So the
//! lifecycle has one terminal state ([`CandidateState::Closed`]) plus a separate
//! [`CandidateTerminalReason`] vocabulary, which keeps the reason list from
//! inflating the state machine.

use crate::error::DomainError;
use crate::scenario::Horizon;

/// Canonical candidate identity (`STRATEGY.md:151`):
/// `instrument_id + strategy_id/version + structural_scope + horizon +
/// discovery_epoch`.
///
/// Spelled as
/// `{instrument_id}:{strategy_id}@{strategy_version}:{structural_scope}:{horizon}:{discovery_epoch}`,
/// for example
/// `KRX:005930:S04_SWING_BREAKOUT@1.0.0:DAILY_BASE:WEEKS:7`.
///
/// Every element is part of identity, so a different structural scope, horizon
/// or strategy version is a *different* candidate rather than a mutation of the
/// existing one — which is what makes "the same symbol and strategy on a new
/// breakout cycle is a new candidate_id" and "no revive of an expired candidate"
/// true by construction rather than by convention.
///
/// `instrument_id` may itself contain `:` (`KRX:005930`), so the id is parsed
/// from the right; `strategy_id`, `strategy_version` and `structural_scope` may
/// contain neither `:` nor `@`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CandidateId {
    text: String,
    instrument_id: String,
    strategy_id: String,
    strategy_version: String,
    structural_scope: String,
    horizon: Horizon,
    discovery_epoch: u32,
}

/// Rejects a part that is blank or carries one of the two separators.
fn clean_part(value: &str) -> Result<String, DomainError> {
    if value.trim().is_empty() || value.contains(':') || value.contains('@') {
        return Err(DomainError::InvalidCandidateId);
    }
    Ok(value.to_string())
}

impl CandidateId {
    /// Builds an identity from all six elements.
    pub fn new(
        instrument_id: &str,
        strategy_id: &str,
        strategy_version: &str,
        structural_scope: &str,
        horizon: Horizon,
        discovery_epoch: u32,
    ) -> Result<CandidateId, DomainError> {
        if instrument_id.trim().is_empty() {
            return Err(DomainError::InvalidCandidateId);
        }
        let strategy_id = clean_part(strategy_id)?;
        let strategy_version = clean_part(strategy_version)?;
        let structural_scope = clean_part(structural_scope)?;
        let text = format!(
            "{instrument_id}:{strategy_id}@{strategy_version}:{structural_scope}:{}:{discovery_epoch}",
            horizon.code()
        );
        Ok(CandidateId {
            text,
            instrument_id: instrument_id.to_string(),
            strategy_id,
            strategy_version,
            structural_scope,
            horizon,
            discovery_epoch,
        })
    }

    /// Parses a stored or transmitted id, accepting only the canonical spelling.
    pub fn parse(text: &str) -> Result<CandidateId, DomainError> {
        // From the right: epoch, horizon, structural_scope, then the
        // `instrument_id:strategy_id@strategy_version` head.
        let mut parts = text.rsplitn(4, ':');
        let epoch = parts.next().ok_or(DomainError::InvalidCandidateId)?;
        let horizon = parts.next().ok_or(DomainError::InvalidCandidateId)?;
        let structural_scope = parts.next().ok_or(DomainError::InvalidCandidateId)?;
        let head = parts.next().ok_or(DomainError::InvalidCandidateId)?;

        let (instrument_and_strategy, strategy_version) = head
            .rsplit_once('@')
            .ok_or(DomainError::InvalidCandidateId)?;
        let (instrument_id, strategy_id) = instrument_and_strategy
            .rsplit_once(':')
            .ok_or(DomainError::InvalidCandidateId)?;

        let discovery_epoch: u32 = epoch.parse().map_err(|_| DomainError::InvalidCandidateId)?;
        let horizon = Horizon::from_code(horizon).map_err(|_| DomainError::InvalidCandidateId)?;

        let rebuilt = CandidateId::new(
            instrument_id,
            strategy_id,
            strategy_version,
            structural_scope,
            horizon,
            discovery_epoch,
        )?;
        if rebuilt.text != text {
            // Rejects "007" style epochs and other non-canonical spellings.
            return Err(DomainError::InvalidCandidateId);
        }
        Ok(rebuilt)
    }

    /// The canonical id string.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Permanent instrument identity.
    pub fn instrument_id(&self) -> &str {
        &self.instrument_id
    }

    /// Strategy that discovered it.
    pub fn strategy_id(&self) -> &str {
        &self.strategy_id
    }

    /// Version of that strategy. A new version discovers new candidates.
    pub fn strategy_version(&self) -> &str {
        &self.strategy_version
    }

    /// Structural scope the discovery was made in (which base, which level set).
    pub fn structural_scope(&self) -> &str {
        &self.structural_scope
    }

    /// Intended horizon.
    pub const fn horizon(&self) -> Horizon {
        self.horizon
    }

    /// Discovery epoch. A new epoch is a new candidate, never a revival.
    pub const fn discovery_epoch(&self) -> u32 {
        self.discovery_epoch
    }
}

impl TryFrom<String> for CandidateId {
    type Error = DomainError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        CandidateId::parse(&value)
    }
}

impl From<CandidateId> for String {
    fn from(id: CandidateId) -> String {
        id.text
    }
}

impl core::fmt::Display for CandidateId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.text)
    }
}

code_enum! {
    /// Candidate registry lifecycle. Forward only, with one terminal state.
    pub enum CandidateState {
        /// Discovery produced a hit.
        Discovered => "DISCOVERED",
        /// Under observation, not yet a scenario.
        Observing => "OBSERVING",
        /// A scenario exists; entry takes over from here.
        ScenarioReady => "SCENARIO_READY",
        /// Ended. The reason lives in [`CandidateTerminalReason`].
        Closed => "CLOSED",
    }
}

code_enum! {
    /// Why a candidate ended (`STRATEGY.md` §4).
    ///
    /// Kept out of [`CandidateState`] so that adding a reason never adds a state
    /// that consumers must handle in their transition tables.
    pub enum CandidateTerminalReason {
        /// The declared scenario horizon ran out; no retroactive extension.
        HorizonExpired => "HORIZON_EXPIRED",
        /// The structure the discovery relied on is gone.
        StructureLost => "STRUCTURE_LOST",
        /// The supporting evidence aged past its freshness contract.
        EvidenceStale => "EVIDENCE_STALE",
        /// The thesis itself was contradicted.
        ThesisInvalidated => "THESIS_INVALIDATED",
        /// Demoted below the grade that justified watching it.
        GradeDemoted => "GRADE_DEMOTED",
        /// Replaced by a newer candidate for the same opportunity.
        Superseded => "SUPERSEDED",
        /// Its position was entered and has closed — on a raised stop, an early
        /// exit, a disclosure, a human — so the opportunity was taken and is
        /// over; a new discovery of the same pair is a new candidate (review C
        /// X1, lead 46 2026-10-13; `runtime.sqlite` generation 22).
        LotClosed => "LOT_CLOSED",
    }
}

impl CandidateState {
    /// `CLOSED` accepts no further transition.
    pub const fn is_terminal(self) -> bool {
        matches!(self, CandidateState::Closed)
    }

    /// One step forward, or close from any live state.
    ///
    /// No skipping, no rewind, no self-loop, and nothing at all out of `CLOSED`:
    /// re-opening a closed candidate is exactly the revive that §3-5 forbids.
    pub const fn can_transition(self, to: CandidateState) -> bool {
        matches!(
            (self, to),
            (CandidateState::Discovered, CandidateState::Observing)
                | (CandidateState::Observing, CandidateState::ScenarioReady)
                | (CandidateState::Discovered, CandidateState::Closed)
                | (CandidateState::Observing, CandidateState::Closed)
                | (CandidateState::ScenarioReady, CandidateState::Closed)
        )
    }

    /// Rejects an illegal transition instead of silently ignoring it.
    pub fn transition(self, to: CandidateState) -> Result<CandidateState, DomainError> {
        if self.can_transition(to) {
            Ok(to)
        } else {
            Err(DomainError::InvalidTransition)
        }
    }
}
