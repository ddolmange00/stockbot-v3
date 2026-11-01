-- Runtime generation 29 (FIX-1025 B6): the day's records that outlive the
-- judging — what was picked and why, why a lot moved, what the broker said the
-- account was worth. They replace the decision tape, the runner journal and
-- the no-trade ledger as the permanent record (정민님 2026-10-25 "A,B등급 후보
-- 저장해서 검색식·가중·점수·시나리오 알 수 있게만"; plan/FIX-1025.md D4, D11).
--
-- Writes go through `stock_domain::sqlite::day_records` inside the tick's own
-- commit; a re-run of the same content writes nothing, so a restart that
-- judges the morning again leaves the rows it already has. The gate's
-- verdicts (`candidate_day.gate_*`, `candidate_day_gate`) and the runner's
-- alert instants (`alert_event`) replace the runner_observations files the
-- desk read until generation 29 (FIX-1025 E9, E10).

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
--
-- gate_* is the planner's gate preview of the candidate (FIX-1025 E9: what
-- gates 0–5 make of it if it triggered now, for its market's Shadow account —
-- `composition::gate_preview`): gate_verdict PASS · REFUSED · NOT_PREVIEWED,
-- gate_codes the verdict without its numbers (`GatePreview::code`, what a
-- change is judged on), gate_detail_json its words and numbers with the
-- candidate and the account, gate_at_ns when that verdict was judged. Written
-- only when gate_codes moves (never a tick's repeat), never moving updated_ns;
-- all four NULL until the runner previews the candidate.
--
-- stock_grade is the stock's own grade the entry gate judged the candidate on
-- (generation 32, DESK-1101 P1-1: S · A · B · C, or UNGRADED when no item of
-- the grade's table is known — the planner's `entry_grade`, never a second
-- computation), stock_grade_json its basis (the story score and the known
-- weight in ppm, the rule, the items used and missed with their causes, the
-- record that decided it: the grade fill's or the story run's; an UNGRADED
-- grade its cause). Both NULL on a row written before generation 32, never
-- one without the other. A change of the grade rewrites the row as a change
-- of the card grade does; its basis drifting within the same grade does not.
-- Added by ALTER TABLE on a migrated file (migrate::RUNTIME_31_TO_32), so the
-- two columns stay last, in this order.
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
  gate_verdict    TEXT    CHECK (gate_verdict IS NULL
                                 OR gate_verdict IN ('PASS', 'REFUSED', 'NOT_PREVIEWED')),
  gate_codes      TEXT    CHECK (gate_codes IS NULL OR length(gate_codes) BETWEEN 1 AND 512),
  gate_detail_json TEXT   CHECK (gate_detail_json IS NULL
                                 OR (json_valid(gate_detail_json)
                                     AND json_type(gate_detail_json) = 'object')),
  gate_at_ns      INTEGER CHECK (gate_at_ns IS NULL OR gate_at_ns >= 0),
  stock_grade     TEXT    CHECK (stock_grade IS NULL
                                 OR stock_grade IN ('S', 'A', 'B', 'C', 'UNGRADED')),
  stock_grade_json TEXT,
  CHECK ((last_grade IS NULL) = (downgraded_ns IS NULL)),
  CHECK ((gate_verdict IS NULL) = (gate_codes IS NULL)
     AND (gate_verdict IS NULL) = (gate_detail_json IS NULL)
     AND (gate_verdict IS NULL) = (gate_at_ns IS NULL)),
  PRIMARY KEY (session, market, symbol, strategy)
) STRICT;

-- The §2 universe gate's verdicts of a session on the names that did not
-- become candidates (FIX-1025 E9: the candidate document of a name the gate
-- left out): a discovery the KR or US gate excluded (UNIVERSE_EXCLUDED, code =
-- the gate's, detail its words), or one the discovery skipped because its
-- STRUCTURE.SETUPS fact read below HEALTHY (SETUPS_NOT_HEALTHY, code = the
-- fact's quality). One row per name and kind, written the first time the
-- session sees it and rewritten only when its code moves; strategy is the
-- package id the verdict was for (NULL when the row names none). An admission
-- has no row here — it is the candidate itself (`candidate_record`).
-- Kept for the alert window: rows older than seven days go at a market's
-- close (`day_records::prune_before`).
CREATE TABLE IF NOT EXISTS candidate_day_gate (
  session  TEXT    NOT NULL CHECK (session GLOB
                     '[0-9][0-9][0-9][0-9]-[0-1][0-9]-[0-3][0-9]'),
  market   TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  symbol   TEXT    NOT NULL CHECK (length(symbol) BETWEEN 1 AND 32),
  kind     TEXT    NOT NULL CHECK (kind IN ('UNIVERSE_EXCLUDED', 'SETUPS_NOT_HEALTHY')),
  code     TEXT    NOT NULL CHECK (length(code) BETWEEN 1 AND 128),
  detail   TEXT    CHECK (detail IS NULL OR length(detail) BETWEEN 1 AND 2000),
  strategy TEXT    CHECK (strategy IS NULL OR length(strategy) BETWEEN 1 AND 128),
  at_ns    INTEGER NOT NULL CHECK (at_ns >= 0),
  PRIMARY KEY (session, market, symbol, kind)
) STRICT;

CREATE INDEX IF NOT EXISTS candidate_day_gate_by_instant ON candidate_day_gate (at_ns);

-- The runner's instants no other kept fact holds (FIX-1025 E10, the desk's
-- alert centre reads them as rows): a candidate armed — its entry moved
-- WATCH → ARMED, which is also its promotion onto today's candidate list
-- (CANDIDATE_ARMED, subject = the candidate, code = the package id); a
-- waiting candidate's scenario revised (SCENARIO_REVISED, subject = the
-- candidate, code = the playbook, detail_json {revision, words}); and the
-- junk filter's census of a session (JUNK_HEALTH, subject = market:session,
-- code = OK or the leading cause, detail_json the counts — the one row of its
-- session, rewritten at at_ns when the census moves); and a live account's ON or
-- OFF the runtime accepted (LIVE_APPROVAL_CHANGED, F25 LIVE-5: subject = the account, code =
-- ON or OFF, detail_json its provenance - command_id, operator_sid, request_sha256, venue and,
-- for an ON, declaration_sha256 - written in the transaction that stores the runtime's
-- receipt, the record the live execd's approval reader requires). Everything else the
-- alert centre shows is a fact already kept (orders, fills, lot notes, hold
-- records, candidate closes). Written in the tick's own commit, once per
-- instant; kept seven days (the alert window), pruned at a market's close.
CREATE TABLE IF NOT EXISTS alert_event (
  market      TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  kind        TEXT    NOT NULL CHECK (kind IN ('CANDIDATE_ARMED', 'SCENARIO_REVISED',
                                               'JUNK_HEALTH', 'LIVE_APPROVAL_CHANGED')),
  subject     TEXT    NOT NULL CHECK (length(subject) BETWEEN 1 AND 512),
  symbol      TEXT    CHECK (symbol IS NULL OR length(symbol) BETWEEN 1 AND 32),
  session     TEXT    NOT NULL CHECK (session GLOB
                        '[0-9][0-9][0-9][0-9]-[0-1][0-9]-[0-3][0-9]'),
  at_ns       INTEGER NOT NULL CHECK (at_ns >= 0),
  code        TEXT    NOT NULL CHECK (length(code) BETWEEN 1 AND 128),
  detail_json TEXT    NOT NULL CHECK (json_valid(detail_json)
                                      AND json_type(detail_json) = 'object'),
  PRIMARY KEY (kind, subject, at_ns)
) STRICT;

CREATE INDEX IF NOT EXISTS alert_event_by_market ON alert_event (market, at_ns);
CREATE INDEX IF NOT EXISTS alert_event_by_instant ON alert_event (at_ns);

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
-- session: its first complete read after the close, never rewritten. Money is
-- raw × 10^-scale in the account's currency. A value the broker did not
-- report is NULL — never 0 (orderable, realized P&L, fees, tax and NAV are
-- not on every venue's answer). source names the answer (the broker query),
-- or the basis of a total the broker states in pieces (US: the answers added).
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
