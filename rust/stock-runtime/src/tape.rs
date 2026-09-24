//! Golden Decision Tape (`plan/impl/IMP-70-VALIDATION.md` §10).
//!
//! A run's decision links follow one another in the order §10 writes them:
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
//! but they do not form one chain per decision. A live run interleaves its
//! candidates, fills one order in parts, and decides on a position from the
//! scenario revision the position was opened on. So each [`TapeLink`] names
//! the link that caused it (`parent`) and, where a cause lies outside its own
//! path, the link it must follow (`after`): a run's links form a forest.
//!
//! A [`DecisionTape`] is that forest **as a log** — every link in the order
//! the run issued it, each [`OrderingKey`] strictly after the last — plus the
//! terminal accounting of the run. [`DecisionTape::push_link`] is the only way
//! a link joins it, and it proves each link against the links already there.
//! A root-to-leaf path is a [`DecisionStep`]; [`DecisionTape::paths`] and
//! [`assemble_paths`] derive paths, and no tape records one.
//!
//! [`DecisionTape::compare`] answers the only question the tape exists for:
//! did two runs decide the same thing? §10 fixes the five axes that question
//! decomposes into — event count, exact causal order, semantic fingerprint,
//! allowed numeric tolerance, terminal accounting invariant — and [`TapeDiff`]
//! carries exactly those five, link by link.
//!
//! # Why the order is enforced and not merely recorded
//!
//! A path with a fill but no order intent is not a path with a missing field;
//! it is a claim that capital moved without a decision behind it. `PLAN.md`
//! S8 §G accepts this work on "동일 Tape + ABI/seed → 동일 intent
//! hash", which is only meaningful if a tape cannot record a causally
//! impossible run in the first place. So both halves of §10's "exact causal
//! order" are checked in [`DecisionStep::new`] rather than asserted by a
//! reviewer reading the JSON: the prerequisite chain
//! ([`TapeError::CausalOrder`]) and the order the present links actually ran in
//! ([`TapeError::StepOrderingRegression`]). [`DecisionTape::push_link`] applies
//! both to the path of every link it records, so every prefix of every path on
//! a tape is a valid step.
//!
//! # Why the tape is a log of links
//!
//! A link on the way to several leaves — the candidate and scenario of an
//! order that filled twice — lies on several paths. A tape that recorded paths
//! would hold one copy per path, and the copies could disagree: a different
//! fingerprint in one, an order under a different parent in each, a prefix
//! recorded alone and again inside its completion. A log holds every link
//! once, so there is no copy to disagree with, and deserializing a tape is
//! replaying its log through [`DecisionTape::push_link`], which re-proves
//! every rule a live run was held to. The log is also the order `IN-0021`
//! makes deterministic: one engine sequence, one number per link, so two links
//! on one [`OrderingKey`] are refused wherever they sit.
//!
//! [`TapeLink::after`] carries the causal edge a tree cannot hold. A
//! position-management decision is caused by the scenario revision its
//! position was opened on, and it must also follow the position's latest
//! mutation, which lies on another path. With `after` naming that mutation,
//! an exit decided before the entry filled cannot be recorded.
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

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};
use stock_domain::numeric::MAX_SCALE;
use stock_domain::time::OrderingKey;

use crate::error::TapeError;
use crate::event::EventId;

/// Rule id that leads every [`DecisionTape::causal_hash`] input.
///
/// Changing the framing, or the rule a tape is admitted under, changes this
/// string, so two rules can never collide on one digest: a digest also says
/// which admission rule produced the tape it hashes. `v2` is the link log —
/// links in issuance order, each framed with its parent, its `after` and its
/// own market facts (module docs, [`DecisionTape::causal_hash`]).
pub const TAPE_RULE_ID: &str = "golden_decision_tape.v2";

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
/// difference of two `i64` extremes without wrapping. The value itself lies
/// within [`NUMERIC_RAW_MIN`]`..=`[`NUMERIC_RAW_MAX`] — every `i64` and every
/// `u64` — the integers a JSON record carries exactly, so whatever is recorded
/// can be read back.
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

/// The smallest [`NumericObservation`] raw value: `i64::MIN`.
pub const NUMERIC_RAW_MIN: i128 = i64::MIN as i128;
/// The largest [`NumericObservation`] raw value: `u64::MAX`.
pub const NUMERIC_RAW_MAX: i128 = u64::MAX as i128;

/// Untrusted shape of [`NumericObservation`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct NumericObservationWire {
    label: String,
    #[serde(deserialize_with = "raw_integer")]
    raw: i128,
    scale: u8,
}

/// Reads `raw` as whatever integer the deserializer holds.
///
/// A tape travels inside internally tagged envelopes (the host's control
/// `Wire`), which serde buffers before it knows the variant. That buffer has
/// no 128-bit integer, so asking it for an `i128` fails however small the
/// number is ("i128 is not supported"). Asking for any value instead takes the
/// integer as it was buffered — an `i64` or a `u64` from JSON, an `i128` or a
/// `u128` from a format that has them — and refuses everything else: a JSON
/// integer beyond `u64` or below `i64` reaches serde as a rounded `f64`, and a
/// record is refused rather than rounded.
fn raw_integer<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<i128, D::Error> {
    struct Raw;
    impl serde::de::Visitor<'_> for Raw {
        type Value = i128;

        fn expecting(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.write_str("an integer")
        }

        fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<i128, E> {
            Ok(i128::from(value))
        }

        fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<i128, E> {
            Ok(i128::from(value))
        }

        fn visit_i128<E: serde::de::Error>(self, value: i128) -> Result<i128, E> {
            Ok(value)
        }

        fn visit_u128<E: serde::de::Error>(self, value: u128) -> Result<i128, E> {
            i128::try_from(value).map_err(|_| {
                E::invalid_value(serde::de::Unexpected::Other("an integer above i128"), &self)
            })
        }
    }
    deserializer.deserialize_any(Raw)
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
    /// [`TapeError::InvalidField`] for a blank label, a raw value outside
    /// [`NUMERIC_RAW_MIN`]`..=`[`NUMERIC_RAW_MAX`] (a record that could not be
    /// read back), or a scale above `stock_domain::numeric::MAX_SCALE` — the
    /// same ceiling `Fixed` enforces, so a tape cannot record a precision the
    /// engine cannot represent.
    pub fn new(label: impl Into<String>, raw: i128, scale: u8) -> Result<Self, TapeError> {
        let label = non_blank("numeric.label", label.into())?;
        if !(NUMERIC_RAW_MIN..=NUMERIC_RAW_MAX).contains(&raw) {
            return Err(TapeError::invalid(
                "numeric.raw",
                "must lie within i64::MIN..=u64::MAX, the integers a JSON record carries exactly",
            ));
        }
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

/// One causal path and the market facts behind it (`IMP-70` §10): a root
/// candidate transition down to one link, at most one link per kind.
///
/// Fields are private and [`DecisionStep::new`] is the only way to build one,
/// so a step that records a fill without an order intent cannot exist. A tape
/// records links, not steps: [`DecisionTape::paths`] derives its steps. A
/// producer holding a single chain — a scan's entry prefix, the prefix an
/// execution plan carries — builds its step directly.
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
    ///   [`DecisionTape::push_link`] refuses a second link on one key — two
    ///   links at one causal position is an ambiguity, not an order.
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

    /// Highest causal key among the present links — the key of the link the
    /// path ends on, which is the order [`DecisionTape::paths`] lists paths in.
    ///
    /// A step always has at least one link ([`TapeError::EmptyStep`]), so this
    /// is never `None` for a constructed step; the `Option` exists only because
    /// the maximum of a possibly-empty iterator is one.
    pub fn tail_ordering(&self) -> Option<&OrderingKey> {
        StepKind::ALL
            .into_iter()
            .filter_map(|kind| self.item(kind))
            .map(StepItem::ordering)
            .max()
    }
}

// ── links ────────────────────────────────────────────────────────────────────

/// One decision link as its producer issued it: the [`StepItem`], the link
/// that caused it, the link it must follow, and the market facts its decision
/// read.
///
/// A producer emits links, never paths. [`DecisionTape::push_link`] proves
/// each one against the links recorded before it, and [`assemble_paths`]
/// against the rest of a set; no rule below is a property of one link alone,
/// so the fields are public like a draft's.
///
/// * `link_id` — `<KIND_CODE>:<item id>` ([`TapeLink::link_id_for`]). A link
///   is identified by what it names, so a second link naming the same item is
///   a duplicate, not a sibling.
/// * `parent` — the `link_id` of the link that caused this one; `None` for a
///   root. The parent is recorded before this link and its [`StepKind`] comes
///   strictly first.
/// * `after` — the `link_id` of a causal predecessor outside this link's own
///   path; `None` when the parent is the only one. It is recorded before this
///   link and is none of its ancestors. A position-management decision names
///   the latest `POSITION_MUTATION` of the position it manages here, so an
///   exit cannot be recorded before the position exists.
/// * `market_fact_ids` — the facts this link's decision read, and only those.
///   A root names at least one: every path starts at the facts it was derived
///   from. A later link may name none.
/// * `item` — the link itself.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TapeLink {
    /// `<KIND_CODE>:<item id>`.
    pub link_id: String,
    /// The causing link's `link_id`; `None` for a root.
    pub parent: Option<String>,
    /// A causal predecessor outside this link's own path, by `link_id`.
    pub after: Option<String>,
    /// The market facts this link's decision read.
    pub market_fact_ids: Vec<EventId>,
    /// The link.
    pub item: StepItem,
}

impl TapeLink {
    /// Builds a link whose `link_id` is spelled from `item`, the one spelling
    /// [`DecisionTape::push_link`] accepts, following nothing but its parent.
    pub fn new(parent: Option<String>, market_fact_ids: Vec<EventId>, item: StepItem) -> TapeLink {
        TapeLink {
            link_id: TapeLink::link_id_for(item.kind(), item.id()),
            parent,
            after: None,
            market_fact_ids,
            item,
        }
    }

    /// This link, following `after` as well as its parent.
    pub fn with_after(mut self, after: impl Into<String>) -> TapeLink {
        self.after = Some(after.into());
        self
    }

    /// The `link_id` of the link that names `item_id` as a `kind`:
    /// `<KIND_CODE>:<item id>`.
    ///
    /// A producer that kept only an item id — the scenario revision a position
    /// was opened on, the position's latest mutation — names that link with
    /// this.
    pub fn link_id_for(kind: StepKind, item_id: &str) -> String {
        format!("{}:{item_id}", kind.code())
    }

    /// Framed hash input for this link: its identity, both causal references
    /// and its own market facts — not the facts of a path through it, so a
    /// fact read by one link never looks like a fact read by another.
    fn hash_value(&self) -> String {
        let mut buf = String::new();
        buf.push_str("link_id=");
        framed(&mut buf, &self.link_id);
        buf.push('\n');
        buf.push_str("parent=");
        framed_option(&mut buf, self.parent.as_deref());
        buf.push('\n');
        buf.push_str("after=");
        framed_option(&mut buf, self.after.as_deref());
        buf.push('\n');
        buf.push_str("market_fact_count=");
        framed(&mut buf, &self.market_fact_ids.len().to_string());
        buf.push('\n');
        for id in &self.market_fact_ids {
            buf.push_str("market_fact_id=");
            framed(&mut buf, id.as_str());
            buf.push('\n');
        }
        buf.push_str("item=");
        framed(&mut buf, &self.item.hash_value());
        buf.push('\n');
        buf
    }
}

/// The step `chain` spells, root first: its links' items, and their market
/// facts in path order, each fact kept at its first appearance.
fn step_of(chain: &[&TapeLink]) -> Result<DecisionStep, TapeError> {
    let mut seen: BTreeSet<&EventId> = BTreeSet::new();
    let mut market_fact_ids: Vec<EventId> = Vec::new();
    for link in chain {
        for fact in &link.market_fact_ids {
            if seen.insert(fact) {
                market_fact_ids.push(fact.clone());
            }
        }
    }
    let items = chain.iter().map(|link| link.item.clone()).collect();
    DecisionStep::new(market_fact_ids, items)
}

/// Derives the paths of a set of links, whatever order the set arrived in —
/// links read back from storage, links from several producers.
///
/// Identity is judged first, over the whole set in `link_id` order, so which
/// duplicate is named never depends on arrival order. The links are then
/// recorded in the order their keys say they were issued (ties by `link_id`)
/// through [`DecisionTape::push_link`], so a set is held to every rule a live
/// tape is, two links on one key included, and the paths are that tape's
/// [`DecisionTape::paths`].
///
/// # Errors
///
/// [`TapeError::DuplicateLinkId`] for the smallest `link_id` carried twice,
/// before anything else; then whatever [`DecisionTape::push_link`] refuses for
/// the first link, in key order, that breaks a rule. A parent issued after its
/// child is, from the child's side, a parent not recorded before it
/// ([`TapeError::UnknownParent`]).
pub fn assemble_paths(links: &[TapeLink]) -> Result<Vec<DecisionStep>, TapeError> {
    let mut ids: Vec<&str> = links.iter().map(|link| link.link_id.as_str()).collect();
    ids.sort_unstable();
    if let Some(pair) = ids.windows(2).find(|pair| pair[0] == pair[1]) {
        return Err(TapeError::DuplicateLinkId(pair[0].to_string()));
    }
    let mut issued: Vec<&TapeLink> = links.iter().collect();
    issued.sort_by(|left, right| {
        left.item
            .ordering()
            .cmp(right.item.ordering())
            .then_with(|| left.link_id.cmp(&right.link_id))
    });
    DecisionTape::from_links(issued.into_iter().cloned())?.paths()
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
    /// Position of the link in both logs.
    pub link_index: usize,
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
    /// Position of the link in both logs.
    pub link_index: usize,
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

/// The five comparison axes of `IMP-70` §10, over the two link logs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TapeDiff {
    /// Axis 1 — `(left, right)` when the two runs recorded a different number
    /// of decision links.
    pub event_count_mismatch: Option<(usize, usize)>,
    /// Axis 2 — the first `(link index, field)` where the causal record
    /// differs, the fields in [`CAUSAL_FIELDS`] order: another link issued at
    /// that position (`link_id`), another cause (`parent`), another predecessor
    /// (`after`), other market facts read (`market_fact_ids`), or another
    /// causal key (`ordering`). `link_count` when one log ends first.
    pub first_causal_divergence: Option<(usize, &'static str)>,
    /// Axis 3 — links of one kind at one position whose semantic fingerprints
    /// differ.
    pub fingerprint_divergences: Vec<FingerprintDivergence>,
    /// Axis 4 — numeric labels of links of one kind at one position whose gap
    /// exceeds the allowed tolerance. Labels inside tolerance are absent.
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

/// The fields of one link [`DecisionTape::compare`] reads the causal record
/// from, in the order a divergence is looked for — the names
/// [`TapeDiff::first_causal_divergence`] reports, besides `link_count`.
pub const CAUSAL_FIELDS: [&str; 5] = ["link_id", "parent", "after", "market_fact_ids", "ordering"];

/// One link's fingerprint, located in the tape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FingerprintEntry<'a> {
    /// Position of the link in the log.
    pub link_index: usize,
    /// Which link.
    pub kind: StepKind,
    /// The link's `decision_semantic_fingerprint.v1`.
    pub fingerprint: &'a str,
}

// ── tape ─────────────────────────────────────────────────────────────────────

/// The log of a run's decision links, in the order the run issued them, plus
/// the terminal accounting of the run (`IMP-70` §10).
///
/// The log is the tape's whole content. [`Self::push_link`] is the only way a
/// link joins it; paths are derived ([`Self::paths`]), never recorded, so a
/// link on several paths exists once (module docs). There is no way to remove
/// or rewrite a link: the whole value of a golden tape is that it is what the
/// run actually did.
#[derive(Clone, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "DecisionTapeWire")]
pub struct DecisionTape {
    /// Links in issuance order, each key strictly after the one before.
    links: Vec<TapeLink>,
    /// Terminal accounting, once the run's books are closed.
    terminal: Option<TerminalAccounting>,
    /// The opening the terminal accounting was proved against. Present exactly
    /// when `terminal` is: the proof travels with the claim, so a restored tape
    /// re-proves conservation instead of trusting the document.
    opening: Option<CapitalOpening>,
    /// `link_id` → position in `links`. Derived from `links` and never
    /// written: the replay that deserializes a tape rebuilds it.
    #[serde(skip)]
    index: BTreeMap<String, usize>,
}

/// Untrusted shape of [`DecisionTape`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionTapeWire {
    #[serde(default)]
    links: Vec<TapeLink>,
    #[serde(default)]
    terminal: Option<TerminalAccounting>,
    #[serde(default)]
    opening: Option<CapitalOpening>,
}

impl TryFrom<DecisionTapeWire> for DecisionTape {
    type Error = TapeError;

    fn try_from(wire: DecisionTapeWire) -> Result<Self, Self::Error> {
        // Replayed rather than assigned: every link of a deserialized tape is
        // proved against the links before it exactly as a live one was, so a
        // hand-edited document can neither reorder the log nor give a link a
        // parent, a predecessor or a path it did not have.
        let mut tape = DecisionTape::from_links(wire.links)?;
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

    /// Builds an unsealed tape by recording `links` through
    /// [`Self::push_link`] in the order given — the order the run issued them,
    /// which is the order a stored log reads back in by key.
    ///
    /// # Errors
    ///
    /// Whatever [`Self::push_link`] refuses for the first link that breaks a
    /// rule. Nothing is reordered here: the order is part of what is proved.
    pub fn from_links(
        links: impl IntoIterator<Item = TapeLink>,
    ) -> Result<DecisionTape, TapeError> {
        let mut tape = DecisionTape::new();
        for link in links {
            tape.push_link(link)?;
        }
        Ok(tape)
    }

    /// Records the next link the run issued.
    ///
    /// # Errors
    ///
    /// In this order, and a refused link leaves the tape exactly as it was:
    ///
    /// 1. [`TapeError::Sealed`] once the books are closed.
    /// 2. [`TapeError::InvalidField`] at `tape_link.link_id` for an id that is
    ///    not [`TapeLink::link_id_for`] its own item, then
    ///    [`TapeError::DuplicateLinkId`] for an id already recorded — a second
    ///    copy of a link, identical or not, is never a second link.
    /// 3. [`TapeError::OrderingRegression`] for a key that is not strictly
    ///    after the last link's. `IN-0021` makes [`OrderingKey`] the one order
    ///    links are issued in, and two links on one key — at a leaf or anywhere
    ///    else — are the ambiguity [`crate::queue::Overload::Duplicate`]
    ///    already refuses upstream.
    /// 4. [`TapeError::InvalidField`] at `tape_link.market_fact_ids` for a root
    ///    that names no market fact.
    /// 5. [`TapeError::UnknownParent`] for a parent not recorded before this
    ///    link, then [`TapeError::LinkKindOrder`] for a parent whose kind does
    ///    not come strictly before this link's.
    /// 6. [`TapeError::UnknownAfter`] for an `after` not recorded before this
    ///    link, then [`TapeError::InvalidField`] at `tape_link.after` for one
    ///    that is already an ancestor of this link: its parent chain says so,
    ///    and a second way to say it is a second thing to disagree.
    /// 7. Whatever [`DecisionStep::new`] refuses for the path from the root
    ///    down to this link — [`TapeError::CausalOrder`] for a path that skips
    ///    a required link, such as a fill whose parent is not an order. Each
    ///    link's path is proved when the link is recorded, so every prefix of
    ///    every path on the tape is a valid step.
    pub fn push_link(&mut self, link: TapeLink) -> Result<(), TapeError> {
        if self.terminal.is_some() {
            return Err(TapeError::Sealed);
        }
        if link.link_id != TapeLink::link_id_for(link.item.kind(), link.item.id()) {
            return Err(TapeError::invalid(
                "tape_link.link_id",
                &format!(
                    "{} must be <KIND_CODE>:<item id> of its own item",
                    link.link_id
                ),
            ));
        }
        if self.index.contains_key(&link.link_id) {
            return Err(TapeError::DuplicateLinkId(link.link_id));
        }
        if let Some(last) = self.links.last()
            && link.item.ordering() <= last.item.ordering()
        {
            return Err(TapeError::OrderingRegression {
                previous: last.item.ordering().clone(),
                pushed: link.item.ordering().clone(),
            });
        }
        if link.parent.is_none() && link.market_fact_ids.is_empty() {
            return Err(TapeError::invalid(
                "tape_link.market_fact_ids",
                &format!(
                    "root {} names no market fact: every path starts at the facts it was derived from",
                    link.link_id
                ),
            ));
        }
        let path = self.path_to(&link)?;
        if let [.., parent, _] = path.as_slice()
            && parent.item.kind() >= link.item.kind()
        {
            return Err(TapeError::LinkKindOrder {
                parent: parent.link_id.clone(),
                child: link.link_id.clone(),
                parent_kind: parent.item.kind().code(),
                child_kind: link.item.kind().code(),
            });
        }
        if let Some(after) = link.after.as_deref() {
            if !self.index.contains_key(after) {
                return Err(TapeError::UnknownAfter {
                    link: link.link_id.clone(),
                    after: after.to_string(),
                });
            }
            if path.iter().any(|ancestor| ancestor.link_id == after) {
                return Err(TapeError::invalid(
                    "tape_link.after",
                    &format!(
                        "{after} is already an ancestor of {}: after names a predecessor outside the link's own path",
                        link.link_id
                    ),
                ));
            }
        }
        step_of(&path)?;
        self.index.insert(link.link_id.clone(), self.links.len());
        self.links.push(link);
        Ok(())
    }

    /// The path from the root down to `link`, root first. Every link on it
    /// but `link` itself is already recorded.
    ///
    /// # Errors
    ///
    /// [`TapeError::UnknownParent`] for a parent that is not recorded. Only
    /// `link`'s own parent can be: a recorded link had its parent proved when
    /// it was recorded, and a parent is always recorded before its child, so
    /// the walk only ever moves back along the log.
    fn path_to<'a>(&'a self, link: &'a TapeLink) -> Result<Vec<&'a TapeLink>, TapeError> {
        let mut path = vec![link];
        let mut current = link;
        while let Some(parent_id) = current.parent.as_deref() {
            let Some(&position) = self.index.get(parent_id) else {
                return Err(TapeError::UnknownParent {
                    link: current.link_id.clone(),
                    parent: parent_id.to_string(),
                });
            };
            current = &self.links[position];
            path.push(current);
        }
        path.reverse();
        Ok(path)
    }

    /// Every `link_id` some recorded link names as its parent.
    fn parents(&self) -> BTreeSet<&str> {
        self.links
            .iter()
            .filter_map(|link| link.parent.as_deref())
            .collect()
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

    /// The links, in issuance order.
    pub fn links(&self) -> &[TapeLink] {
        &self.links
    }

    /// The tape's paths: one [`DecisionStep`] per leaf — a link no other link
    /// names as its parent — from its root down to it, in the order the
    /// leaves were issued, which is the order of their keys. A link on several
    /// paths appears in each; its market facts join each path at their first
    /// appearance.
    ///
    /// # Errors
    ///
    /// What [`DecisionStep::new`] refuses — which [`Self::push_link`] already
    /// proved of every path, so a tape built through it never fails here.
    pub fn paths(&self) -> Result<Vec<DecisionStep>, TapeError> {
        let parents = self.parents();
        self.links
            .iter()
            .filter(|link| !parents.contains(link.link_id.as_str()))
            .map(|leaf| self.path_to(leaf).and_then(|path| step_of(&path)))
            .collect()
    }

    /// How many paths the tape holds — one per leaf.
    pub fn step_count(&self) -> usize {
        let parents = self.parents();
        self.links
            .iter()
            .filter(|link| !parents.contains(link.link_id.as_str()))
            .count()
    }

    /// §10 axis 1 — how many decision links the run recorded. A link counts
    /// once, however many paths it lies on.
    ///
    /// Market fact ids are inputs, not decisions, and are not counted here;
    /// they take part in [`Self::causal_hash`] and in the causal comparison.
    pub fn event_count(&self) -> usize {
        self.links.len()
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

    /// Lower-case sha256 hex chaining every link into one digest, in log
    /// order.
    ///
    /// Each link's digest takes the previous digest as an input, so a link
    /// inserted, removed or reordered anywhere changes the result — a plain
    /// digest over a concatenation would not distinguish two logs that hold
    /// the same links in a different order once the per-link framing is
    /// equal. A link is framed with its `link_id`, `parent`, `after`, its own
    /// market facts and its item, so a fact moved from one link to another
    /// changes the digest even where every path would read the same facts.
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
        for (index, link) in self.links.iter().enumerate() {
            let mut buf = String::new();
            buf.push_str(TAPE_RULE_ID);
            buf.push('\n');
            buf.push_str("previous=");
            framed(&mut buf, &previous);
            buf.push('\n');
            buf.push_str("index=");
            framed(&mut buf, &index.to_string());
            buf.push('\n');
            buf.push_str("link=");
            framed(&mut buf, &link.hash_value());
            buf.push('\n');
            previous = hex::encode(Sha256::digest(buf.as_bytes()));
        }
        previous
    }

    /// Every recorded link's semantic fingerprint, in log order.
    pub fn semantic_fingerprints(&self) -> Vec<FingerprintEntry<'_>> {
        self.links
            .iter()
            .enumerate()
            .map(|(link_index, link)| FingerprintEntry {
                link_index,
                kind: link.item.kind(),
                fingerprint: link.item.semantic_fingerprint(),
            })
            .collect()
    }

    /// Compares two runs on the five axes of `IMP-70` §10, link by link in log
    /// order.
    ///
    /// All five axes are always evaluated over the links both logs have, so
    /// one divergence never hides another; only the *causal* axis is reported
    /// as "first", because after the causal record diverges the later
    /// positions no longer denote the same decisions. Fingerprints and numbers
    /// are compared between links of one kind at one position: links of two
    /// kinds are not two versions of one decision, and the causal axis already
    /// names the position.
    ///
    /// The shared prefix is scanned before the lengths are compared, so a log
    /// that diverges at link 0 *and* stops early reports link 0 — the earliest
    /// real divergence — rather than the position where it ran out of links.
    pub fn compare(&self, other: &DecisionTape, tolerance: &NumericTolerance) -> TapeDiff {
        let event_count_mismatch = (self.event_count() != other.event_count())
            .then(|| (self.event_count(), other.event_count()));

        let mut first_causal_divergence = None;
        let mut fingerprint_divergences = Vec::new();
        let mut numeric_divergences = Vec::new();

        for (link_index, (left, right)) in self.links.iter().zip(other.links.iter()).enumerate() {
            if first_causal_divergence.is_none() {
                let agree = [
                    left.link_id == right.link_id,
                    left.parent == right.parent,
                    left.after == right.after,
                    left.market_fact_ids == right.market_fact_ids,
                    left.item.ordering() == right.item.ordering(),
                ];
                first_causal_divergence = CAUSAL_FIELDS
                    .into_iter()
                    .zip(agree)
                    .find(|&(_, agree)| !agree)
                    .map(|(field, _)| (link_index, field));
            }
            let kind = left.item.kind();
            if kind != right.item.kind() {
                continue;
            }
            if left.item.semantic_fingerprint() != right.item.semantic_fingerprint() {
                fingerprint_divergences.push(FingerprintDivergence {
                    link_index,
                    kind,
                    left: left.item.semantic_fingerprint().to_string(),
                    right: right.item.semantic_fingerprint().to_string(),
                });
            }
            compare_numeric(
                link_index,
                kind,
                &left.item,
                &right.item,
                tolerance,
                &mut numeric_divergences,
            );
        }

        // Length last (`GPT-AUTO-CHECK-0019` P1-3): a log that both diverges
        // at link 0 and is shorter has its first divergence at link 0, and
        // filling the field in advance would hide it behind the missing tail.
        if first_causal_divergence.is_none() && self.links.len() != other.links.len() {
            first_causal_divergence = Some((self.links.len().min(other.links.len()), "link_count"));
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
    link_index: usize,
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
                        link_index,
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
                        link_index,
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
                link_index,
                kind,
                label: label.to_string(),
                left_raw: None,
                right_raw: Some(right_value.raw()),
                detail: NumericDivergenceKind::MissingLeft,
            }),
            (Some(left_value), None) => out.push(NumericDivergence {
                link_index,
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
