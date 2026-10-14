//! The shipped table set (design §12-1 B): the catalogue, the compose order and the fifteen
//! tables of `strategies/judge`, loaded once and checked as a whole - every table's rows
//! against the compose order and the order's rows against the tables (property 2 both ways),
//! every `set` against the machines loaded beside it. A set that fails any check is refused
//! whole: the host does not boot on it.

use std::collections::{BTreeMap, BTreeSet};

use crate::catalogue::{Catalogue, CodeCatalogue};
use crate::compose::{ComposeOrder, check_sets, machine_states};
use crate::error::JudgeError;
use crate::machines::{
    Arbitration, Candidate, Entry, Exit, Extended, Gate, Invalid, Ladder, LadderRearm, Pm,
    Scenario, ZoneAdd, ZoneResist, ZoneSupport, ZoneTp,
};
use crate::table::{Machine, Table, TableHash};

/// `strategies/judge/catalogue.toml`.
pub const CATALOGUE: &str = include_str!("../../../strategies/judge/catalogue.toml");
/// `strategies/judge/compose.toml`.
pub const COMPOSE: &str = include_str!("../../../strategies/judge/compose.toml");

/// The table documents, by machine id.
pub const DOCUMENTS: [(&str, &str); 15] = [
    (
        Arbitration::ID,
        include_str!("../../../strategies/judge/arbitration.toml"),
    ),
    (
        Candidate::ID,
        include_str!("../../../strategies/judge/candidate.toml"),
    ),
    (
        Entry::ID,
        include_str!("../../../strategies/judge/entry.toml"),
    ),
    (
        Exit::ID,
        include_str!("../../../strategies/judge/exit.toml"),
    ),
    (
        Extended::ID,
        include_str!("../../../strategies/judge/extended.toml"),
    ),
    (
        Gate::ID,
        include_str!("../../../strategies/judge/gate.toml"),
    ),
    (
        Invalid::ID,
        include_str!("../../../strategies/judge/invalid.toml"),
    ),
    (
        Ladder::ID,
        include_str!("../../../strategies/judge/ladder.toml"),
    ),
    (
        LadderRearm::ID,
        include_str!("../../../strategies/judge/ladder_rearm.toml"),
    ),
    (Pm::ID, include_str!("../../../strategies/judge/pm.toml")),
    (
        Scenario::ID,
        include_str!("../../../strategies/judge/scenario.toml"),
    ),
    (
        ZoneAdd::ID,
        include_str!("../../../strategies/judge/zone_add.toml"),
    ),
    (
        ZoneResist::ID,
        include_str!("../../../strategies/judge/zone_resist.toml"),
    ),
    (
        ZoneSupport::ID,
        include_str!("../../../strategies/judge/zone_support.toml"),
    ),
    (
        ZoneTp::ID,
        include_str!("../../../strategies/judge/zone_tp.toml"),
    ),
];

/// The loaded and checked table set.
#[derive(Clone, Debug)]
pub struct TableSet {
    /// The predicate catalogue every table was loaded against.
    pub catalogue: Catalogue,
    /// The compose order.
    pub compose: ComposeOrder,
    /// `arbitration`.
    pub arbitration: Table<Arbitration>,
    /// `candidate`.
    pub candidate: Table<Candidate>,
    /// `entry`.
    pub entry: Table<Entry>,
    /// `exit`.
    pub exit: Table<Exit>,
    /// `extended`.
    pub extended: Table<Extended>,
    /// `gate`.
    pub gate: Table<Gate>,
    /// `invalid`.
    pub invalid: Table<Invalid>,
    /// `ladder`.
    pub ladder: Table<Ladder>,
    /// `ladder.rearm`.
    pub ladder_rearm: Table<LadderRearm>,
    /// `pm`.
    pub pm: Table<Pm>,
    /// `scenario`.
    pub scenario: Table<Scenario>,
    /// `zone.add`.
    pub zone_add: Table<ZoneAdd>,
    /// `zone.resist`.
    pub zone_resist: Table<ZoneResist>,
    /// `zone.support`.
    pub zone_support: Table<ZoneSupport>,
    /// `zone.tp`.
    pub zone_tp: Table<ZoneTp>,
}

fn document(id: &str) -> Result<&'static str, JudgeError> {
    DOCUMENTS
        .iter()
        .find(|(machine, _)| *machine == id)
        .map(|(_, source)| *source)
        .ok_or_else(|| JudgeError::Document(format!("no shipped table for `{id}`")))
}

fn load<M: Machine>(
    catalogue: &Catalogue,
    codes: &dyn CodeCatalogue,
) -> Result<Table<M>, JudgeError> {
    Table::<M>::load(document(M::ID)?, catalogue, codes)
}

/// What the whole-set checks read of one table.
struct Loaded<'a> {
    machine: &'static str,
    rows: Vec<(&'a str, &'a [crate::action::Action])>,
    states: (String, Vec<String>),
}

fn loaded<M: Machine>(table: &Table<M>) -> Loaded<'_> {
    Loaded {
        machine: M::ID,
        rows: table
            .rows()
            .iter()
            .map(|row| (row.id.as_str(), row.actions.as_slice()))
            .collect(),
        states: machine_states::<M>(),
    }
}

impl TableSet {
    /// Loads the shipped set against the reason registry `codes` and checks it whole
    /// (module doc).
    pub fn load(codes: &dyn CodeCatalogue) -> Result<TableSet, JudgeError> {
        let catalogue = Catalogue::load(CATALOGUE)?;
        let compose = ComposeOrder::load(COMPOSE)?;
        let set = TableSet {
            arbitration: load(&catalogue, codes)?,
            candidate: load(&catalogue, codes)?,
            entry: load(&catalogue, codes)?,
            exit: load(&catalogue, codes)?,
            extended: load(&catalogue, codes)?,
            gate: load(&catalogue, codes)?,
            invalid: load(&catalogue, codes)?,
            ladder: load(&catalogue, codes)?,
            ladder_rearm: load(&catalogue, codes)?,
            pm: load(&catalogue, codes)?,
            scenario: load(&catalogue, codes)?,
            zone_add: load(&catalogue, codes)?,
            zone_resist: load(&catalogue, codes)?,
            zone_support: load(&catalogue, codes)?,
            zone_tp: load(&catalogue, codes)?,
            catalogue,
            compose,
        };
        set.check()?;
        Ok(set)
    }

    /// The shipped set against the reason registry (`stock_reasons::Registry`): what the host
    /// boots on.
    pub fn shipped() -> Result<TableSet, JudgeError> {
        TableSet::load(&stock_reasons::Registry)
    }

    fn tables(&self) -> [Loaded<'_>; 15] {
        [
            loaded(&self.arbitration),
            loaded(&self.candidate),
            loaded(&self.entry),
            loaded(&self.exit),
            loaded(&self.extended),
            loaded(&self.gate),
            loaded(&self.invalid),
            loaded(&self.ladder),
            loaded(&self.ladder_rearm),
            loaded(&self.pm),
            loaded(&self.scenario),
            loaded(&self.zone_add),
            loaded(&self.zone_resist),
            loaded(&self.zone_support),
            loaded(&self.zone_tp),
        ]
    }

    fn check(&self) -> Result<(), JudgeError> {
        let tables = self.tables();
        let states: BTreeMap<String, Vec<String>> =
            tables.iter().map(|table| table.states.clone()).collect();
        let mut rows: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for table in &tables {
            self.compose
                .check_rows(table.machine, table.rows.iter().copied())?;
            check_sets(&states, table.machine, table.rows.iter().copied())?;
            rows.insert(
                table.machine.to_owned(),
                table.rows.iter().map(|(id, _)| (*id).to_owned()).collect(),
            );
        }
        self.compose.check_coverage(&rows)
    }

    /// The set's identity in the decision fingerprint: the catalogue's hash, the compose
    /// order's version and each table's hash, by machine id (it replaces the hand-raised rule
    /// versions such as `PM_RULE`).
    pub fn fingerprint(&self) -> BTreeMap<&'static str, String> {
        let mut out = BTreeMap::new();
        out.insert("catalogue", self.catalogue.hash().to_owned());
        out.insert("compose", self.compose.version().to_owned());
        let hashes: [(&'static str, &TableHash); 15] = [
            (Arbitration::ID, self.arbitration.hash()),
            (Candidate::ID, self.candidate.hash()),
            (Entry::ID, self.entry.hash()),
            (Exit::ID, self.exit.hash()),
            (Extended::ID, self.extended.hash()),
            (Gate::ID, self.gate.hash()),
            (Invalid::ID, self.invalid.hash()),
            (Ladder::ID, self.ladder.hash()),
            (LadderRearm::ID, self.ladder_rearm.hash()),
            (Pm::ID, self.pm.hash()),
            (Scenario::ID, self.scenario.hash()),
            (ZoneAdd::ID, self.zone_add.hash()),
            (ZoneResist::ID, self.zone_resist.hash()),
            (ZoneSupport::ID, self.zone_support.hash()),
            (ZoneTp::ID, self.zone_tp.hash()),
        ];
        for (machine, hash) in hashes {
            out.insert(machine, hash.0.clone());
        }
        out
    }
}
