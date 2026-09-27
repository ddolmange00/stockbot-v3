-- data/state/runtime.sqlite (runner valuation)  --  single writer = stock-runtime
-- plan/UI.md §16 / §18 / §19 (the desk's current price, unrealized P&L,
-- distances, 52-week position and mark-to-market NAV). Generation 10.
--
-- What these rows are: the Shadow runner's **display facts** about the
-- instruments it tracks, published beside its decisions and never read back
-- by them. No kernel of the decision side reads this file's tables: a mark
-- here is not a quote a plan is sized on, a valuation here is not capital a
-- reservation may spend. The planner, management and preflight keep reading
-- the collector's book and prints themselves (composition/runner.rs); these
-- rows restate, for a reader, what the runner saw at `published_at_ns`.
--
-- One snapshot at a time. A publication replaces the previous one in one
-- transaction (DELETE then INSERT, both tables), so a reader never sees half
-- of one snapshot and half of another, and an instrument the runner stopped
-- tracking disappears rather than aging in place. Because the snapshot is a
-- restatement and not history, DELETE is the publication path and no trigger
-- guards it; UPDATE is refused, since a publication never edits a row.
--
-- The JSON column is the authority and the columns beside it are the keys a
-- reader selects on, each CHECKed against the field it mirrors with `IS`
-- (lifecycle.sql's convention: `=` would admit a document that omits the
-- field).
--
-- Applied as part of RUNTIME_DDL, and only there.

-- One current mark per tracked instrument.
--
-- `source` names the one observation the mark is:
--   BOOK_MID  the collector's committed quotes.v1 top of book, (bid + ask) / 2
--             floored to the price scale (stock-execution shadow.rs mark_of);
--   TRADE     the close of the newest committed OHLCV.S1 print;
--   D1_CLOSE  the close of the newest completed daily bar — the last session's
--             close, used only when neither of the other two exists.
-- `stale` is the runner's quote tolerance (`quote_max_age_ns`, the one
-- deployment value preflight and the planner use) applied to `as_of_ns`, the
-- observation's own event time: a mark older than it is stale, whatever its
-- source, and a D1_CLOSE is always older than it.
CREATE TABLE IF NOT EXISTS runtime_mark (
  instrument_id   TEXT    NOT NULL PRIMARY KEY,
  market          TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  source          TEXT    NOT NULL CHECK (source IN ('BOOK_MID', 'TRADE', 'D1_CLOSE')),
  as_of_ns        INTEGER NOT NULL CHECK (as_of_ns >= 0),
  stale           INTEGER NOT NULL CHECK (stale IN (0, 1)),
  published_at_ns INTEGER NOT NULL CHECK (published_at_ns >= 0),
  mark_json       TEXT    NOT NULL CHECK (json_valid(mark_json)),
  CHECK (instrument_id IS json_extract(mark_json, '$.instrument_id')),
  CHECK (market IS json_extract(mark_json, '$.market')),
  CHECK (source IS json_extract(mark_json, '$.source')),
  CHECK (as_of_ns IS json_extract(mark_json, '$.as_of_ns')),
  CHECK (stale IS json_extract(mark_json, '$.stale')),
  CHECK (published_at_ns IS json_extract(mark_json, '$.published_at_ns'))
) STRICT;
CREATE TRIGGER IF NOT EXISTS runtime_mark_no_update
  BEFORE UPDATE ON runtime_mark
  BEGIN SELECT RAISE(ABORT, 'runtime_mark is immutable'); END;

-- What the marks make of the runner's own rows, one document per subject:
--   LOT         a position (`<account>:<lot>`): market value, unrealized P&L
--               before and after the hypothetical close's fees, R multiple;
--   SCENARIO    an open candidate's scenario: the mark's distance to entry,
--               stop and target;
--   INSTRUMENT  the 52-week range from completed daily bars and the mark's
--               position in it;
--   ACCOUNT     an account's mark-to-market NAV and its unrealized total.
CREATE TABLE IF NOT EXISTS runtime_valuation (
  scope           TEXT    NOT NULL CHECK (scope IN ('LOT', 'SCENARIO', 'INSTRUMENT', 'ACCOUNT')),
  subject_id      TEXT    NOT NULL,
  market          TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  published_at_ns INTEGER NOT NULL CHECK (published_at_ns >= 0),
  valuation_json  TEXT    NOT NULL CHECK (json_valid(valuation_json)),
  PRIMARY KEY (scope, subject_id),
  CHECK (scope IS json_extract(valuation_json, '$.scope')),
  CHECK (subject_id IS json_extract(valuation_json, '$.subject_id')),
  CHECK (market IS json_extract(valuation_json, '$.market')),
  CHECK (published_at_ns IS json_extract(valuation_json, '$.published_at_ns'))
) STRICT;
CREATE TRIGGER IF NOT EXISTS runtime_valuation_no_update
  BEFORE UPDATE ON runtime_valuation
  BEGIN SELECT RAISE(ABORT, 'runtime_valuation is immutable'); END;
