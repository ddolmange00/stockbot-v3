-- data/state/runtime.sqlite (runner display facts)  --  single writer = stock-runtime
-- The desk-vs-runner audit, 2026-10-04 §A (ARCHITECTURE.md §8 "러너 표시 사실").
-- Generation 17.
--
-- What these rows are: facts of the Shadow runner's own that a reader would
-- otherwise have to re-derive, or label "not the runner's" — the sector
-- cross-section its §3-3 grade reads, each instrument's latest
-- STRUCTURE.ZONES fact, and the X-1 floor it set for a session. Display
-- facts, as valuation.sql's: published beside the decisions and never read
-- back by them (`stock_strategy::runner_facts`, documents
-- `runner_sector_rs.v1`, `runner_structure_zone.v1` and
-- `runner_session_floor.v1`).
--
-- One snapshot at a time. A publication replaces what it publishes in one
-- transaction (DELETE then INSERT): a market's section with its members, the
-- whole zone set, or a market's session floors, so a reader never sees half
-- of one snapshot and half of another, and an instrument the runner stopped
-- deriving disappears rather than aging in place. DELETE is therefore the
-- publication path and only ordered by a trigger (members before their
-- section); UPDATE is refused, since a publication never edits a row.
--
-- Every row says when it is of: a section its basis session (`as_of_ns`, the
-- completed daily bar's timestamp) and the instant the grade book computed it
-- (`computed_at_ns` — the original computation, not the read), a zone its
-- fact's own clocks, a floor its session, the open it is knowable at
-- (`as_of_ns`) and the instant the runner set it (`computed_at_ns`). A reader
-- shows them beside the values, so a stale snapshot never reads as current.
--
-- The JSON column is the authority and the columns beside it are the keys a
-- reader selects on, each CHECKed against the field it mirrors with `IS`
-- (lifecycle.sql's convention: `=` would admit a document that omits the
-- field).
--
-- Applied as part of RUNTIME_DDL, and only there.

-- The sector cross-section of one market, as the grade book holds it for its
-- basis session (stock-host composition/derive_grade.rs): BUILT with every
-- ranked sector as the grade reads it, or NO_MAP with why the section could
-- not be built (no membership snapshot, no cap snapshot, ...).
CREATE TABLE IF NOT EXISTS runner_sector_rs (
  market          TEXT    NOT NULL PRIMARY KEY CHECK (market IN ('KR', 'US')),
  status          TEXT    NOT NULL CHECK (status IN ('BUILT', 'NO_MAP')),
  as_of_ns        INTEGER NOT NULL CHECK (as_of_ns >= 0),
  computed_at_ns  INTEGER NOT NULL CHECK (computed_at_ns >= as_of_ns),
  published_at_ns INTEGER NOT NULL CHECK (published_at_ns >= computed_at_ns),
  map_json        TEXT    NOT NULL CHECK (json_valid(map_json)),
  CHECK ('runner_sector_rs.v1' IS json_extract(map_json, '$.schema')),
  CHECK (market IS json_extract(map_json, '$.market')),
  CHECK (status IS json_extract(map_json, '$.status')),
  CHECK (as_of_ns IS json_extract(map_json, '$.as_of_ns')),
  CHECK (computed_at_ns IS json_extract(map_json, '$.computed_at_ns')),
  CHECK (published_at_ns IS json_extract(map_json, '$.published_at_ns')),
  CHECK (json_type(map_json, '$.sectors') IS 'array'),
  -- A NO_MAP section says why and ranks nothing; a BUILT one has no why.
  CHECK ((status = 'NO_MAP') IS (json_type(map_json, '$.why') IS 'text')),
  CHECK (status = 'BUILT' OR json_array_length(map_json, '$.sectors') IS 0)
) STRICT;
CREATE TRIGGER IF NOT EXISTS runner_sector_rs_no_update
  BEFORE UPDATE ON runner_sector_rs
  BEGIN SELECT RAISE(ABORT, 'runner_sector_rs is immutable'); END;

-- Each instrument of a BUILT section: the sector the runner matched it to,
-- with the window return and the cap it ranked from (NULL where the runner's
-- own value was not finite), or why the section left it out. An instrument
-- of the market with no row had no completed bar at the basis session, or is
-- outside the runner's universe.
CREATE TABLE IF NOT EXISTS runner_sector_member (
  market        TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  instrument_id TEXT NOT NULL CHECK (length(instrument_id) > 0),
  sector        TEXT,
  return_pct    REAL,
  market_cap    REAL,
  left_out      TEXT,
  PRIMARY KEY (market, instrument_id),
  -- A member names its sector; a left-out instrument names why, and nothing
  -- it was not ranked from.
  CHECK ((left_out IS NULL) IS (sector IS NOT NULL)),
  CHECK (left_out IS NULL OR (return_pct IS NULL AND market_cap IS NULL)),
  CHECK (sector IS NULL OR length(sector) > 0),
  CHECK (left_out IS NULL OR length(left_out) > 0)
) STRICT;
CREATE TRIGGER IF NOT EXISTS runner_sector_member_names_a_built_section
  BEFORE INSERT ON runner_sector_member
  WHEN NOT EXISTS (SELECT 1 FROM runner_sector_rs
                    WHERE market = NEW.market AND status = 'BUILT')
  BEGIN
    SELECT RAISE(ABORT, 'runner_sector_member must belong to a BUILT runner_sector_rs of its market');
  END;
CREATE TRIGGER IF NOT EXISTS runner_sector_member_no_update
  BEFORE UPDATE ON runner_sector_member
  BEGIN SELECT RAISE(ABORT, 'runner_sector_member is immutable'); END;
-- A section is deleted after its members, never under them.
CREATE TRIGGER IF NOT EXISTS runner_sector_rs_members_first
  BEFORE DELETE ON runner_sector_rs
  WHEN EXISTS (SELECT 1 FROM runner_sector_member WHERE market = OLD.market)
  BEGIN
    SELECT RAISE(ABORT, 'runner_sector_rs keeps its members: delete them first');
  END;

-- An instrument's latest STRUCTURE.ZONES fact as the runner published it into
-- common truth (stock-host composition/derive.rs): the anchor (the close the
-- zone was selected below), the nearest support zone strictly below it when
-- there is one (`has_zone`), the fact's clocks and quality. `occurred_at_ns`
-- is the anchoring bar's end.
CREATE TABLE IF NOT EXISTS runner_structure_zone (
  instrument_id   TEXT    NOT NULL PRIMARY KEY CHECK (length(instrument_id) > 0),
  market          TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  occurred_at_ns  INTEGER NOT NULL CHECK (occurred_at_ns >= 0),
  available_at_ns INTEGER NOT NULL CHECK (available_at_ns >= occurred_at_ns),
  published_at_ns INTEGER NOT NULL CHECK (published_at_ns >= available_at_ns),
  has_zone        INTEGER NOT NULL CHECK (has_zone IN (0, 1)),
  zone_json       TEXT    NOT NULL CHECK (json_valid(zone_json)),
  CHECK ('runner_structure_zone.v1' IS json_extract(zone_json, '$.schema')),
  CHECK ('STRUCTURE.ZONES' IS json_extract(zone_json, '$.capability')),
  CHECK (instrument_id IS json_extract(zone_json, '$.instrument_id')),
  CHECK (market IS json_extract(zone_json, '$.market')),
  CHECK (occurred_at_ns IS json_extract(zone_json, '$.occurred_at_ns')),
  CHECK (available_at_ns IS json_extract(zone_json, '$.available_at_ns')),
  CHECK (published_at_ns IS json_extract(zone_json, '$.published_at_ns')),
  CHECK (has_zone IS (json_type(zone_json, '$.zone') IS 'object'))
) STRICT;
CREATE INDEX IF NOT EXISTS ix_runner_structure_zone_market
  ON runner_structure_zone (market);
CREATE TRIGGER IF NOT EXISTS runner_structure_zone_no_update
  BEFORE UPDATE ON runner_structure_zone
  BEGIN SELECT RAISE(ABORT, 'runner_structure_zone is immutable'); END;

-- The X-1 floor the runner set for a session (STRATEGY.md §5-1; stock-host
-- composition/regular_sessions.rs): KR one for the session (`instrument_id`
-- NULL), US one per instrument and session — READY with its value, basis and
-- what it read, or NOT_READY with why. A market's publication is the latest
-- session the runner set floors for; between sessions the last one's rows
-- stand, their session and as-of beside them. Added to generation 17 in place,
-- before any live file reached it: a file already at 17 creates it on its next
-- open (RUNTIME_DDL runs on every open), every older one in the 16 -> 17 step.
-- No PRIMARY KEY: a STRICT key column is NOT NULL, and KR's has no instrument;
-- the unique index keys the NULL as ''.
CREATE TABLE IF NOT EXISTS runner_session_floor (
  market           TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  session          TEXT    NOT NULL
                           CHECK (session GLOB '[0-9][0-9][0-9][0-9]-[0-1][0-9]-[0-3][0-9]'),
  instrument_id    TEXT    CHECK (instrument_id IS NULL OR length(instrument_id) > 0),
  status           TEXT    NOT NULL CHECK (status IN ('READY', 'NOT_READY')),
  floor_value      REAL    CHECK (floor_value IS NULL OR floor_value > 0),
  basis            TEXT    CHECK (basis IS NULL OR length(basis) > 0),
  regular_share    REAL,
  raw_quantile     REAL,
  sample_sessions  INTEGER NOT NULL CHECK (sample_sessions >= 0),
  skipped_sessions INTEGER NOT NULL CHECK (skipped_sessions >= 0),
  as_of_ns         INTEGER NOT NULL CHECK (as_of_ns >= 0),
  computed_at_ns   INTEGER NOT NULL CHECK (computed_at_ns >= as_of_ns),
  published_at_ns  INTEGER NOT NULL CHECK (published_at_ns >= computed_at_ns),
  floor_json       TEXT    NOT NULL CHECK (json_valid(floor_json)),
  CHECK ('runner_session_floor.v1' IS json_extract(floor_json, '$.schema')),
  CHECK (market IS json_extract(floor_json, '$.market')),
  CHECK (session IS json_extract(floor_json, '$.session')),
  CHECK (instrument_id IS json_extract(floor_json, '$.instrument_id')),
  CHECK (status IS json_extract(floor_json, '$.status')),
  CHECK (floor_value IS json_extract(floor_json, '$.value')),
  CHECK (basis IS json_extract(floor_json, '$.basis')),
  CHECK (regular_share IS json_extract(floor_json, '$.regular_share')),
  CHECK (raw_quantile IS json_extract(floor_json, '$.raw_quantile')),
  CHECK (sample_sessions IS json_extract(floor_json, '$.sample_sessions')),
  CHECK (skipped_sessions IS json_extract(floor_json, '$.skipped_sessions')),
  CHECK (as_of_ns IS json_extract(floor_json, '$.as_of_ns')),
  CHECK (computed_at_ns IS json_extract(floor_json, '$.computed_at_ns')),
  CHECK (published_at_ns IS json_extract(floor_json, '$.published_at_ns')),
  -- KR one floor for the session, US one per instrument.
  CHECK ((market = 'KR') IS (instrument_id IS NULL)),
  -- A READY floor has its value and basis and no why; a NOT_READY one says
  -- why and has neither.
  CHECK ((status = 'READY') IS (floor_value IS NOT NULL)),
  CHECK ((status = 'READY') IS (basis IS NOT NULL)),
  CHECK ((status = 'NOT_READY') IS (json_type(floor_json, '$.why') IS 'text')),
  -- The share is US's, the quantile KR's.
  CHECK (regular_share IS NULL OR market = 'US'),
  CHECK (raw_quantile IS NULL OR market = 'KR')
) STRICT;
CREATE UNIQUE INDEX IF NOT EXISTS ux_runner_session_floor
  ON runner_session_floor (market, session, ifnull(instrument_id, ''));
CREATE TRIGGER IF NOT EXISTS runner_session_floor_no_update
  BEFORE UPDATE ON runner_session_floor
  BEGIN SELECT RAISE(ABORT, 'runner_session_floor is immutable'); END;
