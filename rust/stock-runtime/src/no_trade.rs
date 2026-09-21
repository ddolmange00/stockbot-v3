//! No-Trade memory (`plan/impl/IMP-70-VALIDATION.md` §15, `STRATEGY.md` §11
//! *No-Trade 반사실 기억*).
//!
//! Every other module of this crate records what the engine **did**. This one
//! records what it did not do, because §15 asks for exactly one thing:
//!
//! > 미진입도 forward outcome을 나중에 연구할 수 있게 timestamp/evidence 보존.
//!
//! Two words in that sentence are the whole design. *Timestamp* — a refusal
//! with no instant cannot be joined to any forward window, so it answers no
//! research question. *Evidence* — a refusal with no reference to what was
//! seen is an opinion, and `STRATEGY.md` §11 bans opinions from this record:
//! *UI/LLM 은 설명할 뿐 이유를 창작하지 않는다*.
//!
//! The reason vocabulary is [`NoTradeReason`], §15's eight stable reasons, and
//! this enum is the **source of truth for those eight strings**. The shadow
//! comparison in `stock-execution` carries them as
//! `DecisionSide::why_not: Vec<String>` and compares them as an ordered
//! sequence without knowing what any of them mean; nothing over there may mint
//! a ninth code. [`NoTradeRecord::why_not`] produces that sequence and
//! [`NoTradeReason::from_code`] reads it back, so the two crates cannot drift
//! into two vocabularies.
//!
//! The forward outcome is deliberately not a constructor argument.
//! `STRATEGY.md` §11 puts it plainly — *outcome label 은 나중에 별도 생성("왜 안
//! 샀냐" 회고의 hindsight 과적합 차단)* — so it arrives through
//! [`NoTradeMemory::attach_forward_outcome`], only strictly after the decision
//! instant, and only once. A second attach is refused rather than overwriting
//! the first: a label that can be rewritten is a label that was chosen after
//! seeing which answer was convenient.
//!
//! [`NoTradeMemory`] is append-only in the same sense as [`crate::holdout`]:
//! there is no `remove`, no `clear` and no `&mut` reaching a recorded row. The
//! only mutation a recorded row admits is the one-shot forward outcome above.
//! Re-recording an identical row is idempotent (a restart replay must produce
//! the same memory as a continuous run); re-recording a *different* row under
//! the same key is [`TrialError::NoTradeContradiction`], with the disagreeing
//! axis named.
//!
//! The package pin is *bound* to the candidate rather than stored beside it:
//! `STRATEGY.md` §3-5 makes `strategy_id` + `version` the package identity, and
//! a candidate id already carries both, so a pin naming any other package is
//! refused — otherwise one package's refusal would be readable as another's.
//!
//! Purity matches the rest of the crate: no clock, no I/O, no floating point.
//! Every instant is an `i64` argument, never a reading.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use stock_domain::candidate::CandidateId;
use stock_domain::instrument::InstrumentId;
use stock_domain::quality::Quality;
use stock_domain::time::Pit4;

use crate::error::TrialError;
use crate::trial::{PackagePin, PackagePinWire};

/// Rejects a blank or whitespace-only value.
///
/// The same rule `trial::non_blank` and `holdout::non_blank` apply, restated
/// because both copies are module-private and this module may not widen
/// another module's surface. The error type and the message are identical, so
/// the three cannot drift into different notions of "blank".
fn non_blank(field: &str, value: String) -> Result<String, TrialError> {
    if value.trim().is_empty() {
        return Err(TrialError::invalid(field, "must not be blank"));
    }
    Ok(value)
}

// ── reason vocabulary ────────────────────────────────────────────────────────

/// One of `IMP-70` §15's eight stable no-trade reasons.
///
/// This enum owns the eight contract strings. They are stable in the same
/// sense as every other `code()` in the workspace: a stored record, a shadow
/// comparison and a research query all bind to the string, so a rename is a
/// contract change and not a refactor.
///
/// The list is closed. A refusal that fits none of the eight is not given a
/// ninth code here — it is a gap in §15 to be raised, because an `OTHER`
/// bucket would absorb exactly the refusals nobody understands yet.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum NoTradeReason {
    /// The data needed to decide was not usable at decision time — stale,
    /// missing, conflicted. The evidence axis is
    /// [`NoTradeRecord::data_quality`].
    #[serde(rename = "DATA_NOT_READY")]
    DataNotReady,
    /// The candidate did not belong to the family the package trades.
    #[serde(rename = "FAMILY_MISMATCH")]
    FamilyMismatch,
    /// The entry condition never fired: the setup stayed a setup.
    #[serde(rename = "ENTRY_NOT_TRIGGERED")]
    EntryNotTriggered,
    /// A safety gate refused — kill switch, risk governor, a protective rule.
    #[serde(rename = "SAFETY_DENY")]
    SafetyDeny,
    /// Capital was not granted: the strategy would have entered, the account
    /// had nothing to give it.
    #[serde(rename = "CAPITAL_DENY")]
    CapitalDeny,
    /// Liquidity or spread made the intended size untradeable.
    #[serde(rename = "LIQUIDITY_DENY")]
    LiquidityDeny,
    /// The candidate's own validity window closed before entry.
    #[serde(rename = "EXPIRED")]
    Expired,
    /// Capital went to another candidate that was ranked ahead of this one.
    #[serde(rename = "COMPETING_OPPORTUNITY")]
    CompetingOpportunity,
}

impl NoTradeReason {
    /// Every reason, in `IMP-70` §15 declaration order.
    ///
    /// The order is part of the contract: reports and goldens iterate `ALL`,
    /// so a reordering would silently renumber every stored aggregate.
    pub const ALL: [NoTradeReason; 8] = [
        NoTradeReason::DataNotReady,
        NoTradeReason::FamilyMismatch,
        NoTradeReason::EntryNotTriggered,
        NoTradeReason::SafetyDeny,
        NoTradeReason::CapitalDeny,
        NoTradeReason::LiquidityDeny,
        NoTradeReason::Expired,
        NoTradeReason::CompetingOpportunity,
    ];

    /// Stable contract string. This crate is where it is defined.
    pub const fn code(self) -> &'static str {
        match self {
            NoTradeReason::DataNotReady => "DATA_NOT_READY",
            NoTradeReason::FamilyMismatch => "FAMILY_MISMATCH",
            NoTradeReason::EntryNotTriggered => "ENTRY_NOT_TRIGGERED",
            NoTradeReason::SafetyDeny => "SAFETY_DENY",
            NoTradeReason::CapitalDeny => "CAPITAL_DENY",
            NoTradeReason::LiquidityDeny => "LIQUIDITY_DENY",
            NoTradeReason::Expired => "EXPIRED",
            NoTradeReason::CompetingOpportunity => "COMPETING_OPPORTUNITY",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    ///
    /// # Errors
    ///
    /// [`TrialError::UnknownCode`] for a string that names no reason.
    pub fn from_code(code: &str) -> Result<NoTradeReason, TrialError> {
        NoTradeReason::ALL
            .into_iter()
            .find(|reason| reason.code() == code)
            .ok_or_else(|| TrialError::UnknownCode(code.to_string()))
    }
}

impl core::fmt::Display for NoTradeReason {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

// ── forward outcome ──────────────────────────────────────────────────────────

/// Basis points in one R, the unit [`ForwardOutcome::r_multiple_bp`] counts in.
///
/// `STRATEGY.md` §11 makes net R the primary SWING metric; §15 does not fix a
/// unit for the counterfactual, so it is fixed here in integer basis points
/// rather than left to each caller. `+1R` is `10_000`, `-0.5R` is `-5_000`.
/// Integer because `IMP-CODE-RULES` §3 keeps `f64` out of anything that is
/// later summed into a performance statement.
pub const R_MULTIPLE_BP_PER_R: i64 = 10_000;

/// Untrusted on-the-wire shape of [`ForwardOutcome`]; only reachable through
/// `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ForwardOutcomeWire {
    observed_at_ns: i64,
    r_multiple_bp: i64,
    source_ref: String,
}

impl TryFrom<ForwardOutcomeWire> for ForwardOutcome {
    type Error = TrialError;

    fn try_from(wire: ForwardOutcomeWire) -> Result<Self, Self::Error> {
        ForwardOutcome::new(wire.observed_at_ns, wire.r_multiple_bp, wire.source_ref)
    }
}

/// What the market did after a refusal (`IMP-70` §15 *forward outcome*).
///
/// This is the counterfactual, not a trade: no fills, no fees, no position.
/// `r_multiple_bp` is what the refused plan **would** have returned under the
/// replay's own fill assumptions, and `source_ref` is where that computation
/// is recorded — required, so that the number can be re-derived rather than
/// believed.
///
/// The outcome carries no link back to the decision: whether it is late enough
/// to be a *forward* outcome is a property of the pair, and that is checked
/// where the pair exists ([`NoTradeRecord::with_forward_outcome`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ForwardOutcomeWire")]
pub struct ForwardOutcome {
    observed_at_ns: i64,
    r_multiple_bp: i64,
    source_ref: String,
}

impl ForwardOutcome {
    /// The one construction path.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] for a blank `source_ref`.
    pub fn new(
        observed_at_ns: i64,
        r_multiple_bp: i64,
        source_ref: impl Into<String>,
    ) -> Result<ForwardOutcome, TrialError> {
        Ok(ForwardOutcome {
            observed_at_ns,
            r_multiple_bp,
            source_ref: non_blank("forward_outcome.source_ref", source_ref.into())?,
        })
    }

    /// When the forward window was read.
    pub const fn observed_at_ns(&self) -> i64 {
        self.observed_at_ns
    }

    /// Counterfactual return in basis points of R ([`R_MULTIPLE_BP_PER_R`]).
    pub const fn r_multiple_bp(&self) -> i64 {
        self.r_multiple_bp
    }

    /// Where the computation behind `r_multiple_bp` is recorded.
    pub fn source_ref(&self) -> &str {
        &self.source_ref
    }
}

// ── record identity ──────────────────────────────────────────────────────────

/// What makes one no-trade record one row: the candidate and the instant it
/// was refused.
///
/// The instant is `Pit4::decision_at_ns` and not one of the other three
/// clocks: a candidate can be refused again on later data, and those are
/// different facts about different moments. The remaining three clocks stay in
/// the record — they are what a later study uses to decide what was knowable
/// (`crate::availability`) — but they do not identify the row, because two
/// records of *the same refusal* that disagree about when the data became
/// available are a contradiction to be reported, not two rows.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize)]
pub struct NoTradeKey {
    candidate_id: CandidateId,
    decided_at_ns: i64,
}

impl NoTradeKey {
    /// Builds a lookup key. Both parts come from a record, so there is nothing
    /// left to validate here.
    pub fn new(candidate_id: CandidateId, decided_at_ns: i64) -> NoTradeKey {
        NoTradeKey {
            candidate_id,
            decided_at_ns,
        }
    }

    /// The candidate that was not entered.
    pub const fn candidate_id(&self) -> &CandidateId {
        &self.candidate_id
    }

    /// The decision instant, `Pit4::decision_at_ns`.
    pub const fn decided_at_ns(&self) -> i64 {
        self.decided_at_ns
    }
}

impl Ord for NoTradeKey {
    /// Canonical candidate id text first, then the decision instant.
    ///
    /// Hand-written because `CandidateId` is `Eq + Hash` but not `Ord`; the id
    /// text is its canonical spelling (`CandidateId::parse` refuses any other),
    /// so ordering by it is total and stable across runs. This is the order
    /// [`NoTradeMemory`] iterates in, which makes every listing deterministic
    /// without sorting at the call site.
    fn cmp(&self, other: &NoTradeKey) -> core::cmp::Ordering {
        self.candidate_id
            .as_str()
            .cmp(other.candidate_id.as_str())
            .then(self.decided_at_ns.cmp(&other.decided_at_ns))
    }
}

impl PartialOrd for NoTradeKey {
    fn partial_cmp(&self, other: &NoTradeKey) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl core::fmt::Display for NoTradeKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}@{}", self.candidate_id.as_str(), self.decided_at_ns)
    }
}

// ── record ───────────────────────────────────────────────────────────────────

/// Untrusted on-the-wire shape of [`NoTradeRecord`]; only reachable through
/// `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct NoTradeRecordWire {
    candidate_id: CandidateId,
    instrument_id: InstrumentId,
    decided_at: Pit4,
    reasons: Vec<NoTradeReason>,
    evidence_refs: Vec<String>,
    data_quality: Quality,
    /// `PackagePin` itself is serialize-only, so the wire carries its own
    /// untrusted shape and is rebuilt through `PackagePin::new`.
    strategy_package: PackagePinWire,
    #[serde(default)]
    forward_outcome: Option<ForwardOutcome>,
}

impl TryFrom<NoTradeRecordWire> for NoTradeRecord {
    type Error = TrialError;

    /// Rebuilds through the constructor, then through
    /// [`NoTradeRecord::with_forward_outcome`] when the payload carries one —
    /// so a stored row cannot carry an outcome that precedes its own decision.
    fn try_from(wire: NoTradeRecordWire) -> Result<Self, Self::Error> {
        let record = NoTradeRecord::new(
            wire.candidate_id,
            wire.instrument_id,
            wire.decided_at,
            wire.reasons,
            wire.evidence_refs,
            wire.data_quality,
            PackagePin::try_from(wire.strategy_package)?,
        )?;
        match wire.forward_outcome {
            Some(outcome) => record.with_forward_outcome(outcome),
            None => Ok(record),
        }
    }
}

/// One refusal, preserved so that it can be studied later (`IMP-70` §15).
///
/// The fields are §15's two requirements made concrete plus the axes
/// `STRATEGY.md` §11 names for this record (*candidate_id · strategy/version ·
/// why_not · data_quality*):
///
/// * `candidate_id` / `instrument_id` — what was not entered. The instrument
///   must be the one inside the candidate id; two fields that must always
///   agree are two fields that can disagree, so the constructor refuses a
///   mismatch instead of trusting one of them.
/// * `decided_at` — the *timestamp*, as the four PIT clocks rather than one
///   instant. `decision_at_ns` is when we refused; `available_at_ns` is what a
///   later study needs to avoid asking the record a question it could not have
///   answered at the time.
/// * `reasons` — an ordered, duplicate-free, non-empty sequence of
///   [`NoTradeReason`]. Order is a fact (it is the order the engine emitted,
///   the same sequence semantics the shadow comparison uses); a repeat is not.
/// * `evidence_refs` — the *evidence*. At least one, none blank.
/// * `data_quality` — the axis `DATA_NOT_READY` is claimed on. A
///   `DATA_NOT_READY` row whose quality reads `HEALTHY` is refused: that
///   pairing makes the claim unfalsifiable, which is the inverse of what §15
///   preserves the record for.
/// * `strategy_package` — which package did not enter. Without it, a later
///   run of a different package would inherit this refusal as if it were its
///   own — so its `strategy_package_id` and `package_version` must be the
///   `strategy_id`/`strategy_version` the candidate id names (`STRATEGY.md`
///   §3-5 identity), the same "two fields that must agree" rule the instrument
///   axis gets.
/// * `forward_outcome` — absent at construction, attached at most once and
///   only strictly after `decision_at_ns`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "NoTradeRecordWire")]
pub struct NoTradeRecord {
    candidate_id: CandidateId,
    instrument_id: InstrumentId,
    decided_at: Pit4,
    reasons: Vec<NoTradeReason>,
    evidence_refs: Vec<String>,
    data_quality: Quality,
    strategy_package: PackagePin,
    forward_outcome: Option<ForwardOutcome>,
}

impl NoTradeRecord {
    /// The one construction path. The record is born without a forward
    /// outcome (`STRATEGY.md` §11 *outcome label 은 나중에 별도 생성*).
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] when `instrument_id` is not the
    /// candidate's instrument, when `strategy_package` does not name the
    /// candidate's strategy id or version, when `reasons` is empty, when
    /// `evidence_refs` is empty or holds a blank entry, or when
    /// `DATA_NOT_READY` is claimed against `HEALTHY` data.
    ///
    /// [`TrialError::DuplicateNoTradeReason`] when one reason is listed twice.
    pub fn new(
        candidate_id: CandidateId,
        instrument_id: InstrumentId,
        decided_at: Pit4,
        reasons: Vec<NoTradeReason>,
        evidence_refs: Vec<String>,
        data_quality: Quality,
        strategy_package: PackagePin,
    ) -> Result<NoTradeRecord, TrialError> {
        if instrument_id.as_str() != candidate_id.instrument_id() {
            return Err(TrialError::invalid(
                "no_trade_record.instrument_id",
                "must be the instrument the candidate id names",
            ));
        }
        if strategy_package.strategy_package_id() != candidate_id.strategy_id() {
            return Err(TrialError::invalid(
                "no_trade_record.strategy_package.strategy_package_id",
                &format!(
                    "must be the strategy the candidate id names: candidate {}, package {}",
                    candidate_id.strategy_id(),
                    strategy_package.strategy_package_id()
                ),
            ));
        }
        if strategy_package.package_version() != candidate_id.strategy_version() {
            return Err(TrialError::invalid(
                "no_trade_record.strategy_package.package_version",
                &format!(
                    "must be the strategy version the candidate id names: candidate {}, package {}",
                    candidate_id.strategy_version(),
                    strategy_package.package_version()
                ),
            ));
        }
        if reasons.is_empty() {
            return Err(TrialError::invalid(
                "no_trade_record.reasons",
                "must name at least one IMP-70 §15 reason",
            ));
        }
        for (index, reason) in reasons.iter().enumerate() {
            if reasons[..index].contains(reason) {
                return Err(TrialError::DuplicateNoTradeReason {
                    code: reason.code(),
                });
            }
        }
        if reasons.contains(&NoTradeReason::DataNotReady) && data_quality == Quality::Healthy {
            return Err(TrialError::invalid(
                "no_trade_record.data_quality",
                "DATA_NOT_READY cannot be claimed against HEALTHY data",
            ));
        }
        if evidence_refs.is_empty() {
            return Err(TrialError::invalid(
                "no_trade_record.evidence_refs",
                "must carry at least one evidence reference (IMP-70 §15)",
            ));
        }
        let evidence_refs = evidence_refs
            .into_iter()
            .map(|reference| non_blank("no_trade_record.evidence_refs[]", reference))
            .collect::<Result<Vec<String>, TrialError>>()?;

        Ok(NoTradeRecord {
            candidate_id,
            instrument_id,
            decided_at,
            reasons,
            evidence_refs,
            data_quality,
            strategy_package,
            forward_outcome: None,
        })
    }

    /// The candidate that was not entered.
    pub const fn candidate_id(&self) -> &CandidateId {
        &self.candidate_id
    }

    /// The instrument, as validated identity.
    pub const fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// The four PIT clocks of the refusal.
    pub const fn decided_at(&self) -> &Pit4 {
        &self.decided_at
    }

    /// Shorthand for `decided_at().decision_at_ns()`, the identifying instant.
    pub const fn decided_at_ns(&self) -> i64 {
        self.decided_at.decision_at_ns()
    }

    /// The reasons, in emission order.
    pub fn reasons(&self) -> &[NoTradeReason] {
        &self.reasons
    }

    /// Whether this refusal carried `reason`.
    pub fn has_reason(&self, reason: NoTradeReason) -> bool {
        self.reasons.contains(&reason)
    }

    /// The reasons as the contract strings, in the same order.
    ///
    /// This is the sequence the shadow comparison in `stock-execution` carries
    /// as `DecisionSide::why_not`: that crate compares the strings and never
    /// interprets them, so this method and [`NoTradeReason::from_code`] are the
    /// only two places the mapping exists.
    pub fn why_not(&self) -> Vec<String> {
        self.reasons
            .iter()
            .map(|reason| reason.code().to_string())
            .collect()
    }

    /// What was seen, in the order it was cited.
    pub fn evidence_refs(&self) -> &[String] {
        &self.evidence_refs
    }

    /// Quality of the data the refusal was decided on.
    pub const fn data_quality(&self) -> Quality {
        self.data_quality
    }

    /// Which package did not enter.
    pub const fn strategy_package(&self) -> &PackagePin {
        &self.strategy_package
    }

    /// The forward outcome, once one has been attached.
    pub fn forward_outcome(&self) -> Option<&ForwardOutcome> {
        self.forward_outcome.as_ref()
    }

    /// This record's identity in a [`NoTradeMemory`].
    pub fn key(&self) -> NoTradeKey {
        NoTradeKey::new(self.candidate_id.clone(), self.decided_at_ns())
    }

    /// Returns a copy of this record carrying `outcome`.
    ///
    /// Pure, and the only place the forward-outcome rules live: the outcome
    /// must be observed strictly after the decision instant (an outcome
    /// observed *at* the decision is the decision, not a forward window), and
    /// a record that already carries one is never relabelled.
    ///
    /// # Errors
    ///
    /// [`TrialError::ForwardOutcomeAlreadyObserved`] when one is already
    /// attached; [`TrialError::ForwardOutcomeRegression`] when the outcome
    /// does not follow the decision.
    pub fn with_forward_outcome(
        &self,
        outcome: ForwardOutcome,
    ) -> Result<NoTradeRecord, TrialError> {
        if self.forward_outcome.is_some() {
            return Err(TrialError::ForwardOutcomeAlreadyObserved {
                candidate_id: self.candidate_id.as_str().to_string(),
                decided_at_ns: self.decided_at_ns(),
            });
        }
        if outcome.observed_at_ns() <= self.decided_at_ns() {
            return Err(TrialError::ForwardOutcomeRegression {
                candidate_id: self.candidate_id.as_str().to_string(),
                observed_at_ns: outcome.observed_at_ns(),
                decided_at_ns: self.decided_at_ns(),
            });
        }
        let mut updated = self.clone();
        updated.forward_outcome = Some(outcome);
        Ok(updated)
    }

    /// The first axis on which two records of the same key disagree, in field
    /// order. `None` means they are the same record.
    ///
    /// `candidate_id` and the decision instant are not compared: they are the
    /// key, so two records reaching this function already share them.
    fn first_difference(&self, other: &NoTradeRecord) -> Option<&'static str> {
        if self.instrument_id != other.instrument_id {
            return Some("instrument_id");
        }
        if self.decided_at != other.decided_at {
            return Some("decided_at");
        }
        if self.reasons != other.reasons {
            return Some("reasons");
        }
        if self.evidence_refs != other.evidence_refs {
            return Some("evidence_refs");
        }
        if self.data_quality != other.data_quality {
            return Some("data_quality");
        }
        if self.strategy_package != other.strategy_package {
            return Some("strategy_package");
        }
        if self.forward_outcome != other.forward_outcome {
            return Some("forward_outcome");
        }
        None
    }
}

// ── memory ───────────────────────────────────────────────────────────────────

/// Untrusted on-the-wire shape of [`NoTradeMemory`]; only reachable through
/// `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct NoTradeMemoryWire {
    records: Vec<NoTradeRecord>,
}

impl TryFrom<NoTradeMemoryWire> for NoTradeMemory {
    type Error = TrialError;

    /// Replays the rows through [`NoTradeMemory::record`], so a payload that
    /// carries two different rows under one key is refused on the way in
    /// instead of silently keeping whichever arrived last.
    fn try_from(wire: NoTradeMemoryWire) -> Result<Self, Self::Error> {
        let mut memory = NoTradeMemory::new();
        for record in wire.records {
            memory.record(record)?;
        }
        Ok(memory)
    }
}

/// The append-only store of refusals (`IMP-70` §15, acceptance *no-trade
/// memory populated*).
///
/// Keyed by [`NoTradeKey`], iterated in key order, and offering no way to
/// remove or rewrite a row. The two reads it exists for are
/// [`NoTradeMemory::unresolved`] — which refusals still have no forward
/// outcome, i.e. what research still owes an answer — and
/// [`NoTradeMemory::by_reason`], which splits the refusals by cause so that
/// discovery, strategy, capital and execution quality can be measured apart
/// (`STRATEGY.md` §11).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(try_from = "NoTradeMemoryWire")]
pub struct NoTradeMemory {
    rows: BTreeMap<NoTradeKey, NoTradeRecord>,
}

impl serde::Serialize for NoTradeMemory {
    /// Serialized as the record list in key order, because the key is a
    /// struct and a JSON object cannot hold one. `records` round-trips through
    /// [`NoTradeMemoryWire`].
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;

        let records: Vec<&NoTradeRecord> = self.rows.values().collect();
        let mut state = serializer.serialize_struct("NoTradeMemory", 1)?;
        state.serialize_field("records", &records)?;
        state.end()
    }
}

impl NoTradeMemory {
    /// An empty memory.
    pub fn new() -> NoTradeMemory {
        NoTradeMemory {
            rows: BTreeMap::new(),
        }
    }

    /// Appends a refusal.
    ///
    /// Recording the identical row again is idempotent — a restart replay must
    /// rebuild the same memory as a continuous run, and refusing the repeat
    /// would make replay and live runs disagree about a fact they both hold.
    ///
    /// # Errors
    ///
    /// [`TrialError::NoTradeContradiction`] when a different row is already
    /// recorded under the same key. The stored row is kept and the memory is
    /// left byte-identical.
    pub fn record(&mut self, record: NoTradeRecord) -> Result<&NoTradeRecord, TrialError> {
        match self.rows.entry(record.key()) {
            Entry::Occupied(slot) => match slot.get().first_difference(&record) {
                Some(field) => Err(TrialError::NoTradeContradiction {
                    candidate_id: record.candidate_id().as_str().to_string(),
                    decided_at_ns: record.decided_at_ns(),
                    field,
                }),
                None => Ok(slot.into_mut()),
            },
            Entry::Vacant(slot) => Ok(slot.insert(record)),
        }
    }

    /// Attaches the one forward outcome a refusal may carry.
    ///
    /// # Errors
    ///
    /// [`TrialError::UnknownNoTradeRecord`] when the key is not recorded;
    /// otherwise whatever [`NoTradeRecord::with_forward_outcome`] refuses. A
    /// refusal leaves the stored row exactly as it was.
    pub fn attach_forward_outcome(
        &mut self,
        key: &NoTradeKey,
        outcome: ForwardOutcome,
    ) -> Result<&NoTradeRecord, TrialError> {
        let Some(row) = self.rows.get_mut(key) else {
            return Err(TrialError::UnknownNoTradeRecord {
                candidate_id: key.candidate_id().as_str().to_string(),
                decided_at_ns: key.decided_at_ns(),
            });
        };
        let updated = row.with_forward_outcome(outcome)?;
        *row = updated;
        Ok(row)
    }

    /// The row recorded under `key`, if any.
    pub fn get(&self, key: &NoTradeKey) -> Option<&NoTradeRecord> {
        self.rows.get(key)
    }

    /// How many refusals are recorded.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Whether nothing has been recorded yet.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Every row, in [`NoTradeKey`] order.
    pub fn rows(&self) -> impl Iterator<Item = &NoTradeRecord> {
        self.rows.values()
    }

    /// The refusals that still carry no forward outcome, in key order.
    ///
    /// This is the work list §15 implies: a refusal without an outcome is a
    /// question that has been asked and not yet answered.
    pub fn unresolved(&self) -> Vec<&NoTradeRecord> {
        self.rows
            .values()
            .filter(|record| record.forward_outcome().is_none())
            .collect()
    }

    /// Every refusal that carried `reason`, in key order.
    ///
    /// The aggregate §15 is read with: the count is `.len()` of the result,
    /// and the rows themselves are kept so that a count can always be traced
    /// back to the refusals behind it. A row carrying several reasons appears
    /// under each of them — the reasons are a sequence, not a partition.
    pub fn by_reason(&self, reason: NoTradeReason) -> Vec<&NoTradeRecord> {
        self.rows
            .values()
            .filter(|record| record.has_reason(reason))
            .collect()
    }
}
