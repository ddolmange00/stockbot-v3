//! The shipped table set as a whole (design §12-1 B): every row the compose order names is a
//! row of a shipped table (property 2, the order's side; each table's side is in its own test
//! file), and a name the order invents is refused.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::COMPOSE;
use stock_judge::ComposeOrder;

/// Every shipped table but the catalogue and the compose order.
const TABLES: [&str; 15] = [
    include_str!("../../../strategies/judge/arbitration.toml"),
    include_str!("../../../strategies/judge/candidate.toml"),
    include_str!("../../../strategies/judge/entry.toml"),
    include_str!("../../../strategies/judge/exit.toml"),
    include_str!("../../../strategies/judge/extended.toml"),
    include_str!("../../../strategies/judge/gate.toml"),
    include_str!("../../../strategies/judge/invalid.toml"),
    include_str!("../../../strategies/judge/ladder.toml"),
    include_str!("../../../strategies/judge/ladder_rearm.toml"),
    include_str!("../../../strategies/judge/pm.toml"),
    include_str!("../../../strategies/judge/scenario.toml"),
    include_str!("../../../strategies/judge/zone_add.toml"),
    include_str!("../../../strategies/judge/zone_resist.toml"),
    include_str!("../../../strategies/judge/zone_support.toml"),
    include_str!("../../../strategies/judge/zone_tp.toml"),
];

#[derive(serde::Deserialize)]
struct TableDoc {
    table: Header,
    row: Vec<RowDoc>,
}

#[derive(serde::Deserialize)]
struct Header {
    machine: String,
}

#[derive(serde::Deserialize)]
struct RowDoc {
    id: String,
}

/// Machine id → its row ids, read from the shipped documents.
fn loaded() -> BTreeMap<String, BTreeSet<String>> {
    TABLES
        .iter()
        .map(|source| {
            let doc: TableDoc = toml::from_str(source).expect("a table document");
            (
                doc.table.machine,
                doc.row.into_iter().map(|row| row.id).collect(),
            )
        })
        .collect()
}

#[test]
fn every_row_the_compose_order_names_is_a_shipped_row() {
    let loaded = loaded();
    assert_eq!(loaded.len(), 15, "one table per machine");
    let order = ComposeOrder::load(COMPOSE).expect("compose");
    order.check_coverage(&loaded).expect("covered");

    let mut without_zone_tp = loaded.clone();
    without_zone_tp.remove("zone.tp");
    let refused = order
        .check_coverage(&without_zone_tp)
        .expect_err("zone.tp.t2 is ranked");
    assert!(refused.to_string().contains("zone.tp.t2"), "{refused}");
}
