-- Account controls and command receipts are committed with kill_switch by the
-- runtime writer. Missing or contradictory pairs are unreadable, never OFF.
CREATE TABLE IF NOT EXISTS human_account_control (
  account_id TEXT PRIMARY KEY,
  revision INTEGER NOT NULL CHECK(revision >= 0),
  paused INTEGER NOT NULL CHECK(paused IN (0,1)),
  reconcile_requested INTEGER NOT NULL CHECK(reconcile_requested IN (0,1)),
  last_command_id TEXT NOT NULL,
  updated_at_ns INTEGER NOT NULL CHECK(updated_at_ns > 0)
) STRICT;
CREATE TABLE IF NOT EXISTS human_runtime_receipts (
  command_id TEXT PRIMARY KEY,
  account_id TEXT NOT NULL,
  request_json TEXT NOT NULL,
  receipt_json TEXT NOT NULL
) STRICT;
CREATE TRIGGER IF NOT EXISTS human_receipt_no_update BEFORE UPDATE ON human_runtime_receipts
  BEGIN SELECT RAISE(ABORT, 'human_runtime_receipts is immutable'); END;
CREATE TRIGGER IF NOT EXISTS human_receipt_no_delete BEFORE DELETE ON human_runtime_receipts
  BEGIN SELECT RAISE(ABORT, 'human_runtime_receipts is immutable'); END;
-- Controlled handoff is an intent, never evidence of a broker fill.
CREATE TABLE IF NOT EXISTS human_execution_handoffs (
  command_id TEXT PRIMARY KEY REFERENCES human_runtime_receipts(command_id),
  account_id TEXT NOT NULL,
  handoff_json TEXT NOT NULL,
  enqueued INTEGER NOT NULL DEFAULT 0 CHECK(enqueued IN (0,1))
) STRICT;
CREATE TRIGGER IF NOT EXISTS human_handoff_identity BEFORE UPDATE ON human_execution_handoffs
  WHEN NEW.command_id IS NOT OLD.command_id OR NEW.account_id IS NOT OLD.account_id
    OR NEW.handoff_json IS NOT OLD.handoff_json OR NEW.enqueued < OLD.enqueued
  BEGIN SELECT RAISE(ABORT, 'human_execution_handoffs is immutable'); END;
CREATE TRIGGER IF NOT EXISTS human_handoff_no_delete BEFORE DELETE ON human_execution_handoffs
  BEGIN SELECT RAISE(ABORT, 'human_execution_handoffs is immutable'); END;
