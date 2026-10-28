//! A machine's table (design §4): TOML, compiled once at load through the guard language.
//!
//! ```toml
//! [table]
//! machine = "zone.resist"
//! version = "zone.resist.2026-10-14.1"   # a name for people; the hash is the identity
//! params  = ["approach_atr", "buffer_bps", "rvol_min", "tp_min_strength"]
//! events  = ["bar.M15", "bar.M5"]
//!
//! [[row]]                                 # order = priority
//! id    = "r1"
//! state = ["Watching", "Touched"]         # absent = every state
//! event = "bar.M15"                       # or a list; absent = every event
//! when  = "m15_fresh AND m15_close_gt_band_hi AND rvol_session_ge_min"
//! next  = "Idle"                          # absent = stays
//! do    = ["withdraw_legs(LEGS_WITHDRAWN_ON_ZONE_BREAKOUT)", "record(ZONE_BREAKOUT)"]
//! code  = "PM_ZONE_BREAKOUT"
//! # independent = true                   # judged apart from the chain (a raise, an add)
//! # protective  = true                   # a protective trigger: independent, and its skip
//! #                                        atoms need a basis (design §9-5)
//! # refusal_codes = { adds_lt_max = "max_adds_reached" }
//! ```
//!
//! Load refuses, whole: a document off the schema, another machine, a repeated row id, an
//! unknown state or event, a condition that is not boolean over predicate names
//! (`ROW_NOT_BOOLEAN`, `UNDECLARED_INPUT`), a predicate reading a parameter the table does not
//! declare, an unknown verb, level function or reason code, a last row that is not the
//! default row (every state, every event, `TRUE`, no change), and a property of design §9
//! that does not hold ([`crate::property`]).

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use stock_strategy::eval::Program;

use crate::action::{Action, require_code};
use crate::catalogue::{Catalogue, CodeCatalogue, NameKind};
use crate::error::JudgeError;
use crate::property;

/// A machine: its name in tables and its states. Implemented by a marker type (`Clone`,
/// `Debug`, `PartialEq` and `Eq`, so the derived impls of the generic types apply to every
/// machine).
pub trait Machine: Clone + core::fmt::Debug + PartialEq + Eq {
    /// The name a table document gives (`zone.resist`, `pm`, `exit` …).
    const ID: &'static str;
    /// The state type.
    type State: Copy + Eq + Ord + core::fmt::Debug + 'static;
    /// Every state, with its table spelling.
    fn states() -> &'static [(&'static str, Self::State)];
}

/// The most branches a row condition's normal form may have (design §14-2 G13): what the
/// display lists a row waiting for is one entry a branch, so a row past it refuses the table
/// at load rather than be shown in part. `[U]` prior: the shipped rows have a handful.
pub const MAX_ROW_BRANCHES: usize = 32;

/// The reason-registry owner of a machine's codes: its family, before the first `.`
/// (`zone.resist` → `zone`).
pub fn owner_of(machine: &str) -> &str {
    machine.split('.').next().unwrap_or(machine)
}

/// The SHA-256 (hex) of a table's canonical form: its identity in the decision fingerprint
/// (it replaces the hand-raised rule versions such as `PM_RULE`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TableHash(pub String);

/// One compiled row.
#[derive(Clone, Debug)]
pub struct Row<M: Machine> {
    /// The row's id, unique in the table.
    pub id: String,
    /// The states it applies in; empty = every state.
    pub states: Vec<M::State>,
    /// The events it applies to; empty = every event.
    pub events: Vec<String>,
    /// The condition: boolean over predicate names.
    pub condition: Program<String>,
    /// The next state; `None` = stays.
    pub next: Option<M::State>,
    /// What the row does.
    pub actions: Vec<Action>,
    /// The reason code it decides with.
    pub code: Option<String>,
    /// Judged apart from the chain: it never stops the chain and nothing above it stops it
    /// (a raise or an add that compose combines, design §3; every protective row).
    pub independent: bool,
    /// A protective trigger (design §3 step 0, §3-1 1–5): independent, and a sub-machine of its
    /// own — its U never touches another protective row (property 9) — whose skip atoms each
    /// carry a protective skip basis (property 5).
    pub protective: bool,
    /// For a row whose F is itself worth recording (an add that did not happen): the code of
    /// the first false atom, by atom.
    pub refusal_codes: BTreeMap<String, String>,
    /// The condition's disjunctive normal form ([`Program::branches`]): each branch's
    /// `(input, positive)` literals, an input by its index in the condition's inputs — what
    /// the display states the row waits for (design §14-2 G13, [`crate::decide::waiting`]).
    pub branches: Vec<Vec<(usize, bool)>>,
}

impl<M: Machine> Row<M> {
    /// Whether the row applies to a subject in `state` judged on `event`.
    pub fn applies(&self, state: M::State, event: Option<&str>) -> bool {
        let state_ok = self.states.is_empty() || self.states.contains(&state);
        let event_ok = self.events.is_empty()
            || event.is_some_and(|event| self.events.iter().any(|row| row == event));
        state_ok && event_ok
    }

    /// Whether this is the default row: every state, every event, `TRUE`, no change.
    pub fn is_default(&self) -> bool {
        self.states.is_empty()
            && self.events.is_empty()
            && self.condition.source().trim().eq_ignore_ascii_case("TRUE")
            && self.next.is_none()
            && self.actions.is_empty()
            && self.code.is_none()
            && !self.independent
            && !self.protective
            && self.refusal_codes.is_empty()
    }
}

/// A machine's loaded table.
#[derive(Clone, Debug)]
pub struct Table<M: Machine> {
    version: String,
    params: BTreeSet<String>,
    events: BTreeSet<String>,
    classes: Vec<String>,
    sell_classes: Vec<String>,
    protective_classes: Vec<String>,
    new_risk_blocks: Vec<String>,
    rows: Vec<Row<M>>,
    hash: TableHash,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TableDoc {
    table: HeaderDoc,
    row: Vec<RowDoc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HeaderDoc {
    machine: String,
    version: String,
    #[serde(default)]
    params: Vec<String>,
    #[serde(default)]
    events: Vec<String>,
    /// A request table's class atoms (the gate's `class_*`): property 12 reads which rows a
    /// class can reach.
    #[serde(default)]
    classes: Vec<String>,
    /// The classes that sell (property 12).
    #[serde(default)]
    sell_classes: Vec<String>,
    /// The classes a protective exit takes (property 13).
    #[serde(default)]
    protective_classes: Vec<String>,
    /// The atoms that block new risk — the kill, the account's block, a drain (property 13).
    #[serde(default)]
    new_risk_blocks: Vec<String>,
}

/// One event or a list of them.
#[derive(Deserialize)]
#[serde(untagged)]
enum Events {
    One(String),
    Many(Vec<String>),
}

impl Events {
    fn list(&self) -> Vec<String> {
        match self {
            Events::One(event) => vec![event.clone()],
            Events::Many(events) => events.clone(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RowDoc {
    id: String,
    #[serde(default)]
    state: Vec<String>,
    #[serde(default)]
    event: Option<Events>,
    when: String,
    #[serde(default)]
    next: Option<String>,
    #[serde(default, rename = "do")]
    actions: Vec<String>,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    independent: bool,
    #[serde(default)]
    protective: bool,
    #[serde(default)]
    refusal_codes: BTreeMap<String, String>,
}

impl<M: Machine> Table<M> {
    /// Loads and checks a table document (module doc).
    pub fn load(
        source: &str,
        catalogue: &Catalogue,
        codes: &dyn CodeCatalogue,
    ) -> Result<Table<M>, JudgeError> {
        let doc: TableDoc =
            toml::from_str(source).map_err(|error| JudgeError::Document(error.to_string()))?;
        if doc.table.machine != M::ID {
            return Err(JudgeError::MachineMismatch {
                expected: M::ID,
                found: doc.table.machine,
            });
        }
        let params: BTreeSet<String> = doc.table.params.iter().cloned().collect();
        for param in &params {
            if !matches!(catalogue.value(param), Some((NameKind::Param, _))) {
                return Err(JudgeError::Document(format!(
                    "the table declares `{param}`, which is no catalogue parameter"
                )));
            }
        }
        let events: BTreeSet<String> = doc.table.events.iter().cloned().collect();
        for class in doc.table.classes.iter().chain(&doc.table.sell_classes) {
            if catalogue.predicate(class).is_none() {
                return Err(JudgeError::Document(format!(
                    "the table declares the class `{class}`, which is no catalogue predicate"
                )));
            }
        }
        if let Some(class) = doc
            .table
            .sell_classes
            .iter()
            .chain(&doc.table.protective_classes)
            .find(|class| !doc.table.classes.contains(class))
        {
            return Err(JudgeError::Document(format!(
                "the sell or protective class `{class}` is not one of the table's classes"
            )));
        }
        if let Some(atom) = doc
            .table
            .new_risk_blocks
            .iter()
            .find(|atom| catalogue.predicate(atom).is_none())
        {
            return Err(JudgeError::Document(format!(
                "the table declares the new-risk block `{atom}`, which is no catalogue predicate"
            )));
        }
        let owner = owner_of(M::ID);
        let mut seen = BTreeSet::new();
        let mut rows = Vec::with_capacity(doc.row.len());
        for row in &doc.row {
            if !seen.insert(row.id.clone()) {
                return Err(JudgeError::DuplicateRow {
                    row: row.id.clone(),
                });
            }
            rows.push(
                compile_row::<M>(row, catalogue, codes, owner, &params, &events)
                    .map_err(|error| error.in_row(&row.id))?,
            );
        }
        if !rows.last().is_some_and(Row::is_default) {
            return Err(JudgeError::NoDefaultRow);
        }
        let table = Table {
            version: doc.table.version.clone(),
            params,
            events,
            classes: doc.table.classes.clone(),
            sell_classes: doc.table.sell_classes.clone(),
            protective_classes: doc.table.protective_classes.clone(),
            new_risk_blocks: doc.table.new_risk_blocks.clone(),
            rows,
            hash: table_hash(&doc),
        };
        property::check_load(&table, catalogue)?;
        Ok(table)
    }

    /// The version name the document gives.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// The parameters the table declares.
    pub fn params(&self) -> &BTreeSet<String> {
        &self.params
    }

    /// The events the table declares.
    pub fn events(&self) -> &BTreeSet<String> {
        &self.events
    }

    /// A request table's class atoms (empty for a machine's table).
    pub fn classes(&self) -> &[String] {
        &self.classes
    }

    /// The classes that sell (property 12).
    pub fn sell_classes(&self) -> &[String] {
        &self.sell_classes
    }

    /// The classes a protective exit takes (property 13).
    pub fn protective_classes(&self) -> &[String] {
        &self.protective_classes
    }

    /// The atoms that block new risk (property 13).
    pub fn new_risk_blocks(&self) -> &[String] {
        &self.new_risk_blocks
    }

    /// The rows, in priority order; the last is the default row.
    pub fn rows(&self) -> &[Row<M>] {
        &self.rows
    }

    /// The table's identity.
    pub fn hash(&self) -> &TableHash {
        &self.hash
    }

    /// Every predicate the rows read.
    pub fn predicates(&self) -> BTreeSet<String> {
        self.rows
            .iter()
            .flat_map(|row| row.condition.inputs().iter().cloned())
            .collect()
    }

    /// The predicates the rows judged on `event` read — the rows of `event` and those of every
    /// event (`None`: the latter alone): what a matrix for that event builds.
    pub fn predicates_for(&self, event: Option<&str>) -> BTreeSet<String> {
        self.rows
            .iter()
            .filter(|row| {
                row.events.is_empty()
                    || event.is_some_and(|event| row.events.iter().any(|each| each == event))
            })
            .flat_map(|row| row.condition.inputs().iter().cloned())
            .collect()
    }
}

fn state_named<M: Machine>(name: &str) -> Result<M::State, JudgeError> {
    M::states()
        .iter()
        .find(|(spelling, _)| *spelling == name)
        .map(|(_, state)| *state)
        .ok_or_else(|| JudgeError::UnknownState {
            machine: M::ID,
            name: name.to_owned(),
        })
}

fn compile_row<M: Machine>(
    row: &RowDoc,
    catalogue: &Catalogue,
    codes: &dyn CodeCatalogue,
    owner: &str,
    params: &BTreeSet<String>,
    events: &BTreeSet<String>,
) -> Result<Row<M>, JudgeError> {
    let states = row
        .state
        .iter()
        .map(|name| state_named::<M>(name))
        .collect::<Result<Vec<_>, _>>()?;
    let row_events = row.event.as_ref().map_or_else(Vec::new, Events::list);
    if let Some(event) = row_events.iter().find(|event| !events.contains(*event)) {
        return Err(JudgeError::UnknownEvent {
            name: event.clone(),
        });
    }
    let condition = Program::compile_with(&row.when, &catalogue.predicate_binder())?;
    if !condition.is_pure_boolean() {
        return Err(JudgeError::RowNotBoolean);
    }
    let branches = condition
        .branches(MAX_ROW_BRANCHES)
        .ok_or(JudgeError::RowBranches {
            cap: MAX_ROW_BRANCHES,
        })?;
    for name in condition.inputs() {
        let Some(predicate) = catalogue.predicate(name) else {
            return Err(JudgeError::Document(format!(
                "`{name}` bound as a predicate the catalogue does not hold"
            )));
        };
        if let Some(param) = predicate.params().find(|param| !params.contains(*param)) {
            return Err(JudgeError::ParamUndeclared {
                name: param.to_owned(),
            });
        }
    }
    let next = row.next.as_deref().map(state_named::<M>).transpose()?;
    let actions = row
        .actions
        .iter()
        .map(|text| Action::parse(text, catalogue, codes, owner))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(code) = &row.code {
        require_code(codes, owner, code)?;
    }
    for (atom, code) in &row.refusal_codes {
        if !condition.inputs().contains(atom) {
            return Err(JudgeError::Document(format!(
                "a refusal code names `{atom}`, which the condition does not read"
            )));
        }
        require_code(codes, owner, code)?;
    }
    Ok(Row {
        id: row.id.clone(),
        states,
        events: row_events,
        condition,
        next,
        actions,
        code: row.code.clone(),
        independent: row.independent || row.protective,
        protective: row.protective,
        refusal_codes: row.refusal_codes.clone(),
        branches,
    })
}

/// The canonical form: every field in a fixed order, separated by the ASCII unit and record
/// separators, the row order kept (it is the priority).
fn table_hash(doc: &TableDoc) -> TableHash {
    let mut hasher = Sha256::new();
    let mut params = doc.table.params.clone();
    params.sort();
    let mut events = doc.table.events.clone();
    events.sort();
    hasher.update(format!(
        "machine\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1e}",
        doc.table.machine,
        doc.table.version,
        params.join("\u{1d}"),
        events.join("\u{1d}")
    ));
    if !doc.table.classes.is_empty() {
        hasher.update(format!(
            "classes\u{1f}{}\u{1f}{}\u{1e}",
            doc.table.classes.join("\u{1d}"),
            doc.table.sell_classes.join("\u{1d}")
        ));
    }
    if !doc.table.protective_classes.is_empty() || !doc.table.new_risk_blocks.is_empty() {
        hasher.update(format!(
            "protective\u{1f}{}\u{1f}{}\u{1e}",
            doc.table.protective_classes.join("\u{1d}"),
            doc.table.new_risk_blocks.join("\u{1d}")
        ));
    }
    for row in &doc.row {
        let refusals: Vec<String> = row
            .refusal_codes
            .iter()
            .map(|(atom, code)| format!("{atom}={code}"))
            .collect();
        hasher.update(format!(
            "row\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1e}",
            row.id,
            row.state.join("\u{1d}"),
            row.event
                .as_ref()
                .map_or_else(Vec::new, Events::list)
                .join("\u{1d}"),
            row.when.trim(),
            row.next.as_deref().unwrap_or(""),
            row.actions
                .iter()
                .map(|action| action.trim())
                .collect::<Vec<_>>()
                .join("\u{1d}"),
            row.code.as_deref().unwrap_or(""),
            row.independent,
            row.protective,
            refusals.join("\u{1d}")
        ));
    }
    TableHash(hex::encode(hasher.finalize()))
}
