-- Runtime generation 29 (FIX-1025 B6): the day's records that outlive the
-- judging — what was picked and why, why a lot moved, what the broker said the
-- account was worth. They replace the decision tape, the runner journal and
-- the no-trade ledger as the permanent record (정민님 2026-10-25 "A,B등급 후보
-- 저장해서 검색식·가중·점수·시나리오 알 수 있게만"; plan/FIX-1025.md D4, D11).
--
-- Writes go through `stock_domain::sqlite::day_records` inside the tick's own
-- commit; a re-run of the same content writes nothing, so a restart that
-- judges the morning again leaves the rows it already has.

-- One row per A/B candidate per session: the batch writes it before the open
-- and rewrites it only when the grade, the setup or the scenario changes (a
-- score that drifts within its grade is not a new record). first_seen_ns is
-- the first write's and never moves.
--
-- score_ppm is the card's score C = w·S + (1 − w)·P (STRATEGY.md 2026-10-18);
-- s_ppm is the story score S, p_ppm the playbook score P, w_ppm the story
-- weight w — NULL when the card has no story beside it, never 0. indicators_json is the card's per-indicator array
-- (id, f_ppm, weight_ppm, status), scenario_json the candidate's scenario
-- document (its `coordinates`: entry/stop/target …) or NULL for a candidate
-- without one. symbol is the runner's instrument id, strategy the package
-- `ID@VERSION` (the readers — the data completeness report, the mover
-- capture — split it there).
--
-- A name that falls out of A/B later in the session keeps its row as it was
-- judged; last_grade is the grade it fell to (C or D, the latest one) and
-- downgraded_ns the instant it first fell — both NULL while it is A/B. A
-- name graded A/B again is a rewrite of the row (the new card, the drop
-- cleared).
CREATE TABLE IF NOT EXISTS candidate_day (
  session         TEXT    NOT NULL CHECK (session GLOB
                            '[0-9][0-9][0-9][0-9]-[0-1][0-9]-[0-3][0-9]'),
  market          TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  symbol          TEXT    NOT NULL CHECK (length(symbol) BETWEEN 1 AND 32),
  strategy        TEXT    NOT NULL CHECK (length(strategy) BETWEEN 1 AND 128),
  setup           TEXT    NOT NULL CHECK (length(setup) BETWEEN 1 AND 128),
  grade           TEXT    NOT NULL CHECK (grade IN ('A', 'B')),
  score_ppm       INTEGER NOT NULL CHECK (score_ppm BETWEEN 0 AND 1000000),
  s_ppm           INTEGER CHECK (s_ppm IS NULL OR s_ppm BETWEEN 0 AND 1000000),
  p_ppm           INTEGER CHECK (p_ppm IS NULL OR p_ppm BETWEEN 0 AND 1000000),
  w_ppm           INTEGER CHECK (w_ppm IS NULL OR w_ppm BETWEEN 0 AND 1000000),
  indicators_json TEXT    NOT NULL CHECK (json_valid(indicators_json)
                                          AND json_type(indicators_json) = 'array'),
  scenario_json   TEXT    CHECK (scenario_json IS NULL
                                 OR (json_valid(scenario_json)
                                     AND json_type(scenario_json) = 'object')),
  first_seen_ns   INTEGER NOT NULL CHECK (first_seen_ns >= 0),
  updated_ns      INTEGER NOT NULL CHECK (updated_ns >= first_seen_ns),
  last_grade      TEXT    CHECK (last_grade IS NULL OR last_grade IN ('C', 'D')),
  downgraded_ns   INTEGER CHECK (downgraded_ns IS NULL OR downgraded_ns >= first_seen_ns),
  CHECK ((last_grade IS NULL) = (downgraded_ns IS NULL)),
  PRIMARY KEY (session, market, symbol, strategy)
) STRICT;

-- The C and D names of a session: one row per grade, the symbols only
-- (sorted, distinct), rewritten when the list changes.
CREATE TABLE IF NOT EXISTS candidate_day_names (
  session      TEXT    NOT NULL CHECK (session GLOB
                         '[0-9][0-9][0-9][0-9]-[0-1][0-9]-[0-3][0-9]'),
  market       TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  grade        TEXT    NOT NULL CHECK (grade IN ('C', 'D')),
  symbols_json TEXT    NOT NULL CHECK (json_valid(symbols_json)
                                       AND json_type(symbols_json) = 'array'),
  updated_ns   INTEGER NOT NULL CHECK (updated_ns >= 0),
  PRIMARY KEY (session, market, grade)
) STRICT;

-- Why a lot moved: a few lines of entry grounds, the exit's one-line reason,
-- each stop raise's reason. Append-only — a note is what was said at at_ns.
-- values_json is the numbers the text cites (an object; {} when none).
CREATE TABLE IF NOT EXISTS lot_note (
  lot_id      TEXT    NOT NULL CHECK (length(lot_id) BETWEEN 1 AND 256),
  account_id  TEXT    NOT NULL CHECK (length(account_id) BETWEEN 1 AND 128),
  market      TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  symbol      TEXT    NOT NULL CHECK (length(symbol) BETWEEN 1 AND 32),
  strategy    TEXT    NOT NULL CHECK (length(strategy) BETWEEN 1 AND 128),
  kind        TEXT    NOT NULL CHECK (kind IN ('ENTRY', 'EXIT', 'STOP_RAISE')),
  at_ns       INTEGER NOT NULL CHECK (at_ns >= 0),
  rule        TEXT    NOT NULL CHECK (length(rule) BETWEEN 1 AND 128),
  text        TEXT    NOT NULL CHECK (length(text) BETWEEN 1 AND 4000),
  values_json TEXT    NOT NULL CHECK (json_valid(values_json)
                                      AND json_type(values_json) = 'object'),
  PRIMARY KEY (lot_id, kind, at_ns)
) STRICT;

CREATE INDEX IF NOT EXISTS lot_note_by_symbol ON lot_note (market, symbol, at_ns);

CREATE TRIGGER IF NOT EXISTS lot_note_no_update
  BEFORE UPDATE ON lot_note
  BEGIN SELECT RAISE(ABORT, 'lot_note is immutable'); END;

-- The account as the broker reported it at the session's close, once a
-- session (rewritten only by a later read of the same session). Money is
-- raw × 10^-scale in the account's currency. A value the broker did not
-- report is NULL — never 0 (orderable, realized P&L, fees, tax and NAV are
-- not on every venue's answer). source names the answer (the broker query).
CREATE TABLE IF NOT EXISTS account_day (
  session          TEXT    NOT NULL CHECK (session GLOB
                             '[0-9][0-9][0-9][0-9]-[0-1][0-9]-[0-3][0-9]'),
  account_id       TEXT    NOT NULL CHECK (length(account_id) BETWEEN 1 AND 128),
  market           TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  currency         TEXT    NOT NULL CHECK (currency IN ('KRW', 'USD')),
  scale            INTEGER NOT NULL CHECK (scale BETWEEN 0 AND 18),
  total_eval_raw   INTEGER NOT NULL,
  cash_raw         INTEGER NOT NULL,
  orderable_raw    INTEGER,
  realized_pnl_raw INTEGER,
  fees_raw         INTEGER,
  tax_raw          INTEGER,
  nav_raw          INTEGER,
  source           TEXT    NOT NULL CHECK (length(source) BETWEEN 1 AND 128),
  as_of_ns         INTEGER NOT NULL CHECK (as_of_ns >= 0),
  PRIMARY KEY (session, account_id, market)
) STRICT;
