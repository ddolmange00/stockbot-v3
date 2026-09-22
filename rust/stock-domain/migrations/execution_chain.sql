-- Shared durable semantic envelope. In runtime.sqlite these are requests and
-- execd receipts; only execution.sqlite is broker truth. Every producer uses
-- its existing fenced WriterConnection and commits the IPC outbox with effects.
CREATE TABLE IF NOT EXISTS execution_intents (
  intent_id TEXT NOT NULL PRIMARY KEY,
  account_id TEXT NOT NULL,
  instrument_id TEXT NOT NULL,
  request_json TEXT NOT NULL CHECK(json_valid(request_json)),
  record_json TEXT NOT NULL CHECK(json_valid(record_json)),
  allocator_json TEXT CHECK(allocator_json IS NULL OR json_valid(allocator_json)),
  updated_at_ns INTEGER NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS execution_events (
  causal_seq INTEGER PRIMARY KEY AUTOINCREMENT,
  event_id TEXT NOT NULL UNIQUE,
  intent_id TEXT NOT NULL REFERENCES execution_intents(intent_id),
  event_json TEXT NOT NULL CHECK(json_valid(event_json)),
  occurred_at_ns INTEGER NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS ix_execution_events_intent
  ON execution_events(intent_id, causal_seq);
CREATE TRIGGER IF NOT EXISTS execution_events_no_update BEFORE UPDATE ON execution_events
  BEGIN SELECT RAISE(ABORT, 'execution_events is immutable'); END;
CREATE TRIGGER IF NOT EXISTS execution_events_no_delete BEFORE DELETE ON execution_events
  BEGIN SELECT RAISE(ABORT, 'execution_events is immutable'); END;

-- A fresh MATCHED observation alone is insufficient: unresolved order findings
-- and unapplied durable execution handoffs must also be clear at admission.
CREATE TABLE IF NOT EXISTS execution_truth (
  account_id TEXT NOT NULL,
  instrument_id TEXT NOT NULL,
  observation_id TEXT NOT NULL,
  state TEXT NOT NULL CHECK(state IN ('MATCHED','DIVERGED_UNKNOWN','RECOVERING')),
  observed_at_ns INTEGER NOT NULL,
  valid_until_ns INTEGER NOT NULL CHECK(valid_until_ns >= observed_at_ns),
  evidence_json TEXT NOT NULL CHECK(json_valid(evidence_json)),
  PRIMARY KEY(account_id, instrument_id)
) STRICT;
