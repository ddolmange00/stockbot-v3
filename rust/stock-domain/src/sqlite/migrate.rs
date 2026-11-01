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

/// `migrations/execd_execution.sql` **as generation 5 wrote it**, byte for byte.
///
/// The 4 → 5 step used to point at the live [`super::EXECD_EXECUTION_DDL`]
/// constant. Generation 8 adds `execution_broker_submits` to that file, so the
/// live constant would land a generation-4 file on generation 5 already carrying
/// a generation-8 table; this frozen copy is what generation 5 was. Its
/// `execution_would_submits` statement is `IF NOT EXISTS` and a no-op on a
/// generation-4 file, which already has the table from [`EXECD_EXECUTION_4`].
const EXECD_EXECUTION_5: &str = "\
CREATE TABLE IF NOT EXISTS execution_would_submits (
  intent_id TEXT NOT NULL PRIMARY KEY REFERENCES execution_intents(intent_id),
  payload_json TEXT NOT NULL CHECK(json_valid(payload_json)),
  payload_hash TEXT NOT NULL,
  mode TEXT NOT NULL CHECK(mode IN ('REPLAY','SHADOW','LIVE_DRY_RUN')),
  created_at_ns INTEGER NOT NULL,
  real_submit_count INTEGER NOT NULL CHECK(real_submit_count = 0)
) STRICT;

-- The IMP-80 §9/§13 three-arm ShadowTradeResult, durable (user_version 5).
--
-- Before this table the REALISTIC arm reached the ledger only as the OrderEvent
-- fills it produced, and the IDEAL and STRESSED arms lived in the adapter's own
-- memory, so a restart destroyed the execution-quality evidence §8 calibration
-- and §9 promotion read. This table is the authority; an adapter's in-memory
-- triple is a projection of it.
--
-- Append-only, for the reason execution_events is: an arm result is a
-- measurement of one simulation of one intent against one tape. A second,
-- different answer for the same (intent_id, arm) is a different simulation, not
-- a correction of this one. A re-drive on the same evidence finds byte-identical
-- rows and keeps them; a differing one is refused by the writer.
--
-- intent_id references execution_would_submits, not execution_intents: the
-- payload row is written before simulate is ever reached, so an arm result whose
-- payload is absent did not come from this chain.
CREATE TABLE IF NOT EXISTS execution_shadow_results (
  intent_id          TEXT    NOT NULL REFERENCES execution_would_submits (intent_id),
  arm                TEXT    NOT NULL CHECK (arm IN ('IDEAL', 'REALISTIC', 'STRESSED')),
  -- The arm whose fills became OrderEvents, so a consumer reads the headline
  -- without restating which arm it is. REALISTIC by IMP-80 §9; the CHECK below
  -- is what stops this column from ever disagreeing with the arm it labels.
  headline           INTEGER NOT NULL CHECK (headline IN (0, 1)),
  decision_id        TEXT    NOT NULL CHECK (length(decision_id) > 0),
  fill_model_version TEXT    NOT NULL CHECK (length(fill_model_version) > 0),
  cost_model_version TEXT    NOT NULL CHECK (length(cost_model_version) > 0),
  -- The §13 measurements, mirrored out of result_json so SQL can refuse an
  -- impossible one and a calibration query needs no JSON parser. The writer
  -- derives both from one ShadowTradeResult, so they cannot drift apart.
  filled_qty_raw     INTEGER NOT NULL CHECK (filled_qty_raw >= 0),
  -- Both NULL exactly on a zero fill: there is no price at which nothing traded,
  -- and therefore no scale to state one at either.
  avg_fill_raw       INTEGER,
  price_scale        INTEGER CHECK (price_scale IS NULL OR price_scale BETWEEN 0 AND 18),
  fees_raw           INTEGER NOT NULL CHECK (fees_raw >= 0),
  pnl_raw            INTEGER NOT NULL,
  mfe_raw            INTEGER NOT NULL CHECK (mfe_raw >= 0),
  mae_raw            INTEGER NOT NULL CHECK (mae_raw <= 0),
  money_scale        INTEGER NOT NULL CHECK (money_scale BETWEEN 0 AND 18),
  precision_tier     TEXT    NOT NULL
                       CHECK (precision_tier IN ('QUOTE', 'TRADE_ONLY', 'BAR_ONLY')),
  result_json        TEXT    NOT NULL CHECK (json_valid(result_json)),
  -- The instant the arms were priced at: the submission instant preflight
  -- recorded, which is what the fill models were handed.
  simulated_at_ns    INTEGER NOT NULL CHECK (simulated_at_ns >= 0),
  -- sha256 over the whole MarketPath the three arms were priced on, field by
  -- field. Input determinism evidence: a stored result whose hash no longer
  -- reproduces was priced on evidence that has since changed.
  market_path_hash   TEXT    NOT NULL CHECK (length(market_path_hash) = 64),
  payload_hash       TEXT    NOT NULL CHECK (length(payload_hash) = 64),
  PRIMARY KEY (intent_id, arm),
  -- The ShadowTradeResult::new invariants, restated where SQL can refuse them.
  CHECK ((filled_qty_raw = 0) = (avg_fill_raw IS NULL)),
  CHECK ((avg_fill_raw IS NULL) = (price_scale IS NULL)),
  CHECK (avg_fill_raw IS NULL OR avg_fill_raw > 0),
  CHECK (filled_qty_raw > 0
         OR (fees_raw = 0 AND pnl_raw = 0 AND mfe_raw = 0 AND mae_raw = 0)),
  CHECK (pnl_raw + fees_raw BETWEEN mae_raw AND mfe_raw),
  CHECK ((arm = 'REALISTIC') = (headline = 1))
) STRICT;
CREATE TRIGGER IF NOT EXISTS execution_shadow_results_no_update
  BEFORE UPDATE ON execution_shadow_results
  BEGIN SELECT RAISE(ABORT, 'execution_shadow_results is append-only'); END;
CREATE TRIGGER IF NOT EXISTS execution_shadow_results_no_delete
  BEFORE DELETE ON execution_shadow_results
  BEGIN SELECT RAISE(ABORT, 'execution_shadow_results is append-only'); END;
";

/// `orders.execution_mode` and `execution_would_submits` admit `PAPER`
/// (generation 8).
///
/// Both are CHECK changes, which `ALTER TABLE` cannot make, so both tables are
/// rewritten the way [`EXECUTION_ORDERS_1_TO_2`] rewrites `orders`: every
/// generation-7 value is still legal, the rows are copied unchanged and only
/// the CHECKs move. `fills.order_id` references `orders` and
/// `execution_shadow_results.intent_id` references `execution_would_submits`,
/// which is why this runs with foreign keys off and a `foreign_key_check`
/// before COMMIT ([`migrate`]).
///
/// The `real_submit_count` CHECK is a *narrowing* everywhere but `PAPER`: a
/// generation-7 row could only hold 0, so every one of them satisfies the new
/// `real_submit_count >= 0 AND (mode = 'PAPER' OR real_submit_count = 0)`, and
/// a row that somehow does not is refused by the copy — the migration aborts
/// rather than carry it.
///
/// `execution_broker_submits` is not here: it is additive and comes from the
/// frozen generation-8 DDL ([`EXECD_EXECUTION_8`]), the second step of 7 → 8.
const EXECUTION_PAPER_7_TO_8: &str = "\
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
                      'REPLAY', 'SHADOW', 'LIVE_DRY_RUN', 'LIMITED_LIVE', 'PRODUCTION_LIVE',
                      'PAPER')),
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

CREATE TABLE execution_would_submits_migrated (
  intent_id TEXT NOT NULL PRIMARY KEY REFERENCES execution_intents(intent_id),
  payload_json TEXT NOT NULL CHECK(json_valid(payload_json)),
  payload_hash TEXT NOT NULL,
  mode TEXT NOT NULL CHECK(mode IN ('REPLAY','SHADOW','LIVE_DRY_RUN','PAPER')),
  created_at_ns INTEGER NOT NULL,
  real_submit_count INTEGER NOT NULL
    CHECK(real_submit_count >= 0 AND (mode = 'PAPER' OR real_submit_count = 0))
) STRICT;
INSERT INTO execution_would_submits_migrated
  (intent_id, payload_json, payload_hash, mode, created_at_ns, real_submit_count)
  SELECT intent_id, payload_json, payload_hash, mode, created_at_ns, real_submit_count
  FROM execution_would_submits;
DROP TABLE execution_would_submits;
ALTER TABLE execution_would_submits_migrated RENAME TO execution_would_submits;
";

/// `migrations/execd_execution.sql` **as generation 8 wrote it**, byte for byte
/// (`migrations/frozen/execd_execution_8.sql`).
///
/// The 7 → 8 step used to point at the live [`super::EXECD_EXECUTION_DDL`].
/// Generation 9 widens two CHECKs in that file (the live modes and the `TOSS`
/// venue), so the live constant would land a generation-7 file on generation 8
/// already admitting a live submit; this frozen copy is what generation 8 was,
/// and [`EXECUTION_LIVE_8_TO_9`] is how a file leaves it.
const EXECD_EXECUTION_8: &str = include_str!("../../migrations/frozen/execd_execution_8.sql");

/// `execution_would_submits` admits the live modes and `execution_broker_submits`
/// the live venue `TOSS` (generation 9, `plan/impl/STAGE-BOUNDARIES.md` §9-4).
///
/// Both are CHECK changes, so both tables are rebuilt the way
/// [`EXECUTION_PAPER_7_TO_8`] rebuilds them: every generation-8 value is still
/// legal and every row is copied unchanged. `real_submit_count` may exceed zero
/// on a `LIMITED_LIVE` / `PRODUCTION_LIVE` row as on a `PAPER` one, and stays
/// pinned at zero for every counterfactual mode — every generation-8 row
/// satisfies that. `execution_shadow_results.intent_id` references
/// `execution_would_submits`, which is why this runs with foreign keys off and a
/// `foreign_key_check` before COMMIT ([`migrate`]).
///
/// A rename re-parses every trigger of the schema. No trigger of another table
/// reads either rebuilt table (`git grep` of `migrations/*.sql`: only
/// `execd_execution.sql` names them), so none is dropped first; the
/// `execution_broker_submits` triggers and its partial index die with the old
/// table and come back from the live [`super::EXECD_EXECUTION_DDL`] — the second
/// step of 8 → 9, `CREATE … IF NOT EXISTS` throughout — so the step itself
/// leaves the generation-9 schema whole.
const EXECUTION_LIVE_8_TO_9: &str = "\
CREATE TABLE execution_would_submits_migrated (
  intent_id TEXT NOT NULL PRIMARY KEY REFERENCES execution_intents(intent_id),
  payload_json TEXT NOT NULL CHECK(json_valid(payload_json)),
  payload_hash TEXT NOT NULL,
  mode TEXT NOT NULL CHECK(mode IN ('REPLAY','SHADOW','LIVE_DRY_RUN','PAPER',
                                    'LIMITED_LIVE','PRODUCTION_LIVE')),
  created_at_ns INTEGER NOT NULL,
  real_submit_count INTEGER NOT NULL
    CHECK(real_submit_count >= 0
          AND (mode IN ('PAPER','LIMITED_LIVE','PRODUCTION_LIVE') OR real_submit_count = 0))
) STRICT;
INSERT INTO execution_would_submits_migrated
  (intent_id, payload_json, payload_hash, mode, created_at_ns, real_submit_count)
  SELECT intent_id, payload_json, payload_hash, mode, created_at_ns, real_submit_count
  FROM execution_would_submits;
DROP TABLE execution_would_submits;
ALTER TABLE execution_would_submits_migrated RENAME TO execution_would_submits;

CREATE TABLE execution_broker_submits_migrated (
  intent_id       TEXT    NOT NULL PRIMARY KEY REFERENCES execution_intents (intent_id),
  account_id      TEXT    NOT NULL CHECK (length(account_id) > 0),
  venue           TEXT    NOT NULL CHECK (venue IN ('KIS_PAPER', 'TOSS')),
  payload_hash    TEXT    NOT NULL CHECK (length(payload_hash) = 64),
  attempt_at_ns   INTEGER NOT NULL CHECK (attempt_at_ns >= 0),
  outcome         TEXT    NOT NULL
                    CHECK (outcome IN ('PENDING', 'ACCEPTED', 'REJECTED', 'UNKNOWN')),
  broker_order_id TEXT,
  msg_cd          TEXT,
  msg             TEXT,
  resolved_at_ns  INTEGER,
  broker_org_no   TEXT CHECK (broker_org_no IS NULL OR length(broker_org_no) > 0),
  CHECK ((outcome = 'PENDING') = (resolved_at_ns IS NULL)),
  CHECK (resolved_at_ns IS NULL OR resolved_at_ns >= attempt_at_ns),
  CHECK (outcome <> 'ACCEPTED'
         OR (broker_order_id IS NOT NULL AND length(broker_order_id) > 0)),
  CHECK (outcome NOT IN ('PENDING', 'REJECTED') OR broker_order_id IS NULL),
  CHECK (outcome NOT IN ('PENDING', 'REJECTED') OR broker_org_no IS NULL),
  CHECK (outcome <> 'PENDING' OR (msg_cd IS NULL AND msg IS NULL))
) STRICT;
INSERT INTO execution_broker_submits_migrated
  (intent_id, account_id, venue, payload_hash, attempt_at_ns, outcome,
   broker_order_id, msg_cd, msg, resolved_at_ns, broker_org_no)
  SELECT intent_id, account_id, venue, payload_hash, attempt_at_ns, outcome,
         broker_order_id, msg_cd, msg, resolved_at_ns, broker_org_no
  FROM execution_broker_submits;
DROP TABLE execution_broker_submits;
ALTER TABLE execution_broker_submits_migrated RENAME TO execution_broker_submits;
";

/// `migrations/runtime_control.sql` as generation 25 left it
/// (`migrations/frozen/runtime_control_25.sql`): the 4 → 5 and 6 → 7 steps install the control
/// schema of their day with it, so a file migrated up from them is generation 25's until the
/// 25 → 26 step widens `human_handoff_resolutions`.
const RUNTIME_CONTROL_25: &str = include_str!("../../migrations/frozen/runtime_control_25.sql");

/// `human_handoff_resolutions` admits `ISSUED` and `REFUSED`, each with a registered `code`
/// (generation 26, `plan/impl/STAGE-BOUNDARIES.md` §9-3, lead 6e 10-14): a person's order is
/// resolved when the runner issues it or refuses it.
///
/// SQLite cannot widen a CHECK in place, so the table is rebuilt in the generation-26 shape
/// (`migrations/runtime_control.sql`), every row copied as it is with no code. A rename
/// re-parses every trigger of the schema, and one that names a table the file does not have
/// fails it: `candidate_supersession_names_the_successor_package` reads `package_record`, which
/// a file migrated up from an older generation lacks until its open runs `registry.sql`, so it
/// is dropped first and left to that open (`candidate_supersession.sql`, `CREATE … IF NOT
/// EXISTS`) — re-created here, the 26 → 27 step would only have to drop it again
/// ([`RUNTIME_IPC_LIVE_26_TO_27`]). The
/// table's own triggers and index went with it and come back in the step's next DDL
/// ([`super::RUNTIME_CONTROL_DDL`]). The foreign key to `human_execution_handoffs` is checked
/// before the commit ([`migrate`]).
const RUNTIME_HANDOFF_RESOLUTIONS_25_TO_26: &str = "\
DROP TRIGGER IF EXISTS candidate_supersession_names_the_successor_package;
CREATE TABLE human_handoff_resolutions_migrated (
  command_id TEXT PRIMARY KEY REFERENCES human_execution_handoffs(command_id),
  account_id TEXT NOT NULL,
  position_id TEXT NOT NULL,
  resolution TEXT NOT NULL
    CHECK(resolution IN ('FILL','RECONCILE','EXPIRY','ISSUED','REFUSED','APPLIED')),
  cause TEXT NOT NULL,
  resolved_at_ns INTEGER NOT NULL CHECK(resolved_at_ns > 0),
  code TEXT CHECK(code IS NULL OR length(trim(code)) > 0),
  CHECK(resolution NOT IN ('ISSUED','REFUSED','APPLIED') OR code IS NOT NULL)
) STRICT;
INSERT INTO human_handoff_resolutions_migrated
  (command_id, account_id, position_id, resolution, cause, resolved_at_ns, code)
  SELECT command_id, account_id, position_id, resolution, cause, resolved_at_ns, NULL
  FROM human_handoff_resolutions;
DROP TABLE human_handoff_resolutions;
ALTER TABLE human_handoff_resolutions_migrated RENAME TO human_handoff_resolutions;
";

/// `ipc_session_state.channel` and `ipc_outbox.channel` admit `EXECUTION_LIVE`
/// (generation 27, `plan/impl/STAGE-BOUNDARIES.md` §9-5): the runtime's second
/// execution link, to the live accounts' execd.
///
/// SQLite cannot widen a CHECK in place, so both tables are rebuilt in the
/// generation-27 shape (`migrations/ipc_runtime.sql`), every row copied as it
/// is. [`migrate`] runs with `foreign_keys = OFF` and checks
/// `PRAGMA foreign_key_check` before it commits: the outbox's foreign key names
/// `ipc_session_state`, which is dropped and renamed into place under it. No
/// trigger reads either table; the two indexes on `ipc_outbox` went with the
/// old table and the step's DDL ([`super::IPC_RUNTIME_DDL`],
/// [`super::IPC_RETENTION_DDL`]) creates them again.
///
/// The renames re-parse every trigger of the schema, so the step must not depend on a trigger
/// whose table the file may lack. `candidate_supersession_names_the_successor_package` reads
/// `package_record`, which no step creates (`registry.sql` is the open's, see
/// [`RUNTIME_MIGRATIONS`]), yet the 16 → 17 and 21 → 22 steps create the trigger whether the
/// table is there or not. The 25 → 26 step drops it, but this step does not lean on that: it
/// drops it first itself (`IF EXISTS`, a no-op on the 25 → 27 path) and leaves it to the open
/// (`candidate_supersession.sql`, `CREATE … IF NOT EXISTS`), as the 25 → 26 step does. It is the
/// only trigger of `migrations/*.sql` naming a registry table (`git grep package_record`:
/// `candidate_supersession.sql` alone), and nothing writes the file before an open's DDL has
/// run.
const RUNTIME_IPC_LIVE_26_TO_27: &str = "\
DROP TRIGGER IF EXISTS candidate_supersession_names_the_successor_package;
CREATE TABLE ipc_session_state_migrated (
  channel           TEXT NOT NULL PRIMARY KEY
                      CHECK (channel IN ('EXECUTION', 'EXECUTION_LIVE', 'TELEMETRY')),
  session_id        TEXT NOT NULL CHECK (length(trim(session_id)) > 0),
  last_sent_seq     BLOB NOT NULL CHECK (length(last_sent_seq) = 8),
  last_acked_seq    BLOB NOT NULL CHECK (length(last_acked_seq) = 8),
  peer_last_acked   BLOB NOT NULL CHECK (length(peer_last_acked) = 8),
  last_received_seq BLOB NOT NULL CHECK (length(last_received_seq) = 8),
  updated_at_ns     INTEGER NOT NULL CHECK (updated_at_ns >= 0),
  UNIQUE (channel, session_id),
  CHECK (peer_last_acked <= last_sent_seq),
  CHECK (last_acked_seq <= last_received_seq)
) STRICT;
INSERT INTO ipc_session_state_migrated
  (channel, session_id, last_sent_seq, last_acked_seq, peer_last_acked, last_received_seq,
   updated_at_ns)
  SELECT channel, session_id, last_sent_seq, last_acked_seq, peer_last_acked, last_received_seq,
         updated_at_ns
  FROM ipc_session_state;

CREATE TABLE ipc_outbox_migrated (
  channel       TEXT NOT NULL
                  CHECK (channel IN ('EXECUTION', 'EXECUTION_LIVE', 'TELEMETRY')),
  session_id    TEXT NOT NULL CHECK (length(trim(session_id)) > 0),
  seq           BLOB NOT NULL CHECK (length(seq) = 8 AND seq > X'0000000000000000'),
  frame         BLOB NOT NULL,
  created_at_ns INTEGER NOT NULL CHECK (created_at_ns >= 0),
  acked_at_ns   INTEGER CHECK (acked_at_ns >= 0),
  PRIMARY KEY (channel, session_id, seq),
  FOREIGN KEY (channel, session_id) REFERENCES ipc_session_state (channel, session_id)
) STRICT;
INSERT INTO ipc_outbox_migrated
  (channel, session_id, seq, frame, created_at_ns, acked_at_ns)
  SELECT channel, session_id, seq, frame, created_at_ns, acked_at_ns
  FROM ipc_outbox;

DROP TABLE ipc_outbox;
DROP TABLE ipc_session_state;
ALTER TABLE ipc_session_state_migrated RENAME TO ipc_session_state;
ALTER TABLE ipc_outbox_migrated RENAME TO ipc_outbox;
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

/// `runtime_heartbeat.execution_mode` admits `PAPER` (generation 16).
///
/// SQLite cannot widen a CHECK in place, so the table is rebuilt: the
/// generation-16 shape (`migrations/runtime.sql`), every row copied as it is,
/// the old table dropped and the new one renamed in its place. Nothing else
/// references the table — no index, trigger or foreign key.
const RUNTIME_HEARTBEAT_PAPER_15_TO_16: &str = "\
CREATE TABLE runtime_heartbeat_migrated (
  writer         TEXT    NOT NULL PRIMARY KEY,
  pid            INTEGER NOT NULL,
  sequence       INTEGER NOT NULL,
  execution_mode TEXT    NOT NULL CHECK (execution_mode IN (
                   'REPLAY', 'SHADOW', 'LIVE_DRY_RUN', 'LIMITED_LIVE', 'PRODUCTION_LIVE',
                   'PAPER')),
  sent_at_ns     INTEGER NOT NULL,
  phase          TEXT    NOT NULL DEFAULT 'UNKNOWN' CHECK (phase IN (
                   'STARTING', 'RECOVERING', 'READY', 'DEGRADED', 'DRAINING', 'STOPPED',
                   'UNKNOWN'))
) STRICT;
INSERT INTO runtime_heartbeat_migrated
  (writer, pid, sequence, execution_mode, sent_at_ns, phase)
  SELECT writer, pid, sequence, execution_mode, sent_at_ns, phase
  FROM runtime_heartbeat;
DROP TABLE runtime_heartbeat;
ALTER TABLE runtime_heartbeat_migrated RENAME TO runtime_heartbeat;
";

/// `migrations/lifecycle.sql` **as generations 9 to 21 had it**, byte for byte
/// (`migrations/frozen/lifecycle_9.sql`, the file at `b2c4ff89`).
///
/// The 8 → 9 step used to point at the live [`super::LIFECYCLE_DDL`].
/// Generation 22 widens `candidate_record.terminal_reason` in that file, so the
/// live constant would land a generation-8 file on generation 9 already
/// admitting `LOT_CLOSED`; this frozen copy is what generation 9 was, and
/// [`RUNTIME_CANDIDATE_LOT_CLOSED_21_TO_22`] is how a file leaves it.
const LIFECYCLE_9: &str = include_str!("../../migrations/frozen/lifecycle_9.sql");

/// `migrations/lifecycle.sql` **as generations 22 to 24 had it**, byte for byte
/// (`migrations/frozen/lifecycle_22.sql`). The 21 → 22 step re-creates the lifecycle objects its
/// rebuild dropped from this copy: generation 25 moves `candidate_record_document_history_is_kept`
/// out of the live file (`candidate_scenario_history.sql`), so the live constant would land a
/// generation-21 file on generation 22 without it.
const LIFECYCLE_22: &str = include_str!("../../migrations/frozen/lifecycle_22.sql");

/// Generation 25's first step (c2, lead 46 2026-10-13): generation 9's rule refusing every change
/// of a set scenario goes; `candidate_scenario_history.sql` (generations 25 to 28) creates its successor.
const RUNTIME_CANDIDATE_SCENARIO_RULE_24_TO_25: &str =
    "DROP TRIGGER IF EXISTS candidate_record_document_history_is_kept;\n";

/// `candidate_record.terminal_reason` admits `LOT_CLOSED` (generation 22,
/// review C X1): a candidate whose position was entered and has closed is
/// closed for it, so its pair can be discovered again and its package version
/// handed over.
///
/// SQLite cannot widen a CHECK in place, so the table is rebuilt the way
/// [`RUNTIME_HEARTBEAT_PAPER_15_TO_16`] rebuilds `runtime_heartbeat`: the
/// generation-22 shape (`migrations/lifecycle.sql`), every row copied as it
/// is, the old table dropped and the new one renamed in its place. Every
/// generation-21 value is still legal. A rename re-parses every trigger of the
/// schema, and one that names a table the file does not have fails it, so three
/// triggers of other tables are dropped first: two read `candidate_record`, the
/// table the step drops (`candidate_tag_names_a_recorded_candidate`,
/// `candidate_supersession_names_a_superseded_candidate`), and one reads
/// `package_record` (`candidate_supersession_names_the_successor_package`), which
/// a file migrated up from an older generation lacks until its open runs
/// `registry.sql` — no step creates the registry (see [`RUNTIME_MIGRATIONS`]).
/// They, the table's own triggers and its partial unique index all come back in
/// the same migration: its later steps run the live `lifecycle.sql`,
/// `candidate_tags.sql` and `candidate_supersession.sql` (`CREATE … IF NOT
/// EXISTS`, which every open runs again). The foreign key
/// `candidate_supersession.candidate_id` is checked before the commit
/// ([`migrate`]).
const RUNTIME_CANDIDATE_LOT_CLOSED_21_TO_22: &str = "\
DROP TRIGGER IF EXISTS candidate_tag_names_a_recorded_candidate;
DROP TRIGGER IF EXISTS candidate_supersession_names_a_superseded_candidate;
DROP TRIGGER IF EXISTS candidate_supersession_names_the_successor_package;
CREATE TABLE candidate_record_migrated (
  candidate_id     TEXT    NOT NULL PRIMARY KEY,
  instrument_id    TEXT    NOT NULL,
  strategy_id      TEXT    NOT NULL CHECK (instr(strategy_id, ':') = 0 AND instr(strategy_id, '@') = 0),
  strategy_version TEXT    NOT NULL CHECK (instr(strategy_version, ':') = 0 AND instr(strategy_version, '@') = 0),
  structural_scope TEXT    NOT NULL CHECK (instr(structural_scope, ':') = 0 AND instr(structural_scope, '@') = 0),
  horizon          TEXT    NOT NULL CHECK (horizon IN ('INTRADAY', 'DAYS', 'WEEKS', 'MONTHS')),
  discovery_epoch  INTEGER NOT NULL CHECK (discovery_epoch >= 1),
  state            TEXT    NOT NULL CHECK (state IN (
                     'DISCOVERED', 'OBSERVING', 'SCENARIO_READY', 'CLOSED')),
  entry_state      TEXT    CHECK (entry_state IN (
                     'WATCH', 'ARMED', 'TRIGGERED', 'ORDER_PENDING', 'ACTIVE')),
  discovery_axis   TEXT    NOT NULL CHECK (discovery_axis IN ('STRUCTURAL', 'QUALITY', 'ANOMALY')),
  created_at_ns    INTEGER NOT NULL CHECK (created_at_ns >= 0),
  revision         INTEGER NOT NULL CHECK (revision >= 0),
  row_version      INTEGER NOT NULL CHECK (row_version >= 1),
  terminal_reason  TEXT    CHECK (terminal_reason IN (
                     'HORIZON_EXPIRED', 'STRUCTURE_LOST', 'EVIDENCE_STALE',
                     'THESIS_INVALIDATED', 'GRADE_DEMOTED', 'SUPERSEDED', 'LOT_CLOSED')),
  ended_at_ns      INTEGER,
  record_json      TEXT    NOT NULL CHECK (json_valid(record_json)),
  UNIQUE (instrument_id, strategy_id, strategy_version, structural_scope, horizon, discovery_epoch),
  CHECK (trim(instrument_id, char(9, 10, 11, 12, 13, 32)) <> ''),
  CHECK (trim(strategy_id, char(9, 10, 11, 12, 13, 32)) <> ''),
  CHECK (trim(strategy_version, char(9, 10, 11, 12, 13, 32)) <> ''),
  CHECK (trim(structural_scope, char(9, 10, 11, 12, 13, 32)) <> ''),
  CHECK (candidate_id = instrument_id || ':' || strategy_id || '@' || strategy_version
                        || ':' || structural_scope || ':' || horizon || ':' || discovery_epoch),
  CHECK ((state = 'CLOSED') = (terminal_reason IS NOT NULL)),
  CHECK ((terminal_reason IS NULL) = (ended_at_ns IS NULL)),
  CHECK (ended_at_ns IS NULL OR ended_at_ns >= created_at_ns),
  CHECK (state NOT IN ('DISCOVERED', 'OBSERVING') OR entry_state IS NULL),
  CHECK (state <> 'SCENARIO_READY' OR entry_state IS NOT NULL),
  CHECK (candidate_id IS json_extract(record_json, '$.id')),
  CHECK (state IS json_extract(record_json, '$.state')),
  CHECK (entry_state IS json_extract(record_json, '$.entry')),
  CHECK (discovery_axis IS json_extract(record_json, '$.discovery_axis')),
  CHECK (created_at_ns IS json_extract(record_json, '$.created.decision_at_ns')),
  CHECK (revision IS json_extract(record_json, '$.revision')),
  CHECK (terminal_reason IS json_extract(record_json, '$.terminal.reason')),
  CHECK (ended_at_ns IS json_extract(record_json, '$.terminal.at_ns'))
) STRICT;
INSERT INTO candidate_record_migrated
  (candidate_id, instrument_id, strategy_id, strategy_version, structural_scope, horizon,
   discovery_epoch, state, entry_state, discovery_axis, created_at_ns, revision,
   row_version, terminal_reason, ended_at_ns, record_json)
  SELECT candidate_id, instrument_id, strategy_id, strategy_version, structural_scope, horizon,
         discovery_epoch, state, entry_state, discovery_axis, created_at_ns, revision,
         row_version, terminal_reason, ended_at_ns, record_json
  FROM candidate_record;
DROP TABLE candidate_record;
ALTER TABLE candidate_record_migrated RENAME TO candidate_record;
";

// ── Frozen for generation 29 (FIX-1025 B7) ──────────────────────────────────
//
// Generation 29 drops the tables these files create (or, for observability.sql and
// candidate_scenario_history.sql, some of them), so the live constants the steps below
// used will change or go when it is the generation the release opens. Each copy is the
// live file byte for byte as generations N to 28 have it (N = the generation of the
// file's last change), so every step lands exactly the schema it always did; the
// 28 → 29 step ([`RUNTIME_28_TO_29`]) is how a file leaves them.

/// `migrations/observability.sql` as generations 9 to 28 have it
/// (`migrations/frozen/observability_9.sql`), for the 5 → 6 step.
const OBSERVABILITY_9: &str = include_str!("../../migrations/frozen/observability_9.sql");

/// `migrations/research.sql` as generations 9 to 28 have it
/// (`migrations/frozen/research_9.sql`), for the 7 → 8 step.
const RESEARCH_9: &str = include_str!("../../migrations/frozen/research_9.sql");

/// `migrations/valuation.sql` as generations 10 to 28 have it
/// (`migrations/frozen/valuation_10.sql`), for the 9 → 10 step.
const VALUATION_10: &str = include_str!("../../migrations/frozen/valuation_10.sql");

/// `migrations/truth_checkpoint.sql` as generations 12 to 28 have it
/// (`migrations/frozen/truth_checkpoint_12.sql`), for the 11 → 12 step.
const TRUTH_CHECKPOINT_12: &str = include_str!("../../migrations/frozen/truth_checkpoint_12.sql");

/// `migrations/counterfactual.sql` as generations 14 to 28 have it
/// (`migrations/frozen/counterfactual_14.sql`), for the 13 → 14 step.
const COUNTERFACTUAL_14: &str = include_str!("../../migrations/frozen/counterfactual_14.sql");

/// `migrations/candidate_tags.sql` as generations 15 to 28 have it
/// (`migrations/frozen/candidate_tags_15.sql`), for the 14 → 15 and 21 → 22 steps.
const CANDIDATE_TAGS_15: &str = include_str!("../../migrations/frozen/candidate_tags_15.sql");

/// `migrations/research_attempt.sql` as generations 18 to 28 have it
/// (`migrations/frozen/research_attempt_18.sql`), for the 17 → 18 step.
const RESEARCH_ATTEMPT_18: &str = include_str!("../../migrations/frozen/research_attempt_18.sql");

/// `migrations/candidate_scenario_history.sql` as generations 25 to 28 have it
/// (`migrations/frozen/candidate_scenario_history_25.sql`), for the 24 → 25 step.
const CANDIDATE_SCENARIO_HISTORY_25: &str =
    include_str!("../../migrations/frozen/candidate_scenario_history_25.sql");

/// `migrations/runner_candidate_lists.sql` as generation 28 has it
/// (`migrations/frozen/runner_candidate_lists_28.sql`), for the 27 → 28 step.
const RUNNER_CANDIDATE_LISTS_28: &str =
    include_str!("../../migrations/frozen/runner_candidate_lists_28.sql");

/// `migrations/execd_execution.sql` as execution generation 9 has it
/// (`migrations/frozen/execd_execution_9.sql`), for the execution 8 → 9 step: execution
/// generation 10 drops `execution_shadow_results` from the file ([`EXECUTION_9_TO_10`]).
const EXECD_EXECUTION_9: &str = include_str!("../../migrations/frozen/execd_execution_9.sql");

/// `migrations/day_records.sql` **as generations 29 to 31 have it**, byte for byte
/// (`migrations/frozen/day_records_29.sql`), for the 28 → 29 step.
///
/// The 28 → 29 step used to point at the live [`super::DAY_RECORDS_DDL`]. Generation 32 adds the
/// stock grade's two columns to `candidate_day` in that file, so the live constant would land a
/// generation-28 file on generation 29 already holding them and the 31 → 32 `ADD COLUMN` would
/// then refuse the file (a duplicate column); this frozen copy is what generation 29 was, and
/// [`RUNTIME_31_TO_32`] is how a file leaves it.
const DAY_RECORDS_29: &str = include_str!("../../migrations/frozen/day_records_29.sql");

// ── Generation 29 (FIX-1025 B7) ─────────────────────────────────────────────

/// Generation 29's first step (FIX-1025 B2): the runner's execution cursor, until now in the
/// runner journal's newest entry — its `CARRY` (`stock-host` `runner.rs` `CarryState`) — goes to
/// `runner_cursor` before the journal is dropped. A file whose journal holds no carry (a runner
/// that never committed, or a newest entry of another kind) gets no row: its next boot starts
/// from the lowest cursor its open lots applied, as a first boot does.
pub const RUNTIME_RUNNER_CURSOR_28_TO_29: &str = "\
INSERT INTO runner_cursor (id, execution_cursor, committed_at_ns)
  SELECT 1, json_extract(recorded_json, '$.state.execution_cursor'), recorded_at_ns
  FROM runner_journal
  WHERE journal_seq = (SELECT max(journal_seq) FROM runner_journal)
    AND json_extract(recorded_json, '$.record') = 'CARRY'
    AND json_type(recorded_json, '$.state.execution_cursor') = 'integer';
";

/// The last recorded tick's receipt (`idempotency_keys`, `stock-host.runner.v1:last-tick`) loses
/// the counts generation 29 has no table for — the journal numbers and the tape links — so the
/// generation-29 receipt, which refuses unknown fields, reads it; its tick number, digest and
/// every other count stay as they are.
pub const RUNTIME_TICK_RECEIPT_28_TO_29: &str = "\
UPDATE idempotency_keys
  SET outcome = json_remove(outcome, '$.journal_seqs', '$.links_written', '$.links_already_recorded')
  WHERE idempotency_key = 'stock-host.runner.v1:last-tick' AND scope = 'stock-host.runner.v1'
    AND outcome IS NOT NULL AND json_valid(outcome);
";

/// The runtime tables generation 29 no longer keeps (정민님 2026-10-25 "사후에 필요 없는
/// 것들 굳이 저장해둘 필요 없잖아", `plan/FIX-1025.md` B7): the runner journal and the
/// truth checkpoint over it, the decision tape, the No-Trade ledger, the counterfactual arms,
/// the candidate tags, scenario history and lists, the display valuation, the soak series and
/// the trial evidence. The kept table `candidate_record` loses the trigger that appended to the
/// scenario history and `position_state` its no-delete rule (B10 prunes closed rows); every
/// other trigger goes with its table. Children before parents, though the migration runs with
/// foreign keys off. `execution_truth` — the gate's per-pair broker verdict — is kept.
pub const RUNTIME_DROP_28_TO_29: &str = "\
DROP TRIGGER IF EXISTS candidate_record_scenario_history_is_appended;
DROP TRIGGER IF EXISTS position_state_no_delete;
DROP TABLE IF EXISTS truth_checkpoint_lane;
DROP TABLE IF EXISTS truth_checkpoint_header;
DROP TABLE IF EXISTS runner_journal;
DROP TABLE IF EXISTS decision_tape_seal;
DROP TABLE IF EXISTS decision_tape_link;
DROP TABLE IF EXISTS decision_run;
DROP TABLE IF EXISTS no_trade_outcome;
DROP TABLE IF EXISTS no_trade_reason;
DROP TABLE IF EXISTS no_trade_record;
DROP TABLE IF EXISTS counterfactual_arm;
DROP TABLE IF EXISTS candidate_tag;
DROP TABLE IF EXISTS candidate_scenario_history;
DROP TABLE IF EXISTS runner_candidate_list_events;
DROP TABLE IF EXISTS runner_candidate_lists;
DROP TABLE IF EXISTS runtime_valuation;
DROP TABLE IF EXISTS runtime_mark;
DROP TABLE IF EXISTS soak_samples;
DROP TABLE IF EXISTS research_attempt;
DROP TABLE IF EXISTS repro_capsules;
DROP TABLE IF EXISTS trial_lake_pin;
DROP TABLE IF EXISTS trial_registry;
";

/// FIX-1025 A4/A9/A10 (정민님 2026-10-25 "보유·평단·현금의 정답은 증권사 조회 값"): the account
/// identity gains the broker's restatement term (`opening + restated = cash + reserved +
/// deployed + fee basis − realized`) and the append-only `execution_restatements` arrive,
/// empty. Every account row is carried verbatim with `restated_raw = 0`.
pub const RUNTIME_RESTATED_28_TO_29: &str =
    include_str!("../../migrations/steps/runtime_restated_28_to_29.sql");

/// FIX-1025 C6(c) (정민님 2026-10-25): the older versions a revision keeps loaded `NO_NEW`
/// beside a strategy's member (`deployment_held`, `migrations/registry.sql`), empty. The text is
/// `registry.sql`'s, so a migrated file and a fresh one hold the same objects
/// (`golden_migrate` compares them byte for byte).
pub const RUNTIME_HELD_28_TO_29: &str = "\
CREATE TABLE IF NOT EXISTS deployment_held (
  revision      INTEGER NOT NULL REFERENCES deployment_set (revision),
  strategy_id   TEXT    NOT NULL,
  package_id    TEXT    NOT NULL REFERENCES package_record (package_id),
  PRIMARY KEY (revision, package_id)
) STRICT;
CREATE TRIGGER IF NOT EXISTS deployment_held_no_update
  BEFORE UPDATE ON deployment_held
  BEGIN SELECT RAISE(ABORT, 'deployment_held is immutable'); END;
CREATE TRIGGER IF NOT EXISTS deployment_held_no_delete
  BEFORE DELETE ON deployment_held
  BEGIN SELECT RAISE(ABORT, 'deployment_held is immutable'); END;
";

/// `runtime.sqlite` generation 28 → 29: the execution cursor out of the journal's carry
/// ([`super::RUNNER_CURSOR_DDL`], [`RUNTIME_RUNNER_CURSOR_28_TO_29`]), the last tick's receipt
/// without the retired counts ([`RUNTIME_TICK_RECEIPT_28_TO_29`]), the retired tables dropped
/// ([`RUNTIME_DROP_28_TO_29`]), the day's records, empty ([`DAY_RECORDS_29`], the file as
/// generation 29 shipped it: no record is invented for a session before the generation), the
/// accounts rebuilt with the
/// broker's restatement term ([`RUNTIME_RESTATED_28_TO_29`]) and the held versions' table,
/// empty ([`RUNTIME_HELD_28_TO_29`]). Every other kept row stays as it is. A generation-28 build refuses the file afterwards, so a binary rollback across it needs
/// the pre-migration copy of `runtime.sqlite`.
pub const RUNTIME_28_TO_29: Migration = Migration {
    from: 28,
    to: 29,
    steps: &[
        super::RUNNER_CURSOR_DDL,
        RUNTIME_RUNNER_CURSOR_28_TO_29,
        RUNTIME_TICK_RECEIPT_28_TO_29,
        RUNTIME_DROP_28_TO_29,
        DAY_RECORDS_29,
        RUNTIME_RESTATED_28_TO_29,
        RUNTIME_HELD_28_TO_29,
    ],
};

/// 정민님 2026-10-27: `execution_restatements` admits `FILL_PRICE` — a fill's price set to the
/// one the broker's own record states, where the ledger took a wrong one (the 10-26 US paper
/// notice's point-less `CNTG_UNPR` read without its implied places). The table is rebuilt to
/// widen its CHECK, every row carried verbatim.
pub const RUNTIME_FILL_PRICE_29_TO_30: &str =
    include_str!("../../migrations/steps/runtime_fill_price_29_to_30.sql");

/// `runtime.sqlite` generation 29 → 30: the restatements admit a fill's price
/// ([`RUNTIME_FILL_PRICE_29_TO_30`]) and the corrections of recorded closes arrive, empty
/// ([`super::NAV_RESTATEMENT_DDL`]); every other row stays as it is. A generation-29 build
/// refuses the file afterwards, so a binary rollback across it needs the pre-migration copy of
/// `runtime.sqlite`.
pub const RUNTIME_29_TO_30: Migration = Migration {
    from: 29,
    to: 30,
    steps: &[RUNTIME_FILL_PRICE_29_TO_30, super::NAV_RESTATEMENT_DDL],
};

/// `runtime.sqlite` generation 30 → 31 (정민님 2026-10-28): the corrections of recorded account
/// closes arrive, empty ([`super::ACCOUNT_DAY_RESTATEMENT_DDL`]) — additive, `IF NOT EXISTS`
/// throughout, no table rebuilt; every row stays as it is. A generation-30 build refuses the
/// file afterwards, so a binary rollback across it needs the pre-migration copy of
/// `runtime.sqlite`.
pub const RUNTIME_30_TO_31: Migration = Migration {
    from: 30,
    to: 31,
    steps: &[super::ACCOUNT_DAY_RESTATEMENT_DDL],
};

/// DESK-1101 P1-1 (lead 2026-11-01, `plan/impl/DESK-1101-RUN.md` I-1): an A/B candidate's day row
/// states the stock grade the entry gate judged its stock on — `S` · `A` · `B` · `C` · `UNGRADED`
/// (`stock-host` `plan::entry_grade`, the gate's own) — so the desk's lists, the AI selection step
/// and the measurements read one value. `NULL` = a row written before generation 32.
pub const RUNTIME_STOCK_GRADE_31_TO_32: &str = "\
ALTER TABLE candidate_day ADD COLUMN stock_grade TEXT
  CHECK (stock_grade IS NULL OR stock_grade IN ('S', 'A', 'B', 'C', 'UNGRADED'));
";

/// The stock grade's basis beside it (a JSON object, `stock_domain::sqlite::day_records`
/// `CandidateDay::stock_grade_json`); `NULL` with the grade.
pub const RUNTIME_STOCK_GRADE_JSON_31_TO_32: &str = "\
ALTER TABLE candidate_day ADD COLUMN stock_grade_json TEXT;
";

/// `runtime.sqlite` generation 31 → 32: `candidate_day` gains the stock grade and its basis
/// ([`RUNTIME_STOCK_GRADE_31_TO_32`], [`RUNTIME_STOCK_GRADE_JSON_31_TO_32`]) — additive, `ADD
/// COLUMN` only, no table rebuilt and no trigger re-parsed; every row stays as it is, both columns
/// `NULL` (no grade is invented for a row judged before the generation). SQLite splices an added
/// column's text into the table's stored `CREATE` (`, <column>` after the last column), so a
/// migrated file's `candidate_day` text differs from a fresh one's in whitespace only; its columns,
/// their order and every other object are the fresh file's (`golden_migrate`). A generation-31
/// build refuses the file afterwards, so a binary rollback across it needs the pre-migration copy
/// of `runtime.sqlite`.
pub const RUNTIME_31_TO_32: Migration = Migration {
    from: 31,
    to: 32,
    steps: &[
        RUNTIME_STOCK_GRADE_31_TO_32,
        RUNTIME_STOCK_GRADE_JSON_31_TO_32,
    ],
};

/// The execution table generation 10 no longer keeps: the three-arm shadow results
/// (`plan/FIX-1025.md` B7). Its triggers go with it; `execution_reconcile` stays, read-only.
pub const EXECUTION_DROP_9_TO_10: &str = "DROP TABLE IF EXISTS execution_shadow_results;\n";

/// `execution.sqlite` generation 9 → 10: the three-arm shadow results go
/// ([`EXECUTION_DROP_9_TO_10`]); every other row stays as it is.
pub const EXECUTION_9_TO_10: Migration = Migration {
    from: 9,
    to: 10,
    steps: &[EXECUTION_DROP_9_TO_10],
};

/// `runtime.sqlite` generation 1 → 32.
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
            RUNTIME_CONTROL_25,
        ],
    },
    Migration {
        from: 5,
        to: 6,
        steps: &[OBSERVABILITY_9],
    },
    Migration {
        from: 6,
        to: 7,
        steps: &[
            RUNTIME_POSITION_REVISION_6_TO_7,
            RUNTIME_ACCOUNT_FEES_6_TO_7,
            // Additive, `IF NOT EXISTS` throughout: the terminal-resolution
            // table joins the control schema the generation-5 step installed.
            RUNTIME_CONTROL_25,
        ],
    },
    // Additive: the research evidence tables have no generation-7 predecessor
    // to translate, so the step is the DDL that names generation 8 itself.
    Migration {
        from: 7,
        to: 8,
        steps: &[RESEARCH_9],
    },
    // Additive in the same way: the lifecycle tables have no generation-8
    // predecessor, and they start empty — no candidate, tape or position is
    // invented, and `engine_sequence` has no row, which is "nothing issued
    // yet" rather than a guessed high-water mark. The DDL is the frozen
    // [`LIFECYCLE_9`]: generation 22 changed the live file.
    Migration {
        from: 8,
        to: 9,
        steps: &[LIFECYCLE_9],
    },
    // The valuation tables are additive and start empty (the runner publishes
    // its first snapshot after boot); the heartbeat column is the one step
    // that touches an existing table.
    Migration {
        from: 9,
        to: 10,
        steps: &[VALUATION_10, RUNTIME_HEARTBEAT_PHASE_9_TO_10],
    },
    Migration {
        from: 10,
        to: 11,
        steps: &[super::IPC_RETENTION_DDL],
    },
    Migration {
        from: 11,
        to: 12,
        steps: &[TRUTH_CHECKPOINT_12],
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
        steps: &[COUNTERFACTUAL_14],
    },
    // Additive: the candidate tag ledger starts empty — no tag is invented
    // for a candidate discovered before the generation existed; the runner's
    // pass records those it reaches (SESSION_PASSED when the discovery
    // session is already behind it).
    Migration {
        from: 14,
        to: 15,
        steps: &[CANDIDATE_TAGS_15],
    },
    // The heartbeat's mode vocabulary widens by `PAPER`: a table rebuild, every
    // row carried unchanged.
    Migration {
        from: 15,
        to: 16,
        steps: &[RUNTIME_HEARTBEAT_PAPER_15_TO_16],
    },
    // Additive: the runner's display facts start empty — no section or zone
    // is invented for the time before the generation; the runner's display
    // pass publishes its current ones at its first pass. The candidate
    // supersessions start empty too: no close is attributed to an operator
    // after the fact.
    Migration {
        from: 16,
        to: 17,
        steps: &[super::RUNNER_FACTS_DDL, super::CANDIDATE_SUPERSESSION_DDL],
    },
    // Additive: the research attempts start empty — no attempt is invented for
    // a trial recorded before the generation (the shadow trials).
    Migration {
        from: 17,
        to: 18,
        steps: &[RESEARCH_ATTEMPT_18],
    },
    // Additive: the management holds start empty — no hold is invented for
    // the time before the generation; the runner records the next one.
    Migration {
        from: 18,
        to: 19,
        steps: &[super::MANAGE_HOLD_DDL],
    },
    // Additive: the NAV history starts empty — no point is invented for a
    // session closed before the generation; the display pass records the next.
    Migration {
        from: 19,
        to: 20,
        steps: &[super::NAV_POINT_DDL],
    },
    // Additive: the capital actions start empty — no action is invented for a lot
    // held before the generation; the runtime records the next one it applies.
    Migration {
        from: 20,
        to: 21,
        steps: &[super::LOT_ACTIONS_DDL],
    },
    // The candidate's terminal vocabulary widens by `LOT_CLOSED`: a table
    // rebuild, every row carried unchanged, then the live DDL of the three
    // files whose objects the rebuild dropped (`CREATE … IF NOT EXISTS`), so
    // the step itself leaves the generation-22 schema whole.
    Migration {
        from: 21,
        to: 22,
        steps: &[
            RUNTIME_CANDIDATE_LOT_CLOSED_21_TO_22,
            LIFECYCLE_22,
            CANDIDATE_TAGS_15,
            super::CANDIDATE_SUPERSESSION_DDL,
        ],
    },
    // Additive: the confluence set starts empty — the runner's next display pass publishes it
    // (SB-55).
    Migration {
        from: 22,
        to: 23,
        steps: &[super::RUNNER_CONFLUENCE_DDL],
    },
    // Additive: the scoped kills start empty — no scope is engaged before an operator engages
    // it (lead 46 2026-10-13).
    Migration {
        from: 23,
        to: 24,
        steps: &[super::KILL_SCOPES_DDL],
    },
    // A trigger replaced (the 24 → 25 step drops it, the DDL creates its successor; no table
    // rebuild, no RENAME) and an append-only table added,
    // empty: a set scenario may change to its next revision of the same scenario, the replaced
    // revision kept (c2, lead 46 2026-10-13).
    Migration {
        from: 24,
        to: 25,
        steps: &[
            RUNTIME_CANDIDATE_SCENARIO_RULE_24_TO_25,
            CANDIDATE_SCENARIO_HISTORY_25,
        ],
    },
    // The handoff resolutions admit a person's issued and refused orders (§9-3): the table
    // rebuilt with its new CHECK and `code`, every row carried with none; its triggers and
    // index, and the handoff waits, from the live control DDL. The judgment layer's display
    // (`judge_view`, design §14-2) joins this step: additive, empty, with no trigger — so the
    // step's one RENAME and the 26 → 27 step's renames re-parse no trigger of it.
    Migration {
        from: 25,
        to: 26,
        steps: &[
            RUNTIME_HANDOFF_RESOLUTIONS_25_TO_26,
            super::RUNTIME_CONTROL_DDL,
            super::JUDGE_VIEW_DDL,
        ],
    },
    // The runtime's second execution link (§9-5): both IPC tables rebuilt to
    // admit `EXECUTION_LIVE`, every row carried unchanged, then the indexes the
    // rebuild dropped created again.
    Migration {
        from: 26,
        to: 27,
        steps: &[
            RUNTIME_IPC_LIVE_26_TO_27,
            super::IPC_RUNTIME_DDL,
            super::IPC_RETENTION_DDL,
        ],
    },
    // Additive: the runner's lists and their events start empty — no list is invented for the
    // time before the generation; the runner's next display pass publishes them (FLOW-1018 §1-3).
    Migration {
        from: 27,
        to: 28,
        steps: &[RUNNER_CANDIDATE_LISTS_28],
    },
    RUNTIME_28_TO_29,
    RUNTIME_29_TO_30,
    RUNTIME_30_TO_31,
    RUNTIME_31_TO_32,
];

/// `execution.sqlite` generation 1 → 10.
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
    // translate, so the step is the DDL generation 5 itself shipped, frozen in
    // [`EXECD_EXECUTION_5`] since generation 8 grew the live file. Its
    // foreign key points at `execution_would_submits`, which the 3 → 4 step
    // created, and the new table starts empty — a migration that invented an arm
    // result would be claiming a simulation nobody ran.
    Migration {
        from: 4,
        to: 5,
        steps: &[EXECD_EXECUTION_5],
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
    // `PAPER` widens two CHECKs (a table rewrite each) and the paper submit
    // ledger is added from the frozen generation-8 DDL, whose other statements
    // are all `IF NOT EXISTS` no-ops on a generation-7 file.
    Migration {
        from: 7,
        to: 8,
        steps: &[EXECUTION_PAPER_7_TO_8, EXECD_EXECUTION_8],
    },
    // The live modes and the `TOSS` venue widen two CHECKs (a table rebuild
    // each, every row carried unchanged), then the live DDL restores the
    // submit ledger's triggers and index the rebuild dropped.
    Migration {
        from: 8,
        to: 9,
        steps: &[EXECUTION_LIVE_8_TO_9, EXECD_EXECUTION_9],
    },
    EXECUTION_9_TO_10,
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
    // Additive: the live approval ledger starts empty — every account OFF until
    // an operator's LIVE_ENABLE is accepted (STAGE-BOUNDARIES §9-2). Its own
    // file, so the 2 → 3 step (the live `human_control.sql`) never creates it.
    Migration {
        from: 3,
        to: 4,
        steps: &[super::HUMAN_LIVE_DDL],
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
