-- data/state/runtime.sqlite  --  single writer = stock-runtime
-- ARCHITECTURE.md 6 (mutable runtime state) / IN-0011.md 12.
--
-- Conventions
--   * every table is STRICT: a REAL can never land in an INTEGER tick column.
--   * money / price / qty are integer ticks: <name>_raw with a companion scale.
--   * *_at_ns are nanoseconds since the unix epoch; *_unix_s are whole seconds
--     (lease and kill-switch bookkeeping only).
--   * state columns hold stock-domain code() strings and are CHECK-constrained
--     to the matching enum, so a typo fails at write time rather than at read.
--   * no column is nullable unless its absence is a real, distinguishable fact.
--   * writer_lease lives in migrations/lease.sql and is applied before this file.

-- Open positions. The pin columns freeze the package/scenario a position was
-- entered under; a redeploy must never mutate them without a migration event.
-- The trigger below that follows this table is what makes that true.
CREATE TABLE IF NOT EXISTS open_positions (
  position_id                   TEXT    NOT NULL PRIMARY KEY,
  account_id                    TEXT    NOT NULL,
  market                        TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  instrument_id                 TEXT    NOT NULL,
  qty_raw                       INTEGER NOT NULL,
  qty_scale                     INTEGER NOT NULL,
  avg_price_raw                 INTEGER NOT NULL,
  price_scale                   INTEGER NOT NULL,
  management_owner_strategy     TEXT    NOT NULL,
  strategy_package_id           TEXT    NOT NULL,
  package_hash                  TEXT    NOT NULL,
  package_version               TEXT    NOT NULL,
  originating_scenario_id       TEXT    NOT NULL,
  originating_scenario_revision INTEGER NOT NULL,
  position_policy_version       TEXT    NOT NULL,
  entry_decision_id             TEXT    NOT NULL,
  opened_at_ns                  INTEGER NOT NULL,
  updated_at_ns                 INTEGER NOT NULL,
  -- Optimistic-concurrency identity of the position state, advanced by the
  -- writer inside the same transaction as the mutation it describes.
  --
  -- It is a counter and not a timestamp because `updated_at_ns` is wall time:
  -- two mutations inside the same nanosecond, a repeated instant or an NTP step
  -- backwards all make a newer state quote an old-or-equal `updated_at_ns`, and
  -- an operator card holding that value would then look current again. The
  -- counter has no such alias; `updated_at_ns` stays metadata (when, for a
  -- human reading the row), never identity.
  state_revision                INTEGER NOT NULL DEFAULT 1 CHECK (state_revision > 0)
) STRICT;
CREATE INDEX IF NOT EXISTS ix_open_positions_account
  ON open_positions (account_id, instrument_id);

-- The pin is frozen at the storage boundary, not by convention.
--
-- "the registry never writes those columns" is a property of one module; this
-- is a property of the database, so a management path, a repair script or a
-- future writer cannot re-point an open lot at the package that replaced the
-- one it was entered under. qty/avg_price/scales/updated_at stay writable —
-- they are what a position does while it is open.
--
-- The eight columns are the PositionPin axes (stock-domain package.rs): the
-- package identity (id/hash/version), the scenario that originated the lot
-- (id/revision), the position-policy version, the entry decision, and the
-- single management owner (STRATEGY.md 3-5: one owner per lot).
--
-- The message is registry.sql's convention verbatim, '<table> is immutable',
-- because error.rs maps exactly that suffix to DomainError::ImmutableRecord;
-- what is immutable here is the pin, and the trigger fires on nothing else.
CREATE TRIGGER IF NOT EXISTS open_positions_pin_is_immutable
  BEFORE UPDATE ON open_positions
  WHEN NEW.management_owner_strategy     IS NOT OLD.management_owner_strategy
    OR NEW.strategy_package_id           IS NOT OLD.strategy_package_id
    OR NEW.package_hash                  IS NOT OLD.package_hash
    OR NEW.package_version               IS NOT OLD.package_version
    OR NEW.originating_scenario_id       IS NOT OLD.originating_scenario_id
    OR NEW.originating_scenario_revision IS NOT OLD.originating_scenario_revision
    OR NEW.position_policy_version       IS NOT OLD.position_policy_version
    OR NEW.entry_decision_id             IS NOT OLD.entry_decision_id
  BEGIN SELECT RAISE(ABORT, 'open_positions is immutable'); END;

-- A published revision is spent. Every UPDATE has to advance `state_revision`,
-- so "the writer forgot to bump it" is a refused write rather than two distinct
-- states sharing one identity. Reusing an already-published revision is the
-- same class of rewrite as re-pointing a pin, so it carries the same message
-- and lands as DomainError::ImmutableRecord.
CREATE TRIGGER IF NOT EXISTS open_positions_revision_is_monotone
  BEFORE UPDATE ON open_positions
  WHEN NEW.state_revision <= OLD.state_revision
  BEGIN SELECT RAISE(ABORT, 'open_positions is immutable'); END;

-- Runtime's view of in-flight orders. Broker truth lives in execution.sqlite;
-- this table only tracks what the runtime believes it asked for.
CREATE TABLE IF NOT EXISTS open_orders (
  intent_id         TEXT    NOT NULL PRIMARY KEY,
  idempotency_key   TEXT    NOT NULL UNIQUE,
  account_id        TEXT    NOT NULL,
  instrument_id     TEXT    NOT NULL,
  side              TEXT    NOT NULL CHECK (side IN ('BUY', 'SELL')),
  order_kind        TEXT    NOT NULL CHECK (order_kind IN ('MARKET', 'LIMIT')),
  qty_raw           INTEGER NOT NULL,
  qty_scale         INTEGER NOT NULL,
  limit_price_raw   INTEGER,          -- NULL for MARKET, never 0 as a stand-in
  price_scale       INTEGER NOT NULL,
  -- PENDING_CANCEL = a cancel was sent and the broker has not resolved it.
  -- It is a state and not a boolean beside the state on purpose: a flag can
  -- disagree with the state, and "cancel requested" is not "cancelled".
  state             TEXT    NOT NULL CHECK (state IN (
                      'INTENT', 'PREFLIGHT', 'SUBMITTED', 'ACK', 'PARTIAL',
                      'PENDING_CANCEL', 'FILLED', 'CANCELLED', 'REJECTED',
                      'UNKNOWN_RECOVERY')),
  scenario_id       TEXT    NOT NULL,
  scenario_revision INTEGER NOT NULL,
  rung_id           TEXT,             -- NULL when the order is not a ladder leg
  created_at_ns     INTEGER NOT NULL,
  updated_at_ns     INTEGER NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS ix_open_orders_account_state
  ON open_orders (account_id, state);

-- Capital held for a scenario before the order exists. KR and US accounts are
-- fully independent (STRATEGY.md 1).
--
-- Two independent axes, two columns (STRATEGY.md 1, owner decision
-- GPT-REPLY-8c-0002 Decision 2 recorded in plan/S8.md D):
--
--   reservation_class = how hard the claim on cash is. Available cash is
--     account cash minus HARD_RESERVED only; CONDITIONAL_CLAIM is stress demand
--     and OPPORTUNISTIC is a right to spare capital. Folding these into `state`
--     would make "a hard reservation that is still only REQUESTED" unwritable.
--   state = where the allocation saga is. The broker is not a transaction
--     participant, so this is a saga, not two-phase commit.
--
-- Both sets are stock-domain code() strings (src/reservation.rs), so a typo
-- fails at write time.
--
-- MIGRATION RULE (user_version 1 -> 3, no silent translation).
--   Generation 1 of this file constrained `state` to
--   ('RESERVED', 'CONSUMED', 'RELEASED', 'EXPIRED') and had no
--   reservation_class column. sqlite/migrate.rs migrates it in one transaction
--   and translates only what is decidable from a stored row:
--     CONSUMED -> COMMITTED, RELEASED -> RELEASED, EXPIRED -> EXPIRED
--     (three terminals, same meaning, same history);
--     RESERVED -> refused. It spans REQUESTED / PREPARED / SUBMITTING /
--     BROKER_ACK, so picking one would invent a fact about live capital. A
--     file holding such a row is left untouched and needs a human decision.
--   Every carried row gets reservation_class = 'HARD_RESERVED': generation 1
--   had no class and every reservation deducted cash, so this can only
--   over-state the lock, never under-state it -- and it is inert, because
--   available cash counts HARD_RESERVED in live states only and the three
--   values that survive are all terminal.
--   Generation 2 (the registry tables) was never committed, so no file is of
--   that generation; open_with_wal refuses one and says so.
CREATE TABLE IF NOT EXISTS capital_reservations (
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
CREATE INDEX IF NOT EXISTS ix_capital_reservations_account
  ON capital_reservations (account_id, state);
-- Available cash is read as "sum of HARD_RESERVED, live states only", so the
-- class leads this index.
CREATE INDEX IF NOT EXISTS ix_capital_reservations_class
  ON capital_reservations (reservation_class, account_id, state);

-- Buys decided but not yet handed to execution (restart-safe queue).
CREATE TABLE IF NOT EXISTS pending_buys (
  pending_id     TEXT    NOT NULL PRIMARY KEY,
  account_id     TEXT    NOT NULL,
  instrument_id  TEXT    NOT NULL,
  intent_id      TEXT    NOT NULL,
  reservation_id TEXT    NOT NULL,
  qty_raw        INTEGER NOT NULL,
  qty_scale      INTEGER NOT NULL,
  rung_id        TEXT,
  created_at_ns  INTEGER NOT NULL
) STRICT;

-- One management owner per lot (STRATEGY.md 3-5). Other strategies may only
-- advise, so this mapping is what makes double-management structurally impossible.
CREATE TABLE IF NOT EXISTS strategy_instance_ownership (
  lot_id                        TEXT    NOT NULL PRIMARY KEY,
  position_id                   TEXT    NOT NULL,
  account_id                    TEXT    NOT NULL,
  instrument_id                 TEXT    NOT NULL,
  management_owner_strategy     TEXT    NOT NULL,
  originating_scenario_id       TEXT    NOT NULL,
  originating_scenario_revision INTEGER NOT NULL,
  assigned_at_ns                INTEGER NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS ix_ownership_position
  ON strategy_instance_ownership (position_id);

CREATE TABLE IF NOT EXISTS idempotency_keys (
  idempotency_key TEXT    NOT NULL PRIMARY KEY,
  scope           TEXT    NOT NULL,
  request_hash    TEXT    NOT NULL,
  outcome         TEXT,              -- NULL until the outcome is known
  created_at_ns   INTEGER NOT NULL,
  settled_at_ns   INTEGER
) STRICT;
-- The open human reconcile requests are counted after every execution frame
-- (`DurableExecution::counts`), and this table keeps a receipt of every frame
-- for the life of the file: the count reads the few requests through this
-- index instead of scanning every receipt, a cost that grew with the day.
CREATE INDEX IF NOT EXISTS ix_idempotency_reconcile_requested
  ON idempotency_keys (scope) WHERE outcome = 'RECONCILE_REQUESTED';

-- The runner's liveness row, one per writer, restated by the runtime at most
-- once a second while a Shadow runner is booted (generation 10). `phase` is
-- the service lifecycle state (stock_runtime::lifecycle::ServiceState, §8)
-- at the instant of the row. 'UNKNOWN' is the value of a row written before
-- the column existed — generation 9 had a table and no writer, so no real
-- file carries one — and the runtime never writes it. `execution_mode` admits
-- 'PAPER' from generation 16 (`ExecutionMode::Paper`, plan/LIVE.md LIVE-13:
-- a runtime whose runner plans a KIS 모의투자 account beside its Shadow one);
-- sqlite/migrate.rs rebuilds the table of an older file with every row.
CREATE TABLE IF NOT EXISTS runtime_heartbeat (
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

-- One row per account: KR may be halted while US keeps trading.
CREATE TABLE IF NOT EXISTS kill_switch (
  account_id        TEXT    NOT NULL PRIMARY KEY,
  engaged           INTEGER NOT NULL CHECK (engaged IN (0, 1)),
  reason            TEXT    NOT NULL,
  engaged_at_unix_s INTEGER NOT NULL,
  actor             TEXT    NOT NULL
) STRICT;
