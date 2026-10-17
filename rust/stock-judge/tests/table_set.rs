//! The shipped table set as a whole (design §12-1 B): it loads and passes every whole-set
//! check (property 2 both ways, the `set` targets), its fingerprint names every table, and an
//! order naming a table not loaded is refused.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::Spelled;
use stock_judge::tableset::{COMPOSE, DOCUMENTS};
use stock_judge::{ComposeOrder, TableSet};

#[derive(serde::Deserialize)]
struct TableDoc {
    row: Vec<RowDoc>,
}

#[derive(serde::Deserialize)]
struct RowDoc {
    id: String,
}

#[test]
fn the_shipped_set_loads_whole_and_names_every_table_in_its_fingerprint() {
    let set = TableSet::load(&Spelled).expect("the shipped set");
    let fingerprint = set.fingerprint();
    assert_eq!(
        fingerprint.len(),
        17,
        "the catalogue, the compose order, 15 tables"
    );
    for (machine, _) in DOCUMENTS {
        assert!(fingerprint.contains_key(machine), "{machine}");
    }
}

#[test]
fn an_order_naming_a_table_not_loaded_is_refused() {
    let mut rows: BTreeMap<String, BTreeSet<String>> = DOCUMENTS
        .iter()
        .map(|(machine, source)| {
            let doc: TableDoc = toml::from_str(source).expect("a table document");
            (
                (*machine).to_owned(),
                doc.row.into_iter().map(|row| row.id).collect(),
            )
        })
        .collect();
    rows.remove("zone.add");
    let refused = ComposeOrder::load(COMPOSE)
        .expect("compose")
        .check_coverage(&rows)
        .expect_err("zone.add's rows are ranked");
    assert!(refused.to_string().contains("zone.add.a2"), "{refused}");
}
