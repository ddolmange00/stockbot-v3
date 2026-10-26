-- Runtime generation 30 (정민님 2026-10-27): a recorded session close moved by a ledger
-- correction applied after it — a FILL_PRICE restatement of a fill the close had already
-- counted (the 2026-10-26 US paper close counted a sell at 100,000 that filled at 10.0000).
--
-- runtime_nav_point stays as recorded (immutable). One row per close per correction,
-- append-only: delta_raw is the realized change the correction made to the account's ledger,
-- at the account's scale, which the close's book at cost and its NAV both counted. A reader
-- of a close (the daily loss limit's opening, nav_close_before) adds Σ delta_raw of its rows.
-- restatement_seq names the execution_restatements row of the correction, source why.

CREATE TABLE IF NOT EXISTS runtime_nav_restatement (
  restatement_seq INTEGER NOT NULL CHECK (restatement_seq > 0),
  account_id      TEXT    NOT NULL,
  session_date    TEXT    NOT NULL,
  scale           INTEGER NOT NULL CHECK (scale BETWEEN 0 AND 18),
  delta_raw       INTEGER NOT NULL,
  applied_at_ns   INTEGER NOT NULL CHECK (applied_at_ns >= 0),
  source          TEXT    NOT NULL CHECK (length(source) BETWEEN 1 AND 1000),
  PRIMARY KEY (restatement_seq, account_id, session_date),
  FOREIGN KEY (account_id, session_date) REFERENCES runtime_nav_point (account_id, session_date)
) STRICT;

CREATE TRIGGER IF NOT EXISTS runtime_nav_restatement_no_update
  BEFORE UPDATE ON runtime_nav_restatement
  BEGIN SELECT RAISE(ABORT, 'runtime_nav_restatement is append-only'); END;
CREATE TRIGGER IF NOT EXISTS runtime_nav_restatement_no_delete
  BEFORE DELETE ON runtime_nav_restatement
  BEGIN SELECT RAISE(ABORT, 'runtime_nav_restatement is append-only'); END;
