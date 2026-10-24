-- data/state/runtime.sqlite (Shadow runner lifecycle)  --  single writer = stock-runtime
-- plan/S8.md C (Shadow runner S-6 ~ S-10; owner decision 2026-09-24: the
-- candidate registry becomes durable, and the No-Trade memory, the decision
-- tape and position state join it in the same generation) / IMP-40 §1 /
-- IMP-70 §8 (capital arbitration), §10 (Golden Decision Tape), §15 (No-Trade
-- memory) / IN-0021 (one engine_delivery_seq order).
--
-- Why these rows exist at all: every kernel the Shadow runner composes is pure
-- and continues after a restart only from the snapshot its host keeps
-- (CandidateRegistry::records / restore, NoTradeMemory, DecisionTape,
-- PositionState, the capital AllocationRecord, the issued sequence). Until
-- this file existed that snapshot lived in one process's memory, so a restart
-- was a new run rather than the same one. These tables are that snapshot,
-- durable, on the writer that already owns runtime.sqlite (ARCHITECTURE.md §6:
-- one writer per file), so a lifecycle move and the capital, position and
-- outbox rows it causes commit in one transaction.
--
-- Applied as part of RUNTIME_DDL, and only there.
--
-- Generation 29 (FIX-1025 B7, 정민님 2026-10-25 "사후에 필요 없는 것들 굳이
-- 저장해둘 필요 없잖아"): the No-Trade memory, the decision tape and the runner
-- journal are no longer kept — the runner boots from the broker's values and the
-- lake, and the day's record is day_records.sql. What remains is the live state a restart resumes from.
--
-- Conventions are runtime.sql's and registry.sql's, plus four:
--
--   * the JSON column is the authority and the columns beside it are the keys
--     the runner and a research query select on, each CHECKed against the field
--     it mirrors (research.sql). The comparison is `IS`, not `=`: a CHECK whose
--     expression is NULL passes, so `col = json_extract(...)` would admit a
--     document that simply omits the field. `IS` refuses that as well.
--   * every vocabulary is CHECKed against the code() strings of the enum that
--     owns it, named beside the list with its file (and line, for the
--     stock-domain enums). Where the owner sits above stock-domain
--     (stock-runtime), the list is a copy this crate cannot test against the
--     enum; that conformance test belongs to a crate that sees both.
--   * a row the kernel keeps rewriting carries `row_version`, which every UPDATE
--     advances by exactly one: the compare-and-swap identity of the row, apart
--     from any revision the document itself counts. It is a counter and not a
--     timestamp for the reason runtime.sql gives for state_revision.
--   * a digest is 64 lower-case hex characters, checked as such rather than by
--     length alone.
--
-- Refusals. Rewriting a row, or the frozen part of a row, raises
-- '<table> is immutable', which error.rs turns into DomainError::ImmutableRecord.
-- A cross-row rule that is not a rewrite (a link past its run's seal, a reason
-- its record never listed) raises a sentence naming the rule, as research.sql's
-- declared-generation triggers do. What a trigger cannot see — a transition the
-- kernel's own table forbids, a hash recomputed from its inputs — stays with the
-- kernel that owns it.
--
-- A cross-row rule is checked against rows already written, one row at a time,
-- so it holds for a multi-row INSERT in any row order: a row may only refer to
-- a row that exists before it. An immediate foreign key alone would not do
-- that — it is checked when the statement ends, by which time a later row of
-- the same statement may have supplied what an earlier row named.
--
-- REPLACE. `INSERT OR REPLACE` resolves a conflict by deleting the conflicting
-- row; open_with_wal turns on `recursive_triggers`, under which that delete
-- fires the row's delete trigger, so a REPLACE is refused exactly where a
-- DELETE is. Writers use INSERT and upsert (`ON CONFLICT DO UPDATE`), which
-- fire the update triggers.

-- ── engine sequence ─────────────────────────────────────────────────────────

-- The one allocator of `OrderingKey::engine_delivery_seq` (IN-0021), the
-- primary causal order of every decision link: one counter, so no two links
-- are numbered by two counters. `issued` is the highest number handed out
-- (0 = none; the next is issued + 1), advanced in the same transaction as the
-- rows that carry the new numbers — a crash may leave a number unused, never
-- reuse one. No row is the same fact as `issued = 0`: nothing issued yet.
--
-- `u64` numbers past i64::MAX cannot be stored; the writer converts with a
-- checked cast and refuses the overflow rather than wrapping.
CREATE TABLE IF NOT EXISTS engine_sequence (
  id     INTEGER NOT NULL PRIMARY KEY CHECK (id = 1),
  issued INTEGER NOT NULL CHECK (issued >= 0)
) STRICT;

-- A number handed out is spent, so the counter only moves forward — and never
-- by zero: re-publishing the same high-water mark is a writer that lost track
-- of what it issued.
CREATE TRIGGER IF NOT EXISTS engine_sequence_only_advances
  BEFORE UPDATE ON engine_sequence
  WHEN NEW.issued <= OLD.issued
  BEGIN SELECT RAISE(ABORT, 'engine_sequence is immutable'); END;
CREATE TRIGGER IF NOT EXISTS engine_sequence_no_delete
  BEFORE DELETE ON engine_sequence
  BEGIN SELECT RAISE(ABORT, 'engine_sequence is immutable'); END;

-- ── candidate registry ──────────────────────────────────────────────────────

-- One stock_strategy::lifecycle::CandidateRecordWire per row; `record_json` is
-- that document and the authority. The identity columns are the six elements
-- of stock_domain::candidate::CandidateId, and `candidate_id` must be exactly
-- their canonical spelling, so the columns can be queried without ever
-- disagreeing with the id. strategy_id, strategy_version and structural_scope
-- carry neither ':' nor '@' (the CandidateId separators), which is what makes
-- that spelling a unique parse, and no part is blank (CandidateId::new). The
-- blank test here is ASCII whitespace; Rust's `trim` also strips the rest of
-- Unicode's, which stays the kernel's refusal.
--
-- `revision` is the kernel's count of lifecycle moves (bookkeeping does not
-- move it); `row_version` counts writes. A CLOSED row is final: the reason and
-- the instant are durable and the candidate cannot be revived (STRATEGY.md
-- §3-5, §4).
CREATE TABLE IF NOT EXISTS candidate_record (
  candidate_id     TEXT    NOT NULL PRIMARY KEY,
  instrument_id    TEXT    NOT NULL,
  strategy_id      TEXT    NOT NULL CHECK (instr(strategy_id, ':') = 0 AND instr(strategy_id, '@') = 0),
  strategy_version TEXT    NOT NULL CHECK (instr(strategy_version, ':') = 0 AND instr(strategy_version, '@') = 0),
  structural_scope TEXT    NOT NULL CHECK (instr(structural_scope, ':') = 0 AND instr(structural_scope, '@') = 0),
  -- stock_domain::scenario::Horizon (stock-domain/src/scenario.rs:23)
  horizon          TEXT    NOT NULL CHECK (horizon IN ('INTRADAY', 'DAYS', 'WEEKS', 'MONTHS')),
  -- stock_strategy::lifecycle::FIRST_EPOCH = 1 (stock-strategy/src/lifecycle/candidate.rs)
  discovery_epoch  INTEGER NOT NULL CHECK (discovery_epoch >= 1),
  -- stock_domain::candidate::CandidateState (stock-domain/src/candidate.rs:179)
  state            TEXT    NOT NULL CHECK (state IN (
                     'DISCOVERED', 'OBSERVING', 'SCENARIO_READY', 'CLOSED')),
  -- stock_domain::entry::EntryState (stock-domain/src/entry.rs:8); NULL until
  -- the candidate has a scenario
  entry_state      TEXT    CHECK (entry_state IN (
                     'WATCH', 'ARMED', 'TRIGGERED', 'ORDER_PENDING', 'ACTIVE')),
  -- stock_domain::discovery::DiscoveryAxis (stock-domain/src/discovery.rs:8)
  discovery_axis   TEXT    NOT NULL CHECK (discovery_axis IN ('STRUCTURAL', 'QUALITY', 'ANOMALY')),
  -- The discovery signal's Pit4 decision instant.
  created_at_ns    INTEGER NOT NULL CHECK (created_at_ns >= 0),
  revision         INTEGER NOT NULL CHECK (revision >= 0),
  row_version      INTEGER NOT NULL CHECK (row_version >= 1),
  -- stock_domain::candidate::CandidateTerminalReason (stock-domain/src/candidate.rs:196);
  -- LOT_CLOSED since generation 22 (a table rebuild, migrate.rs)
  terminal_reason  TEXT    CHECK (terminal_reason IN (
                     'HORIZON_EXPIRED', 'STRUCTURE_LOST', 'EVIDENCE_STALE',
                     'THESIS_INVALIDATED', 'GRADE_DEMOTED', 'SUPERSEDED', 'LOT_CLOSED')),
  ended_at_ns      INTEGER,
  record_json      TEXT    NOT NULL CHECK (json_valid(record_json)),
  UNIQUE (instrument_id, strategy_id, strategy_version, structural_scope, horizon, discovery_epoch),
  CHECK (trim(instrument_id, char(9, 10, 11, 12, 13, 32)) <> ''),
  CHECK (trim(strategy_id, char(9, 10, 11, 12, 13, 32)) <> ''),
  CHECK (trim(strategy_version, char(9, 10, 11, 12, 13, 32)) <> ''),
  CHECK (trim(structural_scope, char(9, 10, 11, 12, 13, 32)) <> ''),
  CHECK (candidate_id = instrument_id || ':' || strategy_id || '@' || strategy_version
                        || ':' || structural_scope || ':' || horizon || ':' || discovery_epoch),
  -- What each state carries (CandidateRecord::from_wire,
  -- stock-strategy/src/lifecycle/candidate.rs): CLOSED and only CLOSED has a
  -- terminal reason, the reason comes with its instant, no close precedes the
  -- creation, and an entry state exists exactly from SCENARIO_READY on
  -- (CLOSED keeps whichever it had).
  CHECK ((state = 'CLOSED') = (terminal_reason IS NOT NULL)),
  CHECK ((terminal_reason IS NULL) = (ended_at_ns IS NULL)),
  CHECK (ended_at_ns IS NULL OR ended_at_ns >= created_at_ns),
  CHECK (state NOT IN ('DISCOVERED', 'OBSERVING') OR entry_state IS NULL),
  CHECK (state <> 'SCENARIO_READY' OR entry_state IS NOT NULL),
  CHECK (candidate_id IS json_extract(record_json, '$.id')),
  CHECK (state IS json_extract(record_json, '$.state')),
  CHECK (entry_state IS json_extract(record_json, '$.entry')),
  CHECK (discovery_axis IS json_extract(record_json, '$.discovery_axis')),
  CHECK (created_at_ns IS json_extract(record_json, '$.created.decision_at_ns')),
  CHECK (revision IS json_extract(record_json, '$.revision')),
  CHECK (terminal_reason IS json_extract(record_json, '$.terminal.reason')),
  CHECK (ended_at_ns IS json_extract(record_json, '$.terminal.at_ns'))
) STRICT;

-- At most one open candidate per identity (instrument, strategy@version,
-- scope, horizon): CandidateRegistry::discover refuses ALREADY_OPEN and
-- CandidateRegistry::restore refuses a snapshot holding two.
CREATE UNIQUE INDEX IF NOT EXISTS ix_candidate_record_open_identity
  ON candidate_record (instrument_id, strategy_id, strategy_version, structural_scope, horizon)
  WHERE state <> 'CLOSED';

-- The rest of CandidateRegistry::restore's snapshot rule, pair by pair: the
-- open candidate of an identity is its newest epoch (discover takes the
-- highest epoch + 1), and it was discovered strictly after the identity's
-- last close (SIGNAL_PREDATES_CLOSE). Closed candidates bear no order among
-- themselves — a snapshot is written in id-text order, in which epoch 10 sorts
-- before epoch 9 — so each rule is a relation between the open row and a
-- closed one, checked on whichever of the two arrives second. Neither can be
-- broken by an UPDATE: identity, epoch and creation are frozen, and closing
-- the open row leaves no open row to compare.
CREATE TRIGGER IF NOT EXISTS candidate_record_open_is_the_newest_epoch
  BEFORE INSERT ON candidate_record
  WHEN EXISTS (
    SELECT 1 FROM candidate_record AS c
     WHERE c.instrument_id = NEW.instrument_id AND c.strategy_id = NEW.strategy_id
       AND c.strategy_version = NEW.strategy_version
       AND c.structural_scope = NEW.structural_scope AND c.horizon = NEW.horizon
       AND ((NEW.state <> 'CLOSED' AND c.state = 'CLOSED'
             AND c.discovery_epoch > NEW.discovery_epoch)
         OR (NEW.state = 'CLOSED' AND c.state <> 'CLOSED'
             AND c.discovery_epoch < NEW.discovery_epoch)))
  BEGIN
    SELECT RAISE(ABORT, 'candidate_record open candidate must be the newest epoch of its identity');
  END;
CREATE TRIGGER IF NOT EXISTS candidate_record_open_follows_the_last_close
  BEFORE INSERT ON candidate_record
  WHEN EXISTS (
    SELECT 1 FROM candidate_record AS c
     WHERE c.instrument_id = NEW.instrument_id AND c.strategy_id = NEW.strategy_id
       AND c.strategy_version = NEW.strategy_version
       AND c.structural_scope = NEW.structural_scope AND c.horizon = NEW.horizon
       AND ((NEW.state <> 'CLOSED' AND c.state = 'CLOSED'
             AND c.ended_at_ns >= NEW.created_at_ns)
         OR (NEW.state = 'CLOSED' AND c.state <> 'CLOSED'
             AND NEW.ended_at_ns >= c.created_at_ns)))
  BEGIN
    SELECT RAISE(ABORT, 'candidate_record open candidate must be discovered after the last close of its identity');
  END;

CREATE TRIGGER IF NOT EXISTS candidate_record_closed_is_final
  BEFORE UPDATE ON candidate_record
  WHEN OLD.state = 'CLOSED'
  BEGIN SELECT RAISE(ABORT, 'candidate_record is immutable'); END;

CREATE TRIGGER IF NOT EXISTS candidate_record_row_version_advances_by_one
  BEFORE UPDATE ON candidate_record
  WHEN NEW.row_version IS NOT OLD.row_version + 1
  BEGIN SELECT RAISE(ABORT, 'candidate_record is immutable'); END;

-- Identity, discovery axis and creation never move, and neither the lifecycle
-- state nor the revision goes backwards: each would rewrite what the record
-- already said happened. Which forward move is legal is
-- CandidateState::transition's table, applied by the kernel before it writes.
CREATE TRIGGER IF NOT EXISTS candidate_record_history_is_kept
  BEFORE UPDATE ON candidate_record
  WHEN NEW.candidate_id     IS NOT OLD.candidate_id
    OR NEW.instrument_id    IS NOT OLD.instrument_id
    OR NEW.strategy_id      IS NOT OLD.strategy_id
    OR NEW.strategy_version IS NOT OLD.strategy_version
    OR NEW.structural_scope IS NOT OLD.structural_scope
    OR NEW.horizon          IS NOT OLD.horizon
    OR NEW.discovery_epoch  IS NOT OLD.discovery_epoch
    OR NEW.discovery_axis   IS NOT OLD.discovery_axis
    OR NEW.created_at_ns    IS NOT OLD.created_at_ns
    OR NEW.revision < OLD.revision
    OR (CASE NEW.state WHEN 'DISCOVERED' THEN 0 WHEN 'OBSERVING' THEN 1
                       WHEN 'SCENARIO_READY' THEN 2 WHEN 'CLOSED' THEN 3 END)
     < (CASE OLD.state WHEN 'DISCOVERED' THEN 0 WHEN 'OBSERVING' THEN 1
                       WHEN 'SCENARIO_READY' THEN 2 WHEN 'CLOSED' THEN 3 END)
  BEGIN SELECT RAISE(ABORT, 'candidate_record is immutable'); END;

-- The history no column mirrors — all four clocks of the discovery, and the
-- observation instant, the readiness instant and the scenario once set — is
-- kept by `candidate_record_document_history_is_kept`, since generation 25 in
-- `candidate_scenario_rule.sql` (a set scenario may change to its next
-- revision of the same scenario; generations 9–24 had it here, `frozen/`).

CREATE TRIGGER IF NOT EXISTS candidate_record_no_delete
  BEFORE DELETE ON candidate_record
  BEGIN SELECT RAISE(ABORT, 'candidate_record is immutable'); END;

-- ── family ──────────────────────────────────────────────────────────────────

-- The latest Family decided for each instrument (one row per instrument, the
-- ScanSnapshot `families` axis); `fact_json` is that FamilyFact
-- (stock-host composition::scan, `{instrument, family, at}`) and the
-- authority. The rule is ScanRuntime::on_family's FAMILY_REGRESSION: a newer
-- decision replaces the row, an older one may not — a replayed view must never
-- roll the classification back behind a decision already acted on — and at
-- the stored instant only the same Family may be written again.
CREATE TABLE IF NOT EXISTS instrument_family (
  instrument_id  TEXT    NOT NULL PRIMARY KEY,
  -- stock_domain::family::Family (stock-domain/src/family.rs:10): the eight
  -- core families and UNRESOLVED
  family         TEXT    NOT NULL CHECK (family IN (
                   'F01_TREND_CONTINUATION', 'F02_BREAKOUT_CONTINUATION',
                   'F03_BREAKOUT_FAILURE', 'F04_PULLBACK_CONTINUATION',
                   'F05_STRUCTURAL_BREAKDOWN', 'F06_REVERSAL', 'F07_RANGE_STATE',
                   'F08_RECLAIM_RECOVERY', 'UNRESOLVED')),
  decision_at_ns INTEGER NOT NULL CHECK (decision_at_ns >= 0),
  fact_json      TEXT    NOT NULL CHECK (json_valid(fact_json)),
  CHECK (instrument_id IS json_extract(fact_json, '$.instrument')),
  CHECK (family IS json_extract(fact_json, '$.family')),
  CHECK (decision_at_ns IS json_extract(fact_json, '$.at.decision_at_ns'))
) STRICT;

CREATE TRIGGER IF NOT EXISTS instrument_family_never_rewinds
  BEFORE UPDATE ON instrument_family
  WHEN NEW.instrument_id IS NOT OLD.instrument_id
    OR NEW.decision_at_ns < OLD.decision_at_ns
    OR (NEW.decision_at_ns = OLD.decision_at_ns AND NEW.family IS NOT OLD.family)
  BEGIN SELECT RAISE(ABORT, 'instrument_family is immutable'); END;
CREATE TRIGGER IF NOT EXISTS instrument_family_no_delete
  BEFORE DELETE ON instrument_family
  BEGIN SELECT RAISE(ABORT, 'instrument_family is immutable'); END;

-- ── position state ──────────────────────────────────────────────────────────

-- One stock_position::PositionState per position (`state_json`, the
-- authority) plus the management memory the runner keeps beside it
-- (`sidecar_json`: stage, high water, sessions seen, the facts frozen at
-- entry). `applied_cursor` is how far into its input the state has applied, so
-- a replayed event at or below it is recognised as already applied.
--
-- A closed position's row may be deleted (generation 29, FIX-1025 B7/B10: a
-- CLOSED row goes at a later session's seal, its EXIT lot_note written first).
-- Its identity and its pin never move — plan/impl/README.md §2, an open position
-- keeps the strategy/scenario/PM package pin it entered under, the property
-- runtime.sql's open_positions_pin_is_immutable holds for that table — and
-- the cursor never rewinds, because a state rebuilt from an earlier cursor
-- would apply the events after it a second time.
CREATE TABLE IF NOT EXISTS position_state (
  position_id    TEXT    NOT NULL PRIMARY KEY,
  account_id     TEXT    NOT NULL,
  instrument_id  TEXT    NOT NULL,
  lot_id         TEXT    NOT NULL,
  applied_cursor INTEGER NOT NULL CHECK (applied_cursor >= 0),
  row_version    INTEGER NOT NULL CHECK (row_version >= 1),
  updated_at_ns  INTEGER NOT NULL CHECK (updated_at_ns >= 0),
  state_json     TEXT    NOT NULL CHECK (json_valid(state_json)),
  sidecar_json   TEXT    NOT NULL CHECK (json_valid(sidecar_json)),
  CHECK (instrument_id IS json_extract(state_json, '$.instrument_id')),
  CHECK (json_type(state_json, '$.pin') IS 'object')
) STRICT;
CREATE INDEX IF NOT EXISTS ix_position_state_account
  ON position_state (account_id, instrument_id);

CREATE TRIGGER IF NOT EXISTS position_state_row_version_advances_by_one
  BEFORE UPDATE ON position_state
  WHEN NEW.row_version IS NOT OLD.row_version + 1
  BEGIN SELECT RAISE(ABORT, 'position_state is immutable'); END;
CREATE TRIGGER IF NOT EXISTS position_state_identity_and_pin_are_frozen
  BEFORE UPDATE ON position_state
  WHEN NEW.position_id   IS NOT OLD.position_id
    OR NEW.account_id    IS NOT OLD.account_id
    OR NEW.instrument_id IS NOT OLD.instrument_id
    OR NEW.lot_id        IS NOT OLD.lot_id
    OR CASE WHEN json_valid(NEW.state_json)
         THEN json_extract(NEW.state_json, '$.pin') IS NOT json_extract(OLD.state_json, '$.pin')
         ELSE 0 END
  BEGIN SELECT RAISE(ABORT, 'position_state is immutable'); END;
CREATE TRIGGER IF NOT EXISTS position_state_cursor_never_rewinds
  BEFORE UPDATE ON position_state
  WHEN NEW.applied_cursor < OLD.applied_cursor
  BEGIN SELECT RAISE(ABORT, 'position_state is immutable'); END;

-- ── capital allocation ──────────────────────────────────────────────────────

-- One committed stock_position::arbitration::AllocationRecord (IMP-70 §8 "one
-- transaction commit"): the whole batch or nothing, never amended. The stored
-- document is non-authoritative until Allocation::verify replays it against
-- its inputs; the two digests are what that replay compares.
--
-- `input_digest` covers the account snapshot identity, the limits and every
-- request, so one set of inputs is one arbitration: committing it a second
-- time under another id is a retry that would move the capital twice, and is
-- refused.
CREATE TABLE IF NOT EXISTS capital_allocation (
  allocation_id   TEXT    NOT NULL PRIMARY KEY,
  account_id      TEXT    NOT NULL,
  decided_at_ns   INTEGER NOT NULL CHECK (decided_at_ns >= 0),
  input_digest    TEXT    NOT NULL UNIQUE CHECK (length(input_digest) = 64
                                                 AND input_digest NOT GLOB '*[^0-9a-f]*'),
  allocation_hash TEXT    NOT NULL CHECK (length(allocation_hash) = 64
                                          AND allocation_hash NOT GLOB '*[^0-9a-f]*'),
  record_json     TEXT    NOT NULL CHECK (json_valid(record_json)),
  CHECK (account_id IS json_extract(record_json, '$.account_id')),
  CHECK (input_digest IS json_extract(record_json, '$.input_digest')),
  CHECK (allocation_hash IS json_extract(record_json, '$.allocation_hash'))
) STRICT;
CREATE INDEX IF NOT EXISTS ix_capital_allocation_account
  ON capital_allocation (account_id, decided_at_ns);

CREATE TRIGGER IF NOT EXISTS capital_allocation_no_update
  BEFORE UPDATE ON capital_allocation
  BEGIN SELECT RAISE(ABORT, 'capital_allocation is immutable'); END;
CREATE TRIGGER IF NOT EXISTS capital_allocation_no_delete
  BEFORE DELETE ON capital_allocation
  BEGIN SELECT RAISE(ABORT, 'capital_allocation is immutable'); END;
