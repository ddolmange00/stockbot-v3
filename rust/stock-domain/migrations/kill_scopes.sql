-- Scoped kill switches (runtime.sqlite generation 24, lead 46 2026-10-13): the
-- account kill's contract on one strategy or one instrument of an account - new
-- risk of that scope refused, its resting buys withdrawn, exits never held;
-- engaged and released only by the operator's human command, each one moving the
-- account's control revision (`human_account_control`) in the same transaction,
-- so a release is checked against the revision the operator read. A row is the
-- scope's latest state; a released scope keeps its row (engaged = 0).
CREATE TABLE IF NOT EXISTS kill_scopes (
  account_id TEXT NOT NULL CHECK(length(account_id) BETWEEN 1 AND 128),
  scope_kind TEXT NOT NULL CHECK(scope_kind IN ('STRATEGY','INSTRUMENT')),
  scope_id TEXT NOT NULL CHECK(length(scope_id) BETWEEN 1 AND 256),
  engaged INTEGER NOT NULL CHECK(engaged IN (0,1)),
  reason TEXT NOT NULL CHECK(length(reason) BETWEEN 1 AND 512),
  engaged_at_unix_s INTEGER NOT NULL CHECK(engaged_at_unix_s >= 0),
  actor TEXT NOT NULL CHECK(length(actor) BETWEEN 1 AND 256),
  updated_at_ns INTEGER NOT NULL CHECK(updated_at_ns > 0),
  PRIMARY KEY (account_id, scope_kind, scope_id)
) STRICT;
