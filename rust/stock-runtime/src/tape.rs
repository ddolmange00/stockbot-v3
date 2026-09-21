//! Golden Decision Tape (`plan/impl/IMP-70-VALIDATION.md` §10).
//!
//! One [`DecisionStep`] is the whole causal chain behind a single decision, in
//! the order §10 writes it:
//!
//! ```text
//! market_fact_ids
//!   -> candidate transition
//!   -> scenario revision
//!   -> entry/pm intent
//!   -> capital decision
//!   -> order intent
//!   -> fill
//!   -> position mutation
//!   -> outcome
//! ```
//!
//! A [`DecisionTape`] is an append-only sequence of those steps plus the
//! terminal accounting of the run, and [`DecisionTape::compare`] answers the
//! only question the tape exists for: did two runs decide the same thing?
//! §10 fixes the five axes that question decomposes into — event count, exact
//! causal order, semantic fingerprint, allowed numeric tolerance, terminal
//! accounting invariant — and [`TapeDiff`] carries exactly those five.
//!
//! # Why the order is enforced and not merely recorded
//!
//! A tape whose step has a fill but no order intent is not a tape with a
//! missing field; it is a claim that capital moved without a decision behind
//! it. `PLAN.md` S8 §G accepts this work on "동일 Tape + ABI/seed → 동일 intent
//! hash", which is only meaningful if a tape cannot record a causally
//! impossible run in the first place. So both halves of §10's "exact causal
//! order" are checked in [`DecisionStep::new`] rather than asserted by a
//! reviewer reading the JSON: the prerequisite chain
//! ([`TapeError::CausalOrder`]) and the order the present links actually ran in
//! ([`TapeError::StepOrderingRegression`]).
//!
//! [`StepKind::CapitalDecision`] and [`StepKind::Outcome`] are the two links
//! that are *not* prerequisites: a run may be replayed with the capital brain
//! out of the loop (`IMP-70` §6 "entry disabled"/"PM variant" arms), and an
//! outcome only exists once the position is closed or censored (§13).
//!
//! # Determinism
//!
//! Nothing here reads a clock, a file or the environment, and every hash input
//! is an explicit ASCII framing — never a struct layout and never a hash-map
//! iteration order. [`DecisionTape::causal_hash`] is therefore byte-identical
//! across platforms, which is what makes it usable as the `decision_tape_hash`
//! of a [`crate::replay::ReproCapsule`].
//!
//! ## Hash framing
//!
//! `stock-domain` already fixes this project's hash-input framing —
//! `<utf8 byte length>:<value>` per variable value, one `key=` prefix per
//! field, newline separated (`stock_domain::package`'s `framed`, used by
//! `package_hash` and `decision_semantic_fingerprint.v1`). That helper is
//! `pub(crate)` there, so the rule is re-implemented in `framed` rather than
//! called — the same choice, and for the same reason, as
//! `stock-execution`'s `idempotency` module. The byte sequence is identical and
//! `golden_tape_replay::tape_framing_matches_stock_domain_rule` pins its shape
//! against a literal.

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};
use stock_domain::numeric::MAX_SCALE;
use stock_domain::time::OrderingKey;

use crate::error::TapeError;
use crate::event::EventId;

/// Rule id that leads every [`DecisionTape::causal_hash`] input.
///
/// Changing the framing changes this string, so two rules can never collide on
/// one digest.
pub const TAPE_RULE_ID: &str = "golden_decision_tape.v1";

/// Rule id that leads every [`TerminalAccounting::accounting_hash`] input.
pub const TERMINAL_ACCOUNTING_RULE_ID: &str = "terminal_accounting.v1";

/// Appends `<utf8 byte length>:<value>` — the framing that keeps a value
/// containing a separator from impersonating the next field.
///
/// See the module docs for why this is a re-implementation rather than a call.
pub(crate) fn framed(buf: &mut String, value: &str) {
    buf.push_str(&value.len().to_string());
    buf.push(':');
    buf.push_str(value);
}

/// Appends an optional value: `-` for absent, `+<len>:<value>` for present.
///
/// The marker is what keeps `None` and `Some("")` apart. Every optional value
/// in this crate is validated non-blank, so `Some("")` cannot occur — the
/// marker means the framing does not *depend* on that being true.
pub(crate) fn framed_option(buf: &mut String, value: Option<&str>) {
    match value {
        None => buf.push('-'),
        Some(value) => {
            buf.push('+');
            framed(buf, value);
        }
    }
}

/// Rejects anything that is not 64 lower-case hex characters — the shape every
/// sha256 in this system has.
///
/// `stock_domain::package`'s `required_sha256_hex` enforces the same shape on a
/// package hash and is `pub(crate)` there; this is the same rule, checked at
/// this crate's boundary.
pub(crate) fn sha256_hex(field: &str, value: String) -> Result<String, TapeError> {
    let looks_right = value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !looks_right {
        return Err(TapeError::invalid(
            field,
            "must be 64 lower-case hex characters",
        ));
    }
    Ok(value)
}

/// Rejects a blank or whitespace-only value.
pub(crate) fn non_blank(field: &str, value: String) -> Result<String, TapeError> {
    if value.trim().is_empty() {
        return Err(TapeError::invalid(field, "must not be blank"));
    }
    Ok(value)
}

// ── step kinds ───────────────────────────────────────────────────────────────

/// The eight decision links of `IMP-70` §10, in causal order.
///
/// The declaration order *is* the causal order, and [`StepKind::ALL`] is what
/// every traversal in this module iterates, so there is one place where the
/// order lives.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum StepKind {
    /// Candidate created, promoted, demoted or invalidated.
    #[serde(rename = "CANDIDATE_TRANSITION")]
    CandidateTransition,
    /// Scenario revision the decision was evaluated against.
    #[serde(rename = "SCENARIO_REVISION")]
    ScenarioRevision,
    /// Entry or position-management intent.
    #[serde(rename = "ENTRY_PM_INTENT")]
    EntryPmIntent,
    /// Capital arbitration result (`IMP-70` §8).
    #[serde(rename = "CAPITAL_DECISION")]
    CapitalDecision,
    /// Validated order intent handed to execution.
    #[serde(rename = "ORDER_INTENT")]
    OrderIntent,
    /// Broker fill (modelled or real).
    #[serde(rename = "FILL")]
    Fill,
    /// Position ledger mutation the fill produced.
    #[serde(rename = "POSITION_MUTATION")]
    PositionMutation,
    /// Closed/censored outcome of the decision (`IMP-70` §13).
    #[serde(rename = "OUTCOME")]
    Outcome,
}

impl StepKind {
    /// Every link, in causal order.
    pub const ALL: [StepKind; 8] = [
        StepKind::CandidateTransition,
        StepKind::ScenarioRevision,
        StepKind::EntryPmIntent,
        StepKind::CapitalDecision,
        StepKind::OrderIntent,
        StepKind::Fill,
        StepKind::PositionMutation,
        StepKind::Outcome,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            StepKind::CandidateTransition => "CANDIDATE_TRANSITION",
            StepKind::ScenarioRevision => "SCENARIO_REVISION",
            StepKind::EntryPmIntent => "ENTRY_PM_INTENT",
            StepKind::CapitalDecision => "CAPITAL_DECISION",
            StepKind::OrderIntent => "ORDER_INTENT",
            StepKind::Fill => "FILL",
            StepKind::PositionMutation => "POSITION_MUTATION",
            StepKind::Outcome => "OUTCOME",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    ///
    /// # Errors
    ///
    /// [`TapeError::UnknownCode`] for anything that is not one of the eight.
    pub fn from_code(code: &str) -> Result<StepKind, TapeError> {
        StepKind::ALL
            .into_iter()
            .find(|kind| kind.code() == code)
            .ok_or_else(|| TapeError::UnknownCode(code.to_string()))
    }

    /// Position of this link in the causal order — its index in
    /// [`StepKind::ALL`], written as a match so the slot array and the order
    /// cannot drift apart at runtime.
    pub const fn index(self) -> usize {
        match self {
            StepKind::CandidateTransition => 0,
            StepKind::ScenarioRevision => 1,
            StepKind::EntryPmIntent => 2,
            StepKind::CapitalDecision => 3,
            StepKind::OrderIntent => 4,
            StepKind::Fill => 5,
            StepKind::PositionMutation => 6,
            StepKind::Outcome => 7,
        }
    }

    /// The field name this link occupies on a [`DecisionStep`].
    pub const fn field(self) -> &'static str {
        match self {
            StepKind::CandidateTransition => "candidate_transition",
            StepKind::ScenarioRevision => "scenario_revision",
            StepKind::EntryPmIntent => "entry_pm_intent",
            StepKind::CapitalDecision => "capital_decision",
            StepKind::OrderIntent => "order_intent",
            StepKind::Fill => "fill",
            StepKind::PositionMutation => "position_mutation",
            StepKind::Outcome => "outcome",
        }
    }

    /// Whether a later link requires this one to be present.
    ///
    /// `candidate -> scenario -> intent -> order -> fill -> position` is the
    /// required chain. A capital decision may be absent because a replay arm
    /// can run with the capital brain out of the loop (`IMP-70` §6), and an
    /// outcome may be absent because it does not exist until the position is
    /// closed or censored (§13).
    pub const fn required(self) -> bool {
        match self {
            StepKind::CapitalDecision | StepKind::Outcome => false,
            StepKind::CandidateTransition
            | StepKind::ScenarioRevision
            | StepKind::EntryPmIntent
            | StepKind::OrderIntent
            | StepKind::Fill
            | StepKind::PositionMutation => true,
        }
    }

    /// The three comparison field paths of this link, as
    /// `[presence, id, ordering]`.
    ///
    /// They are `&'static str` because [`TapeDiff::first_causal_divergence`]
    /// names a field without allocating, and they are literals rather than
    /// concatenations because a divergence report is grepped.
    pub const fn paths(self) -> [&'static str; 3] {
        match self {
            StepKind::CandidateTransition => [
                "candidate_transition.presence",
                "candidate_transition.id",
                "candidate_transition.ordering",
            ],
            StepKind::ScenarioRevision => [
                "scenario_revision.presence",
                "scenario_revision.id",
                "scenario_revision.ordering",
            ],
            StepKind::EntryPmIntent => [
                "entry_pm_intent.presence",
                "entry_pm_intent.id",
                "entry_pm_intent.ordering",
            ],
            StepKind::CapitalDecision => [
                "capital_decision.presence",
                "capital_decision.id",
                "capital_decision.ordering",
            ],
            StepKind::OrderIntent => [
                "order_intent.presence",
                "order_intent.id",
                "order_intent.ordering",
            ],
            StepKind::Fill => ["fill.presence", "fill.id", "fill.ordering"],
            StepKind::PositionMutation => [
                "position_mutation.presence",
                "position_mutation.id",
                "position_mutation.ordering",
            ],
            StepKind::Outcome => ["outcome.presence", "outcome.id", "outcome.ordering"],
        }
    }
}

impl core::fmt::Display for StepKind {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

// ── numeric observations ─────────────────────────────────────────────────────

/// One named fixed-point number a decision link produced — a size, a price, a
/// reserved amount, a score.
///
/// The value is `raw / 10^scale`. It is deliberately not `f64`: §10's
/// "allowed numeric tolerance" is an integer count of raw units at a declared
/// scale, so two platforms comparing a tape never disagree about the last bit
/// (`IMP-CODE-RULES` §3).
///
/// `raw` is `i128` rather than the `i64` of `stock_domain::numeric::Fixed`
/// because a tape observation is a *record* of a value, not a value the engine
/// does arithmetic with, and a comparison of two runs must be able to hold the
/// difference of two `i64` extremes without wrapping.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "NumericObservationWire")]
pub struct NumericObservation {
    /// Label this number is compared under. Unique within one [`StepItem`].
    label: String,
    /// Unscaled integer value.
    raw: i128,
    /// Decimal exponent: the value is `raw / 10^scale`.
    scale: u8,
}

/// Untrusted shape of [`NumericObservation`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct NumericObservationWire {
    label: String,
    raw: i128,
    scale: u8,
}

impl TryFrom<NumericObservationWire> for NumericObservation {
    type Error = TapeError;

    fn try_from(wire: NumericObservationWire) -> Result<Self, Self::Error> {
        NumericObservation::new(wire.label, wire.raw, wire.scale)
    }
}

impl NumericObservation {
    /// Builds an observation.
    ///
    /// # Errors
    ///
    /// [`TapeError::InvalidField`] for a blank label, or a scale above
    /// `stock_domain::numeric::MAX_SCALE` — the same ceiling `Fixed` enforces,
    /// so a tape cannot record a precision the engine cannot represent.
    pub fn new(label: impl Into<String>, raw: i128, scale: u8) -> Result<Self, TapeError> {
        let label = non_blank("numeric.label", label.into())?;
        if scale > MAX_SCALE {
            return Err(TapeError::invalid(
                "numeric.scale",
                "must be at most stock_domain::numeric::MAX_SCALE",
            ));
        }
        Ok(NumericObservation { label, raw, scale })
    }

    /// The comparison label.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// The unscaled integer value.
    pub const fn raw(&self) -> i128 {
        self.raw
    }

    /// The decimal exponent.
    pub const fn scale(&self) -> u8 {
        self.scale
    }

    /// Framed hash input for this observation.
    fn hash_value(&self) -> String {
        let mut buf = String::new();
        buf.push_str("label=");
        framed(&mut buf, &self.label);
        buf.push('\n');
        buf.push_str("raw=");
        framed(&mut buf, &self.raw.to_string());
        buf.push('\n');
        buf.push_str("scale=");
        framed(&mut buf, &self.scale.to_string());
        buf.push('\n');
        buf
    }
}

/// How far two runs may differ on a numeric label and still be the same
/// decision (`IMP-70` §10 "allowed numeric tolerance").
///
/// The allowance is an absolute count of raw units **at the observation's own
/// scale**, so it is an exact integer comparison with no rounding step of its
/// own. Two observations recorded at *different* scales are always a
/// divergence: a label whose precision changed between runs has changed its
/// contract, and silently rescaling one side would hide that.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct NumericTolerance {
    default_abs_raw: u128,
    per_label: BTreeMap<String, u128>,
}

impl NumericTolerance {
    /// Zero tolerance everywhere — the default for a determinism check.
    pub fn exact() -> Self {
        NumericTolerance::default()
    }

    /// Zero tolerance except for the labels named by [`Self::with_label`].
    pub fn with_default(default_abs_raw: u128) -> Self {
        NumericTolerance {
            default_abs_raw,
            per_label: BTreeMap::new(),
        }
    }

    /// Allows `abs_raw` units of difference on one label.
    ///
    /// # Errors
    ///
    /// [`TapeError::InvalidField`] for a blank label.
    pub fn with_label(
        mut self,
        label: impl Into<String>,
        abs_raw: u128,
    ) -> Result<Self, TapeError> {
        let label = non_blank("tolerance.label", label.into())?;
        self.per_label.insert(label, abs_raw);
        Ok(self)
    }

    /// The allowance that applies to `label`.
    pub fn allowed(&self, label: &str) -> u128 {
        self.per_label
            .get(label)
            .copied()
            .unwrap_or(self.default_abs_raw)
    }
}

// ── step items ───────────────────────────────────────────────────────────────

/// One link of a [`DecisionStep`].
///
/// Fields are private and [`StepItem::new`] is the only way to build one —
/// including from serde — so an item cannot exist with a blank id, a
/// fingerprint that is not a digest, or two numeric observations sharing a
/// label (which would make a comparison ambiguous).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "StepItemWire")]
pub struct StepItem {
    /// Which of the eight links this is.
    kind: StepKind,
    /// Identity of the thing this link names — candidate id, scenario id,
    /// order intent id, fill id.
    id: String,
    /// `decision_semantic_fingerprint.v1` of this link
    /// (`stock_domain::fingerprint`), 64 lower-case hex.
    semantic_fingerprint: String,
    /// The causal key this link was processed under.
    ordering: OrderingKey,
    /// Named fixed-point numbers this link produced.
    numeric: Vec<NumericObservation>,
}

/// Untrusted shape of [`StepItem`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StepItemWire {
    kind: StepKind,
    id: String,
    semantic_fingerprint: String,
    ordering: OrderingKey,
    #[serde(default)]
    numeric: Vec<NumericObservation>,
}

impl TryFrom<StepItemWire> for StepItem {
    type Error = TapeError;

    fn try_from(wire: StepItemWire) -> Result<Self, Self::Error> {
        StepItem::new(
            wire.kind,
            wire.id,
            wire.semantic_fingerprint,
            wire.ordering,
            wire.numeric,
        )
    }
}

impl StepItem {
    /// Builds a link.
    ///
    /// # Errors
    ///
    /// [`TapeError::InvalidField`] for a blank id, a blank `ordering.stable_id`
    /// (without it the causal key is not stable, which `IN-0021` forbids), a
    /// `semantic_fingerprint` that is not 64 lower-case hex, or a duplicate
    /// numeric label.
    pub fn new(
        kind: StepKind,
        id: impl Into<String>,
        semantic_fingerprint: impl Into<String>,
        ordering: OrderingKey,
        numeric: Vec<NumericObservation>,
    ) -> Result<StepItem, TapeError> {
        let id = non_blank("step_item.id", id.into())?;
        let semantic_fingerprint = sha256_hex(
            "step_item.semantic_fingerprint",
            semantic_fingerprint.into(),
        )?;
        if ordering.stable_id.trim().is_empty() {
            return Err(TapeError::invalid(
                "step_item.ordering.stable_id",
                "must not be blank",
            ));
        }
        let mut seen: BTreeMap<&str, ()> = BTreeMap::new();
        for observation in &numeric {
            if seen.insert(observation.label(), ()).is_some() {
                return Err(TapeError::DuplicateNumericLabel(
                    observation.label().to_string(),
                ));
            }
        }
        Ok(StepItem {
            kind,
            id,
            semantic_fingerprint,
            ordering,
            numeric,
        })
    }

    /// Which link this is.
    pub const fn kind(&self) -> StepKind {
        self.kind
    }

    /// Identity of the thing this link names.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The semantic fingerprint of this link.
    pub fn semantic_fingerprint(&self) -> &str {
        &self.semantic_fingerprint
    }

    /// The causal key this link was processed under.
    pub const fn ordering(&self) -> &OrderingKey {
        &self.ordering
    }

    /// The named numbers this link produced.
    pub fn numeric(&self) -> &[NumericObservation] {
        &self.numeric
    }

    /// Framed hash input for this link.
    fn hash_value(&self) -> String {
        let mut buf = String::new();
        buf.push_str("kind=");
        framed(&mut buf, self.kind.code());
        buf.push('\n');
        buf.push_str("id=");
        framed(&mut buf, &self.id);
        buf.push('\n');
        buf.push_str("semantic_fingerprint=");
        framed(&mut buf, &self.semantic_fingerprint);
        buf.push('\n');
        buf.push_str("ordering=");
        framed(&mut buf, &ordering_hash_value(&self.ordering));
        buf.push('\n');
        buf.push_str("numeric_count=");
        framed(&mut buf, &self.numeric.len().to_string());
        buf.push('\n');
        for observation in &self.numeric {
            buf.push_str("numeric=");
            framed(&mut buf, &observation.hash_value());
            buf.push('\n');
        }
        buf
    }
}

/// Framed hash input for a causal key.
fn ordering_hash_value(ordering: &OrderingKey) -> String {
    let mut buf = String::new();
    buf.push_str("engine_delivery_seq=");
    framed(&mut buf, &ordering.engine_delivery_seq.to_string());
    buf.push('\n');
    buf.push_str("priority_class=");
    framed(&mut buf, &ordering.priority_class.to_string());
    buf.push('\n');
    buf.push_str("source_seq=");
    framed(&mut buf, &ordering.source_seq.to_string());
    buf.push('\n');
    buf.push_str("stable_id=");
    framed(&mut buf, &ordering.stable_id);
    buf.push('\n');
    buf
}

// ── steps ────────────────────────────────────────────────────────────────────

/// One decision and everything that caused it (`IMP-70` §10).
///
/// Fields are private and [`DecisionStep::new`] is the only way to build one,
/// so a step that records a fill without an order intent cannot exist.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "DecisionStepWire")]
pub struct DecisionStep {
    /// The market facts this decision was derived from — the causal head.
    market_fact_ids: Vec<EventId>,
    /// Candidate created, promoted, demoted or invalidated.
    candidate_transition: Option<StepItem>,
    /// Scenario revision the decision was evaluated against.
    scenario_revision: Option<StepItem>,
    /// Entry or position-management intent.
    entry_pm_intent: Option<StepItem>,
    /// Capital arbitration result.
    capital_decision: Option<StepItem>,
    /// Validated order intent.
    order_intent: Option<StepItem>,
    /// Broker fill.
    fill: Option<StepItem>,
    /// Position ledger mutation.
    position_mutation: Option<StepItem>,
    /// Closed or censored outcome.
    outcome: Option<StepItem>,
}

/// Untrusted shape of [`DecisionStep`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionStepWire {
    market_fact_ids: Vec<EventId>,
    #[serde(default)]
    candidate_transition: Option<StepItem>,
    #[serde(default)]
    scenario_revision: Option<StepItem>,
    #[serde(default)]
    entry_pm_intent: Option<StepItem>,
    #[serde(default)]
    capital_decision: Option<StepItem>,
    #[serde(default)]
    order_intent: Option<StepItem>,
    #[serde(default)]
    fill: Option<StepItem>,
    #[serde(default)]
    position_mutation: Option<StepItem>,
    #[serde(default)]
    outcome: Option<StepItem>,
}

impl TryFrom<DecisionStepWire> for DecisionStep {
    type Error = TapeError;

    fn try_from(wire: DecisionStepWire) -> Result<Self, Self::Error> {
        let slots = [
            (StepKind::CandidateTransition, wire.candidate_transition),
            (StepKind::ScenarioRevision, wire.scenario_revision),
            (StepKind::EntryPmIntent, wire.entry_pm_intent),
            (StepKind::CapitalDecision, wire.capital_decision),
            (StepKind::OrderIntent, wire.order_intent),
            (StepKind::Fill, wire.fill),
            (StepKind::PositionMutation, wire.position_mutation),
            (StepKind::Outcome, wire.outcome),
        ];
        let mut items = Vec::new();
        for (expected, item) in slots {
            let Some(item) = item else { continue };
            // The wire names the slot *and* the item names its kind. Placing by
            // kind alone would silently relocate an item that arrived in the
            // wrong field, turning a malformed document into a different —
            // valid-looking — decision.
            if item.kind() != expected {
                return Err(TapeError::StepKindMismatch {
                    field: expected.field(),
                    kind: item.kind().code(),
                });
            }
            items.push(item);
        }
        DecisionStep::new(wire.market_fact_ids, items)
    }
}

impl DecisionStep {
    /// Builds a step from its market facts and its links.
    ///
    /// Each item is placed in the slot its own [`StepItem::kind`] names, so the
    /// caller cannot file a fill under the order-intent slot.
    ///
    /// # Errors
    ///
    /// - [`TapeError::InvalidField`] if `market_fact_ids` is empty. A decision
    ///   with no market fact behind it has no provenance to replay against
    ///   (`IMP-70` §3), and the causal chain of §10 starts at the facts.
    /// - [`TapeError::EmptyStep`] if `items` is empty: a step that records
    ///   nothing has no causal key and nothing to compare.
    /// - [`TapeError::DuplicateStepKind`] if two items claim the same link.
    /// - [`TapeError::CausalOrder`] if a link is present while a *required*
    ///   earlier link is absent.
    /// - [`TapeError::StepOrderingRegression`] if the present links do not run
    ///   in causal order: each one's [`OrderingKey`] must be strictly after the
    ///   previous present link's. Equality is refused for the same reason
    ///   [`DecisionTape::push`] refuses it — two links at one causal position
    ///   is an ambiguity, not an order.
    ///
    /// `market_fact_ids` are **not** order-checked. They are the inputs a
    /// decision was derived from, not links the engine processed in sequence;
    /// several facts routinely share one delivery position, and they carry no
    /// [`OrderingKey`] of their own.
    pub fn new(
        market_fact_ids: Vec<EventId>,
        items: Vec<StepItem>,
    ) -> Result<DecisionStep, TapeError> {
        if market_fact_ids.is_empty() {
            return Err(TapeError::invalid(
                "decision_step.market_fact_ids",
                "must name at least one market fact",
            ));
        }
        if items.is_empty() {
            return Err(TapeError::EmptyStep);
        }

        let mut slots: [Option<StepItem>; 8] = [None, None, None, None, None, None, None, None];
        for item in items {
            let index = item.kind().index();
            if slots[index].is_some() {
                return Err(TapeError::DuplicateStepKind(item.kind().code()));
            }
            slots[index] = Some(item);
        }

        // Exact causal order (§10): a present link needs every required link
        // before it.
        for (index, kind) in StepKind::ALL.into_iter().enumerate() {
            if slots[index].is_none() {
                continue;
            }
            for (earlier_index, earlier) in StepKind::ALL.into_iter().enumerate().take(index) {
                if earlier.required() && slots[earlier_index].is_none() {
                    return Err(TapeError::CausalOrder {
                        present: kind.code(),
                        missing: earlier.code(),
                    });
                }
            }
        }

        // Exact causal order, second half (`GPT-AUTO-CHECK-0019` P0-2): the
        // present links must also *run* in that order. Optional links may be
        // skipped, but no present link may carry a key that is earlier than, or
        // equal to, the key of the present link before it.
        {
            let mut previous: Option<(StepKind, &OrderingKey)> = None;
            for (index, kind) in StepKind::ALL.into_iter().enumerate() {
                let Some(item) = slots[index].as_ref() else {
                    continue;
                };
                if let Some((earlier_kind, earlier_ordering)) = previous
                    && item.ordering() <= earlier_ordering
                {
                    return Err(TapeError::StepOrderingRegression {
                        earlier: earlier_kind.code(),
                        later: kind.code(),
                    });
                }
                previous = Some((kind, item.ordering()));
            }
        }

        let [
            candidate_transition,
            scenario_revision,
            entry_pm_intent,
            capital_decision,
            order_intent,
            fill,
            position_mutation,
            outcome,
        ] = slots;

        Ok(DecisionStep {
            market_fact_ids,
            candidate_transition,
            scenario_revision,
            entry_pm_intent,
            capital_decision,
            order_intent,
            fill,
            position_mutation,
            outcome,
        })
    }

    /// The market facts this decision was derived from.
    pub fn market_fact_ids(&self) -> &[EventId] {
        &self.market_fact_ids
    }

    /// The link occupying `kind`'s slot, if any.
    pub fn item(&self, kind: StepKind) -> Option<&StepItem> {
        match kind {
            StepKind::CandidateTransition => self.candidate_transition.as_ref(),
            StepKind::ScenarioRevision => self.scenario_revision.as_ref(),
            StepKind::EntryPmIntent => self.entry_pm_intent.as_ref(),
            StepKind::CapitalDecision => self.capital_decision.as_ref(),
            StepKind::OrderIntent => self.order_intent.as_ref(),
            StepKind::Fill => self.fill.as_ref(),
            StepKind::PositionMutation => self.position_mutation.as_ref(),
            StepKind::Outcome => self.outcome.as_ref(),
        }
    }

    /// Every slot in causal order, present or not.
    pub fn slots(&self) -> [(StepKind, Option<&StepItem>); 8] {
        StepKind::ALL.map(|kind| (kind, self.item(kind)))
    }

    /// How many links this step recorded.
    pub fn item_count(&self) -> usize {
        StepKind::ALL
            .into_iter()
            .filter(|kind| self.item(*kind).is_some())
            .count()
    }

    /// Lowest causal key among the present links.
    ///
    /// A step always has at least one link ([`TapeError::EmptyStep`]), so this
    /// is never `None` for a constructed step; the `Option` exists only because
    /// the minimum of a possibly-empty iterator is one.
    pub fn head_ordering(&self) -> Option<&OrderingKey> {
        StepKind::ALL
            .into_iter()
            .filter_map(|kind| self.item(kind))
            .map(StepItem::ordering)
            .min()
    }

    /// Highest causal key among the present links.
    pub fn tail_ordering(&self) -> Option<&OrderingKey> {
        StepKind::ALL
            .into_iter()
            .filter_map(|kind| self.item(kind))
            .map(StepItem::ordering)
            .max()
    }

    /// Framed hash input for this step.
    fn hash_value(&self) -> String {
        let mut buf = String::new();
        buf.push_str("market_fact_count=");
        framed(&mut buf, &self.market_fact_ids.len().to_string());
        buf.push('\n');
        for id in &self.market_fact_ids {
            buf.push_str("market_fact_id=");
            framed(&mut buf, id.as_str());
            buf.push('\n');
        }
        for (kind, item) in self.slots() {
            buf.push_str(kind.field());
            buf.push('=');
            let value = item.map(StepItem::hash_value);
            framed_option(&mut buf, value.as_deref());
            buf.push('\n');
        }
        buf
    }
}

// ── terminal accounting ──────────────────────────────────────────────────────

/// Opening capital of a run — the left-hand side of the `IMP-40` §8
/// conservation equation.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "CapitalOpeningWire")]
pub struct CapitalOpening {
    /// Cash the run started with.
    opening_cash: i128,
    /// Cash deposited during the run.
    external_inflows: i128,
    /// Cash withdrawn during the run.
    external_outflows: i128,
    /// Decimal exponent shared by all three amounts.
    scale: u8,
}

/// Untrusted shape of [`CapitalOpening`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CapitalOpeningWire {
    opening_cash: i128,
    external_inflows: i128,
    external_outflows: i128,
    scale: u8,
}

impl TryFrom<CapitalOpeningWire> for CapitalOpening {
    type Error = TapeError;

    fn try_from(wire: CapitalOpeningWire) -> Result<Self, Self::Error> {
        CapitalOpening::new(
            wire.opening_cash,
            wire.external_inflows,
            wire.external_outflows,
            wire.scale,
        )
    }
}

impl CapitalOpening {
    /// Builds an opening.
    ///
    /// # Errors
    ///
    /// [`TapeError::InvalidField`] for a scale above
    /// `stock_domain::numeric::MAX_SCALE`.
    pub const fn new(
        opening_cash: i128,
        external_inflows: i128,
        external_outflows: i128,
        scale: u8,
    ) -> Result<CapitalOpening, TapeError> {
        if scale > MAX_SCALE {
            return Err(TapeError::ScaleOutOfRange);
        }
        Ok(CapitalOpening {
            opening_cash,
            external_inflows,
            external_outflows,
            scale,
        })
    }

    /// Cash the run started with.
    pub const fn opening_cash(&self) -> i128 {
        self.opening_cash
    }

    /// Cash deposited during the run.
    pub const fn external_inflows(&self) -> i128 {
        self.external_inflows
    }

    /// Cash withdrawn during the run.
    pub const fn external_outflows(&self) -> i128 {
        self.external_outflows
    }

    /// Decimal exponent of the three amounts.
    pub const fn scale(&self) -> u8 {
        self.scale
    }
}

/// The axes of [`TerminalAccounting`], in hash and comparison order.
pub const TERMINAL_ACCOUNTING_FIELDS: [&str; 7] = [
    "cash",
    "reserved",
    "deployed",
    "unsettled",
    "fees",
    "realized_pnl",
    "scale",
];

/// Where the capital of a run ended up (`IMP-70` §10 axis 5, `IMP-40` §8).
///
/// Every amount is an unscaled integer at a shared `scale`; none of them is a
/// float, because this is the accounting a replay is accepted or rejected on
/// (`IMP-CODE-RULES` §3).
///
/// `fees` and `realized_pnl` are **adjustments** and carry their own sign, as
/// §8 writes them (`realized_fees_and_tax_adjustment`,
/// `realized_pnl_adjustment`): realized fees are normally negative.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "TerminalAccountingWire")]
pub struct TerminalAccounting {
    /// Free cash (`cash_available`).
    cash: i128,
    /// Cash reserved against open intents (`cash_reserved`).
    reserved: i128,
    /// Cost basis of open positions (`deployed_cost`).
    deployed: i128,
    /// Sold-but-unsettled proceeds (`unsettled`).
    unsettled: i128,
    /// Realized fee and tax adjustment.
    fees: i128,
    /// Realized P&L adjustment.
    realized_pnl: i128,
    /// Decimal exponent shared by every amount.
    scale: u8,
}

/// Untrusted shape of [`TerminalAccounting`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct TerminalAccountingWire {
    cash: i128,
    reserved: i128,
    deployed: i128,
    unsettled: i128,
    fees: i128,
    realized_pnl: i128,
    scale: u8,
}

impl TryFrom<TerminalAccountingWire> for TerminalAccounting {
    type Error = TapeError;

    fn try_from(wire: TerminalAccountingWire) -> Result<Self, Self::Error> {
        TerminalAccounting::new(
            wire.cash,
            wire.reserved,
            wire.deployed,
            wire.unsettled,
            wire.fees,
            wire.realized_pnl,
            wire.scale,
        )
    }
}

impl TerminalAccounting {
    /// Builds a terminal accounting.
    ///
    /// # Errors
    ///
    /// [`TapeError::ScaleOutOfRange`] for a scale above
    /// `stock_domain::numeric::MAX_SCALE`.
    pub const fn new(
        cash: i128,
        reserved: i128,
        deployed: i128,
        unsettled: i128,
        fees: i128,
        realized_pnl: i128,
        scale: u8,
    ) -> Result<TerminalAccounting, TapeError> {
        if scale > MAX_SCALE {
            return Err(TapeError::ScaleOutOfRange);
        }
        Ok(TerminalAccounting {
            cash,
            reserved,
            deployed,
            unsettled,
            fees,
            realized_pnl,
            scale,
        })
    }

    /// Free cash.
    pub const fn cash(&self) -> i128 {
        self.cash
    }

    /// Cash reserved against open intents.
    pub const fn reserved(&self) -> i128 {
        self.reserved
    }

    /// Cost basis of open positions.
    pub const fn deployed(&self) -> i128 {
        self.deployed
    }

    /// Sold-but-unsettled proceeds.
    pub const fn unsettled(&self) -> i128 {
        self.unsettled
    }

    /// Realized fee and tax adjustment.
    pub const fn fees(&self) -> i128 {
        self.fees
    }

    /// Realized P&L adjustment.
    pub const fn realized_pnl(&self) -> i128 {
        self.realized_pnl
    }

    /// Decimal exponent of every amount.
    pub const fn scale(&self) -> u8 {
        self.scale
    }

    /// The seven axes as integers, in [`TERMINAL_ACCOUNTING_FIELDS`] order.
    pub const fn axes(&self) -> [i128; 7] {
        [
            self.cash,
            self.reserved,
            self.deployed,
            self.unsettled,
            self.fees,
            self.realized_pnl,
            self.scale as i128,
        ]
    }

    /// Whether `IMP-40` §8 capital conservation holds against `opening`:
    ///
    /// ```text
    /// opening_cash + external_inflows - external_outflows
    ///   == cash + reserved + deployed + unsettled + fees + realized_pnl
    /// ```
    ///
    /// Fails closed: a scale that disagrees with `opening`, or an arithmetic
    /// overflow, is `false` rather than a rescale or a wrap. Comparing amounts
    /// recorded at two different exponents would be comparing two different
    /// quantities.
    pub fn invariant_holds(&self, opening: &CapitalOpening) -> bool {
        if opening.scale() != self.scale {
            return false;
        }
        let left = opening
            .opening_cash()
            .checked_add(opening.external_inflows())
            .and_then(|value| value.checked_sub(opening.external_outflows()));
        let right = [
            self.cash,
            self.reserved,
            self.deployed,
            self.unsettled,
            self.fees,
            self.realized_pnl,
        ]
        .into_iter()
        .try_fold(0i128, |acc, term| acc.checked_add(term));
        match (left, right) {
            (Some(left), Some(right)) => left == right,
            _ => false,
        }
    }

    /// Lower-case sha256 hex over the framed seven axes — the
    /// `terminal_accounting_hash` of a [`crate::replay::ReproCapsule`].
    pub fn accounting_hash(&self) -> String {
        let mut buf = String::new();
        buf.push_str(TERMINAL_ACCOUNTING_RULE_ID);
        buf.push('\n');
        for (field, value) in TERMINAL_ACCOUNTING_FIELDS.into_iter().zip(self.axes()) {
            buf.push_str(field);
            buf.push('=');
            framed(&mut buf, &value.to_string());
            buf.push('\n');
        }
        hex::encode(Sha256::digest(buf.as_bytes()))
    }
}

// ── diff ─────────────────────────────────────────────────────────────────────

/// One link's fingerprint seen from both runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FingerprintDivergence {
    /// Step this link belongs to.
    pub step_index: usize,
    /// Which link.
    pub kind: StepKind,
    /// Fingerprint the left tape recorded.
    pub left: String,
    /// Fingerprint the right tape recorded.
    pub right: String,
}

/// Why one numeric label diverged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NumericDivergenceKind {
    /// Both runs recorded the label but at different exponents, so the two
    /// numbers are not the same quantity.
    ScaleMismatch {
        /// Exponent the left tape recorded.
        left_scale: u8,
        /// Exponent the right tape recorded.
        right_scale: u8,
    },
    /// Both runs recorded the label at one exponent and the gap is wider than
    /// the tolerance allows.
    OutOfTolerance {
        /// Absolute difference in raw units.
        delta_abs_raw: u128,
        /// What [`NumericTolerance`] allowed for this label.
        allowed_abs_raw: u128,
    },
    /// Only the right tape recorded the label.
    MissingLeft,
    /// Only the left tape recorded the label.
    MissingRight,
}

/// One numeric label that diverged beyond tolerance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NumericDivergence {
    /// Step this link belongs to.
    pub step_index: usize,
    /// Which link.
    pub kind: StepKind,
    /// The label.
    pub label: String,
    /// Raw value the left tape recorded, if it recorded one.
    pub left_raw: Option<i128>,
    /// Raw value the right tape recorded, if it recorded one.
    pub right_raw: Option<i128>,
    /// Why it counts as a divergence.
    pub detail: NumericDivergenceKind,
}

/// One axis of the terminal accounting seen from both runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalFieldDivergence {
    /// Axis name, from [`TERMINAL_ACCOUNTING_FIELDS`].
    pub field: &'static str,
    /// Value the left tape recorded.
    pub left: i128,
    /// Value the right tape recorded.
    pub right: i128,
}

/// How the terminal accounting of two runs failed to agree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalAccountingDivergence {
    /// At least one run did not seal a terminal accounting. An unsealed tape is
    /// not "zero", and two unsealed tapes are not agreement; both are runs
    /// whose books were never closed (`GPT-AUTO-CHECK-0016` P0-2).
    Presence {
        /// Whether the left tape was sealed.
        left_sealed: bool,
        /// Whether the right tape was sealed.
        right_sealed: bool,
    },
    /// Both runs sealed, and these axes differ. Compared exactly:
    /// [`NumericTolerance`] is §10's axis 4, and the accounting is axis 5.
    Fields(Vec<TerminalFieldDivergence>),
}

/// The five comparison axes of `IMP-70` §10.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TapeDiff {
    /// Axis 1 — `(left, right)` when the two runs recorded a different number
    /// of decision links.
    pub event_count_mismatch: Option<(usize, usize)>,
    /// Axis 2 — the first `(step index, field path)` where the causal shape
    /// differs: a link present in one run and absent in the other, a different
    /// id, a different causal key, or a different market-fact head.
    pub first_causal_divergence: Option<(usize, &'static str)>,
    /// Axis 3 — links both runs recorded whose semantic fingerprints differ.
    pub fingerprint_divergences: Vec<FingerprintDivergence>,
    /// Axis 4 — numeric labels whose gap exceeds the allowed tolerance. Labels
    /// inside tolerance are absent.
    pub numeric_divergences: Vec<NumericDivergence>,
    /// Axis 5 — terminal accounting agreement. Two *unsealed* runs are a
    /// divergence, not agreement: an unfinished run is not evidence.
    pub terminal_accounting: Result<(), TerminalAccountingDivergence>,
}

impl TapeDiff {
    /// Whether all five axes agree.
    pub fn is_identical(&self) -> bool {
        self.event_count_mismatch.is_none()
            && self.first_causal_divergence.is_none()
            && self.fingerprint_divergences.is_empty()
            && self.numeric_divergences.is_empty()
            && self.terminal_accounting.is_ok()
    }
}

/// One link's fingerprint, located in the tape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FingerprintEntry<'a> {
    /// Step this link belongs to.
    pub step_index: usize,
    /// Which link.
    pub kind: StepKind,
    /// The link's `decision_semantic_fingerprint.v1`.
    pub fingerprint: &'a str,
}

// ── tape ─────────────────────────────────────────────────────────────────────

/// An append-only sequence of [`DecisionStep`]s plus the terminal accounting of
/// the run (`IMP-70` §10).
///
/// There is no way to remove or rewrite a step: the whole value of a golden
/// tape is that it is what the run actually did.
#[derive(Clone, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "DecisionTapeWire")]
pub struct DecisionTape {
    /// Steps in causal order.
    steps: Vec<DecisionStep>,
    /// Terminal accounting, once the run's books are closed.
    terminal: Option<TerminalAccounting>,
    /// The opening the terminal accounting was proved against. Present exactly
    /// when `terminal` is: the proof travels with the claim, so a restored tape
    /// re-proves conservation instead of trusting the document.
    opening: Option<CapitalOpening>,
}

/// Untrusted shape of [`DecisionTape`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionTapeWire {
    #[serde(default)]
    steps: Vec<DecisionStep>,
    #[serde(default)]
    terminal: Option<TerminalAccounting>,
    #[serde(default)]
    opening: Option<CapitalOpening>,
}

impl TryFrom<DecisionTapeWire> for DecisionTape {
    type Error = TapeError;

    fn try_from(wire: DecisionTapeWire) -> Result<Self, Self::Error> {
        // Re-pushed rather than assigned: a deserialized tape passes exactly
        // the same monotonic check a live one does, so a hand-edited document
        // cannot smuggle in a step that went backwards in causal order.
        let mut tape = DecisionTape::new();
        for step in wire.steps {
            tape.push(step)?;
        }
        // The seal goes through the same proof a live run does
        // (`GPT-AUTO-CHECK-0016` P0-1): a hand-written document cannot become a
        // completed run merely by being syntactically well-formed.
        match (wire.terminal, wire.opening) {
            (None, None) => {}
            (Some(terminal), Some(opening)) => tape.seal(terminal, &opening)?,
            (Some(_), None) => {
                return Err(TapeError::invalid(
                    "decision_tape.opening",
                    "a sealed tape must carry the opening its accounting was proved against",
                ));
            }
            (None, Some(_)) => {
                return Err(TapeError::invalid(
                    "decision_tape.terminal",
                    "an opening without a terminal accounting seals nothing",
                ));
            }
        }
        Ok(tape)
    }
}

impl DecisionTape {
    /// An empty tape.
    pub fn new() -> DecisionTape {
        DecisionTape::default()
    }

    /// Appends a step.
    ///
    /// # Errors
    ///
    /// [`TapeError::OrderingRegression`] if the step's lowest causal key is not
    /// strictly after the previous step's highest one. `IN-0021` makes
    /// [`OrderingKey`] the only scheduling order there is, so a tape whose
    /// steps go backwards in that key is not a record of a run this engine
    /// could have produced. Equality is refused too: two steps at one causal
    /// position is the ambiguity [`crate::queue::Overload::Duplicate`] already
    /// refuses upstream.
    ///
    /// [`TapeError::Sealed`] if the terminal accounting was already recorded —
    /// a sealed tape is closed.
    pub fn push(&mut self, step: DecisionStep) -> Result<(), TapeError> {
        if self.terminal.is_some() {
            return Err(TapeError::Sealed);
        }
        if let Some(previous) = self.steps.last() {
            // Both are `Some` for any constructed step (`TapeError::EmptyStep`).
            if let (Some(previous_tail), Some(head)) =
                (previous.tail_ordering(), step.head_ordering())
                && head <= previous_tail
            {
                return Err(TapeError::OrderingRegression {
                    previous: previous_tail.clone(),
                    pushed: head.clone(),
                });
            }
        }
        self.steps.push(step);
        Ok(())
    }

    /// Proves `IMP-40` §8 capital conservation, records the terminal accounting
    /// and closes the tape.
    ///
    /// The opening is a parameter rather than an assumption: conservation is a
    /// relation between what the run started with and what it ended with, so
    /// the tape stores both and a restored tape re-proves the same relation.
    ///
    /// # Errors
    ///
    /// [`TapeError::Sealed`] if it was already sealed. Overwriting it would let
    /// a second pass restate the books of a run that already ended.
    ///
    /// [`TapeError::TerminalAccountingViolated`] if
    /// [`TerminalAccounting::invariant_holds`] is false against `opening` —
    /// including a scale that disagrees or an arithmetic overflow, both of
    /// which fail closed. A run whose books do not balance may not become a
    /// completed run (`GPT-AUTO-CHECK-0016` P0-1, IN-0023).
    pub fn seal(
        &mut self,
        terminal: TerminalAccounting,
        opening: &CapitalOpening,
    ) -> Result<(), TapeError> {
        if self.terminal.is_some() {
            return Err(TapeError::Sealed);
        }
        if !terminal.invariant_holds(opening) {
            return Err(TapeError::TerminalAccountingViolated);
        }
        self.terminal = Some(terminal);
        self.opening = Some(*opening);
        Ok(())
    }

    /// The steps, in causal order.
    pub fn steps(&self) -> &[DecisionStep] {
        &self.steps
    }

    /// How many steps the tape holds.
    pub fn step_count(&self) -> usize {
        self.steps.len()
    }

    /// §10 axis 1 — how many decision links the run recorded.
    ///
    /// Market fact ids are inputs, not decisions, and are not counted here;
    /// they take part in [`Self::causal_hash`] and in the causal comparison.
    pub fn event_count(&self) -> usize {
        self.steps.iter().map(DecisionStep::item_count).sum()
    }

    /// The terminal accounting, if the tape was sealed.
    pub const fn terminal(&self) -> Option<&TerminalAccounting> {
        self.terminal.as_ref()
    }

    /// The opening the terminal accounting was proved against. `Some` exactly
    /// when [`Self::terminal`] is.
    pub const fn opening(&self) -> Option<&CapitalOpening> {
        self.opening.as_ref()
    }

    /// Whether the run's books were closed and proved.
    pub const fn is_sealed(&self) -> bool {
        self.terminal.is_some()
    }

    /// Lower-case sha256 hex chaining every step into one digest.
    ///
    /// Each step's digest takes the previous digest as an input, so a step
    /// inserted, removed or reordered anywhere changes the result — a plain
    /// digest over a concatenation would not distinguish two tapes that hold
    /// the same steps in a different order once the per-step framing is equal.
    ///
    /// The terminal accounting is deliberately **not** an input: it has its own
    /// [`TerminalAccounting::accounting_hash`], and `IMP-70` §12 carries the
    /// two as separate capsule fields.
    ///
    /// An empty tape hashes the genesis input, so it has a defined value rather
    /// than a special case.
    pub fn causal_hash(&self) -> String {
        let mut previous = {
            let mut buf = String::new();
            buf.push_str(TAPE_RULE_ID);
            buf.push('\n');
            buf.push_str("genesis=");
            framed(&mut buf, TAPE_RULE_ID);
            buf.push('\n');
            hex::encode(Sha256::digest(buf.as_bytes()))
        };
        for (index, step) in self.steps.iter().enumerate() {
            let mut buf = String::new();
            buf.push_str(TAPE_RULE_ID);
            buf.push('\n');
            buf.push_str("previous=");
            framed(&mut buf, &previous);
            buf.push('\n');
            buf.push_str("index=");
            framed(&mut buf, &index.to_string());
            buf.push('\n');
            buf.push_str("step=");
            framed(&mut buf, &step.hash_value());
            buf.push('\n');
            previous = hex::encode(Sha256::digest(buf.as_bytes()));
        }
        previous
    }

    /// Every recorded link's semantic fingerprint, in causal order.
    pub fn semantic_fingerprints(&self) -> Vec<FingerprintEntry<'_>> {
        let mut out = Vec::new();
        for (step_index, step) in self.steps.iter().enumerate() {
            for (kind, item) in step.slots() {
                if let Some(item) = item {
                    out.push(FingerprintEntry {
                        step_index,
                        kind,
                        fingerprint: item.semantic_fingerprint(),
                    });
                }
            }
        }
        out
    }

    /// Compares two runs on the five axes of `IMP-70` §10.
    ///
    /// All five axes are always evaluated over the steps both tapes have, so
    /// one divergence never hides another; only the *causal* axis is reported
    /// as "first", because after the causal shape diverges the later positions
    /// no longer denote the same decisions.
    ///
    /// The shared prefix is scanned before the lengths are compared, so a tape
    /// that diverges at step 0 *and* stops early reports step 0 — the earliest
    /// real divergence — rather than the position where it ran out of steps.
    pub fn compare(&self, other: &DecisionTape, tolerance: &NumericTolerance) -> TapeDiff {
        let event_count_mismatch = (self.event_count() != other.event_count())
            .then(|| (self.event_count(), other.event_count()));

        let mut first_causal_divergence = None;
        let mut fingerprint_divergences = Vec::new();
        let mut numeric_divergences = Vec::new();

        for (step_index, (left_step, right_step)) in
            self.steps.iter().zip(other.steps.iter()).enumerate()
        {
            if first_causal_divergence.is_none()
                && left_step.market_fact_ids() != right_step.market_fact_ids()
            {
                first_causal_divergence = Some((step_index, "market_fact_ids"));
            }
            for (kind, left_item) in left_step.slots() {
                let right_item = right_step.item(kind);
                let [presence, id_path, ordering_path] = kind.paths();
                match (left_item, right_item) {
                    (None, None) => {}
                    (Some(_), None) | (None, Some(_)) => {
                        if first_causal_divergence.is_none() {
                            first_causal_divergence = Some((step_index, presence));
                        }
                    }
                    (Some(left), Some(right)) => {
                        if first_causal_divergence.is_none() && left.id() != right.id() {
                            first_causal_divergence = Some((step_index, id_path));
                        }
                        if first_causal_divergence.is_none() && left.ordering() != right.ordering()
                        {
                            first_causal_divergence = Some((step_index, ordering_path));
                        }
                        if left.semantic_fingerprint() != right.semantic_fingerprint() {
                            fingerprint_divergences.push(FingerprintDivergence {
                                step_index,
                                kind,
                                left: left.semantic_fingerprint().to_string(),
                                right: right.semantic_fingerprint().to_string(),
                            });
                        }
                        compare_numeric(
                            step_index,
                            kind,
                            left,
                            right,
                            tolerance,
                            &mut numeric_divergences,
                        );
                    }
                }
            }
        }

        // Length last (`GPT-AUTO-CHECK-0019` P1-3): a tape that both diverges
        // at step 0 and is shorter has its first divergence at step 0, and
        // filling the field in advance would hide it behind the missing tail.
        if first_causal_divergence.is_none() && self.step_count() != other.step_count() {
            first_causal_divergence =
                Some((self.step_count().min(other.step_count()), "step_count"));
        }

        TapeDiff {
            event_count_mismatch,
            first_causal_divergence,
            fingerprint_divergences,
            numeric_divergences,
            terminal_accounting: compare_terminal(self.terminal(), other.terminal()),
        }
    }
}

/// §10 axis 4 for one pair of links.
fn compare_numeric(
    step_index: usize,
    kind: StepKind,
    left: &StepItem,
    right: &StepItem,
    tolerance: &NumericTolerance,
    out: &mut Vec<NumericDivergence>,
) {
    // `BTreeMap` rather than `HashMap`: the divergence list is part of a
    // reproducible report, so its order may not depend on a hasher.
    let left_by_label: BTreeMap<&str, &NumericObservation> = left
        .numeric()
        .iter()
        .map(|value| (value.label(), value))
        .collect();
    let right_by_label: BTreeMap<&str, &NumericObservation> = right
        .numeric()
        .iter()
        .map(|value| (value.label(), value))
        .collect();
    let mut labels: Vec<&str> = left_by_label.keys().copied().collect();
    for label in right_by_label.keys() {
        if !left_by_label.contains_key(label) {
            labels.push(label);
        }
    }
    labels.sort_unstable();

    for label in labels {
        let allowed = tolerance.allowed(label);
        match (left_by_label.get(label), right_by_label.get(label)) {
            (Some(left_value), Some(right_value)) => {
                if left_value.scale() != right_value.scale() {
                    out.push(NumericDivergence {
                        step_index,
                        kind,
                        label: label.to_string(),
                        left_raw: Some(left_value.raw()),
                        right_raw: Some(right_value.raw()),
                        detail: NumericDivergenceKind::ScaleMismatch {
                            left_scale: left_value.scale(),
                            right_scale: right_value.scale(),
                        },
                    });
                    continue;
                }
                let delta = left_value.raw().abs_diff(right_value.raw());
                if delta > allowed {
                    out.push(NumericDivergence {
                        step_index,
                        kind,
                        label: label.to_string(),
                        left_raw: Some(left_value.raw()),
                        right_raw: Some(right_value.raw()),
                        detail: NumericDivergenceKind::OutOfTolerance {
                            delta_abs_raw: delta,
                            allowed_abs_raw: allowed,
                        },
                    });
                }
            }
            (None, Some(right_value)) => out.push(NumericDivergence {
                step_index,
                kind,
                label: label.to_string(),
                left_raw: None,
                right_raw: Some(right_value.raw()),
                detail: NumericDivergenceKind::MissingLeft,
            }),
            (Some(left_value), None) => out.push(NumericDivergence {
                step_index,
                kind,
                label: label.to_string(),
                left_raw: Some(left_value.raw()),
                right_raw: None,
                detail: NumericDivergenceKind::MissingRight,
            }),
            (None, None) => {}
        }
    }
}

/// §10 axis 5.
fn compare_terminal(
    left: Option<&TerminalAccounting>,
    right: Option<&TerminalAccounting>,
) -> Result<(), TerminalAccountingDivergence> {
    match (left, right) {
        // Two unclosed runs are not two matching runs (`GPT-AUTO-CHECK-0016`
        // P0-2): an absent accounting is an unfinished run, not agreement.
        (None, None) | (Some(_), None) | (None, Some(_)) => {
            Err(TerminalAccountingDivergence::Presence {
                left_sealed: left.is_some(),
                right_sealed: right.is_some(),
            })
        }
        (Some(left), Some(right)) => {
            let fields: Vec<TerminalFieldDivergence> = TERMINAL_ACCOUNTING_FIELDS
                .into_iter()
                .zip(left.axes().into_iter().zip(right.axes()))
                .filter(|(_, (left, right))| left != right)
                .map(|(field, (left, right))| TerminalFieldDivergence { field, left, right })
                .collect();
            if fields.is_empty() {
                Ok(())
            } else {
                Err(TerminalAccountingDivergence::Fields(fields))
            }
        }
    }
}
