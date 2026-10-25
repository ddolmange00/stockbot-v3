-- data/state/runtime.sqlite  --  single writer = stock-runtime
-- ARCHITECTURE.md 6 (mutable runtime state) / IN-0011.md 12.
--
-- Conventions
--   * every table is STRICT: a REAL can never land in an INTEGER tick column.
--   * money / price / qty are integer ticks: <name>_raw with a companion scale.
--   * *_at_ns are nanoseconds since the unix epoch; *_unix_s are whole seconds
--     (lease and kill-switch bookkeeping only).
--   * state columns hold stock-domain code() strings and are CHECK-constrained
--     to the matching enum, so a typo fails at write time rather than at read.
--   * no column is nullable unless its absence is a real, distinguishable fact.
--   * writer_lease lives in migrations/lease.sql and is applied before this file.

-- Open positions. The pin columns freeze the package/scenario a position was
-- entered under; a redeploy must never mutate them without a migration event.
-- The trigger below that follows this table is what makes that true.
CREATE TABLE IF NOT EXISTS open_positions (
  position_id                   TEXT    NOT NULL PRIMARY KEY,
  account_id                    TEXT    NOT NULL,
  market                        TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  instrument_id                 TEXT    NOT NULL,
  qty_raw                       INTEGER NOT NULL,
  qty_scale                     INTEGER NOT NULL,
  avg_price_raw                 INTEGER NOT NULL,
  price_scale                   INTEGER NOT NULL,
  management_owner_strategy     TEXT    NOT NULL,
  strategy_package_id           TEXT    NOT NULL,
  package_hash                  TEXT    NOT NULL,
  package_version               TEXT    NOT NULL,
  originating_scenario_id       TEXT    NOT NULL,
  originating_scenario_revision INTEGER NOT NULL,
  position_policy_version       TEXT    NOT NULL,
  entry_decision_id             TEXT    NOT NULL,
  opened_at_ns                  INTEGER NOT NULL,
  updated_at_ns                 INTEGER NOT NULL,
  -- Optimistic-concurrency identity of the position state, advanced by the
  -- writer inside the same transaction as the mutation it describes.
  --
  -- It is a counter and not a timestamp because `updated_at_ns` is wall time:
  -- two mutations inside the same nanosecond, a repeated instant or an NTP step
  -- backwards all make a newer state quote an old-or-equal `updated_at_ns`, and
  -- an operator card holding that value would then look current again. The
  -- counter has no such alias; `updated_at_ns` stays metadata (when, for a
  -- human reading the row), never identity.
  state_revision                INTEGER NOT NULL DEFAULT 1 CHECK (state_revision > 0)
) STRICT;
CREATE INDEX IF NOT EXISTS ix_open_positions_account
  ON open_positions (account_id, instrument_id);

-- The pin is frozen at the storage boundary, not by convention.
--
-- "the registry never writes those columns" is a property of one module; this
-- is a property of the database, so a management path, a repair script or a
-- future writer cannot re-point an open lot at the package that replaced the
-- one it was entered under. qty/avg_price/scales/updated_at stay writable —
-- they are what a position does while it is open.
--
-- The eight columns are the PositionPin axes (stock-domain package.rs): the
-- package identity (id/hash/version), the scenario that originated the lot
-- (id/revision), the position-policy version, the entry decision, and the
-- single management owner (STRATEGY.md 3-5: one owner per lot).
--
-- The message is registry.sql's convention verbatim, '<table> is immutable',
-- because error.rs maps exactly that suffix to DomainError::ImmutableRecord;
-- what is immutable here is the pin, and the trigger fires on nothing else.
CREATE TRIGGER IF NOT EXISTS open_positions_pin_is_immutable
  BEFORE UPDATE ON open_positions
  WHEN NEW.management_owner_strategy     IS NOT OLD.management_owner_strategy
    OR NEW.strategy_package_id           IS NOT OLD.strategy_package_id
    OR NEW.package_hash                  IS NOT OLD.package_hash
    OR NEW.package_version               IS NOT OLD.package_version
    OR NEW.originating_scenario_id       IS NOT OLD.originating_scenario_id
    OR NEW.originating_scenario_revision IS NOT OLD.originating_scenario_revision
    OR NEW.position_policy_version       IS NOT OLD.position_policy_version
    OR NEW.entry_decision_id             IS NOT OLD.entry_decision_id
  BEGIN SELECT RAISE(ABORT, 'open_positions is immutable'); END;

-- A published revision is spent. Every UPDATE has to advance `state_revision`,
-- so "the writer forgot to bump it" is a refused write rather than two distinct
-- states sharing one identity. Reusing an already-published revision is the
-- same class of rewrite as re-pointing a pin, so it carries the same message
-- and lands as DomainError::ImmutableRecord.
CREATE TRIGGER IF NOT EXISTS open_positions_revision_is_monotone
  BEFORE UPDATE ON open_positions
  WHEN NEW.state_revision <= OLD.state_revision
  BEGIN SELECT RAISE(ABORT, 'open_positions is immutable'); END;

-- Runtime's view of in-flight orders. Broker truth lives in execution.sqlite;
-- this table only tracks what the runtime believes it asked for.
CREATE TABLE IF NOT EXISTS open_orders (
  intent_id         TEXT    NOT NULL PRIMARY KEY,
  idempotency_key   TEXT    NOT NULL UNIQUE,
  account_id        TEXT    NOT NULL,
  instrument_id     TEXT    NOT NULL,
  side              TEXT    NOT NULL CHECK (side IN ('BUY', 'SELL')),
  order_kind        TEXT    NOT NULL CHECK (order_kind IN ('MARKET', 'LIMIT')),
  qty_raw           INTEGER NOT NULL,
  qty_scale         INTEGER NOT NULL,
  limit_price_raw   INTEGER,          -- NULL for MARKET, never 0 as a stand-in
  price_scale       INTEGER NOT NULL,
  -- PENDING_CANCEL = a cancel was sent and the broker has not resolved it.
  -- It is a state and not a boolean beside the state on purpose: a flag can
  -- disagree with the state, and "cancel requested" is not "cancelled".
  state             TEXT    NOT NULL CHECK (state IN (
                      'INTENT', 'PREFLIGHT', 'SUBMITTED', 'ACK', 'PARTIAL',
                      'PENDING_CANCEL', 'FILLED', 'CANCELLED', 'REJECTED',
                      'UNKNOWN_RECOVERY')),
  scenario_id       TEXT    NOT NULL,
  scenario_revision INTEGER NOT NULL,
  rung_id           TEXT,             -- NULL when the order is not a ladder leg
  created_at_ns     INTEGER NOT NULL,
  updated_at_ns     INTEGER NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS ix_open_orders_account_state
  ON open_orders (account_id, state);

-- Capital held for a scenario before the order exists. KR and US accounts are
-- fully independent (STRATEGY.md 1).
--
-- Two independent axes, two columns (STRATEGY.md 1, owner decision
-- GPT-REPLY-8c-0002 Decision 2 recorded in plan/S8.md D):
--
--   reservation_class = how hard the claim on cash is. Available cash is
--     account cash minus HARD_RESERVED only; CONDITIONAL_CLAIM is stress demand
--     and OPPORTUNISTIC is a right to spare capital. Folding these into `state`
--     would make "a hard reservation that is still only REQUESTED" unwritable.
--   state = where the allocation saga is. The broker is not a transaction
--     participant, so this is a saga, not two-phase commit.
--
-- Both sets are stock-domain code() strings (src/reservation.rs), so a typo
-- fails at write time.
--
-- MIGRATION RULE (user_version 1 -> 3, no silent translation).
--   Generation 1 of this file constrained `state` to
--   ('RESERVED', 'CONSUMED', 'RELEASED', 'EXPIRED') and had no
--   reservation_class column. sqlite/migrate.rs migrates it in one transaction
--   and translates only what is decidable from a stored row:
--     CONSUMED -> COMMITTED, RELEASED -> RELEASED, EXPIRED -> EXPIRED
--     (three terminals, same meaning, same history);
--     RESERVED -> refused. It spans REQUESTED / PREPARED / SUBMITTING /
--     BROKER_ACK, so picking one would invent a fact about live capital. A
--     file holding such a row is left untouched and needs a human decision.
--   Every carried row gets reservation_class = 'HARD_RESERVED': generation 1
--   had no class and every reservation deducted cash, so this can only
--   over-state the lock, never under-state it -- and it is inert, because
--   available cash counts HARD_RESERVED in live states only and the three
--   values that survive are all terminal.
--   Generation 2 (the registry tables) was never committed, so no file is of
--   that generation; open_with_wal refuses one and says so.
CREATE TABLE IF NOT EXISTS capital_reservations (
  reservation_id    TEXT    NOT NULL PRIMARY KEY,
  account_id        TEXT    NOT NULL,
  strategy_id       TEXT    NOT NULL,
  scenario_id       TEXT    NOT NULL,
  scenario_revision INTEGER NOT NULL,
  amount_raw        INTEGER NOT NULL,
  amount_scale      INTEGER NOT NULL,
  currency          TEXT    NOT NULL,
  reservation_class TEXT    NOT NULL CHECK (reservation_class IN (
                      'HARD_RESERVED', 'CONDITIONAL_CLAIM', 'OPPORTUNISTIC')),
  state             TEXT    NOT NULL CHECK (state IN (
                      'REQUESTED', 'PREPARED', 'SUBMITTING', 'BROKER_ACK',
                      'PARTIAL', 'REJECT', 'UNKNOWN', 'COMMITTED', 'RELEASED',
                      'EXPIRED', 'RECOVERY_LOCK')),
  created_at_ns     INTEGER NOT NULL,
  expires_at_ns     INTEGER NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS ix_capital_reservations_account
  ON capital_reservations (account_id, state);
-- Available cash is read as "sum of HARD_RESERVED, live states only", so the
-- class leads this index.
CREATE INDEX IF NOT EXISTS ix_capital_reservations_class
  ON capital_reservations (reservation_class, account_id, state);

-- Buys decided but not yet handed to execution (restart-safe queue).
CREATE TABLE IF NOT EXISTS pending_buys (
  pending_id     TEXT    NOT NULL PRIMARY KEY,
  account_id     TEXT    NOT NULL,
  instrument_id  TEXT    NOT NULL,
  intent_id      TEXT    NOT NULL,
  reservation_id TEXT    NOT NULL,
  qty_raw        INTEGER NOT NULL,
  qty_scale      INTEGER NOT NULL,
  rung_id        TEXT,
  created_at_ns  INTEGER NOT NULL
) STRICT;

-- One management owner per lot (STRATEGY.md 3-5). Other strategies may only
-- advise, so this mapping is what makes double-management structurally impossible.
CREATE TABLE IF NOT EXISTS strategy_instance_ownership (
  lot_id                        TEXT    NOT NULL PRIMARY KEY,
  position_id                   TEXT    NOT NULL,
  account_id                    TEXT    NOT NULL,
  instrument_id                 TEXT    NOT NULL,
  management_owner_strategy     TEXT    NOT NULL,
  originating_scenario_id       TEXT    NOT NULL,
  originating_scenario_revision INTEGER NOT NULL,
  assigned_at_ns                INTEGER NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS ix_ownership_position
  ON strategy_instance_ownership (position_id);

CREATE TABLE IF NOT EXISTS idempotency_keys (
  idempotency_key TEXT    NOT NULL PRIMARY KEY,
  scope           TEXT    NOT NULL,
  request_hash    TEXT    NOT NULL,
  outcome         TEXT,              -- NULL until the outcome is known
  created_at_ns   INTEGER NOT NULL,
  settled_at_ns   INTEGER
) STRICT;
-- The open human reconcile requests are counted after every execution frame
-- (`DurableExecution::counts`), and this table keeps a receipt of every frame
-- for the life of the file: the count reads the few requests through this
-- index instead of scanning every receipt, a cost that grew with the day.
CREATE INDEX IF NOT EXISTS ix_idempotency_reconcile_requested
  ON idempotency_keys (scope) WHERE outcome = 'RECONCILE_REQUESTED';

-- The runner's liveness row, one per writer, restated by the runtime at most
-- once a second while a Shadow runner is booted (generation 10). `phase` is
-- the service lifecycle state (stock_runtime::lifecycle::ServiceState, §8)
-- at the instant of the row. 'UNKNOWN' is the value of a row written before
-- the column existed — generation 9 had a table and no writer, so no real
-- file carries one — and the runtime never writes it. `execution_mode` admits
-- 'PAPER' from generation 16 (`ExecutionMode::Paper`, plan/LIVE.md LIVE-13:
-- a runtime whose runner plans a KIS 모의투자 account beside its Shadow one);
-- sqlite/migrate.rs rebuilds the table of an older file with every row.
CREATE TABLE IF NOT EXISTS runtime_heartbeat (
  writer         TEXT    NOT NULL PRIMARY KEY,
  pid            INTEGER NOT NULL,
  sequence       INTEGER NOT NULL,
  execution_mode TEXT    NOT NULL CHECK (execution_mode IN (
                   'REPLAY', 'SHADOW', 'LIVE_DRY_RUN', 'LIMITED_LIVE', 'PRODUCTION_LIVE',
                   'PAPER')),
  sent_at_ns     INTEGER NOT NULL,
  phase          TEXT    NOT NULL DEFAULT 'UNKNOWN' CHECK (phase IN (
                   'STARTING', 'RECOVERING', 'READY', 'DEGRADED', 'DRAINING', 'STOPPED',
                   'UNKNOWN'))
) STRICT;

-- One row per account: KR may be halted while US keeps trading.
CREATE TABLE IF NOT EXISTS kill_switch (
  account_id        TEXT    NOT NULL PRIMARY KEY,
  engaged           INTEGER NOT NULL CHECK (engaged IN (0, 1)),
  reason            TEXT    NOT NULL,
  engaged_at_unix_s INTEGER NOT NULL,
  actor             TEXT    NOT NULL
) STRICT;
-- data/state/runtime.sqlite (strategy registry)  --  single writer = stock-runtime
-- plan/S8.md C (atomic activation/promotion/rollback) / IMP-30 5 and 6 /
-- STRATEGY.md 3-5: a redeploy never mutates an open position's pin.
--
-- Applied immediately after runtime.sql, as the second half of RUNTIME_DDL:
-- deployment decisions and open_positions must be readable and writable in one
-- transaction, because "may this package retire?" is answered by counting the
-- positions still pinned to it. SQLite gives no cross-file atomicity, so a
-- separate registry database would reopen that race.
--
-- Conventions are runtime.sql's, plus two:
--
--   * three of these tables are immutable. UPDATE and DELETE are refused by a
--     trigger whose message is exactly '<table> is immutable'; the Rust
--     conversion in error.rs turns that into DomainError::ImmutableRecord, so a
--     rewrite attempt is a named contract violation rather than a generic
--     SQLite failure.
--   * revision numbers are NOT AUTOINCREMENT. activate_cas computes
--     expected + 1 inside the transaction, so a stale planner cannot consume a
--     revision number on its way to being refused.

-- What was compiled. package_id is the content address, so the row is immutable
-- by construction: different bytes are a different package_id.
CREATE TABLE IF NOT EXISTS package_record (
  package_id    TEXT    NOT NULL PRIMARY KEY,
  strategy_id   TEXT    NOT NULL,
  version       TEXT    NOT NULL,
  -- Kept as its own column for readability of the contract, and CHECKed so the
  -- two can never disagree: the compiler sets package_id = package_hash.
  package_hash  TEXT    NOT NULL CHECK (package_hash = package_id),
  fingerprint   TEXT    NOT NULL,
  ir_hash       TEXT    NOT NULL,
  manifest_json TEXT    NOT NULL,
  -- The authoritative artifact. A path would let the file change between
  -- registration and activation; bytes in the row cannot.
  spkg_pb       BLOB    NOT NULL,
  created_at_ns INTEGER NOT NULL,
  -- IMP-30 10: the same strategy id and version with different content is a
  -- different experiment wearing the same name.
  UNIQUE (strategy_id, version)
) STRICT;

CREATE TRIGGER IF NOT EXISTS package_record_no_update
  BEFORE UPDATE ON package_record
  BEGIN SELECT RAISE(ABORT, 'package_record is immutable'); END;
CREATE TRIGGER IF NOT EXISTS package_record_no_delete
  BEFORE DELETE ON package_record
  BEGIN SELECT RAISE(ABORT, 'package_record is immutable'); END;

-- What research currently believes about a package. This changes while the
-- package does not, so it is an append-only event log rather than a column on
-- the immutable record.
CREATE TABLE IF NOT EXISTS package_research_event (
  event_id       TEXT    NOT NULL PRIMARY KEY,
  package_id     TEXT    NOT NULL REFERENCES package_record (package_id),
  state          TEXT    NOT NULL CHECK (state IN (
                   'COMPILED', 'VALIDATED', 'SHADOW_ACTIVE', 'PROMOTABLE')),
  recorded_at_ns INTEGER NOT NULL,
  actor          TEXT    NOT NULL,
  evidence_ref   TEXT    -- NULL while no evidence has been recorded
) STRICT;
CREATE INDEX IF NOT EXISTS ix_package_research_event_package
  ON package_research_event (package_id, recorded_at_ns);

CREATE TRIGGER IF NOT EXISTS package_research_event_no_update
  BEFORE UPDATE ON package_research_event
  BEGIN SELECT RAISE(ABORT, 'package_research_event is immutable'); END;
CREATE TRIGGER IF NOT EXISTS package_research_event_no_delete
  BEFORE DELETE ON package_research_event
  BEGIN SELECT RAISE(ABORT, 'package_research_event is immutable'); END;

-- One immutable deployment decision. Rolling back selects an earlier revision's
-- membership again; it never edits one.
CREATE TABLE IF NOT EXISTS deployment_set (
  revision          INTEGER NOT NULL PRIMARY KEY CHECK (revision > 0),
  created_at_ns     INTEGER NOT NULL,
  actor             TEXT    NOT NULL,
  reason            TEXT    NOT NULL,
  -- Both stay NULL until the release bundle (OPS-19 / ladder 95) exists. They
  -- are declared now because there is no migration runner yet, and NULL is the
  -- honest representation of "this fact does not exist", not a placeholder.
  config_hash       TEXT,
  release_bundle_id TEXT
) STRICT;

CREATE TRIGGER IF NOT EXISTS deployment_set_no_update
  BEFORE UPDATE ON deployment_set
  BEGIN SELECT RAISE(ABORT, 'deployment_set is immutable'); END;
CREATE TRIGGER IF NOT EXISTS deployment_set_no_delete
  BEFORE DELETE ON deployment_set
  BEGIN SELECT RAISE(ABORT, 'deployment_set is immutable'); END;

-- Membership of one revision: at most one package per strategy.
CREATE TABLE IF NOT EXISTS deployment_member (
  revision      INTEGER NOT NULL REFERENCES deployment_set (revision),
  strategy_id   TEXT    NOT NULL,
  package_id    TEXT    NOT NULL REFERENCES package_record (package_id),
  -- IMP-30 6 runtime states. ACTIVE admits new entries, NO_NEW keeps existing
  -- positions on their pinned package, RETIRED is terminal.
  -- The CHECK constrains the vocabulary only. "RETIRED needs zero remaining
  -- owners" is NOT enforced here. The gate's owner is `stockctl packages`
  -- (stock_host::packages): it refuses RETIRED while the strategy still has
  -- open lots, a revision that drops or re-versions a strategy with open lots
  -- or open candidates, and a RETIRED package deployed ACTIVE or NO_NEW again.
  runtime_state TEXT    NOT NULL CHECK (runtime_state IN ('ACTIVE', 'NO_NEW', 'RETIRED')),
  PRIMARY KEY (revision, strategy_id)
) STRICT;

CREATE TRIGGER IF NOT EXISTS deployment_member_no_update
  BEFORE UPDATE ON deployment_member
  BEGIN SELECT RAISE(ABORT, 'deployment_member is immutable'); END;
CREATE TRIGGER IF NOT EXISTS deployment_member_no_delete
  BEFORE DELETE ON deployment_member
  BEGIN SELECT RAISE(ABORT, 'deployment_member is immutable'); END;

-- The only mutable row in this file. Moving it is the activation; that single
-- UPDATE is the compare-and-swap. Its absence means nothing has ever been
-- activated, which is a distinguishable fact and not revision 0.
CREATE TABLE IF NOT EXISTS active_pointer (
  id       INTEGER NOT NULL PRIMARY KEY CHECK (id = 1),
  revision INTEGER NOT NULL REFERENCES deployment_set (revision)
) STRICT;
-- The runtime's local outgoing transport evidence (runtime.sqlite generation 27,
-- plan/impl/STAGE-BOUNDARIES.md §9-5): migrations/ipc.sql with one more channel,
-- EXECUTION_LIVE — the runtime's second execution link, to the live accounts'
-- execd. execution.sqlite keeps migrations/ipc.sql: an execd holds one link, its
-- EXECUTION channel, whichever accounts it owns.
-- All sequence values are unsigned, fixed-width big-endian BLOBs.
CREATE TABLE IF NOT EXISTS ipc_session_state (
  channel           TEXT NOT NULL PRIMARY KEY
                      CHECK (channel IN ('EXECUTION', 'EXECUTION_LIVE', 'TELEMETRY')),
  session_id        TEXT NOT NULL CHECK (length(trim(session_id)) > 0),
  last_sent_seq     BLOB NOT NULL CHECK (length(last_sent_seq) = 8),
  last_acked_seq    BLOB NOT NULL CHECK (length(last_acked_seq) = 8),
  peer_last_acked   BLOB NOT NULL CHECK (length(peer_last_acked) = 8),
  last_received_seq BLOB NOT NULL CHECK (length(last_received_seq) = 8),
  updated_at_ns     INTEGER NOT NULL CHECK (updated_at_ns >= 0),
  UNIQUE (channel, session_id),
  CHECK (peer_last_acked <= last_sent_seq),
  CHECK (last_acked_seq <= last_received_seq)
) STRICT;

CREATE TABLE IF NOT EXISTS ipc_outbox (
  channel       TEXT NOT NULL
                  CHECK (channel IN ('EXECUTION', 'EXECUTION_LIVE', 'TELEMETRY')),
  session_id    TEXT NOT NULL CHECK (length(trim(session_id)) > 0),
  seq           BLOB NOT NULL CHECK (length(seq) = 8 AND seq > X'0000000000000000'),
  frame         BLOB NOT NULL,
  created_at_ns INTEGER NOT NULL CHECK (created_at_ns >= 0),
  acked_at_ns   INTEGER CHECK (acked_at_ns >= 0),
  PRIMARY KEY (channel, session_id, seq),
  FOREIGN KEY (channel, session_id) REFERENCES ipc_session_state (channel, session_id)
) STRICT;

CREATE INDEX IF NOT EXISTS ix_ipc_outbox_unacked
  ON ipc_outbox (channel, session_id, seq) WHERE acked_at_ns IS NULL;
-- Shared durable semantic envelope. In runtime.sqlite these are requests and
-- execd receipts; only execution.sqlite is broker truth. Every producer uses
-- its existing fenced WriterConnection and commits the IPC outbox with effects.
CREATE TABLE IF NOT EXISTS execution_intents (
  intent_id TEXT NOT NULL PRIMARY KEY,
  account_id TEXT NOT NULL,
  instrument_id TEXT NOT NULL,
  request_json TEXT NOT NULL CHECK(json_valid(request_json)),
  record_json TEXT NOT NULL CHECK(json_valid(record_json)),
  allocator_json TEXT CHECK(allocator_json IS NULL OR json_valid(allocator_json)),
  updated_at_ns INTEGER NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS execution_events (
  causal_seq INTEGER PRIMARY KEY AUTOINCREMENT,
  event_id TEXT NOT NULL UNIQUE,
  intent_id TEXT NOT NULL REFERENCES execution_intents(intent_id),
  event_json TEXT NOT NULL CHECK(json_valid(event_json)),
  occurred_at_ns INTEGER NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS ix_execution_events_intent
  ON execution_events(intent_id, causal_seq);
CREATE TRIGGER IF NOT EXISTS execution_events_no_update BEFORE UPDATE ON execution_events
  BEGIN SELECT RAISE(ABORT, 'execution_events is immutable'); END;
CREATE TRIGGER IF NOT EXISTS execution_events_no_delete BEFORE DELETE ON execution_events
  BEGIN SELECT RAISE(ABORT, 'execution_events is immutable'); END;

-- A fresh MATCHED observation alone is insufficient: unresolved order findings
-- and unapplied durable execution handoffs must also be clear at admission.
CREATE TABLE IF NOT EXISTS execution_truth (
  account_id TEXT NOT NULL,
  instrument_id TEXT NOT NULL,
  observation_id TEXT NOT NULL,
  state TEXT NOT NULL CHECK(state IN ('MATCHED','DIVERGED_UNKNOWN','RECOVERING')),
  observed_at_ns INTEGER NOT NULL,
  valid_until_ns INTEGER NOT NULL CHECK(valid_until_ns >= observed_at_ns),
  evidence_json TEXT NOT NULL CHECK(json_valid(evidence_json)),
  PRIMARY KEY(account_id, instrument_id)
) STRICT;
-- Runtime-only capital accounting. Opening is explicit, never inferred from a
-- broker balance difference. Revisions fence competing admission decisions.
--
-- Two fee columns, because a fee is charged against cash exactly once and then
-- becomes history (IMP-40 §8):
--
--   open_fee_basis_raw = the entry fee still attached to inventory that is
--     still open. It left cash and has not been released into realized P&L
--     yet, so it is the only fee term the conservation identity may carry.
--   accrued_fee_raw    = every fee ever attributed to this account's lots,
--     entry and exit. Reporting evidence. `LotLedger::reduce_lot` already
--     subtracts the released entry fee and the exit fee when it computes
--     realized P&L, so charging this total against cash again would deduct
--     every settled fee twice.
--
-- The invariant between them is structural: an exit releases basis and adds to
-- the total, so the basis can never exceed the total.
CREATE TABLE IF NOT EXISTS execution_accounts (
  account_id TEXT NOT NULL PRIMARY KEY,
  market TEXT NOT NULL CHECK(market IN ('KR','US')),
  currency TEXT NOT NULL CHECK(currency IN ('KRW','USD')),
  scale INTEGER NOT NULL CHECK(scale BETWEEN 0 AND 18),
  opening_raw INTEGER NOT NULL CHECK(opening_raw >= 0),
  cash_raw INTEGER NOT NULL,
  reserved_raw INTEGER NOT NULL CHECK(reserved_raw >= 0),
  deployed_raw INTEGER NOT NULL CHECK(deployed_raw >= 0),
  open_fee_basis_raw INTEGER NOT NULL CHECK(open_fee_basis_raw >= 0),
  accrued_fee_raw INTEGER NOT NULL CHECK(accrued_fee_raw >= 0),
  realized_pnl_raw INTEGER NOT NULL,
  revision INTEGER NOT NULL CHECK(revision >= 0),
  CHECK(open_fee_basis_raw <= accrued_fee_raw),
  CHECK(opening_raw = cash_raw + reserved_raw + deployed_raw + open_fee_basis_raw
                      - realized_pnl_raw)
) STRICT;

CREATE TABLE IF NOT EXISTS execution_reservations (
  intent_id TEXT NOT NULL PRIMARY KEY REFERENCES execution_intents(intent_id),
  reservation_json TEXT NOT NULL CHECK(json_valid(reservation_json)),
  fee_reserved_raw INTEGER NOT NULL CHECK(fee_reserved_raw >= 0)
) STRICT;

-- Each row contains the validated allocator checkpoint that produced the lot
-- mutation. Rebuilding LotLedger consumes these rows in causal order once.
CREATE TABLE IF NOT EXISTS execution_lot_events (
  causal_seq INTEGER PRIMARY KEY AUTOINCREMENT,
  account_id TEXT NOT NULL,
  instrument_id TEXT NOT NULL,
  fill_id TEXT NOT NULL,
  allocator_json TEXT NOT NULL CHECK(json_valid(allocator_json)),
  price_raw INTEGER NOT NULL,
  price_scale INTEGER NOT NULL,
  UNIQUE(account_id, fill_id)
) STRICT;
CREATE INDEX IF NOT EXISTS ix_execution_lot_events_book
  ON execution_lot_events(account_id, instrument_id, causal_seq);
-- Account controls and command receipts are committed with kill_switch by the
-- runtime writer. Missing or contradictory pairs are unreadable, never OFF.
CREATE TABLE IF NOT EXISTS human_account_control (
  account_id TEXT PRIMARY KEY,
  revision INTEGER NOT NULL CHECK(revision >= 0),
  paused INTEGER NOT NULL CHECK(paused IN (0,1)),
  reconcile_requested INTEGER NOT NULL CHECK(reconcile_requested IN (0,1)),
  last_command_id TEXT NOT NULL,
  updated_at_ns INTEGER NOT NULL CHECK(updated_at_ns > 0)
) STRICT;
CREATE TABLE IF NOT EXISTS human_runtime_receipts (
  command_id TEXT PRIMARY KEY,
  account_id TEXT NOT NULL,
  request_json TEXT NOT NULL,
  receipt_json TEXT NOT NULL
) STRICT;
CREATE TRIGGER IF NOT EXISTS human_receipt_no_update BEFORE UPDATE ON human_runtime_receipts
  BEGIN SELECT RAISE(ABORT, 'human_runtime_receipts is immutable'); END;
CREATE TRIGGER IF NOT EXISTS human_receipt_no_delete BEFORE DELETE ON human_runtime_receipts
  BEGIN SELECT RAISE(ABORT, 'human_runtime_receipts is immutable'); END;
-- Controlled handoff is an intent, never evidence of a broker fill.
CREATE TABLE IF NOT EXISTS human_execution_handoffs (
  command_id TEXT PRIMARY KEY REFERENCES human_runtime_receipts(command_id),
  account_id TEXT NOT NULL,
  handoff_json TEXT NOT NULL,
  enqueued INTEGER NOT NULL DEFAULT 0 CHECK(enqueued IN (0,1))
) STRICT;
CREATE TRIGGER IF NOT EXISTS human_handoff_identity BEFORE UPDATE ON human_execution_handoffs
  WHEN NEW.command_id IS NOT OLD.command_id OR NEW.account_id IS NOT OLD.account_id
    OR NEW.handoff_json IS NOT OLD.handoff_json OR NEW.enqueued < OLD.enqueued
  BEGIN SELECT RAISE(ABORT, 'human_execution_handoffs is immutable'); END;
CREATE TRIGGER IF NOT EXISTS human_handoff_no_delete BEFORE DELETE ON human_execution_handoffs
  BEGIN SELECT RAISE(ABORT, 'human_execution_handoffs is immutable'); END;
-- How a handoff stopped being a live claim on a lot — or, for a person's order
-- (generation 26, `plan/impl/STAGE-BOUNDARIES.md` §9-3), how the runner acted on it.
--
-- `human_execution_handoffs` is append-only history and says only whether the
-- row reached the transport. Without a separate terminal fact, "this position
-- already has a handoff" is true forever and the first protective command a lot
-- ever receives is the last one it can receive. That is the opposite of the
-- protection invariant, so the terminal fact is durable, keyed by the command
-- that created the handoff, and append-only in its own right.
--
-- `resolution` is the fact that ended the claim, never a status the operator
-- set:
--   FILL      an execution fill reduced the named lot to (at or below) the
--             quantity the command asked to be left standing;
--   RECONCILE a matched broker observation confirmed that same reduction;
--   EXPIRY    the command's own `expires_at_ns` passed, so the handoff can no
--             longer be acted on by anyone;
--   ISSUED    (generation 26) the runner issued the order a person's command
--             asked for — an entry, an add, a cancel, a correction's
--             replacement — in the same transaction as the order's
--             reservation (`commit_tick`); what the order then does is its
--             own record's;
--   REFUSED   (generation 26) the runner refused to act on a person's command
--             before any order of it went out, or a correction could not be
--             carried through (its cancel refused, its replacement not issued).
--   APPLIED   (generation 26) the runner applied a person's command that sends
--             no order — a stop raise (STOP_RAISE, lead 6e 10-15) — in the
--             tick's commit, with the lot's new state.
-- A cancel is deliberately absent: a protective attempt that is cancelled with
-- the lot still held has not protected anything, so it keeps its claim until it
-- expires. It becomes a resolution the day a protect handoff produces a real
-- exit order (physical submission is locked).
--
-- `cause` names the fact: the fill id, the observation id, the command id
-- whose TTL elapsed, the intent issued, or what refused.
--
-- `code` (generation 26) is the registered code of the case: required for
-- ISSUED, REFUSED and APPLIED, and it may name the case of another resolution (a
-- correction whose order filled before its replacement: FILL +
-- MODIFY_FILLED_NO_REPLACE). No row written before generation 26 has one.
CREATE TABLE IF NOT EXISTS human_handoff_resolutions (
  command_id TEXT PRIMARY KEY REFERENCES human_execution_handoffs(command_id),
  account_id TEXT NOT NULL,
  position_id TEXT NOT NULL,
  resolution TEXT NOT NULL
    CHECK(resolution IN ('FILL','RECONCILE','EXPIRY','ISSUED','REFUSED','APPLIED')),
  cause TEXT NOT NULL,
  resolved_at_ns INTEGER NOT NULL CHECK(resolved_at_ns > 0),
  code TEXT CHECK(code IS NULL OR length(trim(code)) > 0),
  CHECK(resolution NOT IN ('ISSUED','REFUSED','APPLIED') OR code IS NOT NULL)
) STRICT;
CREATE INDEX IF NOT EXISTS ix_human_handoff_resolutions_account
  ON human_handoff_resolutions(account_id, position_id);
CREATE TRIGGER IF NOT EXISTS human_handoff_resolution_no_update
  BEFORE UPDATE ON human_handoff_resolutions
  BEGIN SELECT RAISE(ABORT, 'human_handoff_resolutions is immutable'); END;
CREATE TRIGGER IF NOT EXISTS human_handoff_resolution_no_delete
  BEFORE DELETE ON human_handoff_resolutions
  BEGIN SELECT RAISE(ABORT, 'human_handoff_resolutions is immutable'); END;

-- A person's order handoff the runner holds back, its TTL permitting, for a brake
-- that clears by itself (generation 26, `plan/impl/STAGE-BOUNDARIES.md` §9-3, lead
-- 6e 10-15): the clock blocking new risk, the account's new risk not ready (its
-- broker cash or tradable list; never LIVE_OFF, which needs a person and is refused
-- at once), its link taking no frame. A current statement, not history: written by
-- the tick that holds the handoff back (`since_ns` its first, `updated_at_ns` its
-- latest change), deleted by the tick that resolves it. `code` and `cause` are the
-- refusal it would be were its TTL to run out still waiting — the resolution that
-- tick then writes (REFUSED, never EXPIRY); the desk's receipt reads
-- "대기: <cause's head>".
CREATE TABLE IF NOT EXISTS human_handoff_waits (
  command_id TEXT PRIMARY KEY REFERENCES human_execution_handoffs(command_id),
  account_id TEXT NOT NULL,
  code TEXT NOT NULL CHECK(length(trim(code)) > 0),
  cause TEXT NOT NULL CHECK(length(trim(cause)) > 0),
  since_ns INTEGER NOT NULL CHECK(since_ns > 0),
  updated_at_ns INTEGER NOT NULL CHECK(updated_at_ns > 0)
) STRICT;
-- data/state/runtime.sqlite (observability)  --  single writer = stock-runtime
-- plan/OPS.md OPS-15 (runtime SLA instrumentation) / OPS-17 ("observability
-- retention/alert routing", durable-before-notify) / IN-0038 (severity,
-- fingerprint dedup, cooldown, count) / IMP-90 §11~§13 (soak metric, memory
-- slope, five-day incident rule).
--
-- Applied as part of RUNTIME_DDL (generation 6), and only there. The runtime writer
-- owns runtime.sqlite (ARCHITECTURE.md §2-b: mutable operational state is
-- SQLite WAL single-writer), so telemetry commits inside the same transaction
-- boundary as the rest of the runtime's durable state and no second writer is
-- opened for it.
--
-- Two tables, two different retention rules, and the difference is the point:
--
--   * soak_samples is a measurement series. It is append-only (UPDATE is
--     refused by a trigger) and it is prunable: a sample older than the
--     retention horizon has no consumer, and an unbounded series on the
--     trading host is itself a resource regression. DELETE is therefore
--     allowed, exclusively through the retention path.
--   * alerts is an operator ledger. It has no delete and no storm growth:
--     one row per root-cause fingerprint, `count` accumulating
--     (stock_runtime::alert::AlertLedger), so a thousand identical events are
--     one row with count = 1000 rather than a thousand rows or one row that
--     replaced the last. A failed delivery attempt cannot remove a row,
--     because nothing here can.

-- One IMP-90 §11 measurement row, exactly as the collector produced it.
--
-- sample_json is the whole stock_runtime::soak::SoakSample. The columns beside
-- it are not a second copy of the truth: they are the keys the retention job
-- and the SLA reducer select on, and each is CHECKed against the field it
-- mirrors so a row that disagrees with its own JSON cannot be written.
--
-- (run_id, sequence) is the primary key because that pair is what makes a
-- window contiguous: SoakSample::sequence starts at zero and SoakReport::reduce
-- refuses a gap, so a duplicate insert is a conflict here rather than a
-- silently doubled sample.
CREATE TABLE IF NOT EXISTS soak_samples (
  run_id       TEXT    NOT NULL,
  sequence     INTEGER NOT NULL CHECK (sequence >= 0),
  -- Retention selects on wall time, because a human retention horizon is a
  -- wall-clock statement. Durations and slopes use monotonic_ns only.
  wall_time_ns INTEGER NOT NULL CHECK (wall_time_ns >= 0),
  monotonic_ns INTEGER NOT NULL CHECK (monotonic_ns >= 0),
  -- 'RECORDED_HOST' or 'OFFLINE_FIXTURE'. A fixture row cannot be read back as
  -- a host measurement, even in the same file.
  origin       TEXT    NOT NULL CHECK (origin IN ('RecordedHost', 'OfflineFixture')),
  -- Release the collector measured. A window that spans two releases is not a
  -- window; the reducer refuses it and this column is how a query sees it.
  release_identity TEXT NOT NULL,
  boot_id      TEXT    NOT NULL,
  sample_json  TEXT    NOT NULL,
  PRIMARY KEY (run_id, sequence)
) STRICT;
CREATE INDEX IF NOT EXISTS ix_soak_samples_wall ON soak_samples (wall_time_ns);
CREATE TRIGGER IF NOT EXISTS soak_samples_no_update BEFORE UPDATE ON soak_samples
  BEGIN SELECT RAISE(ABORT, 'soak_samples is immutable'); END;

-- One durable alert row per root-cause fingerprint (IMP-60 §12's nine axes,
-- IN-0038). Written before any sink is attempted; a sink is not in this file.
CREATE TABLE IF NOT EXISTS alerts (
  alert_id       TEXT    NOT NULL PRIMARY KEY,
  fingerprint    TEXT    NOT NULL UNIQUE,
  severity       TEXT    NOT NULL CHECK (severity IN ('INFO', 'WARN', 'CRITICAL', 'PAGING')),
  incident_id    TEXT,
  first_seen_ns  INTEGER NOT NULL CHECK (first_seen_ns >= 0),
  last_seen_ns   INTEGER NOT NULL CHECK (last_seen_ns >= 0),
  count          INTEGER NOT NULL CHECK (count >= 1),
  state          TEXT    NOT NULL CHECK (state IN ('OPEN', 'ACKED', 'MUTED', 'RESOLVED')),
  evidence_json  TEXT    NOT NULL,
  CHECK (last_seen_ns >= first_seen_ns)
) STRICT;
-- The four invariants AlertRecord holds in memory, held again on disk: the row
-- keeps its identity, first_seen_ns never moves, last_seen_ns never goes
-- backwards and count only rises. Severity escalation is checked in the kernel,
-- which has the ordering; SQLite only has to refuse a rewrite that loses
-- history.
CREATE TRIGGER IF NOT EXISTS alerts_history_is_kept BEFORE UPDATE ON alerts
  WHEN NEW.alert_id IS NOT OLD.alert_id
    OR NEW.fingerprint IS NOT OLD.fingerprint
    OR NEW.first_seen_ns IS NOT OLD.first_seen_ns
    OR NEW.last_seen_ns < OLD.last_seen_ns
    OR NEW.count < OLD.count
  BEGIN SELECT RAISE(ABORT, 'alerts is append-only per fingerprint'); END;
CREATE TRIGGER IF NOT EXISTS alerts_no_delete BEFORE DELETE ON alerts
  BEGIN SELECT RAISE(ABORT, 'alerts is immutable'); END;
-- data/state/runtime.sqlite (research evidence)  --  single writer = stock-runtime
-- IMP-70 §1 (immutable TrialSpec registry) / §12 (ReproCapsule) / IN-0098
-- (restore reference) / GPT-AUTO-CHECK-0027 (lake pins fail-safe).
--
-- Why these rows exist at all: `stock_runtime::lake_pins::produce_lake_pins`
-- turns registered trials and their capsules into `lake_pins.v1`, and lake GC
-- refuses to collect anything without that document. Until this file existed
-- the only input was an operator-authored evidence file, so the pin authority
-- was a human's copy of a registry that lived in one process's memory. These
-- tables are that registry, durable, on the writer that already owns
-- runtime.sqlite (ARCHITECTURE.md §6: one writer per file).
--
-- Applied as part of RUNTIME_DDL (generation 8), and only there. execution.sqlite
-- and human.sqlite have no trial registry: a trial is a runtime research fact.
--
-- Conventions are registry.sql's:
--
--   * every table here is immutable. UPDATE and DELETE are refused by a trigger
--     whose message is exactly '<table> is immutable', which error.rs turns into
--     DomainError::ImmutableRecord. STRATEGY.md §11 is the reason the refusal is
--     structural rather than advisory: *불변 trial registry(append-only, 해시 키)에
--     등록되지 않은 실행은 존재하지 않는 것으로 본다*, and a registry whose rows can
--     be edited or dropped would let a search of five hundred variants report
--     itself as one — and would let a pinned lake generation become unpinned
--     after the fact, which is a deletion of data a capsule still needs.
--   * the identity is the hash the kernel derived, not a row id. Re-recording
--     the same trial is therefore a no-op rather than a second row.
--
-- The JSON columns are the authority; the columns beside them are the keys an
-- operator and the exporter select on, and each is CHECKed against the field it
-- mirrors so a row that disagrees with its own JSON cannot be written.

-- One registered `stock_runtime::trial::TrialSpec`, keyed by its
-- `TrialSpecHash` (IMP-70 §1's eighteen axes plus the IN-0087/IN-0083
-- provenance axes; rule id `trial_spec_hash.v2`).
--
-- `execution_spec_hash` is the second key of the in-memory registry: rows that
-- differ only in lineage share one execution identity, and that group count —
-- not the row count — is the `N` the overfitting gate deflates by
-- (GPT-AUTO-CHECK-0020). It is stored so that count survives a restart.
CREATE TABLE IF NOT EXISTS trial_registry (
  trial_spec_hash         TEXT    NOT NULL PRIMARY KEY
                            CHECK (length(trial_spec_hash) = 64),
  execution_spec_hash     TEXT    NOT NULL CHECK (length(execution_spec_hash) = 64),
  trial_id                TEXT    NOT NULL,
  -- The §2 holdout this trial opens, NULL when it opens none. NULL is the
  -- honest representation of "this trial touched no FINAL_UNTOUCHED window",
  -- and it is distinguishable from a holdout named ''.
  holdout_id              TEXT,
  -- IN-0087: a changed label generator or price basis is a different trial, so
  -- both are queryable without parsing every stored spec.
  label_generator_version TEXT    NOT NULL,
  label_price_basis       TEXT    NOT NULL CHECK (label_price_basis IN ('RAW', 'ADJUSTED')),
  recorded_at_ns          INTEGER NOT NULL CHECK (recorded_at_ns >= 0),
  -- The whole TrialSpec as `serde_json` wrote it. This is what the exporter
  -- hands back to the kernel, which re-validates it through the same
  -- `TrialSpecDraft` conversion a fresh spec goes through.
  spec_json               TEXT    NOT NULL CHECK (json_valid(spec_json)),
  -- One id, one specification. `produce_lake_pins` refuses a snapshot in which
  -- two hashes claim one trial id, so without this a row written today would
  -- stop every later GC instead of failing at the registration that caused it.
  UNIQUE (trial_id),
  CHECK (trial_id = json_extract(spec_json, '$.trial_id')),
  CHECK (holdout_id IS json_extract(spec_json, '$.holdout_id')),
  CHECK (label_generator_version = json_extract(spec_json, '$.label_generator_version')),
  CHECK (label_price_basis = json_extract(spec_json, '$.label_price_basis'))
) STRICT;
CREATE INDEX IF NOT EXISTS ix_trial_registry_execution
  ON trial_registry (execution_spec_hash);

CREATE TRIGGER IF NOT EXISTS trial_registry_no_update
  BEFORE UPDATE ON trial_registry
  BEGIN SELECT RAISE(ABORT, 'trial_registry is immutable'); END;
CREATE TRIGGER IF NOT EXISTS trial_registry_no_delete
  BEFORE DELETE ON trial_registry
  BEGIN SELECT RAISE(ABORT, 'trial_registry is immutable'); END;

-- The lake addresses one trial read, decomposed (`lake_generation.v1`).
--
-- The authority for the pin set is still `spec_json.data_generations`: the
-- producer parses those ids and this table may not add to them, which the
-- trigger below enforces. What the decomposition buys is a query an operator
-- and a retention job can run — "is this partition pinned, and by whom?" —
-- without a JSON parser, and a structural refusal of an id whose dataset,
-- partition and generation were never written down.
CREATE TABLE IF NOT EXISTS trial_lake_pin (
  trial_spec_hash TEXT    NOT NULL REFERENCES trial_registry (trial_spec_hash),
  -- The canonical `lake_generation.v1` id exactly as the trial recorded it.
  generation_id   TEXT    NOT NULL,
  dataset         TEXT    NOT NULL,
  partition_key   TEXT    NOT NULL,
  generation      INTEGER NOT NULL CHECK (generation > 0),
  PRIMARY KEY (trial_spec_hash, generation_id)
) STRICT;
CREATE INDEX IF NOT EXISTS ix_trial_lake_pin_partition
  ON trial_lake_pin (dataset, partition_key, generation);

-- A pin that the trial never declared would widen retention silently.
CREATE TRIGGER IF NOT EXISTS trial_lake_pin_must_be_declared
  BEFORE INSERT ON trial_lake_pin
  WHEN NOT EXISTS (
    SELECT 1 FROM trial_registry AS t, json_each(t.spec_json, '$.data_generations') AS g
     WHERE t.trial_spec_hash = NEW.trial_spec_hash AND g.value = NEW.generation_id)
  BEGIN
    SELECT RAISE(ABORT, 'trial_lake_pin must name a generation the trial declared');
  END;
CREATE TRIGGER IF NOT EXISTS trial_lake_pin_no_update
  BEFORE UPDATE ON trial_lake_pin
  BEGIN SELECT RAISE(ABORT, 'trial_lake_pin is immutable'); END;
CREATE TRIGGER IF NOT EXISTS trial_lake_pin_no_delete
  BEFORE DELETE ON trial_lake_pin
  BEGIN SELECT RAISE(ABORT, 'trial_lake_pin is immutable'); END;

-- One `stock_runtime::replay::ReproCapsule` (IMP-70 §12): everything a fresh
-- temp workspace needs to re-run one trial.
--
-- The key is (trial_spec_hash, replay_mode) because §9 engraves the mode in
-- both the result and the manifest: the same trial replayed ideal-PIT and
-- shadow produces two capsules, and they are not interchangeable. The foreign
-- key is what makes "foreign or stale capsule trial hash" — the producer's own
-- refusal — impossible to write down in the first place.
CREATE TABLE IF NOT EXISTS repro_capsules (
  trial_spec_hash          TEXT    NOT NULL REFERENCES trial_registry (trial_spec_hash),
  replay_mode              TEXT    NOT NULL CHECK (replay_mode IN (
                             'IDEAL_PIT_REPLAY', 'DELIVERY_REPLAY', 'SHADOW_REPLAY')),
  release_bundle_id        TEXT    NOT NULL,
  -- IN-0098: a run that reached a live provider is not reproducible, and that
  -- fact is a column rather than a footnote so a promotion query can refuse it.
  input_snapshot           TEXT    NOT NULL CHECK (input_snapshot IN ('FIXED', 'LIVE_PROVIDER')),
  -- The tape seal: the two hashes §12 requires a fresh restore to reproduce.
  decision_tape_hash       TEXT    NOT NULL CHECK (length(decision_tape_hash) = 64),
  terminal_accounting_hash TEXT    NOT NULL CHECK (length(terminal_accounting_hash) = 64),
  recorded_at_ns           INTEGER NOT NULL CHECK (recorded_at_ns >= 0),
  capsule_json             TEXT    NOT NULL CHECK (json_valid(capsule_json)),
  PRIMARY KEY (trial_spec_hash, replay_mode),
  CHECK (trial_spec_hash = json_extract(capsule_json, '$.trial_spec_hash')),
  CHECK (replay_mode = json_extract(capsule_json, '$.replay_mode')),
  CHECK (release_bundle_id = json_extract(capsule_json, '$.release_bundle_id')),
  CHECK (input_snapshot = json_extract(capsule_json, '$.input_snapshot')),
  CHECK (decision_tape_hash = json_extract(capsule_json, '$.decision_tape_hash')),
  CHECK (terminal_accounting_hash = json_extract(capsule_json, '$.terminal_accounting_hash'))
) STRICT;

-- A capsule may not read a generation its trial never declared. The other
-- direction — the trial declaring a generation the capsule did not read — is
-- the producer's refusal (`produce_lake_pins`), because only it sees both
-- complete reference sets at once; storing a subset here would still pin
-- everything the trial declared, so retention stays conservative either way.
CREATE TRIGGER IF NOT EXISTS repro_capsules_read_declared_generations
  BEFORE INSERT ON repro_capsules
  WHEN EXISTS (
    SELECT 1 FROM json_each(NEW.capsule_json, '$.dataset_generation_ids') AS c
     WHERE c.value NOT IN (
       SELECT g.value FROM trial_registry AS t,
              json_each(t.spec_json, '$.data_generations') AS g
        WHERE t.trial_spec_hash = NEW.trial_spec_hash))
  BEGIN
    SELECT RAISE(ABORT, 'repro_capsules must not read a generation the trial never declared');
  END;
CREATE TRIGGER IF NOT EXISTS repro_capsules_no_update
  BEFORE UPDATE ON repro_capsules
  BEGIN SELECT RAISE(ABORT, 'repro_capsules is immutable'); END;
CREATE TRIGGER IF NOT EXISTS repro_capsules_no_delete
  BEFORE DELETE ON repro_capsules
  BEGIN SELECT RAISE(ABORT, 'repro_capsules is immutable'); END;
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

-- The history no column mirrors — all four clocks of the discovery, and the
-- observation instant, the readiness instant and the scenario once set — is
-- kept by `candidate_record_document_history_is_kept`, since generation 25 in
-- `candidate_scenario_history.sql` (a set scenario may change to its next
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
-- Bounded acknowledged-frame retention: range seek in the exact deletion order.
-- Unacknowledged evidence remains in its own partial index and is never pruned.
CREATE INDEX IF NOT EXISTS ix_ipc_outbox_retention
  ON ipc_outbox (acked_at_ns, channel, session_id, seq)
  WHERE acked_at_ns IS NOT NULL;
-- Incremental common-truth projection. The journal remains the delivery
-- authority; this header/changed rows commit in the same runner transaction.
CREATE TABLE IF NOT EXISTS truth_checkpoint_header (
  id INTEGER PRIMARY KEY CHECK(id = 1),
  tick_seq INTEGER NOT NULL CHECK(tick_seq > 0),
  journal_seq INTEGER NOT NULL REFERENCES runner_journal(journal_seq),
  epoch_tick_seq INTEGER NOT NULL CHECK(epoch_tick_seq > 0 AND epoch_tick_seq <= tick_seq),
  semantic_config_hash TEXT NOT NULL CHECK(length(semantic_config_hash) = 64),
  captured_at_ns INTEGER NOT NULL CHECK(captured_at_ns >= 0),
  delivery_watermark INTEGER NOT NULL CHECK(delivery_watermark > 0),
  lane_count INTEGER NOT NULL CHECK(lane_count >= 0),
  header_json TEXT NOT NULL CHECK(json_valid(header_json)),
  header_digest TEXT NOT NULL CHECK(length(header_digest) = 64)
) STRICT;
CREATE TABLE IF NOT EXISTS truth_checkpoint_lane (
  route TEXT NOT NULL CHECK(length(route) > 0),
  instrument_id TEXT NOT NULL CHECK(length(instrument_id) BETWEEN 1 AND 256),
  semantic_config_hash TEXT NOT NULL CHECK(length(semantic_config_hash) = 64),
  tick_seq INTEGER NOT NULL CHECK(tick_seq > 0),
  captured_at_ns INTEGER NOT NULL CHECK(captured_at_ns >= 0),
  checkpoint_json TEXT NOT NULL CHECK(json_valid(checkpoint_json)),
  checkpoint_digest TEXT NOT NULL CHECK(length(checkpoint_digest) = 64),
  PRIMARY KEY(route, instrument_id)
) STRICT;
-- Bounded retention of broker-truth restatement receipts, shared by both
-- execution peers (runtime generation 13, execution generation 7).
--
-- Every `Wire::ExecutionTruth` frame leaves one `idempotency_keys` row in the
-- file that sent it and one in the file that received it, and before this
-- generation nothing ever removed them: 2,764,671 rows in each file on the
-- 2026-10-01 copy (99.9 % of them restatements of an unchanged answer). The
-- owner of the rows (`stock-host` `service::durable`, scope
-- `stock-host.reconcile.v1`) deletes those older than the acknowledged-outbox
-- retention in short chunks; this range index is what lets each chunk seek to
-- the oldest rows instead of scanning the table. No other receipt class is
-- covered: intents, execution events, cancels, reconcile requests and human
-- handoffs keep their receipts for the life of the file.
CREATE INDEX IF NOT EXISTS ix_idempotency_truth_retention
  ON idempotency_keys (created_at_ns)
  WHERE outcome = 'EXECUTION_TRUTH' AND scope = 'stock-host.reconcile.v1';
-- data/state/runtime.sqlite (entry-policy counterfactual arms)  --  single writer = stock-runtime
-- STRATEGY.md §15 U5 ("스타터 1/3 vs 전량 대기 — 놓친 기회 vs 스타터 손실"),
-- plan/MEA.md MEA-16 U5, plan/UI.md §18 `entry_arms`. Generation 14.
--
-- What these rows are: an observation ledger. For one candidate the Shadow
-- runner discovered, three ways of entering it are followed on completed
-- daily bars under one fill rule, one §7-1 management lattice and one fee
-- schedule (`stock-host/src/composition/counterfactual.rs`,
-- generator `entry_arms_d1.v1`):
--
--   IMMEDIATE     1R at the first session open after the candidate and its
--                 plan's stop were known (hypothetical);
--   ACTIVE_RULE   the runner's own entry fills for the candidate, under the
--                 package version that took them (1.0.0 one tranche, 1.1.0
--                 starter + ladder) — or NOT_ENTERED when it took none;
--   STARTER_ONLY  the starter third alone: the runner's starter fills when it
--                 took one, otherwise a third of IMMEDIATE.
--
-- Nothing on the decision side reads this table. The runner writes a row once
-- the arm is decided (CLOSED, NOT_ENTERED, CENSORED) and never again: an arm
-- still running is recomputed from the bars on each pass and not written.
-- Like no_trade_outcome, a row is immutable — UPDATE and DELETE are refused.
--
-- The JSON column is the authority; the columns beside it are the keys a
-- reader selects on, each CHECKed against the field it mirrors with `IS`
-- (lifecycle.sql's convention).
--
-- Applied as part of RUNTIME_DDL, and only there.
CREATE TABLE IF NOT EXISTS counterfactual_arm (
  candidate_id      TEXT    NOT NULL,
  arm               TEXT    NOT NULL CHECK (arm IN ('IMMEDIATE', 'ACTIVE_RULE', 'STARTER_ONLY')),
  market            TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  strategy_id       TEXT    NOT NULL,
  status            TEXT    NOT NULL CHECK (status IN ('CLOSED', 'NOT_ENTERED', 'CENSORED')),
  -- The candidate's discovery instant: the decision every arm is measured from.
  decided_at_ns     INTEGER NOT NULL CHECK (decided_at_ns >= 0),
  -- The availability of the last bar the arm read: strictly after the decision.
  observed_at_ns    INTEGER NOT NULL CHECK (observed_at_ns > decided_at_ns),
  labeled_at_ns     INTEGER NOT NULL CHECK (labeled_at_ns >= observed_at_ns),
  generator_version TEXT    NOT NULL,
  arm_json          TEXT    NOT NULL CHECK (json_valid(arm_json)),
  PRIMARY KEY (candidate_id, arm),
  CHECK (candidate_id IS json_extract(arm_json, '$.candidate_id')),
  CHECK (arm IS json_extract(arm_json, '$.arm')),
  CHECK (market IS json_extract(arm_json, '$.market')),
  CHECK (strategy_id IS json_extract(arm_json, '$.strategy_id')),
  CHECK (status IS json_extract(arm_json, '$.status')),
  CHECK (decided_at_ns IS json_extract(arm_json, '$.decided_at_ns')),
  CHECK (observed_at_ns IS json_extract(arm_json, '$.observed_at_ns')),
  CHECK (labeled_at_ns IS json_extract(arm_json, '$.labeled_at_ns')),
  CHECK (generator_version IS json_extract(arm_json, '$.rule'))
) STRICT;
CREATE INDEX IF NOT EXISTS ix_counterfactual_arm_market
  ON counterfactual_arm (market, decided_at_ns);
CREATE TRIGGER IF NOT EXISTS counterfactual_arm_no_update
  BEFORE UPDATE ON counterfactual_arm
  BEGIN SELECT RAISE(ABORT, 'counterfactual_arm is immutable'); END;
CREATE TRIGGER IF NOT EXISTS counterfactual_arm_no_delete
  BEFORE DELETE ON counterfactual_arm
  BEGIN SELECT RAISE(ABORT, 'counterfactual_arm is immutable'); END;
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
-- data/state/runtime.sqlite (candidate supersession)  --  single writer = stock-runtime
-- plan/S8.md §C ("상태 있는 모듈은 어떤 시점에 교체 가능한가": an open candidate
-- is closed by an explicit event, never silently re-pinned) · owner decision
-- 2026-10-05 (S04_SWING_BREAKOUT 1.3.0 before the first start). Generation 17,
-- added in place before any live file reached 17.
--
-- What these rows are: the link from a candidate an operator closed SUPERSEDED
-- to the version that supersedes it (`stockctl packages supersede`,
-- stock_host::packages::supersede). The close itself is the candidate's own
-- row: candidate_record moves to CLOSED with terminal_reason SUPERSEDED and
-- ended_at_ns = the command's instant, through the lifecycle kernel's
-- transition (CandidateRegistry::close) and the durable tick's optimistic
-- UPDATE. The record has no field for the successor, and the kernel's wire is
-- not widened for one: this row carries it — the registered package of the
-- new version — and who decided it, as deployment_set records who activated a
-- revision. Nothing is carried over: the new version discovers its own
-- candidates.
--
-- A SUPERSEDED close without a row here is the runner's own: a newer detection
-- of the same version replacing an open candidate (stock-host
-- composition/discovery.rs, DETECTION_SUPERSEDED).
--
-- A row names a candidate already closed SUPERSEDED at the row's instant, of
-- the strategy and version the row says, and a registered package of that
-- strategy at another version. UPDATE and DELETE are refused.
--
-- Applied as part of RUNTIME_DDL, and only there.
CREATE TABLE IF NOT EXISTS candidate_supersession (
  candidate_id  TEXT    NOT NULL PRIMARY KEY REFERENCES candidate_record (candidate_id),
  strategy_id   TEXT    NOT NULL,
  from_version  TEXT    NOT NULL,
  to_version    TEXT    NOT NULL CHECK (to_version <> from_version),
  to_package_id TEXT    NOT NULL REFERENCES package_record (package_id),
  -- The command's instant: the candidate's ended_at_ns.
  decided_at_ns INTEGER NOT NULL CHECK (decided_at_ns >= 0),
  actor         TEXT    NOT NULL CHECK (trim(actor, char(9, 10, 11, 12, 13, 32)) <> ''),
  reason        TEXT    NOT NULL CHECK (trim(reason, char(9, 10, 11, 12, 13, 32)) <> '')
) STRICT;
CREATE INDEX IF NOT EXISTS ix_candidate_supersession_strategy
  ON candidate_supersession (strategy_id, from_version, decided_at_ns);
CREATE TRIGGER IF NOT EXISTS candidate_supersession_names_a_superseded_candidate
  BEFORE INSERT ON candidate_supersession
  WHEN NOT EXISTS (SELECT 1 FROM candidate_record WHERE candidate_id = NEW.candidate_id
                     AND strategy_id = NEW.strategy_id
                     AND strategy_version = NEW.from_version
                     AND state = 'CLOSED' AND terminal_reason = 'SUPERSEDED'
                     AND ended_at_ns = NEW.decided_at_ns)
  BEGIN
    SELECT RAISE(ABORT, 'candidate_supersession must name a candidate of its strategy and version closed SUPERSEDED at its instant');
  END;
CREATE TRIGGER IF NOT EXISTS candidate_supersession_names_the_successor_package
  BEFORE INSERT ON candidate_supersession
  WHEN NOT EXISTS (SELECT 1 FROM package_record WHERE package_id = NEW.to_package_id
                     AND strategy_id = NEW.strategy_id AND version = NEW.to_version)
  BEGIN
    SELECT RAISE(ABORT, 'candidate_supersession must name a registered package of its strategy at its version');
  END;
CREATE TRIGGER IF NOT EXISTS candidate_supersession_no_update
  BEFORE UPDATE ON candidate_supersession
  BEGIN SELECT RAISE(ABORT, 'candidate_supersession is immutable'); END;
CREATE TRIGGER IF NOT EXISTS candidate_supersession_no_delete
  BEFORE DELETE ON candidate_supersession
  BEGIN SELECT RAISE(ABORT, 'candidate_supersession is immutable'); END;
-- Runtime generation 18: the research attempts (IMP-70 §1, plan/MEA.md MEA-15 §1).
--
-- A research run registers its TrialSpec in trial_registry BEFORE it starts
-- (append-only, keyed by the spec hash) and then records an attempt here: one
-- RUNNING row committed before the run, and at most one terminal row after it.
-- A crash leaves the RUNNING row and the trial's input pins — the start and
-- what it read survive; a failed, cancelled or empty run is a terminal row, not
-- an absence. Running the same spec again is a new attempt of the same trial
-- (same trial_spec_hash, so distinct_trials does not grow), never a new trial.
--
-- A SUCCEEDED attempt names the capsule it produced by (trial_spec_hash,
-- replay_mode) and that capsule must already be recorded.

CREATE TABLE IF NOT EXISTS research_attempt (
  attempt_id      TEXT    NOT NULL CHECK (length(attempt_id) BETWEEN 1 AND 128),
  -- 0 = the RUNNING start, 1 = the terminal outcome.
  seq             INTEGER NOT NULL CHECK (seq IN (0, 1)),
  trial_spec_hash TEXT    NOT NULL
                  REFERENCES trial_registry(trial_spec_hash),
  status          TEXT    NOT NULL CHECK (status IN (
                    'RUNNING', 'SUCCEEDED', 'FAILED', 'CANCELLED', 'INSUFFICIENT_DATA')),
  -- Why a run did not succeed (and, for INSUFFICIENT_DATA, which input fell short).
  reason          TEXT    CHECK (reason IS NULL OR length(reason) BETWEEN 1 AND 4000),
  -- The capsule a SUCCEEDED attempt produced: repro_capsules(trial_spec_hash, replay_mode).
  replay_mode     TEXT    CHECK (replay_mode IS NULL OR replay_mode IN (
                    'IDEAL_PIT_REPLAY', 'DELIVERY_REPLAY', 'SHADOW_REPLAY')),
  at_ns           INTEGER NOT NULL CHECK (at_ns >= 0),
  PRIMARY KEY (attempt_id, seq),
  CHECK ((seq = 0) = (status = 'RUNNING')),
  CHECK ((status = 'SUCCEEDED') = (replay_mode IS NOT NULL)),
  CHECK (status IN ('RUNNING', 'SUCCEEDED') OR reason IS NOT NULL)
) STRICT;

CREATE INDEX IF NOT EXISTS research_attempt_by_trial
  ON research_attempt(trial_spec_hash, attempt_id);

-- The outcome follows its own start: same attempt, same trial, not before it.
CREATE TRIGGER IF NOT EXISTS research_attempt_outcome_follows_start
  BEFORE INSERT ON research_attempt
  WHEN NEW.seq = 1 AND NOT EXISTS (
    SELECT 1 FROM research_attempt AS s
     WHERE s.attempt_id = NEW.attempt_id AND s.seq = 0
       AND s.trial_spec_hash = NEW.trial_spec_hash AND s.at_ns <= NEW.at_ns)
  BEGIN
    SELECT RAISE(ABORT, 'research_attempt outcome needs its own earlier RUNNING start');
  END;
-- A success points at a capsule that exists.
CREATE TRIGGER IF NOT EXISTS research_attempt_success_has_capsule
  BEFORE INSERT ON research_attempt
  WHEN NEW.status = 'SUCCEEDED' AND NOT EXISTS (
    SELECT 1 FROM repro_capsules AS c
     WHERE c.trial_spec_hash = NEW.trial_spec_hash AND c.replay_mode = NEW.replay_mode)
  BEGIN
    SELECT RAISE(ABORT, 'research_attempt SUCCEEDED names a capsule that is not recorded');
  END;
CREATE TRIGGER IF NOT EXISTS research_attempt_no_update
  BEFORE UPDATE ON research_attempt
  BEGIN SELECT RAISE(ABORT, 'research_attempt is immutable'); END;
CREATE TRIGGER IF NOT EXISTS research_attempt_no_delete
  BEFORE DELETE ON research_attempt
  BEGIN SELECT RAISE(ABORT, 'research_attempt is immutable'); END;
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
-- Runtime generation 21: capital actions applied to the execution lot book
-- (plan/LIVE.md LIVE-12, owner 2026-10-11 — a split, reverse split, bonus issue
-- or capital reduction by consolidation while a lot is held).
--
-- One row per (account, instrument, ledger action, revision) the runtime applied
-- to its lots: the share factor qty_num/qty_den (new shares per old share, prices
-- by the reciprocal), the first session on the new basis, and after_causal_seq —
-- the last execution_lot_events row the lots had absorbed when the action was
-- applied, so a rebuild replays fills and actions in the order they happened.
-- Fills stay in execution_lot_events as the broker stated them, in the shares of
-- their own day; nothing there is rewritten. A later revision of the same action
-- is a new row (the lot book re-bases again from the quantities before the
-- action). Append-only.

CREATE TABLE IF NOT EXISTS execution_lot_actions (
  action_seq        INTEGER PRIMARY KEY AUTOINCREMENT,
  account_id        TEXT    NOT NULL CHECK (length(account_id) BETWEEN 1 AND 128),
  instrument_id     TEXT    NOT NULL CHECK (length(instrument_id) BETWEEN 1 AND 64),
  action_id         TEXT    NOT NULL CHECK (length(action_id) BETWEEN 1 AND 256),
  revision          INTEGER NOT NULL CHECK (revision >= 0),
  -- The first session on the new basis, market-local.
  ex_date           TEXT    NOT NULL CHECK (ex_date GLOB
                              '[0-9][0-9][0-9][0-9]-[0-1][0-9]-[0-3][0-9]'),
  qty_num           INTEGER NOT NULL CHECK (qty_num BETWEEN 1 AND 1000000000),
  qty_den           INTEGER NOT NULL CHECK (qty_den BETWEEN 1 AND 1000000000),
  after_causal_seq  INTEGER NOT NULL CHECK (after_causal_seq >= 0),
  applied_at_ns     INTEGER NOT NULL CHECK (applied_at_ns >= 0),
  UNIQUE (account_id, instrument_id, action_id, revision)
) STRICT;
CREATE INDEX IF NOT EXISTS ix_execution_lot_actions_book
  ON execution_lot_actions(account_id, instrument_id, action_seq);

CREATE TRIGGER IF NOT EXISTS execution_lot_actions_no_update
  BEFORE UPDATE ON execution_lot_actions
  BEGIN SELECT RAISE(ABORT, 'execution_lot_actions is append-only'); END;
CREATE TRIGGER IF NOT EXISTS execution_lot_actions_no_delete
  BEFORE DELETE ON execution_lot_actions
  BEGIN SELECT RAISE(ABORT, 'execution_lot_actions is append-only'); END;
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
-- Scoped kill switches (runtime.sqlite generation 24, lead 46 2026-10-13): the
-- account kill's contract on one strategy or one instrument of an account - new
-- risk of that scope refused, its resting buys withdrawn, exits never held;
-- engaged and released only by the operator's human command, each one moving the
-- account's control revision (`human_account_control`) in the same transaction,
-- so a release is checked against the revision the operator read. A row is the
-- scope's latest state; a released scope keeps its row (engaged = 0).
CREATE TABLE IF NOT EXISTS kill_scopes (
  account_id TEXT NOT NULL CHECK(length(account_id) BETWEEN 1 AND 128),
  scope_kind TEXT NOT NULL CHECK(scope_kind IN ('STRATEGY','INSTRUMENT')),
  scope_id TEXT NOT NULL CHECK(length(scope_id) BETWEEN 1 AND 256),
  engaged INTEGER NOT NULL CHECK(engaged IN (0,1)),
  reason TEXT NOT NULL CHECK(length(reason) BETWEEN 1 AND 512),
  engaged_at_unix_s INTEGER NOT NULL CHECK(engaged_at_unix_s >= 0),
  actor TEXT NOT NULL CHECK(length(actor) BETWEEN 1 AND 256),
  updated_at_ns INTEGER NOT NULL CHECK(updated_at_ns > 0),
  PRIMARY KEY (account_id, scope_kind, scope_id)
) STRICT;
-- runtime.sqlite generation 25 (c2, lead 46 2026-10-13): a SCENARIO_READY candidate's scenario
-- is revised before any entry (TRADING-PIPELINE §7-3: PB-BRK → PB-BRK-PB once the breakout is
-- confirmed, the support revisions SCENARIO_NEXT_SUPPORT / SCENARIO_BREAKOUT_TO_SUPPORT) —
-- `CandidateRegistry::revise_scenario`, the next revision of the same scenario. Generation 9's
-- `candidate_record_document_history_is_kept` refused every change of `$.scenario` once set, so
-- the durable tick could not write a revision. From here a change of `$.scenario` is admitted
-- only as that revision — the same `scenario_id`, the revision one more — and every other
-- rewrite stays refused; the revision it replaces is kept, append-only, in
-- `candidate_scenario_history` (the history is still kept, now beside the record).

-- Each scenario revision a later one replaced, as the record held it: keyed by the candidate and
-- the replaced revision; `replaced_by_row_version` the candidate row's version that replaced it.
CREATE TABLE IF NOT EXISTS candidate_scenario_history (
  candidate_id            TEXT    NOT NULL,
  revision                INTEGER NOT NULL CHECK (revision >= 1),
  scenario_json           TEXT    NOT NULL CHECK (json_valid(scenario_json)),
  replaced_by_row_version INTEGER NOT NULL CHECK (replaced_by_row_version >= 1),
  PRIMARY KEY (candidate_id, revision),
  CHECK (revision IS json_extract(scenario_json, '$.revision'))
);

CREATE TRIGGER IF NOT EXISTS candidate_scenario_history_no_update
  BEFORE UPDATE ON candidate_scenario_history
  BEGIN SELECT RAISE(ABORT, 'candidate_scenario_history is immutable'); END;

CREATE TRIGGER IF NOT EXISTS candidate_scenario_history_no_delete
  BEFORE DELETE ON candidate_scenario_history
  BEGIN SELECT RAISE(ABORT, 'candidate_scenario_history is immutable'); END;

-- The history no column of `candidate_record` mirrors is kept: all four clocks of the
-- discovery, and the observation instant, the readiness instant and the scenario from the write
-- that set them on. CandidateRegistry sets each once (discover, the move to OBSERVING,
-- attach_scenario), so a later write that changes or clears one is a rewrite — save, since
-- generation 25, the scenario's next revision of the same scenario. A document that is not JSON
-- is the json_valid CHECK's refusal, not a parse error here. (Generations 9–24 had this rule in
-- `lifecycle.sql` without the revision; the 24 → 25 step drops it first.)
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
                 IS NOT json_extract(OLD.record_json, '$.scenario')
             AND NOT (json_extract(NEW.record_json, '$.scenario.scenario_id')
                        IS json_extract(OLD.record_json, '$.scenario.scenario_id')
                      AND json_extract(NEW.record_json, '$.scenario.revision')
                        IS json_extract(OLD.record_json, '$.scenario.revision') + 1))
       ELSE 0 END
  BEGIN SELECT RAISE(ABORT, 'candidate_record is immutable'); END;

-- The revision a revision replaced is kept.
CREATE TRIGGER IF NOT EXISTS candidate_record_scenario_history_is_appended
  AFTER UPDATE ON candidate_record
  WHEN json_extract(OLD.record_json, '$.scenario') IS NOT NULL
   AND json_extract(NEW.record_json, '$.scenario')
       IS NOT json_extract(OLD.record_json, '$.scenario')
  BEGIN
    INSERT INTO candidate_scenario_history
      (candidate_id, revision, scenario_json, replaced_by_row_version)
    VALUES (
      OLD.candidate_id,
      json_extract(OLD.record_json, '$.scenario.revision'),
      json_extract(OLD.record_json, '$.scenario'),
      NEW.row_version
    );
  END;
-- Runtime generation 26: the judgment layer's display (judgment-layer design §14-2 G13, lead
-- 10-14; joined to the 25 -> 26 step beside the handoff resolutions and waits). One row per
-- (entity, machine): the machine's state now with its typed arguments, the memory it keeps,
-- its last chosen row and what each other row of the state waits for, under the table it was
-- judged by. A current statement, not history: the tick that changes an entity replaces all of
-- its rows in the tick's own transaction (`commit_tick`), and the tick that makes it terminal
-- deletes them — the history is the tape and the no-trade / hold records. The desk reads it
-- and never writes it; no decision reads it.
--
-- A held lot (`LOT`, `entity_id` = its position id) has a row per machine it keeps: `pm`,
-- `exit`, `extended`, the zone's `zone.resist` / `zone.support` / `zone.add` / `zone.tp`,
-- `invalid`, `ladder` (one row for the lot, each rung's state in `state_args_json`, design
-- appendix D) and `ladder.rearm` where the lot has them — and `gate.freeze`: the §7-1c warn
-- filing that freezes the lot's new legs (`Frozen`, the filing in `state_args_json`) or none
-- (`Clear`). `state_args_json` and `memory_json` are objects and `waiting_json` an array, each
-- written with its keys sorted, so the same state is the same bytes.
CREATE TABLE IF NOT EXISTS judge_view (
  entity_kind     TEXT    NOT NULL CHECK (entity_kind IN ('LOT', 'CANDIDATE', 'ENTRY_REQUEST')),
  entity_id       TEXT    NOT NULL CHECK (length(entity_id) BETWEEN 1 AND 512),
  account_id      TEXT    NOT NULL CHECK (length(account_id) BETWEEN 1 AND 128),
  instrument_id   TEXT    NOT NULL CHECK (length(instrument_id) BETWEEN 1 AND 128),
  machine         TEXT    NOT NULL CHECK (length(machine) BETWEEN 1 AND 64
                                          AND machine NOT GLOB '*[^a-z0-9_.]*'),
  state           TEXT    NOT NULL CHECK (length(state) BETWEEN 1 AND 64),
  state_args_json TEXT    NOT NULL CHECK (json_valid(state_args_json)
                                          AND json_type(state_args_json) = 'object'),
  memory_json     TEXT    NOT NULL CHECK (json_valid(memory_json)
                                          AND json_type(memory_json) = 'object'),
  -- The last row chosen other than the default row; all five NULL until there is one.
  last_row        TEXT    CHECK (last_row IS NULL OR length(last_row) BETWEEN 1 AND 128),
  -- The reason registry's key (owner machine, code).
  last_owner      TEXT    CHECK (last_owner IS NULL OR (length(last_owner) BETWEEN 1 AND 64
                                          AND last_owner NOT GLOB '*[^a-z0-9_.]*')),
  last_code       TEXT    CHECK (last_code IS NULL OR (length(last_code) BETWEEN 1 AND 128
                                          AND last_code NOT GLOB '*[^A-Za-z0-9_:<>]*')),
  last_truth_json TEXT    CHECK (last_truth_json IS NULL OR (json_valid(last_truth_json)
                                          AND json_type(last_truth_json) = 'object')),
  last_at_ns      INTEGER CHECK (last_at_ns IS NULL OR last_at_ns >= 0),
  -- [{row, owner, code, blocking: [{atom, truth: 'T'|'F'|'U', causes?}]}], one entry a branch of
  -- the row's condition (code null for a row without one).
  waiting_json    TEXT    NOT NULL CHECK (json_valid(waiting_json)
                                          AND json_type(waiting_json) = 'array'),
  table_hash      TEXT    NOT NULL CHECK (length(table_hash) = 64
                                          AND table_hash NOT GLOB '*[^0-9a-f]*'),
  decided_at_ns   INTEGER NOT NULL CHECK (decided_at_ns >= 0),
  PRIMARY KEY (entity_kind, entity_id, machine),
  CHECK ((last_row IS NULL) = (last_owner IS NULL)
     AND (last_row IS NULL) = (last_code IS NULL)
     AND (last_row IS NULL) = (last_truth_json IS NULL)
     AND (last_row IS NULL) = (last_at_ns IS NULL))
) STRICT;
CREATE INDEX IF NOT EXISTS ix_judge_view_account
  ON judge_view (account_id, instrument_id);
-- The desk reads the rows of the instruments it shows, whatever the account (84, G13).
CREATE INDEX IF NOT EXISTS ix_judge_view_instrument
  ON judge_view (instrument_id);
-- data/state/runtime.sqlite (runner display facts)  --  single writer = stock-runtime
-- Generation 28 (plan/impl/FLOW-1018.md §1-3, T1.3b, lead 10-18): the runner's watch and
-- candidate lists — display facts derived mechanically from the scan's candidate registry and the
-- entry machine, never a new judgement — each row with its scores
-- (`stock_strategy::runner_facts::RunnerCandidateListDoc`, `runner_candidate_lists.v1`), and the
-- append-only record of every move on and off them (`runner_candidate_list_event.v1`). Published
-- beside the decisions and never read back by them, as runner_facts.sql's; the desk shows them
-- under its own interest list (C10: a desk-owned ledger, not this file).
--
-- The lists hold one snapshot at a time, as runner_structure_confluence: a publication replaces
-- the whole set in one transaction (DELETE then INSERT), so a candidate that left both lists
-- disappears rather than aging in place; UPDATE is refused. One row per candidate (two packages
-- may watch one instrument; the desk groups them).
--
-- What the runner writes (stock-host `composition/candidate_lists.rs`): a candidate
-- SCENARIO_READY whose entry is WATCH is on the watch list, and so is one whose entry the entry
-- machine left ARMED from an earlier session (it disarms only on a later scan; the candidate list
-- is the session's); one whose entry is TRIGGERED or ORDER_PENDING, or ARMED in the session now in
-- progress, is on the candidate list. Every row is scored on what is known without a trigger
-- (`PREVIEW`), its `first_filter` UNJUDGED with why (the §1-1 screen is not produced yet, T1.1)
-- and its arm distance blank with why (the entry kernel states none yet). What the table admits
-- beyond that is not written yet: a candidate row scored on its trigger's card (`TRIGGER` — no
-- trigger card is kept for a row to state), `first_filter` PASS (a FAIL never lists), and a
-- candidate listed before the open because its last close is in its arm band (that needs the
-- entry kernel's distance to the arm line).
--
-- The events are the lists' own record (FLOW §1-3 "전이 기록"): a table, not the decision tape — a
-- display transition no decision reads gets no tape step (lead 10-18). Append-only: UPDATE and
-- DELETE are refused. Each event names its move (`from_list` → `to_list`, `NONE` = on neither
-- list) and why (`reason`: the entry state reached, `ENTRY_WATCH`, `SESSION_PASSED`, the
-- candidate's terminal reason, `LOT_OPENED`, `NOT_SCENARIO_READY`, `NO_ENTRY`, `CANDIDATE_GONE`).
--
-- The JSON columns are the authority; the columns beside them are the keys a reader selects on,
-- each CHECKed against the field it mirrors with `IS`.
--
-- Applied as part of RUNTIME_DDL, and by the 27 -> 28 step (additive, empty).
CREATE TABLE IF NOT EXISTS runner_candidate_lists (
  candidate_id     TEXT    NOT NULL PRIMARY KEY CHECK (length(candidate_id) > 0),
  instrument_id    TEXT    NOT NULL CHECK (length(instrument_id) > 0),
  market           TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  list             TEXT    NOT NULL CHECK (list IN ('WATCH', 'CANDIDATE')),
  entry_state      TEXT    NOT NULL CHECK (entry_state IN ('WATCH', 'ARMED', 'TRIGGERED', 'ORDER_PENDING')),
  score_basis      TEXT    NOT NULL CHECK (score_basis IN ('PREVIEW', 'TRIGGER')),
  first_filter     TEXT    NOT NULL CHECK (first_filter IN ('PASS', 'UNJUDGED')),
  since_ns         INTEGER NOT NULL CHECK (since_ns >= 0),
  published_at_ns  INTEGER NOT NULL CHECK (published_at_ns >= since_ns),
  list_json        TEXT    NOT NULL CHECK (json_valid(list_json)),
  CHECK (list = 'CANDIDATE' OR (entry_state IN ('WATCH', 'ARMED') AND score_basis = 'PREVIEW')),
  CHECK ('runner_candidate_lists.v1' IS json_extract(list_json, '$.schema')),
  CHECK (candidate_id IS json_extract(list_json, '$.candidate_id')),
  CHECK (instrument_id IS json_extract(list_json, '$.instrument_id')),
  CHECK (market IS json_extract(list_json, '$.market')),
  CHECK (list IS json_extract(list_json, '$.list')),
  CHECK (entry_state IS json_extract(list_json, '$.entry_state')),
  CHECK (score_basis IS json_extract(list_json, '$.score_basis')),
  CHECK (first_filter IS json_extract(list_json, '$.first_filter')),
  CHECK (since_ns IS json_extract(list_json, '$.since_ns')),
  CHECK (published_at_ns IS json_extract(list_json, '$.published_at_ns'))
) STRICT;
CREATE INDEX IF NOT EXISTS ix_runner_candidate_lists_market
  ON runner_candidate_lists (market, list);
CREATE TRIGGER IF NOT EXISTS runner_candidate_lists_no_update
  BEFORE UPDATE ON runner_candidate_lists
  BEGIN SELECT RAISE(ABORT, 'runner_candidate_lists is replaced, never updated'); END;

CREATE TABLE IF NOT EXISTS runner_candidate_list_events (
  candidate_id     TEXT    NOT NULL CHECK (length(candidate_id) > 0),
  at_ns            INTEGER NOT NULL CHECK (at_ns >= 0),
  kind             TEXT    NOT NULL CHECK (kind IN ('WATCH_ADDED', 'PROMOTED', 'DEMOTED', 'DROPPED')),
  instrument_id    TEXT    NOT NULL CHECK (length(instrument_id) > 0),
  market           TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  from_list        TEXT    NOT NULL CHECK (from_list IN ('NONE', 'WATCH', 'CANDIDATE')),
  to_list          TEXT    NOT NULL CHECK (to_list IN ('NONE', 'WATCH', 'CANDIDATE')),
  reason           TEXT    NOT NULL CHECK (length(reason) > 0),
  event_json       TEXT    NOT NULL CHECK (json_valid(event_json)),
  PRIMARY KEY (candidate_id, at_ns, kind),
  CHECK (
       (kind = 'WATCH_ADDED' AND from_list = 'NONE' AND to_list = 'WATCH')
    OR (kind = 'PROMOTED' AND from_list IN ('NONE', 'WATCH') AND to_list = 'CANDIDATE')
    OR (kind = 'DEMOTED' AND from_list = 'CANDIDATE' AND to_list = 'WATCH')
    OR (kind = 'DROPPED' AND from_list IN ('WATCH', 'CANDIDATE') AND to_list = 'NONE')
  ),
  CHECK ('runner_candidate_list_event.v1' IS json_extract(event_json, '$.schema')),
  CHECK (candidate_id IS json_extract(event_json, '$.candidate_id')),
  CHECK (at_ns IS json_extract(event_json, '$.at_ns')),
  CHECK (kind IS json_extract(event_json, '$.kind')),
  CHECK (instrument_id IS json_extract(event_json, '$.instrument_id')),
  CHECK (market IS json_extract(event_json, '$.market')),
  CHECK (from_list IS json_extract(event_json, '$.from_list')),
  CHECK (to_list IS json_extract(event_json, '$.to_list')),
  CHECK (reason IS json_extract(event_json, '$.reason'))
) STRICT;
CREATE INDEX IF NOT EXISTS ix_runner_candidate_list_events_market
  ON runner_candidate_list_events (market, at_ns);
CREATE TRIGGER IF NOT EXISTS runner_candidate_list_events_no_update
  BEFORE UPDATE ON runner_candidate_list_events
  BEGIN SELECT RAISE(ABORT, 'runner_candidate_list_events is append-only'); END;
CREATE TRIGGER IF NOT EXISTS runner_candidate_list_events_no_delete
  BEFORE DELETE ON runner_candidate_list_events
  BEGIN SELECT RAISE(ABORT, 'runner_candidate_list_events is append-only'); END;
