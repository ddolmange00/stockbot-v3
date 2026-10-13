-- data/state/runtime.sqlite (runner display facts)  --  single writer = stock-runtime
-- Generation 23 (SB-55, lead 46 2026-10-13): each instrument's latest
-- STRUCTURE.CONFLUENCE fact as the runner published it into common truth,
-- with the support bands its V2 scenario factory reads from it
-- (stock-host composition/discovery.rs `confluence_bands_of`), so the desk's
-- pattern scenario (`desk_pattern.rs`) draws on the runner's own levels
-- instead of stating LEVEL_FACT_MISSING. A display fact, as runner_facts.sql's:
-- published beside the decisions and never read back by them
-- (`stock_strategy::runner_facts::RunnerConfluenceDoc`,
-- `runner_structure_confluence.v1`).
--
-- One snapshot at a time, as runner_structure_zone: a publication replaces the
-- whole set in one transaction (DELETE then INSERT), so an instrument the
-- runner stopped deriving disappears rather than aging in place; UPDATE is
-- refused. `quality` is the capability's state the runner judged the fact by:
-- its discovery reads a HEALTHY one only, and so does the desk.
--
-- The JSON column is the authority; the columns beside it are the keys a
-- reader selects on, each CHECKed against the field it mirrors with `IS`.
--
-- Applied as part of RUNTIME_DDL, and only there.
CREATE TABLE IF NOT EXISTS runner_structure_confluence (
  instrument_id    TEXT    NOT NULL PRIMARY KEY CHECK (length(instrument_id) > 0),
  market           TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  occurred_at_ns   INTEGER NOT NULL CHECK (occurred_at_ns >= 0),
  available_at_ns  INTEGER NOT NULL CHECK (available_at_ns >= occurred_at_ns),
  published_at_ns  INTEGER NOT NULL CHECK (published_at_ns >= available_at_ns),
  quality          TEXT    NOT NULL CHECK (length(quality) > 0),
  bands            INTEGER NOT NULL CHECK (bands >= 0),
  confluence_json  TEXT    NOT NULL CHECK (json_valid(confluence_json)),
  CHECK ('runner_structure_confluence.v1' IS json_extract(confluence_json, '$.schema')),
  CHECK ('STRUCTURE.CONFLUENCE' IS json_extract(confluence_json, '$.capability')),
  CHECK (instrument_id IS json_extract(confluence_json, '$.instrument_id')),
  CHECK (market IS json_extract(confluence_json, '$.market')),
  CHECK (occurred_at_ns IS json_extract(confluence_json, '$.occurred_at_ns')),
  CHECK (available_at_ns IS json_extract(confluence_json, '$.available_at_ns')),
  CHECK (published_at_ns IS json_extract(confluence_json, '$.published_at_ns')),
  CHECK (quality IS json_extract(confluence_json, '$.quality')),
  CHECK (json_type(confluence_json, '$.bands') IS 'array'),
  CHECK (bands IS json_array_length(confluence_json, '$.bands'))
) STRICT;
CREATE INDEX IF NOT EXISTS ix_runner_structure_confluence_market
  ON runner_structure_confluence (market);
CREATE TRIGGER IF NOT EXISTS runner_structure_confluence_no_update
  BEFORE UPDATE ON runner_structure_confluence
  BEGIN SELECT RAISE(ABORT, 'runner_structure_confluence is immutable'); END;
