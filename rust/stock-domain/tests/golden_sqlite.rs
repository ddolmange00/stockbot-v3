//! Golden 7 (S8A spec §3, §8-2.3, §9-1 fencing/durability): single-writer lease
//! with a fencing token, schema versioning, durability, STRICT constraints.
//!
//! The connection is not public: every write goes through `write_transaction`,
//! which re-checks the fencing token first. A writer that was taken over can
//! therefore no longer write at all, rather than relying on it to remember to
//! call `renew_lease` (IN-0012 P0-5).

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::params;
use stock_domain::error::DomainError;
use stock_domain::sqlite::{self, Durability, WriterConnection, WriterId};

/// Session-scoped scratch file; removed on drop (including -wal/-shm siblings).
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        Scratch(std::env::temp_dir().join(format!(
            "stock-domain-{tag}-{}-{nanos}.sqlite",
            std::process::id()
        )))
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn open(&self, writer: WriterId) -> Result<WriterConnection, DomainError> {
        sqlite::open_with_wal(
            self.path(),
            writer,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            sqlite::durability_for(writer),
        )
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

fn now_ns() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos(),
    )
    .expect("fits i64")
}

/// Rewrites the lease row directly, simulating another process, without going
/// through the fencing check the API enforces.
fn forge_lease(db: &mut WriterConnection, pid: i64, heartbeat_ns: i64) {
    db.write_transaction(|tx| {
        tx.execute(
            "UPDATE writer_lease SET pid = ?1, heartbeat_ns = ?2 WHERE lease_id = 'singleton'",
            params![pid, heartbeat_ns],
        )?;
        Ok(())
    })
    .expect("we still hold the lease at this point");
}

#[test]
fn all_three_ddl_sets_apply_and_declare_their_tables() {
    let cases = [
        (
            "runtime",
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            vec![
                "open_positions",
                "open_orders",
                "capital_reservations",
                "pending_buys",
                "ipc_session_state",
                "ipc_outbox",
                "strategy_instance_ownership",
                "idempotency_keys",
                "runtime_heartbeat",
                "kill_switch",
                "runtime_mark",
                "runtime_valuation",
                "writer_lease",
            ],
        ),
        (
            "execution",
            WriterId::StockExecd,
            sqlite::EXECUTION_DDL,
            sqlite::EXECUTION_SCHEMA_VERSION,
            vec![
                "orders",
                "fills",
                "execution_reconcile",
                "ipc_session_state",
                "ipc_outbox",
                "idempotency_keys",
                "writer_lease",
            ],
        ),
        (
            "human",
            WriterId::StockSurface,
            sqlite::HUMAN_DDL,
            sqlite::HUMAN_SCHEMA_VERSION,
            vec!["human_commands", "human_decision_events", "writer_lease"],
        ),
    ];

    for (tag, writer, ddl, version, tables) in cases {
        let scratch = Scratch::new(tag);
        let db = sqlite::open_with_wal(
            scratch.path(),
            writer,
            ddl,
            version,
            sqlite::durability_for(writer),
        )
        .expect("ddl applies");

        db.read(|conn| {
            let journal: String = conn.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
            assert_eq!(journal.to_lowercase(), "wal", "{tag}");

            let user_version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
            assert_eq!(user_version, version, "{tag}");

            for table in tables {
                let (found, strict): (i64, i64) = conn.query_row(
                    "SELECT count(*), coalesce(max(strict), 0) FROM pragma_table_list
                     WHERE schema = 'main' AND name = ?1",
                    [table],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                assert_eq!(found, 1, "{tag}.sqlite must declare {table}");
                assert_eq!(strict, 1, "{tag}.{table} must be STRICT");
            }
            Ok(())
        })
        .expect("readable");
    }
}

/// The schema document and the DDL must not drift apart: `lease_token` was
/// present in one and missing from the other (IN-0012 P0-5).
#[test]
fn writer_lease_columns_match_the_declared_contract() {
    assert_eq!(
        sqlite::WRITER_LEASE_COLUMNS,
        [
            "lease_id",
            "writer",
            "pid",
            "lease_token",
            "acquired_at_ns",
            "heartbeat_ns",
        ]
    );

    let scratch = Scratch::new("leasecols");
    let db = scratch.open(WriterId::StockRuntime).expect("open");
    let actual: Vec<String> = db
        .read(|conn| {
            let mut stmt =
                conn.prepare("SELECT name FROM pragma_table_info('writer_lease') ORDER BY cid")?;
            let rows = stmt
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?;
            Ok(rows)
        })
        .expect("readable");
    assert_eq!(actual, sqlite::WRITER_LEASE_COLUMNS);
}

/// Commands, kill state and execution receipts must all survive power loss.
#[test]
fn execution_is_opened_with_full_durability() {
    assert_eq!(
        sqlite::durability_for(WriterId::StockExecd),
        Durability::Full
    );
    assert_eq!(
        sqlite::durability_for(WriterId::StockRuntime),
        Durability::Full
    );
    assert_eq!(
        sqlite::durability_for(WriterId::StockSurface),
        Durability::Full
    );

    let cases = [
        (
            "durfull",
            WriterId::StockExecd,
            sqlite::EXECUTION_DDL,
            sqlite::EXECUTION_SCHEMA_VERSION,
            2_i64, // FULL
        ),
        (
            "runtime-full",
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            2_i64, // FULL
        ),
    ];
    for (tag, writer, ddl, version, expected) in cases {
        let scratch = Scratch::new(tag);
        let db = sqlite::open_with_wal(
            scratch.path(),
            writer,
            ddl,
            version,
            sqlite::durability_for(writer),
        )
        .expect("open");
        let synchronous: i64 = db
            .read(|conn| Ok(conn.query_row("PRAGMA synchronous", [], |row| row.get(0))?))
            .expect("readable");
        assert_eq!(synchronous, expected, "{tag}");
        let wal_limit: i64 = db
            .read(|conn| Ok(conn.query_row("PRAGMA journal_size_limit", [], |row| row.get(0))?))
            .expect("readable");
        assert_eq!(wal_limit, 64 * 1024 * 1024, "{tag}: the WAL is cut back after a checkpoint");
    }
}

#[test]
fn kill_switch_is_per_account() {
    let scratch = Scratch::new("kill");
    let mut db = scratch.open(WriterId::StockRuntime).expect("ddl applies");
    db.write_transaction(|tx| {
        for (account, engaged, reason) in
            [("KR-CASH", 1, "daily loss limit"), ("US-CASH", 0, "clear")]
        {
            tx.execute(
                "INSERT INTO kill_switch (account_id, engaged, reason, engaged_at_unix_s, actor)
                 VALUES (?1, ?2, ?3, 0, 'stock-runtime')",
                params![account, engaged, reason],
            )?;
        }
        Ok(())
    })
    .expect("writable");

    let rows: i64 = db
        .read(|conn| Ok(conn.query_row("SELECT count(*) FROM kill_switch", [], |r| r.get(0))?))
        .expect("countable");
    assert_eq!(rows, 2);
}

#[test]
fn same_writer_same_process_may_reopen_and_bumps_the_token() {
    let scratch = Scratch::new("reopen");
    let first = scratch.open(WriterId::StockRuntime).expect("first open");
    let first_token = first.token();
    drop(first);

    let again = scratch.open(WriterId::StockRuntime).expect("same pid");
    assert_eq!(
        again.token(),
        first_token + 1,
        "each acquisition fences the previous holder"
    );
    assert_eq!(again.writer(), WriterId::StockRuntime);

    let (holder, pid): (String, i64) = again
        .read(|conn| {
            Ok(conn.query_row(
                "SELECT writer, pid FROM writer_lease WHERE lease_id = 'singleton'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?)
        })
        .expect("lease row exists");
    assert_eq!(holder, WriterId::StockRuntime.code());
    assert_eq!(pid, i64::from(std::process::id()));
}

/// Two instances of the *same* role are the dangerous case: both believe they
/// own the file. A live lease held by a different pid must fail closed.
#[test]
fn a_second_process_in_the_same_role_is_locked_out() {
    let scratch = Scratch::new("samerole");
    let mut db = scratch.open(WriterId::StockRuntime).expect("first open");
    forge_lease(&mut db, 999_999, now_ns());
    drop(db);

    assert!(matches!(
        scratch.open(WriterId::StockRuntime),
        Err(DomainError::LeaseHeld)
    ));
}

#[test]
fn a_different_writer_with_a_live_lease_is_locked_out() {
    let scratch = Scratch::new("otherrole");
    let mut db = scratch.open(WriterId::StockRuntime).expect("first open");
    forge_lease(&mut db, 999_999, now_ns());
    drop(db);

    assert!(matches!(
        scratch.open(WriterId::StockExecd),
        Err(DomainError::LeaseHeld)
    ));
}

/// A crashed writer must not lock the file forever.
#[test]
fn an_expired_lease_can_be_taken_over() {
    let scratch = Scratch::new("expired");
    let mut db = scratch.open(WriterId::StockRuntime).expect("first open");
    forge_lease(&mut db, 999_999, now_ns() - sqlite::LEASE_TTL_NS - 1);
    drop(db);

    let taken = scratch.open(WriterId::StockExecd).expect("expired lease");
    assert_eq!(taken.writer(), WriterId::StockExecd);
    let holder: String = taken
        .read(|conn| {
            Ok(conn.query_row(
                "SELECT writer FROM writer_lease WHERE lease_id = 'singleton'",
                [],
                |row| row.get(0),
            )?)
        })
        .expect("lease row");
    assert_eq!(holder, WriterId::StockExecd.code());
}

#[test]
fn renew_keeps_the_token_and_refreshes_the_heartbeat() {
    let scratch = Scratch::new("renew");
    let mut db = scratch.open(WriterId::StockRuntime).expect("open");
    // One missed heartbeat: stale enough to prove the refresh moved, live enough
    // that renewing is still legitimate.
    let stale = now_ns() - 2 * sqlite::LEASE_HEARTBEAT_NS;
    forge_lease(&mut db, i64::from(std::process::id()), stale);

    db.renew_lease().expect("still ours");

    let (token, heartbeat): (i64, i64) = db
        .read(|conn| {
            Ok(conn.query_row(
                "SELECT lease_token, heartbeat_ns FROM writer_lease
                 WHERE lease_id = 'singleton'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?)
        })
        .expect("lease row");
    assert_eq!(u64::try_from(token).expect("non-negative"), db.token());
    assert!(heartbeat > stale, "renew must refresh the heartbeat");
}

/// The whole point of fencing: after a takeover the stale holder cannot write,
/// with or without calling `renew_lease` first.
#[test]
fn a_fenced_writer_can_no_longer_write() {
    let scratch = Scratch::new("fenced");
    let mut stale_holder = scratch.open(WriterId::StockRuntime).expect("first open");
    let mut new_holder = scratch.open(WriterId::StockRuntime).expect("takeover");
    assert_ne!(stale_holder.token(), new_holder.token());

    let blocked = stale_holder.write_transaction(|tx| {
        tx.execute(
            "INSERT INTO kill_switch (account_id, engaged, reason, engaged_at_unix_s, actor)
             VALUES ('KR-CASH', 1, 'stale writer', 0, 'ghost')",
            [],
        )?;
        Ok(())
    });
    assert!(matches!(blocked, Err(DomainError::LeaseLost)));
    assert!(matches!(
        stale_holder.renew_lease(),
        Err(DomainError::LeaseLost)
    ));

    new_holder.renew_lease().expect("current holder is fine");
    new_holder
        .write_transaction(|tx| {
            tx.execute(
                "INSERT INTO kill_switch (account_id, engaged, reason, engaged_at_unix_s, actor)
                 VALUES ('KR-CASH', 1, 'real writer', 0, 'stock-runtime')",
                [],
            )?;
            Ok(())
        })
        .expect("current holder may write");

    // The blocked statement left nothing behind.
    let actor: String = new_holder
        .read(|conn| Ok(conn.query_row("SELECT actor FROM kill_switch", [], |row| row.get(0))?))
        .expect("one row");
    assert_eq!(actor, "stock-runtime");
}

#[test]
fn stale_holder_cannot_release_successor_and_release_preserves_fencing_generation() {
    let scratch = Scratch::new("releasefence");
    let mut stale_holder = scratch.open(WriterId::StockRuntime).expect("first open");
    let stale_token = stale_holder.token();
    let mut current_holder = scratch.open(WriterId::StockRuntime).expect("successor");
    let current_token = current_holder.token();
    assert!(current_token > stale_token);

    assert!(matches!(
        stale_holder.release_lease(),
        Err(DomainError::LeaseLost)
    ));
    current_holder
        .renew_lease()
        .expect("stale release must not affect successor");

    current_holder
        .release_lease()
        .expect("current fenced release");
    assert!(matches!(
        current_holder.renew_lease(),
        Err(DomainError::LeaseLost)
    ));

    let next_holder = scratch
        .open(WriterId::StockRuntime)
        .expect("immediate reacquire");
    assert!(next_holder.token() > current_token);
}

/// A takeover that happens while the old holder sleeps (heartbeat expiry) must
/// have the same effect as an explicit one.
#[test]
fn a_writer_whose_lease_expired_and_was_taken_over_cannot_write() {
    let scratch = Scratch::new("expiredwrite");
    let mut old = scratch.open(WriterId::StockRuntime).expect("first open");
    forge_lease(&mut old, i64::from(std::process::id()), 0);

    // Another process takes the expired lease.
    let _new = scratch.open(WriterId::StockExecd).expect("takeover");

    let blocked = old.write_transaction(|tx| {
        tx.execute(
            "INSERT INTO kill_switch (account_id, engaged, reason, engaged_at_unix_s, actor)
             VALUES ('KR-CASH', 1, 'zombie', 0, 'ghost')",
            [],
        )?;
        Ok(())
    });
    assert!(matches!(blocked, Err(DomainError::LeaseLost)));
}

#[test]
fn a_failing_write_transaction_rolls_back() {
    let scratch = Scratch::new("rollback");
    let mut db = scratch.open(WriterId::StockRuntime).expect("open");
    let outcome: Result<(), DomainError> = db.write_transaction(|tx| {
        tx.execute(
            "INSERT INTO kill_switch (account_id, engaged, reason, engaged_at_unix_s, actor)
             VALUES ('KR-CASH', 1, 'half done', 0, 'stock-runtime')",
            [],
        )?;
        Err(DomainError::InvalidTransition)
    });
    assert!(matches!(outcome, Err(DomainError::InvalidTransition)));

    let rows: i64 = db
        .read(|conn| Ok(conn.query_row("SELECT count(*) FROM kill_switch", [], |r| r.get(0))?))
        .expect("countable");
    assert_eq!(rows, 0, "a failed transaction must leave no rows");
}

/// A generation this build has no path for is refused at the door, before the
/// lease or any DDL. Here the file is *older* than the caller's constant, which
/// is the shape an unknown generation always has.
///
/// Migrated generations, and the refusals that name why they cannot move, are
/// `golden_migrate.rs`.
#[test]
fn a_file_written_by_another_schema_version_is_refused() {
    let scratch = Scratch::new("schemaver");
    drop(scratch.open(WriterId::StockRuntime).expect("first open"));

    let mismatch = sqlite::open_with_wal(
        scratch.path(),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION + 1,
        Durability::Normal,
    );
    match mismatch {
        Err(DomainError::SchemaMigrationUnavailable {
            found, expected, ..
        }) => {
            assert_eq!(found, sqlite::RUNTIME_SCHEMA_VERSION);
            assert_eq!(expected, sqlite::RUNTIME_SCHEMA_VERSION + 1);
        }
        other => panic!("expected SchemaMigrationUnavailable, got {other:?}"),
    }
}

/// Generation 2 of `runtime.sqlite` is refused because it was never released —
/// it existed in a working tree and no commit carries it, so no file can be of
/// that generation and no migration is written for it.
///
/// Generation 1 → 3 (runtime) and 1 → 2 (execution) are migrations now, not
/// refusals, and they live with their fixtures in `golden_migrate.rs`; the
/// vocabulary those migrations must not invent is the next golden below.
#[test]
fn an_unreleased_runtime_generation_is_refused_not_translated() {
    // Asserted against the migration table rather than a literal generation
    // number: what makes generation 2 a refusal is that no path starts at it.
    assert!(
        !sqlite::migrate::RUNTIME_MIGRATIONS
            .iter()
            .any(|migration| migration.from == 2),
        "generation 2 was never released, so this build writes no path out of it"
    );

    let scratch = Scratch::new("gen2");
    let generation_two = sqlite::open_with_wal(
        scratch.path(),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        2,
        Durability::Normal,
    )
    .expect("a file can be stamped generation 2 for the test");
    drop(generation_two);

    match scratch.open(WriterId::StockRuntime) {
        Err(DomainError::SchemaMigrationUnavailable {
            found,
            expected,
            reason,
        }) => {
            assert_eq!(found, 2, "the file on disk claims generation 2");
            assert_eq!(
                expected,
                sqlite::RUNTIME_SCHEMA_VERSION,
                "this build is the current generation"
            );
            assert!(reason.contains("unreleased"), "{reason}");
        }
        other => panic!("expected SchemaMigrationUnavailable, got {other:?}"),
    }
}

/// The two reservation axes are two columns, and each is CHECK-constrained to
/// its own `stock-domain` enum (owner decision GPT-REPLY-8c-0002 Decision 2).
#[test]
fn capital_reservation_class_and_saga_are_separate_constrained_columns() {
    use stock_domain::reservation::{ReservationClass, ReservationSagaState};

    let scratch = Scratch::new("reservation");
    let mut db = scratch.open(WriterId::StockRuntime).expect("open");

    let mut insert = |id: &str, class: &str, state: &str| {
        db.write_transaction(|tx| {
            tx.execute(
                "INSERT INTO capital_reservations (reservation_id, account_id, strategy_id,
                   scenario_id, scenario_revision, amount_raw, amount_scale, currency,
                   reservation_class, state, created_at_ns, expires_at_ns)
                 VALUES (?1, 'KR-CASH', 'S04_SWING_BREAKOUT', 'SCN-1', 1, 1000000, 0, 'KRW',
                         ?2, ?3, 0, 30000000000)",
                params![id, class, state],
            )?;
            Ok(())
        })
    };

    // Every declared combination of the two axes is writable — that is what
    // "independent axes" means: a hard reservation that is still only REQUESTED
    // has to be expressible.
    for class in ReservationClass::ALL {
        for state in ReservationSagaState::ALL {
            insert(
                &format!("R-{}-{}", class.code(), state.code()),
                class.code(),
                state.code(),
            )
            .unwrap_or_else(|err| panic!("{class} x {state} must be storable: {err}"));
        }
    }

    // The retired generation-2 vocabulary is refused, not translated.
    for retired in ["RESERVED", "CONSUMED"] {
        assert!(
            insert(&format!("R-old-{retired}"), "HARD_RESERVED", retired).is_err(),
            "{retired} is generation-2 vocabulary and must not be accepted"
        );
    }
    // A class value is not a saga state and vice versa.
    assert!(insert("R-mix-1", "HARD_RESERVED", "HARD_RESERVED").is_err());
    assert!(insert("R-mix-2", "PREPARED", "PREPARED").is_err());
}

#[test]
fn strict_tables_refuse_a_real_in_an_integer_column() {
    let scratch = Scratch::new("strict");
    let mut db = scratch.open(WriterId::StockRuntime).expect("open");
    let err = db.write_transaction(|tx| {
        tx.execute(
            "INSERT INTO runtime_heartbeat (writer, pid, sequence, execution_mode, sent_at_ns)
             VALUES ('STOCK_RUNTIME', 1.5, 1, 'SHADOW', 0)",
            [],
        )?;
        Ok(())
    });
    assert!(err.is_err(), "STRICT must reject a non-integral REAL");

    // A losslessly integral value is still accepted, so the guard is about type
    // damage rather than about rejecting arithmetic.
    db.write_transaction(|tx| {
        tx.execute(
            "INSERT INTO runtime_heartbeat (writer, pid, sequence, execution_mode, sent_at_ns)
             VALUES ('STOCK_RUNTIME', 2.0, 1, 'SHADOW', 0)",
            [],
        )?;
        Ok(())
    })
    .expect("2.0 is an integer");
}

#[test]
fn primary_keys_and_state_columns_are_constrained() {
    let scratch = Scratch::new("checks");
    let mut db = scratch.open(WriterId::StockRuntime).expect("open");

    let null_key = db.write_transaction(|tx| {
        tx.execute(
            "INSERT INTO idempotency_keys (idempotency_key, scope, request_hash, created_at_ns)
             VALUES (NULL, 'order', 'h', 0)",
            [],
        )?;
        Ok(())
    });
    assert!(null_key.is_err(), "a NULL idempotency key must be refused");

    let mut insert_order = |state: &str| {
        db.write_transaction(|tx| {
            tx.execute(
                "INSERT INTO open_orders (intent_id, idempotency_key, account_id, instrument_id,
                   side, order_kind, qty_raw, qty_scale, limit_price_raw, price_scale, state,
                   scenario_id, scenario_revision, created_at_ns, updated_at_ns)
                 VALUES (?1, ?1, 'KR-CASH', 'KRX:005930', 'BUY', 'LIMIT', 10, 0, 71500, 0, ?2,
                         'SCN-1', 1, 0, 0)",
                params![format!("INT-{state}"), state],
            )?;
            Ok(())
        })
    };
    assert!(
        insert_order("ORDER_PENDING").is_err(),
        "ORDER_PENDING is an entry state, not an order state"
    );
    // Every OrderState the domain declares must be storable, or a legal
    // transition would fail at write time instead of at review time.
    // PENDING_CANCEL is the newest (GPT-REPLY-8c-0002 Decision 1).
    for state in stock_domain::execution::OrderState::ALL {
        insert_order(state.code()).unwrap_or_else(|err| panic!("{state} must be storable: {err}"));
    }
}

#[test]
fn human_command_states_are_constrained_to_the_domain_enum() {
    use stock_domain::human::HumanCommandState;

    let scratch = Scratch::new("human");
    let mut db = sqlite::open_with_wal(
        scratch.path(),
        WriterId::StockSurface,
        sqlite::HUMAN_DDL,
        sqlite::HUMAN_SCHEMA_VERSION,
        sqlite::durability_for(WriterId::StockSurface),
    )
    .expect("open");

    db.write_transaction(|tx| {
        for state in HumanCommandState::ALL {
            tx.execute(
                "INSERT INTO human_commands (command_id, kind, issued_by, payload_json, state,
                   issued_at_ns)
                 VALUES (?1, 'WATCH_ADD', 'owner', '{}', ?1, 0)",
                params![state.code()],
            )?;
        }
        Ok(())
    })
    .expect("all four states are insertable");

    let bogus = db.write_transaction(|tx| {
        tx.execute(
            "INSERT INTO human_commands (command_id, kind, issued_by, payload_json, state,
               issued_at_ns)
             VALUES ('x', 'WATCH_ADD', 'owner', '{}', 'MAYBE', 0)",
            [],
        )?;
        Ok(())
    });
    assert!(bogus.is_err(), "an unknown human command state is refused");
}

#[test]
fn broker_fill_ids_are_unique_per_account_but_may_be_absent() {
    let scratch = Scratch::new("fills");
    let mut db = sqlite::open_with_wal(
        scratch.path(),
        WriterId::StockExecd,
        sqlite::EXECUTION_DDL,
        sqlite::EXECUTION_SCHEMA_VERSION,
        sqlite::durability_for(WriterId::StockExecd),
    )
    .expect("open");

    db.write_transaction(|tx| {
        tx.execute(
            "INSERT INTO orders (order_id, intent_id, idempotency_key, account_id, market,
               instrument_id, side, order_kind, qty_raw, qty_scale, price_scale,
               filled_qty_raw, state, execution_mode, scenario_id, scenario_revision,
               updated_at_ns)
             VALUES ('ORD-1', 'INT-1', 'IDK-1', 'KR-CASH', 'KR', 'KRX:005930', 'BUY',
                     'LIMIT', 10, 0, 0, 0, 'SUBMITTED', 'SHADOW', 'SCN-1', 1, 0)",
            [],
        )?;
        Ok(())
    })
    .expect("parent order");

    let mut insert_fill = |fill_id: &str, broker: Option<&str>| {
        db.write_transaction(|tx| {
            tx.execute(
                "INSERT INTO fills (fill_id, order_id, broker_fill_id, account_id, instrument_id,
                   side, qty_raw, qty_scale, price_raw, price_scale, fee_raw, fee_scale,
                   attribution, occurred_at_ns, ingested_at_ns)
                 VALUES (?1, 'ORD-1', ?2, 'KR-CASH', 'KRX:005930', 'BUY', 5, 0, 71500, 0, 12, 0,
                         'ORDER_ID', 0, 0)",
                params![fill_id, broker],
            )?;
            Ok(())
        })
    };

    insert_fill("F-1", Some("B-1")).expect("first fill");
    assert!(
        insert_fill("F-2", Some("B-1")).is_err(),
        "the same broker fill must not be counted twice"
    );
    insert_fill("F-3", None).expect("an unknown broker id is allowed");
    insert_fill("F-4", None).expect("and stays allowed more than once");
}

#[test]
fn writer_codes_are_stable() {
    assert_eq!(WriterId::StockRuntime.code(), "STOCK_RUNTIME");
    assert_eq!(WriterId::StockExecd.code(), "STOCK_EXECD");
    assert_eq!(WriterId::StockSurface.code(), "STOCK_SURFACE");
    assert_eq!(Durability::Normal.code(), "NORMAL");
    assert_eq!(Durability::Full.code(), "FULL");
}
