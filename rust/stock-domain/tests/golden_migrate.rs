//! Golden: atomic `PRAGMA user_version` migration (GPT-PROPOSAL-8c-0001 §4.3,
//! `plan/S8.md` §D).
//!
//! Every generation-1 file here is built from the DDL as it was **committed** —
//! `tests/fixtures/{lease,runtime,execution}_v1.sql` are `git show
//! 54812cd8:rust/stock-domain/migrations/*.sql` verbatim — rather than from the
//! current DDL with an older number stamped on it. A file stamped 1 but shaped
//! like generation 3 would let a migration that translates nothing pass.
//!
//! What these goldens own:
//!
//! * a generation-1 file opens at its file's current generation with its rows
//!   intact and its vocabulary translated only where the translation is
//!   decidable, and each later step adds its generation's tables and nothing
//!   else;
//! * a failure anywhere in the plan leaves schema, rows **and** `user_version` at
//!   the old generation — the property SQLite's `user_version` page does not
//!   itself promise, pinned on this rusqlite / SQLite build;
//! * a caller's `MigrationRepair` — the restatement a step's SQL cannot express —
//!   commits with the generation that needs it and rolls back with it, so an
//!   interrupted boot cannot publish a generation whose repair never ran
//!   (GPT-AUTO-CHECK-0063 P0-2);
//! * an unreleased or newer generation is still refused, untouched.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use stock_domain::error::DomainError;
use stock_domain::sqlite::migrate::{self, DbKind, Migration};
use stock_domain::sqlite::{self, Durability, LeasePolicy, WriterId};

const LEASE_V1: &str = include_str!("fixtures/lease_v1.sql");
const RUNTIME_V1: &str = include_str!("fixtures/runtime_v1.sql");
const EXECUTION_V1: &str = include_str!("fixtures/execution_v1.sql");
/// Byte-identical to `migrations/human.sql` apart from a comment: generation 1
/// → 2 of `human.sqlite` is the lease column rename and nothing else.
const HUMAN_V1: &str = include_str!("fixtures/human_v1.sql");

/// The generation-1 lease heartbeat used by every fixture, in whole seconds.
///
/// Far enough in the past that the lease is long expired at any real `now`, so
/// the claim after the migration is never refused for a reason this golden did
/// not arrange.
const LEASE_SECONDS: i64 = 1_700_000_000;

/// Session-scoped scratch file; removed on drop (including -wal/-shm siblings).
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        Scratch(std::env::temp_dir().join(format!(
            "stock-domain-migrate-{tag}-{}-{nanos}.sqlite",
            std::process::id()
        )))
    }

    fn path(&self) -> &Path {
        &self.0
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

/// Writes a generation-1 file: committed DDL, the rows a real file would hold,
/// a lease row in seconds, and `user_version = 1`.
fn write_generation_one(path: &Path, ddl: &str, rows: &str) {
    let conn = Connection::open(path).expect("create the fixture file");
    let mode: String = conn
        .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .expect("wal");
    assert_eq!(mode.to_lowercase(), "wal");
    conn.execute_batch(LEASE_V1)
        .expect("generation-1 lease DDL");
    conn.execute_batch(ddl).expect("generation-1 DDL");
    conn.execute(
        "INSERT INTO writer_lease
           (lease_id, writer, pid, lease_token, acquired_at_unix_s, heartbeat_unix_s)
         VALUES ('singleton', 'STOCK_RUNTIME', ?1, 1, ?2, ?2)",
        rusqlite::params![i64::from(std::process::id()), LEASE_SECONDS],
    )
    .expect("generation-1 lease row");
    conn.execute_batch(rows).expect("generation-1 rows");
    conn.execute_batch("PRAGMA user_version = 1")
        .expect("stamp generation 1");
}

/// Rows a generation-1 `runtime.sqlite` would hold. `{states}` is spliced in so
/// one fixture serves both the decidable and the undecidable case.
fn runtime_rows(reservation_states: &[&str]) -> String {
    let reservations = reservation_states
        .iter()
        .enumerate()
        .map(|(index, state)| {
            format!(
                "INSERT INTO capital_reservations (reservation_id, account_id, strategy_id,
                   scenario_id, scenario_revision, amount_raw, amount_scale, currency, state,
                   created_at_ns, expires_at_ns)
                 VALUES ('R-{index}', 'KR-CASH', 'S04_SWING_BREAKOUT', 'SCN-1', 1,
                         {amount}, 0, 'KRW', '{state}', 100, 30000000000);",
                amount = 1_000_000 + index
            )
        })
        .collect::<String>();

    format!(
        "INSERT INTO open_positions (position_id, account_id, market, instrument_id, qty_raw,
           qty_scale, avg_price_raw, price_scale, management_owner_strategy, strategy_package_id,
           package_hash, package_version, originating_scenario_id, originating_scenario_revision,
           position_policy_version, entry_decision_id, opened_at_ns, updated_at_ns)
         VALUES ('POS-1', 'KR-CASH', 'KR', 'KRX:005930', 10, 0, 71000, 0,
                 'S04_SWING_BREAKOUT', 'PKG-A', 'abc123', '1.0.0', 'SCN-1', 1, 'PP-1', 'DEC-1',
                 100, 200);

         INSERT INTO open_orders (intent_id, idempotency_key, account_id, instrument_id, side,
           order_kind, qty_raw, qty_scale, limit_price_raw, price_scale, state, scenario_id,
           scenario_revision, rung_id, created_at_ns, updated_at_ns)
         VALUES ('INT-1', 'IDEM-1', 'KR-CASH', 'KRX:005930', 'BUY', 'LIMIT', 10, 0, 71000, 0,
                 'ACK', 'SCN-1', 1, 'RUNG-1', 100, 200),
                ('INT-2', 'IDEM-2', 'KR-CASH', 'KRX:000660', 'SELL', 'MARKET', 5, 0, NULL, 0,
                 'FILLED', 'SCN-2', 1, NULL, 300, 400);

         INSERT INTO pending_buys (pending_id, account_id, instrument_id, intent_id,
           reservation_id, qty_raw, qty_scale, rung_id, created_at_ns)
         VALUES ('PB-1', 'KR-CASH', 'KRX:005930', 'INT-1', 'R-0', 10, 0, 'RUNG-1', 100);

         INSERT INTO strategy_instance_ownership (lot_id, position_id, account_id, instrument_id,
           management_owner_strategy, originating_scenario_id, originating_scenario_revision,
           assigned_at_ns)
         VALUES ('LOT-1', 'POS-1', 'KR-CASH', 'KRX:005930', 'S04_SWING_BREAKOUT', 'SCN-1', 1, 100);

         INSERT INTO idempotency_keys (idempotency_key, scope, request_hash, outcome,
           created_at_ns, settled_at_ns)
         VALUES ('IDEM-1', 'ORDER', 'hash-1', NULL, 100, NULL);

         INSERT INTO runtime_heartbeat (writer, pid, sequence, execution_mode, sent_at_ns)
         VALUES ('STOCK_RUNTIME', 4242, 7, 'SHADOW', 100);

         INSERT INTO kill_switch (account_id, engaged, reason, engaged_at_unix_s, actor)
         VALUES ('KR-CASH', 0, 'none', 0, 'owner');

         {reservations}"
    )
}

/// Rows a generation-1 `execution.sqlite` would hold, including a `fills` row so
/// the `fills.order_id -> orders.order_id` foreign key is exercised by the
/// `orders` rewrite.
const EXECUTION_ROWS: &str = "
INSERT INTO orders (order_id, broker_order_id, intent_id, idempotency_key, account_id, market,
  instrument_id, side, order_kind, qty_raw, qty_scale, limit_price_raw, price_scale,
  filled_qty_raw, state, execution_mode, scenario_id, scenario_revision, rung_id,
  submitted_at_ns, updated_at_ns)
VALUES ('ORD-1', 'BRK-1', 'INT-1', 'IDEM-1', 'KR-CASH', 'KR', 'KRX:005930', 'BUY', 'LIMIT',
        10, 0, 71000, 0, 4, 'PARTIAL', 'SHADOW', 'SCN-1', 1, 'RUNG-1', 150, 200),
       ('ORD-2', NULL, 'INT-2', 'IDEM-2', 'KR-CASH', 'KR', 'KRX:000660', 'SELL', 'MARKET',
        5, 0, NULL, 0, 0, 'INTENT', 'SHADOW', 'SCN-2', 1, NULL, NULL, 300);

INSERT INTO fills (fill_id, order_id, broker_fill_id, account_id, instrument_id, side, qty_raw,
  qty_scale, price_raw, price_scale, fee_raw, fee_scale, attribution, occurred_at_ns,
  ingested_at_ns)
VALUES ('FILL-1', 'ORD-1', 'BFILL-1', 'KR-CASH', 'KRX:005930', 'BUY', 4, 0, 71000, 0, 15, 0,
        'ORDER_ID', 160, 170);

INSERT INTO execution_reconcile (reconcile_id, account_id, instrument_id, order_id, state,
  expected_json, observed_json, detail, opened_at_ns, resolved_at_ns)
VALUES ('REC-1', 'KR-CASH', 'KRX:005930', 'ORD-1', 'LAGGING', '{}', '{}', 'waiting', 180, NULL);

INSERT INTO idempotency_keys (idempotency_key, scope, request_hash, order_id, outcome,
  created_at_ns, settled_at_ns)
VALUES ('IDEM-1', 'ORDER', 'hash-1', 'ORD-1', NULL, 150, NULL);
";

/// Rows a generation-1 `human.sqlite` would hold.
const HUMAN_ROWS: &str = "
INSERT INTO human_commands (command_id, kind, issued_by, payload_json, state, reject_reason,
  issued_at_ns, applied_at_ns)
VALUES ('CMD-1', 'WATCH_ADD', 'owner', '{}', 'APPLIED', NULL, 100, 200);

INSERT INTO human_decision_events (event_id, account_id, instrument_id, human_action,
  brain_intent, divergence, qty_raw, qty_scale, price_raw, price_scale, scenario_id,
  scenario_revision, brain_context_json, note, occurred_at_ns, ingested_at_ns)
VALUES ('EV-1', 'KR-CASH', 'KRX:005930', 'SELL', 'HOLD', 1, 10, 0, 71000, 0, 'SCN-1', 1,
        '{}', 'owner overrode the hold', 150, 160);
";

fn user_version(path: &Path) -> i64 {
    let conn = Connection::open(path).expect("open");
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("user_version")
}

fn columns(conn: &Connection, table: &str) -> Vec<String> {
    let mut stmt = conn
        .prepare("SELECT name FROM pragma_table_info(?1) ORDER BY cid")
        .expect("prepare");
    stmt.query_map([table], |row| row.get::<_, String>(0))
        .expect("query")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect")
}

fn table_sql(conn: &Connection, table: &str) -> String {
    conn.query_row(
        "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [table],
        |row| row.get(0),
    )
    .expect("table exists")
}

fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
        row.get(0)
    })
    .expect("count")
}

/// The generation-9 tables (`migrations/lifecycle.sql`), in file order.
const LIFECYCLE_TABLES: [&str; 12] = [
    "engine_sequence",
    "candidate_record",
    "instrument_family",
    "no_trade_record",
    "no_trade_reason",
    "no_trade_outcome",
    "decision_run",
    "decision_tape_link",
    "decision_tape_seal",
    "runner_journal",
    "position_state",
    "capital_allocation",
];

/// Schema objects of `kind` (`'table'`, `'index'`, `'trigger'`, or `NULL` for
/// every kind, automatic indexes included) that belong to a generation-9
/// table.
fn lifecycle_objects_of(conn: &Connection, kind: Option<&str>) -> i64 {
    let tables = LIFECYCLE_TABLES
        .map(|table| format!("'{table}'"))
        .join(", ");
    conn.query_row(
        &format!(
            "SELECT count(*) FROM sqlite_master WHERE tbl_name IN ({tables})
               AND (?1 IS NULL OR type = ?1)"
        ),
        [kind],
        |row| row.get(0),
    )
    .expect("count lifecycle objects")
}

/// Every schema object that belongs to a generation-9 table.
fn lifecycle_objects(conn: &Connection) -> i64 {
    lifecycle_objects_of(conn, None)
}

/// Whether `table` is gone from the file (`sqlite_master` names no table of it).
fn absent(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [table],
        |row| row.get::<_, i64>(0),
    )
    .expect("master")
        == 0
}

// ---------------------------------------------------------------------------
// ① happy path
// ---------------------------------------------------------------------------

/// A committed generation-1 `runtime.sqlite` opens at the current generation,
/// keeps every row, and translates only the values whose meaning carries over.
#[test]
fn a_generation_one_runtime_file_is_migrated_in_place() {
    let scratch = Scratch::new("runtime-1-to-3");
    write_generation_one(
        scratch.path(),
        RUNTIME_V1,
        &runtime_rows(&["CONSUMED", "RELEASED", "EXPIRED"]),
    );

    let mut db = sqlite::open_with_wal(
        scratch.path(),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        Durability::Normal,
    )
    .expect("a generation-1 runtime file migrates and opens");

    db.read(|conn| {
        let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        assert_eq!(version, sqlite::RUNTIME_SCHEMA_VERSION);
        assert_eq!(count(conn, "ipc_session_state"), 0);
        assert_eq!(count(conn, "ipc_outbox"), 0);

        // Nothing was dropped on the way.
        assert_eq!(count(conn, "open_positions"), 1);
        assert_eq!(count(conn, "open_orders"), 2);
        assert_eq!(count(conn, "capital_reservations"), 3);
        assert_eq!(count(conn, "pending_buys"), 1);
        assert_eq!(count(conn, "strategy_instance_ownership"), 1);
        assert_eq!(count(conn, "idempotency_keys"), 1);
        assert_eq!(count(conn, "runtime_heartbeat"), 1);
        assert_eq!(count(conn, "kill_switch"), 1);

        // open_orders carried over column for column; the CHECK widened.
        let (side, state, limit): (String, String, Option<i64>) = conn.query_row(
            "SELECT side, state, limit_price_raw FROM open_orders WHERE intent_id = 'INT-1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        assert_eq!(
            (side.as_str(), state.as_str(), limit),
            ("BUY", "ACK", Some(71000))
        );
        let market_limit: Option<i64> = conn.query_row(
            "SELECT limit_price_raw FROM open_orders WHERE intent_id = 'INT-2'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(market_limit, None, "NULL is not translated into a 0 price");

        // Class is the conservative HARD_RESERVED, saga states are the decidable
        // three, and both columns are present and CHECK-constrained.
        let mut stmt = conn.prepare(
            "SELECT reservation_id, reservation_class, state FROM capital_reservations
             ORDER BY reservation_id",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(
            rows,
            vec![
                (
                    "R-0".to_owned(),
                    "HARD_RESERVED".to_owned(),
                    "COMMITTED".to_owned()
                ),
                (
                    "R-1".to_owned(),
                    "HARD_RESERVED".to_owned(),
                    "RELEASED".to_owned()
                ),
                (
                    "R-2".to_owned(),
                    "HARD_RESERVED".to_owned(),
                    "EXPIRED".to_owned()
                ),
            ]
        );

        // The lease table is in nanoseconds, so the claim could read it at all.
        assert!(columns(conn, "writer_lease").contains(&"heartbeat_ns".to_owned()));

        // Additive generation-2/3 objects are created by the idempotent DDL the
        // open applies after the migration commits.
        for table in [
            "package_record",
            "package_research_event",
            "deployment_set",
            "deployment_member",
            "deployment_held",
            "active_pointer",
        ] {
            assert_eq!(count(conn, table), 0, "{table} must exist");
        }
        let triggers: i64 = conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'trigger'
             AND name = 'open_positions_pin_is_immutable'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(triggers, 1);

        // Both indexes the generation-3 table declares are back after the rewrite.
        let indexes: i64 = conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'index'
             AND name IN ('ix_capital_reservations_account', 'ix_capital_reservations_class',
                          'ix_open_orders_account_state')",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(indexes, 3);
        Ok(())
    })
    .expect("readable");

    // The generation-3 vocabulary is writable on the migrated file.
    db.write_transaction(|tx| {
        tx.execute(
            "UPDATE open_orders SET state = 'PENDING_CANCEL' WHERE intent_id = 'INT-1'",
            [],
        )?;
        Ok(())
    })
    .expect("PENDING_CANCEL is legal after the migration");

    // And the pin trigger that arrived with generation 2 is live on the rows the
    // migration carried forward, not only on rows written afterwards.
    let refused = db.write_transaction(|tx| {
        tx.execute(
            "UPDATE open_positions SET strategy_package_id = 'PKG-B' WHERE position_id = 'POS-1'",
            [],
        )?;
        Ok(())
    });
    assert!(
        matches!(refused, Err(DomainError::ImmutableRecord { ref table }) if table == "open_positions"),
        "the pin must be frozen on a migrated row too, got {refused:?}"
    );
}

/// A committed generation-1 `execution.sqlite` opens at the current generation
/// with its orders, fills and the foreign key between them intact.
#[test]
fn a_generation_one_execution_file_is_migrated_in_place() {
    let scratch = Scratch::new("execution-1-to-2");
    write_generation_one(scratch.path(), EXECUTION_V1, EXECUTION_ROWS);
    // The lease row names the runtime writer in the shared helper; execution
    // claims its own role, and the same-pid reconnect path allows that.
    let mut db = sqlite::open_with_wal(
        scratch.path(),
        WriterId::StockExecd,
        sqlite::EXECUTION_DDL,
        sqlite::EXECUTION_SCHEMA_VERSION,
        Durability::Full,
    )
    .expect("a generation-1 execution file migrates and opens");

    db.read(|conn| {
        let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        assert_eq!(version, sqlite::EXECUTION_SCHEMA_VERSION);
        assert_eq!(count(conn, "ipc_session_state"), 0);
        assert_eq!(count(conn, "ipc_outbox"), 0);
        assert_eq!(count(conn, "orders"), 2);
        assert_eq!(count(conn, "fills"), 1);
        assert_eq!(count(conn, "execution_reconcile"), 1);
        assert_eq!(count(conn, "idempotency_keys"), 1);

        let (filled, state): (i64, String) = conn.query_row(
            "SELECT filled_qty_raw, state FROM orders WHERE order_id = 'ORD-1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert_eq!((filled, state.as_str()), (4, "PARTIAL"));

        // The rewrite must not have re-pointed the fills foreign key at the
        // scratch table name, and must not have left a violation behind.
        assert!(
            table_sql(conn, "fills").contains("REFERENCES orders (order_id)"),
            "fills must still reference orders"
        );
        let violations: i64 =
            conn.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
                row.get(0)
            })?;
        assert_eq!(violations, 0);
        Ok(())
    })
    .expect("readable");

    db.write_transaction(|tx| {
        tx.execute(
            "UPDATE orders SET state = 'PENDING_CANCEL' WHERE order_id = 'ORD-1'",
            [],
        )?;
        Ok(())
    })
    .expect("PENDING_CANCEL is legal after the migration");

    // Foreign keys are enforced again after the migration turned them off.
    let orphan = db.write_transaction(|tx| {
        tx.execute(
            "INSERT INTO fills (fill_id, order_id, broker_fill_id, account_id, instrument_id,
               side, qty_raw, qty_scale, price_raw, price_scale, fee_raw, fee_scale,
               attribution, occurred_at_ns, ingested_at_ns)
             VALUES ('FILL-X', 'ORD-MISSING', 'BFILL-X', 'KR-CASH', 'KRX:005930', 'BUY', 1, 0,
                     100, 0, 0, 0, 'ORDER_ID', 1, 2)",
            [],
        )?;
        Ok(())
    });
    assert!(
        orphan.is_err(),
        "foreign key enforcement must be restored after the migration"
    );
}

/// The lease row is carried forward, converted, not cleared — which is why the
/// claim that runs straight after the migration still sees a foreign holder.
#[test]
fn the_lease_row_is_carried_forward_in_nanoseconds() {
    let scratch = Scratch::new("lease-seconds");
    write_generation_one(
        scratch.path(),
        RUNTIME_V1,
        &runtime_rows(&["CONSUMED", "RELEASED", "EXPIRED"]),
    );

    let mut conn = Connection::open(scratch.path()).expect("open");
    let report = migrate::migrate(&mut conn, DbKind::Runtime, 1, 3).expect("migrates");
    assert_eq!(report.from, 1);
    assert_eq!(report.to, 3);
    assert_eq!(
        report.steps_applied,
        migrate::RUNTIME_MIGRATIONS[0].steps.len()
    );
    // 1 lease + 2 orders + 3 reservations copied.
    assert_eq!(report.rows_rewritten, 6);

    let (acquired, heartbeat): (i64, i64) = conn
        .query_row(
            "SELECT acquired_at_ns, heartbeat_ns FROM writer_lease WHERE lease_id = 'singleton'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("the lease row survived");
    assert_eq!(acquired, LEASE_SECONDS * 1_000_000_000);
    assert_eq!(heartbeat, LEASE_SECONDS * 1_000_000_000);
}

/// Documented residual: the migration runs **before** the lease is claimed
/// (a generation-1 lease row cannot be read otherwise), so a file held by a live
/// foreign writer is migrated and *then* refused. The refusal is what matters —
/// no second writer is admitted — and the converted heartbeat is what preserves
/// it.
#[test]
fn a_live_foreign_lease_still_blocks_the_open_after_the_migration() {
    let scratch = Scratch::new("foreign-lease");
    write_generation_one(
        scratch.path(),
        RUNTIME_V1,
        &runtime_rows(&["CONSUMED", "RELEASED", "EXPIRED"]),
    );

    let now = now_ns();
    let heartbeat_s = now / 1_000_000_000;
    let foreign_pid = i64::from(std::process::id()) + 1;
    {
        let conn = Connection::open(scratch.path()).expect("open");
        conn.execute(
            "UPDATE writer_lease SET pid = ?1, acquired_at_unix_s = ?2, heartbeat_unix_s = ?2",
            rusqlite::params![foreign_pid, heartbeat_s],
        )
        .expect("forge a live generation-1 lease");
    }

    let blocked = sqlite::open_with_wal_at(
        scratch.path(),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        Durability::Normal,
        now,
        LeasePolicy::DEFAULT,
    );
    assert!(
        matches!(blocked, Err(DomainError::LeaseHeld)),
        "a live foreign lease must refuse the open, got {blocked:?}"
    );
    assert_eq!(
        user_version(scratch.path()),
        sqlite::RUNTIME_SCHEMA_VERSION,
        "the file was migrated first"
    );
}

// ---------------------------------------------------------------------------
// ② failure injection
// ---------------------------------------------------------------------------

/// A step that fails after real steps already rewrote real tables leaves schema,
/// rows and `user_version` exactly at generation 1.
///
/// The plan is the committed 1 → 3 migration followed by a step that cannot
/// execute, so the rollback has genuine DDL and genuine copies to undo — a
/// failure on the first step would prove nothing.
#[test]
fn a_failing_step_rolls_the_whole_generation_back() {
    let scratch = Scratch::new("failure-injection");
    write_generation_one(
        scratch.path(),
        RUNTIME_V1,
        &runtime_rows(&["CONSUMED", "RELEASED", "EXPIRED"]),
    );

    let doomed = Migration {
        from: 3,
        to: 3,
        steps: &["INSERT INTO a_table_that_does_not_exist (x) VALUES (1);"],
    };
    let mut conn = Connection::open(scratch.path()).expect("open");
    let failed = migrate::apply_plan(&mut conn, &[&migrate::RUNTIME_MIGRATIONS[0], &doomed], 1, 3);
    assert!(
        matches!(failed, Err(DomainError::Sqlite(_))),
        "the injected step must fail, got {failed:?}"
    );

    // Version, schema and rows are all still generation 1.
    assert_eq!(user_version(scratch.path()), 1);
    assert_eq!(
        columns(&conn, "writer_lease"),
        vec![
            "lease_id",
            "writer",
            "pid",
            "lease_token",
            "acquired_at_unix_s",
            "heartbeat_unix_s",
        ],
        "the lease rewrite must be undone"
    );
    assert!(
        !table_sql(&conn, "open_orders").contains("PENDING_CANCEL"),
        "the open_orders CHECK must be undone"
    );
    assert!(
        !columns(&conn, "capital_reservations").contains(&"reservation_class".to_owned()),
        "the reservation split must be undone"
    );
    assert_eq!(count(&conn, "open_orders"), 2);
    assert_eq!(count(&conn, "capital_reservations"), 3);
    assert_eq!(count(&conn, "writer_lease"), 1);
    for table in ["open_orders_migrated", "capital_reservations_migrated"] {
        let leftovers: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [table],
                |row| row.get(0),
            )
            .expect("query");
        assert_eq!(leftovers, 0, "{table} must not survive the rollback");
    }

    // And the file still opens as what it is: a generation-1 file, migrated on
    // the next attempt because the failure changed nothing.
    drop(conn);
    let db = sqlite::open_with_wal(
        scratch.path(),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        Durability::Normal,
    )
    .expect("the retry migrates");
    drop(db);
    assert_eq!(user_version(scratch.path()), sqlite::RUNTIME_SCHEMA_VERSION);
}

/// `capital_reservations.state = 'RESERVED'` has no generation-3 meaning, so the
/// whole migration fails and the file is left at generation 1 — it is never
/// translated into a guessed saga state.
#[test]
fn an_undecidable_reservation_state_refuses_the_whole_migration() {
    let scratch = Scratch::new("undecidable");
    write_generation_one(
        scratch.path(),
        RUNTIME_V1,
        &runtime_rows(&["CONSUMED", "RESERVED", "EXPIRED"]),
    );

    let refused = sqlite::open_with_wal(
        scratch.path(),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        Durability::Normal,
    );
    let message = match refused {
        Err(DomainError::Sqlite(message)) => message,
        other => panic!("expected a refused migration, got {other:?}"),
    };
    assert!(
        message.contains("RESERVED"),
        "the refusal must name the value it cannot decide: {message}"
    );

    assert_eq!(user_version(scratch.path()), 1, "nothing moved");
    let conn = Connection::open(scratch.path()).expect("open");
    assert!(!columns(&conn, "capital_reservations").contains(&"reservation_class".to_owned()));
    assert_eq!(count(&conn, "capital_reservations"), 3);
    let states: i64 = conn
        .query_row(
            "SELECT count(*) FROM capital_reservations WHERE state = 'RESERVED'",
            [],
            |row| row.get(0),
        )
        .expect("query");
    assert_eq!(states, 1, "the undecidable row is untouched");
    assert!(
        !table_sql(&conn, "open_orders").contains("PENDING_CANCEL"),
        "a step that ran before the guard must be rolled back too"
    );
}

/// A `state` that is not generation-1 vocabulary at all has no `CASE` branch, so
/// it becomes NULL and fails `NOT NULL`. There is no default branch and no
/// "closest" value.
///
/// The generation-1 `CHECK` makes such a row unwritable through the DDL, so it
/// is planted with `ignore_check_constraints` — the shape of a hand-edited or
/// damaged file, which is exactly the input a migration must not paper over.
#[test]
fn an_unknown_reservation_state_has_no_default_branch() {
    let scratch = Scratch::new("unknown-state");
    write_generation_one(
        scratch.path(),
        RUNTIME_V1,
        &runtime_rows(&["CONSUMED", "RELEASED", "EXPIRED"]),
    );

    let mut conn = Connection::open(scratch.path()).expect("open");
    conn.execute_batch(
        "PRAGMA ignore_check_constraints = ON;
         UPDATE capital_reservations SET state = 'PENDING_MAGIC' WHERE reservation_id = 'R-1';
         PRAGMA ignore_check_constraints = OFF;",
    )
    .expect("plant a value no generation ever defined");

    let refused = migrate::migrate(&mut conn, DbKind::Runtime, 1, 3);
    assert!(
        matches!(refused, Err(DomainError::Sqlite(_))),
        "an unmapped value must fail, got {refused:?}"
    );
    assert_eq!(user_version(scratch.path()), 1);
}

/// While another connection holds the write lock, the migration cannot start —
/// it is `SQLITE_BUSY`, not a second migration running beside the first.
#[test]
fn a_concurrent_write_lock_blocks_the_migration_entirely() {
    let scratch = Scratch::new("busy");
    write_generation_one(
        scratch.path(),
        RUNTIME_V1,
        &runtime_rows(&["CONSUMED", "RELEASED", "EXPIRED"]),
    );

    let blocker = Connection::open(scratch.path()).expect("open");
    blocker
        .execute_batch("BEGIN IMMEDIATE")
        .expect("take the write lock");

    let mut mine = Connection::open(scratch.path()).expect("open");
    let busy = migrate::migrate(&mut mine, DbKind::Runtime, 1, 3);
    assert!(
        matches!(busy, Err(DomainError::Sqlite(_))),
        "a held write lock must fail the migration, got {busy:?}"
    );
    assert_eq!(user_version(scratch.path()), 1, "nothing moved");

    blocker.execute_batch("ROLLBACK").expect("release");
    let report = migrate::migrate(&mut mine, DbKind::Runtime, 1, 3).expect("migrates once free");
    assert_eq!(report.to, 3);
}

// ---------------------------------------------------------------------------
// ③ refusals and idempotence
// ---------------------------------------------------------------------------

/// A file already at the target generation applies no steps and writes nothing.
#[test]
fn a_current_file_applies_no_steps() {
    let scratch = Scratch::new("idempotent");
    write_generation_one(
        scratch.path(),
        RUNTIME_V1,
        &runtime_rows(&["CONSUMED", "RELEASED", "EXPIRED"]),
    );

    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 3).expect("first migration");

    let again = migrate::migrate(&mut conn, DbKind::Runtime, 3, 3).expect("no-op");
    assert_eq!(
        again,
        migrate::MigrationReport {
            from: 3,
            to: 3,
            steps_applied: 0,
            rows_rewritten: 0,
        }
    );
    assert_eq!(user_version(scratch.path()), 3);
}

/// Generation 2 of `runtime.sqlite` was never committed, so there is no file to
/// migrate and no migration for it. The refusal says so instead of reporting a
/// bare number mismatch.
#[test]
fn runtime_generation_two_is_refused_as_unreleased() {
    let mut conn = Connection::open_in_memory().expect("open");
    match migrate::migrate(&mut conn, DbKind::Runtime, 2, 3) {
        Err(DomainError::SchemaMigrationUnavailable {
            found,
            expected,
            reason,
        }) => {
            assert_eq!((found, expected), (2, 3));
            assert!(
                reason.contains("unreleased"),
                "the refusal must say why: {reason}"
            );
        }
        other => panic!("expected SchemaMigrationUnavailable, got {other:?}"),
    }

    // The same refusal through the door production uses, on a real file.
    let scratch = Scratch::new("gen2");
    {
        let file = Connection::open(scratch.path()).expect("open");
        file.execute_batch("PRAGMA user_version = 2")
            .expect("stamp");
    }
    let refused = sqlite::open_with_wal(
        scratch.path(),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        Durability::Normal,
    );
    assert!(
        matches!(
            refused,
            Err(DomainError::SchemaMigrationUnavailable { found: 2, .. })
        ),
        "got {refused:?}"
    );
    assert_eq!(user_version(scratch.path()), 2, "the file is untouched");
}

/// A generation newer than this build is refused in every file. An older build
/// never rewrites a file a newer one wrote.
#[test]
fn a_future_generation_is_refused_untouched() {
    for (kind, writer, ddl, version) in [
        (
            DbKind::Runtime,
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
        ),
        (
            DbKind::Execution,
            WriterId::StockExecd,
            sqlite::EXECUTION_DDL,
            sqlite::EXECUTION_SCHEMA_VERSION,
        ),
        (
            DbKind::Human,
            WriterId::StockSurface,
            sqlite::HUMAN_DDL,
            sqlite::HUMAN_SCHEMA_VERSION,
        ),
    ] {
        let future = version + 1;
        let mut conn = Connection::open_in_memory().expect("open");
        match migrate::migrate(&mut conn, kind, future, version) {
            Err(DomainError::SchemaMigrationUnavailable { reason, .. }) => assert!(
                reason.contains("newer"),
                "{kind} refusal must say the file is newer: {reason}"
            ),
            other => panic!("{kind}: expected SchemaMigrationUnavailable, got {other:?}"),
        }

        let scratch = Scratch::new(&format!("future-{kind}"));
        {
            let file = Connection::open(scratch.path()).expect("open");
            file.execute_batch(&format!("PRAGMA user_version = {future}"))
                .expect("stamp");
        }
        let refused = sqlite::open_with_wal(
            scratch.path(),
            writer,
            ddl,
            version,
            sqlite::durability_for(writer),
        );
        assert!(
            matches!(
                refused,
                Err(DomainError::SchemaMigrationUnavailable { expected, .. }) if expected == version
            ),
            "{kind}: got {refused:?}"
        );
        assert_eq!(user_version(scratch.path()), future, "{kind} is untouched");
    }
}

/// A generation-1 `human.sqlite` is migrated too, and its one step is the lease
/// table: `migrations/human.sql` never changed, but `lease.sql` did, and
/// `LEASE_DDL` is applied to all three files.
///
/// Without this path the file would read `found == target`, skip the migration
/// and fail on `no such column: heartbeat_ns` at the claim — the number, not the
/// file, was the thing that was wrong.
#[test]
fn a_generation_one_human_file_is_migrated_in_place() {
    let scratch = Scratch::new("human-1-to-2");
    write_generation_one(scratch.path(), HUMAN_V1, HUMAN_ROWS);

    // The lease row is converted, not cleared, exactly as for the other two.
    {
        let mut conn = Connection::open(scratch.path()).expect("open");
        let report = migrate::migrate(&mut conn, DbKind::Human, 1, 2).expect("migrates");
        assert_eq!(
            report.steps_applied, 1,
            "the lease table is the whole step list"
        );
        assert_eq!(report.rows_rewritten, 1, "one lease row copied");
        let heartbeat: i64 = conn
            .query_row(
                "SELECT heartbeat_ns FROM writer_lease WHERE lease_id = 'singleton'",
                [],
                |row| row.get(0),
            )
            .expect("the lease row survived");
        assert_eq!(heartbeat, LEASE_SECONDS * 1_000_000_000);
    }
    assert_eq!(user_version(scratch.path()), 2);

    // And the same file opens through the door production uses, rows intact.
    let db = sqlite::open_with_wal(
        scratch.path(),
        WriterId::StockSurface,
        sqlite::HUMAN_DDL,
        sqlite::HUMAN_SCHEMA_VERSION,
        Durability::Normal,
    )
    .expect("a generation-1 human file migrates and opens");
    db.read(|conn| {
        let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        assert_eq!(version, sqlite::HUMAN_SCHEMA_VERSION);
        assert_eq!(count(conn, "human_commands"), 1);
        assert_eq!(count(conn, "human_decision_events"), 1);
        Ok(())
    })
    .expect("readable");
}

/// `human.sqlite` declares the lease, journal and live-approval generations and
/// nothing else: a target it has no path to is refused rather than
/// approximated by the path it does have.
#[test]
fn human_declares_lease_and_journal_generations_and_invents_nothing() {
    assert_eq!(
        migrate::HUMAN_MIGRATIONS
            .iter()
            .map(|m| (m.from, m.to))
            .collect::<Vec<_>>(),
        vec![(1, 2), (2, 3), (3, sqlite::HUMAN_SCHEMA_VERSION)]
    );
    let mut conn = Connection::open_in_memory().expect("open");
    match migrate::migrate(
        &mut conn,
        DbKind::Human,
        1,
        sqlite::HUMAN_SCHEMA_VERSION + 1,
    ) {
        Err(DomainError::SchemaMigrationUnavailable { reason, .. }) => {
            assert!(reason.contains("no migration"), "{reason}");
        }
        other => panic!("expected SchemaMigrationUnavailable, got {other:?}"),
    }
}

/// The declared paths run from generation 1 to the current generation of each
/// file, with runtime skipping the never-released generation 2. A table edited
/// without a fixture to match it fails here first.
#[test]
fn the_declared_paths_match_the_committed_generations() {
    let runtime: Vec<(i64, i64)> = migrate::RUNTIME_MIGRATIONS
        .iter()
        .map(|m| (m.from, m.to))
        .collect();
    assert_eq!(
        runtime,
        vec![
            (1, 3),
            (3, 4),
            (4, 5),
            (5, 6),
            (6, 7),
            (7, 8),
            (8, 9),
            (9, 10),
            (10, 11),
            (11, 12),
            (12, 13),
            (13, 14),
            (14, 15),
            (15, 16),
            (16, 17),
            (17, 18),
            (18, 19),
            (19, 20),
            (20, 21),
            (21, 22),
            (22, 23),
            (23, 24),
            (24, 25),
            (25, 26),
            (26, 27),
            (27, 28),
            (28, 29),
            (29, 30),
            (30, 31),
            (31, sqlite::RUNTIME_SCHEMA_VERSION)
        ]
    );

    let execution: Vec<(i64, i64)> = migrate::EXECUTION_MIGRATIONS
        .iter()
        .map(|m| (m.from, m.to))
        .collect();
    assert_eq!(
        execution,
        vec![
            (1, 2),
            (2, 3),
            (3, 4),
            (4, 5),
            (5, 6),
            (6, 7),
            (7, 8),
            (8, 9),
            (9, sqlite::EXECUTION_SCHEMA_VERSION)
        ]
    );

    let human: Vec<(i64, i64)> = migrate::HUMAN_MIGRATIONS
        .iter()
        .map(|m| (m.from, m.to))
        .collect();
    assert_eq!(
        human,
        vec![(1, 2), (2, 3), (3, sqlite::HUMAN_SCHEMA_VERSION)]
    );

    // The fixtures are the generation-1 files, not the current DDL renamed: the
    // lease columns are the ones this migration exists to convert.
    assert!(LEASE_V1.contains("heartbeat_unix_s"));
    assert!(!RUNTIME_V1.contains("PENDING_CANCEL"));
    assert!(!RUNTIME_V1.contains("reservation_class"));
    assert!(!EXECUTION_V1.contains("PENDING_CANCEL"));
    // human.sql itself never changed; its generation moved with lease.sql alone.
    assert!(HUMAN_V1.contains("human_decision_events"));
    assert!(!HUMAN_V1.contains("heartbeat"));

    // And every writer maps to exactly one file.
    assert_eq!(DbKind::for_writer(WriterId::StockRuntime), DbKind::Runtime);
    assert_eq!(DbKind::for_writer(WriterId::StockExecd), DbKind::Execution);
    assert_eq!(DbKind::for_writer(WriterId::StockSurface), DbKind::Human);
}

#[test]
fn ipc_migrations_commit_tables_and_version_together_preserving_domain_rows() {
    for (kind, old, latest, ddl, rows, domain_table) in [
        (
            DbKind::Runtime,
            3,
            4,
            RUNTIME_V1,
            runtime_rows(&["CONSUMED"]),
            "open_orders",
        ),
        (
            DbKind::Execution,
            2,
            3,
            EXECUTION_V1,
            EXECUTION_ROWS.into(),
            "orders",
        ),
    ] {
        let scratch = Scratch::new(kind.code());
        write_generation_one(scratch.path(), ddl, &rows);
        let mut conn = Connection::open(scratch.path()).unwrap();
        migrate::migrate(&mut conn, kind, 1, old).unwrap();
        let before_schema = table_sql(&conn, domain_table);
        let before_rows = count(&conn, domain_table);
        let idem: String = conn
            .query_row("SELECT request_hash FROM idempotency_keys", [], |r| {
                r.get(0)
            })
            .unwrap();
        let step = kind
            .migrations()
            .iter()
            .find(|step| step.from == old)
            .unwrap();

        // Failure AFTER the real IPC DDL must remove both new tables, keeping
        // the old generation and domain records exactly as they were.
        let fail = Migration {
            from: latest,
            to: latest,
            steps: &["INSERT INTO missing_ipc_migration_table VALUES (1)"],
        };
        assert!(migrate::apply_plan(&mut conn, &[step, &fail], old, latest).is_err());
        assert_eq!(user_version(scratch.path()), old);
        assert_eq!(conn.query_row("SELECT count(*) FROM sqlite_master WHERE name IN ('ipc_session_state', 'ipc_outbox')", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(count(&conn, domain_table), before_rows);
        assert_eq!(table_sql(&conn, domain_table), before_schema);

        let report = migrate::migrate(&mut conn, kind, old, latest).unwrap();
        assert_eq!(
            (
                report.from,
                report.to,
                report.steps_applied,
                report.rows_rewritten
            ),
            (old, latest, 1, 0)
        );
        assert_eq!(user_version(scratch.path()), latest);
        assert_eq!(count(&conn, "ipc_session_state"), 0);
        assert_eq!(count(&conn, "ipc_outbox"), 0);
        assert_eq!(count(&conn, domain_table), before_rows);
        assert_eq!(table_sql(&conn, domain_table), before_schema);
        assert_eq!(
            conn.query_row("SELECT request_hash FROM idempotency_keys", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            idem
        );
        if kind == DbKind::Execution {
            assert_eq!(count(&conn, "fills"), 1);
        } else {
            assert_eq!(count(&conn, "pending_buys"), 1);
            assert_eq!(count(&conn, "capital_reservations"), 1);
        }
        assert_eq!(
            migrate::migrate(&mut conn, kind, latest, latest)
                .unwrap()
                .steps_applied,
            0
        );
    }
}

/// Generation 7 → 8 adds the research evidence tables and nothing else: every
/// row of every older table is still there, the new tables are empty rather
/// than pre-seeded, and a failure after the real DDL leaves the file at
/// generation 7 with no half-created registry.
///
/// Empty is the point. `stock_runtime::lake_pins::produce_lake_pins` refuses an
/// empty registry, so a freshly migrated file pins nothing and GC skips — a
/// migration that invented a trial row would instead permit collecting data
/// nobody can account for.
///
/// It also pins the rule that a step produces the generation it names: a file
/// that has just reached generation 8 carries none of the generation-9 tables.
#[test]
fn runtime_generation_7_to_8_carries_every_row() {
    let scratch = Scratch::new("runtime-7-to-8");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 7).expect("reach generation 7");

    let before: Vec<(String, i64, String)> = [
        "open_positions",
        "open_orders",
        "capital_reservations",
        "pending_buys",
        "idempotency_keys",
        "kill_switch",
    ]
    .into_iter()
    .map(|table| {
        (
            table.to_owned(),
            count(&conn, table),
            table_sql(&conn, table),
        )
    })
    .collect();
    assert!(before.iter().all(|(_, rows, _)| *rows > 0));

    let step = DbKind::Runtime
        .migrations()
        .iter()
        .find(|migration| migration.from == 7)
        .expect("the 7 -> 8 step is declared");
    let fail = Migration {
        from: 8,
        to: 8,
        steps: &["INSERT INTO missing_research_migration_table VALUES (1)"],
    };
    assert!(migrate::apply_plan(&mut conn, &[step, &fail], 7, 8).is_err());
    assert_eq!(user_version(scratch.path()), 7);
    let planted: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master
              WHERE name IN ('trial_registry', 'trial_lake_pin', 'repro_capsules')",
            [],
            |row| row.get(0),
        )
        .expect("query");
    assert_eq!(
        planted, 0,
        "a rolled-back migration leaves no tables behind"
    );

    let report = migrate::migrate(&mut conn, DbKind::Runtime, 7, 8).expect("generation 7 migrates");
    assert_eq!(
        (
            report.from,
            report.to,
            report.steps_applied,
            report.rows_rewritten
        ),
        (7, 8, 1, 0)
    );
    assert_eq!(user_version(scratch.path()), 8);
    for (table, rows, sql) in &before {
        assert_eq!(count(&conn, table), *rows, "{table} lost rows");
        assert_eq!(&table_sql(&conn, table), sql, "{table} was rewritten");
    }
    for table in ["trial_registry", "trial_lake_pin", "repro_capsules"] {
        assert_eq!(count(&conn, table), 0, "{table} must start empty");
    }
    assert_eq!(
        lifecycle_objects(&conn),
        0,
        "the 7 -> 8 step must produce generation 8, not generation 9"
    );
    assert_eq!(
        migrate::migrate(&mut conn, DbKind::Runtime, 8, 8)
            .expect("a generation-8 file asked for generation 8")
            .steps_applied,
        0
    );

    // And the migrated file opens as the writer's own — one step further, to
    // the current generation — DDL and lease included.
    drop(conn);
    let db = sqlite::open_with_wal(
        scratch.path(),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        Durability::Normal,
    )
    .expect("the migrated file opens");
    drop(db);
}

/// Research evidence a generation-8 file holds: one registered trial, the lake
/// generation it declared, and its shadow capsule — written with the research
/// triggers live, so these are rows such a file can actually contain.
fn generation_eight_research() -> String {
    let trial = "a".repeat(64);
    let execution = "b".repeat(64);
    let tape = "c".repeat(64);
    let terminal = "d".repeat(64);
    format!(
        "INSERT INTO trial_registry (trial_spec_hash, execution_spec_hash, trial_id, holdout_id,
           label_generator_version, label_price_basis, recorded_at_ns, spec_json)
         VALUES ('{trial}', '{execution}', 'trial-1', NULL, 'label.v1', 'ADJUSTED', 100,
                 '{{\"trial_id\":\"trial-1\",\"holdout_id\":null,\
                    \"label_generator_version\":\"label.v1\",\"label_price_basis\":\"ADJUSTED\",\
                    \"data_generations\":[\"gen-1\"]}}');
         INSERT INTO trial_lake_pin (trial_spec_hash, generation_id, dataset, partition_key,
           generation)
         VALUES ('{trial}', 'gen-1', 'bars', 'market=KR/tf=D1/period=2026-09', 1);
         INSERT INTO repro_capsules (trial_spec_hash, replay_mode, release_bundle_id,
           input_snapshot, decision_tape_hash, terminal_accounting_hash, recorded_at_ns,
           capsule_json)
         VALUES ('{trial}', 'SHADOW_REPLAY', 'release-1', 'FIXED', '{tape}', '{terminal}', 100,
                 '{{\"trial_spec_hash\":\"{trial}\",\"replay_mode\":\"SHADOW_REPLAY\",\
                    \"release_bundle_id\":\"release-1\",\"input_snapshot\":\"FIXED\",\
                    \"decision_tape_hash\":\"{tape}\",\"terminal_accounting_hash\":\"{terminal}\",\
                    \"dataset_generation_ids\":[\"gen-1\"]}}');"
    )
}

/// Generation 8 → 9 adds the Shadow runner's lifecycle tables and nothing else:
/// every row of every older table — the generation-8 research evidence
/// included — is still there, and a failure after the real DDL leaves the file
/// at generation 8 with no table, index or trigger of the new schema behind.
///
/// Empty is the point once more. The new tables start with no candidate, no
/// tape and no position, and `engine_sequence` with no row — "nothing issued
/// yet". A migration that seeded a high-water mark would be guessing how many
/// sequence numbers a run it never saw had used.
#[test]
fn runtime_generation_8_to_9_carries_every_row() {
    let scratch = Scratch::new("runtime-8-to-9");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 8).expect("reach generation 8");
    conn.execute_batch(&generation_eight_research())
        .expect("seed the generation-8 research evidence");
    assert_eq!(lifecycle_objects(&conn), 0);

    let before: Vec<(String, i64, String)> = [
        "open_positions",
        "open_orders",
        "capital_reservations",
        "pending_buys",
        "idempotency_keys",
        "kill_switch",
        "trial_registry",
        "trial_lake_pin",
        "repro_capsules",
    ]
    .into_iter()
    .map(|table| {
        (
            table.to_owned(),
            count(&conn, table),
            table_sql(&conn, table),
        )
    })
    .collect();
    assert!(before.iter().all(|(_, rows, _)| *rows > 0));

    let step = DbKind::Runtime
        .migrations()
        .iter()
        .find(|migration| migration.from == 8)
        .expect("the 8 -> 9 step is declared");
    assert_eq!(step.to, 9);
    let fail = Migration {
        from: 9,
        to: 9,
        steps: &["INSERT INTO missing_lifecycle_migration_table VALUES (1)"],
    };
    assert!(migrate::apply_plan(&mut conn, &[step, &fail], 8, 9).is_err());
    assert_eq!(user_version(scratch.path()), 8);
    assert_eq!(
        lifecycle_objects(&conn),
        0,
        "a rolled-back migration leaves no table, index or trigger behind"
    );

    let report = migrate::migrate(&mut conn, DbKind::Runtime, 8, 9).expect("generation 8 migrates");
    assert_eq!(
        (
            report.from,
            report.to,
            report.steps_applied,
            report.rows_rewritten
        ),
        (8, 9, 1, 0)
    );
    assert_eq!(user_version(scratch.path()), 9);
    for (table, rows, sql) in &before {
        assert_eq!(count(&conn, table), *rows, "{table} lost rows");
        assert_eq!(&table_sql(&conn, table), sql, "{table} was rewritten");
    }
    for table in LIFECYCLE_TABLES {
        assert_eq!(count(&conn, table), 0, "{table} must start empty");
    }
    // What generation 9's DDL declared is what was installed — every table and trigger (the
    // frozen copy: generation 25 moved one trigger out of the live file).
    let generation_9 = include_str!("../migrations/frozen/lifecycle_9.sql");
    assert_eq!(
        usize::try_from(lifecycle_objects_of(&conn, Some("table"))).expect("count"),
        generation_9.matches("CREATE TABLE").count()
    );
    assert_eq!(
        usize::try_from(lifecycle_objects_of(&conn, Some("trigger"))).expect("count"),
        generation_9.matches("CREATE TRIGGER").count()
    );
    assert_eq!(
        migrate::migrate(&mut conn, DbKind::Runtime, 9, 9)
            .expect("a generation-9 file asked for generation 9")
            .steps_applied,
        0
    );

    // The migrated file opens as the writer's own, and opens again: the DDL
    // every open applies adds nothing to a file that already has it. Opening at
    // the current generation migrates it on: generation 29 drops the journal, the
    // tapes, the no-trade rows and the research evidence (FIX-1025 B7) and keeps
    // the five lifecycle tables a restart reads.
    drop(conn);
    for _ in 0..2 {
        let db = sqlite::open_with_wal(
            scratch.path(),
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            Durability::Normal,
        )
        .expect("the migrated file opens");
        db.read(|conn| {
            assert_eq!(lifecycle_objects_of(conn, Some("table")), 5);
            assert!(absent(conn, "runner_journal") && absent(conn, "trial_registry"));
            Ok(())
        })
        .expect("readable");
        drop(db);
    }
    assert_eq!(user_version(scratch.path()), sqlite::RUNTIME_SCHEMA_VERSION);
}

/// Generation 9 → 10 adds the runner's display valuation and the heartbeat's
/// `phase`, and nothing else: every row of every older table survives, the two
/// new tables start empty, the one planted heartbeat row reads `UNKNOWN` (it was
/// written before the column existed, so its phase is not a fact), and a
/// failure after the real steps leaves the file at generation 9 with neither
/// table nor column behind.
#[test]
fn runtime_generation_9_to_10_carries_every_row() {
    let scratch = Scratch::new("runtime-9-to-10");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 9).expect("reach generation 9");
    let valuation_tables = |conn: &Connection| -> i64 {
        conn.query_row(
            "SELECT count(*) FROM sqlite_master
              WHERE tbl_name IN ('runtime_mark', 'runtime_valuation')",
            [],
            |row| row.get(0),
        )
        .expect("count")
    };
    assert_eq!(valuation_tables(&conn), 0);
    assert!(!columns(&conn, "runtime_heartbeat").contains(&"phase".to_owned()));
    let before: Vec<(String, i64)> = [
        "open_positions",
        "capital_reservations",
        "runtime_heartbeat",
        "kill_switch",
    ]
    .into_iter()
    .map(|table| (table.to_owned(), count(&conn, table)))
    .collect();

    let step = DbKind::Runtime
        .migrations()
        .iter()
        .find(|migration| migration.from == 9)
        .expect("the 9 -> 10 step is declared");
    assert_eq!(step.to, 10);
    let fail = Migration {
        from: 10,
        to: 10,
        steps: &["INSERT INTO missing_valuation_migration_table VALUES (1)"],
    };
    assert!(migrate::apply_plan(&mut conn, &[step, &fail], 9, 10).is_err());
    assert_eq!(user_version(scratch.path()), 9);
    assert_eq!(
        valuation_tables(&conn),
        0,
        "a rolled-back step leaves no table"
    );
    assert!(!columns(&conn, "runtime_heartbeat").contains(&"phase".to_owned()));

    let report =
        migrate::migrate(&mut conn, DbKind::Runtime, 9, 10).expect("generation 9 migrates");
    assert_eq!((report.from, report.to, report.steps_applied), (9, 10, 2));
    assert_eq!(user_version(scratch.path()), 10);
    for (table, rows) in &before {
        assert_eq!(count(&conn, table), *rows, "{table} lost rows");
    }
    assert_eq!(count(&conn, "runtime_mark"), 0);
    assert_eq!(count(&conn, "runtime_valuation"), 0);
    let phase: String = conn
        .query_row("SELECT phase FROM runtime_heartbeat", [], |row| row.get(0))
        .expect("the carried heartbeat row");
    assert_eq!(phase, "UNKNOWN");
    // The column's vocabulary is enforced on the migrated table too.
    assert!(
        conn.execute("UPDATE runtime_heartbeat SET phase = 'RUNNING'", [])
            .is_err()
    );
    conn.execute("UPDATE runtime_heartbeat SET phase = 'READY'", [])
        .expect("a lifecycle state is a phase");

    // The migrated file opens as the writer's own; the DDL every open applies
    // adds nothing to it.
    drop(conn);
    let db = sqlite::open_with_wal(
        scratch.path(),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        Durability::Normal,
    )
    .expect("the migrated file opens");
    db.read(|conn| {
        assert!(
            absent(conn, "runtime_mark"),
            "generation 29 drops the display valuation"
        );
        Ok(())
    })
    .expect("readable");
}

/// Generation 15 → 16 lets the runtime heartbeat say `PAPER`
/// (`plan/LIVE.md` LIVE-13 U4):
///
/// * generation 15 itself refuses `PAPER` — the migration is what moves that;
/// * the table is rebuilt and its row comes across unchanged, every column;
/// * a failure after the rebuild leaves generation 15 exactly as it was;
/// * the migrated table and a freshly created generation-16 one carry the
///   same vocabulary: `PAPER` accepted, an unknown mode and an unknown phase
///   still refused.
#[test]
fn runtime_generation_15_to_16_lets_the_heartbeat_say_paper_and_carries_its_row() {
    let scratch = Scratch::new("runtime-15-to-16");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 15).expect("reach generation 15");
    conn.execute("UPDATE runtime_heartbeat SET phase = 'READY'", [])
        .expect("a lifecycle state is a phase");
    assert!(
        conn.execute("UPDATE runtime_heartbeat SET execution_mode = 'PAPER'", [])
            .is_err(),
        "generation 15 must not already admit PAPER"
    );
    let before = dump(&conn, "runtime_heartbeat");
    let before_sql = table_sql(&conn, "runtime_heartbeat");
    assert_eq!(before.len(), 1);

    let step = DbKind::Runtime
        .migrations()
        .iter()
        .find(|migration| migration.from == 15)
        .expect("the 15 -> 16 step is declared");
    assert_eq!(step.to, 16);
    let fail = Migration {
        from: 16,
        to: 16,
        steps: &["INSERT INTO missing_heartbeat_migration_table VALUES (1)"],
    };
    assert!(migrate::apply_plan(&mut conn, &[step, &fail], 15, 16).is_err());
    assert_eq!(user_version(scratch.path()), 15);
    assert_eq!(dump(&conn, "runtime_heartbeat"), before);
    assert_eq!(
        table_sql(&conn, "runtime_heartbeat"),
        before_sql,
        "a rolled-back rebuild leaves the old table"
    );

    let report =
        migrate::migrate(&mut conn, DbKind::Runtime, 15, 16).expect("generation 15 migrates");
    assert_eq!((report.from, report.to, report.steps_applied), (15, 16, 1));
    assert_eq!(user_version(scratch.path()), 16);
    assert_eq!(
        dump(&conn, "runtime_heartbeat"),
        before,
        "the row is carried"
    );

    let fresh = Scratch::new("runtime-16-fresh");
    let fresh_conn = Connection::open(fresh.path()).expect("open");
    fresh_conn
        .execute_batch(sqlite::RUNTIME_DDL)
        .expect("generation 16 DDL");
    for conn in [&conn, &fresh_conn] {
        conn.execute(
            "INSERT INTO runtime_heartbeat (writer, pid, sequence, execution_mode, sent_at_ns) \
             VALUES ('PAPER_PROBE', 1, 1, 'PAPER', 0)",
            [],
        )
        .expect("PAPER is a mode");
        assert!(
            conn.execute(
                "INSERT INTO runtime_heartbeat (writer, pid, sequence, execution_mode, sent_at_ns) \
                 VALUES ('BAD_MODE', 1, 1, 'LIVE', 0)",
                [],
            )
            .is_err(),
            "an unknown mode is still refused"
        );
        assert!(
            conn.execute(
                "UPDATE runtime_heartbeat SET phase = 'RUNNING' WHERE writer = 'PAPER_PROBE'",
                []
            )
            .is_err(),
            "the phase vocabulary is kept"
        );
    }
    assert_eq!(
        columns(&conn, "runtime_heartbeat"),
        columns(&fresh_conn, "runtime_heartbeat")
    );
}

/// Generation 25 → 26 (§9-3, lead 6e 10-14, 10-15): `human_handoff_resolutions` admits ISSUED
/// and REFUSED — the runner issued or refused a person's order — and APPLIED — it applied a
/// stop raise — each with its registered code, beside FILL, RECONCILE and EXPIRY, whose code
/// may stay absent. Every resolution comes across unchanged with no code, the table stays
/// append-only, its columns are a fresh file's, and `human_handoff_waits` and the judgment
/// layer's `judge_view` (design §14-2) are there as a fresh file has them, empty.
#[test]
fn runtime_generation_25_to_26_admits_issued_and_refused_resolutions() {
    let scratch = Scratch::new("runtime-25-to-26");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 25).expect("reach generation 25");
    let handoff = |conn: &Connection, id: &str| {
        conn.execute(
            "INSERT INTO human_runtime_receipts VALUES (?1, 'KR', '{}', '{}')",
            [id],
        )
        .expect("a receipt");
        conn.execute(
            "INSERT INTO human_execution_handoffs (command_id, account_id, handoff_json) \
             VALUES (?1, 'KR', '{}')",
            [id],
        )
        .expect("a handoff");
    };
    handoff(&conn, "cmd-expired");
    conn.execute(
        "INSERT INTO human_handoff_resolutions \
         (command_id, account_id, position_id, resolution, cause, resolved_at_ns) \
         VALUES ('cmd-expired', 'KR', 'KR:lot', 'EXPIRY', 'cmd-expired', 5)",
        [],
    )
    .expect("a generation-25 resolution");
    handoff(&conn, "cmd-issued");
    let issued = "INSERT INTO human_handoff_resolutions \
         (command_id, account_id, position_id, resolution, cause, resolved_at_ns, code) \
         VALUES ('cmd-issued', 'KR', 'KR:lot#KR', 'ISSUED', 'buy:cmd-issued', 6, \
                 'HUMAN_ORDER_ISSUED')";
    assert!(
        conn.execute(issued, []).is_err(),
        "generation 25 has neither ISSUED nor a code"
    );

    let judge_view_tables = |conn: &Connection| -> i64 {
        conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'judge_view'",
            [],
            |row| row.get(0),
        )
        .expect("master")
    };
    assert_eq!(
        judge_view_tables(&conn),
        0,
        "generation 25 has no judge_view"
    );

    let report =
        migrate::migrate(&mut conn, DbKind::Runtime, 25, 26).expect("generation 25 migrates");
    assert_eq!((report.from, report.to, report.steps_applied), (25, 26, 3));
    assert_eq!(user_version(scratch.path()), 26);
    assert_eq!(judge_view_tables(&conn), 1);
    assert_eq!(
        count(&conn, "judge_view"),
        0,
        "no row is invented at migration"
    );
    let carried: (String, String, Option<String>) = conn
        .query_row(
            "SELECT resolution, cause, code FROM human_handoff_resolutions \
              WHERE command_id = 'cmd-expired'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("the resolution is carried");
    assert_eq!(
        carried,
        ("EXPIRY".to_owned(), "cmd-expired".to_owned(), None)
    );
    conn.execute(issued, [])
        .expect("ISSUED with its code is a resolution");
    handoff(&conn, "cmd-refused");
    assert!(
        conn.execute(
            "INSERT INTO human_handoff_resolutions \
             (command_id, account_id, position_id, resolution, cause, resolved_at_ns) \
             VALUES ('cmd-refused', 'KR', 'KR:lot#KR', 'REFUSED', 'KILL_ENGAGED', 7)",
            [],
        )
        .is_err(),
        "a REFUSED resolution names its code"
    );
    handoff(&conn, "cmd-applied");
    assert!(
        conn.execute(
            "INSERT INTO human_handoff_resolutions \
             (command_id, account_id, position_id, resolution, cause, resolved_at_ns) \
             VALUES ('cmd-applied', 'KR', 'KR:lot#KR', 'APPLIED', '1400->1460', 8)",
            [],
        )
        .is_err(),
        "an APPLIED resolution names its code"
    );
    conn.execute(
        "INSERT INTO human_handoff_resolutions \
         (command_id, account_id, position_id, resolution, cause, resolved_at_ns, code) \
         VALUES ('cmd-applied', 'KR', 'KR:lot#KR', 'APPLIED', '1400->1460', 8, \
                 'HUMAN_STOP_RAISED')",
        [],
    )
    .expect("APPLIED with its code is a resolution");
    let applied: (String, Option<String>) = conn
        .query_row(
            "SELECT resolution, code FROM human_handoff_resolutions \
              WHERE command_id = 'cmd-applied'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("read back");
    assert_eq!(
        applied,
        ("APPLIED".to_owned(), Some("HUMAN_STOP_RAISED".to_owned()))
    );
    assert!(
        conn.execute(
            "INSERT INTO human_handoff_resolutions \
             (command_id, account_id, position_id, resolution, cause, resolved_at_ns, code) \
             VALUES ('cmd-refused', 'KR', 'KR:lot#KR', 'CANCELLED', 'x', 7, 'X')",
            [],
        )
        .is_err(),
        "an unknown resolution is still refused"
    );
    assert!(
        conn.execute(
            "UPDATE human_handoff_resolutions SET code = 'X' WHERE command_id = 'cmd-expired'",
            []
        )
        .is_err(),
        "the table stays append-only"
    );
    assert!(
        conn.execute("DELETE FROM human_handoff_resolutions", [])
            .is_err()
    );

    let fresh = Scratch::new("runtime-26-fresh");
    let fresh_conn = Connection::open(fresh.path()).expect("open");
    fresh_conn
        .execute_batch(sqlite::RUNTIME_DDL)
        .expect("the current DDL");
    assert_eq!(
        columns(&conn, "human_handoff_resolutions"),
        columns(&fresh_conn, "human_handoff_resolutions")
    );
    assert_eq!(
        columns(&conn, "human_handoff_waits"),
        columns(&fresh_conn, "human_handoff_waits")
    );
    assert_eq!(
        columns(&conn, "judge_view"),
        columns(&fresh_conn, "judge_view")
    );
    assert_eq!(
        table_sql(&conn, "judge_view"),
        table_sql(&fresh_conn, "judge_view")
    );
    // Its two indexes too: the account's and the desk's per-instrument read (84, G13).
    let indexes = |conn: &Connection| -> Vec<String> {
        conn.prepare(
            "SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = 'judge_view' \
             AND sql IS NOT NULL ORDER BY name",
        )
        .expect("master")
        .query_map([], |row| row.get(0))
        .expect("indexes")
        .collect::<rusqlite::Result<_>>()
        .expect("names")
    };
    assert_eq!(
        indexes(&conn),
        ["ix_judge_view_account", "ix_judge_view_instrument"]
    );
    assert_eq!(indexes(&conn), indexes(&fresh_conn));
}

/// A lot's `judge_view` rows (generation 26, judgment-layer design §14-2): the CHECKs hold the
/// row to its contract — one row per (entity, machine), the five `last_*` columns all present or
/// all absent, objects and arrays where the desk parses them, a machine spelt as a table id, a
/// table hash of 64 lower-case hex digits — and a row is replaced, not appended: no trigger
/// refuses the tick's delete and insert.
#[test]
fn the_judge_view_admits_only_rows_of_its_contract() {
    let fresh = Scratch::new("runtime-judge-view");
    let conn = Connection::open(fresh.path()).expect("open");
    conn.execute_batch(sqlite::RUNTIME_DDL)
        .expect("the current DDL");
    let hash = "0123456789abcdef".repeat(4);
    let insert =
        |machine: &str,
         args: &str,
         last: Option<(&str, &str, &str, &str, i64)>,
         waiting: &str,
         table_hash: &str| {
            let (row, owner, code, truth, at) = match last {
                Some((row, owner, code, truth, at)) => {
                    (Some(row), Some(owner), Some(code), Some(truth), Some(at))
                }
                None => (None, None, None, None, None),
            };
            conn.execute(
            "INSERT INTO judge_view (entity_kind, entity_id, account_id, instrument_id, machine, \
             state, state_args_json, memory_json, last_row, last_owner, last_code, \
             last_truth_json, last_at_ns, waiting_json, table_hash, decided_at_ns) \
             VALUES ('LOT', 'KR-SHADOW-1:lot-1', 'KR-SHADOW-1', 'KR:005930', ?1, 'Live', ?2, \
                     '{}', ?3, ?4, ?5, ?6, ?7, ?8, ?9, 10)",
            rusqlite::params![machine, args, row, owner, code, truth, at, waiting, table_hash],
        )
        };
    insert("pm", "{}", None, "[]", &hash).expect("a row with no last decision");
    assert!(
        insert("pm", "{}", None, "[]", &hash).is_err(),
        "one row per (entity, machine)"
    );
    insert(
        "zone.resist",
        "{\"watch\":{}}",
        Some(("zr2", "zone", "PM_ZONE_WATCH", "{\"atoms\":[]}", 9)),
        "[{\"row\":\"zr3\",\"blocking\":[]}]",
        &hash,
    )
    .expect("a row with its last decision and what it waits for");
    for (label, result) in [
        (
            "a machine is a table id",
            insert("Zone Resist", "{}", None, "[]", &hash),
        ),
        (
            "the state's arguments are an object",
            insert("exit", "[]", None, "[]", &hash),
        ),
        (
            "what it waits for is an array",
            insert("exit", "{}", None, "{}", &hash),
        ),
        (
            "a table hash is 64 lower-case hex digits",
            insert("exit", "{}", None, "[]", &hash.to_uppercase()),
        ),
        (
            "a table hash is 64 digits",
            insert("exit", "{}", None, "[]", "abc"),
        ),
    ] {
        assert!(result.is_err(), "{label}");
    }
    assert!(
        conn.execute(
            "INSERT INTO judge_view (entity_kind, entity_id, account_id, instrument_id, machine, \
             state, state_args_json, memory_json, last_row, waiting_json, table_hash, \
             decided_at_ns) VALUES ('LOT', 'KR-SHADOW-1:lot-1', 'KR-SHADOW-1', 'KR:005930', \
             'exit', 'Holding', '{}', '{}', 'x3', '[]', ?1, 10)",
            [&hash],
        )
        .is_err(),
        "the last decision's columns come together"
    );
    assert!(
        conn.execute(
            "INSERT INTO judge_view (entity_kind, entity_id, account_id, instrument_id, machine, \
             state, state_args_json, memory_json, waiting_json, table_hash, decided_at_ns) \
             VALUES ('SUBJECT', 'x', 'KR-SHADOW-1', 'KR:005930', 'exit', 'Holding', '{}', '{}', \
             '[]', ?1, 10)",
            [&hash],
        )
        .is_err(),
        "an entity is a lot, a candidate or an entry request"
    );
    let replaced = conn
        .execute(
            "DELETE FROM judge_view WHERE entity_kind = 'LOT' AND entity_id = 'KR-SHADOW-1:lot-1'",
            [],
        )
        .expect("a tick replaces the entity's rows");
    assert_eq!(replaced, 2);
}

/// Generation 25 → 27 in one migration — the install's path for a live file at 25: the
/// 25 → 26 step (`human_handoff_resolutions` rebuilt with its code, `human_handoff_waits`, the
/// judgment layer's `judge_view`) and the 26 → 27 step (both IPC tables rebuilt for the live link)
/// in one transaction. Trigger review: the 25 → 26 step drops
/// `candidate_supersession_names_the_successor_package` before its rename and leaves it to the
/// open, and `judge_view` brings no trigger, so the 26 → 27 renames re-parse no trigger naming a
/// table the file lacks. Every resolution, session and frame comes across, `judge_view` is a fresh
/// file's and empty, and the foreign keys are whole.
#[test]
fn runtime_generation_25_to_27_in_one_migration_carries_every_row_and_adds_the_judge_view() {
    let scratch = Scratch::new("runtime-25-to-27");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 25).expect("reach generation 25");
    conn.execute(
        "INSERT INTO human_runtime_receipts VALUES ('cmd-a', 'KR', '{}', '{}')",
        [],
    )
    .expect("a receipt");
    conn.execute(
        "INSERT INTO human_execution_handoffs (command_id, account_id, handoff_json) \
         VALUES ('cmd-a', 'KR', '{}')",
        [],
    )
    .expect("a handoff");
    conn.execute(
        "INSERT INTO human_handoff_resolutions \
         (command_id, account_id, position_id, resolution, cause, resolved_at_ns) \
         VALUES ('cmd-a', 'KR', 'KR:lot', 'FILL', 'fill-1', 5)",
        [],
    )
    .expect("a generation-25 resolution");
    conn.execute_batch(
        "INSERT INTO ipc_session_state VALUES ('EXECUTION', 'session-a', \
           X'0000000000000001', X'0000000000000000', X'0000000000000001', \
           X'0000000000000000', 7);",
    )
    .expect("a session");
    let frame = stock_ipc::encode(
        &stock_ipc::Frame::new(stock_ipc::Channel::Execution, 1, b"{}").expect("frame"),
    );
    conn.execute(
        "INSERT INTO ipc_outbox VALUES ('EXECUTION', 'session-a', ?1, ?2, 7, NULL)",
        rusqlite::params![1_u64.to_be_bytes().to_vec(), frame],
    )
    .expect("a frame");
    let sessions = dump(&conn, "ipc_session_state");
    let outbox = dump(&conn, "ipc_outbox");

    let report =
        migrate::migrate(&mut conn, DbKind::Runtime, 25, 27).expect("generation 25 migrates");
    assert_eq!((report.from, report.to, report.steps_applied), (25, 27, 6));
    assert_eq!(user_version(scratch.path()), 27);
    let carried: (String, String, Option<String>) = conn
        .query_row(
            "SELECT resolution, cause, code FROM human_handoff_resolutions \
              WHERE command_id = 'cmd-a'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("the resolution is carried");
    assert_eq!(carried, ("FILL".to_owned(), "fill-1".to_owned(), None));
    assert_eq!(dump(&conn, "ipc_session_state"), sessions);
    assert_eq!(dump(&conn, "ipc_outbox"), outbox);
    assert_eq!(count(&conn, "human_handoff_waits"), 0);
    assert_eq!(count(&conn, "judge_view"), 0);
    let violation = {
        let mut stmt = conn.prepare("PRAGMA foreign_key_check").expect("check");
        let mut rows = stmt.query([]).expect("rows");
        rows.next().expect("row").is_some()
    };
    assert!(!violation, "the foreign keys are whole");
    // No trigger of the file names judge_view, and the dropped successor-package trigger is the
    // open's to create again (`candidate_supersession.sql`).
    let triggers_on_judge_view: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'trigger' AND tbl_name = 'judge_view'",
            [],
            |row| row.get(0),
        )
        .expect("master");
    assert_eq!(triggers_on_judge_view, 0);

    let fresh = Scratch::new("runtime-27-fresh");
    let fresh_conn = Connection::open(fresh.path()).expect("open");
    fresh_conn
        .execute_batch(sqlite::RUNTIME_DDL)
        .expect("the current DDL");
    for table in [
        "human_handoff_resolutions",
        "human_handoff_waits",
        "judge_view",
        "ipc_session_state",
        "ipc_outbox",
    ] {
        assert_eq!(
            columns(&conn, table),
            columns(&fresh_conn, table),
            "{table}"
        );
    }
    // The open's DDL runs on the migrated file as it does on every open.
    conn.execute_batch(sqlite::RUNTIME_DDL)
        .expect("the current DDL over the migrated file");
    conn.execute_batch(
        "INSERT INTO ipc_session_state VALUES ('EXECUTION_LIVE', 'session-a.live', \
           X'0000000000000000', X'0000000000000000', X'0000000000000000', \
           X'0000000000000000', 9);",
    )
    .expect("generation 27 admits the live link");
}

/// Generation 24 → 25 (c2, lead 46 2026-10-13): a candidate's set scenario changes only to its
/// next revision of the same scenario — the durable write of a revision generation 24 refused —
/// and the replaced revision is kept, append-only; any other rewrite stays refused, and every
/// older row comes across unchanged with the history empty.
#[test]
fn runtime_generation_24_to_25_admits_a_scenario_revision_and_keeps_the_replaced_one() {
    let scratch = Scratch::new("runtime-24-to-25");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 24).expect("reach generation 24");
    let present = |conn: &Connection| -> i64 {
        conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name = 'candidate_scenario_history'",
            [],
            |row| row.get(0),
        )
        .expect("master")
    };
    assert_eq!(present(&conn), 0, "generation 24 keeps no scenario history");
    let positions = dump(&conn, "open_positions");
    let rule = |conn: &Connection| -> String {
        conn.query_row(
            "SELECT sql FROM sqlite_master \
              WHERE name = 'candidate_record_document_history_is_kept'",
            [],
            |row| row.get(0),
        )
        .expect("the rule")
    };
    assert!(
        !rule(&conn).contains("$.scenario.revision"),
        "generation 24's rule refuses every change of a set scenario"
    );

    let report =
        migrate::migrate(&mut conn, DbKind::Runtime, 24, 25).expect("generation 24 migrates");
    assert_eq!((report.from, report.to, report.steps_applied), (24, 25, 2));
    assert_eq!(user_version(scratch.path()), 25);
    assert_eq!(present(&conn), 1);
    assert!(dump(&conn, "candidate_scenario_history").is_empty());
    assert!(
        rule(&conn).contains("$.scenario.revision"),
        "generation 25's rule admits the next revision (golden_lifecycle_sqlite walks it)"
    );
    assert_eq!(
        dump(&conn, "open_positions"),
        positions,
        "the positions are carried"
    );
}

/// Generation 23 → 24 adds the scoped kill switches (lead 46 2026-10-13) and nothing else: the
/// table starts empty — no scope is engaged before an operator engages it — and every older row
/// comes across unchanged.
#[test]
fn runtime_generation_23_to_24_adds_the_scoped_kills_empty() {
    let scratch = Scratch::new("runtime-23-to-24");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 23).expect("reach generation 23");
    let present = |conn: &Connection| -> i64 {
        conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name = 'kill_scopes'",
            [],
            |row| row.get(0),
        )
        .expect("master")
    };
    assert_eq!(present(&conn), 0, "generation 23 has no scoped kill table");
    let positions = dump(&conn, "open_positions");
    assert!(!positions.is_empty());

    let report =
        migrate::migrate(&mut conn, DbKind::Runtime, 23, 24).expect("generation 23 migrates");
    assert_eq!((report.from, report.to, report.steps_applied), (23, 24, 1));
    assert_eq!(user_version(scratch.path()), 24);
    assert_eq!(present(&conn), 1);
    assert!(dump(&conn, "kill_scopes").is_empty());
    assert_eq!(
        dump(&conn, "open_positions"),
        positions,
        "the positions are carried"
    );
}

/// Generation 22 → 23 adds the runner's published confluence bands (SB-55) and nothing else:
/// the table starts empty — the runner's next display pass publishes the set — and every older
/// row comes across unchanged.
#[test]
fn runtime_generation_22_to_23_adds_the_runner_confluence_empty() {
    let scratch = Scratch::new("runtime-22-to-23");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 22).expect("reach generation 22");
    let present = |conn: &Connection| -> i64 {
        conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name = 'runner_structure_confluence'",
            [],
            |row| row.get(0),
        )
        .expect("master")
    };
    assert_eq!(present(&conn), 0, "generation 22 has no confluence table");
    let positions = dump(&conn, "open_positions");
    assert!(!positions.is_empty());

    let report =
        migrate::migrate(&mut conn, DbKind::Runtime, 22, 23).expect("generation 22 migrates");
    assert_eq!((report.from, report.to, report.steps_applied), (22, 23, 1));
    assert_eq!(user_version(scratch.path()), 23);
    assert_eq!(present(&conn), 1);
    assert!(dump(&conn, "runner_structure_confluence").is_empty());
    assert_eq!(
        dump(&conn, "open_positions"),
        positions,
        "the positions are carried"
    );
}

/// Generation 16 → 17 adds the runner's display facts and the candidate
/// supersessions and nothing else: the five tables start empty — no section,
/// zone or session floor is invented for the time before the generation (the
/// runner's display pass publishes its current ones), no close is attributed
/// to an operator after the fact — and every older row comes across unchanged.
#[test]
fn runtime_generation_16_to_17_adds_the_runner_display_facts_empty() {
    const TABLES: [&str; 5] = [
        "runner_sector_rs",
        "runner_sector_member",
        "runner_structure_zone",
        "runner_session_floor",
        "candidate_supersession",
    ];
    let scratch = Scratch::new("runtime-16-to-17");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 16).expect("reach generation 16");
    for table in TABLES {
        let present: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name = ?1",
                [table],
                |row| row.get(0),
            )
            .expect("master");
        assert_eq!(present, 0, "generation 16 has no {table}");
    }
    let positions = dump(&conn, "open_positions");
    let reservations = dump(&conn, "capital_reservations");
    assert!(!positions.is_empty() && !reservations.is_empty());

    let report =
        migrate::migrate(&mut conn, DbKind::Runtime, 16, 17).expect("generation 16 migrates");
    assert_eq!((report.from, report.to, report.steps_applied), (16, 17, 2));
    assert_eq!(user_version(scratch.path()), 17);
    for table in TABLES {
        assert!(dump(&conn, table).is_empty(), "{table} starts empty");
    }
    assert_eq!(
        dump(&conn, "open_positions"),
        positions,
        "the positions are carried"
    );
    assert_eq!(
        dump(&conn, "capital_reservations"),
        reservations,
        "the reservations are carried"
    );
}

/// `runner_session_floor` joined generation 17 in place (2026-10-05), before any
/// live file had reached 17. A file already at 17 without it — the rehearsal's
/// scratch copy — gains it, empty, on its next open: the open runs the whole
/// DDL (`CREATE … IF NOT EXISTS`) on a file of any generation, and migrates the
/// 17 to the current generation (18 adds only the research attempts, 19 only
/// the management holds, 20 only the NAV history).
#[test]
fn a_generation_17_file_from_before_the_session_floor_gains_it_on_open() {
    // Generation 28's DDL (the frozen copy): generation 29 dropped files the 17 → 18 step's
    // trigger still names.
    let before = RUNTIME_DDL_28
        .split_once("-- The X-1 floor the runner set for a session")
        .expect("the session floor closes the generation-17 DDL")
        .0;
    let scratch = Scratch::new("runtime-17-session-floor");
    {
        let conn = Connection::open(scratch.path()).expect("open");
        conn.execute_batch(before)
            .expect("generation 17 as it was before the floor");
        conn.pragma_update(None, "user_version", 17)
            .expect("stamp generation 17");
        let present: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE tbl_name = 'runner_session_floor'",
                [],
                |row| row.get(0),
            )
            .expect("master");
        assert_eq!(present, 0, "the file predates the floor");
    }

    let db = sqlite::open_with_wal(
        scratch.path(),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        Durability::Normal,
    )
    .expect("a generation-17 file opens");
    drop(db);
    assert_eq!(
        user_version(scratch.path()),
        sqlite::RUNTIME_SCHEMA_VERSION,
        "the generation-17 file migrates to the current generation"
    );
    let conn = Connection::open(scratch.path()).expect("open");
    let objects: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE tbl_name = 'runner_session_floor' ORDER BY name",
        )
        .expect("prepare")
        .query_map([], |row| row.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("names");
    assert_eq!(
        objects,
        [
            "runner_session_floor",
            "runner_session_floor_no_update",
            "ux_runner_session_floor"
        ]
    );
    assert_eq!(count(&conn, "runner_session_floor"), 0, "it starts empty");
}

/// Generation 4 → 5 adds `execution_shadow_results` and nothing else: every row
/// of every older table survives, the new table starts empty, and a failure after
/// the real DDL leaves the file at generation 4 with no half-created table.
///
/// Empty is the point here too. An arm result is a measurement of one simulation
/// against one tape, so a migration that invented a row would be asserting a
/// simulation nobody ran — and `IMP-80` §8 calibration reads exactly these rows.
///
/// It also pins the frozen-copy rule: the 3 → 4 step uses a generation-4 copy of
/// `execd_execution.sql`, so a file that has just reached generation 4 must **not**
/// already carry the generation-5 table — and the 4 → 5 step a generation-5 copy,
/// so neither generation 5 nor generation 7 carries generation 8's paper ledger.
/// The far end is generation 7, not the current one: generation 8 rewrites
/// `orders` and `execution_would_submits`, which
/// [`execution_generation_7_to_8_widens_paper_and_carries_every_row`] owns.
#[test]
fn execution_generation_4_to_5_carries_every_row() {
    let scratch = Scratch::new("execution-4-to-5");
    write_generation_one(scratch.path(), EXECUTION_V1, EXECUTION_ROWS);
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Execution, 1, 4).expect("reach generation 4");

    assert_eq!(
        conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name = 'execution_shadow_results'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .expect("query"),
        0,
        "the 3 -> 4 step must produce generation 4, not generation 5"
    );

    let before: Vec<(String, i64, String)> = [
        "orders",
        "fills",
        "execution_reconcile",
        "idempotency_keys",
        "execution_would_submits",
    ]
    .into_iter()
    .map(|table| {
        (
            table.to_owned(),
            count(&conn, table),
            table_sql(&conn, table),
        )
    })
    .collect();
    // `execution_would_submits` is created empty by the 3 -> 4 step; the rest of
    // the fixture carries rows across it.
    assert!(
        before
            .iter()
            .all(|(table, rows, _)| *rows > 0 || table == "execution_would_submits")
    );

    let step = DbKind::Execution
        .migrations()
        .iter()
        .find(|migration| migration.from == 4)
        .expect("the 4 -> 5 step is declared");
    let fail = Migration {
        from: 5,
        to: 5,
        steps: &["INSERT INTO missing_shadow_migration_table VALUES (1)"],
    };
    assert!(migrate::apply_plan(&mut conn, &[step, &fail], 4, 5).is_err());
    assert_eq!(user_version(scratch.path()), 4);
    assert_eq!(
        conn.query_row(
            "SELECT count(*) FROM sqlite_master
              WHERE name IN ('execution_shadow_results',
                             'execution_shadow_results_no_update',
                             'execution_shadow_results_no_delete')",
            [],
            |row| row.get::<_, i64>(0),
        )
        .expect("query"),
        0,
        "a rolled-back migration leaves no table and no trigger behind"
    );

    let report = migrate::migrate(&mut conn, DbKind::Execution, 4, 5).expect("4 -> 5");
    assert_eq!(
        (
            report.from,
            report.to,
            report.steps_applied,
            report.rows_rewritten
        ),
        (4, 5, 1, 0)
    );
    assert_eq!(
        broker_ledger_objects(&conn),
        0,
        "generation 5 has no paper ledger"
    );
    let report = migrate::migrate(&mut conn, DbKind::Execution, 5, 7).expect("5 -> 7");
    assert_eq!((report.steps_applied, report.rows_rewritten), (2, 0));
    assert_eq!(user_version(scratch.path()), 7);
    assert_eq!(
        broker_ledger_objects(&conn),
        0,
        "generation 7 has no paper ledger"
    );
    for (table, rows, sql) in &before {
        assert_eq!(count(&conn, table), *rows, "{table} lost rows");
        assert_eq!(&table_sql(&conn, table), sql, "{table} was rewritten");
    }
    assert_eq!(count(&conn, "execution_shadow_results"), 0);
    migrate::migrate(
        &mut conn,
        DbKind::Execution,
        7,
        sqlite::EXECUTION_SCHEMA_VERSION,
    )
    .expect("generation 7 migrates on");
    assert_eq!(
        migrate::migrate(
            &mut conn,
            DbKind::Execution,
            sqlite::EXECUTION_SCHEMA_VERSION,
            sqlite::EXECUTION_SCHEMA_VERSION
        )
        .expect("a current file")
        .steps_applied,
        0
    );

    // And the migrated file opens as execd's own, DDL and lease included.
    drop(conn);
    let db = sqlite::open_with_wal(
        scratch.path(),
        WriterId::StockExecd,
        sqlite::EXECUTION_DDL,
        sqlite::EXECUTION_SCHEMA_VERSION,
        Durability::Full,
    )
    .expect("the migrated file opens");
    drop(db);
}

/// The paper submit ledger's table, index and triggers present in `conn`.
fn broker_ledger_objects(conn: &Connection) -> i64 {
    conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE tbl_name = 'execution_broker_submits'",
        [],
        |row| row.get(0),
    )
    .expect("query")
}

/// Every row of `table`, every column, in primary-key order.
fn dump(conn: &Connection, table: &str) -> Vec<Vec<rusqlite::types::Value>> {
    let width = columns(conn, table).len();
    let mut stmt = conn
        .prepare(&format!("SELECT * FROM {table} ORDER BY 1, 2"))
        .expect("prepare");
    stmt.query_map([], |row| {
        (0..width)
            .map(|i| row.get::<_, rusqlite::types::Value>(i))
            .collect::<Result<Vec<_>, _>>()
    })
    .expect("query")
    .collect::<Result<Vec<_>, _>>()
    .expect("collect")
}

const HASH_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HASH_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// Generation-7 evidence on top of [`EXECUTION_ROWS`]: one intent with its
/// would-submit payload and its REALISTIC shadow arm, so the 7 → 8 rewrite of
/// `execution_would_submits` has a row to carry *and* a foreign key pointing
/// at it from `execution_shadow_results`.
fn seed_generation_seven_evidence(conn: &Connection) {
    conn.execute_batch(&format!(
        "INSERT INTO execution_intents
           (intent_id, account_id, instrument_id, request_json, record_json,
            allocator_json, updated_at_ns)
         VALUES ('INT-1', 'KR-CASH', 'KRX:005930', '{{}}', '{{}}', NULL, 100);
         INSERT INTO execution_would_submits
           (intent_id, payload_json, payload_hash, mode, created_at_ns, real_submit_count)
         VALUES ('INT-1', '{{\"qty\":10}}', '{HASH_A}', 'SHADOW', 110, 0);
         INSERT INTO execution_shadow_results
           (intent_id, arm, headline, decision_id, fill_model_version,
            cost_model_version, filled_qty_raw, avg_fill_raw, price_scale, fees_raw,
            pnl_raw, mfe_raw, mae_raw, money_scale, precision_tier, result_json,
            simulated_at_ns, market_path_hash, payload_hash)
         VALUES ('INT-1', 'REALISTIC', 1, 'DEC-1', 'fill.v1', 'cost.v1', 0, NULL, NULL,
                 0, 0, 0, 0, 0, 'QUOTE', '{{}}', 120, '{HASH_B}', '{HASH_A}');"
    ))
    .expect("generation-7 evidence");
}

/// The current (generation-9) broker contract — paper and live venues — stated
/// as what SQL accepts and refuses.
///
/// Run on a migrated file and on a freshly bootstrapped one: both must hold
/// the same CHECKs and triggers, whatever text `sqlite_master` keeps for them.
fn assert_broker_contract(conn: &Connection, label: &str) {
    conn.execute_batch("PRAGMA foreign_keys = ON")
        .expect("fk on");
    // The attempts the file already carries (a migrated generation-8 file holds its paper
    // send): the contract below adds exactly two.
    let attempts_before = count(conn, "execution_broker_submits");
    conn.execute_batch(
        "INSERT INTO execution_intents
           (intent_id, account_id, instrument_id, request_json, record_json,
            allocator_json, updated_at_ns)
         VALUES ('INT-P', 'KR-PAPER', 'KRX:005930', '{}', '{}', NULL, 500),
                ('INT-Q', 'KR-PAPER', 'KRX:000660', '{}', '{}', NULL, 500),
                ('INT-L', 'KR-LIVE-1', 'KRX:005930', '{}', '{}', NULL, 500);",
    )
    .unwrap_or_else(|e| panic!("{label}: intents: {e}"));
    let refused = |sql: &str, why: &str| {
        let err = conn
            .execute_batch(sql)
            .expect_err(&format!("{label}: must be refused: {why}"));
        let text = err.to_string();
        assert!(
            text.contains("constraint") || text.contains("execution_broker_submits"),
            "{label}: {why}: refused for another reason: {text}"
        );
    };

    // orders: PAPER is a legal mode; an unknown one is not.
    let order = |id: &str, mode: &str| {
        format!(
            "INSERT INTO orders (order_id, broker_order_id, intent_id, idempotency_key,
               account_id, market, instrument_id, side, order_kind, qty_raw, qty_scale,
               limit_price_raw, price_scale, filled_qty_raw, state, execution_mode,
               scenario_id, scenario_revision, rung_id, submitted_at_ns, updated_at_ns)
             VALUES ('{id}', NULL, '{id}', 'IDEM-{id}', 'KR-PAPER', 'KR', 'KRX:005930',
               'BUY', 'LIMIT', 1, 0, 71000, 0, 0, 'INTENT', '{mode}', 'SCN-P', 1, NULL,
               NULL, 500)"
        )
    };
    conn.execute_batch(&order("ORD-P", "PAPER"))
        .unwrap_or_else(|e| panic!("{label}: a PAPER order is legal: {e}"));
    refused(&order("ORD-X", "PAPER_LIVE"), "an unknown execution mode");

    // would_submits: only PAPER and the two live modes may count a real submit
    // (a live mode is the ExecutionMode code; there is no bare `LIVE`).
    let would = |id: &str, mode: &str, real: i64| {
        format!(
            "INSERT INTO execution_would_submits
               (intent_id, payload_json, payload_hash, mode, created_at_ns, real_submit_count)
             VALUES ('{id}', '{{}}', '{HASH_A}', '{mode}', 510, {real})"
        )
    };
    for mode in ["REPLAY", "SHADOW", "LIVE_DRY_RUN"] {
        refused(
            &would("INT-Q", mode, 1),
            "a real submit outside PAPER and the live modes",
        );
    }
    refused(&would("INT-Q", "PAPER", -1), "a negative submit count");
    refused(
        &would("INT-Q", "LIMITED_LIVE", -1),
        "a negative live submit count",
    );
    refused(
        &would("INT-Q", "LIVE", 0),
        "a mode that is no ExecutionMode code",
    );
    conn.execute_batch(&would("INT-P", "PAPER", 1))
        .unwrap_or_else(|e| panic!("{label}: a PAPER real submit is legal: {e}"));
    conn.execute_batch(&would("INT-L", "LIMITED_LIVE", 1))
        .unwrap_or_else(|e| panic!("{label}: a live real submit is legal: {e}"));
    conn.execute_batch(&would("INT-Q", "SHADOW", 0))
        .unwrap_or_else(|e| panic!("{label}: the zero-submit row is unchanged: {e}"));

    // execution_broker_submits: the known venues only, PENDING before anything
    // else.
    let attempt = |id: &str, venue: &str, outcome: &str, broker: &str, resolved: &str| {
        format!(
            "INSERT INTO execution_broker_submits
               (intent_id, account_id, venue, payload_hash, attempt_at_ns, outcome,
                broker_order_id, msg_cd, msg, resolved_at_ns)
             VALUES ('{id}', 'KR-PAPER', '{venue}', '{HASH_A}', 600, '{outcome}', {broker},
                     NULL, NULL, {resolved})"
        )
    };
    refused(
        &attempt("INT-Q", "KIS_PROD", "PENDING", "NULL", "NULL"),
        "a venue the ledger does not know",
    );
    refused(
        &attempt("INT-Q", "KIS_PAPER", "PENDING", "NULL", "700"),
        "a PENDING attempt with a resolution time",
    );
    refused(
        &attempt("INT-Q", "KIS_PAPER", "ACCEPTED", "NULL", "700"),
        "an ACCEPTED attempt without a broker order id",
    );
    refused(
        &attempt("INT-Q", "KIS_PAPER", "REJECTED", "'B-1'", "700"),
        "a REJECTED attempt carrying a broker order id",
    );
    refused(
        &attempt("NO-SUCH-INTENT", "KIS_PAPER", "PENDING", "NULL", "NULL"),
        "an attempt for an intent the journal does not hold",
    );
    conn.execute_batch(&attempt("INT-P", "KIS_PAPER", "PENDING", "NULL", "NULL"))
        .unwrap_or_else(|e| panic!("{label}: the PENDING row is written first: {e}"));
    refused(
        &attempt("INT-P", "KIS_PAPER", "PENDING", "NULL", "NULL"),
        "a second attempt for the same intent",
    );
    refused(
        "UPDATE execution_broker_submits SET payload_hash = '{HASH_B}' WHERE intent_id = 'INT-P'"
            .replace("{HASH_B}", HASH_B)
            .as_str(),
        "rewriting what was sent",
    );
    // The branch a cancel must name is the answer's, never a PENDING row's.
    refused(
        "UPDATE execution_broker_submits SET broker_org_no = '00950' WHERE intent_id = 'INT-P'",
        "a branch number on a PENDING attempt",
    );
    // A restart that finds PENDING cannot know the answer: UNKNOWN, never resend.
    conn.execute_batch(
        "UPDATE execution_broker_submits SET outcome = 'UNKNOWN', resolved_at_ns = 650
          WHERE intent_id = 'INT-P'",
    )
    .unwrap_or_else(|e| panic!("{label}: PENDING -> UNKNOWN: {e}"));
    refused(
        "UPDATE execution_broker_submits
            SET outcome = 'ACCEPTED', broker_order_id = 'B-77', broker_org_no = '',
                resolved_at_ns = 700
          WHERE intent_id = 'INT-P'",
        "an empty branch number",
    );
    refused(
        "UPDATE execution_broker_submits SET outcome = 'PENDING', resolved_at_ns = NULL
          WHERE intent_id = 'INT-P'",
        "returning to PENDING",
    );
    conn.execute_batch(
        "UPDATE execution_broker_submits
            SET outcome = 'ACCEPTED', broker_order_id = 'B-77', msg_cd = 'APBK0013',
                msg = 'accepted', resolved_at_ns = 700, broker_org_no = '00950'
          WHERE intent_id = 'INT-P'",
    )
    .unwrap_or_else(|e| panic!("{label}: UNKNOWN -> ACCEPTED after reconcile: {e}"));
    // The accepted answer's branch survives a restart: it is on file.
    assert_eq!(
        conn.query_row(
            "SELECT broker_org_no FROM execution_broker_submits WHERE intent_id = 'INT-P'",
            [],
            |row| row.get::<_, Option<String>>(0),
        )
        .unwrap_or_else(|e| panic!("{label}: branch column: {e}")),
        Some("00950".to_string()),
        "{label}"
    );
    refused(
        "UPDATE execution_broker_submits SET broker_org_no = '00951' WHERE intent_id = 'INT-P'",
        "rewriting an answered attempt's branch",
    );
    refused(
        "UPDATE execution_broker_submits SET outcome = 'REJECTED', broker_order_id = NULL
          WHERE intent_id = 'INT-P'",
        "changing an answered attempt",
    );
    refused(
        "DELETE FROM execution_broker_submits WHERE intent_id = 'INT-P'",
        "deleting an attempt",
    );
    // The live venue's attempt: the same ledger rules, TOSS named.
    conn.execute_batch(&attempt("INT-L", "TOSS", "PENDING", "NULL", "NULL"))
        .unwrap_or_else(|e| panic!("{label}: a TOSS attempt is legal: {e}"));
    refused(
        "UPDATE execution_broker_submits SET venue = 'KIS_PAPER' WHERE intent_id = 'INT-L'",
        "moving a live attempt to another venue",
    );
    conn.execute_batch(
        "UPDATE execution_broker_submits SET outcome = 'UNKNOWN', resolved_at_ns = 650
          WHERE intent_id = 'INT-L'",
    )
    .unwrap_or_else(|e| panic!("{label}: a live PENDING -> UNKNOWN: {e}"));
    refused(
        "UPDATE execution_broker_submits SET outcome = 'PENDING', resolved_at_ns = NULL
          WHERE intent_id = 'INT-L'",
        "a live attempt returning to PENDING (never sent again)",
    );
    assert_eq!(
        count(conn, "execution_broker_submits"),
        attempts_before + 2,
        "{label}: the paper and the live attempt, beside the carried ones"
    );
}

/// Generation 7 → 8 admits `PAPER` and adds the paper submit ledger.
///
/// * `orders` and `execution_would_submits` are rewritten (their CHECKs move)
///   and every row of both comes across unchanged, as do the `fills` and
///   `execution_shadow_results` rows whose foreign keys point at them;
/// * a failure after the real rewrite leaves generation 7 exactly as it was:
///   old CHECKs, every row, no ledger;
/// * the migrated file and a freshly bootstrapped generation-8 file refuse and
///   accept the same rows ([`assert_broker_contract`], the current generation's)
///   — in particular a real submit count above zero is still refused for every
///   counterfactual mode. Generation 8 itself refuses the live modes and the
///   `TOSS` venue; [`execution_generation_8_to_9_admits_the_live_venue_and_carries_every_row`]
///   owns that step.
#[test]
fn execution_generation_7_to_8_widens_paper_and_carries_every_row() {
    let scratch = Scratch::new("execution-7-to-8");
    write_generation_one(scratch.path(), EXECUTION_V1, EXECUTION_ROWS);
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Execution, 1, 7).expect("reach generation 7");
    seed_generation_seven_evidence(&conn);

    // Generation 7 itself refuses PAPER; the migration is what moves that.
    assert!(
        conn.execute_batch("UPDATE orders SET execution_mode = 'PAPER' WHERE order_id = 'ORD-2'")
            .is_err(),
        "generation 7 must not already admit PAPER"
    );
    assert_eq!(broker_ledger_objects(&conn), 0);

    let carried = [
        "orders",
        "fills",
        "execution_would_submits",
        "execution_shadow_results",
        "execution_intents",
        "idempotency_keys",
        "execution_reconcile",
    ];
    let before: Vec<_> = carried.iter().map(|t| dump(&conn, t)).collect();
    let before_orders_sql = table_sql(&conn, "orders");
    let before_would_sql = table_sql(&conn, "execution_would_submits");
    assert!(before.iter().all(|rows| !rows.is_empty()));

    let step = DbKind::Execution
        .migrations()
        .iter()
        .find(|migration| migration.from == 7)
        .expect("the 7 -> 8 step is declared");
    assert_eq!(step.to, 8);
    let fail = Migration {
        from: 8,
        to: 8,
        steps: &["INSERT INTO missing_paper_migration_table VALUES (1)"],
    };
    assert!(migrate::apply_plan(&mut conn, &[step, &fail], 7, 8).is_err());
    assert_eq!(user_version(scratch.path()), 7);
    assert_eq!(broker_ledger_objects(&conn), 0, "no half-created ledger");
    assert_eq!(table_sql(&conn, "orders"), before_orders_sql);
    assert_eq!(
        table_sql(&conn, "execution_would_submits"),
        before_would_sql
    );
    for (table, rows) in carried.iter().zip(&before) {
        assert_eq!(&dump(&conn, table), rows, "{table} after the rollback");
    }

    let report =
        migrate::migrate(&mut conn, DbKind::Execution, 7, 8).expect("generation 7 migrates");
    // Two orders and one would-submit row copied; DROP TABLE reports none.
    assert_eq!(
        (
            report.from,
            report.to,
            report.steps_applied,
            report.rows_rewritten
        ),
        (7, 8, 2, 3)
    );
    assert_eq!(user_version(scratch.path()), 8);
    for (table, rows) in carried.iter().zip(&before) {
        assert_eq!(&dump(&conn, table), rows, "{table} lost or changed a row");
    }
    assert!(table_sql(&conn, "orders").contains("'PAPER'"));
    assert!(table_sql(&conn, "execution_would_submits").contains("'PAPER'"));
    assert_eq!(
        count(&conn, "execution_broker_submits"),
        0,
        "nothing invented"
    );
    // Generation 8 is the frozen copy: no live mode, no live venue yet.
    assert!(!table_sql(&conn, "execution_would_submits").contains("LIMITED_LIVE"));
    assert!(!table_sql(&conn, "execution_broker_submits").contains("'TOSS'"));
    assert_eq!(
        conn.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r
            .get::<_, i64>(
            0
        ))
        .expect("fk check"),
        0
    );
    // The indexes the rewrite dropped with `orders` are back.
    assert_eq!(
        conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'index' AND tbl_name = 'orders'
               AND name IN ('ix_orders_state', 'ix_orders_broker_id')",
            [],
            |r| r.get::<_, i64>(0),
        )
        .expect("indexes"),
        2
    );
    drop(conn);

    // The migrated file opens as execd's own at the current generation.
    let db = sqlite::open_with_wal(
        scratch.path(),
        WriterId::StockExecd,
        sqlite::EXECUTION_DDL,
        sqlite::EXECUTION_SCHEMA_VERSION,
        Durability::Full,
    )
    .expect("the migrated file opens");
    drop(db);
    let migrated = Connection::open(scratch.path()).expect("reopen");
    assert_broker_contract(&migrated, "migrated");
    drop(migrated);

    // A file created at the current generation holds the same contract.
    let fresh = Scratch::new("execution-8-fresh");
    let db = sqlite::open_with_wal(
        fresh.path(),
        WriterId::StockExecd,
        sqlite::EXECUTION_DDL,
        sqlite::EXECUTION_SCHEMA_VERSION,
        Durability::Full,
    )
    .expect("a fresh file bootstraps");
    drop(db);
    assert_eq!(user_version(fresh.path()), sqlite::EXECUTION_SCHEMA_VERSION);
    let fresh_conn = Connection::open(fresh.path()).expect("reopen");
    assert_broker_contract(&fresh_conn, "fresh");
}

/// Generation-8 evidence on top of [`seed_generation_seven_evidence`]: a paper
/// intent with its real-submit would-submit row and its answered send attempt
/// (branch included), so the 8 → 9 rebuild of both tables has rows to carry.
fn seed_generation_eight_evidence(conn: &Connection) {
    conn.execute_batch(&format!(
        "INSERT INTO execution_intents
           (intent_id, account_id, instrument_id, request_json, record_json,
            allocator_json, updated_at_ns)
         VALUES ('INT-8', 'KR-PAPER', 'KRX:000660', '{{}}', '{{}}', NULL, 200);
         INSERT INTO execution_would_submits
           (intent_id, payload_json, payload_hash, mode, created_at_ns, real_submit_count)
         VALUES ('INT-8', '{{\"qty\":1}}', '{HASH_A}', 'PAPER', 210, 1);
         INSERT INTO execution_broker_submits
           (intent_id, account_id, venue, payload_hash, attempt_at_ns, outcome,
            broker_order_id, msg_cd, msg, resolved_at_ns, broker_org_no)
         VALUES ('INT-8', 'KR-PAPER', 'KIS_PAPER', '{HASH_A}', 220, 'PENDING',
                 NULL, NULL, NULL, NULL, NULL);
         UPDATE execution_broker_submits
            SET outcome = 'ACCEPTED', broker_order_id = 'B-8', msg_cd = 'APBK0013',
                msg = 'accepted', resolved_at_ns = 230, broker_org_no = '00950'
          WHERE intent_id = 'INT-8';"
    ))
    .expect("generation-8 evidence");
}

/// Generation 8 → 9 admits the live venue (`STAGE-BOUNDARIES.md` §9-4).
///
/// * `execution_would_submits` and `execution_broker_submits` are rebuilt (their
///   CHECKs widen) and every row of both comes across unchanged, as do the
///   `execution_shadow_results` rows whose foreign key points at the first;
/// * the submit ledger's three triggers and its partial index — dropped with
///   the old table — are back, and still hold (an answered attempt is final);
/// * a failure after the real rebuild leaves generation 8 exactly as it was;
/// * the migrated file opens as execd's own and holds the current contract
///   ([`assert_broker_contract`]).
#[test]
fn execution_generation_8_to_9_admits_the_live_venue_and_carries_every_row() {
    let scratch = Scratch::new("execution-8-to-9");
    write_generation_one(scratch.path(), EXECUTION_V1, EXECUTION_ROWS);
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Execution, 1, 7).expect("reach generation 7");
    seed_generation_seven_evidence(&conn);
    migrate::migrate(&mut conn, DbKind::Execution, 7, 8).expect("reach generation 8");
    seed_generation_eight_evidence(&conn);

    // Generation 8 itself refuses the live venue and a live real submit.
    assert!(
        conn.execute_batch(
            "UPDATE execution_would_submits SET mode = 'LIMITED_LIVE' WHERE intent_id = 'INT-8'"
        )
        .is_err(),
        "generation 8 must not already admit a live mode"
    );
    let ledger_objects = |conn: &Connection| -> Vec<(String, String)> {
        let mut stmt = conn
            .prepare(
                "SELECT type, name FROM sqlite_master
                  WHERE tbl_name = 'execution_broker_submits' ORDER BY type, name",
            )
            .expect("prepare");
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("query")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect")
    };
    let objects_before = ledger_objects(&conn);
    assert_eq!(
        objects_before
            .iter()
            .filter(|(kind, _)| kind == "trigger")
            .count(),
        3,
        "{objects_before:?}"
    );

    let carried = [
        "execution_would_submits",
        "execution_broker_submits",
        "execution_shadow_results",
        "execution_intents",
        "orders",
        "fills",
    ];
    let before: Vec<_> = carried.iter().map(|t| dump(&conn, t)).collect();
    let before_would_sql = table_sql(&conn, "execution_would_submits");
    let before_ledger_sql = table_sql(&conn, "execution_broker_submits");

    let step = DbKind::Execution
        .migrations()
        .iter()
        .find(|migration| migration.from == 8)
        .expect("the 8 -> 9 step is declared");
    assert_eq!(step.to, 9);
    let fail = Migration {
        from: 9,
        to: 9,
        steps: &["INSERT INTO missing_live_migration_table VALUES (1)"],
    };
    assert!(migrate::apply_plan(&mut conn, &[step, &fail], 8, 9).is_err());
    assert_eq!(user_version(scratch.path()), 8);
    assert_eq!(
        table_sql(&conn, "execution_would_submits"),
        before_would_sql
    );
    assert_eq!(
        table_sql(&conn, "execution_broker_submits"),
        before_ledger_sql
    );
    assert_eq!(
        ledger_objects(&conn),
        objects_before,
        "the rollback keeps the triggers"
    );
    for (table, rows) in carried.iter().zip(&before) {
        assert_eq!(&dump(&conn, table), rows, "{table} after the rollback");
    }

    let report =
        migrate::migrate(&mut conn, DbKind::Execution, 8, 9).expect("generation 8 migrates");
    // Two would-submit rows and one attempt copied; DROP TABLE reports none.
    assert_eq!(
        (
            report.from,
            report.to,
            report.steps_applied,
            report.rows_rewritten
        ),
        (8, 9, 2, 3)
    );
    assert_eq!(user_version(scratch.path()), 9);
    for (table, rows) in carried.iter().zip(&before) {
        assert_eq!(&dump(&conn, table), rows, "{table} lost or changed a row");
    }
    assert!(table_sql(&conn, "execution_would_submits").contains("'LIMITED_LIVE'"));
    assert!(table_sql(&conn, "execution_broker_submits").contains("'TOSS'"));
    assert_eq!(
        ledger_objects(&conn),
        objects_before,
        "the ledger's triggers and index are back"
    );
    assert_eq!(
        conn.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r
            .get::<_, i64>(
            0
        ))
        .expect("fk check"),
        0
    );
    // The carried answered attempt is still final.
    assert!(
        conn.execute_batch(
            "UPDATE execution_broker_submits SET outcome = 'REJECTED', broker_order_id = NULL,
                    broker_org_no = NULL WHERE intent_id = 'INT-8'"
        )
        .is_err(),
        "an answered attempt is final after the rebuild"
    );
    drop(conn);

    let db = sqlite::open_with_wal(
        scratch.path(),
        WriterId::StockExecd,
        sqlite::EXECUTION_DDL,
        sqlite::EXECUTION_SCHEMA_VERSION,
        Durability::Full,
    )
    .expect("the migrated file opens");
    drop(db);
    let migrated = Connection::open(scratch.path()).expect("reopen");
    assert_broker_contract(&migrated, "migrated 8 -> 9");
    // The backup-stop ledger (CRIT-1) arrives empty, its rules whole.
    assert_eq!(count(&migrated, "toss_backup_stops"), 0);
    let row = |state: &str, id: &str| {
        format!(
            "INSERT INTO toss_backup_stops VALUES ('KR-LIVE-1', '005930', 'KR:005930', '{state}', \
             {id}, 'sb0123456789abcdef0123456789abcdef01', 10, 0, 970, 0, '2026-11-13', 1, 1)"
        )
    };
    migrated
        .execute_batch(&row("WATCHING", "'cond-1'"))
        .expect("a standing conditional");
    for (state, id, why) in [
        ("WATCHING", "NULL", "a WATCHING row names its conditional"),
        (
            "PENDING_CREATE",
            "'cond-2'",
            "a create in flight has no id yet",
        ),
        ("ARMED", "NULL", "an unknown state"),
    ] {
        let sql = row(state, id).replace("'005930'", "'000660'");
        assert!(migrated.execute_batch(&sql).is_err(), "{why}");
    }
    assert!(
        migrated.execute_batch(&row("UNKNOWN", "NULL")).is_err(),
        "one row per (account, symbol)"
    );
}

/// `human.sqlite` generation 3 → 4 adds the live approval ledger
/// (`STAGE-BOUNDARIES.md` §9-2), empty — no account is ON after the migration —
/// and every generation-3 row is carried. The ledger is append-only, a row must
/// be the effect of a command of its own kind, and an ON row carries when it
/// took effect.
#[test]
fn human_generation_3_to_4_adds_the_live_approval_ledger_empty() {
    let scratch = Scratch::new("human-3-to-4");
    write_generation_one(scratch.path(), HUMAN_V1, HUMAN_ROWS);
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Human, 1, 3).expect("reach generation 3");
    assert_eq!(
        conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name = 'live_account_approvals'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .expect("query"),
        0,
        "the 2 -> 3 step must produce generation 3, not generation 4"
    );
    let commands = dump(&conn, "human_commands");
    let report = migrate::migrate(&mut conn, DbKind::Human, 3, 4).expect("3 -> 4");
    assert_eq!((report.steps_applied, report.rows_rewritten), (1, 0));
    assert_eq!(user_version(scratch.path()), 4);
    assert_eq!(
        count(&conn, "live_account_approvals"),
        0,
        "nothing invented"
    );
    assert_eq!(dump(&conn, "human_commands"), commands);

    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         INSERT INTO human_commands (command_id, kind, issued_by, payload_json, state,
           issued_at_ns)
         VALUES ('CMD-ON', 'LIVE_ENABLE', 'owner', '{}', 'APPLIED', 10),
                ('CMD-OFF', 'LIVE_DISABLE', 'owner', '{}', 'APPLIED', 20),
                ('CMD-NOTE', 'NOTE', 'owner', '{}', 'APPLIED', 30);",
    )
    .expect("commands");
    // An ON row names the declaration it was given for (safety audit MED).
    let declared = format!("'{}'", "ab".repeat(32));
    let approval_for = |id: &str, command: &str, event: &str, on: &str, off: &str, digest: &str| {
        format!(
            "INSERT INTO live_account_approvals
               (account_id, venue, event, command_id, actor, approved_at_ns, revoked_at_ns,
                recorded_at_ns, declaration_sha256)
             VALUES ('{id}', 'TOSS', '{event}', '{command}', 'owner', {on}, {off}, 40, {digest})"
        )
    };
    let approval = |id: &str, command: &str, event: &str, on: &str, off: &str| {
        let digest = if event == "LIVE_ENABLE" {
            declared.as_str()
        } else {
            "NULL"
        };
        approval_for(id, command, event, on, off, digest)
    };
    for (sql, why) in [
        (
            approval("KR-LIVE-1", "CMD-NOTE", "LIVE_ENABLE", "15", "NULL"),
            "a row naming a command of another kind",
        ),
        (
            approval("KR-LIVE-1", "CMD-ON", "LIVE_ENABLE", "NULL", "NULL"),
            "an ON row without when it took effect",
        ),
        (
            approval("KR-LIVE-1", "CMD-ON", "LIVE_ENABLE", "15", "16"),
            "an ON row carrying a revocation",
        ),
        (
            approval("  ", "CMD-ON", "LIVE_ENABLE", "15", "NULL"),
            "a blank account",
        ),
        (
            approval("KR-LIVE-1", "CMD-MISSING", "LIVE_ENABLE", "15", "NULL"),
            "a row for a command the ledger does not hold",
        ),
        (
            approval_for("KR-LIVE-1", "CMD-ON", "LIVE_ENABLE", "15", "NULL", "NULL"),
            "an ON row without the declaration it was given for",
        ),
        (
            approval_for("KR-LIVE-1", "CMD-ON", "LIVE_ENABLE", "15", "NULL", "'ABC'"),
            "a declaration digest that is not 64 lowercase hex",
        ),
        (
            approval_for(
                "KR-LIVE-1",
                "CMD-OFF",
                "LIVE_DISABLE",
                "NULL",
                "25",
                &declared,
            ),
            "an OFF row naming a declaration",
        ),
    ] {
        assert!(conn.execute_batch(&sql).is_err(), "must be refused: {why}");
    }
    conn.execute_batch(&approval(
        "KR-LIVE-1",
        "CMD-ON",
        "LIVE_ENABLE",
        "15",
        "NULL",
    ))
    .expect("an ON row");
    conn.execute_batch(&approval(
        "KR-LIVE-1",
        "CMD-OFF",
        "LIVE_DISABLE",
        "NULL",
        "25",
    ))
    .expect("an OFF row");
    assert!(
        conn.execute_batch(&approval(
            "KR-LIVE-1",
            "CMD-ON",
            "LIVE_ENABLE",
            "15",
            "NULL"
        ))
        .is_err(),
        "one row per command"
    );
    assert!(
        conn.execute_batch("UPDATE live_account_approvals SET revoked_at_ns = 26")
            .is_err(),
        "append-only: no update"
    );
    assert!(
        conn.execute_batch("DELETE FROM live_account_approvals")
            .is_err(),
        "append-only: no delete"
    );
    assert_eq!(count(&conn, "live_account_approvals"), 2);
    drop(conn);

    let db = sqlite::open_with_wal(
        scratch.path(),
        WriterId::StockSurface,
        sqlite::HUMAN_DDL,
        sqlite::HUMAN_SCHEMA_VERSION,
        Durability::Normal,
    )
    .expect("the migrated file opens");
    drop(db);
}

// ---------------------------------------------------------------------------
// ③ repairs that must commit with the generation that needs them
// ---------------------------------------------------------------------------

/// A generation-5/6 `execution_accounts` row: one `fees_raw` column carrying the
/// cumulative total, and `cash_raw` already reduced by all of it.
///
/// The numbers are a book with inventory still open: 60_000 deployed, 74 in fees
/// ever paid, of which 30 is the entry fee still attached to what is held. A
/// generation-6 file cannot tell those two apart, which is the whole reason the
/// 6 → 7 step needs a repair.
const GENERATION_SIX_ACCOUNT: &str = "
INSERT INTO execution_accounts
  (account_id, market, currency, scale, opening_raw, cash_raw, reserved_raw, deployed_raw,
   fees_raw, realized_pnl_raw, revision)
VALUES ('KR-CASH', 'KR', 'KRW', 0, 1000000, 939926, 0, 60000, 74, 0, 3);
";

/// What the lot journal says, and therefore what a repair must write: the fee
/// basis is the 30 still attached to open inventory, and cash is the identity's
/// `opening + realized − deployed − reserved − open_fee_basis` (`IMP-40` §8).
const OPEN_FEE_BASIS: i64 = 30;
const REPAIRED_CASH: i64 = 939_970;
/// `cash_raw` and `fees_raw` as generation 6 stored them, before any repair.
const GENERATION_SIX_CASH: i64 = 939_926;
const CUMULATIVE_FEE: i64 = 74;

/// A `runtime.sqlite` at `generation`, with the account row that makes the 6 → 7
/// fee split observable.
fn write_runtime_generation(path: &Path, generation: i64) {
    write_generation_one(path, RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(path).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, generation).expect("reach the generation");
    conn.execute_batch(GENERATION_SIX_ACCOUNT)
        .expect("seed the account");
    assert_eq!(user_version(path), generation);
}

/// The restatement a repair performs, in the shape the 6 → 7 step leaves behind.
fn restate(tx: &rusqlite::Transaction<'_>) -> Result<(), DomainError> {
    tx.execute(
        "UPDATE execution_accounts
            SET open_fee_basis_raw = ?1, cash_raw = ?2, revision = revision + 1
          WHERE account_id = 'KR-CASH'",
        [OPEN_FEE_BASIS, REPAIRED_CASH],
    )?;
    Ok(())
}

/// The generation-7 account row: cash, both fee terms and the revision.
fn account(conn: &Connection) -> (i64, i64, i64, i64) {
    conn.query_row(
        "SELECT cash_raw, open_fee_basis_raw, accrued_fee_raw, revision
           FROM execution_accounts WHERE account_id = 'KR-CASH'",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )
    .expect("the generation-7 account row")
}

/// GPT-AUTO-CHECK-0063 P0-2: the repair and the `user_version` it belongs to are
/// one commit, so no reader — and no next boot — can see one without the other.
///
/// The observation is taken from a second connection *while the migration
/// transaction is open*, which is the only vantage point from which the two
/// facts could be seen apart. It sees generation 6 and the single `fees_raw`
/// column: not the new version, not the restated cash, not the split columns.
#[test]
fn repair_and_generation_bump_share_one_transaction() {
    let scratch = Scratch::new("repair-atomic");
    write_runtime_generation(scratch.path(), 6);

    let mut observed = Vec::new();
    let mut repair = |tx: &rusqlite::Transaction<'_>, _from: i64, to: i64| {
        if to != 7 {
            return Ok(());
        }
        // Everything the 6 -> 7 step writes is already in this transaction.
        let staged: i64 = tx.query_row(
            "SELECT open_fee_basis_raw FROM execution_accounts WHERE account_id = 'KR-CASH'",
            [],
            |row| row.get(0),
        )?;
        let outside = Connection::open(scratch.path())?;
        let version: i64 = outside.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        let (cash, fees): (i64, i64) = outside.query_row(
            "SELECT cash_raw, fees_raw FROM execution_accounts WHERE account_id = 'KR-CASH'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        observed.push((staged, version, cash, fees));
        restate(tx)
    };

    let db = sqlite::open_with_wal_repairing(
        scratch.path(),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        Durability::Normal,
        now_ns(),
        LeasePolicy::DEFAULT,
        &mut repair,
    )
    .expect("a generation-6 runtime file migrates, repairs and opens");
    drop(db);

    assert_eq!(
        observed,
        vec![(CUMULATIVE_FEE, 6, GENERATION_SIX_CASH, CUMULATIVE_FEE)],
        "mid-migration the file is still generation 6 with one fee column, while the \
         transaction already holds the step's over-stated basis"
    );

    // After the commit both facts are there, and only then.
    let conn = Connection::open(scratch.path()).expect("open");
    assert_eq!(user_version(scratch.path()), sqlite::RUNTIME_SCHEMA_VERSION);
    assert_eq!(
        account(&conn),
        (REPAIRED_CASH, OPEN_FEE_BASIS, CUMULATIVE_FEE, 4)
    );
}

/// A repair that does not finish — the crash boundary GPT-AUTO-CHECK-0063 P0-2
/// names — leaves the file at generation 6, so the next open performs the step
/// **and** the repair again.
///
/// An `Err` is the faithful surrogate: a process killed mid-repair also leaves
/// an uncommitted transaction (in WAL there is no commit frame for it), and both
/// end in the same rollback. What must never exist is the third outcome — a file
/// stamped generation 7 whose fee basis is still the one the SQL guessed.
#[test]
fn crash_between_migration_and_repair_cannot_skip_the_repair() {
    let scratch = Scratch::new("repair-crash");
    write_runtime_generation(scratch.path(), 6);

    // The repair writes, and only then dies: the rollback has real work to undo.
    let mut crash = |tx: &rusqlite::Transaction<'_>, _from: i64, to: i64| {
        if to != 7 {
            return Ok(());
        }
        restate(tx)?;
        Err(DomainError::Sqlite("the repair was interrupted".to_owned()))
    };
    let failed = sqlite::open_with_wal_repairing(
        scratch.path(),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        Durability::Normal,
        now_ns(),
        LeasePolicy::DEFAULT,
        &mut crash,
    );
    assert!(
        matches!(&failed, Err(DomainError::Sqlite(reason)) if reason.contains("interrupted")),
        "the interrupted repair must fail the open, got {failed:?}"
    );

    // Generation, schema and rows are all exactly as generation 6 held them.
    let conn = Connection::open(scratch.path()).expect("open");
    assert_eq!(user_version(scratch.path()), 6);
    assert_eq!(
        columns(&conn, "execution_accounts")
            .into_iter()
            .filter(|column| column.contains("fee"))
            .collect::<Vec<_>>(),
        vec!["fees_raw".to_owned()],
        "the fee split must be undone"
    );
    assert!(
        !columns(&conn, "open_positions").contains(&"state_revision".to_owned()),
        "the other 6 -> 7 step must be undone too"
    );
    let (cash, fees, revision): (i64, i64, i64) = conn
        .query_row(
            "SELECT cash_raw, fees_raw, revision FROM execution_accounts
              WHERE account_id = 'KR-CASH'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("the generation-6 account row");
    assert_eq!(
        (cash, fees, revision),
        (GENERATION_SIX_CASH, CUMULATIVE_FEE, 3),
        "a rolled-back repair leaves no half-restated account"
    );
    drop(conn);

    // The next open finds generation 6 — not 7 — and therefore repairs.
    let mut repair = |tx: &rusqlite::Transaction<'_>, _from: i64, to: i64| {
        if to == 7 { restate(tx) } else { Ok(()) }
    };
    let db = sqlite::open_with_wal_repairing(
        scratch.path(),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        Durability::Normal,
        now_ns(),
        LeasePolicy::DEFAULT,
        &mut repair,
    )
    .expect("the retry migrates and repairs");
    drop(db);
    let conn = Connection::open(scratch.path()).expect("open");
    assert_eq!(user_version(scratch.path()), sqlite::RUNTIME_SCHEMA_VERSION);
    assert_eq!(
        account(&conn),
        (REPAIRED_CASH, OPEN_FEE_BASIS, CUMULATIVE_FEE, 4),
        "the restatement happens exactly once, on the boot that migrates"
    );
}

/// A file that starts further back still repairs at the one step that needs it:
/// 5 → 6 → 7 → 8 → 9 → 10 → 11 → 12 offers the repair every step, and only the 6 → 7 call
/// finds anything to restate.
///
/// The whole path is one transaction, so the file stays generation 5 until all
/// all steps and the repair commit together.
#[test]
fn a_generation_five_file_repairs_only_at_the_step_that_needs_it() {
    let scratch = Scratch::new("repair-from-5");
    write_runtime_generation(scratch.path(), 5);

    let mut steps = Vec::new();
    let mut outside_versions = Vec::new();
    let mut repair = |tx: &rusqlite::Transaction<'_>, from: i64, to: i64| {
        steps.push((from, to));
        let outside = Connection::open(scratch.path())?;
        outside_versions
            .push(outside.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?);
        if to == 7 { restate(tx) } else { Ok(()) }
    };

    let db = sqlite::open_with_wal_repairing(
        scratch.path(),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        Durability::Normal,
        now_ns(),
        LeasePolicy::DEFAULT,
        &mut repair,
    )
    .expect("a generation-5 runtime file migrates, repairs and opens");
    drop(db);

    assert_eq!(
        steps,
        vec![
            (5, 6),
            (6, 7),
            (7, 8),
            (8, 9),
            (9, 10),
            (10, 11),
            (11, 12),
            (12, 13),
            (13, 14),
            (14, 15),
            (15, 16),
            (16, 17),
            (17, 18),
            (18, 19),
            (19, 20),
            (20, 21),
            (21, 22),
            (22, 23),
            (23, 24),
            (24, 25),
            (25, 26),
            (26, 27),
            (27, 28),
            (28, 29),
            (29, 30),
            (30, 31),
            (31, sqlite::RUNTIME_SCHEMA_VERSION)
        ],
        "the repair is offered every step of the path, named by generation"
    );
    assert_eq!(
        outside_versions,
        vec![5; 27],
        "nothing is published until the whole path commits"
    );

    let conn = Connection::open(scratch.path()).expect("open");
    assert_eq!(user_version(scratch.path()), sqlite::RUNTIME_SCHEMA_VERSION);
    assert_eq!(
        account(&conn),
        (REPAIRED_CASH, OPEN_FEE_BASIS, CUMULATIVE_FEE, 4)
    );
    assert_eq!(count(&conn, "open_positions"), 1, "rows crossed intact");
}

#[test]
fn common_truth_migration_preserves_the_journal_and_invents_no_observations() {
    let scratch = Scratch::new("truth-checkpoint-11-12");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).unwrap();
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 11).unwrap();
    conn.execute(
        "INSERT INTO runner_journal(recorded_at_ns,recorded_json) VALUES (?1,?2)",
        (now_ns(), "{\"legacy\":true}"),
    )
    .unwrap();
    assert!(columns(&conn, "truth_checkpoint_header").is_empty());
    migrate::migrate(&mut conn, DbKind::Runtime, 11, 28).unwrap();
    assert_eq!(count(&conn, "truth_checkpoint_header"), 0);
    assert_eq!(count(&conn, "truth_checkpoint_lane"), 0);
    let recorded: String = conn
        .query_row("SELECT recorded_json FROM runner_journal", [], |r| r.get(0))
        .unwrap();
    assert_eq!(recorded, "{\"legacy\":true}");
    // Generation 29 drops the checkpoint and the journal together (FIX-1025 B7): a journal
    // with no carry leaves no execution cursor behind.
    migrate::migrate(
        &mut conn,
        DbKind::Runtime,
        28,
        sqlite::RUNTIME_SCHEMA_VERSION,
    )
    .unwrap();
    assert_eq!(user_version(scratch.path()), sqlite::RUNTIME_SCHEMA_VERSION);
    assert!(absent(&conn, "truth_checkpoint_header") && absent(&conn, "truth_checkpoint_lane"));
    assert!(absent(&conn, "runner_journal"));
    assert_eq!(count(&conn, "runner_cursor"), 0);
    assert_eq!(count(&conn, "open_positions"), 1);
}

/// Generation 17 → 18 adds the research attempts and nothing else: the table
/// starts empty — no attempt is invented for a trial recorded before it (the
/// shadow trials) — and every older row comes across unchanged. Run twice, the
/// step changes nothing (the open re-runs the DDL on every file).
#[test]
fn runtime_generation_17_to_18_adds_the_research_attempts_empty() {
    let scratch = Scratch::new("runtime-17-to-18");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 17).expect("reach generation 17");
    let present: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name = 'research_attempt'",
            [],
            |row| row.get(0),
        )
        .expect("master");
    assert_eq!(present, 0, "generation 17 has no research_attempt");
    let positions = dump(&conn, "open_positions");
    let trials = dump(&conn, "trial_registry");
    assert!(!positions.is_empty());

    let report =
        migrate::migrate(&mut conn, DbKind::Runtime, 17, 18).expect("generation 17 migrates");
    assert_eq!((report.from, report.to, report.steps_applied), (17, 18, 1));
    assert_eq!(user_version(scratch.path()), 18);
    assert!(
        dump(&conn, "research_attempt").is_empty(),
        "research_attempt starts empty"
    );
    assert_eq!(
        dump(&conn, "open_positions"),
        positions,
        "the positions are carried"
    );
    assert_eq!(
        dump(&conn, "trial_registry"),
        trials,
        "the trials are carried"
    );
    // Idempotent: the DDL again changes nothing.
    conn.execute_batch(include_str!("../migrations/frozen/research_attempt_18.sql"))
        .expect("the generation-18 DDL re-runs");
    assert!(dump(&conn, "research_attempt").is_empty());
}

/// Generation 18 → 19 adds the management holds and nothing else: the table
/// starts empty — no hold is invented for the time before it — and every
/// older row comes across unchanged. Run twice, the step changes nothing (the
/// open re-runs the DDL on every file). The table is append-only and its
/// detail is a JSON object.
#[test]
fn runtime_generation_18_to_19_adds_the_management_holds_empty() {
    let scratch = Scratch::new("runtime-18-to-19");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 18).expect("reach generation 18");
    let present: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name = 'manage_hold_record'",
            [],
            |row| row.get(0),
        )
        .expect("master");
    assert_eq!(present, 0, "generation 18 has no manage_hold_record");
    let positions = dump(&conn, "open_positions");
    assert!(!positions.is_empty());

    let report =
        migrate::migrate(&mut conn, DbKind::Runtime, 18, 19).expect("generation 18 migrates");
    assert_eq!((report.from, report.to, report.steps_applied), (18, 19, 1));
    assert_eq!(user_version(scratch.path()), 19);
    assert!(
        dump(&conn, "manage_hold_record").is_empty(),
        "manage_hold_record starts empty"
    );
    assert_eq!(
        dump(&conn, "open_positions"),
        positions,
        "the positions are carried"
    );
    // Idempotent: the DDL again changes nothing.
    conn.execute_batch(sqlite::MANAGE_HOLD_DDL)
        .expect("the generation-19 DDL re-runs");
    assert!(dump(&conn, "manage_hold_record").is_empty());

    // Append-only, and the detail is an object.
    let insert = |detail: &str| {
        conn.execute(
            "INSERT INTO manage_hold_record (position_id, account_id, instrument_id, \
             candidate_id, decided_at_ns, ordinal, cause, reason, detail_json) \
             VALUES ('P', 'A', 'KRX:000100', 'C', 1, 0, 'LADDER_LEG', 'CASH_SHORT', ?1)",
            [detail],
        )
    };
    assert!(
        insert("\"a sentence\"").is_err(),
        "a detail that is not an object"
    );
    insert(r#"{"amounts":{"needed":"1307128","free":"51692"},"currency":"KRW"}"#)
        .expect("a hold is recorded");
    assert!(
        conn.execute("UPDATE manage_hold_record SET reason = 'VI_ACTIVE'", [])
            .is_err(),
        "a hold is never rewritten"
    );
    assert!(
        conn.execute("DELETE FROM manage_hold_record", []).is_err(),
        "nor deleted"
    );
}

/// Generation 19 → 20 adds the NAV history and nothing else: the table starts
/// empty — no point is invented for a session closed before it — and every
/// older row comes across unchanged. Run twice, the step changes nothing. A
/// point is append-only, its flow-adjusted value is the book less the
/// cumulative flow, and a point without a valuation says why.
#[test]
fn runtime_generation_19_to_20_adds_the_nav_history_empty() {
    let scratch = Scratch::new("runtime-19-to-20");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 19).expect("reach generation 19");
    let present: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name = 'runtime_nav_point'",
            [],
            |row| row.get(0),
        )
        .expect("master");
    assert_eq!(present, 0, "generation 19 has no runtime_nav_point");
    let positions = dump(&conn, "open_positions");
    assert!(!positions.is_empty());

    let report =
        migrate::migrate(&mut conn, DbKind::Runtime, 19, 20).expect("generation 19 migrates");
    assert_eq!((report.from, report.to, report.steps_applied), (19, 20, 1));
    assert_eq!(user_version(scratch.path()), 20);
    assert!(
        dump(&conn, "runtime_nav_point").is_empty(),
        "it starts empty"
    );
    assert_eq!(
        dump(&conn, "open_positions"),
        positions,
        "the positions are carried"
    );
    conn.execute_batch(sqlite::NAV_POINT_DDL)
        .expect("the generation-20 DDL re-runs");
    assert!(dump(&conn, "runtime_nav_point").is_empty());

    let insert = |adjusted: i64, valuation: Option<&str>, reason: Option<&str>| {
        conn.execute(
            "INSERT INTO runtime_nav_point (account_id, market, session_date, closed_at_ns, recorded_at_ns, currency, scale, account_revision, book_at_cost_raw, flow_raw, cumulative_flow_raw, flow_adjusted_raw, flow_basis, valuation_nav, valuation_reason) VALUES ('KR-1', 'KR', '2026-10-08', 100, 200, 'KRW', 0, 3, 20000000, 0, 0, ?1, 'OPENING_IMMUTABLE', ?2, ?3)",
            rusqlite::params![adjusted, valuation, reason],
        )
    };
    assert!(
        insert(19_999_999, Some("20000000"), None).is_err(),
        "adjusted = book − flows"
    );
    assert!(
        insert(20_000_000, None, None).is_err(),
        "a point without a valuation says why"
    );
    insert(20_000_000, None, Some("1 lot(s) without a mark")).expect("a point is recorded");
    assert!(
        conn.execute("UPDATE runtime_nav_point SET book_at_cost_raw = 1", [])
            .is_err(),
        "a point is never rewritten"
    );
    assert!(
        conn.execute("DELETE FROM runtime_nav_point", []).is_err(),
        "nor deleted"
    );
}

/// Generation 20 → 21 adds the capital actions of the execution lot book (LIVE-12) and
/// nothing else: the table starts empty — no action is invented for a lot held before
/// it — and every older row comes across unchanged. Run twice, the step changes
/// nothing. An action is append-only, one row per (account, instrument, action,
/// revision), with a positive share factor.
#[test]
fn runtime_generation_20_to_21_adds_the_lot_actions_empty() {
    let scratch = Scratch::new("runtime-20-to-21");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 20).expect("reach generation 20");
    let present: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name = 'execution_lot_actions'",
            [],
            |row| row.get(0),
        )
        .expect("master");
    assert_eq!(present, 0, "generation 20 has no execution_lot_actions");
    let positions = dump(&conn, "open_positions");
    assert!(!positions.is_empty());

    let report =
        migrate::migrate(&mut conn, DbKind::Runtime, 20, 21).expect("generation 20 migrates");
    assert_eq!((report.from, report.to, report.steps_applied), (20, 21, 1));
    assert_eq!(user_version(scratch.path()), 21);
    assert!(
        dump(&conn, "execution_lot_actions").is_empty(),
        "it starts empty"
    );
    assert_eq!(
        dump(&conn, "open_positions"),
        positions,
        "the positions are carried"
    );
    conn.execute_batch(sqlite::LOT_ACTIONS_DDL)
        .expect("the generation-21 DDL re-runs");
    assert!(dump(&conn, "execution_lot_actions").is_empty());

    let insert = |revision: i64, num: i64| {
        conn.execute(
            "INSERT INTO execution_lot_actions (account_id, instrument_id, action_id, revision, ex_date, qty_num, qty_den, after_causal_seq, applied_at_ns) VALUES ('US-1', 'US:AAA', 'massive_ca:split:A:e0', ?1, '2026-10-12', ?2, 1, 7, 100)",
            rusqlite::params![revision, num],
        )
    };
    assert!(insert(0, 0).is_err(), "a positive factor");
    insert(0, 2).expect("an action is recorded");
    assert!(insert(0, 2).is_err(), "one row per action revision");
    insert(1, 3).expect("a later revision is a new row");
    assert!(
        conn.execute("UPDATE execution_lot_actions SET qty_num = 5", [])
            .is_err(),
        "an action is never rewritten"
    );
    assert!(
        conn.execute("DELETE FROM execution_lot_actions", [])
            .is_err(),
        "nor deleted"
    );
}

/// Generation 21 → 22 widens `candidate_record.terminal_reason` by
/// `LOT_CLOSED` (review C X1): a table rebuild that carries every row
/// unchanged. The rename re-parses every trigger, so the step drops the three
/// of other tables that name a table it lacks at that moment — two read the
/// rebuilt table (`candidate_tag`, `candidate_supersession`), one reads
/// `package_record`, which this file (migrated up from generation 1, the
/// registry only created by an open) does not have — and its later steps (the
/// live DDL of the three files) bring them back with the table's own triggers
/// and index: the migration alone leaves the schema whole. A generation-21 file (its lifecycle DDL the frozen generation-9
/// one) refuses `LOT_CLOSED`; the migrated one takes it, still refuses an
/// unknown reason and keeps its row rules.
#[test]
fn runtime_generation_21_to_22_lets_a_candidate_close_lot_closed_and_carries_every_row() {
    const OPEN: &str = "KR:000010:S04_SWING_BREAKOUT@1.4.0:D1:DAYS:1";
    const CLOSED: &str = "KR:000020:S04_SWING_BREAKOUT@1.4.0:D1:DAYS:1";
    let scratch = Scratch::new("runtime-21-to-22");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 21).expect("reach generation 21");
    let insert = |conn: &Connection,
                  id: &str,
                  instrument: &str,
                  terminal: Option<&str>|
     -> rusqlite::Result<usize> {
        let (state, ended, terminal_json) = match terminal {
            Some(reason) => (
                "CLOSED",
                Some(200_i64),
                format!("{{\"reason\":\"{reason}\",\"at_ns\":200}}"),
            ),
            None => ("SCENARIO_READY", None, "null".to_owned()),
        };
        conn.execute(
            "INSERT INTO candidate_record (candidate_id, instrument_id, strategy_id, \
             strategy_version, structural_scope, horizon, discovery_epoch, state, entry_state, \
             discovery_axis, created_at_ns, revision, row_version, terminal_reason, ended_at_ns, \
             record_json) VALUES (?1, ?2, 'S04_SWING_BREAKOUT', '1.4.0', 'D1', 'DAYS', 1, ?3, \
             'ACTIVE', 'STRUCTURAL', 100, 3, 1, ?4, ?5, json_object('id', ?1, 'state', ?3, \
             'entry', 'ACTIVE', 'discovery_axis', 'STRUCTURAL', 'created', \
             json_object('decision_at_ns', 100), 'revision', 3, 'terminal', json(?6)))",
            rusqlite::params![id, instrument, state, terminal, ended, terminal_json],
        )
    };
    insert(&conn, OPEN, "KR:000010", None).expect("an open ACTIVE candidate");
    insert(&conn, CLOSED, "KR:000020", Some("SUPERSEDED")).expect("a closed candidate");
    let close = |conn: &Connection| {
        conn.execute(
            "UPDATE candidate_record SET state = 'CLOSED', terminal_reason = 'LOT_CLOSED', \
             ended_at_ns = 200, revision = 4, row_version = 2, record_json = json_set(\
             record_json, '$.state', 'CLOSED', '$.revision', 4, '$.terminal', \
             json_object('reason', 'LOT_CLOSED', 'at_ns', 200)) WHERE candidate_id = ?1",
            [OPEN],
        )
    };
    assert!(
        close(&conn).is_err(),
        "generation 21 must not already admit LOT_CLOSED"
    );
    let before = dump(&conn, "candidate_record");
    assert_eq!(before.len(), 2);

    let report =
        migrate::migrate(&mut conn, DbKind::Runtime, 21, 22).expect("generation 21 migrates");
    assert_eq!((report.from, report.to, report.steps_applied), (21, 22, 4));
    assert_eq!(user_version(scratch.path()), 22);
    assert_eq!(
        dump(&conn, "candidate_record"),
        before,
        "the rows are carried"
    );
    // What the rebuild dropped is back when the migration commits.
    for object in [
        "candidate_tag_names_a_recorded_candidate",
        "candidate_supersession_names_a_superseded_candidate",
        "candidate_supersession_names_the_successor_package",
        "candidate_record_no_delete",
        "candidate_record_closed_is_final",
        "ix_candidate_record_open_identity",
    ] {
        let present: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name = ?1",
                [object],
                |row| row.get(0),
            )
            .expect("master");
        assert_eq!(present, 1, "{object} is back");
    }

    close(&conn).expect("a candidate closes LOT_CLOSED");
    assert!(
        insert(
            &conn,
            "KR:000030:S04_SWING_BREAKOUT@1.4.0:D1:DAYS:1",
            "KR:000030",
            Some("GAVE_UP")
        )
        .is_err(),
        "an unknown reason is still refused"
    );
    assert!(
        conn.execute("DELETE FROM candidate_record", []).is_err(),
        "a candidate is never deleted"
    );
    let fresh = Scratch::new("runtime-22-fresh");
    let fresh_conn = Connection::open(fresh.path()).expect("open");
    fresh_conn
        .execute_batch(sqlite::RUNTIME_DDL)
        .expect("generation 22 DDL");
    assert_eq!(
        columns(&conn, "candidate_record"),
        columns(&fresh_conn, "candidate_record")
    );
}

/// Generation 26 → 27 (STAGE-BOUNDARIES §9-5): both IPC tables rebuilt to
/// admit `EXECUTION_LIVE`, the runtime's second execution link — every session
/// and frame carried unchanged, the outbox's two indexes back, the foreign key
/// whole, and a live session admitted afterwards. Generation 26 changes no IPC
/// table, so a generation-25 file stamped 26 stands in for one here: this step
/// alone. The real path from 25 through 26 to 27 in one migration is
/// `runtime_generation_25_to_27_in_one_migration_carries_every_row_and_adds_the_judge_view`.
#[test]
fn runtime_generation_26_to_27_admits_the_live_link_and_carries_every_frame() {
    let scratch = Scratch::new("runtime-26-to-27");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 25).expect("reach generation 25");
    conn.execute_batch(
        "INSERT INTO ipc_session_state VALUES ('EXECUTION', 'session-a', \
           X'0000000000000002', X'0000000000000000', X'0000000000000001', \
           X'0000000000000000', 7);",
    )
    .expect("a session");
    let frame = |seq: u64| {
        stock_ipc::encode(
            &stock_ipc::Frame::new(stock_ipc::Channel::Execution, seq, b"{}").expect("frame"),
        )
    };
    for (seq, acked) in [(1_u64, Some(8_i64)), (2, None)] {
        conn.execute(
            "INSERT INTO ipc_outbox VALUES ('EXECUTION', 'session-a', ?1, ?2, 7, ?3)",
            rusqlite::params![seq.to_be_bytes().to_vec(), frame(seq), acked],
        )
        .expect("a frame");
    }
    assert!(
        conn.execute_batch(
            "INSERT INTO ipc_session_state VALUES ('EXECUTION_LIVE', 'session-a.live', \
               X'0000000000000000', X'0000000000000000', X'0000000000000000', \
               X'0000000000000000', 7);"
        )
        .is_err(),
        "generation 25 has no live channel"
    );
    let sessions = dump(&conn, "ipc_session_state");
    let frames = |conn: &Connection| -> Vec<(String, String, String, String, i64, Option<i64>)> {
        let mut stmt = conn
            .prepare(
                "SELECT channel, session_id, hex(seq), hex(frame), created_at_ns, acked_at_ns                  FROM ipc_outbox ORDER BY channel, session_id, seq",
            )
            .expect("prepare");
        stmt.query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        })
        .expect("query")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect")
    };
    let outbox = frames(&conn);
    assert_eq!(outbox.len(), 2);
    conn.pragma_update(None, "user_version", 26_i64)
        .expect("stamped 26");

    let step = migrate::RUNTIME_MIGRATIONS
        .iter()
        .find(|step| step.from == 26)
        .expect("the 26 -> 27 step");
    assert_eq!(step.to, 27);
    let report = migrate::apply_plan(&mut conn, &[step], 26, 27).expect("generation 26 migrates");
    assert_eq!((report.from, report.to, report.steps_applied), (26, 27, 3));
    assert_eq!(user_version(scratch.path()), 27);
    assert_eq!(dump(&conn, "ipc_session_state"), sessions);
    assert_eq!(frames(&conn), outbox);
    for index in ["ix_ipc_outbox_unacked", "ix_ipc_outbox_retention"] {
        assert_eq!(
            conn.query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                [index],
                |row| row.get::<_, i64>(0),
            )
            .expect("master"),
            1,
            "{index}"
        );
    }
    let violation = {
        let mut stmt = conn.prepare("PRAGMA foreign_key_check").expect("check");
        let mut rows = stmt.query([]).expect("rows");
        rows.next().expect("row").is_some()
    };
    assert!(!violation, "the outbox still names its sessions");
    assert!(
        table_sql(&conn, "ipc_outbox").contains("REFERENCES ipc_session_state"),
        "{}",
        table_sql(&conn, "ipc_outbox")
    );
    conn.execute_batch(
        "INSERT INTO ipc_session_state VALUES ('EXECUTION_LIVE', 'session-a.live', \
           X'0000000000000000', X'0000000000000000', X'0000000000000000', \
           X'0000000000000000', 9);",
    )
    .expect("generation 27 admits the live link");
}

/// Generation 27 → 28 adds the runner's watch and candidate lists and their events
/// (`plan/impl/FLOW-1018.md` §1-3, T1.3b): additive, both empty, every older row carried; the
/// step re-runs as a no-op. A list row is one per candidate, its keys mirrored from its document,
/// a watch row's entry WATCH (or ARMED from an earlier session) and scored PREVIEW, never updated
/// (a publication replaces the set);
/// an event names a legal move with its reason and is never updated or deleted.
#[test]
fn runtime_generation_27_to_28_adds_the_candidate_lists_empty() {
    let scratch = Scratch::new("runtime-27-to-28");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 27).expect("reach generation 27");
    for table in ["runner_candidate_lists", "runner_candidate_list_events"] {
        let present: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name = ?1",
                [table],
                |row| row.get(0),
            )
            .expect("master");
        assert_eq!(present, 0, "generation 27 has no {table}");
    }
    let positions = dump(&conn, "open_positions");
    assert!(!positions.is_empty());

    let report =
        migrate::migrate(&mut conn, DbKind::Runtime, 27, 28).expect("generation 27 migrates");
    assert_eq!((report.from, report.to, report.steps_applied), (27, 28, 1));
    assert_eq!(user_version(scratch.path()), 28);
    assert_eq!(count(&conn, "runner_candidate_lists"), 0);
    assert_eq!(count(&conn, "runner_candidate_list_events"), 0);
    assert_eq!(
        dump(&conn, "open_positions"),
        positions,
        "the positions are carried"
    );
    conn.execute_batch(include_str!(
        "../migrations/frozen/runner_candidate_lists_28.sql"
    ))
    .expect("the generation-28 DDL re-runs");

    let list = |candidate: &str, list: &str, entry: &str, basis: &str| {
        let doc = format!(
            "{{\"schema\":\"runner_candidate_lists.v1\",\"candidate_id\":\"{candidate}\",\
             \"instrument_id\":\"KRX:005930\",\"market\":\"KR\",\"list\":\"{list}\",\
             \"entry_state\":\"{entry}\",\"score_basis\":\"{basis}\",\
             \"first_filter\":\"UNJUDGED\",\"since_ns\":100,\"published_at_ns\":200}}"
        );
        conn.execute(
            "INSERT INTO runner_candidate_lists (candidate_id, instrument_id, market, list, \
             entry_state, score_basis, first_filter, since_ns, published_at_ns, list_json) \
             VALUES (?1, 'KRX:005930', 'KR', ?2, ?3, ?4, 'UNJUDGED', 100, 200, ?5)",
            rusqlite::params![candidate, list, entry, basis, doc],
        )
    };
    list("c-1", "WATCH", "WATCH", "PREVIEW").expect("a watch row");
    list("c-2", "CANDIDATE", "ARMED", "PREVIEW").expect("an armed candidate before its trigger");
    list("c-3", "CANDIDATE", "TRIGGERED", "TRIGGER").expect("a triggered candidate");
    assert!(
        list("c-1", "WATCH", "WATCH", "PREVIEW").is_err(),
        "one row per candidate"
    );
    list("c-9", "WATCH", "ARMED", "PREVIEW").expect("an entry armed in an earlier session");
    assert!(
        list("c-4", "WATCH", "TRIGGERED", "PREVIEW").is_err(),
        "a watch row's entry is WATCH or ARMED"
    );
    assert!(
        list("c-5", "WATCH", "WATCH", "TRIGGER").is_err(),
        "a watch row is a preview"
    );
    assert!(
        list("c-6", "LIVE", "WATCH", "PREVIEW").is_err(),
        "two lists"
    );
    assert!(
        conn.execute(
            "INSERT INTO runner_candidate_lists (candidate_id, instrument_id, market, list, \
             entry_state, score_basis, first_filter, since_ns, published_at_ns, list_json) \
             VALUES ('c-7', 'KRX:005930', 'KR', 'WATCH', 'WATCH', 'PREVIEW', 'UNJUDGED', 100, 200, \
             '{\"schema\":\"runner_candidate_lists.v1\",\"candidate_id\":\"c-8\"}')",
            [],
        )
        .is_err(),
        "the keys mirror the document"
    );
    assert!(
        conn.execute("UPDATE runner_candidate_lists SET since_ns = 150", [])
            .is_err(),
        "a publication replaces the set, never updates it"
    );
    conn.execute("DELETE FROM runner_candidate_lists", [])
        .expect("the set is replaced");

    let event = |at: i64, kind: &str, from: &str, to: &str| {
        let doc = format!(
            "{{\"schema\":\"runner_candidate_list_event.v1\",\"candidate_id\":\"c-1\",\
             \"at_ns\":{at},\"kind\":\"{kind}\",\"instrument_id\":\"KRX:005930\",\"market\":\"KR\",\
             \"from_list\":\"{from}\",\"to_list\":\"{to}\",\"reason\":\"WHY\"}}"
        );
        conn.execute(
            "INSERT INTO runner_candidate_list_events (candidate_id, at_ns, kind, instrument_id, \
             market, from_list, to_list, reason, event_json) \
             VALUES ('c-1', ?1, ?2, 'KRX:005930', 'KR', ?3, ?4, 'WHY', ?5)",
            rusqlite::params![at, kind, from, to, doc],
        )
    };
    event(1, "WATCH_ADDED", "NONE", "WATCH").expect("added");
    event(2, "PROMOTED", "WATCH", "CANDIDATE").expect("promoted");
    event(3, "DEMOTED", "CANDIDATE", "WATCH").expect("demoted at the session's end");
    event(4, "DROPPED", "WATCH", "NONE").expect("dropped");
    assert!(
        event(5, "PROMOTED", "CANDIDATE", "WATCH").is_err(),
        "a promotion goes up"
    );
    assert!(
        event(6, "DROPPED", "NONE", "NONE").is_err(),
        "a drop leaves a list"
    );
    assert!(
        event(1, "WATCH_ADDED", "NONE", "WATCH").is_err(),
        "one event per instant and kind"
    );
    assert!(
        conn.execute("UPDATE runner_candidate_list_events SET reason = 'X'", [])
            .is_err(),
        "an event is never rewritten"
    );
    assert!(
        conn.execute("DELETE FROM runner_candidate_list_events", [])
            .is_err(),
        "nor deleted"
    );
}

/// The live file is generation 21 (lead 10-18): one migration takes it to the current
/// generation — every step of the path once, the lists and their events present and empty, the
/// foreign keys whole, the positions carried — and the open's DDL runs over it.
#[test]
fn a_generation_21_file_reaches_the_current_generation_in_one_migration() {
    let scratch = Scratch::new("runtime-21-to-current");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Runtime, 1, 21).expect("reach generation 21");
    let positions = dump(&conn, "open_positions");

    let report = migrate::migrate(
        &mut conn,
        DbKind::Runtime,
        21,
        sqlite::RUNTIME_SCHEMA_VERSION,
    )
    .expect("generation 21 migrates");
    let steps: usize = migrate::RUNTIME_MIGRATIONS
        .iter()
        .filter(|step| step.from >= 21)
        .map(|step| step.steps.len())
        .sum();
    assert_eq!(
        (report.from, report.to, report.steps_applied),
        (21, sqlite::RUNTIME_SCHEMA_VERSION, steps)
    );
    assert_eq!(user_version(scratch.path()), sqlite::RUNTIME_SCHEMA_VERSION);
    // The lists generation 28 added went at 29 (FIX-1025 B7).
    assert!(absent(&conn, "runner_candidate_lists"));
    assert!(absent(&conn, "runner_candidate_list_events"));
    // The day's records came at 29 as generation 29 shipped them (the frozen copy) and the stock
    // grade's columns at 32 — once each, last (DESK-1101 P1-1).
    let fresh = Scratch::new("runtime-21-fresh-day");
    assert_eq!(
        column_shapes(&conn, "candidate_day"),
        column_shapes(
            &fresh_file(&fresh, sqlite::RUNTIME_DDL, sqlite::RUNTIME_SCHEMA_VERSION),
            "candidate_day"
        ),
        "the day row's columns are a fresh file's"
    );
    assert_eq!(dump(&conn, "open_positions"), positions);
    let violation = {
        let mut stmt = conn.prepare("PRAGMA foreign_key_check").expect("check");
        let mut rows = stmt.query([]).expect("rows");
        rows.next().expect("row").is_some()
    };
    assert!(!violation, "the foreign keys are whole");
    conn.execute_batch(sqlite::RUNTIME_DDL)
        .expect("the open's DDL runs over the migrated file");
}

// ── Generation 29 / execution generation 10, staged (FIX-1025 B7) ──────────

/// The runtime tables generation 29 drops (`migrate::RUNTIME_DROP_28_TO_29`).
const RUNTIME_RETIRED_29: [&str; 21] = [
    "truth_checkpoint_lane",
    "truth_checkpoint_header",
    "runner_journal",
    "decision_tape_seal",
    "decision_tape_link",
    "decision_run",
    "no_trade_outcome",
    "no_trade_reason",
    "no_trade_record",
    "counterfactual_arm",
    "candidate_tag",
    "candidate_scenario_history",
    "runner_candidate_list_events",
    "runner_candidate_lists",
    "runtime_valuation",
    "runtime_mark",
    "soak_samples",
    "research_attempt",
    "repro_capsules",
    "trial_lake_pin",
    "trial_registry",
];

/// Every schema object but SQLite's own, by (type, name): its table and its `CREATE` text.
fn schema_objects(
    conn: &Connection,
) -> std::collections::BTreeMap<(String, String), (String, Option<String>)> {
    let mut stmt = conn
        .prepare(
            "SELECT type, name, tbl_name, sql FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'",
        )
        .expect("prepare");
    stmt.query_map([], |row| {
        Ok(((row.get(0)?, row.get(1)?), (row.get(2)?, row.get(3)?)))
    })
    .expect("query")
    .collect::<Result<_, _>>()
    .expect("collect")
}

/// A file built from `ddl` alone (after the lease table every open installs), stamped `version`.
fn fresh_file(scratch: &Scratch, ddl: &str, version: i64) -> Connection {
    let conn = Connection::open(scratch.path()).expect("open");
    conn.execute_batch(sqlite::LEASE_DDL).expect("lease DDL");
    conn.execute_batch(ddl).expect("DDL");
    conn.execute_batch(&format!("PRAGMA user_version = {version}"))
        .expect("stamp");
    conn
}

fn foreign_keys_whole(conn: &Connection) -> bool {
    let mut stmt = conn.prepare("PRAGMA foreign_key_check").expect("check");
    let mut rows = stmt.query([]).expect("rows");
    rows.next().expect("row").is_none()
}

/// The identifiers a trigger's or index's `CREATE` text names.
fn identifiers(sql: &str) -> std::collections::BTreeSet<String> {
    sql.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// `RUNTIME_DDL` as generation 28 had it: the live files of 2026-10-25 before generation 29,
/// concatenated in that release's order (`tests/fixtures/runtime_ddl_28.sql`).
const RUNTIME_DDL_28: &str = include_str!("fixtures/runtime_ddl_28.sql");

/// `migrations/day_records.sql` as generations 29 to 31 have it (the 28 → 29 step's frozen copy).
const DAY_RECORDS_29: &str = include_str!("../migrations/frozen/day_records_29.sql");

/// `RUNTIME_DDL` as generation 31 had it: today's with the day's records as generations 29 to
/// 31 have them — `candidate_day` without the stock grade's two columns (new at 32) — found
/// exactly once.
fn runtime_ddl_31() -> String {
    assert_eq!(
        sqlite::RUNTIME_DDL.matches(sqlite::DAY_RECORDS_DDL).count(),
        1,
        "the day's records"
    );
    assert_ne!(
        sqlite::DAY_RECORDS_DDL,
        DAY_RECORDS_29,
        "generation 32 changes the day's records"
    );
    sqlite::RUNTIME_DDL.replace(sqlite::DAY_RECORDS_DDL, DAY_RECORDS_29)
}

/// `RUNTIME_DDL` as generation 30 had it: generation 31's without the corrections of the
/// recorded account closes (`sqlite::ACCOUNT_DAY_RESTATEMENT_DDL`, new at 31), found exactly once.
fn runtime_ddl_30() -> String {
    let at_31 = runtime_ddl_31();
    assert_eq!(
        at_31.matches(sqlite::ACCOUNT_DAY_RESTATEMENT_DDL).count(),
        1,
        "the account closes' corrections"
    );
    at_31.replace(sqlite::ACCOUNT_DAY_RESTATEMENT_DDL, "")
}

/// `RUNTIME_DDL` as generation 29 had it: generation 30's without the closes' corrections
/// (`sqlite::NAV_RESTATEMENT_DDL`, new at 30) and with `execution_restatements` admitting no
/// `FILL_PRICE` — the one object generation 30 changes
/// (`migrations/steps/runtime_fill_price_29_to_30.sql`). Each cut is found exactly once, in
/// the line endings the DDL was checked out with.
fn runtime_ddl_29() -> String {
    let at_30 = runtime_ddl_30();
    assert_eq!(
        at_30.matches(sqlite::NAV_RESTATEMENT_DDL).count(),
        1,
        "the closes' corrections"
    );
    let without = at_30.replace(sqlite::NAV_RESTATEMENT_DDL, "");
    let ddl = without.as_str();
    let nl = if ddl.contains("\r\n") { "\r\n" } else { "\n" };
    let kinds_30 = "kind IN ('LOT_BOOK','LOT_FEE','CASH','LOT_ADOPTED','FILL_PRICE')),";
    let kinds_29 = "kind IN ('LOT_BOOK','LOT_FEE','CASH','LOT_ADOPTED')),";
    let last_30 = format!(
        "AND before_raw = 0 AND after_raw > 0)),{nl}  CHECK(kind <> 'FILL_PRICE' OR (fill_id IS \
         NOT NULL AND qty_before IS NULL{nl}{pad}AND qty_after IS NULL AND before_raw > 0 AND \
         after_raw > 0)){nl}) STRICT;",
        pad = " ".repeat(33)
    );
    let last_29 = format!("AND before_raw = 0 AND after_raw > 0)){nl}) STRICT;");
    assert_eq!(ddl.matches(kinds_30).count(), 1, "the generation-30 kinds");
    assert_eq!(
        ddl.matches(last_30.as_str()).count(),
        1,
        "the generation-30 CHECK"
    );
    ddl.replace(kinds_30, kinds_29).replace(&last_30, &last_29)
}

/// Generation 30 (정민님 2026-10-27): a fresh generation-29 file moved by the 29 → 30 step has
/// exactly the objects — and the `CREATE` text of each — a file built from `RUNTIME_DDL` has;
/// `execution_restatements` changed its text (its index kept its own), the closes' corrections
/// and their two triggers are new, and nothing else moved.
#[test]
fn runtime_generation_30_is_generation_29_with_a_fill_price_restatement() {
    let at_29 = Scratch::new("runtime-29-fresh-30");
    let mut conn = fresh_file(&at_29, &runtime_ddl_29(), 29);
    let before = schema_objects(&conn);
    let report = migrate::apply_plan(&mut conn, &[&migrate::RUNTIME_29_TO_30], 29, 30)
        .expect("generation 29 migrates");
    assert_eq!((report.from, report.to, report.steps_applied), (29, 30, 2));
    let migrated = schema_objects(&conn);
    let at_30 = Scratch::new("runtime-30-fresh");
    let fresh = schema_objects(&fresh_file(&at_30, &runtime_ddl_30(), 30));
    assert_eq!(migrated, fresh, "the step lands the generation-30 schema");
    let changed: Vec<(&str, &str, bool)> = fresh
        .iter()
        .filter(|(key, value)| before.get(*key) != Some(*value))
        .map(|((kind, name), _)| {
            (
                kind.as_str(),
                name.as_str(),
                before.contains_key(&(kind.clone(), name.clone())),
            )
        })
        .collect();
    assert_eq!(
        changed,
        [
            ("table", "execution_restatements", true),
            ("table", "runtime_nav_restatement", false),
            ("trigger", "runtime_nav_restatement_no_delete", false),
            ("trigger", "runtime_nav_restatement_no_update", false),
        ]
    );
    assert!(
        before.keys().all(|key| fresh.contains_key(key)),
        "nothing goes"
    );
}

/// Generation 30: the 29 → 30 rebuild carries every restatement verbatim, its sequence
/// included (the next row continues after the last), and admits a `FILL_PRICE` row the CHECK
/// shapes: a fill, no quantities, two positive prices.
#[test]
fn runtime_generation_29_to_30_carries_every_restatement() {
    let scratch = Scratch::new("runtime-29-to-30");
    let mut conn = fresh_file(&scratch, &runtime_ddl_29(), 29);
    conn.execute_batch(
        "INSERT INTO execution_restatements (account_id,kind,instrument_id,lot_id,fill_id,
           qty_before,qty_after,before_raw,after_raw,scale,after_causal_seq,observed_at_ns,
           applied_at_ns,source) VALUES
           ('KR-PAPER-1','LOT_BOOK','005930','lot-1',NULL,10,12,10000,12600,0,3,100,101,'VTTC8434R'),
           ('US-LIVE-1','CASH',NULL,NULL,NULL,NULL,NULL,0,23000,4,0,200,201,'GET /api/v1/buying-power'),
           ('KR-PAPER-1','LOT_FEE','005930','lot-1','F-1',NULL,NULL,20,400,0,3,300,301,'VTTC8434R');",
    )
    .expect("generation-29 rows");
    let rows = dump(&conn, "execution_restatements");
    assert_eq!(rows.len(), 3);
    migrate::apply_plan(&mut conn, &[&migrate::RUNTIME_29_TO_30], 29, 30)
        .expect("generation 29 migrates");
    assert_eq!(user_version(scratch.path()), 30);
    assert_eq!(
        dump(&conn, "execution_restatements"),
        rows,
        "carried verbatim"
    );
    let fill_price = "INSERT INTO execution_restatements (account_id,kind,instrument_id,lot_id,
         fill_id,qty_before,qty_after,before_raw,after_raw,scale,after_causal_seq,
         observed_at_ns,applied_at_ns,source) VALUES
         ('US-PAPER-1','FILL_PRICE','PAX','lot-p',?1,?2,NULL,1000000000,100000,4,169,400,401,'fix')";
    conn.execute(fill_price, rusqlite::params!["F-9", None::<i64>])
        .expect("a fill's price is admitted");
    let seq: i64 = conn
        .query_row(
            "SELECT max(restatement_seq) FROM execution_restatements",
            [],
            |r| r.get(0),
        )
        .expect("seq");
    assert_eq!(seq, 4, "the sequence continues after the carried rows");
    assert!(
        conn.execute(fill_price, rusqlite::params![None::<String>, None::<i64>])
            .is_err(),
        "a fill price names its fill"
    );
    assert!(
        conn.execute(fill_price, rusqlite::params!["F-9", Some(288_i64)])
            .is_err(),
        "a fill price states no quantity"
    );
    let before = schema_objects(&conn);
    conn.execute_batch(&runtime_ddl_30())
        .expect("the generation-30 DDL runs over the migrated file");
    assert_eq!(
        schema_objects(&conn),
        before,
        "the open's DDL creates nothing new"
    );
}

/// Generation 31 (정민님 2026-10-28): a fresh generation-30 file moved by the 30 → 31 step has
/// exactly the objects — and the `CREATE` text of each — a file built from generation 31's DDL
/// has; the account closes' corrections and their two triggers are new, nothing else moved and
/// no table is rebuilt (the step is additive).
#[test]
fn runtime_generation_31_is_generation_30_with_the_account_closes_corrections() {
    let at_30 = Scratch::new("runtime-30-fresh-31");
    let mut conn = fresh_file(&at_30, &runtime_ddl_30(), 30);
    let before = schema_objects(&conn);
    let report = migrate::apply_plan(&mut conn, &[&migrate::RUNTIME_30_TO_31], 30, 31)
        .expect("generation 30 migrates");
    assert_eq!((report.from, report.to, report.steps_applied), (30, 31, 1));
    let migrated = schema_objects(&conn);
    let at_31 = Scratch::new("runtime-31-fresh");
    let fresh = schema_objects(&fresh_file(&at_31, &runtime_ddl_31(), 31));
    assert_eq!(migrated, fresh, "the step lands the generation-31 schema");
    let changed: Vec<(&str, &str, bool)> = fresh
        .iter()
        .filter(|(key, value)| before.get(*key) != Some(*value))
        .map(|((kind, name), _)| {
            (
                kind.as_str(),
                name.as_str(),
                before.contains_key(&(kind.clone(), name.clone())),
            )
        })
        .collect();
    assert_eq!(
        changed,
        [
            ("table", "account_day_restatement", false),
            ("trigger", "account_day_restatement_no_delete", false),
            ("trigger", "account_day_restatement_no_update", false),
        ]
    );
    assert!(
        before.keys().all(|key| fresh.contains_key(key)),
        "nothing goes"
    );
}

/// Generation 31: the 30 → 31 step keeps every recorded close as it was, the corrections start
/// empty, and a correction names a recorded close (the foreign key) and is append-only.
#[test]
fn runtime_generation_30_to_31_keeps_every_close_and_corrections_are_append_only() {
    let scratch = Scratch::new("runtime-30-to-31");
    let mut conn = fresh_file(&scratch, &runtime_ddl_30(), 30);
    conn.execute_batch(
        "INSERT INTO account_day (session,account_id,market,currency,scale,total_eval_raw,
           cash_raw,orderable_raw,realized_pnl_raw,fees_raw,tax_raw,nav_raw,source,as_of_ns)
         VALUES ('2026-10-27','US-PAPER-1','US','USD',4,976551890,103365300,79006300,
           NULL,NULL,NULL,NULL,'US 합산',1793131215176472600);",
    )
    .expect("a generation-30 close");
    let closes = dump(&conn, "account_day");
    migrate::apply_plan(&mut conn, &[&migrate::RUNTIME_30_TO_31], 30, 31)
        .expect("generation 30 migrates");
    assert_eq!(user_version(scratch.path()), 31);
    assert_eq!(dump(&conn, "account_day"), closes, "kept as recorded");
    assert!(dump(&conn, "account_day_restatement").is_empty());
    conn.execute_batch("PRAGMA foreign_keys = ON;")
        .expect("foreign keys");
    let correct = "INSERT INTO account_day_restatement (session,account_id,market,restatement_no,
         scale,total_eval_raw,cash_raw,orderable_raw,approval,cause,applied_at_ns)
         VALUES (?1,'US-PAPER-1','US',1,4,982812890,109626300,109626300,'owner','batch',1)";
    conn.execute(correct, rusqlite::params!["2026-10-27"])
        .expect("a recorded close is corrected");
    assert!(
        conn.execute(correct, rusqlite::params!["2026-10-26"])
            .is_err(),
        "a correction names a recorded close"
    );
    assert!(
        conn.execute_batch("UPDATE account_day_restatement SET cash_raw = 0")
            .is_err(),
        "no update"
    );
    assert!(
        conn.execute_batch("DELETE FROM account_day_restatement")
            .is_err(),
        "no delete"
    );
    let before = schema_objects(&conn);
    conn.execute_batch(&runtime_ddl_31())
        .expect("the generation-31 DDL runs over the migrated file");
    assert_eq!(
        schema_objects(&conn),
        before,
        "the open's DDL creates nothing new"
    );
}

/// `sql` with every run of whitespace one space: an `ADD COLUMN` splices `, <column>` into the
/// table's stored `CREATE` after its last column, where the DDL file breaks the line.
fn spaced(sql: &str) -> String {
    sql.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Every column of `table` as SQLite declares it: `(name, type, notnull, default, pk)`, in order.
fn column_shapes(
    conn: &Connection,
    table: &str,
) -> Vec<(String, String, i64, Option<String>, i64)> {
    let mut stmt = conn
        .prepare("SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_xinfo(?1) ORDER BY cid")
        .expect("prepare");
    stmt.query_map([table], |row| {
        Ok((
            row.get(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get(3)?,
            row.get(4)?,
        ))
    })
    .expect("query")
    .collect::<Result<Vec<_>, _>>()
    .expect("collect")
}

/// Generation 32 (DESK-1101 P1-1, lead 2026-11-01): a fresh generation-31 file moved by the
/// 31 → 32 step has exactly the objects a file built from `RUNTIME_DDL` has — every object's
/// `CREATE` text byte for byte but `candidate_day`'s, whose `ADD COLUMN`s SQLite spliced into it
/// (the same text but for whitespace, the same columns in the same order, the stock grade's two
/// last) — and `candidate_day` is the one object that moved; nothing goes.
#[test]
fn runtime_generation_32_is_generation_31_with_the_stock_grade_columns() {
    let at_31 = Scratch::new("runtime-31-fresh-32");
    let mut conn = fresh_file(&at_31, &runtime_ddl_31(), 31);
    let before = schema_objects(&conn);
    let report = migrate::apply_plan(&mut conn, &[&migrate::RUNTIME_31_TO_32], 31, 32)
        .expect("generation 31 migrates");
    assert_eq!((report.from, report.to, report.steps_applied), (31, 32, 2));
    let migrated = schema_objects(&conn);
    let at_32 = Scratch::new("runtime-32-fresh");
    let fresh_conn = fresh_file(&at_32, sqlite::RUNTIME_DDL, 32);
    let fresh = schema_objects(&fresh_conn);
    assert_eq!(
        migrated.keys().collect::<Vec<_>>(),
        fresh.keys().collect::<Vec<_>>(),
        "the step lands the generation-32 objects"
    );
    let day = ("table".to_owned(), "candidate_day".to_owned());
    for (key, value) in &fresh {
        if *key == day {
            continue;
        }
        assert_eq!(
            migrated.get(key),
            Some(value),
            "{key:?} is the fresh file's"
        );
    }
    let (migrated_table, migrated_sql) = &migrated[&day];
    let (fresh_table, fresh_sql) = &fresh[&day];
    assert_eq!(migrated_table, fresh_table);
    let (migrated_sql, fresh_sql) = (
        migrated_sql.as_deref().expect("sql"),
        fresh_sql.as_deref().expect("sql"),
    );
    assert_eq!(
        spaced(migrated_sql),
        spaced(fresh_sql),
        "the same CREATE but for whitespace"
    );
    assert_eq!(
        column_shapes(&conn, "candidate_day"),
        column_shapes(&fresh_conn, "candidate_day"),
        "the same columns, in the same order"
    );
    assert_eq!(
        columns(&conn, "candidate_day")
            .iter()
            .rev()
            .take(2)
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["stock_grade_json", "stock_grade"],
        "the stock grade's two columns are last"
    );
    let changed: Vec<(&str, &str, bool)> = fresh
        .iter()
        .filter(|(key, value)| before.get(*key) != Some(*value))
        .map(|((kind, name), _)| {
            (
                kind.as_str(),
                name.as_str(),
                before.contains_key(&(kind.clone(), name.clone())),
            )
        })
        .collect();
    assert_eq!(changed, [("table", "candidate_day", true)]);
    assert!(
        before.keys().all(|key| fresh.contains_key(key)),
        "nothing goes"
    );
}

/// Generation 32: the 31 → 32 step keeps every day row as it was, the stock grade and its basis
/// `NULL` on each (no grade is invented for a row judged before the generation); the column admits
/// S · A · B · C · UNGRADED and no other code; the open's DDL creates nothing over the migrated
/// file.
#[test]
fn runtime_generation_31_to_32_keeps_every_day_row_and_states_no_grade() {
    let scratch = Scratch::new("runtime-31-to-32");
    let mut conn = fresh_file(&scratch, &runtime_ddl_31(), 31);
    conn.execute_batch(
        "INSERT INTO candidate_day (session, market, symbol, strategy, setup, grade, score_ppm,
           s_ppm, p_ppm, w_ppm, indicators_json, scenario_json, first_seen_ns, updated_ns,
           last_grade, downgraded_ns, gate_verdict, gate_codes, gate_detail_json, gate_at_ns)
         VALUES
           ('2026-10-30', 'KR', 'KRX:005930', 'S04_SWING_BREAKOUT@1.5.0', 'PB_BRK', 'A', 700000,
            NULL, 700000, NULL, '[]', NULL, 1, 1, NULL, NULL, 'PASS', 'PASS', '{}', 9),
           ('2026-10-30', 'US', 'NVDA', 'S04_SWING_BREAKOUT@1.5.0', 'PB_PULL', 'B', 550000,
            600000, 500000, 300000, '[]', '{}', 2, 3, 'C', 5, NULL, NULL, NULL, NULL);",
    )
    .expect("generation-31 day rows");
    let rows = dump(&conn, "candidate_day");
    assert_eq!(rows.len(), 2);
    let report = migrate::migrate(
        &mut conn,
        DbKind::Runtime,
        31,
        sqlite::RUNTIME_SCHEMA_VERSION,
    )
    .expect("generation 31 migrates");
    assert_eq!(
        (report.from, report.to, report.steps_applied),
        (31, sqlite::RUNTIME_SCHEMA_VERSION, 2)
    );
    assert_eq!(user_version(scratch.path()), sqlite::RUNTIME_SCHEMA_VERSION);
    let null = rusqlite::types::Value::Null;
    assert_eq!(
        dump(&conn, "candidate_day"),
        rows.iter()
            .map(|row| {
                let mut row = row.clone();
                row.extend([null.clone(), null.clone()]);
                row
            })
            .collect::<Vec<_>>(),
        "every row kept, no grade stated"
    );
    let grade = |code: &str| {
        conn.execute(
            "UPDATE candidate_day SET stock_grade = ?1 WHERE market = 'KR'",
            [code],
        )
    };
    for code in ["S", "A", "B", "C", "UNGRADED"] {
        grade(code).unwrap_or_else(|e| panic!("{code} is a stock grade: {e}"));
    }
    for code in ["D", "s", "X", ""] {
        assert!(grade(code).is_err(), "{code:?} is no stock grade");
    }
    let before = schema_objects(&conn);
    conn.execute_batch(sqlite::RUNTIME_DDL)
        .expect("the generation-32 DDL runs over the migrated file");
    assert_eq!(
        schema_objects(&conn),
        before,
        "the open's DDL creates nothing new"
    );
}

/// The tables generation 29 adds: the day's records, the runner's cursor, the broker's
/// restatements (FIX-1025 A4/A9/A10) and the held versions (C6(c)); the gate's verdicts of the
/// names it left out and the runner's alert instants (E9, E10).
const NEW_TABLES_29: [&str; 9] = [
    "candidate_day",
    "candidate_day_names",
    "candidate_day_gate",
    "alert_event",
    "lot_note",
    "account_day",
    "runner_cursor",
    "execution_restatements",
    "deployment_held",
];

/// The one table generation 29 rebuilds: the accounts gain the broker's restatement term
/// (`migrations/steps/runtime_restated_28_to_29.sql`).
const REBUILT_TABLES_29: [&str; 1] = ["execution_accounts"];

/// FIX-1025 B7: a fresh generation-28 file moved by the 28 → 29 step has exactly the objects —
/// and the `CREATE` text of each — a file built from `RUNTIME_DDL` has, and every object both
/// generations keep has the text it had at 28: the kept files are cuts of their generation-28
/// files, not rewrites.
#[test]
fn runtime_generation_29_is_generation_28_without_the_retired_tables_plus_the_day_records() {
    let at_28 = Scratch::new("runtime-28-fresh");
    let mut conn = fresh_file(&at_28, RUNTIME_DDL_28, 28);
    let before = schema_objects(&conn);
    let report = migrate::apply_plan(&mut conn, &[&migrate::RUNTIME_28_TO_29], 28, 29)
        .expect("generation 28 migrates");
    assert_eq!((report.from, report.to, report.steps_applied), (28, 29, 7));
    let migrated = schema_objects(&conn);

    let at_29 = Scratch::new("runtime-29-fresh");
    let fresh = schema_objects(&fresh_file(&at_29, &runtime_ddl_29(), 29));
    assert_eq!(migrated, fresh, "the step lands the generation-29 schema");

    for ((kind, name), (table, sql)) in &fresh {
        if NEW_TABLES_29.contains(&table.as_str()) {
            assert!(
                !before.contains_key(&(kind.clone(), name.clone())),
                "{name} is new"
            );
            continue;
        }
        let at_28 = before
            .get(&(kind.clone(), name.clone()))
            .map(|(_, sql)| sql);
        if REBUILT_TABLES_29.contains(&table.as_str()) {
            assert!(
                at_28.is_some_and(|old| old != sql),
                "{kind} {name} is rebuilt"
            );
            continue;
        }
        assert_eq!(
            at_28,
            Some(sql),
            "{kind} {name} is generation 28's, byte for byte"
        );
    }
    let gone: std::collections::BTreeSet<&str> = before
        .iter()
        .filter(|(key, _)| !fresh.contains_key(*key))
        .map(|((_, _), (table, _))| table.as_str())
        .collect();
    let mut retired: Vec<&str> = RUNTIME_RETIRED_29.to_vec();
    retired.extend(["candidate_record", "position_state"]);
    retired.sort_unstable();
    assert_eq!(
        gone.into_iter().collect::<Vec<_>>(),
        retired,
        "only the retired tables go, and the two triggers of kept tables"
    );
    let dropped_triggers: Vec<&str> = before
        .iter()
        .filter(|((kind, name), (table, _))| {
            kind == "trigger"
                && !fresh.contains_key(&(kind.clone(), name.clone()))
                && !RUNTIME_RETIRED_29.contains(&table.as_str())
        })
        .map(|((_, name), _)| name.as_str())
        .collect();
    assert_eq!(
        dropped_triggers,
        [
            "candidate_record_scenario_history_is_appended",
            "position_state_no_delete"
        ]
    );
    // The revise rule of a set scenario stays (generation 25).
    assert!(fresh.contains_key(&(
        "trigger".to_string(),
        "candidate_record_document_history_is_kept".to_string()
    )));
    // No kept trigger or index names a table that is gone.
    for ((kind, name), (_, sql)) in &fresh {
        let words = identifiers(sql.as_deref().unwrap_or_default());
        for table in RUNTIME_RETIRED_29 {
            assert!(!words.contains(table), "{kind} {name} still names {table}");
        }
    }
}

/// FIX-1025 B7: a file that came up every step from generation 1 and holds rows in retired and
/// kept tables moves 28 → 29 in one transaction: the retired tables are gone with their rows,
/// every kept row is as it was, the day's records are there and empty, the foreign keys are
/// whole, and the generation-29 open's DDL creates nothing the step left out.
#[test]
fn runtime_generation_28_to_29_carries_every_kept_row() {
    let scratch = Scratch::new("runtime-28-to-29");
    write_generation_one(scratch.path(), RUNTIME_V1, &runtime_rows(&["CONSUMED"]));
    let mut conn = Connection::open(scratch.path()).expect("open");
    let to_28: Vec<&migrate::Migration> = migrate::RUNTIME_MIGRATIONS
        .iter()
        .filter(|step| step.to <= 28)
        .collect();
    migrate::apply_plan(&mut conn, &to_28, 1, 28).expect("reach generation 28");
    conn.execute_batch(RUNTIME_DDL_28)
        .expect("the generation-28 open's DDL");
    conn.execute_batch(&format!(
        "INSERT INTO runner_journal (journal_seq, recorded_at_ns, recorded_json)
           VALUES (1, 100, '{{}}');
         INSERT INTO truth_checkpoint_header (id, tick_seq, journal_seq, epoch_tick_seq,
           semantic_config_hash, captured_at_ns, delivery_watermark, lane_count, header_json,
           header_digest)
           VALUES (1, 1, 1, 1, '{HASH_A}', 100, 1, 0, '{{}}', '{HASH_B}');
         INSERT INTO alerts (alert_id, fingerprint, severity, incident_id, first_seen_ns,
           last_seen_ns, count, state, evidence_json)
           VALUES ('ALERT-1', 'fp-1', 'WARN', NULL, 100, 200, 3, 'OPEN', '{{}}');
         INSERT INTO execution_accounts VALUES
           ('KR-CASH', 'KR', 'KRW', 0, 10000000, 7050000, 1000000, 2000000, 50000, 80000, 100000, 7),
           ('US-CASH', 'US', 'USD', 2, 1500000, 1500000, 0, 0, 0, 0, 0, 0);"
    ))
    .expect("rows in retired and kept tables");
    let positions = dump(&conn, "open_positions");
    let alerts = dump(&conn, "alerts");
    let accounts = dump(&conn, "execution_accounts");
    assert!(!positions.is_empty());
    assert_eq!(accounts.len(), 2);

    let report = migrate::apply_plan(&mut conn, &[&migrate::RUNTIME_28_TO_29], 28, 29)
        .expect("generation 28 migrates");
    assert_eq!((report.from, report.to), (28, 29));
    assert_eq!(user_version(scratch.path()), 29);
    for table in RUNTIME_RETIRED_29 {
        let present: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE tbl_name = ?1",
                [table],
                |row| row.get(0),
            )
            .expect("master");
        assert_eq!(present, 0, "{table} and its triggers and indexes are gone");
    }
    for table in NEW_TABLES_29 {
        assert_eq!(count(&conn, table), 0, "{table} starts empty");
    }
    assert_eq!(
        dump(&conn, "open_positions"),
        positions,
        "the positions are carried"
    );
    assert_eq!(dump(&conn, "alerts"), alerts, "the alerts are carried");
    // The accounts are carried verbatim, each with no restatement yet: restated_raw = 0 is the
    // last column, the twelve before it are generation 28's.
    let rebuilt = dump(&conn, "execution_accounts");
    assert_eq!(
        columns(&conn, "execution_accounts")
            .last()
            .map(String::as_str),
        Some("restated_raw")
    );
    assert_eq!(
        rebuilt
            .iter()
            .map(|row| row[..row.len() - 1].to_vec())
            .collect::<Vec<_>>(),
        accounts,
        "the accounts are carried"
    );
    assert!(
        rebuilt
            .iter()
            .all(|row| row.last() == Some(&rusqlite::types::Value::Integer(0))),
        "nothing was restated before generation 29"
    );
    assert_eq!(count(&conn, "execution_restatements"), 0);
    assert!(foreign_keys_whole(&conn), "the foreign keys are whole");

    let before = schema_objects(&conn);
    conn.execute_batch(&runtime_ddl_29())
        .expect("the generation-29 DDL runs over the migrated file");
    assert_eq!(
        schema_objects(&conn),
        before,
        "the open's DDL creates nothing the step left out"
    );
    let fresh = Scratch::new("runtime-29-fresh-keys");
    let fresh = schema_objects(&fresh_file(&fresh, &runtime_ddl_29(), 29));
    assert_eq!(
        before.keys().collect::<Vec<_>>(),
        fresh.keys().collect::<Vec<_>>(),
        "a migrated file has the objects a fresh one has"
    );
}

/// FIX-1025 B2: the 28 → 29 step takes the runner's execution cursor from the journal's newest
/// entry when it is the runner's carry, before the journal goes; the last tick's receipt loses
/// the journal and tape counts and keeps the rest. A newest entry that is no carry gives no row.
#[test]
fn runtime_generation_28_to_29_keeps_the_execution_cursor_and_the_last_receipt() {
    let receipt = r#"{"tick_seq":41,"replayed":false,"issued_seq":9,"journal_seqs":[7,8],"candidate_versions":{},"position_versions":{},"links_written":3,"links_already_recorded":0,"admitted":["i-1"],"already_registered":[],"cancels":[]}"#;
    for (newest, cursor) in [
        (
            r#"{"record":"CARRY","rule":"r","tick_seq":41,"now":{"monotonic_ns":1,"unix_ns":1},"state":{"execution_cursor":1234}}"#,
            Some(1234_i64),
        ),
        (r#"{"record":"STEP","tick_seq":41}"#, None),
    ] {
        let at_28 = Scratch::new("runtime-28-cursor");
        let mut conn = fresh_file(&at_28, RUNTIME_DDL_28, 28);
        conn.execute(
            "INSERT INTO runner_journal (journal_seq, recorded_at_ns, recorded_json) VALUES \
             (1, 90, '{\"record\":\"STEP\"}'), (2, 100, ?1)",
            [newest],
        )
        .expect("journal");
        conn.execute(
            "INSERT INTO idempotency_keys (idempotency_key, scope, request_hash, outcome, \
             created_at_ns, settled_at_ns) VALUES ('stock-host.runner.v1:last-tick', \
             'stock-host.runner.v1', ?1, ?2, 100, 100)",
            rusqlite::params![HASH_A, receipt],
        )
        .expect("receipt");
        migrate::apply_plan(&mut conn, &[&migrate::RUNTIME_28_TO_29], 28, 29)
            .expect("generation 28 migrates");
        let found: Option<(i64, i64)> = conn
            .query_row(
                "SELECT execution_cursor, committed_at_ns FROM runner_cursor WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok();
        assert_eq!(found, cursor.map(|cursor| (cursor, 100)));
        let (hash, outcome): (String, String) = conn
            .query_row(
                "SELECT request_hash, outcome FROM idempotency_keys \
                 WHERE idempotency_key = 'stock-host.runner.v1:last-tick'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("the receipt stays");
        assert_eq!(hash, HASH_A);
        let outcome: serde_json::Value = serde_json::from_str(&outcome).expect("json");
        assert_eq!(
            outcome,
            serde_json::json!({"tick_seq":41,"replayed":false,"issued_seq":9,
                "candidate_versions":{},"position_versions":{},"admitted":["i-1"],
                "already_registered":[],"cancels":[]})
        );
    }
}

/// `execution.sqlite` generation 9 as it shipped: the live files of the generation-10 DDL with
/// the frozen generation-9 copy of `execd_execution.sql` (the one file generation 10 changed).
const EXECUTION_DDL_9: &str = concat!(
    include_str!("../migrations/execution.sql"),
    include_str!("../migrations/ipc.sql"),
    include_str!("../migrations/execution_chain.sql"),
    include_str!("../migrations/frozen/execd_execution_9.sql"),
    include_str!("../migrations/ipc_retention.sql"),
    include_str!("../migrations/receipt_retention.sql"),
);

/// FIX-1025 B7: execution generation 10 is generation 9 without `execution_shadow_results`;
/// every kept object keeps its generation-9 text, and a file that came up from generation 1
/// keeps its orders, fills, reconcile rows and receipts.
#[test]
fn execution_generation_9_to_10_drops_the_shadow_results_only() {
    let at_9 = Scratch::new("execution-9-fresh");
    let mut conn = fresh_file(&at_9, EXECUTION_DDL_9, 9);
    let before = schema_objects(&conn);
    migrate::apply_plan(&mut conn, &[&migrate::EXECUTION_9_TO_10], 9, 10)
        .expect("generation 9 migrates");
    let migrated = schema_objects(&conn);
    let at_10 = Scratch::new("execution-10-fresh");
    let fresh = schema_objects(&fresh_file(&at_10, sqlite::EXECUTION_DDL, 10));
    assert_eq!(migrated, fresh, "the step lands the generation-10 schema");
    let gone: std::collections::BTreeSet<&str> = before
        .iter()
        .filter(|(key, _)| !fresh.contains_key(*key))
        .map(|((_, name), _)| name.as_str())
        .collect();
    assert_eq!(
        gone,
        std::collections::BTreeSet::from([
            "execution_shadow_results",
            "execution_shadow_results_no_delete",
            "execution_shadow_results_no_update",
        ])
    );
    for (key, (_, sql)) in &fresh {
        assert_eq!(
            before.get(key).map(|(_, sql)| sql),
            Some(sql),
            "{key:?} is generation 9's"
        );
    }

    let scratch = Scratch::new("execution-1-to-10");
    write_generation_one(scratch.path(), EXECUTION_V1, EXECUTION_ROWS);
    let mut conn = Connection::open(scratch.path()).expect("open");
    migrate::migrate(&mut conn, DbKind::Execution, 1, 9).expect("reach generation 9");
    let kept = ["orders", "fills", "execution_reconcile", "idempotency_keys"]
        .map(|table| (table, dump(&conn, table)));
    migrate::apply_plan(&mut conn, &[&migrate::EXECUTION_9_TO_10], 9, 10)
        .expect("generation 9 migrates");
    assert_eq!(user_version(scratch.path()), 10);
    for (table, rows) in kept {
        assert!(!rows.is_empty(), "{table} holds rows");
        assert_eq!(dump(&conn, table), rows, "{table} is carried");
    }
    assert!(foreign_keys_whole(&conn), "the foreign keys are whole");
    conn.execute_batch(sqlite::EXECUTION_DDL)
        .expect("the generation-10 DDL runs over the migrated file");
}
