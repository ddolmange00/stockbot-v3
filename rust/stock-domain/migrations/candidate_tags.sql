-- data/state/runtime.sqlite (candidate tags)  --  single writer = stock-runtime
-- plan/MEA.md MEA-5 · plan/STR.md STR-25 (the tag-edge measurement moves off the
-- legacy scan's `engine_votes`). Generation 15.
--
-- What these rows are: an observation ledger. For each candidate the Shadow
-- runner discovered, the tags its instrument's screen decided — the Rust
-- producers' counterpart of the legacy per-candidate `engine_votes`
-- (`stock_strategy::candidate_tags`, rule `candidate-tags.2026-10-04.1`):
-- trend template and trend state, RS / counter-trend / sector leadership, the
-- daily engines' tags, close strength, the support confluence count, the
-- screeners matched, the candidate types, the grade axes that do not read the
-- trigger, and the instrument's Family. Undecided tags are listed apart.
--
-- Written once per candidate by the runner's display pass and never again;
-- nothing on the decision side reads this table. `screened_at_ns` is the
-- instant the screen was computed at, never before the discovery: every input
-- of the tags was knowable then, so a forward measurement anchored there
-- (`stock-analysis` `tag_edge`) cannot read the future. A candidate whose
-- discovery session had already been followed by another before the pass
-- reached it is recorded as SESSION_PASSED with no tags (the screen at hand
-- would describe another session); one without a screen as NO_SCREEN.
--
-- The JSON column is the authority; the columns beside it are the keys a
-- reader selects on, each CHECKed against the field it mirrors with `IS`
-- (lifecycle.sql's convention). A row may only name a candidate already
-- recorded. UPDATE and DELETE are refused.
--
-- Applied as part of RUNTIME_DDL, and only there.
CREATE TABLE IF NOT EXISTS candidate_tag (
  candidate_id   TEXT    NOT NULL PRIMARY KEY,
  instrument_id  TEXT    NOT NULL,
  market         TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  strategy_id    TEXT    NOT NULL,
  -- stock_strategy::candidate_tags::TagStatus
  status         TEXT    NOT NULL CHECK (status IN ('TAGGED', 'SESSION_PASSED', 'NO_SCREEN')),
  -- The candidate's discovery instant (its Pit4 decision instant).
  decided_at_ns  INTEGER NOT NULL CHECK (decided_at_ns >= 0),
  -- The instant the screen was computed at: never before the discovery.
  screened_at_ns INTEGER NOT NULL CHECK (screened_at_ns >= decided_at_ns),
  rule           TEXT    NOT NULL,
  tags_json      TEXT    NOT NULL CHECK (json_valid(tags_json)),
  CHECK ('candidate_tags.v1' IS json_extract(tags_json, '$.schema')),
  CHECK (candidate_id IS json_extract(tags_json, '$.candidate_id')),
  CHECK (instrument_id IS json_extract(tags_json, '$.instrument_id')),
  CHECK (market IS json_extract(tags_json, '$.market')),
  CHECK (strategy_id IS json_extract(tags_json, '$.strategy_id')),
  CHECK (status IS json_extract(tags_json, '$.status')),
  CHECK (decided_at_ns IS json_extract(tags_json, '$.decided_at_ns')),
  CHECK (screened_at_ns IS json_extract(tags_json, '$.screened_at_ns')),
  CHECK (rule IS json_extract(tags_json, '$.rule')),
  -- Only a TAGGED row carries tags.
  CHECK (status = 'TAGGED' OR json_array_length(tags_json, '$.tags') = 0)
) STRICT;
CREATE INDEX IF NOT EXISTS ix_candidate_tag_market
  ON candidate_tag (market, screened_at_ns);
CREATE TRIGGER IF NOT EXISTS candidate_tag_names_a_recorded_candidate
  BEFORE INSERT ON candidate_tag
  WHEN NOT EXISTS (SELECT 1 FROM candidate_record WHERE candidate_id = NEW.candidate_id
                     AND instrument_id = NEW.instrument_id
                     AND strategy_id = NEW.strategy_id
                     AND created_at_ns = NEW.decided_at_ns)
  BEGIN
    SELECT RAISE(ABORT, 'candidate_tag must name a recorded candidate at its discovery instant');
  END;
CREATE TRIGGER IF NOT EXISTS candidate_tag_no_update
  BEFORE UPDATE ON candidate_tag
  BEGIN SELECT RAISE(ABORT, 'candidate_tag is immutable'); END;
CREATE TRIGGER IF NOT EXISTS candidate_tag_no_delete
  BEFORE DELETE ON candidate_tag
  BEGIN SELECT RAISE(ABORT, 'candidate_tag is immutable'); END;
