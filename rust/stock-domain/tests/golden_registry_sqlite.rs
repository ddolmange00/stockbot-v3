//! Golden: strategy registry storage and deployment-set compare-and-swap
//! (`plan/S8.md` §C "원자적 activation/promotion/rollback", IMP-30 §5/§6).
//!
//! What these tests are defending, in order: an immutable package ledger, one
//! package per strategy identity, an activation that either moves the pointer
//! together with its new set or changes nothing, a rollback that re-selects an
//! earlier revision instead of rewriting one, a fenced or outdated writer that
//! cannot activate at all, and an open lot whose `PositionPin` the database
//! itself refuses to rewrite.
//!
//! Deployment rows are only ever written through
//! `WriterConnection::write_transaction`, so every case below also exercises the
//! lease fencing that guards them.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use stock_domain::error::DomainError;
use stock_domain::sqlite::registry::{
    self, DeploymentDraftRow, DeploymentHeldRow, DeploymentMemberRow, PackageRecordRow,
    ResearchEventRow,
};
use stock_domain::sqlite::{self, WriterConnection, WriterId};

/// Session-scoped scratch file; removed on drop (including -wal/-shm siblings).
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        Scratch(std::env::temp_dir().join(format!(
            "stock-domain-registry-{tag}-{}-{nanos}.sqlite",
            std::process::id()
        )))
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn open(&self) -> WriterConnection {
        sqlite::open_with_wal(
            self.path(),
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            sqlite::durability_for(WriterId::StockRuntime),
        )
        .expect("runtime ddl applies")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut name = self.0.clone().into_os_string();
            name.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(name));
        }
    }
}

/// A package record whose content address is `id`; `body` varies the artifact
/// bytes so "same id, different bytes" can be posed as a question.
fn package(id: &str, strategy_id: &str, version: &str, body: u8) -> PackageRecordRow {
    PackageRecordRow {
        package_id: id.to_string(),
        strategy_id: strategy_id.to_string(),
        version: version.to_string(),
        package_hash: id.to_string(),
        fingerprint: format!("fp-{id}"),
        ir_hash: format!("ir-{id}"),
        manifest_json: format!("{{\"package_id\":\"{id}\"}}"),
        spkg_pb: vec![body, 0x0a, 0xff, body],
        created_at_ns: 1_700_000_000_000_000_000,
    }
}

fn member(strategy_id: &str, package_id: &str, runtime_state: &str) -> DeploymentMemberRow {
    DeploymentMemberRow {
        strategy_id: strategy_id.to_string(),
        package_id: package_id.to_string(),
        runtime_state: runtime_state.to_string(),
    }
}

fn draft(reason: &str, members: Vec<DeploymentMemberRow>) -> DeploymentDraftRow {
    DeploymentDraftRow {
        created_at_ns: 1_700_000_001_000_000_000,
        actor: "owner".to_string(),
        reason: reason.to_string(),
        config_hash: None,
        release_bundle_id: None,
        members,
        held: Vec::new(),
    }
}

fn held(strategy_id: &str, package_id: &str) -> DeploymentHeldRow {
    DeploymentHeldRow {
        strategy_id: strategy_id.to_string(),
        package_id: package_id.to_string(),
    }
}

fn register(db: &mut WriterConnection, row: &PackageRecordRow) {
    db.write_transaction(|tx| registry::insert_package_record(tx, row))
        .expect("package registers");
}

fn activate(
    db: &mut WriterConnection,
    expected: u64,
    draft: &DeploymentDraftRow,
) -> Result<u64, DomainError> {
    db.write_transaction(|tx| registry::activate_cas(tx, expected, draft))
}

fn count(db: &WriterConnection, table: &str) -> i64 {
    db.read(|conn| Ok(conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?))
        .expect("countable")
}

/// ① Package records, research events and deployment revisions are append-only.
/// The trigger refuses the rewrite, and the refusal arrives as a named contract
/// violation rather than a generic SQLite failure.
#[test]
fn package_and_deployment_rows_cannot_be_updated_or_deleted() {
    let scratch = Scratch::new("immutable");
    let mut db = scratch.open();

    let pkg = package("PKG-A", "S04_SWING_BREAKOUT", "1.0.0", 0x01);
    register(&mut db, &pkg);
    db.write_transaction(|tx| {
        registry::append_research_event(
            tx,
            &ResearchEventRow {
                event_id: "EV-1".to_string(),
                package_id: "PKG-A".to_string(),
                state: "VALIDATED".to_string(),
                recorded_at_ns: 1,
                actor: "owner".to_string(),
                evidence_ref: None,
            },
        )
    })
    .expect("event appends");
    activate(
        &mut db,
        0,
        &draft(
            "first",
            vec![member("S04_SWING_BREAKOUT", "PKG-A", "ACTIVE")],
        ),
    )
    .expect("first activation");

    let rewrites = [
        (
            "package_record",
            "UPDATE package_record SET version = '9.9.9'",
        ),
        ("package_record", "DELETE FROM package_record"),
        (
            "package_research_event",
            "UPDATE package_research_event SET state = 'PROMOTABLE'",
        ),
        (
            "package_research_event",
            "DELETE FROM package_research_event",
        ),
        (
            "deployment_set",
            "UPDATE deployment_set SET reason = 'edited'",
        ),
        ("deployment_set", "DELETE FROM deployment_set"),
        (
            "deployment_member",
            "UPDATE deployment_member SET runtime_state = 'RETIRED'",
        ),
        ("deployment_member", "DELETE FROM deployment_member"),
    ];
    for (table, statement) in rewrites {
        let refused = db.write_transaction(|tx| {
            tx.execute(statement, [])?;
            Ok(())
        });
        match refused {
            Err(DomainError::ImmutableRecord { table: named }) => assert_eq!(named, table),
            other => panic!("{statement} must be refused as immutable, got {other:?}"),
        }
    }

    // Nothing was lost to a partially applied rewrite either.
    assert_eq!(count(&db, "package_record"), 1);
    assert_eq!(count(&db, "package_research_event"), 1);
    assert_eq!(count(&db, "deployment_set"), 1);
    assert_eq!(count(&db, "deployment_member"), 1);
    let stored = db
        .read(|conn| registry::package_record(conn, "PKG-A"))
        .expect("readable")
        .expect("still registered");
    assert_eq!(stored, pkg, "the refused rewrites left the record verbatim");
}

/// ② One strategy identity holds one package. A replay of the same bytes is a
/// no-op; a different package wearing the same identity is refused.
#[test]
fn a_second_package_under_the_same_identity_is_refused() {
    let scratch = Scratch::new("identity");
    let mut db = scratch.open();

    let first = package("PKG-A", "S04_SWING_BREAKOUT", "1.0.0", 0x01);
    register(&mut db, &first);
    // IMP-CODE-RULES §7: a replayed registration must succeed without rewriting.
    register(&mut db, &first);
    assert_eq!(count(&db, "package_record"), 1);

    let impostor = package("PKG-B", "S04_SWING_BREAKOUT", "1.0.0", 0x02);
    let refused = db.write_transaction(|tx| registry::insert_package_record(tx, &impostor));
    match refused {
        Err(DomainError::DuplicatePackage { package_id }) => assert_eq!(package_id, "PKG-A"),
        other => panic!("expected DuplicatePackage, got {other:?}"),
    }

    // Same content address, different bytes: the address would stop addressing
    // its content.
    let mut forged = first.clone();
    forged.spkg_pb = vec![0xde, 0xad];
    let refused = db.write_transaction(|tx| registry::insert_package_record(tx, &forged));
    match refused {
        Err(DomainError::DuplicatePackage { package_id }) => assert_eq!(package_id, "PKG-A"),
        other => panic!("expected DuplicatePackage, got {other:?}"),
    }

    assert_eq!(count(&db, "package_record"), 1);
    let stored = db
        .read(|conn| registry::package_record(conn, "PKG-A"))
        .expect("readable")
        .expect("registered");
    assert_eq!(stored, first, "a refused registration changed nothing");
}

/// ③ A successful activation numbers the revision `expected + 1`, writes its
/// membership and moves the pointer with it.
#[test]
fn activation_advances_the_revision_and_moves_the_pointer() {
    let scratch = Scratch::new("activate");
    let mut db = scratch.open();
    register(
        &mut db,
        &package("PKG-A", "S04_SWING_BREAKOUT", "1.0.0", 0x01),
    );
    register(&mut db, &package("PKG-B", "ACC_HIDDEN_GEM", "1.0.0", 0x02));

    assert_eq!(
        db.read(registry::active_revision).expect("readable"),
        None,
        "nothing activated is not revision 0"
    );

    let first = activate(
        &mut db,
        0,
        &draft(
            "S04 goes live in shadow",
            vec![member("S04_SWING_BREAKOUT", "PKG-A", "ACTIVE")],
        ),
    )
    .expect("first activation");
    assert_eq!(first, 1);
    assert_eq!(
        db.read(registry::active_revision).expect("readable"),
        Some(1)
    );

    let second = activate(
        &mut db,
        1,
        &draft(
            "ACC joins, S04 stops taking new entries",
            vec![
                member("ACC_HIDDEN_GEM", "PKG-B", "ACTIVE"),
                member("S04_SWING_BREAKOUT", "PKG-A", "NO_NEW"),
            ],
        ),
    )
    .expect("second activation");
    assert_eq!(second, 2);
    assert_eq!(
        db.read(registry::active_revision).expect("readable"),
        Some(2)
    );

    let members = db
        .read(|conn| registry::members_of(conn, 2))
        .expect("readable");
    assert_eq!(
        members,
        vec![
            member("ACC_HIDDEN_GEM", "PKG-B", "ACTIVE"),
            member("S04_SWING_BREAKOUT", "PKG-A", "NO_NEW"),
        ]
    );
    // Revision 1 is still readable exactly as it was decided.
    assert_eq!(
        db.read(|conn| registry::members_of(conn, 1))
            .expect("readable"),
        vec![member("S04_SWING_BREAKOUT", "PKG-A", "ACTIVE")]
    );
}

/// ④ A planner working from an outdated revision loses the race without
/// consuming a revision number and without disturbing the active set.
#[test]
fn a_stale_expected_revision_changes_nothing() {
    let scratch = Scratch::new("stale");
    let mut db = scratch.open();
    register(
        &mut db,
        &package("PKG-A", "S04_SWING_BREAKOUT", "1.0.0", 0x01),
    );
    register(&mut db, &package("PKG-B", "ACC_HIDDEN_GEM", "1.0.0", 0x02));

    activate(
        &mut db,
        0,
        &draft(
            "first",
            vec![member("S04_SWING_BREAKOUT", "PKG-A", "ACTIVE")],
        ),
    )
    .expect("first activation");

    let stale = activate(
        &mut db,
        0,
        &draft(
            "planned before the first one landed",
            vec![member("ACC_HIDDEN_GEM", "PKG-B", "ACTIVE")],
        ),
    );
    match stale {
        Err(DomainError::StaleRevision { expected, actual }) => {
            assert_eq!(expected, 0);
            assert_eq!(actual, 1);
        }
        other => panic!("expected StaleRevision, got {other:?}"),
    }

    assert_eq!(
        db.read(registry::active_revision).expect("readable"),
        Some(1)
    );
    assert_eq!(
        db.read(|conn| registry::members_of(conn, 1))
            .expect("readable"),
        vec![member("S04_SWING_BREAKOUT", "PKG-A", "ACTIVE")],
        "the previous set is untouched"
    );
    assert_eq!(
        count(&db, "deployment_set"),
        1,
        "a refused activation must not consume a revision number"
    );
    assert_eq!(count(&db, "deployment_member"), 1);

    // The winner can still move on from the revision it actually created.
    assert_eq!(
        activate(
            &mut db,
            1,
            &draft("next", vec![member("ACC_HIDDEN_GEM", "PKG-B", "ACTIVE")])
        )
        .expect("current expectation wins"),
        2
    );
}

/// ⑤ A rollback re-selects the earlier membership as a new revision. The earlier
/// revision and every package artifact are read, never rewritten.
#[test]
fn rollback_copies_the_previous_members_without_rewriting_packages() {
    let scratch = Scratch::new("rollback");
    let mut db = scratch.open();
    let old = package("PKG-A", "S04_SWING_BREAKOUT", "1.0.0", 0x01);
    let new = package("PKG-B", "S04_SWING_BREAKOUT", "1.1.0", 0x02);
    register(&mut db, &old);
    register(&mut db, &new);

    activate(
        &mut db,
        0,
        &draft(
            "v1.0.0",
            vec![member("S04_SWING_BREAKOUT", "PKG-A", "ACTIVE")],
        ),
    )
    .expect("revision 1");
    activate(
        &mut db,
        1,
        &draft(
            "upgrade to v1.1.0",
            vec![member("S04_SWING_BREAKOUT", "PKG-B", "ACTIVE")],
        ),
    )
    .expect("revision 2");

    let previous = db
        .read(|conn| registry::members_of(conn, 1))
        .expect("readable");
    let rolled_back = activate(&mut db, 2, &draft("rollback to v1.0.0", previous.clone()))
        .expect("rollback activates");
    assert_eq!(rolled_back, 3, "a rollback is a new decision, not an edit");
    assert_eq!(
        db.read(registry::active_revision).expect("readable"),
        Some(3)
    );
    assert_eq!(
        db.read(|conn| registry::members_of(conn, 3))
            .expect("readable"),
        previous
    );
    assert_eq!(
        db.read(|conn| registry::members_of(conn, 1))
            .expect("readable"),
        previous,
        "the revision being rolled back to is unchanged"
    );
    assert_eq!(
        db.read(|conn| registry::members_of(conn, 2))
            .expect("readable"),
        vec![member("S04_SWING_BREAKOUT", "PKG-B", "ACTIVE")],
        "the revision being rolled back from is kept for the record"
    );

    for expected in [&old, &new] {
        let stored = db
            .read(|conn| registry::package_record(conn, &expected.package_id))
            .expect("readable")
            .expect("still registered");
        assert_eq!(&stored, expected, "package artifacts are byte-identical");
    }
}

/// ⑥ A member naming a package nobody registered aborts the whole transaction —
/// including work the caller did before calling `activate_cas`.
#[test]
fn a_member_naming_an_unregistered_package_rolls_back_the_whole_activation() {
    let scratch = Scratch::new("fk");
    let mut db = scratch.open();

    let pkg = package("PKG-A", "S04_SWING_BREAKOUT", "1.0.0", 0x01);
    let plan = draft(
        "half-known set",
        vec![
            member("S04_SWING_BREAKOUT", "PKG-A", "ACTIVE"),
            member("ACC_HIDDEN_GEM", "PKG-GHOST", "ACTIVE"),
        ],
    );
    let outcome: Result<u64, DomainError> = db.write_transaction(|tx| {
        registry::insert_package_record(tx, &pkg)?;
        registry::activate_cas(tx, 0, &plan)
    });
    match outcome {
        Err(DomainError::Sqlite(message)) => assert!(
            message.contains("FOREIGN KEY"),
            "expected a foreign-key refusal, got {message}"
        ),
        other => panic!("expected the unknown package to be refused, got {other:?}"),
    }

    assert_eq!(
        count(&db, "package_record"),
        0,
        "the whole transaction rolled back"
    );
    assert_eq!(count(&db, "deployment_set"), 0);
    assert_eq!(count(&db, "deployment_member"), 0);
    assert_eq!(db.read(registry::active_revision).expect("readable"), None);
}

/// ⑦ A writer that was fenced out cannot activate anything, with or without a
/// correct expected revision.
#[test]
fn a_fenced_writer_cannot_activate() {
    let scratch = Scratch::new("fenced");
    let mut stale_holder = scratch.open();
    register(
        &mut stale_holder,
        &package("PKG-A", "S04_SWING_BREAKOUT", "1.0.0", 0x01),
    );

    let mut new_holder = scratch.open();
    assert_ne!(stale_holder.token(), new_holder.token());

    let blocked = activate(
        &mut stale_holder,
        0,
        &draft(
            "ghost deploy",
            vec![member("S04_SWING_BREAKOUT", "PKG-A", "ACTIVE")],
        ),
    );
    assert!(matches!(blocked, Err(DomainError::LeaseLost)));
    assert_eq!(
        count(&new_holder, "deployment_set"),
        0,
        "the fenced write left nothing"
    );
    assert_eq!(
        new_holder
            .read(registry::active_revision)
            .expect("readable"),
        None
    );

    assert_eq!(
        activate(
            &mut new_holder,
            0,
            &draft(
                "real deploy",
                vec![member("S04_SWING_BREAKOUT", "PKG-A", "ACTIVE")]
            )
        )
        .expect("the current holder may activate"),
        1
    );
}

/// ⑧ The registry tables arrived in schema generation 2, and every file this
/// build opens has them: a fresh file gets them from the DDL, and a
/// generation-1 file gets them from the same DDL right after its migration
/// commits (`golden_migrate.rs` owns that path and its fixtures).
///
/// The current generation is read from [`sqlite::RUNTIME_SCHEMA_VERSION`] rather
/// than written out again: a literal here would have to be edited by every
/// later generation, and an assert that has to be edited is an assert that gets
/// edited to whatever makes it pass. The declaration, not the number, is what
/// this golden owns (generation 3 = capital reservation split + `PENDING_CANCEL`).
#[test]
fn the_registry_tables_are_declared_strict_on_a_current_file() {
    const {
        assert!(
            sqlite::RUNTIME_SCHEMA_VERSION >= 2,
            "the registry tables arrived in schema generation 2"
        )
    };

    // STRICT, so a REAL can never land in a revision column.
    let fresh = Scratch::new("schemagen-fresh");
    let db = fresh.open();
    db.read(|conn| {
        let user_version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        assert_eq!(user_version, sqlite::RUNTIME_SCHEMA_VERSION);
        for table in [
            "package_record",
            "package_research_event",
            "deployment_set",
            "deployment_member",
            "deployment_held",
            "active_pointer",
        ] {
            let (found, strict): (i64, i64) = conn.query_row(
                "SELECT count(*), coalesce(max(strict), 0) FROM pragma_table_list
                 WHERE schema = 'main' AND name = ?1",
                [table],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            assert_eq!(found, 1, "runtime.sqlite must declare {table}");
            assert_eq!(strict, 1, "{table} must be STRICT");
        }
        Ok(())
    })
    .expect("readable");
}

/// ⑩ An open lot's pin is frozen by the database.
///
/// The registry module not writing these columns is a property of one module;
/// this is a property of the file, so a management path, a repair script or a
/// later writer cannot re-point an open lot at the package that replaced the one
/// it was entered under (`STRATEGY.md` §3-5). What a position does while it is
/// open — quantity, average price, the update clock — stays writable, or the
/// trigger would have frozen the position instead of its pin.
#[test]
fn an_open_position_pin_is_frozen_while_its_quantity_is_not() {
    let scratch = Scratch::new("position-pin");
    let mut db = scratch.open();
    register(
        &mut db,
        &package("PKG-A", "S04_SWING_BREAKOUT", "1.0.0", 0x01),
    );

    db.write_transaction(|tx| {
        tx.execute(
            "INSERT INTO open_positions
               (position_id, account_id, market, instrument_id, qty_raw, qty_scale,
                avg_price_raw, price_scale, management_owner_strategy,
                strategy_package_id, package_hash, package_version,
                originating_scenario_id, originating_scenario_revision,
                position_policy_version, entry_decision_id, opened_at_ns, updated_at_ns)
             VALUES ('POS-1', 'ACC-KR', 'KR', 'KRX:005930', 10, 0, 71_500, 0,
                     'S04_SWING_BREAKOUT', 'PKG-A', 'PKG-A', '1.0.0',
                     'SCN-1', 1, 'SWING_PM_V1', 'DEC-1',
                     1_700_000_000_000_000_000, 1_700_000_000_000_000_000)",
            [],
        )?;
        Ok(())
    })
    .expect("a position can be opened");

    // Driven off the exported array, so a ninth pin column added to the table
    // and forgotten in the trigger fails here instead of being silently mutable.
    assert_eq!(sqlite::OPEN_POSITION_PIN_COLUMNS.len(), 8);
    for column in sqlite::OPEN_POSITION_PIN_COLUMNS {
        let value = if column == "originating_scenario_revision" {
            "9999".to_string()
        } else {
            "'REPOINTED'".to_string()
        };
        let statement =
            format!("UPDATE open_positions SET {column} = {value} WHERE position_id = 'POS-1'");
        match db.write_transaction(|tx| {
            tx.execute(&statement, [])?;
            Ok(())
        }) {
            Err(DomainError::ImmutableRecord { table }) => {
                assert_eq!(table, "open_positions", "refused by {statement}");
            }
            other => panic!("{statement} must be refused as immutable, got {other:?}"),
        }
    }

    // A write that leaves `state_revision` where it was would publish two
    // distinct position states under one identity, so it is refused exactly as
    // a pin rewrite is — the counter is not optional bookkeeping.
    match db.write_transaction(|tx| {
        tx.execute(
            "UPDATE open_positions SET qty_raw = 25 WHERE position_id = 'POS-1'",
            [],
        )?;
        Ok(())
    }) {
        Err(DomainError::ImmutableRecord { table }) => assert_eq!(table, "open_positions"),
        other => panic!("a mutation that reuses a revision must be refused, got {other:?}"),
    }

    // The lot still moves. A partial fill and a re-average are ordinary writes,
    // as long as they advance the revision with the state they publish.
    db.write_transaction(|tx| {
        tx.execute(
            "UPDATE open_positions
                SET qty_raw = 25, avg_price_raw = 72_100,
                    updated_at_ns = 1_700_000_500_000_000_000,
                    state_revision = state_revision + 1
              WHERE position_id = 'POS-1'",
            [],
        )?;
        Ok(())
    })
    .expect("quantity, price and the update clock are not the pin");

    let (qty, owner, package_id, revision): (i64, String, String, i64) = db
        .read(|conn| {
            Ok(conn.query_row(
                "SELECT qty_raw, management_owner_strategy, strategy_package_id,
                        originating_scenario_revision
                   FROM open_positions WHERE position_id = 'POS-1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )?)
        })
        .expect("readable");
    assert_eq!(qty, 25, "the allowed write landed");
    assert_eq!(owner, "S04_SWING_BREAKOUT", "the pin is verbatim");
    assert_eq!(package_id, "PKG-A");
    assert_eq!(revision, 1);

    // Freezing the pin did not loosen the append-only tables it depends on: the
    // package a live pin names cannot be deleted out from under it.
    match db.write_transaction(|tx| {
        tx.execute("DELETE FROM package_record", [])?;
        Ok(())
    }) {
        Err(DomainError::ImmutableRecord { table }) => assert_eq!(table, "package_record"),
        other => panic!("package_record must stay undeletable, got {other:?}"),
    }
}

/// ⑨ A restart reads back the same active set — the pointer, its membership and
/// the stored artifacts all survive the process that wrote them.
#[test]
fn a_reopened_database_reads_back_the_same_active_set() {
    let scratch = Scratch::new("restart");
    let expected_members = vec![
        member("ACC_HIDDEN_GEM", "PKG-B", "NO_NEW"),
        member("S04_SWING_BREAKOUT", "PKG-A", "ACTIVE"),
    ];
    let first = package("PKG-A", "S04_SWING_BREAKOUT", "1.0.0", 0x01);
    let second = package("PKG-B", "ACC_HIDDEN_GEM", "1.0.0", 0x02);

    {
        let mut db = scratch.open();
        register(&mut db, &first);
        register(&mut db, &second);
        assert_eq!(
            activate(&mut db, 0, &draft("initial set", expected_members.clone()))
                .expect("activation"),
            1
        );
    }

    let reopened = scratch.open();
    assert_eq!(
        reopened.read(registry::active_revision).expect("readable"),
        Some(1)
    );
    assert_eq!(
        reopened
            .read(|conn| registry::members_of(conn, 1))
            .expect("readable"),
        expected_members
    );
    for expected in [&first, &second] {
        assert_eq!(
            reopened
                .read(|conn| registry::package_record(conn, &expected.package_id))
                .expect("readable")
                .expect("still registered"),
            *expected
        );
    }
}

/// ⑫ A revision can hold an older version of a strategy `NO_NEW` beside its member (FIX-1025
/// C6(c)): the held row is written with the revision, read back in order, as immutable as the
/// member, and refused when it names no member's strategy, the member's own package or a
/// package of another strategy — each refusal leaving the previous revision active.
#[test]
fn a_revision_holds_an_older_version_beside_its_member() {
    let scratch = Scratch::new("held");
    let mut db = scratch.open();
    register(
        &mut db,
        &package("PKG-OLD", "S04_SWING_BREAKOUT", "1.8.0", 0x01),
    );
    register(
        &mut db,
        &package("PKG-NEW", "S04_SWING_BREAKOUT", "1.9.0", 0x02),
    );
    register(
        &mut db,
        &package("PKG-ACC", "ACC_HIDDEN_GEM", "1.0.0", 0x03),
    );
    activate(
        &mut db,
        0,
        &draft(
            "first",
            vec![member("S04_SWING_BREAKOUT", "PKG-OLD", "ACTIVE")],
        ),
    )
    .expect("first activation");

    let refusals = [
        (
            "no member for the strategy",
            vec![member("ACC_HIDDEN_GEM", "PKG-ACC", "ACTIVE")],
            vec![held("S04_SWING_BREAKOUT", "PKG-OLD")],
        ),
        (
            "the member's own package",
            vec![member("S04_SWING_BREAKOUT", "PKG-NEW", "ACTIVE")],
            vec![held("S04_SWING_BREAKOUT", "PKG-NEW")],
        ),
        (
            "another strategy's package",
            vec![
                member("S04_SWING_BREAKOUT", "PKG-NEW", "ACTIVE"),
                member("ACC_HIDDEN_GEM", "PKG-ACC", "ACTIVE"),
            ],
            vec![held("ACC_HIDDEN_GEM", "PKG-OLD")],
        ),
        (
            "the same package twice",
            vec![member("S04_SWING_BREAKOUT", "PKG-NEW", "ACTIVE")],
            vec![
                held("S04_SWING_BREAKOUT", "PKG-OLD"),
                held("S04_SWING_BREAKOUT", "PKG-OLD"),
            ],
        ),
    ];
    for (case, members, kept) in refusals {
        let mut proposed = draft(case, members);
        proposed.held = kept;
        match activate(&mut db, 1, &proposed) {
            Err(DomainError::InvalidField { field, .. }) => {
                assert_eq!(field, "deployment_held.package_id", "{case}");
            }
            other => panic!("{case}: must be refused, got {other:?}"),
        }
        assert_eq!(
            db.read(registry::active_revision).expect("readable"),
            Some(1),
            "{case}: the previous revision stays active"
        );
    }
    assert_eq!(count(&db, "deployment_held"), 0);

    let mut handover = draft(
        "re-version beside the old one",
        vec![member("S04_SWING_BREAKOUT", "PKG-NEW", "ACTIVE")],
    );
    handover.held = vec![held("S04_SWING_BREAKOUT", "PKG-OLD")];
    assert_eq!(activate(&mut db, 1, &handover).expect("activation"), 2);
    assert_eq!(
        db.read(|conn| registry::members_of(conn, 2))
            .expect("readable"),
        handover.members
    );
    assert_eq!(
        db.read(|conn| registry::held_of(conn, 2))
            .expect("readable"),
        handover.held
    );
    assert!(
        db.read(|conn| registry::held_of(conn, 1))
            .expect("readable")
            .is_empty(),
        "the earlier revision held nothing"
    );

    for statement in [
        "UPDATE deployment_held SET package_id = 'PKG-NEW'",
        "DELETE FROM deployment_held",
    ] {
        match db.write_transaction(|tx| {
            tx.execute(statement, [])?;
            Ok(())
        }) {
            Err(DomainError::ImmutableRecord { table }) => assert_eq!(table, "deployment_held"),
            other => panic!("{statement} must be refused as immutable, got {other:?}"),
        }
    }
    assert_eq!(count(&db, "deployment_held"), 1);
}
