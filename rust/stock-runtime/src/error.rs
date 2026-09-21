//! The crate's refusal types.
//!
//! Nothing here is recoverable by substituting a default. A refused envelope is
//! handed back to the caller unchanged (`IMP-CODE-RULES` §10): the runtime
//! kernel never discards an event to make an error go away, because a dropped
//! P0/P1/P2 event is exactly the failure `plan/impl/IMP-40-LIFECYCLE.md` §3
//! forbids.
//!
//! [`RuntimeError`] is the live kernel's refusal: a malformed id, a capacity of
//! zero, a class that has no in-process queue, a threshold table that is not
//! ordered — and, for the human/operations half of the kernel
//! ([`crate::lifecycle`], [`crate::reaper`], [`crate::alert`]), a transition
//! outside the table, a shutdown step out of order, a step that would abandon
//! pending work, and a clock that ran backwards. Queue admission failures are
//! **not** in it — they carry the refused envelope with them and live in
//! [`crate::queue::Overload`].
//!
//! [`TapeError`] is the offline half: [`crate::tape`] and [`crate::replay`]
//! record and compare runs rather than schedule them, and what they refuse is a
//! causally impossible tape or an under-specified replay identity. It is a
//! separate enum because a caller comparing two runs must be able to match on
//! [`TapeError::CausalOrder`] without also handling queue and priority variants
//! that no tape can ever produce.
//!
//! [`TrialError`] is the same split applied once more. [`crate::trial`] refuses
//! what happens *before* a run: an under-specified experiment, an interval used
//! in a role it was not assigned, a price comparison across two scales. By the
//! reasoning above, a caller registering a trial must be able to match on
//! [`TrialError::RoleMismatch`] without also handling `Sealed` or
//! `CausalOrder`, which no `TrialSpec` can ever produce. It also carries the
//! refusals of the two records built from a finished run —
//! [`crate::promotion`]'s evidence bundle and [`crate::no_trade`]'s memory of
//! what was never entered — because both are read by the same promotion
//! decision as the trial registry itself.
//!
//! [`ReleaseError`] is the release half ([`crate::release`]): a manifest that
//! does not identify a build, a rollback run out of order, a traceability row
//! that contradicts itself, an acceptance document assembled from evidence that
//! is not there. It is separate for the same reason again — a caller promoting
//! a build matches on [`ReleaseError::DirtyBuild`] and never on a tape's causal
//! order.

use thiserror::Error;

use stock_domain::time::OrderingKey;

use crate::trial::DataRole;

/// Every way the runtime kernel refuses to build or configure something.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RuntimeError {
    /// A field failed its own validation — a blank id, a zero capacity, a
    /// ratio above 100 %, a recovery count of zero.
    #[error("invalid field {field}: {reason}")]
    InvalidField {
        /// Dotted field path.
        field: String,
        /// Why it was refused.
        reason: String,
    },

    /// The envelope's [`stock_domain::time::OrderingKey::priority_class`] does
    /// not match the class its payload kind resolves to.
    ///
    /// Refused rather than corrected: the ordering key is what the whole system
    /// sorts by, so a mis-tagged key would make one event sort in a place no
    /// other component agrees with.
    #[error(
        "priority class mismatch: payload kind {kind} resolves to {expected} but the ordering key carries {found}"
    )]
    PriorityClassMismatch {
        /// Contract code of the payload kind.
        kind: &'static str,
        /// Class the payload kind resolves to, as `OrderingKey` encodes it.
        expected: u8,
        /// Class the ordering key actually carried.
        found: u8,
    },

    /// This priority class has no in-process queue. P5 research runs as its own
    /// process/job (`IMP-40` §3), so there is nothing here to construct.
    #[error("priority class {0} has no in-process queue")]
    OutOfProcess(&'static str),

    /// A transition the machine's table does not contain
    /// (`plan/impl/IMP-60-HUMAN-OPS.md` §8, §13).
    ///
    /// Refused rather than clamped to the nearest legal state: a service that
    /// slid from `DRAINING` back to `READY`, or an incident that reported itself
    /// `REVIEWED` from `DETECTED`, would be a state nobody can reconstruct the
    /// history of. The machine keeps the state it had.
    #[error("{machine}: {from} → {to} is not a transition")]
    IllegalTransition {
        /// Which state machine refused.
        machine: &'static str,
        /// State it is in.
        from: &'static str,
        /// State that was attempted.
        to: &'static str,
    },

    /// A graceful-shutdown step completed out of the fixed §10 order.
    ///
    /// Covers skipping ahead, repeating a finished step and completing anything
    /// after the sequence ended (`expected` is then `"NONE"`). §10's order is
    /// the safety property itself — "flush durable" after "release lease" is a
    /// flush nobody is fencing.
    #[error("shutdown order: expected {expected}, attempted {attempted}")]
    ShutdownOrder {
        /// The step that must come next.
        expected: &'static str,
        /// The step that was attempted.
        attempted: &'static str,
    },

    /// A shutdown step was completed while work it must not abandon is still
    /// outstanding (`IMP-60` §10 and its "graceful shutdown pending order
    /// safety" acceptance, OPS-17).
    #[error(
        "{step} refused: {pending_orders} pending order(s) and {capital_reservations} capital reservation(s) outstanding"
    )]
    PendingWork {
        /// Contract code of the refused step.
        step: &'static str,
        /// Orders still live at or unanswered by the broker.
        pending_orders: u32,
        /// Capital reservations neither released nor deployed.
        capital_reservations: u32,
    },

    /// An instant arrived that precedes the one already recorded.
    ///
    /// The same rule `stock_domain::sqlite::LeasePolicy::age_ns` applies to the
    /// writer lease: a clock that went backwards is an incident, never a
    /// negative age and never evidence for an action.
    #[error("clock regression at {field}: {now_ns} is before {previous_ns}")]
    ClockRegression {
        /// Dotted field path of the instant that moved backwards.
        field: &'static str,
        /// The instant that arrived.
        now_ns: i64,
        /// The instant already on record.
        previous_ns: i64,
    },

    /// A readiness statement was made about a condition this service does not
    /// have (`IMP-60` §8 assigns each condition to exactly one service).
    ///
    /// Refused rather than ignored: an execd condition recorded against the
    /// runtime would be a readiness the runtime never actually checked.
    #[error("{kind} has no readiness condition {condition}")]
    ConditionNotRequired {
        /// Contract code of the service.
        kind: &'static str,
        /// Contract code of the condition.
        condition: &'static str,
    },

    /// Readiness was asked of a service `IMP-60` §8 declares no conditions for.
    ///
    /// §9 forbids treating "the process is up" as ready, and that applies
    /// hardest where no conditions were written down: answering `READY` for an
    /// empty condition set would be exactly that refusal inverted.
    #[error("{0} has no declared readiness conditions (IMP-60 §8)")]
    ReadinessUndeclared(&'static str),

    /// The alert ledger holds no row with this id.
    ///
    /// Refused rather than created on the spot: a delivery failure or an
    /// acknowledgement for an alert that was never raised is a wiring fault, and
    /// inventing the row would hide it (`IMP-60` §12).
    #[error("unknown alert: {0}")]
    UnknownAlert(String),

    /// A contract string did not name a known variant.
    #[error("unknown code: {0}")]
    UnknownCode(String),
}

impl RuntimeError {
    /// Shorthand for [`RuntimeError::InvalidField`].
    pub(crate) fn invalid(field: &str, reason: &str) -> RuntimeError {
        RuntimeError::InvalidField {
            field: field.to_string(),
            reason: reason.to_string(),
        }
    }
}

/// Every way a golden decision tape or a replay identity is refused
/// (`plan/impl/IMP-70-VALIDATION.md` §10~§12).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TapeError {
    /// A field failed its own validation — a blank id, a fingerprint that is
    /// not a digest, an empty market-fact list.
    #[error("invalid field {field}: {reason}")]
    InvalidField {
        /// Dotted field path.
        field: String,
        /// Why it was refused.
        reason: String,
    },

    /// A scale above `stock_domain::numeric::MAX_SCALE`.
    #[error("scale out of range: must be at most stock_domain::numeric::MAX_SCALE")]
    ScaleOutOfRange,

    /// A step recorded a link while a required earlier link was absent
    /// (`IMP-70` §10 "exact causal order").
    ///
    /// Refused rather than tolerated: a fill with no order intent behind it is
    /// a record of capital moving without a decision, which is the one thing a
    /// golden tape exists to make impossible.
    #[error("causal order violated: {present} is present but the required {missing} is missing")]
    CausalOrder {
        /// Contract code of the link that was present.
        present: &'static str,
        /// Contract code of the required link that was missing.
        missing: &'static str,
    },

    /// Two links of one step carry causal keys that run backwards or land on
    /// one position (`IMP-70` §10 "exact causal order",
    /// `GPT-AUTO-CHECK-0019` P0-2).
    ///
    /// Presence alone is not the causal chain: a step whose scenario revision
    /// was processed *before* the candidate transition it revises encodes a run
    /// this engine could not have produced, and a shadow comparison built on it
    /// would explain a divergence with a history that never happened.
    #[error(
        "causal ordering regression inside a step: {later} does not come strictly after {earlier}"
    )]
    StepOrderingRegression {
        /// Contract code of the earlier link in causal order.
        earlier: &'static str,
        /// Contract code of the later link, whose key was not strictly after.
        later: &'static str,
    },

    /// A step carried no link at all: nothing to order it by, nothing to
    /// compare.
    #[error("empty decision step: a step must record at least one link")]
    EmptyStep,

    /// Two links claimed the same slot of one step.
    #[error("duplicate step kind: {0}")]
    DuplicateStepKind(&'static str),

    /// A deserialized step carried a link in the wrong field.
    #[error("step kind mismatch: field {field} carries a {kind} item")]
    StepKindMismatch {
        /// The field the item arrived in.
        field: &'static str,
        /// The kind the item itself declared.
        kind: &'static str,
    },

    /// Two numeric observations of one link shared a label, which would make a
    /// tolerance comparison ambiguous.
    #[error("duplicate numeric label: {0}")]
    DuplicateNumericLabel(String),

    /// A step was appended whose lowest ordering key is not strictly after the
    /// previous step's highest one (`IN-0021`).
    #[error("ordering key regression: pushed {pushed:?} is not after {previous:?}")]
    OrderingRegression {
        /// Highest ordering key already on the tape.
        previous: OrderingKey,
        /// Lowest ordering key of the refused step.
        pushed: OrderingKey,
    },

    /// A terminal accounting failed `IMP-40` §8 capital conservation against
    /// the opening it was sealed with (`GPT-AUTO-CHECK-0016` P0-1, IN-0023).
    ///
    /// Refused at the seal boundary rather than reported later: a sealed tape
    /// is a completed run, and a completed run whose books do not balance is
    /// not evidence of anything. `IMP-70` §10 makes the accounting invariant
    /// one of the five comparison axes, so a tape that could be sealed with
    /// impossible books would be hashed, compared and promoted as if it were a
    /// real run.
    #[error(
        "terminal accounting violates capital conservation against the declared opening (IMP-40 §8)"
    )]
    TerminalAccountingViolated,

    /// The tape's books are closed: no further step, no second seal.
    #[error("tape is sealed: its terminal accounting is already recorded")]
    Sealed,

    /// A contract string did not name a known variant.
    #[error("unknown code: {0}")]
    UnknownCode(String),
}

impl TapeError {
    /// Shorthand for [`TapeError::InvalidField`].
    pub(crate) fn invalid(field: &str, reason: &str) -> TapeError {
        TapeError::InvalidField {
            field: field.to_string(),
            reason: reason.to_string(),
        }
    }
}

/// Every way a trial registration, a purge/embargo request or a label is
/// refused (`plan/impl/IMP-70-VALIDATION.md` §1, §2, §4, §13).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TrialError {
    /// A field failed its own validation — a blank id, an empty dataset
    /// generation list, `variants_tested == 0`, a level on the wrong side of
    /// the entry.
    #[error("invalid field {field}: {reason}")]
    InvalidField {
        /// Dotted field path.
        field: String,
        /// Why it was refused.
        reason: String,
    },

    /// A window that does not run forwards.
    ///
    /// Refused rather than normalised: a reversed data window names no data at
    /// all, and `IMP-70` §1 would still hash it into a distinct trial that the
    /// overfitting gate counts.
    #[error("invalid range: end_ns {end_ns} is not after start_ns {start_ns}")]
    InvalidRange {
        /// Start of the refused window.
        start_ns: i64,
        /// End of the refused window.
        end_ns: i64,
    },

    /// An interval was handed to [`crate::trial::purge`] on a side its
    /// [`crate::trial::DataRole`] does not permit.
    ///
    /// Refused rather than computed: role confusion is exactly the failure
    /// `IMP-70` §2 is built to stop, and a purge that accepted the holdout as
    /// training data would return a clean-looking answer for a leaked
    /// experiment.
    #[error("data role mismatch: the {side} side cannot hold a {found} interval")]
    RoleMismatch {
        /// Which side of the purge the interval arrived on.
        side: &'static str,
        /// The role it actually carried.
        found: DataRole,
    },

    /// A `FINAL_UNTOUCHED` interval was opened more times than it was allowed
    /// to be (`IMP-70` §2 *승격 직전 제한 개봉*, `STRATEGY.md` §11 *제한 횟수만
    /// 개봉*).
    ///
    /// Refused rather than recorded with a warning: the limit is what makes the
    /// holdout final, and a ledger that accepted the opening past it would be a
    /// record of an unlimited search. The rows already recorded are untouched by
    /// the refusal — the one thing the ledger must never do is lose an opening
    /// that happened.
    #[error(
        "holdout {holdout_id} is spent: {recorded} of {max_opens} permitted opening(s) are already recorded"
    )]
    HoldoutExhausted {
        /// The holdout that refused.
        holdout_id: String,
        /// Openings the budget permits.
        max_opens: u32,
        /// Openings already on record.
        recorded: u32,
    },

    /// An opening arrived stamped before the last one already recorded.
    ///
    /// The same rule [`RuntimeError::ClockRegression`] applies to the writer
    /// lease, restated for the holdout ledger: an append-only usage record whose
    /// instants run backwards cannot answer "what did we know when", which is
    /// the only question it exists for.
    #[error("holdout {holdout_id} access at {opened_at_ns} precedes the recorded {previous_ns}")]
    HoldoutAccessRegression {
        /// The holdout that refused.
        holdout_id: String,
        /// The instant that arrived.
        opened_at_ns: i64,
        /// The instant already on record.
        previous_ns: i64,
    },

    /// A promotion cited a holdout that was never opened (`IMP-70` §16
    /// `untouched_result`).
    ///
    /// An untouched holdout is the healthy state of a holdout and a refusal for
    /// a promotion at the same time: it has produced no result, and promoting on
    /// one would mean the evidence bundle's untouched slot was filled by
    /// something that never ran.
    #[error("holdout {holdout_id} was never opened: there is no untouched result to promote on")]
    HoldoutUntouched {
        /// The holdout the promotion cited.
        holdout_id: String,
    },

    /// A watched axis moved after the holdout was opened, so its result no
    /// longer describes what is being promoted (`IMP-70` §2: *FINAL_UNTOUCHED
    /// 본 뒤 코드/feature/PM/cost가 바뀌면 더 이상 untouched라고 부르지 않는다*).
    ///
    /// Refused rather than downgraded to a caveat: `STRATEGY.md` §11 makes the
    /// new version a new validation path, and the `IMP-70` 금지 list names
    /// "holdout 본 뒤 같은 version 그대로 untouched" outright.
    #[error(
        "holdout {holdout_id} is no longer untouched: {} changed after it was opened",
        .changed_axes.join(", ")
    )]
    HoldoutBurned {
        /// The holdout the promotion cited.
        holdout_id: String,
        /// The axes that moved, in `crate::holdout::VERSION_AXES` order.
        changed_axes: Vec<&'static str>,
    },

    /// A promotion evidence bundle cited a trial the registry does not hold
    /// (`STRATEGY.md` §11: *불변 trial registry … 에 등록되지 않은 실행은 존재하지
    /// 않는 것으로 본다*).
    ///
    /// Refused rather than registered on the spot: the registry is the record of
    /// how many experiments were run, and a promotion that could add rows to it
    /// while citing them would be a search that counts itself.
    #[error("{field} cites trial {hash}, which is not registered")]
    UnregisteredTrial {
        /// Dotted field path of the list the hash arrived in.
        field: &'static str,
        /// The row hash the registry does not hold.
        hash: String,
    },

    /// A registered trial contradicts a frozen promotion evidence axis
    /// (`IN-0017`, `IMP-70` §16). Registration alone is not evidence binding.
    #[error("trial {hash} contradicts promotion {axis}: lineage={lineage}, bundle={bundle}")]
    LineageMismatch {
        /// Registered row hash, not the execution-only hash.
        hash: String,
        /// First failing axis in `PromotionEvidence::new`'s documented order.
        axis: &'static str,
        /// Frozen value read from the registered row.
        lineage: String,
        /// Contradictory value carried by the evidence bundle.
        bundle: String,
    },

    /// One trial was listed both as ancestry and as a failed sibling
    /// (`IMP-70` §16 `trial_lineage` / `failed_siblings`).
    ///
    /// Refused rather than de-duplicated: the two lists answer different
    /// questions — what this package descends from, and what died beside it —
    /// and a row in both makes the multiplicity count and the lineage disagree
    /// about the same experiment.
    #[error("trial lineage and failed siblings share {}", .hashes.join(", "))]
    LineageOverlap {
        /// The shared row hashes, in hash order.
        hashes: Vec<String>,
    },

    /// A challenger was put forward without all four `IMP-70` §17 passes.
    ///
    /// §17 makes the four a precondition of *replacement*, not a scoring input,
    /// so the missing ones are named and the champion keeps its slot.
    #[error("promotion blocked: missing {}", .missing.join(", "))]
    PromotionBlocked {
        /// Contract codes of the passes that are absent, in §17 order.
        missing: Vec<&'static str>,
    },

    /// The champion slot holds no challenger for this package.
    ///
    /// The same rule [`RuntimeError::UnknownAlert`] applies to the alert ledger:
    /// promoting a package the slot never saw registered would hide a wiring
    /// fault behind a successful-looking promotion.
    #[error("unknown challenger: {package}")]
    UnknownChallenger {
        /// The package id the slot does not hold.
        package: String,
    },

    /// One no-trade record listed the same reason twice (`IMP-70` §15).
    ///
    /// Refused rather than de-duplicated: the reason list is an ordered
    /// sequence that the shadow comparison compares literally, and a repeat
    /// would make two engines that refused for the same causes disagree about
    /// how many causes there were.
    #[error("no-trade record repeats reason {code}")]
    DuplicateNoTradeReason {
        /// Contract code of the repeated reason.
        code: &'static str,
    },

    /// A forward outcome was observed at or before the decision it is supposed
    /// to follow (`IMP-70` §15 *forward outcome*).
    ///
    /// Refused rather than clamped: a label drawn from a window that includes
    /// the decision instant is not a counterfactual, it is the decision read
    /// back, and `STRATEGY.md` §11 keeps the label generation after the fact
    /// precisely to stop hindsight entering the record.
    #[error(
        "forward outcome for {candidate_id} at {observed_at_ns} does not follow the decision at {decided_at_ns}"
    )]
    ForwardOutcomeRegression {
        /// The candidate whose refusal was being labelled.
        candidate_id: String,
        /// The instant the outcome claims to have been observed.
        observed_at_ns: i64,
        /// The decision instant it must follow.
        decided_at_ns: i64,
    },

    /// A second forward outcome was attached to a refusal that already carries
    /// one.
    ///
    /// The same rule [`TapeError::Sealed`] applies to a sealed tape: a label
    /// that can be replaced is a label chosen after seeing which answer was
    /// convenient, and the no-trade memory exists to be evidence.
    #[error("no-trade record {candidate_id}@{decided_at_ns} already carries a forward outcome")]
    ForwardOutcomeAlreadyObserved {
        /// The candidate whose refusal is already labelled.
        candidate_id: String,
        /// Decision instant of that refusal.
        decided_at_ns: i64,
    },

    /// Two different refusals were recorded under one no-trade key.
    ///
    /// Refused rather than overwritten: the memory is append-only, so the row
    /// already recorded stays exactly as it is and the disagreeing axis is
    /// named for the caller to reconcile.
    #[error(
        "no-trade record {candidate_id}@{decided_at_ns} already recorded with a different {field}"
    )]
    NoTradeContradiction {
        /// The candidate the two rows disagree about.
        candidate_id: String,
        /// Decision instant both rows claim.
        decided_at_ns: i64,
        /// First field on which they differ, in record field order.
        field: &'static str,
    },

    /// A forward outcome was attached to a refusal the memory never recorded.
    ///
    /// The same rule [`RuntimeError::UnknownAlert`] applies to the alert
    /// ledger: creating the row here would hide a wiring fault behind a
    /// successful-looking label.
    #[error("unknown no-trade record: {candidate_id}@{decided_at_ns}")]
    UnknownNoTradeRecord {
        /// The candidate the caller named.
        candidate_id: String,
        /// Decision instant the caller named.
        decided_at_ns: i64,
    },

    /// Two prices that must be compared are expressed at different scales.
    ///
    /// Refused rather than rescaled: `stock_domain::numeric::Fixed` compares
    /// `(raw, scale)` literally, and rescaling inside a label would introduce
    /// exactly the rounding that decides a target-before-stop verdict.
    #[error("scale mismatch at {field}: expected {expected}, found {found}")]
    ScaleMismatch {
        /// Dotted field path of the value that disagreed.
        field: String,
        /// The scale the comparison is anchored on.
        expected: u8,
        /// The scale that arrived.
        found: u8,
    },

    /// A contract string did not name a known variant.
    #[error("unknown code: {0}")]
    UnknownCode(String),
}

impl TrialError {
    /// Shorthand for [`TrialError::InvalidField`].
    pub(crate) fn invalid(field: &str, reason: &str) -> TrialError {
        TrialError::InvalidField {
            field: field.to_string(),
            reason: reason.to_string(),
        }
    }
}

/// Every way a release bundle, a rollback, the traceability registry or a
/// platform-100 gate refuses (`plan/impl/IMP-95-100-RELEASE.md`, ladder 95/100).
///
/// A separate enum for the reason the three above are separate: a caller
/// promoting a build must be able to match on [`ReleaseError::DirtyBuild`]
/// without also handling queue, tape and trial variants that no manifest can
/// produce. Every variant here is a refusal to *declare something verified* —
/// none of them is recoverable by substituting a default, because the default
/// would be the "NOT_RUN 을 PASS 처리" the section's 금지 list forbids.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ReleaseError {
    /// A field failed its own validation — a blank id, a hash that is not a
    /// digest, a negative instant, a `PASS` with no evidence.
    #[error("invalid field {field}: {reason}")]
    InvalidField {
        /// Dotted field path.
        field: String,
        /// Why it was refused.
        reason: String,
    },

    /// The manifest was built from a dirty tree (`IMP-95-100` §1 *dirty build는
    /// promotion 불가*, 금지 *dirty tree artifact promote*).
    ///
    /// Refused rather than warned: a dirty build's bytes correspond to no
    /// commit, so no evidence taken against it can ever be re-derived.
    #[error(
        "release bundle {release_bundle_id} was built from a dirty tree and cannot be promoted"
    )]
    DirtyBuild {
        /// The manifest that refused.
        release_bundle_id: String,
    },

    /// A rollback step was attempted out of the §3 order.
    ///
    /// Covers skipping ahead, repeating a completed step and attempting
    /// anything after `READY` (`expected` is then `"NONE"`). The same wording
    /// [`RuntimeError::ShutdownOrder`] uses, for the same reason: the order is
    /// the safety property itself — an active pointer swapped before the
    /// checksum is a swap onto bytes nobody verified.
    #[error("rollback order: expected {expected}, attempted {attempted}")]
    RollbackOrder {
        /// The step that must come next.
        expected: &'static str,
        /// The step that was attempted.
        attempted: &'static str,
    },

    /// The old artifact's recorded digest and the observed digest differ
    /// (`IMP-95-100` §3 *old artifact 존재/checksum*).
    #[error("artifact {artifact} checksum mismatch: expected {expected}, observed {observed}")]
    ChecksumMismatch {
        /// Which artifact was checked.
        artifact: String,
        /// The digest the previous deployment recorded.
        expected: String,
        /// The digest actually observed on disk.
        observed: String,
    },

    /// The rollback was handed an artifact belonging to a different release
    /// bundle (`IMP-95-100` §3 *새 build를 만들어 "rollback"하지 않는다*).
    #[error("rollback must restore release bundle {previous}, not {attempted}")]
    ForeignBundle {
        /// The bundle the previous deployment shipped.
        previous: String,
        /// The bundle the supplied artifact belongs to.
        attempted: String,
    },

    /// The traceability registry already holds this `check_id`
    /// (`IMP-95-100` §7).
    ///
    /// Refused rather than overwritten: two rows under one id is one row whose
    /// history was silently discarded.
    #[error("check {0} is already registered")]
    DuplicateCheck(String),

    /// The registry holds no row with this `check_id`.
    ///
    /// Refused rather than created on the spot, for the reason
    /// [`RuntimeError::UnknownAlert`] gives: a result for a check nobody
    /// registered is a wiring fault, and inventing the row would hide it.
    #[error("unknown check: {0}")]
    UnknownCheck(String),

    /// A verification stamped before the one already on the row.
    ///
    /// The same rule [`RuntimeError::ClockRegression`] applies, restated for
    /// the registry: `last_verified_at` is what "PASS 영구 아님" (§8) is
    /// measured against, and a row whose instants run backwards cannot answer
    /// *was this checked before or after the change*.
    #[error("check {check_id} verified at {verified_at_ns} precedes the recorded {previous_ns}")]
    VerificationRegression {
        /// The check that refused.
        check_id: String,
        /// The instant that arrived.
        verified_at_ns: i64,
        /// The instant already on record.
        previous_ns: i64,
    },

    /// A ladder stage has no required check carrying canonical evidence under
    /// this release bundle (`IMP-95-100` §9 *각 그룹 최소 하나의 canonical
    /// evidence artifact*).
    #[error("ladder stage {stage} has no required check with canonical evidence")]
    MissingGroupEvidence {
        /// Contract code of the stage that is empty.
        stage: &'static str,
    },

    /// A contract string did not name a known variant.
    #[error("unknown code: {0}")]
    UnknownCode(String),
}

impl ReleaseError {
    /// Shorthand for [`ReleaseError::InvalidField`].
    pub(crate) fn invalid(field: &str, reason: &str) -> ReleaseError {
        ReleaseError::InvalidField {
            field: field.to_string(),
            reason: reason.to_string(),
        }
    }
}

/// Pure IPC construction, framing, session and queue refusals (IN-0052).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum IpcError {
    /// A timeout must be explicitly supplied and strictly positive.
    #[error("half-frame timeout must be positive")]
    InvalidTimeout,
    /// Each channel needs a nonzero bounded queue.
    #[error("IPC queue capacity must be positive")]
    InvalidCapacity,
    /// Session identity cannot be blank.
    #[error("IPC session id must not be blank")]
    InvalidSessionId,
    /// Length exceeds this channel's payload budget.
    #[error("IPC payload length {len} exceeds {max}")]
    Oversized {
        /// Declared or supplied payload bytes.
        len: u64,
        /// Maximum payload bytes.
        max: u32,
    },
    /// Unsupported protocol, with no version fallback.
    #[error("IPC protocol version {got} is unsupported (expected {expected})")]
    VersionMismatch {
        /// Supported version.
        expected: u16,
        /// Received version.
        got: u16,
    },
    /// Integrity failure or invalid zero sequence.
    #[error("corrupt IPC frame")]
    Corrupt,
    /// Unknown wire channel code.
    #[error("unknown IPC channel {code}")]
    UnknownChannel {
        /// Received discriminator.
        code: u8,
    },
    /// A valid channel code arrived on the other channel's connection.
    #[error("IPC channel mismatch: expected {expected}, got {got}")]
    ChannelMismatch {
        /// Bound channel code.
        expected: u8,
        /// Received channel code.
        got: u8,
    },
    /// A partial frame expired and was discarded.
    #[error("IPC half-frame timeout")]
    HalfFrameTimeout,
    /// Explicit reset/reconnect is required after rejection.
    #[error("IPC connection isolated")]
    ConnectionIsolated,
    /// No successful handshake on this connection.
    #[error("IPC connection requires handshake")]
    NotConnected,
    /// A live connection cannot renegotiate its replay window.
    #[error("IPC handshake already established")]
    AlreadyConnected,
    /// Peer identity differs from the retained session identity.
    #[error("IPC session mismatch")]
    SessionMismatch,
    /// A hole in the per-channel sequence isolates the connection.
    #[error("IPC sequence gap: expected {expected}, got {got}")]
    SequenceGap {
        /// Required next sequence.
        expected: u64,
        /// Received sequence.
        got: u64,
    },
    /// Sequence allocation may never wrap.
    #[error("IPC sequence exhausted")]
    SequenceExhausted,
    /// Local or peer acknowledgement moved backwards.
    #[error("IPC ack regressed from {previous} to {got}")]
    AckRegression {
        /// Previous cumulative acknowledgement.
        previous: u64,
        /// Proposed acknowledgement.
        got: u64,
    },
    /// Cannot acknowledge data that was never received/sent.
    #[error("IPC ack {got} exceeds sequence {last}")]
    AckBeyondSequence {
        /// Highest known sequence in that direction.
        last: u64,
        /// Proposed acknowledgement.
        got: u64,
    },
    /// Queue admission refused without dropping or allocating a sequence.
    #[error("IPC backpressure at capacity {capacity}")]
    Backpressure {
        /// Independent capacity of the affected channel.
        capacity: usize,
    },
    /// Injected decoder time cannot run backwards.
    #[error("IPC time regressed from {previous} to {got}")]
    TimeRegression {
        /// Last accepted observation.
        previous: i64,
        /// New observation.
        got: i64,
    },
}
