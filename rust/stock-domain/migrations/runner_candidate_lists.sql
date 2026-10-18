-- data/state/runtime.sqlite (runner display facts)  --  single writer = stock-runtime
-- Generation 28 (plan/impl/FLOW-1018.md §1-3, T1.3b, lead 10-18): the runner's watch and
-- candidate lists — display facts derived mechanically from the scan's candidate registry and the
-- entry machine, never a new judgement — each row with its scores
-- (`stock_strategy::runner_facts::RunnerCandidateListDoc`, `runner_candidate_lists.v1`), and the
-- append-only record of every move on and off them (`runner_candidate_list_event.v1`). Published
-- beside the decisions and never read back by them, as runner_facts.sql's; the desk shows them
-- under its own interest list (C10: a desk-owned ledger, not this file).
--
-- The lists hold one snapshot at a time, as runner_structure_confluence: a publication replaces
-- the whole set in one transaction (DELETE then INSERT), so a candidate that left both lists
-- disappears rather than aging in place; UPDATE is refused. One row per candidate (two packages
-- may watch one instrument; the desk groups them).
--
-- What the runner writes (stock-host `composition/candidate_lists.rs`): a candidate
-- SCENARIO_READY whose entry is WATCH is on the watch list, and so is one whose entry the entry
-- machine left ARMED from an earlier session (it disarms only on a later scan; the candidate list
-- is the session's); one whose entry is TRIGGERED or ORDER_PENDING, or ARMED in the session now in
-- progress, is on the candidate list. Every row is scored on what is known without a trigger
-- (`PREVIEW`), its `first_filter` UNJUDGED with why (the §1-1 screen is not produced yet, T1.1)
-- and its arm distance blank with why (the entry kernel states none yet). What the table admits
-- beyond that is not written yet: a candidate row scored on its trigger's card (`TRIGGER` — no
-- trigger card is kept for a row to state), `first_filter` PASS (a FAIL never lists), and a
-- candidate listed before the open because its last close is in its arm band (that needs the
-- entry kernel's distance to the arm line).
--
-- The events are the lists' own record (FLOW §1-3 "전이 기록"): a table, not the decision tape — a
-- display transition no decision reads gets no tape step (lead 10-18). Append-only: UPDATE and
-- DELETE are refused. Each event names its move (`from_list` → `to_list`, `NONE` = on neither
-- list) and why (`reason`: the entry state reached, `ENTRY_WATCH`, `SESSION_PASSED`, the
-- candidate's terminal reason, `LOT_OPENED`, `NOT_SCENARIO_READY`, `NO_ENTRY`, `CANDIDATE_GONE`).
--
-- The JSON columns are the authority; the columns beside them are the keys a reader selects on,
-- each CHECKed against the field it mirrors with `IS`.
--
-- Applied as part of RUNTIME_DDL, and by the 27 -> 28 step (additive, empty).
CREATE TABLE IF NOT EXISTS runner_candidate_lists (
  candidate_id     TEXT    NOT NULL PRIMARY KEY CHECK (length(candidate_id) > 0),
  instrument_id    TEXT    NOT NULL CHECK (length(instrument_id) > 0),
  market           TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  list             TEXT    NOT NULL CHECK (list IN ('WATCH', 'CANDIDATE')),
  entry_state      TEXT    NOT NULL CHECK (entry_state IN ('WATCH', 'ARMED', 'TRIGGERED', 'ORDER_PENDING')),
  score_basis      TEXT    NOT NULL CHECK (score_basis IN ('PREVIEW', 'TRIGGER')),
  first_filter     TEXT    NOT NULL CHECK (first_filter IN ('PASS', 'UNJUDGED')),
  since_ns         INTEGER NOT NULL CHECK (since_ns >= 0),
  published_at_ns  INTEGER NOT NULL CHECK (published_at_ns >= since_ns),
  list_json        TEXT    NOT NULL CHECK (json_valid(list_json)),
  CHECK (list = 'CANDIDATE' OR (entry_state IN ('WATCH', 'ARMED') AND score_basis = 'PREVIEW')),
  CHECK ('runner_candidate_lists.v1' IS json_extract(list_json, '$.schema')),
  CHECK (candidate_id IS json_extract(list_json, '$.candidate_id')),
  CHECK (instrument_id IS json_extract(list_json, '$.instrument_id')),
  CHECK (market IS json_extract(list_json, '$.market')),
  CHECK (list IS json_extract(list_json, '$.list')),
  CHECK (entry_state IS json_extract(list_json, '$.entry_state')),
  CHECK (score_basis IS json_extract(list_json, '$.score_basis')),
  CHECK (first_filter IS json_extract(list_json, '$.first_filter')),
  CHECK (since_ns IS json_extract(list_json, '$.since_ns')),
  CHECK (published_at_ns IS json_extract(list_json, '$.published_at_ns'))
) STRICT;
CREATE INDEX IF NOT EXISTS ix_runner_candidate_lists_market
  ON runner_candidate_lists (market, list);
CREATE TRIGGER IF NOT EXISTS runner_candidate_lists_no_update
  BEFORE UPDATE ON runner_candidate_lists
  BEGIN SELECT RAISE(ABORT, 'runner_candidate_lists is replaced, never updated'); END;

CREATE TABLE IF NOT EXISTS runner_candidate_list_events (
  candidate_id     TEXT    NOT NULL CHECK (length(candidate_id) > 0),
  at_ns            INTEGER NOT NULL CHECK (at_ns >= 0),
  kind             TEXT    NOT NULL CHECK (kind IN ('WATCH_ADDED', 'PROMOTED', 'DEMOTED', 'DROPPED')),
  instrument_id    TEXT    NOT NULL CHECK (length(instrument_id) > 0),
  market           TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  from_list        TEXT    NOT NULL CHECK (from_list IN ('NONE', 'WATCH', 'CANDIDATE')),
  to_list          TEXT    NOT NULL CHECK (to_list IN ('NONE', 'WATCH', 'CANDIDATE')),
  reason           TEXT    NOT NULL CHECK (length(reason) > 0),
  event_json       TEXT    NOT NULL CHECK (json_valid(event_json)),
  PRIMARY KEY (candidate_id, at_ns, kind),
  CHECK (
       (kind = 'WATCH_ADDED' AND from_list = 'NONE' AND to_list = 'WATCH')
    OR (kind = 'PROMOTED' AND from_list IN ('NONE', 'WATCH') AND to_list = 'CANDIDATE')
    OR (kind = 'DEMOTED' AND from_list = 'CANDIDATE' AND to_list = 'WATCH')
    OR (kind = 'DROPPED' AND from_list IN ('WATCH', 'CANDIDATE') AND to_list = 'NONE')
  ),
  CHECK ('runner_candidate_list_event.v1' IS json_extract(event_json, '$.schema')),
  CHECK (candidate_id IS json_extract(event_json, '$.candidate_id')),
  CHECK (at_ns IS json_extract(event_json, '$.at_ns')),
  CHECK (kind IS json_extract(event_json, '$.kind')),
  CHECK (instrument_id IS json_extract(event_json, '$.instrument_id')),
  CHECK (market IS json_extract(event_json, '$.market')),
  CHECK (from_list IS json_extract(event_json, '$.from_list')),
  CHECK (to_list IS json_extract(event_json, '$.to_list')),
  CHECK (reason IS json_extract(event_json, '$.reason'))
) STRICT;
CREATE INDEX IF NOT EXISTS ix_runner_candidate_list_events_market
  ON runner_candidate_list_events (market, at_ns);
CREATE TRIGGER IF NOT EXISTS runner_candidate_list_events_no_update
  BEFORE UPDATE ON runner_candidate_list_events
  BEGIN SELECT RAISE(ABORT, 'runner_candidate_list_events is append-only'); END;
CREATE TRIGGER IF NOT EXISTS runner_candidate_list_events_no_delete
  BEFORE DELETE ON runner_candidate_list_events
  BEGIN SELECT RAISE(ABORT, 'runner_candidate_list_events is append-only'); END;
