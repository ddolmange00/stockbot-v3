//! One runner tick's durable effects, committed by `HostService::commit_tick` in
//! a single `runtime.sqlite` transaction (`WAVE2_CONTRACT` §0 step 7, §3), and
//! the snapshot a restarted runner continues from (`HostService::runner_state`).
//!
//! The runner's pure planners produce these values; nothing here is computed by
//! the host. What the host adds is the atomic unit: every row and every outbox
//! frame of one tick commits together or not at all, and a refusal found before
//! the transaction writes nothing and does not fence the writer. The tables are
//! `stock-domain/migrations/lifecycle.sql` (runtime generation 9); the JSON
//! document of each row is the kernel's own serde shape, and the key columns
//! beside it are derived from that same value, never supplied separately.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use stock_execution::LotId;
use stock_position::PositionState;
use stock_position::arbitration::AllocationRecord;
use stock_strategy::lifecycle::CandidateRecordWire;

use stock_domain::sqlite::day_records::{
    AccountDay, AlertEvent, CandidateDay, CandidateGate, CandidateNames, GateName, LotNote,
    StoredCandidateDay,
};

use super::ExecutionPlan;
use crate::composition::scan::FamilyFact;

/// Cancel the working order `intent_id` became (`IMP-40` §13, §17).
///
/// A request, never a release: execd moves the order to `PENDING_CANCEL`, the
/// venue answers, and only a broker `CancelAck` frees capital. The host numbers
/// the request as the order's next cancel attempt: one attempt is in flight at a
/// time, and a new one is admitted only after the venue refused the last
/// (`CancelRejected`) and the order is working again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CancelRequest {
    /// The order to cancel.
    pub intent_id: String,
    /// Why, as the runner states it (non-blank, at most 256 bytes).
    pub reason: String,
}

/// A candidate record the tick changed, with the row version it was read at.
///
/// `candidate_record.row_version` is the row's compare-and-swap identity:
/// `None` claims the candidate is new (no row may exist yet), `Some(v)` claims
/// the row is still at `v`, and the commit writes `v + 1`. A claim the stored
/// row contradicts is refused before the transaction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CandidateCommit {
    /// The kernel's record, `CandidateRegistry::records` shape.
    pub record: CandidateRecordWire,
    /// The row version the runner read, `None` for a new candidate.
    pub expected_row_version: Option<u64>,
}

/// One committed capital arbitration (`IMP-70` §8 "one transaction commit").
///
/// Committing the same inputs twice is a retry that would move the capital
/// twice: a second `input_digest` under another id is refused, the identical
/// row under its own id is a no-op.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AllocationCommit {
    /// The allocation's id (the runner's `CAPITAL_DECISION` identity).
    pub allocation_id: String,
    /// The decision instant, `Pit4::decision_at_ns` of the batch.
    pub decided_at_ns: i64,
    /// The arbitration's document; non-authoritative until
    /// `Allocation::verify` replays it against its inputs.
    pub record: AllocationRecord,
}

/// A position state the tick changed, with the row version it was read at
/// (`None` = the position is new).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PositionCommit {
    /// `position_state.position_id`.
    pub position_id: String,
    /// The account.
    pub account_id: String,
    /// The lot the state manages.
    pub lot_id: LotId,
    /// The reducer's state; its pin and instrument never change.
    pub state: PositionState,
    /// The runner's management memory beside the state.
    pub sidecar: serde_json::Value,
    /// How far into `HostService::execution_events_after` the state has
    /// applied; never rewinds.
    pub applied_cursor: u64,
    /// The row version the runner read, `None` for a new position.
    pub expected_row_version: Option<u64>,
}

/// One management hold the tick decided (`manage_hold_record`, runtime
/// generation 19): the start of a contiguous episode of a lot's (cause,
/// reason), lot-level — not a no-trade record, whose subject is a candidate
/// that was not entered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HoldRecord {
    /// The lot's `position_state.position_id`.
    pub position_id: String,
    /// Its account.
    pub account_id: String,
    /// Its instrument.
    pub instrument_id: String,
    /// The candidate it entered on.
    pub candidate_id: String,
    /// The instant of the tick that decided it.
    pub decided_at_ns: i64,
    /// Its place among the lot's holds of the tick.
    pub ordinal: u32,
    /// `manage::Cause::code`.
    pub cause: String,
    /// `manage::HoldReason::code`.
    pub reason: String,
    /// An object: `text` (management's sentence), and where they apply
    /// `leg`, `intent_id`, `currency` and `amounts` (decimal strings), and a
    /// recorded code's arguments `args` (its registry text form's `name=value`s).
    pub detail: serde_json::Value,
}

/// Everything one tick commits.
///
/// `tick_seq` is the tick's identity: the runner numbers its ticks, strictly
/// increasing over the file's life (`RunnerState::last_tick_seq` + 1 after a
/// restart). A tick that writes something records its number, its digest and
/// its receipt. Handing the last recorded tick in again byte for byte — the
/// retry after a commit whose answer was lost — writes nothing and returns
/// that receipt with `replayed` set; the same number with other content, or a
/// number at or below the last recorded one, is refused. A tick that writes
/// nothing leaves no mark.
///
/// `issued_seq` is the runner's single `engine_delivery_seq` cursor after the
/// tick (`WAVE2_CONTRACT` §1). It may not be below the stored high-water mark;
/// above it is written in the same transaction.
///
/// `plans` are applied in order, and for one account they all carry the
/// `expected_account_revision` the tick's capital view reported: the batch was
/// decided against one account snapshot (`IN-0035`), and `commit_tick` checks
/// that snapshot once. Every plan must already pass `ExecutionPlan::order()` and
/// the reserve preconditions; a plan that does not is refused before any write.
///
/// A plan is admitted by its intent id and its idempotency key alone
/// (`plan/FIX-1025.md` D11): an intent already registered with the identical
/// request is a retry, one with another request is refused (`chain::admission`).
/// No decision tape is kept (runtime generation 29).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct TickCommit {
    /// The runner's tick number, at least 1.
    pub tick_seq: u64,
    /// The engine sequence high-water mark after this tick.
    pub issued_seq: u64,
    /// Where the runner stands in `execution_events` after this tick
    /// (`runner_cursor`, generation 29): written when it moved, never back.
    /// `None` leaves the stored cursor as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_cursor: Option<u64>,
    /// Candidate records the tick changed.
    pub candidates: Vec<CandidateCommit>,
    /// The latest Family per instrument decided this tick.
    pub families: Vec<FamilyFact>,
    /// Capital arbitrations committed this tick.
    pub allocations: Vec<AllocationCommit>,
    /// Position states the tick changed.
    pub positions: Vec<PositionCommit>,
    /// Execution plans to reserve and hand to execd, in arbitration order.
    pub plans: Vec<ExecutionPlan>,
    /// Cancels to send to execd.
    pub cancels: Vec<CancelRequest>,
    /// Management holds the tick decided. Absent while empty, so every tick
    /// authored before generation 19 keeps its bytes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<HoldRecord>,
    /// How the tick resolves a person's order handoffs ([`HumanResolution`],
    /// generation 26). Absent while empty, so every tick authored before keeps
    /// its bytes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub human: Vec<HumanResolution>,
    /// A person's order handoffs the tick holds back, and on what ([`HumanWait`], generation
    /// 26): stated or restated when what holds one changes. Absent while empty, so every tick
    /// authored before keeps its bytes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub human_waits: Vec<HumanWait>,
    /// The judgment layer's display of the entities whose view changed ([`JudgeViewSubject`],
    /// `judge_view`, generation 26): each entity's rows replaced in this tick's transaction.
    /// Absent while empty, so every tick authored before keeps its bytes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub judge_view: Vec<JudgeViewSubject>,
    /// The day's records the tick states (FIX-1025 B6, runtime generation 29): written in this
    /// tick's transaction, each only where it says something the stored row does not. Absent
    /// while empty, so every tick that states none keeps its bytes.
    #[serde(skip_serializing_if = "DayRecords::is_empty")]
    pub day: DayRecords,
}

/// The day's records one tick states (`stock-domain/migrations/day_records.sql`, FIX-1025 B6):
/// the session's A/B candidates with their card and scenario, the A/B names fallen to C or D, and
/// the C/D names. The runner states a row only when it differs from what the file holds
/// (`Runner` "Day records"); the store writes nothing for a row it already holds
/// (`stock_domain::sqlite::day_records`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DayRecords {
    /// A/B candidates, inserted or rewritten (`candidate_day`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<CandidateDay>,
    /// A/B names fallen to C or D (`candidate_day.last_grade`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dropped: Vec<CandidateDrop>,
    /// The C/D names of a session and grade, the whole list (`candidate_day_names`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<CandidateNames>,
    /// Notes on lots — an entry's grounds, an exit's reason, a stop raise's (`lot_note`,
    /// FIX-1025 B4: what management stated of a lot, kept once). An `ENTRY` or `EXIT` of a lot
    /// that already has one, or a note in a slot already written, is skipped, never a refusal.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lot_notes: Vec<LotNote>,
    /// Broker accounts at a session's close as the broker reported them (`account_day`): the
    /// session's first complete read after the close; a read of a session that has its row is
    /// skipped, never a refusal.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub account_days: Vec<AccountDay>,
    /// Closed lots whose `position_state` row goes once their `EXIT` note is on record
    /// (FIX-1025 B10): a lot not closed, or without its `EXIT` note, keeps its row.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pruned: Vec<String>,
    /// The gate preview's verdicts that moved (`candidate_day.gate_*`, FIX-1025 E9): written on
    /// the candidate's day row, a slot without one writes nothing. Display only — never in the
    /// tick's decision digest (`TickReport::commit_digest`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gates: Vec<CandidateGate>,
    /// The §2 gate's verdicts on names that did not become candidates, each new or moved
    /// (`candidate_day_gate`, E9).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gate_names: Vec<GateName>,
    /// The runner's instants no other fact keeps — an arm, a scenario revision, the junk census
    /// (`alert_event`, E10).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub alerts: Vec<AlertEvent>,
    /// At a market's close: the alert instants and name verdicts older than this go
    /// (`day_records::prune_before`, the seven-day alert window).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prune_before_ns: Option<i64>,
}

impl DayRecords {
    /// Whether the tick states no day record.
    pub fn is_empty(&self) -> bool {
        self.candidates.is_empty()
            && self.dropped.is_empty()
            && self.names.is_empty()
            && self.lot_notes.is_empty()
            && self.account_days.is_empty()
            && self.pruned.is_empty()
            && self.gates.is_empty()
            && self.gate_names.is_empty()
            && self.alerts.is_empty()
            && self.prune_before_ns.is_none()
    }
}

/// A session's A/B candidate fallen to `grade` (C or D): its row stays as it was judged.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CandidateDrop {
    /// The session, `YYYY-MM-DD`.
    pub session: String,
    /// `KR` or `US`.
    pub market: String,
    /// The runner's instrument id.
    pub symbol: String,
    /// The package `ID@VERSION`.
    pub strategy: String,
    /// `C` or `D`.
    pub grade: String,
}

/// What a `judge_view` row is about (runtime.sqlite generation 26, judgment-layer design §14-2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum JudgeEntityKind {
    /// A held lot: its id is the position id (`<account>:<lot>`).
    #[serde(rename = "LOT")]
    Lot,
    /// A candidate: its id is the candidate id.
    #[serde(rename = "CANDIDATE")]
    Candidate,
    /// An entry request.
    #[serde(rename = "ENTRY_REQUEST")]
    EntryRequest,
}

impl JudgeEntityKind {
    /// The stored spelling.
    pub const fn code(self) -> &'static str {
        match self {
            JudgeEntityKind::Lot => "LOT",
            JudgeEntityKind::Candidate => "CANDIDATE",
            JudgeEntityKind::EntryRequest => "ENTRY_REQUEST",
        }
    }

    /// The kind its stored spelling names.
    pub fn from_code(code: &str) -> Option<JudgeEntityKind> {
        [
            JudgeEntityKind::Lot,
            JudgeEntityKind::Candidate,
            JudgeEntityKind::EntryRequest,
        ]
        .into_iter()
        .find(|kind| kind.code() == code)
    }
}

/// A machine's last chosen row other than the default row (design §14-2 `LastDecision`): the row,
/// the reason registry's key (owner machine, code), the explanation the row was chosen on — its
/// atoms with their truth and causes, the parameters with the coordinate that gave each — and the
/// instant.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JudgeLastDecision {
    /// The row id.
    pub row: String,
    /// The registry key's owner machine (`zone` for `zone.resist`).
    pub owner: String,
    /// The registry key's code.
    pub code: String,
    /// The chosen row's atoms, an object keyed by atom: `{atom: {truth: T|F|U, causes?}}`
    /// (`composition::manage` view, "Last decision and waits").
    pub truth: serde_json::Value,
    /// When it was chosen.
    pub at_ns: i64,
}

/// One `judge_view` row (generation 26, design §14-2 G13): one machine of one entity — its state
/// with its typed arguments, the memory it keeps, its last chosen row and what each other row of
/// the state waits for — as the tick that last changed it stated it. The desk's reader parses
/// these columns (`service::durable::judge_view::read`); a sentence is never stored (G1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JudgeViewRow {
    /// The entity's kind.
    pub entity_kind: JudgeEntityKind,
    /// The entity's id.
    pub entity_id: String,
    /// Its account.
    pub account_id: String,
    /// Its instrument.
    pub instrument_id: String,
    /// The machine id (`pm`, `exit`, `zone.resist` …, `gate.freeze`).
    pub machine: String,
    /// The state's spelling (the machine's table spelling).
    pub state: String,
    /// The state's typed arguments, an object (keys sorted when stored).
    pub state_args: serde_json::Value,
    /// The memory the machine keeps, an object: `values`, `frozen`, `recorded`.
    pub memory: serde_json::Value,
    /// The last row chosen other than the default row; `None` until there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<JudgeLastDecision>,
    /// What each other row of the state waits for, an array
    /// (`[{row, owner, code, blocking: [{atom, truth: T|F|U, causes?}]}]`, one entry a branch of
    /// the row's condition; `code` null for a row without one).
    pub waiting: serde_json::Value,
    /// The hash of the table it was judged by (64 lower-case hex).
    pub table_hash: String,
    /// The instant of the tick that last changed what the row states.
    pub decided_at_ns: i64,
}

impl JudgeViewRow {
    /// Whether `other` states what this row states, whenever each was decided.
    pub fn same_statement(&self, other: &JudgeViewRow) -> bool {
        JudgeViewRow {
            decided_at_ns: other.decided_at_ns,
            ..self.clone()
        } == *other
    }
}

/// One entity's `judge_view` rows a tick states (generation 26): every stored row of the entity
/// is replaced by these in the tick's transaction — none, and the entity's rows go (it is
/// terminal, or no longer held).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct JudgeViewSubject {
    /// The entity's kind.
    pub entity_kind: JudgeEntityKind,
    /// The entity's id.
    pub entity_id: String,
    /// Its rows, one per machine, by machine id.
    pub rows: Vec<JudgeViewRow>,
}

/// What resolved one of a person's order handoffs (`human_handoff_resolutions.resolution`,
/// runtime.sqlite generation 26, `plan/impl/STAGE-BOUNDARIES.md` §9-3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum HumanResolutionKind {
    /// The order it asked for went out with this tick (or was registered already).
    #[serde(rename = "ISSUED")]
    Issued,
    /// Refused before any order of it went out, or a correction not carried through.
    #[serde(rename = "REFUSED")]
    Refused,
    /// Its TTL passed before the runner acted on it.
    #[serde(rename = "EXPIRY")]
    Expiry,
    /// Fills ended it (a correction's order filled before its replacement).
    #[serde(rename = "FILL")]
    Fill,
    /// The runner applied a command that sends no order — a person's stop raise (lead 6e
    /// 10-15).
    #[serde(rename = "APPLIED")]
    Applied,
}

impl HumanResolutionKind {
    /// The stored spelling.
    pub const fn code(self) -> &'static str {
        match self {
            HumanResolutionKind::Issued => "ISSUED",
            HumanResolutionKind::Refused => "REFUSED",
            HumanResolutionKind::Expiry => "EXPIRY",
            HumanResolutionKind::Fill => "FILL",
            HumanResolutionKind::Applied => "APPLIED",
        }
    }
}

/// How a tick resolves one of a person's order handoffs (`NEW_ENTRY`, `ADD`, `ORDER_CANCEL`,
/// `ORDER_MODIFY`; §9-3): written in the tick's transaction, so an issued order and its
/// handoff's resolution are one fact and a restarted runner never issues it again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HumanResolution {
    /// The command whose handoff it resolves.
    pub command_id: String,
    /// The lot it concerns (`<account>:<lot>`): the lot an entry opens, an add's, a cancelled
    /// or corrected order's.
    pub position_id: String,
    /// What resolved it.
    pub resolution: HumanResolutionKind,
    /// What it names: the intent issued, what refused, the command whose TTL passed, the order
    /// its fills ended.
    pub cause: String,
    /// The registered code of the case (`composition::human`): required for an `ISSUED` or
    /// `REFUSED` one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// A person's order handoff a tick holds back, its TTL permitting, for a brake that clears by
/// itself (`human_handoff_waits`, runtime.sqlite generation 26; `plan/impl/STAGE-BOUNDARIES.md`
/// §9-3, lead 6e 10-15): the clock blocking new risk, the account's new risk not ready, its link
/// taking no frame. The refusal it would be were its TTL to run out still waiting — the tick
/// that then resolves it writes that, `REFUSED`, never `EXPIRY`. A person's protective handoff
/// (`REDUCE` · `EXIT`) waits too once the sell its command issued was refused: `code` the
/// refusal's head, `cause` `"<detail>: <intent id>"` (`composition::manage::refusal_wait`:
/// `OPPOSITE_ORDER_PENDING` · `OPPOSITE_BUY_KEPT: pm:…`); it still resolves `FILL` ·
/// `RECONCILE` · `EXPIRY` as it always did, its wait deleted with it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HumanWait {
    /// The command whose handoff waits.
    pub command_id: String,
    /// The registered code it would be refused under (`composition::human`); a protective
    /// handoff's, its sell's refusal head.
    pub code: String,
    /// What holds it, as that refusal's cause states it (`CLOCK_BLOCKS_NEW_RISK`,
    /// `NEW_RISK_NOT_READY: …`, `OUTBOX_BACKPRESSURE: …`).
    pub cause: String,
}

/// What one committed tick wrote.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TickReceipt {
    /// The tick this receipt answers.
    pub tick_seq: u64,
    /// `true` when the tick was already recorded and this is its original
    /// receipt, returned again with nothing written.
    pub replayed: bool,
    /// The engine sequence high-water mark stored after the tick.
    pub issued_seq: u64,
    /// The row version each changed candidate now has.
    pub candidate_versions: BTreeMap<String, u64>,
    /// The row version each changed position now has.
    pub position_versions: BTreeMap<String, u64>,
    /// Intent ids reserved and handed off by this tick, in plan order.
    pub admitted: Vec<String>,
    /// Intent ids whose identical request was already registered: an idempotent
    /// retry, nothing written for them.
    pub already_registered: Vec<String>,
    /// Intent ids a cancel was sent for, in request order.
    pub cancels: Vec<String>,
}

/// A stored candidate record and its row version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredCandidate {
    /// The record.
    pub record: CandidateRecordWire,
    /// `candidate_record.row_version`, the CAS identity of the next commit.
    pub row_version: u64,
}

/// A stored position state and its row version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredPosition {
    /// `position_state.position_id`.
    pub position_id: String,
    /// The account.
    pub account_id: String,
    /// The lot.
    pub lot_id: LotId,
    /// The reducer's state.
    pub state: PositionState,
    /// The runner's management memory.
    pub sidecar: serde_json::Value,
    /// How far the state has applied.
    pub applied_cursor: u64,
    /// `position_state.row_version`.
    pub row_version: u64,
}

/// Everything a restarted runner continues from, read from `runtime.sqlite`
/// in one pass: the rows are the authority (generation 29 keeps no journal —
/// the market's state comes from the lake, the account's from the broker).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunnerState {
    /// `engine_sequence.issued`; 0 = nothing issued yet.
    pub issued_seq: u64,
    /// Every candidate record, closed ones included, by candidate id.
    pub candidates: Vec<StoredCandidate>,
    /// The latest Family of every instrument, by instrument id.
    pub families: Vec<FamilyFact>,
    /// Every position state, closed ones included, by position id.
    pub positions: Vec<StoredPosition>,
    /// Where the runner stood in `execution_events` at its last commit that
    /// moved it (`runner_cursor`); `None` when no commit ever did.
    pub execution_cursor: Option<u64>,
    /// The last recorded tick's `tick_seq`; 0 when none was recorded. The next
    /// tick is numbered above it.
    pub last_tick_seq: u64,
    /// Every `judge_view` row (generation 26), by entity kind, entity id and machine: what the
    /// last commits stated, so a restarted runner writes only what changes from it.
    pub judge_view: Vec<JudgeViewRow>,
    /// The A/B rows of each market's latest session in `candidate_day` (generation 29, FIX-1025
    /// B6), so a restarted runner states only what changes from them.
    pub day_candidates: Vec<StoredCandidateDay>,
    /// The C/D lists of each market's latest session in `candidate_day_names`.
    pub day_names: Vec<CandidateNames>,
}
