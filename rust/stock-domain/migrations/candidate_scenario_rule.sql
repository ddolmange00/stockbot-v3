-- runtime.sqlite generation 25 (c2, lead 46 2026-10-13): a SCENARIO_READY candidate's scenario
-- is revised before any entry (TRADING-PIPELINE §7-3) — `CandidateRegistry::revise_scenario`,
-- the next revision of the same scenario. A change of `$.scenario` is admitted only as that
-- revision — the same `scenario_id`, the revision one more — and every other rewrite stays
-- refused. Generation 29 (FIX-1025 B7) keeps the rule and drops the replaced revisions'
-- history (`candidate_scenario_history`): the day's record of a scenario is
-- `candidate_day.scenario_json` (day_records.sql).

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
