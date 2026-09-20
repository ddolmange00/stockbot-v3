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
  updated_at_ns                 INTEGER NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS ix_open_positions_account
  ON open_positions (account_id, instrument_id);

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
  state             TEXT    NOT NULL CHECK (state IN (
                      'INTENT', 'PREFLIGHT', 'SUBMITTED', 'ACK', 'PARTIAL',
                      'FILLED', 'CANCELLED', 'REJECTED', 'UNKNOWN_RECOVERY')),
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
CREATE TABLE IF NOT EXISTS capital_reservations (
  reservation_id    TEXT    NOT NULL PRIMARY KEY,
  account_id        TEXT    NOT NULL,
  strategy_id       TEXT    NOT NULL,
  scenario_id       TEXT    NOT NULL,
  scenario_revision INTEGER NOT NULL,
  amount_raw        INTEGER NOT NULL,
  amount_scale      INTEGER NOT NULL,
  currency          TEXT    NOT NULL,
  state             TEXT    NOT NULL
                      CHECK (state IN ('RESERVED', 'CONSUMED', 'RELEASED', 'EXPIRED')),
  created_at_ns     INTEGER NOT NULL,
  expires_at_ns     INTEGER NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS ix_capital_reservations_account
  ON capital_reservations (account_id, state);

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

CREATE TABLE IF NOT EXISTS runtime_heartbeat (
  writer         TEXT    NOT NULL PRIMARY KEY,
  pid            INTEGER NOT NULL,
  sequence       INTEGER NOT NULL,
  execution_mode TEXT    NOT NULL CHECK (execution_mode IN (
                   'REPLAY', 'SHADOW', 'LIVE_DRY_RUN', 'LIMITED_LIVE', 'PRODUCTION_LIVE')),
  sent_at_ns     INTEGER NOT NULL
) STRICT;

-- One row per account: KR may be halted while US keeps trading.
CREATE TABLE IF NOT EXISTS kill_switch (
  account_id        TEXT    NOT NULL PRIMARY KEY,
  engaged           INTEGER NOT NULL CHECK (engaged IN (0, 1)),
  reason            TEXT    NOT NULL,
  engaged_at_unix_s INTEGER NOT NULL,
  actor             TEXT    NOT NULL
) STRICT;
