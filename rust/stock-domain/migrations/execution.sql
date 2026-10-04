-- data/state/execution.sqlite  --  single writer = stock-execd
-- ARCHITECTURE.md 2 (broker write authority is stock-execd alone) / STRATEGY.md 14.
--
-- This file is the authoritative record of what the broker was told and what the
-- broker reported back. Entry, PM and the surface read positions from runtime
-- state; none of them may assert broker truth.
--
-- writer_lease lives in migrations/lease.sql and is applied before this file.

CREATE TABLE IF NOT EXISTS orders (
  order_id          TEXT    NOT NULL PRIMARY KEY,  -- ours, assigned pre-submission
  broker_order_id   TEXT,                          -- NULL until acknowledged
  intent_id         TEXT    NOT NULL,
  idempotency_key   TEXT    NOT NULL UNIQUE,
  account_id        TEXT    NOT NULL,
  market            TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  instrument_id     TEXT    NOT NULL,
  side              TEXT    NOT NULL CHECK (side IN ('BUY', 'SELL')),
  order_kind        TEXT    NOT NULL CHECK (order_kind IN ('MARKET', 'LIMIT')),
  qty_raw           INTEGER NOT NULL,
  qty_scale         INTEGER NOT NULL,
  limit_price_raw   INTEGER,                       -- NULL for MARKET
  price_scale       INTEGER NOT NULL,
  filled_qty_raw    INTEGER NOT NULL,
  -- PENDING_CANCEL (user_version 1 -> 2) = a cancel was sent and the broker has
  -- not resolved it. filled_qty_raw keeps moving while it holds; leaving the
  -- state is what needs broker truth, not receiving another fill.
  -- The 1 -> 2 widening is migrated in place by sqlite/migrate.rs: every
  -- generation-1 value stays legal, so the rows are copied unchanged and only
  -- this CHECK moves. The rewrite exists because ALTER TABLE cannot change a
  -- CHECK, and it runs with foreign_keys OFF (fills.order_id references this
  -- table) plus a foreign_key_check before COMMIT.
  state             TEXT    NOT NULL CHECK (state IN (
                      'INTENT', 'PREFLIGHT', 'SUBMITTED', 'ACK', 'PARTIAL',
                      'PENDING_CANCEL', 'FILLED', 'CANCELLED', 'REJECTED',
                      'UNKNOWN_RECOVERY')),
  -- PAPER (user_version 7 -> 8) = an order really sent to a broker's simulated
  -- venue with no real money. Widening only, so the 7 -> 8 rewrite in
  -- sqlite/migrate.rs copies every row unchanged, as the 1 -> 2 one does.
  execution_mode    TEXT    NOT NULL CHECK (execution_mode IN (
                      'REPLAY', 'SHADOW', 'LIVE_DRY_RUN', 'LIMITED_LIVE', 'PRODUCTION_LIVE',
                      'PAPER')),
  scenario_id       TEXT    NOT NULL,
  scenario_revision INTEGER NOT NULL,
  rung_id           TEXT,
  submitted_at_ns   INTEGER,                       -- NULL while INTENT/PREFLIGHT
  updated_at_ns     INTEGER NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS ix_orders_state ON orders (state, account_id);
CREATE INDEX IF NOT EXISTS ix_orders_broker_id ON orders (broker_order_id);

-- Broker fill truth. Strategy attribution is derived from this, never mixed into it.
CREATE TABLE IF NOT EXISTS fills (
  fill_id         TEXT    NOT NULL PRIMARY KEY,
  order_id        TEXT    NOT NULL REFERENCES orders (order_id),
  broker_fill_id  TEXT,
  account_id      TEXT    NOT NULL,
  instrument_id   TEXT    NOT NULL,
  side            TEXT    NOT NULL CHECK (side IN ('BUY', 'SELL')),
  qty_raw         INTEGER NOT NULL,
  qty_scale       INTEGER NOT NULL,
  price_raw       INTEGER NOT NULL,
  price_scale     INTEGER NOT NULL,
  fee_raw         INTEGER NOT NULL,
  fee_scale       INTEGER NOT NULL,
  -- Restart attribution is by order_id, never by balance differencing. A fill we
  -- cannot attribute stays UNKNOWN_RECONCILED: no new entry, protective exit only.
  attribution     TEXT    NOT NULL
                    CHECK (attribution IN ('ORDER_ID', 'UNKNOWN_RECONCILED')),
  occurred_at_ns  INTEGER NOT NULL,
  ingested_at_ns  INTEGER NOT NULL,
  -- A replayed broker report must not be booked twice. NULL is allowed more than
  -- once because "the broker gave us no id" is a real, repeatable state.
  UNIQUE (account_id, broker_fill_id)
) STRICT;
CREATE INDEX IF NOT EXISTS ix_fills_order ON fills (order_id);

-- Expected vs broker-observed state (STRATEGY.md 14 Reconciliation FSM).
CREATE TABLE IF NOT EXISTS execution_reconcile (
  reconcile_id   TEXT    NOT NULL PRIMARY KEY,
  account_id     TEXT    NOT NULL,
  instrument_id  TEXT    NOT NULL,
  order_id       TEXT,               -- NULL for position-level divergence
  state          TEXT    NOT NULL CHECK (state IN (
                   'MATCHED', 'LAGGING', 'DIVERGED_KNOWN', 'DIVERGED_UNKNOWN',
                   'RECOVERING', 'MANUAL_INTERVENTION_REQUIRED')),
  expected_json  TEXT    NOT NULL,
  observed_json  TEXT    NOT NULL,
  detail         TEXT    NOT NULL,
  opened_at_ns   INTEGER NOT NULL,
  resolved_at_ns INTEGER             -- NULL while unresolved
) STRICT;
CREATE INDEX IF NOT EXISTS ix_reconcile_open
  ON execution_reconcile (state, account_id);
-- The unresolved findings: counted after every execution frame and resolved
-- per pair by every reconcile that matches, so neither scans the history.
CREATE INDEX IF NOT EXISTS ix_reconcile_unresolved
  ON execution_reconcile (account_id, instrument_id) WHERE resolved_at_ns IS NULL;

CREATE TABLE IF NOT EXISTS idempotency_keys (
  idempotency_key TEXT    NOT NULL PRIMARY KEY,
  scope           TEXT    NOT NULL,
  request_hash    TEXT    NOT NULL,
  order_id        TEXT,
  outcome         TEXT,
  created_at_ns   INTEGER NOT NULL,
  settled_at_ns   INTEGER
) STRICT;
-- The open human reconcile requests are counted after every execution frame
-- (`DurableExecution::counts`), and this table keeps a receipt of every frame
-- for the life of the file: the count reads the few requests through this
-- index instead of scanning every receipt, a cost that grew with the day.
CREATE INDEX IF NOT EXISTS ix_idempotency_reconcile_requested
  ON idempotency_keys (scope) WHERE outcome = 'RECONCILE_REQUESTED';
