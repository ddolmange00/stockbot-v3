-- Runtime generation 18: the research attempts (IMP-70 §1, plan/MEA.md MEA-15 §1).
--
-- A research run registers its TrialSpec in trial_registry BEFORE it starts
-- (append-only, keyed by the spec hash) and then records an attempt here: one
-- RUNNING row committed before the run, and at most one terminal row after it.
-- A crash leaves the RUNNING row and the trial's input pins — the start and
-- what it read survive; a failed, cancelled or empty run is a terminal row, not
-- an absence. Running the same spec again is a new attempt of the same trial
-- (same trial_spec_hash, so distinct_trials does not grow), never a new trial.
--
-- A SUCCEEDED attempt names the capsule it produced by (trial_spec_hash,
-- replay_mode) and that capsule must already be recorded.

CREATE TABLE IF NOT EXISTS research_attempt (
  attempt_id      TEXT    NOT NULL CHECK (length(attempt_id) BETWEEN 1 AND 128),
  -- 0 = the RUNNING start, 1 = the terminal outcome.
  seq             INTEGER NOT NULL CHECK (seq IN (0, 1)),
  trial_spec_hash TEXT    NOT NULL
                  REFERENCES trial_registry(trial_spec_hash),
  status          TEXT    NOT NULL CHECK (status IN (
                    'RUNNING', 'SUCCEEDED', 'FAILED', 'CANCELLED', 'INSUFFICIENT_DATA')),
  -- Why a run did not succeed (and, for INSUFFICIENT_DATA, which input fell short).
  reason          TEXT    CHECK (reason IS NULL OR length(reason) BETWEEN 1 AND 4000),
  -- The capsule a SUCCEEDED attempt produced: repro_capsules(trial_spec_hash, replay_mode).
  replay_mode     TEXT    CHECK (replay_mode IS NULL OR replay_mode IN (
                    'IDEAL_PIT_REPLAY', 'DELIVERY_REPLAY', 'SHADOW_REPLAY')),
  at_ns           INTEGER NOT NULL CHECK (at_ns >= 0),
  PRIMARY KEY (attempt_id, seq),
  CHECK ((seq = 0) = (status = 'RUNNING')),
  CHECK ((status = 'SUCCEEDED') = (replay_mode IS NOT NULL)),
  CHECK (status IN ('RUNNING', 'SUCCEEDED') OR reason IS NOT NULL)
) STRICT;

CREATE INDEX IF NOT EXISTS research_attempt_by_trial
  ON research_attempt(trial_spec_hash, attempt_id);

-- The outcome follows its own start: same attempt, same trial, not before it.
CREATE TRIGGER IF NOT EXISTS research_attempt_outcome_follows_start
  BEFORE INSERT ON research_attempt
  WHEN NEW.seq = 1 AND NOT EXISTS (
    SELECT 1 FROM research_attempt AS s
     WHERE s.attempt_id = NEW.attempt_id AND s.seq = 0
       AND s.trial_spec_hash = NEW.trial_spec_hash AND s.at_ns <= NEW.at_ns)
  BEGIN
    SELECT RAISE(ABORT, 'research_attempt outcome needs its own earlier RUNNING start');
  END;
-- A success points at a capsule that exists.
CREATE TRIGGER IF NOT EXISTS research_attempt_success_has_capsule
  BEFORE INSERT ON research_attempt
  WHEN NEW.status = 'SUCCEEDED' AND NOT EXISTS (
    SELECT 1 FROM repro_capsules AS c
     WHERE c.trial_spec_hash = NEW.trial_spec_hash AND c.replay_mode = NEW.replay_mode)
  BEGIN
    SELECT RAISE(ABORT, 'research_attempt SUCCEEDED names a capsule that is not recorded');
  END;
CREATE TRIGGER IF NOT EXISTS research_attempt_no_update
  BEFORE UPDATE ON research_attempt
  BEGIN SELECT RAISE(ABORT, 'research_attempt is immutable'); END;
CREATE TRIGGER IF NOT EXISTS research_attempt_no_delete
  BEFORE DELETE ON research_attempt
  BEGIN SELECT RAISE(ABORT, 'research_attempt is immutable'); END;
