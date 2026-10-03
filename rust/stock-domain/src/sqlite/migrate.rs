//! Atomic `PRAGMA user_version` migration for the state databases
//! (GPT-PROPOSAL-8c-0001 §4.3, `plan/S8.md` §D).
//!
//! SQLite owns `user_version` as an opaque application integer and defines no
//! migration protocol for it, so the protocol is here:
//!
//! 1. `BEGIN IMMEDIATE`;
//! 2. re-read `PRAGMA user_version` **inside** the transaction and refuse if it
//!    is no longer the generation the plan was built for;
//! 3. run every step of every migration on the path, in order, each followed by
//!    the caller's [`MigrationRepair`] for that generation step;
//! 4. `PRAGMA foreign_key_check`;
//! 5. `PRAGMA user_version = <target>`;
//! 6. `COMMIT`.
//!
//! Failure at any point rolls the whole thing back, so schema, rows **and**
//! version all stay at the old generation — never a file that claims a
//! generation it does not have. [`Transaction`](rusqlite::Transaction) rolls back
//! on drop, so an early `return` is as safe as an explicit `ROLLBACK`.
//!
//! **Only known generations move.** An unreleased generation (one that existed
//! in a working tree and was never committed) and a generation newer than this
//! build are refused with [`DomainError::SchemaMigrationUnavailable`], which is
//! the same outcome as before this module existed: the file is left exactly as
//! it is.
//!
//! IPC tables are explicit additive migration steps: their creation and the
//! version bump commit together. The historical generation-1 rewrites retain
//! their original behavior; subsequent open still applies the idempotent DDL.
//!
//! **A step whose SQL cannot carry a value repairs it in the same transaction.**
//! Some translations are only decidable from a journal the migration does not
//! interpret (`RUNTIME_ACCOUNT_FEES_6_TO_7` splits one fee column into two and
//! over-states one of them until the lot journal is read). The owner of that
//! journal supplies a [`MigrationRepair`], which runs between that step and the
//! `user_version` write, so the repaired rows and the generation that needs them
//! commit together. A repair that fails rolls the generation back with
//! everything else: the next open finds the old generation and runs the step —
//! and the repair — again. There is no window in which the file claims the new
//! generation while still holding a value the step could only guess
//! (GPT-AUTO-CHECK-0063 P0-2, IN-0023 restart parity).

use rusqlite::{Connection, Transaction, TransactionBehavior};

use crate::error::DomainError;

code_enum! {
    /// Which state database a migration path belongs to.
    ///
    /// One kind per file, because the three files version independently. The
    /// current generation of each is [`super::RUNTIME_SCHEMA_VERSION`],
    /// [`super::EXECUTION_SCHEMA_VERSION`] and
    /// [`super::HUMAN_SCHEMA_VERSION`]; quoting the numbers here would be a
    /// second place to forget to bump.
    pub enum DbKind {
        /// `data/state/runtime.sqlite` ([`super::RUNTIME_DDL`]).
        Runtime => "RUNTIME",
        /// `data/state/execution.sqlite` ([`super::EXECUTION_DDL`]).
        Execution => "EXECUTION",
        /// `data/state/human.sqlite` ([`super::HUMAN_DDL`]).
        Human => "HUMAN",
    }
}

impl DbKind {
    /// The file the single writer `writer` owns.
    ///
    /// The mapping is total and fixed (`ARCHITECTURE.md` §6): one writer, one
    /// file. It is how [`super::open_with_wal_at`] picks a migration path without
    /// taking a fourth "which schema is this" argument that a caller could set
    /// inconsistently with `ddl`.
    pub const fn for_writer(writer: super::WriterId) -> Self {
        match writer {
            super::WriterId::StockRuntime => DbKind::Runtime,
            super::WriterId::StockExecd => DbKind::Execution,
            super::WriterId::StockSurface => DbKind::Human,
        }
    }

    /// Every migration this build can apply to this file, in no particular order.
    pub const fn migrations(self) -> &'static [Migration] {
        match self {
            DbKind::Runtime => RUNTIME_MIGRATIONS,
            DbKind::Execution => EXECUTION_MIGRATIONS,
            DbKind::Human => HUMAN_MIGRATIONS,
        }
    }
}

/// One generation step: the SQL that turns a `from` file into a `to` file.
///
/// `steps` is a list of `execute_batch` units rather than one blob so that a
/// failure names the step that failed and a test can splice a failing step into
/// the middle of a real migration.
#[derive(Debug)]
pub struct Migration {
    /// Generation this migration reads.
    pub from: i64,
    /// Generation this migration writes.
    pub to: i64,
    /// SQL applied in order, each as one `execute_batch`.
    pub steps: &'static [&'static str],
}

/// What a migration did. `steps_applied == 0` means the file was already at the
/// target generation and nothing was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MigrationReport {
    /// Generation found on disk.
    pub from: i64,
    /// Generation the file is at now.
    pub to: i64,
    /// Steps executed across every migration on the path.
    pub steps_applied: usize,
    /// Rows inserted by the table rewrites (`sqlite3_total_changes` delta).
    ///
    /// `DROP TABLE` does not report row changes, so this counts copies, not
    /// deletions.
    pub rows_rewritten: u64,
}

/// `writer_lease` seconds → nanoseconds.
///
/// `migrations/lease.sql` is applied to all three files *before* their own DDL
/// and is not versioned by a constant of its own, so its generation is the
/// generation of the file it lives in. Generation 1 stored `acquired_at_unix_s`
/// / `heartbeat_unix_s`; the current file stores `*_ns` with a `>= 0` CHECK
/// (GPT-REPLY-8c-0002 Decision 3 — a whole-second column cannot represent the
/// 29.999 / 30.000 / 30.001 boundary at all).
///
/// This is **step 1 of every generation-1 migration**, and it is why the
/// migration runs before the lease is claimed rather than after: `read_lease`
/// selects `heartbeat_ns`, so on an unmigrated generation-1 file the lease
/// cannot be read, let alone claimed. See [`super::open_with_wal_at`].
///
/// A second multiplied past `i64` becomes a REAL, which a STRICT INTEGER column
/// refuses; a negative second fails the `>= 0` CHECK. Both abort the migration
/// rather than storing a wrong instant.
const LEASE_1_TO_NS: &str = "\
CREATE TABLE writer_lease_migrated (
  lease_id        TEXT    NOT NULL PRIMARY KEY,
  writer          TEXT    NOT NULL
                    CHECK (writer IN ('STOCK_RUNTIME', 'STOCK_EXECD', 'STOCK_SURFACE')),
  pid             INTEGER NOT NULL,
  lease_token     INTEGER NOT NULL,
  acquired_at_ns  INTEGER NOT NULL CHECK (acquired_at_ns >= 0),
  heartbeat_ns    INTEGER NOT NULL CHECK (heartbeat_ns >= 0)
) STRICT;
INSERT INTO writer_lease_migrated
  (lease_id, writer, pid, lease_token, acquired_at_ns, heartbeat_ns)
  SELECT lease_id, writer, pid, lease_token,
         acquired_at_unix_s * 1000000000,
         heartbeat_unix_s * 1000000000
  FROM writer_lease;
DROP TABLE writer_lease;
ALTER TABLE writer_lease_migrated RENAME TO writer_lease;
";

/// `open_orders.state` gains `PENDING_CANCEL` (owner decision GPT-REPLY-8c-0002
/// Decision 1).
///
/// Purely widening: every generation-1 value is still legal, so the rows are
/// copied column for column with no translation. The rewrite exists only because
/// SQLite `ALTER TABLE` cannot change a `CHECK`.
const RUNTIME_OPEN_ORDERS_1_TO_3: &str = "\
CREATE TABLE open_orders_migrated (
  intent_id         TEXT    NOT NULL PRIMARY KEY,
  idempotency_key   TEXT    NOT NULL UNIQUE,
  account_id        TEXT    NOT NULL,
  instrument_id     TEXT    NOT NULL,
  side              TEXT    NOT NULL CHECK (side IN ('BUY', 'SELL')),
  order_kind        TEXT    NOT NULL CHECK (order_kind IN ('MARKET', 'LIMIT')),
  qty_raw           INTEGER NOT NULL,
  qty_scale         INTEGER NOT NULL,
  limit_price_raw   INTEGER,
  price_scale       INTEGER NOT NULL,
  state             TEXT    NOT NULL CHECK (state IN (
                      'INTENT', 'PREFLIGHT', 'SUBMITTED', 'ACK', 'PARTIAL',
                      'PENDING_CANCEL', 'FILLED', 'CANCELLED', 'REJECTED',
                      'UNKNOWN_RECOVERY')),
  scenario_id       TEXT    NOT NULL,
  scenario_revision INTEGER NOT NULL,
  rung_id           TEXT,
  created_at_ns     INTEGER NOT NULL,
  updated_at_ns     INTEGER NOT NULL
) STRICT;
INSERT INTO open_orders_migrated
  (intent_id, idempotency_key, account_id, instrument_id, side, order_kind,
   qty_raw, qty_scale, limit_price_raw, price_scale, state, scenario_id,
   scenario_revision, rung_id, created_at_ns, updated_at_ns)
  SELECT intent_id, idempotency_key, account_id, instrument_id, side, order_kind,
         qty_raw, qty_scale, limit_price_raw, price_scale, state, scenario_id,
         scenario_revision, rung_id, created_at_ns, updated_at_ns
  FROM open_orders;
DROP TABLE open_orders;
ALTER TABLE open_orders_migrated RENAME TO open_orders;
CREATE INDEX IF NOT EXISTS ix_open_orders_account_state
  ON open_orders (account_id, state);
";

/// Refuses a generation-1 `capital_reservations` row whose `state` has no
/// generation-3 meaning, **before** anything is rewritten.
///
/// Generation 1 constrained `state` to `RESERVED / CONSUMED / RELEASED /
/// EXPIRED`. Three of those carry over (see
/// [`RUNTIME_CAPITAL_RESERVATIONS_1_TO_3`]); `RESERVED` does not. It spans
/// `REQUESTED`, `PREPARED`, `SUBMITTING` and `BROKER_ACK` and says nothing about
/// which of them a row is in, so picking one would be inventing a fact about
/// live capital. Such a row needs a human to decide it from the order it backs.
///
/// The refusal is a named CHECK so the SQLite error carries the rule instead of
/// `NOT NULL constraint failed`: the `SELECT` produces a row only when an
/// undecidable row exists, and that row fails the constraint by construction.
const RUNTIME_CAPITAL_GUARD_1_TO_3: &str = "\
CREATE TABLE capital_reservations_migration_guard (
  undecidable TEXT NOT NULL
    CONSTRAINT \"capital_reservations.state = 'RESERVED' spans REQUESTED/PREPARED/SUBMITTING/BROKER_ACK and cannot be migrated automatically\"
    CHECK (undecidable IS NULL)
) STRICT;
INSERT INTO capital_reservations_migration_guard (undecidable)
  SELECT reservation_id FROM capital_reservations WHERE state = 'RESERVED' LIMIT 1;
DROP TABLE capital_reservations_migration_guard;
";

/// `capital_reservations` gains `reservation_class` and a new `state` vocabulary
/// (owner decision GPT-REPLY-8c-0002 Decision 2).
///
/// **Class.** Generation 1 had no class column and every reservation deducted
/// cash, so each carried-over row becomes `HARD_RESERVED`. That is the
/// conservative direction — it can only over-state how much cash was locked,
/// never under-state it — and it is also inert here, because available cash is
/// read as "`HARD_RESERVED` in a live state" and the only `state` values that
/// survive this migration are terminal.
///
/// **State.** The mapping is decidable only because the undecidable value is
/// refused first ([`RUNTIME_CAPITAL_GUARD_1_TO_3`]):
///
/// | generation 1 | generation 3 | why |
/// |---|---|---|
/// | `CONSUMED` | `COMMITTED` | the capital was deployed into a position; both are that single terminal |
/// | `RELEASED` | `RELEASED` | same word, same terminal: the capital was given back |
/// | `EXPIRED` | `EXPIRED` | same word, same terminal: the TTL elapsed unclaimed |
/// | `RESERVED` | — | refused by the guard step |
///
/// `CASE` has no `ELSE`, so any other stored string — a value written by a build
/// that is not generation 1 at all — becomes `NULL` and fails `NOT NULL`. There
/// is no default branch and no silent translation.
const RUNTIME_CAPITAL_RESERVATIONS_1_TO_3: &str = "\
CREATE TABLE capital_reservations_migrated (
  reservation_id    TEXT    NOT NULL PRIMARY KEY,
  account_id        TEXT    NOT NULL,
  strategy_id       TEXT    NOT NULL,
  scenario_id       TEXT    NOT NULL,
  scenario_revision INTEGER NOT NULL,
  amount_raw        INTEGER NOT NULL,
  amount_scale      INTEGER NOT NULL,
  currency          TEXT    NOT NULL,
  reservation_class TEXT    NOT NULL CHECK (reservation_class IN (
                      'HARD_RESERVED', 'CONDITIONAL_CLAIM', 'OPPORTUNISTIC')),
  state             TEXT    NOT NULL CHECK (state IN (
                      'REQUESTED', 'PREPARED', 'SUBMITTING', 'BROKER_ACK',
                      'PARTIAL', 'REJECT', 'UNKNOWN', 'COMMITTED', 'RELEASED',
                      'EXPIRED', 'RECOVERY_LOCK')),
  created_at_ns     INTEGER NOT NULL,
  expires_at_ns     INTEGER NOT NULL
) STRICT;
INSERT INTO capital_reservations_migrated
  (reservation_id, account_id, strategy_id, scenario_id, scenario_revision,
   amount_raw, amount_scale, currency, reservation_class, state,
   created_at_ns, expires_at_ns)
  SELECT reservation_id, account_id, strategy_id, scenario_id, scenario_revision,
         amount_raw, amount_scale, currency,
         'HARD_RESERVED',
         CASE state
           WHEN 'CONSUMED' THEN 'COMMITTED'
           WHEN 'RELEASED' THEN 'RELEASED'
           WHEN 'EXPIRED'  THEN 'EXPIRED'
         END,
         created_at_ns, expires_at_ns
  FROM capital_reservations;
DROP TABLE capital_reservations;
ALTER TABLE capital_reservations_migrated RENAME TO capital_reservations;
CREATE INDEX IF NOT EXISTS ix_capital_reservations_account
  ON capital_reservations (account_id, state);
CREATE INDEX IF NOT EXISTS ix_capital_reservations_class
  ON capital_reservations (reservation_class, account_id, state);
";

/// `migrations/runtime_execution.sql` **as generation 5 wrote it**.
///
/// A migration step has to produce the generation it names. The step below that
/// splits the single `fees_raw` column apart reads `fees_raw`, so if the 4 → 5
/// step kept pointing at the live [`super::RUNTIME_EXECUTION_DDL`] constant, a
/// generation-1 file would arrive at generation 6 already carrying the
/// generation-7 shape and the 6 → 7 step would fail on a column that is not
/// there. The live constant belongs to bootstrap (generation 7 today); this
/// frozen copy belongs to the path.
const RUNTIME_EXECUTION_5: &str = "\
CREATE TABLE IF NOT EXISTS execution_accounts (
  account_id TEXT NOT NULL PRIMARY KEY,
  market TEXT NOT NULL CHECK(market IN ('KR','US')),
  currency TEXT NOT NULL CHECK(currency IN ('KRW','USD')),
  scale INTEGER NOT NULL CHECK(scale BETWEEN 0 AND 18),
  opening_raw INTEGER NOT NULL CHECK(opening_raw >= 0),
  cash_raw INTEGER NOT NULL,
  reserved_raw INTEGER NOT NULL CHECK(reserved_raw >= 0),
  deployed_raw INTEGER NOT NULL CHECK(deployed_raw >= 0),
  fees_raw INTEGER NOT NULL CHECK(fees_raw >= 0),
  realized_pnl_raw INTEGER NOT NULL,
  revision INTEGER NOT NULL CHECK(revision >= 0),
  CHECK(opening_raw = cash_raw + reserved_raw + deployed_raw + fees_raw - realized_pnl_raw)
) STRICT;
CREATE TABLE IF NOT EXISTS execution_reservations (
  intent_id TEXT NOT NULL PRIMARY KEY REFERENCES execution_intents(intent_id),
  reservation_json TEXT NOT NULL CHECK(json_valid(reservation_json)),
  fee_reserved_raw INTEGER NOT NULL CHECK(fee_reserved_raw >= 0)
) STRICT;
CREATE TABLE IF NOT EXISTS execution_lot_events (
  causal_seq INTEGER PRIMARY KEY AUTOINCREMENT,
  account_id TEXT NOT NULL,
  instrument_id TEXT NOT NULL,
  fill_id TEXT NOT NULL,
  allocator_json TEXT NOT NULL CHECK(json_valid(allocator_json)),
  price_raw INTEGER NOT NULL,
  price_scale INTEGER NOT NULL,
  UNIQUE(account_id, fill_id)
) STRICT;
CREATE INDEX IF NOT EXISTS ix_execution_lot_events_book
  ON execution_lot_events(account_id, instrument_id, causal_seq);
";

/// `open_positions` gains the monotone `state_revision`
/// (`GPT-AUTO-CHECK-0056` P0-3).
///
/// Purely additive, so `ALTER TABLE ... ADD COLUMN` carries the rows: every
/// existing position starts at revision 1 and its next authoritative mutation
/// moves it to 2. The `open_positions_revision_is_monotone` trigger is created
/// by `migrations/runtime.sql`, which [`super::open_with_wal_at`] applies after
/// this migration commits.
const RUNTIME_POSITION_REVISION_6_TO_7: &str = "\
ALTER TABLE open_positions
  ADD COLUMN state_revision INTEGER NOT NULL DEFAULT 1 CHECK (state_revision > 0);
";

/// `execution_accounts.fees_raw` splits into `open_fee_basis_raw` (conservation)
/// and `accrued_fee_raw` (reporting) — `GPT-AUTO-CHECK-0056` P1-1.
///
/// Generation 6 carried one column and spent it twice: `revalue_account` added
/// `lot.realized_pnl()`, which `reduce_lot` had already computed net of the
/// released entry fee and the exit fee, and then subtracted the cumulative
/// `lot.accrued_fee()` from cash again. Both meanings are recovered here:
///
/// | generation 6 | generation 7 | why |
/// |---|---|---|
/// | `fees_raw` | `accrued_fee_raw` | the stored value *is* the cumulative total; this is exact for every row |
/// | `fees_raw` | `open_fee_basis_raw` | exact for an account that has never reduced a lot, and an over-statement for one that has |
///
/// The over-statement is the safe direction — an over-stated fee basis
/// under-states cash, and cash is read to refuse new risk (`reserve`), so it can
/// only refuse more — and **it never reaches a committed generation-7 file**:
/// `stock_host`'s `DurableExecution::open` passes a [`MigrationRepair`] that
/// restates every account's derived columns from `execution_lot_events`, the
/// authority for both fee terms, and [`apply`] runs it after this step and
/// before `PRAGMA user_version = 7`. The restated rows and the generation that
/// requires them therefore commit together, so no crash can leave the guessed
/// basis behind a version number that says the repair already happened
/// (GPT-AUTO-CHECK-0063 P0-2). Carrying `cash_raw` verbatim is what makes the
/// row satisfy the new identity the moment it is written, because the identity
/// has the same shape.
const RUNTIME_ACCOUNT_FEES_6_TO_7: &str = "\
CREATE TABLE execution_accounts_migrated (
  account_id TEXT NOT NULL PRIMARY KEY,
  market TEXT NOT NULL CHECK(market IN ('KR','US')),
  currency TEXT NOT NULL CHECK(currency IN ('KRW','USD')),
  scale INTEGER NOT NULL CHECK(scale BETWEEN 0 AND 18),
  opening_raw INTEGER NOT NULL CHECK(opening_raw >= 0),
  cash_raw INTEGER NOT NULL,
  reserved_raw INTEGER NOT NULL CHECK(reserved_raw >= 0),
  deployed_raw INTEGER NOT NULL CHECK(deployed_raw >= 0),
  open_fee_basis_raw INTEGER NOT NULL CHECK(open_fee_basis_raw >= 0),
  accrued_fee_raw INTEGER NOT NULL CHECK(accrued_fee_raw >= 0),
  realized_pnl_raw INTEGER NOT NULL,
  revision INTEGER NOT NULL CHECK(revision >= 0),
  CHECK(open_fee_basis_raw <= accrued_fee_raw),
  CHECK(opening_raw = cash_raw + reserved_raw + deployed_raw + open_fee_basis_raw
                      - realized_pnl_raw)
) STRICT;
INSERT INTO execution_accounts_migrated
  (account_id, market, currency, scale, opening_raw, cash_raw, reserved_raw,
   deployed_raw, open_fee_basis_raw, accrued_fee_raw, realized_pnl_raw, revision)
  SELECT account_id, market, currency, scale, opening_raw, cash_raw, reserved_raw,
         deployed_raw, fees_raw, fees_raw, realized_pnl_raw, revision
  FROM execution_accounts;
DROP TABLE execution_accounts;
ALTER TABLE execution_accounts_migrated RENAME TO execution_accounts;
";

/// `orders.state` gains `PENDING_CANCEL` (owner decision GPT-REPLY-8c-0002
/// Decision 1).
///
/// `fills.order_id` references `orders`, which is why [`migrate`] runs with
/// `foreign_keys = OFF` and checks `PRAGMA foreign_key_check` before it commits:
/// with enforcement on, `DROP TABLE orders` would be refused while fills exist,
/// and renaming `orders` out of the way first would silently re-point the
/// `fills` foreign key at the renamed table.
const EXECUTION_ORDERS_1_TO_2: &str = "\
CREATE TABLE orders_migrated (
  order_id          TEXT    NOT NULL PRIMARY KEY,
  broker_order_id   TEXT,
  intent_id         TEXT    NOT NULL,
  idempotency_key   TEXT    NOT NULL UNIQUE,
  account_id        TEXT    NOT NULL,
  market            TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  instrument_id     TEXT    NOT NULL,
  side              TEXT    NOT NULL CHECK (side IN ('BUY', 'SELL')),
  order_kind        TEXT    NOT NULL CHECK (order_kind IN ('MARKET', 'LIMIT')),
  qty_raw           INTEGER NOT NULL,
  qty_scale         INTEGER NOT NULL,
  limit_price_raw   INTEGER,
  price_scale       INTEGER NOT NULL,
  filled_qty_raw    INTEGER NOT NULL,
  state             TEXT    NOT NULL CHECK (state IN (
                      'INTENT', 'PREFLIGHT', 'SUBMITTED', 'ACK', 'PARTIAL',
                      'PENDING_CANCEL', 'FILLED', 'CANCELLED', 'REJECTED',
                      'UNKNOWN_RECOVERY')),
  execution_mode    TEXT    NOT NULL CHECK (execution_mode IN (
                      'REPLAY', 'SHADOW', 'LIVE_DRY_RUN', 'LIMITED_LIVE', 'PRODUCTION_LIVE')),
  scenario_id       TEXT    NOT NULL,
  scenario_revision INTEGER NOT NULL,
  rung_id           TEXT,
  submitted_at_ns   INTEGER,
  updated_at_ns     INTEGER NOT NULL
) STRICT;
INSERT INTO orders_migrated
  (order_id, broker_order_id, intent_id, idempotency_key, account_id, market,
   instrument_id, side, order_kind, qty_raw, qty_scale, limit_price_raw,
   price_scale, filled_qty_raw, state, execution_mode, scenario_id,
   scenario_revision, rung_id, submitted_at_ns, updated_at_ns)
  SELECT order_id, broker_order_id, intent_id, idempotency_key, account_id, market,
         instrument_id, side, order_kind, qty_raw, qty_scale, limit_price_raw,
         price_scale, filled_qty_raw, state, execution_mode, scenario_id,
         scenario_revision, rung_id, submitted_at_ns, updated_at_ns
  FROM orders;
DROP TABLE orders;
ALTER TABLE orders_migrated RENAME TO orders;
CREATE INDEX IF NOT EXISTS ix_orders_state ON orders (state, account_id);
CREATE INDEX IF NOT EXISTS ix_orders_broker_id ON orders (broker_order_id);
";

/// `migrations/execd_execution.sql` **as generation 4 wrote it**.
///
/// Same rule as [`RUNTIME_EXECUTION_5`]: a step has to produce the generation it
/// names. Generation 5 adds `execution_shadow_results` to the same file, so a
/// 3 → 4 step pointing at the live [`super::EXECD_EXECUTION_DDL`] constant would
/// land a generation-3 file on generation 4 already carrying the generation-5
/// table, and the 4 → 5 step would then be a no-op that claims to have added it.
/// The live constant belongs to bootstrap (generation 5 today); this frozen copy
/// belongs to the path.
const EXECD_EXECUTION_4: &str = "\
CREATE TABLE IF NOT EXISTS execution_would_submits (
  intent_id TEXT NOT NULL PRIMARY KEY REFERENCES execution_intents(intent_id),
  payload_json TEXT NOT NULL CHECK(json_valid(payload_json)),
  payload_hash TEXT NOT NULL,
  mode TEXT NOT NULL CHECK(mode IN ('REPLAY','SHADOW','LIVE_DRY_RUN')),
  created_at_ns INTEGER NOT NULL,
  real_submit_count INTEGER NOT NULL CHECK(real_submit_count = 0)
) STRICT;
";

/// `runtime_heartbeat` gains `phase` (generation 10).
///
/// Additive: the rows a generation-9 file could hold take the `'UNKNOWN'`
/// default — generation 9 had the table and no writer, so there are none in a
/// real file, and a row planted by hand is labelled as the unstated phase it
/// is rather than given one. `migrations/runtime.sql` declares the same column
/// for a file created at generation 10.
const RUNTIME_HEARTBEAT_PHASE_9_TO_10: &str = "\
ALTER TABLE runtime_heartbeat
  ADD COLUMN phase TEXT NOT NULL DEFAULT 'UNKNOWN' CHECK (phase IN (
    'STARTING', 'RECOVERING', 'READY', 'DEGRADED', 'DRAINING', 'STOPPED', 'UNKNOWN'));
";

/// `runtime.sqlite` generation 1 → 15.
///
/// Generation 2 is skipped because no generation-2 file can exist: it added the
/// registry tables and lived in a working tree only — `git` has generation 1
/// (commit `54812cd8`) and generation 3 (current), never 2. The registry tables
/// themselves need no step, because they are additive and
/// `migrations/registry.sql` creates them with `IF NOT EXISTS` on every open; so
/// does the `open_positions_pin_is_immutable` trigger.
pub const RUNTIME_MIGRATIONS: &[Migration] = &[
    Migration {
        from: 1,
        to: 3,
        steps: &[
            LEASE_1_TO_NS,
            RUNTIME_OPEN_ORDERS_1_TO_3,
            RUNTIME_CAPITAL_GUARD_1_TO_3,
            RUNTIME_CAPITAL_RESERVATIONS_1_TO_3,
        ],
    },
    Migration {
        from: 3,
        to: 4,
        steps: &[super::IPC_DDL],
    },
    Migration {
        from: 4,
        to: 5,
        steps: &[
            super::EXECUTION_CHAIN_DDL,
            RUNTIME_EXECUTION_5,
            super::RUNTIME_CONTROL_DDL,
        ],
    },
    Migration {
        from: 5,
        to: 6,
        steps: &[super::OBSERVABILITY_DDL],
    },
    Migration {
        from: 6,
        to: 7,
        steps: &[
            RUNTIME_POSITION_REVISION_6_TO_7,
            RUNTIME_ACCOUNT_FEES_6_TO_7,
            // Additive, `IF NOT EXISTS` throughout: the terminal-resolution
            // table joins the control schema the generation-5 step installed.
            super::RUNTIME_CONTROL_DDL,
        ],
    },
    // Additive: the research evidence tables have no generation-7 predecessor
    // to translate, so the step is the DDL that names generation 8 itself.
    Migration {
        from: 7,
        to: 8,
        steps: &[super::RESEARCH_DDL],
    },
    // Additive in the same way: the lifecycle tables have no generation-8
    // predecessor, and they start empty — no candidate, tape or position is
    // invented, and `engine_sequence` has no row, which is "nothing issued
    // yet" rather than a guessed high-water mark.
    Migration {
        from: 8,
        to: 9,
        steps: &[super::LIFECYCLE_DDL],
    },
    // The valuation tables are additive and start empty (the runner publishes
    // its first snapshot after boot); the heartbeat column is the one step
    // that touches an existing table.
    Migration {
        from: 9,
        to: 10,
        steps: &[super::VALUATION_DDL, RUNTIME_HEARTBEAT_PHASE_9_TO_10],
    },
    Migration {
        from: 10,
        to: 11,
        steps: &[super::IPC_RETENTION_DDL],
    },
    Migration {
        from: 11,
        to: 12,
        steps: &[super::TRUTH_CHECKPOINT_DDL],
    },
    // An index only; the expired receipts are pruned by their owner after the
    // open, in short chunks, never by the migration's one transaction.
    Migration {
        from: 12,
        to: 13,
        steps: &[super::RECEIPT_RETENTION_DDL],
    },
    // Additive: the counterfactual arm ledger starts empty — no arm is
    // invented for a candidate decided before the generation existed; the
    // runner labels what its bar store and lots still hold.
    Migration {
        from: 13,
        to: 14,
        steps: &[super::COUNTERFACTUAL_DDL],
    },
    // Additive: the candidate tag ledger starts empty — no tag is invented
    // for a candidate discovered before the generation existed; the runner's
    // pass records those it reaches (SESSION_PASSED when the discovery
    // session is already behind it).
    Migration {
        from: 14,
        to: 15,
        steps: &[super::CANDIDATE_TAG_DDL],
    },
];

/// `execution.sqlite` generation 1 → 7.
pub const EXECUTION_MIGRATIONS: &[Migration] = &[
    Migration {
        from: 1,
        to: 2,
        steps: &[LEASE_1_TO_NS, EXECUTION_ORDERS_1_TO_2],
    },
    Migration {
        from: 2,
        to: 3,
        steps: &[super::IPC_DDL],
    },
    Migration {
        from: 3,
        to: 4,
        steps: &[super::EXECUTION_CHAIN_DDL, EXECD_EXECUTION_4],
    },
    // Additive: `execution_shadow_results` has no generation-4 predecessor to
    // translate, so the step is the DDL that names generation 5 itself. Its
    // foreign key points at `execution_would_submits`, which the 3 → 4 step
    // created, and the new table starts empty — a migration that invented an arm
    // result would be claiming a simulation nobody ran.
    Migration {
        from: 4,
        to: 5,
        steps: &[super::EXECD_EXECUTION_DDL],
    },
    Migration {
        from: 5,
        to: 6,
        steps: &[super::IPC_RETENTION_DDL],
    },
    Migration {
        from: 6,
        to: 7,
        steps: &[super::RECEIPT_RETENTION_DDL],
    },
];

/// `human.sqlite` generation 1 → 2: the lease columns and nothing else.
///
/// `migrations/human.sql` is byte-identical across the two generations
/// (`git show 54812cd8:rust/stock-domain/migrations/human.sql` matches the
/// current file exactly), so this path exists only because the lease conversion
/// step applies to every state file. The generation number was
/// raised to 2 when that became true; without the bump a generation-1
/// `human.sqlite` would read `found == target`, skip the migration and then fail
/// on `no such column: heartbeat_ns`.
pub const HUMAN_MIGRATIONS: &[Migration] = &[
    Migration {
        from: 1,
        to: 2,
        steps: &[LEASE_1_TO_NS],
    },
    Migration {
        from: 2,
        to: 3,
        steps: &[super::HUMAN_CONTROL_DDL],
    },
];

/// Migrations that lead from `found` to `target`, or `None` if this build knows
/// no such path.
///
/// Each step must start where the previous one ended and none may overshoot
/// `target`, so a path is either exact or absent — there is no "closest"
/// generation.
fn path(kind: DbKind, found: i64, target: i64) -> Option<Vec<&'static Migration>> {
    let known = kind.migrations();
    let mut chain = Vec::new();
    let mut at = found;
    while at != target {
        let next = known
            .iter()
            .find(|migration| migration.from == at && migration.to <= target)?;
        chain.push(next);
        at = next.to;
        if chain.len() > known.len() {
            // A cycle in the table; refuse rather than loop.
            return None;
        }
    }
    Some(chain)
}

/// Why `found` cannot be migrated to `target`, in words the operator can act on.
fn refusal_reason(kind: DbKind, found: i64, target: i64) -> String {
    if found > target {
        return format!(
            "generation {found} is newer than this build's generation {target}; \
             a newer file is never opened by an older build"
        );
    }
    match (kind, found) {
        (DbKind::Runtime, 2) => "generation 2 of runtime.sqlite is an unreleased generation: it \
             existed only in a working tree and was never committed, so no file \
             can be of that generation and no migration is written for it"
            .to_owned(),
        _ => format!("this build has no migration from generation {found} to generation {target}"),
    }
}

/// A restatement that must become visible with the generation that needs it.
///
/// Called once per [`Migration`] on the path, **inside** the migration
/// transaction: after that migration's steps have run and before
/// `PRAGMA user_version` is written. The arguments are the migration
/// transaction, the generation the step read (`from`) and the generation it
/// wrote (`to`), so one closure can serve a whole path and act only on the step
/// it owns.
///
/// Returning `Err` aborts the migration exactly as a failing step does: schema,
/// rows and `user_version` all stay at the old generation and the next open
/// tries again. That is what makes a repair crash-safe — a process that dies
/// mid-repair leaves an uncommitted transaction, which is the same outcome.
///
/// The transaction is handed over as a borrow and must not be committed,
/// rolled back or reused after the call: it belongs to [`apply`].
pub type MigrationRepair<'a> =
    &'a mut dyn FnMut(&Transaction<'_>, i64, i64) -> Result<(), DomainError>;

/// A path whose steps need no data the SQL cannot carry.
fn no_repair(_tx: &Transaction<'_>, _from: i64, _to: i64) -> Result<(), DomainError> {
    Ok(())
}

/// Migrates an open state database from `found` to `target`, atomically.
///
/// `found` is the `PRAGMA user_version` the caller read. It is re-read inside the
/// transaction and a change between the two reads is
/// [`DomainError::SchemaVersionMismatch`] — someone else migrated the file while
/// we were deciding what to do, and their steps are not ours to redo.
///
/// `found == target` is a no-op that reports `steps_applied: 0`, so calling this
/// on an already-current file is safe and costs one `BEGIN IMMEDIATE`-free read.
///
/// Returns [`DomainError::SchemaMigrationUnavailable`] — and touches nothing —
/// when there is no known path.
///
/// **Foreign keys are off for the duration.** A table rewrite drops and recreates
/// the table, which an enforced foreign key refuses; SQLite's own recipe is to
/// disable enforcement around the transaction (the pragma is a no-op *inside*
/// one) and to run `PRAGMA foreign_key_check` before committing, which is what
/// happens here. Enforcement is restored on both the success and the failure
/// path.
pub fn migrate(
    conn: &mut Connection,
    kind: DbKind,
    found: i64,
    target: i64,
) -> Result<MigrationReport, DomainError> {
    migrate_repairing(conn, kind, found, target, &mut no_repair)
}

/// [`migrate`] with a [`MigrationRepair`] the caller runs inside the migration
/// transaction.
///
/// The repair is what a migration step cannot express in SQL: a value that is
/// only decidable from a journal this crate does not interpret. Running it here
/// rather than after the open is the whole point — the generation number and the
/// rows it describes commit once, together or not at all.
pub fn migrate_repairing(
    conn: &mut Connection,
    kind: DbKind,
    found: i64,
    target: i64,
    repair: MigrationRepair<'_>,
) -> Result<MigrationReport, DomainError> {
    if found == target {
        return Ok(MigrationReport {
            from: found,
            to: target,
            steps_applied: 0,
            rows_rewritten: 0,
        });
    }

    let plan =
        path(kind, found, target).ok_or_else(|| DomainError::SchemaMigrationUnavailable {
            found,
            expected: target,
            reason: refusal_reason(kind, found, target),
        })?;

    apply_plan_repairing(conn, &plan, found, target, repair)
}

/// Applies an explicitly supplied plan, with the atomicity [`migrate`] promises.
///
/// [`migrate`] *is* this function with the plan looked up from [`DbKind`]. It is
/// separate because the property GPT-PROPOSAL-8c-0001 §4.3 asks to pin — a
/// failure leaves schema, data **and** version at the old generation — can only
/// be observed on a plan that fails partway through, on this exact rusqlite /
/// SQLite build. Production code calls [`migrate`]: a plan that is not in the
/// tables above is not a generation this build knows about.
pub fn apply_plan(
    conn: &mut Connection,
    plan: &[&Migration],
    found: i64,
    target: i64,
) -> Result<MigrationReport, DomainError> {
    apply_plan_repairing(conn, plan, found, target, &mut no_repair)
}

/// [`apply_plan`] with a [`MigrationRepair`], as [`migrate_repairing`] is to
/// [`migrate`].
pub fn apply_plan_repairing(
    conn: &mut Connection,
    plan: &[&Migration],
    found: i64,
    target: i64,
    repair: MigrationRepair<'_>,
) -> Result<MigrationReport, DomainError> {
    conn.pragma_update(None, "foreign_keys", "OFF")?;
    let outcome = apply(conn, found, target, plan, repair);
    let restored = conn.pragma_update(None, "foreign_keys", "ON");
    // A failed migration is the more important fact; the restore error is only
    // reported when there is nothing else to report.
    let report = outcome?;
    restored?;
    Ok(report)
}

/// Body of [`apply_plan_repairing`], with foreign-key enforcement already
/// disabled.
fn apply(
    conn: &mut Connection,
    found: i64,
    target: i64,
    plan: &[&Migration],
    repair: MigrationRepair<'_>,
) -> Result<MigrationReport, DomainError> {
    let before = conn.total_changes();

    let steps_applied = {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let on_disk: i64 = tx.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if on_disk != found {
            // `tx` rolls back on drop: nothing has been written yet anyway.
            return Err(DomainError::SchemaVersionMismatch {
                found: on_disk,
                expected: found,
            });
        }

        let mut applied = 0usize;
        for migration in plan {
            for step in migration.steps {
                tx.execute_batch(step)?;
                applied += 1;
            }
            // Inside the transaction, before the version moves: whatever this
            // step could not carry is restated now or not at all.
            repair(&tx, migration.from, migration.to)?;
        }

        let violations: i64 =
            tx.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
                row.get(0)
            })?;
        if violations != 0 {
            return Err(DomainError::Sqlite(format!(
                "migration {found} -> {target} left {violations} foreign key violations; \
                 rolled back"
            )));
        }

        // `user_version` takes no bound parameter; `target` is an i64.
        tx.execute_batch(&format!("PRAGMA user_version = {target}"))?;
        tx.commit()?;
        applied
    };

    Ok(MigrationReport {
        from: found,
        to: target,
        steps_applied,
        rows_rewritten: conn.total_changes().saturating_sub(before),
    })
}
