//! A held lot's rows of the judgment layer's display (`judge_view`, runtime.sqlite generation 26,
//! judgment-layer design §14-2 G13): one per machine the lot keeps, from what the lot itself
//! holds — its machines' part of the sidecar (`stock_judge::migrate::JudgeMemory`, the same split
//! the stored document is written with), its reducer rungs, and the warn freeze the runner read
//! for it — so the desk draws the bot's own facts and never a judgement of its own (AGENTS §3).
//!
//! | machine | state | `state_args` | `memory` |
//! |---|---|---|---|
//! | each machine of the judgment part (`pm`, `exit`, `zone.*`, `invalid`, `ladder.rearm` …) | its state | its arguments | its `values`, `frozen`, `recorded` |
//! | `ladder` (design appendix D: one row a lot) | the part's (`Ladder`), or `Ladder` for a lot whose only rungs are adds | the part's, and `rungs`: each reducer rung as stored with `state`, the ladder table's spelling of its status | the part's |
//! | `extended` | `Quiet` / `BreachedUnorderable` (D6, the lot's `ext_unorderable`) | — | — |
//! | `gate.freeze` (`g13w` holds its adds, `ladder` `w1` withdraws its working rungs) | `Frozen` / `Clear` | the filing: `filing`, `receipt_date`, `title`, `category`, `severity`, `source` | — |
//!
//! Every row names the hash of the table it is judged by (`gate.freeze`: the gate's). The last
//! chosen row and what each other row waits for are the effector's to state; until it does,
//! `last` is absent and `waiting` empty — never a guess.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde_json::{Map, Value, json};
use stock_judge::Machine;
use stock_judge::machines::{Extended, ExtendedState, Ladder, RungState};
use stock_position::RungStatus;

use super::{ManageError, ManageRuntime, ManagedLot};
use crate::execution::{JudgeEntityKind, JudgeViewRow};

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
        args
    }
}

impl ManageRuntime {
    /// The judgment tables' hashes by machine id (`TableSet::fingerprint`): what a `judge_view`
    /// row names as the table it was judged by.
    pub fn table_hashes(&self) -> BTreeMap<&'static str, String> {
        self.judgment.fingerprint()
    }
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
    /// that cannot decide — what the runner acts on: no freeze).
    ///
    /// # Errors
    ///
    /// [`ManageError::Snapshot`] when the lot's memory does not split (the refusal its sidecar's
    /// write meets too); [`ManageError::Judgment`] for a machine no loaded table judges.
    pub fn judge_view(
        &self,
        tables: &BTreeMap<&'static str, String>,
        freeze: Option<&LotFreeze>,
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
            let mut stated = Vec::with_capacity(rungs.len());
            for rung in rungs {
                let mut value = serde_json::to_value(rung)
                    .map_err(|error| ManageError::Snapshot(error.to_string()))?;
                if let Value::Object(fields) = &mut value {
                    fields.insert(
                        "state".to_owned(),
                        Value::from(spelt::<Ladder>(rung_state(rung.status()))?),
                    );
                }
                stated.push(value);
            }
            machines
                .entry(Ladder::ID.to_owned())
                .or_insert_with(|| Statement {
                    state: LADDER_LOT_STATE.to_owned(),
                    args: Map::new(),
                    memory: no_memory(),
                    table: Ladder::ID.to_owned(),
                })
                .args
                .insert("rungs".to_owned(), Value::Array(stated));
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
            rows.push(JudgeViewRow {
                entity_kind: JudgeEntityKind::Lot,
                entity_id: self.position_id.clone(),
                account_id: self.account.account_id().to_owned(),
                instrument_id: self.state.instrument_id().as_str().to_owned(),
                machine,
                state: statement.state,
                state_args: Value::Object(statement.args),
                memory: statement.memory,
                last: None,
                waiting: Value::Array(Vec::new()),
                table_hash,
                decided_at_ns,
            });
        }
        Ok(rows)
    }
}
