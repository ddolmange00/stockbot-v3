-- data/state/human.sqlite  --  single writer = stock-surface
-- ARCHITECTURE.md 2 (HumanCommand durable intake) / STRATEGY.md 14 (Human Decision Ledger).
--
-- writer_lease lives in migrations/lease.sql and is applied before this file.
--
-- user_version 2 is that lease table, not this one: these tables are unchanged
-- since generation 1, and the generation moved only because lease.sql renamed
-- acquired_at_unix_s / heartbeat_unix_s to *_ns. sqlite/migrate.rs carries a
-- generation-1 file forward with that one step.

-- Durable-before-action: a command is persisted here before anything acts on it,
-- so a crash between "clicked" and "done" is recoverable rather than ambiguous.
-- `state` mirrors stock_domain::human::HumanCommandState exactly.
CREATE TABLE IF NOT EXISTS human_commands (
  command_id     TEXT    NOT NULL PRIMARY KEY,
  kind           TEXT    NOT NULL,
  issued_by      TEXT    NOT NULL,
  payload_json   TEXT    NOT NULL,
  state          TEXT    NOT NULL
                   CHECK (state IN ('RECEIVED', 'DISPATCHED', 'APPLIED', 'REJECTED')),
  reject_reason  TEXT,               -- NULL unless state = REJECTED
  issued_at_ns   INTEGER NOT NULL,
  applied_at_ns  INTEGER             -- NULL until applied
) STRICT;
CREATE INDEX IF NOT EXISTS ix_human_commands_state
  ON human_commands (state, issued_at_ns);

-- What the human did and what the brain thought at the same moment. Both sides
-- are kept: a human sell against a brain hold is recorded as a divergence, never
-- rewritten as if the brain had decided it.
CREATE TABLE IF NOT EXISTS human_decision_events (
  event_id           TEXT    NOT NULL PRIMARY KEY,
  account_id         TEXT    NOT NULL,
  instrument_id      TEXT    NOT NULL,
  human_action       TEXT    NOT NULL
                       CHECK (human_action IN ('BUY', 'SELL', 'ADD', 'REDUCE', 'OVERRIDE')),
  brain_intent       TEXT    NOT NULL,   -- what the brain wanted at that moment
  divergence         INTEGER NOT NULL CHECK (divergence IN (0, 1)),
  qty_raw            INTEGER,
  qty_scale          INTEGER,
  price_raw          INTEGER,
  price_scale        INTEGER,
  scenario_id        TEXT,
  scenario_revision  INTEGER,
  brain_context_json TEXT    NOT NULL,   -- candidate/scenario/position/market snapshot
  note               TEXT,
  occurred_at_ns     INTEGER NOT NULL,
  ingested_at_ns     INTEGER NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS ix_human_decision_instrument
  ON human_decision_events (instrument_id, occurred_at_ns);
