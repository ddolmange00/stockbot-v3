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
//! The reason vocabulary is [`NoTradeReason`], §15's nine stable reasons, and
//! this enum is the **source of truth for those nine strings**. The shadow
//! comparison in `stock-execution` carries them as
//! `DecisionSide::why_not: Vec<String>` and compares them as an ordered
//! sequence without knowing what any of them mean; nothing over there may mint
//! a code of its own. [`NoTradeRecord::why_not`] produces that sequence and
//! [`NoTradeReason::from_code`] reads it back, so the two crates cannot drift
//! into two vocabularies.
//!
//! `STRATEGY.md` §11 asks for one split on top of the reasons: every refusal is
//! one of three **counterfactuals** — *`POLICY_COUNTERFACTUAL`(전략 조건 때문에
//! 안 삼) / `CAPITAL_COUNTERFACTUAL`(전략은 샀어야 하나 자본 경쟁 탈락) /
//! `EXECUTION_COUNTERFACTUAL`(주문했으나 미체결·부분 체결)* — because that is
//! what makes *Discovery / Strategy / Capital / Execution 품질을 따로 측정* a
//! query rather than an interpretation. [`Counterfactual`] is that
//! classification and [`NoTradeMemory::by_counterfactual`] is the aggregate it
//! exists for.
//!
//! Each class owes a different piece of evidence, and owing it is the whole
//! point: a class is a claim, and a claim with nothing behind it is the free
//! text §11 bans. The constructor therefore requires exactly one axis per class
//! and refuses the other two, so that no record can claim one cause while
//! carrying another's evidence:
//!
//! | class | required axis | refused axes |
//! |---|---|---|
//! | `POLICY_COUNTERFACTUAL` | `missing_condition` | `capital_denial`, `order_ref` |
//! | `CAPITAL_COUNTERFACTUAL` | `capital_denial` | `missing_condition`, `order_ref` |
//! | `EXECUTION_COUNTERFACTUAL` | `order_ref` | `missing_condition`, `capital_denial` |
//!
//! `competing_opportunity` is bound to the reason rather than to the class:
//! [`NoTradeReason::CompetingOpportunity`] *is* the statement that capital went
//! to another candidate, so a refusal carrying it must name that candidate (and
//! not itself), and a refusal not carrying it may not name one.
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
//! # SPEC_CONFLICT — class ↔ reason
//!
//! §11 names the three classes and `IMP-70` §15 names the nine reasons;
//! neither document publishes the full table from one onto the other. Writing
//! it here would freeze a contract this module does not author, so only the
//! three implications §11's own wording carries are enforced: a capital
//! counterfactual is *자본 경쟁 탈락*, so it must carry
//! [`NoTradeReason::CapitalDeny`] or [`NoTradeReason::CompetingOpportunity`];
//! an execution counterfactual is *주문했으나 미체결·부분 체결*, so it must name
//! the order; and [`NoTradeReason::ThesisInvalidated`] is *반사실은
//! `POLICY_COUNTERFACTUAL` 만*, so no other class may carry it. Every other
//! combination is accepted — a `SAFETY_DENY` policy counterfactual, for
//! instance — and the complete table stays an open §11 question. The
//! alternative, refusing everything not in a table invented here, would drop
//! refusals that really happened, which is the one thing this memory may not
//! do.
//!
//! # SPEC_CONFLICT — the shape of `capital_denial`
//!
//! The precise capital refusal vocabulary is owned by `stock-position`'s
//! `arbitration::DenialReason` (`INSUFFICIENT_CASH`, `PENDING_EXPOSURE_LIMIT`,
//! `INSTRUMENT_CONCENTRATION`, `SECTOR_CONCENTRATION` — each of which reports
//! `CAPITAL_DENY` as its §15 reason). This crate does not depend on that one,
//! and copying the four strings here would mint exactly the second vocabulary
//! that module refuses to mint. [`CapitalDenial::reason_code`] therefore keeps
//! the code as text and checks its *shape* — an upper-case contract code — not
//! its membership. The rejected alternative was a closed enum duplicated here:
//! the two copies would disagree the first time §8 gains a fifth denial, and a
//! stored refusal would then be unreadable by the crate that wrote it.
//!
//! # SPEC_CONFLICT — four qualities, three classes
//!
//! §11 measures *Discovery / Strategy / Capital / Execution* but names three
//! classes. Discovery is not a missing fourth class: a candidate that was never
//! surfaced leaves no record at all, so discovery quality is read off the
//! reason axis of the policy class ([`NoTradeReason::FamilyMismatch`],
//! [`NoTradeReason::DataNotReady`]) rather than off a class of its own.
//!
//! Purity matches the rest of the crate: no clock, no I/O, no floating point.
//! Every instant is an `i64` argument, never a reading. Money is
//! [`stock_domain::numeric::Money`] integers, for the reason `IMP-CODE-RULES`
//! §3 gives.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use stock_domain::candidate::CandidateId;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::Money;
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

/// One of `IMP-70` §15's nine stable no-trade reasons.
///
/// This enum owns the nine contract strings. They are stable in the same
/// sense as every other `code()` in the workspace: a stored record, a shadow
/// comparison and a research query all bind to the string, so a rename is a
/// contract change and not a refactor.
///
/// The list is closed. A refusal that fits none of the nine is not given a
/// new code here — it is a gap in §15 to be raised, because an `OTHER` bucket
/// would absorb exactly the refusals nobody understands yet. A code joins only
/// through a §15 revision and only at the end, so that neither
/// [`NoTradeReason::ALL`] nor the derived `Ord` moves a code already stored:
/// the ninth, `THESIS_INVALIDATED`, joined that way (대표님 decision
/// 2026-09-24, `STRATEGY.md` §11).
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
    /// The scenario's thesis was invalidated before entry: the package's
    /// `entry.invalidate` guard fired, and the candidate closed instead of
    /// entering. Only a [`Counterfactual::Policy`] may carry it — the
    /// invalidation rule is the strategy's own condition, and whether it kept
    /// the strategy out of losers is measured apart from the trigger rule
    /// (`STRATEGY.md` §11). The evidence axis is
    /// [`NoTradeRecord::missing_condition`], holding the invalidation condition
    /// as the package wrote it.
    #[serde(rename = "THESIS_INVALIDATED")]
    ThesisInvalidated,
}

impl NoTradeReason {
    /// Every reason, in `IMP-70` §15 declaration order.
    ///
    /// The order is part of the contract: reports and goldens iterate `ALL`,
    /// so a reordering would silently renumber every stored aggregate.
    pub const ALL: [NoTradeReason; 9] = [
        NoTradeReason::DataNotReady,
        NoTradeReason::FamilyMismatch,
        NoTradeReason::EntryNotTriggered,
        NoTradeReason::SafetyDeny,
        NoTradeReason::CapitalDeny,
        NoTradeReason::LiquidityDeny,
        NoTradeReason::Expired,
        NoTradeReason::CompetingOpportunity,
        NoTradeReason::ThesisInvalidated,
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
            NoTradeReason::ThesisInvalidated => "THESIS_INVALIDATED",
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

// ── counterfactual class ─────────────────────────────────────────────────────

/// Which of `STRATEGY.md` §11's three counterfactuals a refusal is.
///
/// The reason says *what* refused; the class says *whose quality the refusal
/// measures*. They are not the same question, which is why §11 asks for both:
/// a strategy that never triggers and a strategy that triggers and loses the
/// capital auction are the same `why_not` list to a reader and two different
/// engineering problems.
///
/// Like [`NoTradeReason`], the three strings are the contract — a stored row, a
/// report and a research query all bind to them — and the list is closed. A
/// refusal that fits none of the three is a gap in §11 to be raised, not a
/// fourth code minted here.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum Counterfactual {
    /// *전략 조건 때문에 안 삼* — the package's own rules refused. The evidence
    /// axis is [`NoTradeRecord::missing_condition`].
    #[serde(rename = "POLICY_COUNTERFACTUAL")]
    Policy,
    /// *전략은 샀어야 하나 자본 경쟁 탈락* — the package wanted the trade and
    /// the capital was not there. The evidence axis is
    /// [`NoTradeRecord::capital_denial`].
    #[serde(rename = "CAPITAL_COUNTERFACTUAL")]
    Capital,
    /// *주문했으나 미체결·부분 체결* — an order existed and the market did not
    /// fill it. The evidence axis is [`NoTradeRecord::order_ref`].
    #[serde(rename = "EXECUTION_COUNTERFACTUAL")]
    Execution,
}

impl Counterfactual {
    /// Every class, in `STRATEGY.md` §11 declaration order.
    ///
    /// The order is part of the contract for the same reason
    /// [`NoTradeReason::ALL`]'s is: reports and goldens iterate it.
    pub const ALL: [Counterfactual; 3] = [
        Counterfactual::Policy,
        Counterfactual::Capital,
        Counterfactual::Execution,
    ];

    /// Stable contract string. This crate is where it is defined.
    pub const fn code(self) -> &'static str {
        match self {
            Counterfactual::Policy => "POLICY_COUNTERFACTUAL",
            Counterfactual::Capital => "CAPITAL_COUNTERFACTUAL",
            Counterfactual::Execution => "EXECUTION_COUNTERFACTUAL",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    ///
    /// # Errors
    ///
    /// [`TrialError::UnknownCode`] for a string that names no class.
    pub fn from_code(code: &str) -> Result<Counterfactual, TrialError> {
        Counterfactual::ALL
            .into_iter()
            .find(|class| class.code() == code)
            .ok_or_else(|| TrialError::UnknownCode(code.to_string()))
    }
}

impl core::fmt::Display for Counterfactual {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

// ── capital denial ───────────────────────────────────────────────────────────

/// Untrusted on-the-wire shape of [`CapitalDenial`]; only reachable through
/// `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CapitalDenialWire {
    reason_code: String,
    requested: Money,
    granted: Money,
}

impl TryFrom<CapitalDenialWire> for CapitalDenial {
    type Error = TrialError;

    fn try_from(wire: CapitalDenialWire) -> Result<Self, Self::Error> {
        CapitalDenial::new(wire.reason_code, wire.requested, wire.granted)
    }
}

/// §11's `capital_denial` axis: what was asked of the account and what it gave.
///
/// The `reason_code` is the arbitration's own precise refusal
/// (`INSUFFICIENT_CASH`, `PENDING_EXPOSURE_LIMIT`, `INSTRUMENT_CONCENTRATION`,
/// `SECTOR_CONCENTRATION` today), kept as text for the reason the module's
/// *shape of `capital_denial`* `SPEC_CONFLICT` gives. The two amounts are what
/// make the refusal measurable rather than merely named: *how much capital did
/// this strategy not get* is the Capital-quality question §11 asks, and it
/// cannot be answered from a code alone.
///
/// Both amounts are [`stock_domain::numeric::Money`] — integer minor units, one
/// shared scale. A denial that granted the full request is refused: that is a
/// grant, and recording it here would put a trade that happened into the memory
/// of trades that did not.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "CapitalDenialWire")]
pub struct CapitalDenial {
    reason_code: String,
    requested: Money,
    granted: Money,
}

impl CapitalDenial {
    /// The one construction path.
    ///
    /// # Errors
    ///
    /// [`TrialError::InvalidField`] when `reason_code` is blank or is not an
    /// upper-case contract code, when `requested` is not positive, when
    /// `granted` is negative, or when `granted` is not less than `requested`.
    ///
    /// [`TrialError::ScaleMismatch`] when the two amounts are expressed at
    /// different scales — `Money` compares `(raw, scale)` literally, so a
    /// shortfall taken across two scales would be a number nobody can read.
    pub fn new(
        reason_code: impl Into<String>,
        requested: Money,
        granted: Money,
    ) -> Result<CapitalDenial, TrialError> {
        let reason_code = non_blank("capital_denial.reason_code", reason_code.into())?;
        let mut characters = reason_code.chars();
        let shaped = characters
            .next()
            .is_some_and(|first| first.is_ascii_uppercase())
            && characters.all(|character| {
                character.is_ascii_uppercase() || character.is_ascii_digit() || character == '_'
            });
        if !shaped {
            return Err(TrialError::invalid(
                "capital_denial.reason_code",
                "must be an upper-case contract code, e.g. INSUFFICIENT_CASH",
            ));
        }
        if requested.scale() != granted.scale() {
            return Err(TrialError::ScaleMismatch {
                field: "capital_denial.granted".to_string(),
                expected: requested.scale(),
                found: granted.scale(),
            });
        }
        if requested.raw() <= 0 {
            return Err(TrialError::invalid(
                "capital_denial.requested",
                "must be positive: a request for nothing cannot be denied",
            ));
        }
        if granted.raw() < 0 {
            return Err(TrialError::invalid(
                "capital_denial.granted",
                "must not be negative",
            ));
        }
        if granted.raw() >= requested.raw() {
            return Err(TrialError::invalid(
                "capital_denial.granted",
                "must be less than requested: a full grant is not a denial",
            ));
        }
        Ok(CapitalDenial {
            reason_code,
            requested,
            granted,
        })
    }

    /// The arbitration's precise refusal code.
    pub fn reason_code(&self) -> &str {
        &self.reason_code
    }

    /// Capital the strategy asked for.
    pub const fn requested(&self) -> Money {
        self.requested
    }

    /// Capital it actually received — strictly less than [`Self::requested`],
    /// and zero under an all-or-nothing arbitration.
    pub const fn granted(&self) -> Money {
        self.granted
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
    counterfactual: Counterfactual,
    reasons: Vec<NoTradeReason>,
    evidence_refs: Vec<String>,
    data_quality: Quality,
    /// `PackagePin` itself is serialize-only, so the wire carries its own
    /// untrusted shape and is rebuilt through `PackagePin::new`.
    strategy_package: PackagePinWire,
    /// The three class axes are absent on every row that is not of their
    /// class, so each is optional *on the wire* and required *by the class* —
    /// the constructor, not serde, decides which.
    #[serde(default)]
    missing_condition: Option<String>,
    #[serde(default)]
    capital_denial: Option<CapitalDenial>,
    #[serde(default)]
    competing_opportunity: Option<CandidateId>,
    #[serde(default)]
    order_ref: Option<String>,
    #[serde(default)]
    forward_outcome: Option<ForwardOutcome>,
}

impl TryFrom<NoTradeRecordWire> for NoTradeRecord {
    type Error = TrialError;

    /// Rebuilds through the constructor, then through
    /// [`NoTradeRecord::with_forward_outcome`] when the payload carries one —
    /// so a stored row cannot carry an outcome that precedes its own decision.
    fn try_from(wire: NoTradeRecordWire) -> Result<Self, Self::Error> {
        let record = NoTradeRecord::new(NoTradeRecordDraft {
            candidate_id: wire.candidate_id,
            instrument_id: wire.instrument_id,
            decided_at: wire.decided_at,
            counterfactual: wire.counterfactual,
            reasons: wire.reasons,
            evidence_refs: wire.evidence_refs,
            data_quality: wire.data_quality,
            strategy_package: PackagePin::try_from(wire.strategy_package)?,
            missing_condition: wire.missing_condition,
            capital_denial: wire.capital_denial,
            competing_opportunity: wire.competing_opportunity,
            order_ref: wire.order_ref,
        })?;
        match wire.forward_outcome {
            Some(outcome) => record.with_forward_outcome(outcome),
            None => Ok(record),
        }
    }
}

/// The axes [`NoTradeRecord::new`] validates, as a named list.
///
/// A struct rather than a twelve-argument constructor, for the reason
/// [`crate::promotion::PromotionEvidenceParts`] gives — and here with a second
/// one: three of the axes are `Option<String>`-shaped, so a positional
/// constructor would accept `missing_condition` and `order_ref` swapped without
/// a word from the compiler.
///
/// The three class axes are `Option` because a row of another class must not
/// carry them, not because they are optional: see the class table in the module
/// documentation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoTradeRecordDraft {
    /// The candidate that was not entered.
    pub candidate_id: CandidateId,
    /// Its instrument, which must be the one the candidate id names.
    pub instrument_id: InstrumentId,
    /// The four PIT clocks of the refusal.
    pub decided_at: Pit4,
    /// §11's counterfactual class.
    pub counterfactual: Counterfactual,
    /// The `IMP-70` §15 reasons, in emission order.
    pub reasons: Vec<NoTradeReason>,
    /// What was seen. At least one, none blank.
    pub evidence_refs: Vec<String>,
    /// Quality of the data the refusal was decided on.
    pub data_quality: Quality,
    /// The package that did not enter.
    pub strategy_package: PackagePin,
    /// §11 `missing_condition` — required by, and only by,
    /// [`Counterfactual::Policy`].
    pub missing_condition: Option<String>,
    /// §11 `capital_denial` — required by, and only by,
    /// [`Counterfactual::Capital`].
    pub capital_denial: Option<CapitalDenial>,
    /// §11 `competing_opportunity` — required by, and only by, a refusal
    /// carrying [`NoTradeReason::CompetingOpportunity`].
    pub competing_opportunity: Option<CandidateId>,
    /// The order §11's *주문했으나 미체결·부분 체결* refers to — required by,
    /// and only by, [`Counterfactual::Execution`].
    pub order_ref: Option<String>,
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
/// * `counterfactual` — `STRATEGY.md` §11's class of the refusal, and with it
///   the one evidence axis the class owes (`missing_condition`,
///   `capital_denial` or `order_ref`; the module's class table).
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
/// * `competing_opportunity` — the candidate that took the capital, required
///   exactly when [`NoTradeReason::CompetingOpportunity`] is claimed. Naming
///   itself is refused: a candidate cannot outrank itself, and a record that
///   said so would report a competition that never took place.
/// * `forward_outcome` — absent at construction, attached at most once and
///   only strictly after `decision_at_ns`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "NoTradeRecordWire")]
pub struct NoTradeRecord {
    candidate_id: CandidateId,
    instrument_id: InstrumentId,
    decided_at: Pit4,
    counterfactual: Counterfactual,
    reasons: Vec<NoTradeReason>,
    evidence_refs: Vec<String>,
    data_quality: Quality,
    strategy_package: PackagePin,
    missing_condition: Option<String>,
    capital_denial: Option<CapitalDenial>,
    competing_opportunity: Option<CandidateId>,
    order_ref: Option<String>,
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
    /// [`TrialError::InvalidField`] is also how every class rule refuses: a
    /// class without the axis it owes, or an axis without the class that owes
    /// it (the module's class table), a `THESIS_INVALIDATED` on any class but
    /// `POLICY_COUNTERFACTUAL`, a `CAPITAL_COUNTERFACTUAL` that carries
    /// neither `CAPITAL_DENY` nor `COMPETING_OPPORTUNITY`, and a
    /// `competing_opportunity` that is absent, unexpected, or the record's own
    /// candidate.
    ///
    /// [`TrialError::DuplicateNoTradeReason`] when one reason is listed twice.
    pub fn new(draft: NoTradeRecordDraft) -> Result<NoTradeRecord, TrialError> {
        let NoTradeRecordDraft {
            candidate_id,
            instrument_id,
            decided_at,
            counterfactual,
            reasons,
            evidence_refs,
            data_quality,
            strategy_package,
            missing_condition,
            capital_denial,
            competing_opportunity,
            order_ref,
        } = draft;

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

        // Each class owes exactly one axis and may carry no other class's.
        let missing_condition = match (counterfactual, missing_condition) {
            (Counterfactual::Policy, Some(condition)) => {
                Some(non_blank("no_trade_record.missing_condition", condition)?)
            }
            (Counterfactual::Policy, None) => {
                return Err(TrialError::invalid(
                    "no_trade_record.missing_condition",
                    "POLICY_COUNTERFACTUAL must name the strategy condition that did not hold",
                ));
            }
            (_, Some(_)) => {
                return Err(TrialError::invalid(
                    "no_trade_record.missing_condition",
                    &format!(
                        "only POLICY_COUNTERFACTUAL names a missing condition, not {counterfactual}"
                    ),
                ));
            }
            (_, None) => None,
        };
        let capital_denial = match (counterfactual, capital_denial) {
            (Counterfactual::Capital, Some(denial)) => Some(denial),
            (Counterfactual::Capital, None) => {
                return Err(TrialError::invalid(
                    "no_trade_record.capital_denial",
                    "CAPITAL_COUNTERFACTUAL must record what was requested and what was granted",
                ));
            }
            (_, Some(_)) => {
                return Err(TrialError::invalid(
                    "no_trade_record.capital_denial",
                    &format!(
                        "only CAPITAL_COUNTERFACTUAL records a capital denial, not {counterfactual}"
                    ),
                ));
            }
            (_, None) => None,
        };
        let order_ref = match (counterfactual, order_ref) {
            (Counterfactual::Execution, Some(reference)) => {
                Some(non_blank("no_trade_record.order_ref", reference)?)
            }
            (Counterfactual::Execution, None) => {
                return Err(TrialError::invalid(
                    "no_trade_record.order_ref",
                    "EXECUTION_COUNTERFACTUAL must name the order that was placed and not filled",
                ));
            }
            (_, Some(_)) => {
                return Err(TrialError::invalid(
                    "no_trade_record.order_ref",
                    &format!("only EXECUTION_COUNTERFACTUAL names an order, not {counterfactual}"),
                ));
            }
            (_, None) => None,
        };
        if reasons.contains(&NoTradeReason::ThesisInvalidated)
            && counterfactual != Counterfactual::Policy
        {
            return Err(TrialError::invalid(
                "no_trade_record.counterfactual",
                &format!(
                    "THESIS_INVALIDATED is a POLICY_COUNTERFACTUAL only, not {counterfactual}"
                ),
            ));
        }
        if counterfactual == Counterfactual::Capital
            && !reasons.contains(&NoTradeReason::CapitalDeny)
            && !reasons.contains(&NoTradeReason::CompetingOpportunity)
        {
            return Err(TrialError::invalid(
                "no_trade_record.reasons",
                "CAPITAL_COUNTERFACTUAL must carry CAPITAL_DENY or COMPETING_OPPORTUNITY",
            ));
        }
        match (
            &competing_opportunity,
            reasons.contains(&NoTradeReason::CompetingOpportunity),
        ) {
            (Some(other), true) if *other == candidate_id => {
                return Err(TrialError::invalid(
                    "no_trade_record.competing_opportunity",
                    "must name another candidate: a candidate cannot outrank itself",
                ));
            }
            (None, true) => {
                return Err(TrialError::invalid(
                    "no_trade_record.competing_opportunity",
                    "COMPETING_OPPORTUNITY must name the candidate that took the capital",
                ));
            }
            (Some(_), false) => {
                return Err(TrialError::invalid(
                    "no_trade_record.competing_opportunity",
                    "only a COMPETING_OPPORTUNITY refusal names a competing candidate",
                ));
            }
            (Some(_), true) | (None, false) => {}
        }

        Ok(NoTradeRecord {
            candidate_id,
            instrument_id,
            decided_at,
            counterfactual,
            reasons,
            evidence_refs,
            data_quality,
            strategy_package,
            missing_condition,
            capital_denial,
            competing_opportunity,
            order_ref,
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

    /// Which of `STRATEGY.md` §11's three counterfactuals this refusal is.
    pub const fn counterfactual(&self) -> Counterfactual {
        self.counterfactual
    }

    /// The strategy condition that did not hold, on a
    /// [`Counterfactual::Policy`] row and nowhere else.
    pub fn missing_condition(&self) -> Option<&str> {
        self.missing_condition.as_deref()
    }

    /// What was requested and what was granted, on a
    /// [`Counterfactual::Capital`] row and nowhere else.
    pub const fn capital_denial(&self) -> Option<&CapitalDenial> {
        self.capital_denial.as_ref()
    }

    /// The candidate that took the capital, on a `COMPETING_OPPORTUNITY`
    /// refusal and nowhere else.
    pub const fn competing_opportunity(&self) -> Option<&CandidateId> {
        self.competing_opportunity.as_ref()
    }

    /// The order that was placed and not filled, on a
    /// [`Counterfactual::Execution`] row and nowhere else.
    pub fn order_ref(&self) -> Option<&str> {
        self.order_ref.as_deref()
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
        if self.counterfactual != other.counterfactual {
            return Some("counterfactual");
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
        if self.missing_condition != other.missing_condition {
            return Some("missing_condition");
        }
        if self.capital_denial != other.capital_denial {
            return Some("capital_denial");
        }
        if self.competing_opportunity != other.competing_opportunity {
            return Some("competing_opportunity");
        }
        if self.order_ref != other.order_ref {
            return Some("order_ref");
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
/// outcome, i.e. what research still owes an answer — and the two aggregates
/// `STRATEGY.md` §11 measures with: [`NoTradeMemory::by_reason`], which groups
/// refusals by cause, and [`NoTradeMemory::by_counterfactual`], which
/// partitions them by whose quality they measure.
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

    /// Every refusal of one [`Counterfactual`] class, in key order.
    ///
    /// This is the read `STRATEGY.md` §11 asks for — *Discovery / Strategy /
    /// Capital / Execution 품질을 따로 측정* — and unlike
    /// [`NoTradeMemory::by_reason`] it is a genuine partition: each row has
    /// exactly one class, so the three results are disjoint and their lengths
    /// sum to [`NoTradeMemory::len`]. That is what makes "how much of our
    /// non-participation was the strategy, and how much was the account?" a
    /// question with one answer.
    pub fn by_counterfactual(&self, counterfactual: Counterfactual) -> Vec<&NoTradeRecord> {
        self.rows
            .values()
            .filter(|record| record.counterfactual() == counterfactual)
            .collect()
    }
}
