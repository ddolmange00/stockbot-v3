-- Runtime generation 20: the account NAV history (owner decision 2026-10-08,
-- "NAV 이력 runtime_nav_point = 세션 마감마다 한 점 · 무기한 보관 · 입출금은 현금 흐름
-- 시점에 보정").
--
-- One point per account per session close, kept indefinitely, append-only.
-- The runner's display pass records it once, between the session's completion
-- and the next session's open; a session the runner did not see in that window
-- is not recorded (a missing date, never an invented point — its sealed books
-- stay in decision_tape_seal).
--
-- book_at_cost = cash + reserved + deployed + open_fee_basis of the account's
-- capital ledger at the record. External cash flows are corrected at their
-- cash-flow time: flow is the net flow since the previous point (+ in, − out),
-- and flow_adjusted = book_at_cost − cumulative_flow is the series comparable
-- across deposits and withdrawals. flow_basis says where the flows come from:
-- OPENING_IMMUTABLE = a Shadow account's opening cannot change, so every flow
-- is 0 by construction. valuation_nav is the mark-to-market NAV of the same
-- pass (cash + reserved + Σ qty × mark), a decimal string exact at the
-- valuation's scale, only when every open lot had a mark; otherwise NULL and
-- valuation_reason says why.

CREATE TABLE IF NOT EXISTS runtime_nav_point (
  account_id          TEXT    NOT NULL CHECK (length(account_id) BETWEEN 1 AND 128),
  market              TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  -- The session's market-local trading date.
  session_date        TEXT    NOT NULL CHECK (session_date GLOB
                                '[0-9][0-9][0-9][0-9]-[0-1][0-9]-[0-3][0-9]'),
  -- The session's completion on the calendar.
  closed_at_ns        INTEGER NOT NULL CHECK (closed_at_ns >= 0),
  recorded_at_ns      INTEGER NOT NULL CHECK (recorded_at_ns >= closed_at_ns),
  currency            TEXT    NOT NULL CHECK (currency IN ('KRW', 'USD')),
  scale               INTEGER NOT NULL CHECK (scale BETWEEN 0 AND 18),
  account_revision    INTEGER NOT NULL CHECK (account_revision >= 0),
  book_at_cost_raw    INTEGER NOT NULL,
  flow_raw            INTEGER NOT NULL,
  cumulative_flow_raw INTEGER NOT NULL,
  flow_adjusted_raw   INTEGER NOT NULL,
  flow_basis          TEXT    NOT NULL CHECK (flow_basis IN ('OPENING_IMMUTABLE')),
  valuation_nav       TEXT    CHECK (valuation_nav IS NULL OR length(valuation_nav) BETWEEN 1 AND 64),
  valuation_reason    TEXT    CHECK (valuation_reason IS NULL
                                     OR length(valuation_reason) BETWEEN 1 AND 400),
  PRIMARY KEY (account_id, session_date),
  CHECK (flow_adjusted_raw = book_at_cost_raw - cumulative_flow_raw),
  CHECK ((valuation_nav IS NULL) = (valuation_reason IS NOT NULL))
) STRICT;

CREATE TRIGGER IF NOT EXISTS runtime_nav_point_no_update
  BEFORE UPDATE ON runtime_nav_point
  BEGIN SELECT RAISE(ABORT, 'runtime_nav_point is immutable'); END;
CREATE TRIGGER IF NOT EXISTS runtime_nav_point_no_delete
  BEFORE DELETE ON runtime_nav_point
  BEGIN SELECT RAISE(ABORT, 'runtime_nav_point is immutable'); END;
