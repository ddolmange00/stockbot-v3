-- data/state/runtime.sqlite (candidate supersession)  --  single writer = stock-runtime
-- plan/S8.md §C ("상태 있는 모듈은 어떤 시점에 교체 가능한가": an open candidate
-- is closed by an explicit event, never silently re-pinned) · owner decision
-- 2026-10-05 (S04_SWING_BREAKOUT 1.3.0 before the first start). Generation 17,
-- added in place before any live file reached 17.
--
-- What these rows are: the link from a candidate an operator closed SUPERSEDED
-- to the version that supersedes it (`stockctl packages supersede`,
-- stock_host::packages::supersede). The close itself is the candidate's own
-- row: candidate_record moves to CLOSED with terminal_reason SUPERSEDED and
-- ended_at_ns = the command's instant, through the lifecycle kernel's
-- transition (CandidateRegistry::close) and the durable tick's optimistic
-- UPDATE. The record has no field for the successor, and the kernel's wire is
-- not widened for one: this row carries it — the registered package of the
-- new version — and who decided it, as deployment_set records who activated a
-- revision. Nothing is carried over: the new version discovers its own
-- candidates.
--
-- A SUPERSEDED close without a row here is the runner's own: a newer detection
-- of the same version replacing an open candidate (stock-host
-- composition/discovery.rs, DETECTION_SUPERSEDED).
--
-- A row names a candidate already closed SUPERSEDED at the row's instant, of
-- the strategy and version the row says, and a registered package of that
-- strategy at another version. UPDATE and DELETE are refused.
--
-- Applied as part of RUNTIME_DDL, and only there.
CREATE TABLE IF NOT EXISTS candidate_supersession (
  candidate_id  TEXT    NOT NULL PRIMARY KEY REFERENCES candidate_record (candidate_id),
  strategy_id   TEXT    NOT NULL,
  from_version  TEXT    NOT NULL,
  to_version    TEXT    NOT NULL CHECK (to_version <> from_version),
  to_package_id TEXT    NOT NULL REFERENCES package_record (package_id),
  -- The command's instant: the candidate's ended_at_ns.
  decided_at_ns INTEGER NOT NULL CHECK (decided_at_ns >= 0),
  actor         TEXT    NOT NULL CHECK (trim(actor, char(9, 10, 11, 12, 13, 32)) <> ''),
  reason        TEXT    NOT NULL CHECK (trim(reason, char(9, 10, 11, 12, 13, 32)) <> '')
) STRICT;
CREATE INDEX IF NOT EXISTS ix_candidate_supersession_strategy
  ON candidate_supersession (strategy_id, from_version, decided_at_ns);
CREATE TRIGGER IF NOT EXISTS candidate_supersession_names_a_superseded_candidate
  BEFORE INSERT ON candidate_supersession
  WHEN NOT EXISTS (SELECT 1 FROM candidate_record WHERE candidate_id = NEW.candidate_id
                     AND strategy_id = NEW.strategy_id
                     AND strategy_version = NEW.from_version
                     AND state = 'CLOSED' AND terminal_reason = 'SUPERSEDED'
                     AND ended_at_ns = NEW.decided_at_ns)
  BEGIN
    SELECT RAISE(ABORT, 'candidate_supersession must name a candidate of its strategy and version closed SUPERSEDED at its instant');
  END;
CREATE TRIGGER IF NOT EXISTS candidate_supersession_names_the_successor_package
  BEFORE INSERT ON candidate_supersession
  WHEN NOT EXISTS (SELECT 1 FROM package_record WHERE package_id = NEW.to_package_id
                     AND strategy_id = NEW.strategy_id AND version = NEW.to_version)
  BEGIN
    SELECT RAISE(ABORT, 'candidate_supersession must name a registered package of its strategy at its version');
  END;
CREATE TRIGGER IF NOT EXISTS candidate_supersession_no_update
  BEFORE UPDATE ON candidate_supersession
  BEGIN SELECT RAISE(ABORT, 'candidate_supersession is immutable'); END;
CREATE TRIGGER IF NOT EXISTS candidate_supersession_no_delete
  BEFORE DELETE ON candidate_supersession
  BEGIN SELECT RAISE(ABORT, 'candidate_supersession is immutable'); END;
