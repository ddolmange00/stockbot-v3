-- runtime.sqlite generation 25 (c2, lead 46 2026-10-13): a SCENARIO_READY candidate's scenario
-- is revised before any entry (TRADING-PIPELINE §7-3: PB-BRK → PB-BRK-PB once the breakout is
-- confirmed, the support revisions SCENARIO_NEXT_SUPPORT / SCENARIO_BREAKOUT_TO_SUPPORT) —
-- `CandidateRegistry::revise_scenario`, the next revision of the same scenario. Generation 9's
-- `candidate_record_document_history_is_kept` refused every change of `$.scenario` once set, so
-- the durable tick could not write a revision. From here a change of `$.scenario` is admitted
-- only as that revision — the same `scenario_id`, the revision one more — and every other
-- rewrite stays refused; the revision it replaces is kept, append-only, in
-- `candidate_scenario_history` (the history is still kept, now beside the record).

-- Each scenario revision a later one replaced, as the record held it: keyed by the candidate and
-- the replaced revision; `replaced_by_row_version` the candidate row's version that replaced it.
CREATE TABLE IF NOT EXISTS candidate_scenario_history (
  candidate_id            TEXT    NOT NULL,
  revision                INTEGER NOT NULL CHECK (revision >= 1),
  scenario_json           TEXT    NOT NULL CHECK (json_valid(scenario_json)),
  replaced_by_row_version INTEGER NOT NULL CHECK (replaced_by_row_version >= 1),
  PRIMARY KEY (candidate_id, revision),
  CHECK (revision IS json_extract(scenario_json, '$.revision'))
);

CREATE TRIGGER IF NOT EXISTS candidate_scenario_history_no_update
  BEFORE UPDATE ON candidate_scenario_history
  BEGIN SELECT RAISE(ABORT, 'candidate_scenario_history is immutable'); END;

CREATE TRIGGER IF NOT EXISTS candidate_scenario_history_no_delete
  BEFORE DELETE ON candidate_scenario_history
  BEGIN SELECT RAISE(ABORT, 'candidate_scenario_history is immutable'); END;

-- The history no column of `candidate_record` mirrors is kept: all four clocks of the
-- discovery, and the observation instant, the readiness instant and the scenario from the write
-- that set them on. CandidateRegistry sets each once (discover, the move to OBSERVING,
-- attach_scenario), so a later write that changes or clears one is a rewrite — save, since
-- generation 25, the scenario's next revision of the same scenario. A document that is not JSON
-- is the json_valid CHECK's refusal, not a parse error here. (Generations 9–24 had this rule in
-- `lifecycle.sql` without the revision; the 24 → 25 step drops it first.)
CREATE TRIGGER IF NOT EXISTS candidate_record_document_history_is_kept
  BEFORE UPDATE ON candidate_record
  WHEN CASE WHEN json_valid(NEW.record_json) THEN
         json_extract(NEW.record_json, '$.created') IS NOT json_extract(OLD.record_json, '$.created')
         OR (json_extract(OLD.record_json, '$.observing_at_ns') IS NOT NULL
             AND json_extract(NEW.record_json, '$.observing_at_ns')
                 IS NOT json_extract(OLD.record_json, '$.observing_at_ns'))
         OR (json_extract(OLD.record_json, '$.ready_at_ns') IS NOT NULL
             AND json_extract(NEW.record_json, '$.ready_at_ns')
                 IS NOT json_extract(OLD.record_json, '$.ready_at_ns'))
         OR (json_extract(OLD.record_json, '$.scenario') IS NOT NULL
             AND json_extract(NEW.record_json, '$.scenario')
                 IS NOT json_extract(OLD.record_json, '$.scenario')
             AND NOT (json_extract(NEW.record_json, '$.scenario.scenario_id')
                        IS json_extract(OLD.record_json, '$.scenario.scenario_id')
                      AND json_extract(NEW.record_json, '$.scenario.revision')
                        IS json_extract(OLD.record_json, '$.scenario.revision') + 1))
       ELSE 0 END
  BEGIN SELECT RAISE(ABORT, 'candidate_record is immutable'); END;

-- The revision a revision replaced is kept.
CREATE TRIGGER IF NOT EXISTS candidate_record_scenario_history_is_appended
  AFTER UPDATE ON candidate_record
  WHEN json_extract(OLD.record_json, '$.scenario') IS NOT NULL
   AND json_extract(NEW.record_json, '$.scenario')
       IS NOT json_extract(OLD.record_json, '$.scenario')
  BEGIN
    INSERT INTO candidate_scenario_history
      (candidate_id, revision, scenario_json, replaced_by_row_version)
    VALUES (
      OLD.candidate_id,
      json_extract(OLD.record_json, '$.scenario.revision'),
      json_extract(OLD.record_json, '$.scenario'),
      NEW.row_version
    );
  END;
