//! A held lot's rows of the judgment layer's display (`judge_view`, runtime.sqlite generation 26,
//! judgment-layer design §14-2 G13): one per machine the lot keeps, from what the lot itself
//! holds — its machines' part of the sidecar (`stock_judge::migrate::JudgeMemory`, the same split
//! the stored document is written with), its reducer rungs, and the warn freeze the runner read
//! for it — so the desk draws the bot's own facts and never a judgement of its own (AGENTS §3).
//!
//! | machine | state | `state_args` | `memory` |
//! |---|---|---|---|
//! | each machine of the judgment part (`pm`, `exit`, `zone.*`, `invalid`, `ladder.rearm` …) | its state | its arguments | its `values`, `frozen`, `recorded` |
//! | `ladder` (design appendix D: one row a lot) | the part's (`Ladder`), or `Ladder` for a lot whose only rungs are adds | the part's, and `rungs`: each reducer rung as stored with `state`, the ladder table's spelling of its status — a planned leg or main entry also `reserve_reach` (FIX-1025 H5, C4's D5 rule): `IN_REACH` (its cash held, the ladder rests it), `OUT_OF_REACH` (over one entry ATR under the last print: no cash held, not placed — 대기(1 ATR 밖)); and `reserve_reach_floor`, the last print less the entry ATR, when both are known | the part's |
//! | `extended` | `Quiet` / `BreachedUnorderable` (D6, the lot's `ext_unorderable`) | — | — |
//! | `gate.freeze` (`g13w` holds its adds, `ladder` `w1` withdraws its working rungs) | `Frozen` / `Clear` | the filing: `filing`, `receipt_date`, `title`, `category`, `severity`, `source`, and `others` (every other filing that freezes it, when any) | — |
//!
//! Every row names the hash of the table it is judged by (`gate.freeze`: the gate's).
//!
//! # Last decision and waits (lead 6e 10-15)
//!
//! The effector keeps a trace of each machine it decides for a lot — and of each rung the
//! ladder decides — at every decision ([`Traces`], `judge::decide_lot`, `rung::ladder_on`):
//!
//! * `last` — the row chosen other than the default row that states a code: the chain's, else
//!   the first independent one's. Its atoms are the truth (`{atom: {truth: T|F|U, causes?}}`), its
//!   owner the registry's (`stock_judge::table::owner_of`). A decision that chose none keeps the
//!   last there was.
//! * `waiting` — what each other row of the state waits for on the event decided
//!   (`stock_judge::waiting`): `[{row, owner, code, blocking: [{atom, truth, causes?}]}]`, one
//!   entry a branch of its condition; replaced at every decision.
//!
//! A rung's trace goes in its entry of the `ladder` row's `rungs` (`last`, `waiting`). A machine
//! with no row of its own (the scenario's) states nothing; one not yet decided since the
//! runtime started states what the runner last committed ([`ManageRuntime::seed_traces`]), else
//! no last and no waits — never a guess.

use std::cell::RefCell;
use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde_json::{Map, Value, json};
use stock_judge::machines::{Extended, ExtendedState, Ladder, RungState};
use stock_judge::table::owner_of;
use stock_judge::{AtomMatrix, AtomTruth, Decisions, Machine, Outcome, Subject, Table};
use stock_position::{RungKind, RungStatus};

use super::{ManageError, ManageRuntime, ManagedLot};
use crate::execution::{JudgeEntityKind, JudgeLastDecision, JudgeViewRow};

/// The machine id of a lot's warn-freeze row.
pub const FREEZE_MACHINE: &str = "gate.freeze";
/// The table a freeze row is judged by: the gate's (`g13w`).
const FREEZE_TABLE: &str = "gate";
/// A frozen lot's freeze state.
pub const FREEZE_FROZEN: &str = "Frozen";
/// A lot no warn filing freezes.
pub const FREEZE_CLEAR: &str = "Clear";
/// The `ladder` row's state when the judgment part keeps no ladder of the lot — its rungs are a
/// pyramid's alone — spelt as the part spells a planned ladder (`stock_judge::migrate`).
const LADDER_LOT_STATE: &str = "Ladder";

/// A held lot's §7-1c warn freeze (`STRATEGY.md` §4-1 약화 · §7-1c "불타기 동결", the runner's
/// `disclosure.rs` `ExitMemo::freeze_trigger`): the 감자·유증 filing since the lot's entry that
/// freezes its new legs, and where it was read. The freeze holds from the filing's receipt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LotFreeze {
    /// The filing's id (`rcept_no`).
    pub filing: String,
    /// Its receipt date (`rcept_dt`): frozen since.
    pub receipt_date: NaiveDate,
    /// Its title.
    pub title: String,
    /// Its classified category.
    pub category: String,
    /// Its classified severity.
    pub severity: i16,
    /// The source it was read from (`dart_list_poll` or the snapshot).
    pub source: String,
    /// Every other filing that freezes the lot too, worst first after `filing` (FLOW-1018 §1-5
    /// rule 4: an absorption add is spared the freeze only when all of them are its own filing).
    pub others: Vec<String>,
}

impl LotFreeze {
    fn args(&self) -> Map<String, Value> {
        let mut args = Map::new();
        args.insert("filing".to_owned(), Value::from(self.filing.clone()));
        args.insert(
            "receipt_date".to_owned(),
            Value::from(self.receipt_date.to_string()),
        );
        args.insert("title".to_owned(), Value::from(self.title.clone()));
        args.insert("category".to_owned(), Value::from(self.category.clone()));
        args.insert("severity".to_owned(), Value::from(self.severity));
        args.insert("source".to_owned(), Value::from(self.source.clone()));
        if !self.others.is_empty() {
            args.insert("others".to_owned(), Value::from(self.others.clone()));
        }
        args
    }

    /// Every filing that freezes the lot: `filing`, then `others`.
    pub fn filings(&self) -> Vec<String> {
        std::iter::once(self.filing.clone())
            .chain(self.others.iter().cloned())
            .collect()
    }
}

impl ManageRuntime {
    /// The judgment tables' hashes by machine id (`TableSet::fingerprint`): what a `judge_view`
    /// row names as the table it was judged by.
    pub fn table_hashes(&self) -> BTreeMap<&'static str, String> {
        self.judgment.fingerprint()
    }

    /// What the effector kept of `position_id`'s decisions (module doc, "Last decision and
    /// waits"); `None` for a lot it has kept nothing of.
    pub fn traces(&self, position_id: &str) -> Option<&LotTraces> {
        self.traces.get(position_id)
    }

    /// Seeds the traces from the rows the runner last committed (`judge_view`, read at boot and
    /// at a resync): a restarted runtime states what was stated until its machines decide
    /// again. A lot's rows replace what was kept of it; rows of a lot the runtime does not hold
    /// are passed over.
    pub fn seed_traces(&mut self, rows: &[JudgeViewRow]) {
        for row in rows {
            if row.entity_kind != JudgeEntityKind::Lot
                || !self.book.lots.contains_key(&row.entity_id)
            {
                continue;
            }
            let lot = self.traces.entry(row.entity_id.clone()).or_default();
            if row.machine == Ladder::ID
                && let Some(Value::Array(rungs)) = row.state_args.get("rungs")
            {
                for rung in rungs {
                    // A rung stated with no trace keeps none: the same bytes after a restart.
                    let Some(id) = rung.get("id").and_then(Value::as_str) else {
                        continue;
                    };
                    if rung.get("waiting").is_none() && rung.get("last").is_none() {
                        continue;
                    }
                    let last = rung
                        .get("last")
                        .and_then(|last| serde_json::from_value(last.clone()).ok());
                    let waiting = rung
                        .get("waiting")
                        .filter(|waiting| waiting.is_array())
                        .cloned()
                        .unwrap_or_else(|| Value::Array(Vec::new()));
                    lot.rungs.insert(id.to_owned(), Trace { last, waiting });
                }
            }
            lot.machines.insert(
                row.machine.clone(),
                Trace {
                    last: row.last.clone(),
                    waiting: row.waiting.clone(),
                },
            );
        }
    }

    /// Keeps what one successful call's decisions traced (module doc), and nothing of a lot the
    /// runtime no longer holds.
    pub(super) fn keep_traces(&mut self, traces: Traces) {
        for (position_id, key, last, waiting) in traces.0.into_inner() {
            let lot = self.traces.entry(position_id).or_default();
            let kept = match key {
                TraceKey::Machine(machine) => lot.machines.entry(machine.to_owned()).or_default(),
                TraceKey::Rung(rung) => lot.rungs.entry(rung).or_default(),
            };
            if last.is_some() {
                kept.last = last;
            }
            kept.waiting = waiting;
        }
        let book = &self.book;
        self.traces.retain(|id, _| book.lots.contains_key(id));
    }
}

/// What a machine of a lot — or one rung of its ladder — last decided and what its rows wait
/// for, as its `judge_view` row states them (module doc, "Last decision and waits").
#[derive(Clone, Debug, PartialEq)]
pub struct Trace {
    /// The last row chosen other than the default row that states a code; `None` until one.
    pub last: Option<JudgeLastDecision>,
    /// What each other row of the state waits for, on the event last decided (an array).
    pub waiting: Value,
}

impl Default for Trace {
    fn default() -> Trace {
        Trace {
            last: None,
            waiting: Value::Array(Vec::new()),
        }
    }
}

/// What the effector kept of one lot: its machines' traces by machine id, its rungs' by rung id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LotTraces {
    /// By machine id (`pm`, `exit`, `zone.resist` …).
    pub machines: BTreeMap<String, Trace>,
    /// By rung id (the `ladder` row's `rungs`).
    pub rungs: BTreeMap<String, Trace>,
}

/// Whose trace a decision keeps: a machine of the lot, or one rung of its ladder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum TraceKey {
    /// A machine, by its id.
    Machine(&'static str),
    /// A rung, by its id.
    Rung(String),
}

/// The traces one management call's decisions keep — a lot's position id, whose, the last
/// decision chosen (none = keep the one there was) and the waits — kept by the runtime once the
/// call succeeds ([`ManageRuntime::keep_traces`]). Written through a shared reference: the
/// decision sites hold the call's other parts.
#[derive(Debug, Default)]
pub(super) struct Traces(RefCell<Vec<KeptTrace>>);

/// One kept trace: the lot's position id, whose, the last decision chosen and the waits.
type KeptTrace = (String, TraceKey, Option<JudgeLastDecision>, Value);

impl Traces {
    /// Keeps `key`'s trace on `position_id` from `decided`, subject `index` of `subject`'s
    /// matrix `atoms` on `table`, at `at_ns` (module doc).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record<M: Machine>(
        &self,
        position_id: &str,
        key: TraceKey,
        table: &Table<M>,
        subject: &Subject<M>,
        index: usize,
        decided: &Decisions<M>,
        atoms: &AtomMatrix,
        at_ns: i64,
    ) {
        let owner = owner_of(M::ID);
        let chain = match &decided.chain {
            Outcome::Decided(decision) if decision.code.is_some() => Some(decision),
            _ => None,
        };
        let last = chain
            .or_else(|| {
                decided
                    .independent
                    .iter()
                    .find(|decision| decision.code.is_some())
            })
            .and_then(|decision| {
                Some(JudgeLastDecision {
                    row: decision.row.clone(),
                    owner: owner.to_owned(),
                    code: decision.code.clone()?,
                    truth: Value::Object(
                        decision
                            .explanation
                            .atoms
                            .iter()
                            .map(|atom| (atom.atom.clone(), atom_truth(atom)))
                            .collect(),
                    ),
                    at_ns,
                })
            });
        let waiting = stock_judge::waiting(table, subject, index, atoms)
            .into_iter()
            .map(|waits| {
                let blocking: Vec<Value> = waits
                    .blocking
                    .iter()
                    .map(|atom| {
                        let mut blocking = Map::new();
                        blocking.insert("atom".to_owned(), Value::from(atom.atom.clone()));
                        if let Value::Object(truth) = atom_truth(atom) {
                            blocking.extend(truth);
                        }
                        Value::Object(blocking)
                    })
                    .collect();
                json!({
                    "row": waits.row,
                    "owner": owner,
                    "code": waits.code,
                    "blocking": blocking,
                })
            })
            .collect();
        self.0
            .borrow_mut()
            .push((position_id.to_owned(), key, last, Value::Array(waiting)));
    }
}

/// One atom's truth as the display states it: `{truth: T|F|U, causes?}`.
fn atom_truth(atom: &AtomTruth) -> Value {
    let mut truth = Map::new();
    truth.insert(
        "truth".to_owned(),
        Value::from(match atom.truth {
            Some(true) => "T",
            Some(false) => "F",
            None => "U",
        }),
    );
    if !atom.causes.is_empty() {
        truth.insert("causes".to_owned(), json!(atom.causes));
    }
    Value::Object(truth)
}

/// One machine's row before it is a [`JudgeViewRow`]: state, arguments, memory, table.
struct Statement {
    state: String,
    args: Map<String, Value>,
    memory: Value,
    table: String,
}

/// The empty memory object.
fn no_memory() -> Value {
    json!({ "values": {}, "frozen": {}, "recorded": {} })
}

/// `machine`'s table spelling of `state`.
fn spelt<M: Machine>(state: M::State) -> Result<&'static str, ManageError> {
    M::states()
        .iter()
        .find(|(_, known)| *known == state)
        .map(|(spelling, _)| *spelling)
        .ok_or_else(|| ManageError::Judgment(format!("`{}` has no spelling of {state:?}", M::ID)))
}

/// The ladder table's state of a reducer rung (design appendix D: the rung's status).
const fn rung_state(status: RungStatus) -> RungState {
    match status {
        RungStatus::Planned => RungState::Planned,
        RungStatus::Working => RungState::Working,
        RungStatus::CancelPending => RungState::CancelPending,
        RungStatus::Filled => RungState::Filled,
        RungStatus::Reaped => RungState::Reaped,
        RungStatus::Discarded => RungState::Discarded,
    }
}

impl ManagedLot {
    /// The lot's `judge_view` rows (module doc), by machine id, each stated at `decided_at_ns`.
    /// `tables` = [`ManageRuntime::table_hashes`]; `freeze` = the warn freeze the runner read for
    /// the lot, `None` = none (no filing since the entry, a market without the rule, or input
    /// that cannot decide — what the runner acts on: no freeze); `traces` = what the effector
    /// kept of its decisions ([`ManageRuntime::traces`]).
    ///
    /// # Errors
    ///
    /// [`ManageError::Snapshot`] when the lot's memory does not split (the refusal its sidecar's
    /// write meets too); [`ManageError::Judgment`] for a machine no loaded table judges.
    pub fn judge_view(
        &self,
        tables: &BTreeMap<&'static str, String>,
        freeze: Option<&LotFreeze>,
        traces: Option<&LotTraces>,
        decided_at_ns: i64,
    ) -> Result<Vec<JudgeViewRow>, ManageError> {
        let (judge, _) = super::sidecar::split(&self.memory)
            .map_err(|refusal| ManageError::Snapshot(format!("{}: {refusal}", self.position_id)))?;
        let mut machines: BTreeMap<String, Statement> = BTreeMap::new();
        for (id, memory) in judge.machines {
            let statement = Statement {
                state: memory.state,
                args: memory.args.into_iter().collect(),
                memory: json!({
                    "values": Value::Object(memory.values.into_iter().collect()),
                    "frozen": Value::Object(memory.frozen.into_iter().collect()),
                    "recorded": Value::Object(
                        memory
                            .recorded
                            .into_iter()
                            .map(|(subject, codes)| {
                                (subject, Value::Object(codes.into_iter().collect()))
                            })
                            .collect()
                    ),
                }),
                table: id.clone(),
            };
            machines.insert(id, statement);
        }
        let rungs = self.state.ladder().rungs();
        if !rungs.is_empty() || machines.contains_key(Ladder::ID) {
            // FIX-1025 H5: whether each planned rung is in the plan reservation's reach now.
            let reach = super::LotReserve::probe(super::reserve_reach_floor(self));
            let mut stated = Vec::with_capacity(rungs.len());
            for rung in rungs {
                let mut value = serde_json::to_value(rung)
                    .map_err(|error| ManageError::Snapshot(error.to_string()))?;
                if let Value::Object(fields) = &mut value {
                    fields.insert(
                        "state".to_owned(),
                        Value::from(spelt::<Ladder>(rung_state(rung.status()))?),
                    );
                    if rung.status() == RungStatus::Planned
                        && matches!(rung.kind(), RungKind::Ladder | RungKind::Main)
                    {
                        fields.insert(
                            "reserve_reach".to_owned(),
                            Value::from(if reach.holds(rung) {
                                "IN_REACH"
                            } else {
                                "OUT_OF_REACH"
                            }),
                        );
                    }
                    // The rung's own last decision and waits (design appendix D).
                    if let Some(trace) =
                        traces.and_then(|traces| traces.rungs.get(&rung.id().to_string()))
                    {
                        if let Some(last) = &trace.last {
                            fields.insert(
                                "last".to_owned(),
                                serde_json::to_value(last)
                                    .map_err(|error| ManageError::Snapshot(error.to_string()))?,
                            );
                        }
                        fields.insert("waiting".to_owned(), trace.waiting.clone());
                    }
                }
                stated.push(value);
            }
            let args = &mut machines
                .entry(Ladder::ID.to_owned())
                .or_insert_with(|| Statement {
                    state: LADDER_LOT_STATE.to_owned(),
                    args: Map::new(),
                    memory: no_memory(),
                    table: Ladder::ID.to_owned(),
                })
                .args;
            args.insert("rungs".to_owned(), Value::Array(stated));
            if let Some(floor) = reach.reach_floor {
                args.insert("reserve_reach_floor".to_owned(), Value::from(floor));
            }
        }
        let extended = if self.memory.ext_unorderable {
            ExtendedState::BreachedUnorderable
        } else {
            ExtendedState::Quiet
        };
        machines.insert(
            Extended::ID.to_owned(),
            Statement {
                state: spelt::<Extended>(extended)?.to_owned(),
                args: Map::new(),
                memory: no_memory(),
                table: Extended::ID.to_owned(),
            },
        );
        machines.insert(
            FREEZE_MACHINE.to_owned(),
            Statement {
                state: if freeze.is_some() {
                    FREEZE_FROZEN
                } else {
                    FREEZE_CLEAR
                }
                .to_owned(),
                args: freeze.map(LotFreeze::args).unwrap_or_default(),
                memory: no_memory(),
                table: FREEZE_TABLE.to_owned(),
            },
        );
        let mut rows = Vec::with_capacity(machines.len());
        for (machine, statement) in machines {
            let table_hash = tables
                .get(statement.table.as_str())
                .ok_or_else(|| {
                    ManageError::Judgment(format!(
                        "no loaded table judges `{machine}` (its table `{}`)",
                        statement.table
                    ))
                })?
                .clone();
            let trace = traces.and_then(|traces| traces.machines.get(&machine));
            rows.push(JudgeViewRow {
                entity_kind: JudgeEntityKind::Lot,
                entity_id: self.position_id.clone(),
                account_id: self.account.account_id().to_owned(),
                instrument_id: self.state.instrument_id().as_str().to_owned(),
                state: statement.state,
                state_args: Value::Object(statement.args),
                memory: statement.memory,
                last: trace.and_then(|trace| trace.last.clone()),
                waiting: trace
                    .map_or_else(|| Value::Array(Vec::new()), |trace| trace.waiting.clone()),
                machine,
                table_hash,
                decided_at_ns,
            });
        }
        Ok(rows)
    }
}
