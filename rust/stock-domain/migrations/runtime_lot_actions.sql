-- Runtime generation 21: capital actions applied to the execution lot book
-- (plan/LIVE.md LIVE-12, owner 2026-10-11 — a split, reverse split, bonus issue
-- or capital reduction by consolidation while a lot is held).
--
-- One row per (account, instrument, ledger action, revision) the runtime applied
-- to its lots: the share factor qty_num/qty_den (new shares per old share, prices
-- by the reciprocal), the first session on the new basis, and after_causal_seq —
-- the last execution_lot_events row the lots had absorbed when the action was
-- applied, so a rebuild replays fills and actions in the order they happened.
-- Fills stay in execution_lot_events as the broker stated them, in the shares of
-- their own day; nothing there is rewritten. A later revision of the same action
-- is a new row (the lot book re-bases again from the quantities before the
-- action). Append-only.

CREATE TABLE IF NOT EXISTS execution_lot_actions (
  action_seq        INTEGER PRIMARY KEY AUTOINCREMENT,
  account_id        TEXT    NOT NULL CHECK (length(account_id) BETWEEN 1 AND 128),
  instrument_id     TEXT    NOT NULL CHECK (length(instrument_id) BETWEEN 1 AND 64),
  action_id         TEXT    NOT NULL CHECK (length(action_id) BETWEEN 1 AND 256),
  revision          INTEGER NOT NULL CHECK (revision >= 0),
  -- The first session on the new basis, market-local.
  ex_date           TEXT    NOT NULL CHECK (ex_date GLOB
                              '[0-9][0-9][0-9][0-9]-[0-1][0-9]-[0-3][0-9]'),
  qty_num           INTEGER NOT NULL CHECK (qty_num BETWEEN 1 AND 1000000000),
  qty_den           INTEGER NOT NULL CHECK (qty_den BETWEEN 1 AND 1000000000),
  after_causal_seq  INTEGER NOT NULL CHECK (after_causal_seq >= 0),
  applied_at_ns     INTEGER NOT NULL CHECK (applied_at_ns >= 0),
  UNIQUE (account_id, instrument_id, action_id, revision)
) STRICT;
CREATE INDEX IF NOT EXISTS ix_execution_lot_actions_book
  ON execution_lot_actions(account_id, instrument_id, action_seq);

CREATE TRIGGER IF NOT EXISTS execution_lot_actions_no_update
  BEFORE UPDATE ON execution_lot_actions
  BEGIN SELECT RAISE(ABORT, 'execution_lot_actions is append-only'); END;
CREATE TRIGGER IF NOT EXISTS execution_lot_actions_no_delete
  BEFORE DELETE ON execution_lot_actions
  BEGIN SELECT RAISE(ABORT, 'execution_lot_actions is append-only'); END;
