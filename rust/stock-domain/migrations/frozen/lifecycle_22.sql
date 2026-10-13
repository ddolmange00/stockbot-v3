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

-- The history no column mirrors is kept the same way: all four clocks of the
-- discovery, and the observation instant, the readiness instant and the
-- scenario from the write that set them on. CandidateRegistry sets each once
-- (discover, the move to OBSERVING, attach_scenario), so a later write that
-- changes or clears one is a rewrite. A document that is not JSON is the
-- json_valid CHECK's refusal, not a parse error here.
CREATE TRIGGER IF NOT EXISTS candidate_record_document_history_is_kept
  BEFORE UPDATE ON candidate_record
  WHEN CASE WHEN json_valid(NEW.record_json) THEN
         json_extract(NEW.record_json, '$.created') IS NOT json_extract(OLD.record_json, '$.created')
         OR (json_extract(OLD.record_json, '$.observing_at_ns') IS NOT NULL
             AND json_extract(NEW.record_json, '$.observing_at_ns')
                 IS NOT json_extract(OLD.record_json, '$.observing_at_ns'))
         OR (json_extract(OLD.record_json, '$.ready_at_ns') IS NOT NULL
             AND json_extract(NEW.record_json, '$.ready_at_ns')
                 IS NOT json_extract(OLD.record_json, '$.ready_at_ns'))
         OR (json_extract(OLD.record_json, '$.scenario') IS NOT NULL
             AND json_extract(NEW.record_json, '$.scenario')
                 IS NOT json_extract(OLD.record_json, '$.scenario'))
       ELSE 0 END
  BEGIN SELECT RAISE(ABORT, 'candidate_record is immutable'); END;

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

-- ── No-Trade memory ─────────────────────────────────────────────────────────

-- One stock_runtime::no_trade::NoTradeRecord per row (IMP-70 §15), keyed as
-- NoTradeKey is: the candidate and the Pit4 decision instant it was refused
-- at. Append-only, as NoTradeMemory is.
--
-- The forward outcome is not part of the row. STRATEGY.md §11 has the label
-- generated later and separately (*hindsight 과적합 차단*), so it is its own
-- row in no_trade_outcome — and a record written with one already attached is
-- refused, because that label was chosen before its own window closed.
CREATE TABLE IF NOT EXISTS no_trade_record (
  candidate_id   TEXT    NOT NULL,
  decided_at_ns  INTEGER NOT NULL CHECK (decided_at_ns >= 0),
  -- stock_runtime::no_trade::Counterfactual::code (stock-runtime/src/no_trade.rs)
  counterfactual TEXT    NOT NULL CHECK (counterfactual IN (
                   'POLICY_COUNTERFACTUAL', 'CAPITAL_COUNTERFACTUAL',
                   'EXECUTION_COUNTERFACTUAL')),
  -- stock_domain::quality::Quality (stock-domain/src/quality.rs:7)
  data_quality   TEXT    NOT NULL CHECK (data_quality IN (
                   'HEALTHY', 'DEGRADED', 'STALE', 'MISSING', 'UNSUPPORTED', 'CONFLICTED')),
  record_json    TEXT    NOT NULL CHECK (json_valid(record_json)),
  PRIMARY KEY (candidate_id, decided_at_ns),
  CHECK (candidate_id IS json_extract(record_json, '$.candidate_id')),
  CHECK (decided_at_ns IS json_extract(record_json, '$.decided_at.decision_at_ns')),
  CHECK (counterfactual IS json_extract(record_json, '$.counterfactual')),
  CHECK (data_quality IS json_extract(record_json, '$.data_quality')),
  CHECK (json_type(record_json, '$.reasons') IS 'array'
         AND json_array_length(record_json, '$.reasons') >= 1),
  CHECK (json_extract(record_json, '$.forward_outcome') IS NULL)
) STRICT;

CREATE TRIGGER IF NOT EXISTS no_trade_record_no_update
  BEFORE UPDATE ON no_trade_record
  BEGIN SELECT RAISE(ABORT, 'no_trade_record is immutable'); END;
CREATE TRIGGER IF NOT EXISTS no_trade_record_no_delete
  BEFORE DELETE ON no_trade_record
  BEGIN SELECT RAISE(ABORT, 'no_trade_record is immutable'); END;

-- The record's `reasons`, decomposed: the query "every refusal that carried
-- CAPITAL_DENY" without a JSON parser. The authority is still the list in
-- record_json — `ordinal` is its index, the trigger below refuses a reason the
-- list does not hold at that index, and a reason appears once per record (the
-- kernel refuses DuplicateNoTradeReason). Completeness is the writer's: it
-- writes every entry of the list in the transaction that writes the record.
CREATE TABLE IF NOT EXISTS no_trade_reason (
  candidate_id  TEXT    NOT NULL,
  decided_at_ns INTEGER NOT NULL,
  ordinal       INTEGER NOT NULL CHECK (ordinal >= 0),
  -- stock_runtime::no_trade::NoTradeReason::code (stock-runtime/src/no_trade.rs)
  -- in IMP-70 §15 order; THESIS_INVALIDATED is the ninth, appended after the
  -- eight (owner decision 2026-09-24)
  reason        TEXT    NOT NULL CHECK (reason IN (
                  'DATA_NOT_READY', 'FAMILY_MISMATCH', 'ENTRY_NOT_TRIGGERED',
                  'SAFETY_DENY', 'CAPITAL_DENY', 'LIQUIDITY_DENY', 'EXPIRED',
                  'COMPETING_OPPORTUNITY', 'THESIS_INVALIDATED')),
  PRIMARY KEY (candidate_id, decided_at_ns, ordinal),
  UNIQUE (candidate_id, decided_at_ns, reason),
  FOREIGN KEY (candidate_id, decided_at_ns)
    REFERENCES no_trade_record (candidate_id, decided_at_ns)
) STRICT;
CREATE INDEX IF NOT EXISTS ix_no_trade_reason_reason
  ON no_trade_reason (reason, decided_at_ns);

-- A missing record falls through to the foreign key; a record that lists
-- another reason (or none) at this ordinal is refused here.
CREATE TRIGGER IF NOT EXISTS no_trade_reason_is_listed
  BEFORE INSERT ON no_trade_reason
  WHEN CASE WHEN typeof(NEW.ordinal) = 'integer' AND NEW.ordinal >= 0 THEN EXISTS (
    SELECT 1 FROM no_trade_record AS r
     WHERE r.candidate_id = NEW.candidate_id
       AND r.decided_at_ns = NEW.decided_at_ns
       AND json_extract(r.record_json, '$.reasons[' || NEW.ordinal || ']') IS NOT NEW.reason)
    ELSE 0 END
  BEGIN
    SELECT RAISE(ABORT, 'no_trade_reason must be the reason its record lists at that ordinal');
  END;
CREATE TRIGGER IF NOT EXISTS no_trade_reason_no_update
  BEFORE UPDATE ON no_trade_reason
  BEGIN SELECT RAISE(ABORT, 'no_trade_reason is immutable'); END;
CREATE TRIGGER IF NOT EXISTS no_trade_reason_no_delete
  BEFORE DELETE ON no_trade_reason
  BEGIN SELECT RAISE(ABORT, 'no_trade_reason is immutable'); END;

-- The forward outcome of one refusal: `label_json` is the
-- stock_runtime::no_trade::ForwardOutcome (`observed_at_ns`, `r_multiple_bp`,
-- `source_ref`) and the authority. Its own row, attached once, never rewritten
-- (the human_handoff_resolutions shape: a later fact is a new row, not an edit
-- of the old one); NoTradeMemory refuses a second attach, and the key makes it
-- unwritable. The window it reports was read strictly after the decision —
-- NoTradeRecord::with_forward_outcome refuses anything else
-- (TrialError::ForwardOutcomeRegression) — and the row cannot be labelled at
-- or before the decision either. The source_ref blank test is ASCII
-- whitespace, as for the candidate identity parts.
CREATE TABLE IF NOT EXISTS no_trade_outcome (
  candidate_id      TEXT    NOT NULL,
  decided_at_ns     INTEGER NOT NULL,
  generator_version TEXT    NOT NULL,
  labeled_at_ns     INTEGER NOT NULL,
  label_json        TEXT    NOT NULL CHECK (json_valid(label_json)),
  PRIMARY KEY (candidate_id, decided_at_ns),
  FOREIGN KEY (candidate_id, decided_at_ns)
    REFERENCES no_trade_record (candidate_id, decided_at_ns),
  CHECK (json_type(label_json, '$.observed_at_ns') IS 'integer'),
  CHECK (json_type(label_json, '$.r_multiple_bp') IS 'integer'),
  CHECK (json_type(label_json, '$.source_ref') IS 'text'
         AND trim(json_extract(label_json, '$.source_ref'), char(9, 10, 11, 12, 13, 32)) <> ''),
  CHECK (json_extract(label_json, '$.observed_at_ns') > decided_at_ns),
  CHECK (labeled_at_ns > decided_at_ns)
) STRICT;

CREATE TRIGGER IF NOT EXISTS no_trade_outcome_no_update
  BEFORE UPDATE ON no_trade_outcome
  BEGIN SELECT RAISE(ABORT, 'no_trade_outcome is immutable'); END;
CREATE TRIGGER IF NOT EXISTS no_trade_outcome_no_delete
  BEFORE DELETE ON no_trade_outcome
  BEGIN SELECT RAISE(ABORT, 'no_trade_outcome is immutable'); END;

-- ── decision tape ───────────────────────────────────────────────────────────

-- One decision tape = one run of one account (IMP-70 §10). The mode is
-- engraved on the run as §9 requires; the release identity is what the run
-- executed.
CREATE TABLE IF NOT EXISTS decision_run (
  run_id           TEXT    NOT NULL PRIMARY KEY,
  account_id       TEXT    NOT NULL,
  -- stock_runtime::replay::ReplayMode::code (stock-runtime/src/replay.rs), the
  -- list research.sql's repro_capsules.replay_mode holds
  replay_mode      TEXT    NOT NULL CHECK (replay_mode IN (
                     'IDEAL_PIT_REPLAY', 'DELIVERY_REPLAY', 'SHADOW_REPLAY')),
  release_identity TEXT    NOT NULL,
  opened_at_ns     INTEGER NOT NULL CHECK (opened_at_ns >= 0)
) STRICT;

-- One link of a run's decision tape (stock_runtime::tape::TapeLink): the
-- StepItem, the link that caused it (`parent_link_id`), a causal predecessor
-- outside its own path (`after_link_id`: a position-management decision
-- follows the latest POSITION_MUTATION of the position it manages, which is
-- not its parent), and the market facts its decision read. The kernel keeps a
-- run's links as a log and admits each one through DecisionTape::push_link;
-- this table holds the rules push_link checks against the links already
-- recorded, row by row:
--
--   * the run is not sealed (TapeError::Sealed);
--   * `link_id` is TapeLink::link_id_for its own item, `<KIND_CODE>:<item id>`,
--     once per run (DuplicateLinkId): a link is identified by what it names;
--   * the ordering key comes strictly after every key the run holds
--     (OrderingRegression): IN-0021's one order, in which two links on one key
--     are an ambiguity rather than an order;
--   * a root names at least one market fact;
--   * the parent is already in the run (UnknownParent) and its kind comes
--     strictly first (LinkKindOrder);
--   * the after link is already in the run (UnknownAfter) and is not the
--     parent, whose edge is recorded already.
--
-- What only a walk up the parent chain can see stays the kernel's: an after
-- link that is some other ancestor, and the prerequisite chain of the path
-- from the root down to the link (DecisionStep::new — CausalOrder for a fill
-- whose parent is not an order).
--
-- Every reference must name a row already written and every key must follow
-- the run's last, so a multi-row INSERT is held to the log's order row by row:
-- no row names one listed after it or carries an earlier key, and no cycle can
-- form. The composite foreign keys declare the same relations; the UNIQUE key
-- is the index the order check reads. `item_json` is the StepItem and the
-- authority, the ordering key decomposed beside it. `engine_delivery_seq`
-- starts at 1: the allocator hands out engine_sequence.issued + 1, and 0 is
-- "none issued".
CREATE TABLE IF NOT EXISTS decision_tape_link (
  run_id               TEXT    NOT NULL REFERENCES decision_run (run_id),
  link_id              TEXT    NOT NULL,
  parent_link_id       TEXT,
  after_link_id        TEXT,
  -- stock_runtime::tape::StepKind::code (stock-runtime/src/tape.rs), in causal
  -- order
  kind                 TEXT    NOT NULL CHECK (kind IN (
                         'CANDIDATE_TRANSITION', 'SCENARIO_REVISION', 'ENTRY_PM_INTENT',
                         'CAPITAL_DECISION', 'ORDER_INTENT', 'FILL', 'POSITION_MUTATION',
                         'OUTCOME')),
  engine_delivery_seq  INTEGER NOT NULL CHECK (engine_delivery_seq >= 1),
  -- stock_runtime::queue::PriorityClass::as_u8 (stock-runtime/src/queue.rs): P0..P5
  priority_class       INTEGER NOT NULL CHECK (priority_class BETWEEN 0 AND 5),
  source_seq           INTEGER NOT NULL CHECK (source_seq >= 0),
  stable_id            TEXT    NOT NULL,
  semantic_fingerprint TEXT    NOT NULL CHECK (length(semantic_fingerprint) = 64
                                               AND semantic_fingerprint NOT GLOB '*[^0-9a-f]*'),
  item_json            TEXT    NOT NULL CHECK (json_valid(item_json)),
  market_fact_ids_json TEXT    NOT NULL CHECK (json_valid(market_fact_ids_json)),
  PRIMARY KEY (run_id, link_id),
  UNIQUE (run_id, engine_delivery_seq, priority_class, source_seq, stable_id),
  FOREIGN KEY (run_id, parent_link_id) REFERENCES decision_tape_link (run_id, link_id),
  FOREIGN KEY (run_id, after_link_id) REFERENCES decision_tape_link (run_id, link_id),
  CHECK (after_link_id IS NULL OR after_link_id IS NOT parent_link_id),
  CHECK (json_type(market_fact_ids_json) = 'array'),
  CHECK (parent_link_id IS NOT NULL OR json_array_length(market_fact_ids_json) >= 1),
  CHECK (kind IS json_extract(item_json, '$.kind')),
  CHECK (semantic_fingerprint IS json_extract(item_json, '$.semantic_fingerprint')),
  CHECK (engine_delivery_seq IS json_extract(item_json, '$.ordering.engine_delivery_seq')),
  CHECK (priority_class IS json_extract(item_json, '$.ordering.priority_class')),
  CHECK (source_seq IS json_extract(item_json, '$.ordering.source_seq')),
  CHECK (stable_id IS json_extract(item_json, '$.ordering.stable_id')),
  CHECK (link_id IS kind || ':' || json_extract(item_json, '$.id'))
) STRICT;

-- The run's books, closed (DecisionTape::seal): the opening the terminal
-- accounting was proved against, the accounting itself, and the two digests a
-- ReproCapsule carries — `causal_hash` under the rule TAPE_RULE_ID names. A
-- sealed tape is closed (TapeError::Sealed), so a link may not be added to a
-- run that has one.
CREATE TABLE IF NOT EXISTS decision_tape_seal (
  run_id          TEXT    NOT NULL PRIMARY KEY REFERENCES decision_run (run_id),
  causal_hash     TEXT    NOT NULL CHECK (length(causal_hash) = 64
                                          AND causal_hash NOT GLOB '*[^0-9a-f]*'),
  accounting_hash TEXT    NOT NULL CHECK (length(accounting_hash) = 64
                                          AND accounting_hash NOT GLOB '*[^0-9a-f]*'),
  sealed_at_ns    INTEGER NOT NULL CHECK (sealed_at_ns >= 0),
  opening_json    TEXT    NOT NULL CHECK (json_valid(opening_json)),
  terminal_json   TEXT    NOT NULL CHECK (json_valid(terminal_json))
) STRICT;

CREATE TRIGGER IF NOT EXISTS decision_tape_link_run_is_open
  BEFORE INSERT ON decision_tape_link
  WHEN EXISTS (SELECT 1 FROM decision_tape_seal WHERE run_id = NEW.run_id)
  BEGIN SELECT RAISE(ABORT, 'decision_tape_link must not extend a sealed run'); END;

-- OrderingKey's order (stock-domain/src/time.rs:143) — engine_delivery_seq,
-- then priority_class, source_seq, stable_id: a row-value comparison, strict.
-- The parent and the after link are rows of the run, so this also puts both
-- strictly before the link.
CREATE TRIGGER IF NOT EXISTS decision_tape_link_follows_the_log
  BEFORE INSERT ON decision_tape_link
  WHEN EXISTS (
    SELECT 1 FROM decision_tape_link AS l
     WHERE l.run_id = NEW.run_id
       AND (l.engine_delivery_seq, l.priority_class, l.source_seq, l.stable_id)
        >= (NEW.engine_delivery_seq, NEW.priority_class, NEW.source_seq, NEW.stable_id))
  BEGIN SELECT RAISE(ABORT, 'decision_tape_link must come after every link of its run in OrderingKey order'); END;

CREATE TRIGGER IF NOT EXISTS decision_tape_link_parent_is_in_the_run
  BEFORE INSERT ON decision_tape_link
  WHEN NEW.parent_link_id IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM decision_tape_link AS p
     WHERE p.run_id = NEW.run_id AND p.link_id = NEW.parent_link_id)
  BEGIN SELECT RAISE(ABORT, 'decision_tape_link must name a parent already in its run'); END;
CREATE TRIGGER IF NOT EXISTS decision_tape_link_after_is_in_the_run
  BEFORE INSERT ON decision_tape_link
  WHEN NEW.after_link_id IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM decision_tape_link AS a
     WHERE a.run_id = NEW.run_id AND a.link_id = NEW.after_link_id)
  BEGIN SELECT RAISE(ABORT, 'decision_tape_link must name an after_link_id already in its run'); END;

-- StepKind::index (stock-runtime/src/tape.rs) is the rank.
CREATE TRIGGER IF NOT EXISTS decision_tape_link_kind_follows_parent
  BEFORE INSERT ON decision_tape_link
  WHEN NEW.parent_link_id IS NOT NULL AND EXISTS (
    SELECT 1 FROM decision_tape_link AS p
     WHERE p.run_id = NEW.run_id AND p.link_id = NEW.parent_link_id
       AND (CASE p.kind WHEN 'CANDIDATE_TRANSITION' THEN 0 WHEN 'SCENARIO_REVISION' THEN 1
                        WHEN 'ENTRY_PM_INTENT' THEN 2 WHEN 'CAPITAL_DECISION' THEN 3
                        WHEN 'ORDER_INTENT' THEN 4 WHEN 'FILL' THEN 5
                        WHEN 'POSITION_MUTATION' THEN 6 WHEN 'OUTCOME' THEN 7 END)
        >= (CASE NEW.kind WHEN 'CANDIDATE_TRANSITION' THEN 0 WHEN 'SCENARIO_REVISION' THEN 1
                          WHEN 'ENTRY_PM_INTENT' THEN 2 WHEN 'CAPITAL_DECISION' THEN 3
                          WHEN 'ORDER_INTENT' THEN 4 WHEN 'FILL' THEN 5
                          WHEN 'POSITION_MUTATION' THEN 6 WHEN 'OUTCOME' THEN 7 END))
  BEGIN SELECT RAISE(ABORT, 'decision_tape_link must come after its parent in StepKind order'); END;

CREATE TRIGGER IF NOT EXISTS decision_run_no_update
  BEFORE UPDATE ON decision_run
  BEGIN SELECT RAISE(ABORT, 'decision_run is immutable'); END;
CREATE TRIGGER IF NOT EXISTS decision_run_no_delete
  BEFORE DELETE ON decision_run
  BEGIN SELECT RAISE(ABORT, 'decision_run is immutable'); END;
CREATE TRIGGER IF NOT EXISTS decision_tape_link_no_update
  BEFORE UPDATE ON decision_tape_link
  BEGIN SELECT RAISE(ABORT, 'decision_tape_link is immutable'); END;
CREATE TRIGGER IF NOT EXISTS decision_tape_link_no_delete
  BEFORE DELETE ON decision_tape_link
  BEGIN SELECT RAISE(ABORT, 'decision_tape_link is immutable'); END;
CREATE TRIGGER IF NOT EXISTS decision_tape_seal_no_update
  BEFORE UPDATE ON decision_tape_seal
  BEGIN SELECT RAISE(ABORT, 'decision_tape_seal is immutable'); END;
CREATE TRIGGER IF NOT EXISTS decision_tape_seal_no_delete
  BEFORE DELETE ON decision_tape_seal
  BEGIN SELECT RAISE(ABORT, 'decision_tape_seal is immutable'); END;

-- ── runner journal ──────────────────────────────────────────────────────────

-- What the runner recorded, in the order it recorded it. UPDATE is refused and
-- DELETE is the retention path, as for soak_samples (observability.sql): an
-- unbounded series on the trading host is itself a resource regression. One
-- entry is exempt from retention: the newest.
--
-- It is the high-water mark. Pruning must not make a number reusable, or a
-- cursor kept elsewhere ("applied up to journal_seq N") would read a new entry
-- as one it already applied, so a new entry must come after every entry the
-- table holds — and since the newest is never deleted, the entries it holds
-- always include the highest number ever issued. The mark is a row of the
-- table rather than sqlite_sequence, which any statement may rewrite and no
-- trigger can guard, so no pruning and no edit elsewhere can lower it; a
-- number left to SQLite (NULL) becomes that highest number + 1. A retention
-- pass spares the newest entry (`AND journal_seq < (SELECT max(journal_seq)
-- FROM runner_journal)`); a DELETE that reaches it is refused as a whole.
--
-- The append rule runs AFTER the insert because only then is a number left to
-- SQLite real (a BEFORE INSERT trigger reads it as -1). RAISE(ABORT) still
-- undoes the whole statement, and rows added earlier in the same statement
-- count as held.
CREATE TABLE IF NOT EXISTS runner_journal (
  journal_seq    INTEGER PRIMARY KEY CHECK (journal_seq >= 1),
  recorded_at_ns INTEGER NOT NULL CHECK (recorded_at_ns >= 0),
  recorded_json  TEXT    NOT NULL CHECK (json_valid(recorded_json))
) STRICT;

CREATE TRIGGER IF NOT EXISTS runner_journal_appends_only
  AFTER INSERT ON runner_journal
  WHEN NEW.journal_seq <= (
    SELECT max(journal_seq) FROM runner_journal WHERE journal_seq <> NEW.journal_seq)
  BEGIN
    SELECT RAISE(ABORT, 'runner_journal must append after every journal_seq it has issued');
  END;
CREATE TRIGGER IF NOT EXISTS runner_journal_keeps_its_newest_entry
  BEFORE DELETE ON runner_journal
  WHEN OLD.journal_seq = (SELECT max(journal_seq) FROM runner_journal)
  BEGIN SELECT RAISE(ABORT, 'runner_journal keeps its newest entry'); END;
CREATE TRIGGER IF NOT EXISTS runner_journal_no_update
  BEFORE UPDATE ON runner_journal
  BEGIN SELECT RAISE(ABORT, 'runner_journal is immutable'); END;

-- ── position state ──────────────────────────────────────────────────────────

-- One stock_position::PositionState per position (`state_json`, the
-- authority) plus the management memory the runner keeps beside it
-- (`sidecar_json`: stage, high water, sessions seen, the facts frozen at
-- entry). `applied_cursor` is how far into its input the state has applied, so
-- a replayed event at or below it is recognised as already applied.
--
-- A closed position keeps its last state: the row is never deleted. Its
-- identity and its pin never move — plan/impl/README.md §2, an open position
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
CREATE TRIGGER IF NOT EXISTS position_state_no_delete
  BEFORE DELETE ON position_state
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
