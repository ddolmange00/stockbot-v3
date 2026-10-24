-- What the order path would send (and, under PAPER or a live mode, did send)
-- for one intent.
--
-- PAPER (user_version 7 -> 8) sends its payload to a broker's simulated venue,
-- with no real money. The live modes (user_version 8 -> 9, plan/impl/
-- STAGE-BOUNDARIES.md 9-4) send it to a live venue (TOSS), real money, only
-- under the account's ON approval; `mode` holds the ExecutionMode code, as every
-- other row does: 'LIMITED_LIVE' or 'PRODUCTION_LIVE'. These three are the only
-- modes that may record a real submit; every other mode keeps the count pinned
-- at zero exactly as generations 4-8 did, so widening them cannot loosen the
-- REPLAY / SHADOW / LIVE_DRY_RUN guarantee. The masked request is kept for a
-- live submit exactly as for a paper one: the evidence of what left.
CREATE TABLE IF NOT EXISTS execution_would_submits (
  intent_id TEXT NOT NULL PRIMARY KEY REFERENCES execution_intents(intent_id),
  payload_json TEXT NOT NULL CHECK(json_valid(payload_json)),
  payload_hash TEXT NOT NULL,
  mode TEXT NOT NULL CHECK(mode IN ('REPLAY','SHADOW','LIVE_DRY_RUN','PAPER',
                                    'LIMITED_LIVE','PRODUCTION_LIVE')),
  created_at_ns INTEGER NOT NULL,
  real_submit_count INTEGER NOT NULL
    CHECK(real_submit_count >= 0
          AND (mode IN ('PAPER','LIMITED_LIVE','PRODUCTION_LIVE') OR real_submit_count = 0))
) STRICT;

-- One broker submit attempt per intent (user_version 8: the paper venue;
-- user_version 9: the live venue TOSS beside it).
--
-- The row is written PENDING in its own committed transaction *before* the
-- request leaves the process, and resolved afterwards. A restart that finds a
-- PENDING row does not know whether the broker took the order, so it must not
-- send it again: the row becomes UNKNOWN and the order goes to reconciliation
-- (STRATEGY.md 14 "UNKNOWN 에서 재발사 금지"). intent_id is the primary key, so a
-- second attempt for the same intent cannot even be recorded.
--
-- venue is pinned to the venues the build knows. TOSS joined in its own schema
-- generation (9) with its own approval contract: a live order reaches this
-- ledger only through preflight check 5 under the account's ON evidence
-- (STAGE-BOUNDARIES 9-2), and through a live execd instance that holds no
-- paper key (9-5). Any other venue is refused here.
--
-- No account number is stored. account_id is the internal account label the
-- runtime uses (never the broker CANO, never the Toss accountSeq), the request
-- body is kept only as its sha256 (payload_hash), and msg is the broker's
-- response message, masked, which does not echo the account.
CREATE TABLE IF NOT EXISTS execution_broker_submits (
  intent_id       TEXT    NOT NULL PRIMARY KEY REFERENCES execution_intents (intent_id),
  account_id      TEXT    NOT NULL CHECK (length(account_id) > 0),
  venue           TEXT    NOT NULL CHECK (venue IN ('KIS_PAPER', 'TOSS')),
  payload_hash    TEXT    NOT NULL CHECK (length(payload_hash) = 64),
  attempt_at_ns   INTEGER NOT NULL CHECK (attempt_at_ns >= 0),
  outcome         TEXT    NOT NULL
                    CHECK (outcome IN ('PENDING', 'ACCEPTED', 'REJECTED', 'UNKNOWN')),
  -- The broker's order number: required on ACCEPTED, absent while PENDING and
  -- on REJECTED. An UNKNOWN may hold one if the response was cut off after it.
  broker_order_id TEXT,
  msg_cd          TEXT,
  -- The broker's message, bounded, with every run of eight or more digits
  -- masked before it is written (an account number never lands here).
  msg             TEXT,
  resolved_at_ns  INTEGER,
  -- The branch the broker forwarded the order to (KIS KRX_FWDG_ORD_ORGNO),
  -- which a revise/cancel must name. Written with the answer that names the
  -- order, so a restarted execd can still cancel it; NULL when the answer did
  -- not state it (a later notice or daily-order row may, in memory only — an
  -- answered attempt is final). TOSS has no branch: always NULL there.
  broker_org_no   TEXT CHECK (broker_org_no IS NULL OR length(broker_org_no) > 0),
  -- PENDING is the one unresolved outcome, and the only one without a time.
  CHECK ((outcome = 'PENDING') = (resolved_at_ns IS NULL)),
  CHECK (resolved_at_ns IS NULL OR resolved_at_ns >= attempt_at_ns),
  CHECK (outcome <> 'ACCEPTED'
         OR (broker_order_id IS NOT NULL AND length(broker_order_id) > 0)),
  CHECK (outcome NOT IN ('PENDING', 'REJECTED') OR broker_order_id IS NULL),
  CHECK (outcome NOT IN ('PENDING', 'REJECTED') OR broker_org_no IS NULL),
  CHECK (outcome <> 'PENDING' OR (msg_cd IS NULL AND msg IS NULL))
) STRICT;
CREATE INDEX IF NOT EXISTS ix_execution_broker_submits_open
  ON execution_broker_submits (account_id) WHERE outcome IN ('PENDING', 'UNKNOWN');
-- The attempt itself never changes: what was sent, where, for which account
-- and when is the evidence a restart reconciles against.
CREATE TRIGGER IF NOT EXISTS execution_broker_submits_attempt_immutable
  BEFORE UPDATE OF intent_id, account_id, venue, payload_hash, attempt_at_ns
  ON execution_broker_submits
  BEGIN SELECT RAISE(ABORT, 'execution_broker_submits attempt is immutable'); END;
-- PENDING -> ACCEPTED | REJECTED | UNKNOWN, and UNKNOWN -> ACCEPTED | REJECTED
-- once reconciliation learns the answer. Nothing returns to PENDING, an
-- answered attempt is final, and an UNKNOWN keeps the time it became unknown.
CREATE TRIGGER IF NOT EXISTS execution_broker_submits_outcome_forward
  BEFORE UPDATE ON execution_broker_submits
  WHEN OLD.outcome IN ('ACCEPTED', 'REJECTED')
    OR NEW.outcome = 'PENDING'
    OR (OLD.outcome = 'UNKNOWN' AND NEW.outcome = 'UNKNOWN')
  BEGIN SELECT RAISE(ABORT, 'execution_broker_submits outcome only moves forward'); END;
CREATE TRIGGER IF NOT EXISTS execution_broker_submits_no_delete
  BEFORE DELETE ON execution_broker_submits
  BEGIN SELECT RAISE(ABORT, 'execution_broker_submits is append-only'); END;

-- The Toss live venue's broker-side backup stops (generation 9, safety audit
-- CRIT-1): one conditional SINGLE MARKET SELL per (account, symbol), each state
-- written before the write it precedes, so a restart or a key change never
-- leaves an orphan or creates a duplicate. A row present is a conditional that
-- stands or may stand: WATCHING (its id), PENDING_CREATE / PENDING_MODIFY /
-- PENDING_CANCEL (a write in flight), UNKNOWN (an answer lost - only Toss's
-- OPEN conditional list decides). A confirmed cancel, or a list proving
-- nothing stands, deletes the row; a rollback is refused while any row is here.
CREATE TABLE IF NOT EXISTS toss_backup_stops (
  account_id      TEXT    NOT NULL CHECK (length(account_id) > 0),
  symbol          TEXT    NOT NULL CHECK (length(symbol) > 0),
  instrument_id   TEXT    NOT NULL CHECK (length(instrument_id) > 0),
  state           TEXT    NOT NULL CHECK (state IN ('PENDING_CREATE', 'WATCHING',
                    'PENDING_MODIFY', 'PENDING_CANCEL', 'UNKNOWN')),
  conditional_id  TEXT    CHECK (conditional_id IS NULL OR length(conditional_id) > 0),
  client_order_id TEXT    NOT NULL CHECK (length(client_order_id) = 36),
  qty_raw         INTEGER NOT NULL CHECK (qty_raw > 0),
  qty_scale       INTEGER NOT NULL CHECK (qty_scale BETWEEN 0 AND 18),
  trigger_raw     INTEGER NOT NULL CHECK (trigger_raw > 0),
  trigger_scale   INTEGER NOT NULL CHECK (trigger_scale BETWEEN 0 AND 18),
  expire_date     TEXT    NOT NULL CHECK (length(expire_date) = 10),
  sent_at_ns      INTEGER NOT NULL CHECK (sent_at_ns >= 0),
  updated_at_ns   INTEGER NOT NULL CHECK (updated_at_ns >= 0),
  PRIMARY KEY (account_id, symbol),
  CHECK (state NOT IN ('WATCHING', 'PENDING_MODIFY', 'PENDING_CANCEL')
         OR conditional_id IS NOT NULL),
  CHECK (state <> 'PENDING_CREATE' OR conditional_id IS NULL)
) STRICT;
