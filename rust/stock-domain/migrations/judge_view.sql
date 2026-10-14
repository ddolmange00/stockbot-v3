-- Runtime generation 26: the judgment layer's display (judgment-layer design §14-2 G13, lead
-- 10-14; joined to the 25 -> 26 step beside the handoff resolutions and waits). One row per
-- (entity, machine): the machine's state now with its typed arguments, the memory it keeps,
-- its last chosen row and what each other row of the state waits for, under the table it was
-- judged by. A current statement, not history: the tick that changes an entity replaces all of
-- its rows in the tick's own transaction (`commit_tick`), and the tick that makes it terminal
-- deletes them — the history is the tape and the no-trade / hold records. The desk reads it
-- and never writes it; no decision reads it.
--
-- A held lot (`LOT`, `entity_id` = its position id) has a row per machine it keeps: `pm`,
-- `exit`, `extended`, the zone's `zone.resist` / `zone.support` / `zone.add` / `zone.tp`,
-- `invalid`, `ladder` (one row for the lot, each rung's state in `state_args_json`, design
-- appendix D) and `ladder.rearm` where the lot has them — and `gate.freeze`: the §7-1c warn
-- filing that freezes the lot's new legs (`Frozen`, the filing in `state_args_json`) or none
-- (`Clear`). `state_args_json` and `memory_json` are objects and `waiting_json` an array, each
-- written with its keys sorted, so the same state is the same bytes.
CREATE TABLE IF NOT EXISTS judge_view (
  entity_kind     TEXT    NOT NULL CHECK (entity_kind IN ('LOT', 'CANDIDATE', 'ENTRY_REQUEST')),
  entity_id       TEXT    NOT NULL CHECK (length(entity_id) BETWEEN 1 AND 512),
  account_id      TEXT    NOT NULL CHECK (length(account_id) BETWEEN 1 AND 128),
  instrument_id   TEXT    NOT NULL CHECK (length(instrument_id) BETWEEN 1 AND 128),
  machine         TEXT    NOT NULL CHECK (length(machine) BETWEEN 1 AND 64
                                          AND machine NOT GLOB '*[^a-z0-9_.]*'),
  state           TEXT    NOT NULL CHECK (length(state) BETWEEN 1 AND 64),
  state_args_json TEXT    NOT NULL CHECK (json_valid(state_args_json)
                                          AND json_type(state_args_json) = 'object'),
  memory_json     TEXT    NOT NULL CHECK (json_valid(memory_json)
                                          AND json_type(memory_json) = 'object'),
  -- The last row chosen other than the default row; all five NULL until there is one.
  last_row        TEXT    CHECK (last_row IS NULL OR length(last_row) BETWEEN 1 AND 128),
  -- The reason registry's key (owner machine, code).
  last_owner      TEXT    CHECK (last_owner IS NULL OR (length(last_owner) BETWEEN 1 AND 64
                                          AND last_owner NOT GLOB '*[^a-z0-9_.]*')),
  last_code       TEXT    CHECK (last_code IS NULL OR (length(last_code) BETWEEN 1 AND 128
                                          AND last_code NOT GLOB '*[^A-Za-z0-9_:<>]*')),
  last_truth_json TEXT    CHECK (last_truth_json IS NULL OR (json_valid(last_truth_json)
                                          AND json_type(last_truth_json) = 'object')),
  last_at_ns      INTEGER CHECK (last_at_ns IS NULL OR last_at_ns >= 0),
  -- [{row, owner, code, blocking: [{atom, truth: 'T'|'F'|'U', causes?}]}], one entry a branch of
  -- the row's condition (code null for a row without one).
  waiting_json    TEXT    NOT NULL CHECK (json_valid(waiting_json)
                                          AND json_type(waiting_json) = 'array'),
  table_hash      TEXT    NOT NULL CHECK (length(table_hash) = 64
                                          AND table_hash NOT GLOB '*[^0-9a-f]*'),
  decided_at_ns   INTEGER NOT NULL CHECK (decided_at_ns >= 0),
  PRIMARY KEY (entity_kind, entity_id, machine),
  CHECK ((last_row IS NULL) = (last_owner IS NULL)
     AND (last_row IS NULL) = (last_code IS NULL)
     AND (last_row IS NULL) = (last_truth_json IS NULL)
     AND (last_row IS NULL) = (last_at_ns IS NULL))
) STRICT;
CREATE INDEX IF NOT EXISTS ix_judge_view_account
  ON judge_view (account_id, instrument_id);
-- The desk reads the rows of the instruments it shows, whatever the account (84, G13).
CREATE INDEX IF NOT EXISTS ix_judge_view_instrument
  ON judge_view (instrument_id);
