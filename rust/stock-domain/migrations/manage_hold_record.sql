-- Runtime generation 19: the management holds (lead ruling 2026-10-08, the
-- research run's silent ladder legs).
--
-- A hold is a management decision that kept an intent from being issued: a
-- ladder leg the free cash cannot carry (CASH_SHORT), an add over the notional
-- cap, a protective sell waiting behind a working one (EXIT_WORKING) or a
-- refusal's backoff (REISSUE_BACKOFF), and so on. Until this generation a hold
-- reached only the tick's report. The runner now records one row per
-- contiguous episode of a lot's (cause, reason), in the tick that decided it:
-- a hold that ends and comes back is a new row. Lot-level and append-only —
-- not a no_trade_record, whose subject is a candidate that was not entered and
-- which feeds the forward valuation and the refusal attribution.
--
-- detail_json is an object: `text`, the sentence management stated (absent
-- when it stated none), and where they apply `leg` / `intent_id` and `amounts`
-- — each a decimal string in `currency` (needed, free, requested, granted) —
-- so the denied-opportunity display reads numbers, not prose.

CREATE TABLE IF NOT EXISTS manage_hold_record (
  position_id   TEXT    NOT NULL CHECK (length(position_id) BETWEEN 1 AND 512),
  account_id    TEXT    NOT NULL CHECK (length(account_id) BETWEEN 1 AND 128),
  instrument_id TEXT    NOT NULL CHECK (length(instrument_id) BETWEEN 1 AND 128),
  candidate_id  TEXT    NOT NULL CHECK (length(candidate_id) BETWEEN 1 AND 512),
  -- The instant of the tick that decided it.
  decided_at_ns INTEGER NOT NULL CHECK (decided_at_ns >= 0),
  -- Its place among the lot's holds of that tick.
  ordinal       INTEGER NOT NULL CHECK (ordinal >= 0),
  -- stock_host::composition::manage::Cause::code
  cause         TEXT    NOT NULL CHECK (length(cause) BETWEEN 1 AND 64
                                        AND cause NOT GLOB '*[^A-Z0-9_]*'),
  -- stock_host::composition::manage::HoldReason::code
  reason        TEXT    NOT NULL CHECK (length(reason) BETWEEN 1 AND 64
                                        AND reason NOT GLOB '*[^A-Z0-9_]*'),
  detail_json   TEXT    NOT NULL CHECK (json_valid(detail_json)
                                        AND json_type(detail_json) = 'object'),
  PRIMARY KEY (position_id, decided_at_ns, ordinal)
) STRICT;

CREATE INDEX IF NOT EXISTS manage_hold_record_by_instrument
  ON manage_hold_record(account_id, instrument_id, decided_at_ns);

CREATE TRIGGER IF NOT EXISTS manage_hold_record_no_update
  BEFORE UPDATE ON manage_hold_record
  BEGIN SELECT RAISE(ABORT, 'manage_hold_record is immutable'); END;
CREATE TRIGGER IF NOT EXISTS manage_hold_record_no_delete
  BEFORE DELETE ON manage_hold_record
  BEGIN SELECT RAISE(ABORT, 'manage_hold_record is immutable'); END;
