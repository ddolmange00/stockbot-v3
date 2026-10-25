-- Runtime generation 29 (FIX-1025 B2): where the runner stands in
-- `execution_events` — the one value of the runner's own beyond the rows it
-- keeps that a restart needs. Until generation 29 it travelled in the runner
-- journal's carry; the 28 → 29 step takes it from the newest carry before the
-- journal goes (`migrate::RUNTIME_RUNNER_CURSOR_28_TO_29`).
--
-- One row, written in the tick's own commit when the cursor moved. No row is
-- a runner that never committed past an execution event: the boot then starts
-- from the lowest cursor its open lots applied (`runner.rs`, "Boot").
CREATE TABLE IF NOT EXISTS runner_cursor (
  id               INTEGER NOT NULL PRIMARY KEY CHECK (id = 1),
  execution_cursor INTEGER NOT NULL CHECK (execution_cursor >= 0),
  committed_at_ns  INTEGER NOT NULL CHECK (committed_at_ns >= 0)
) STRICT;

-- An event applied is applied: the cursor never moves back.
CREATE TRIGGER IF NOT EXISTS runner_cursor_never_rewinds
  BEFORE UPDATE ON runner_cursor
  WHEN NEW.execution_cursor < OLD.execution_cursor
  BEGIN SELECT RAISE(ABORT, 'runner_cursor never rewinds'); END;
CREATE TRIGGER IF NOT EXISTS runner_cursor_no_delete
  BEFORE DELETE ON runner_cursor
  BEGIN SELECT RAISE(ABORT, 'runner_cursor is kept'); END;
