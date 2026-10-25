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

-- Older versions a revision keeps loaded beside a strategy's member, each `NO_NEW`
-- (FIX-1025 C6(c), owner 2026-10-25): a version that still owns open lots or
-- candidates when its strategy is re-versioned manages them on its own rules and
-- discovers nothing, while the member — the version new work uses — takes the new
-- entries. A held row names a package of the same strategy as one of the
-- revision's members, never the member's own package (`stock_domain::sqlite::
-- registry::activate_cas` refuses otherwise). Empty until the first such revision;
-- a generation-28 file gets it from the 28 -> 29 step (`migrate::RUNTIME_HELD_28_TO_29`,
-- the same text).
CREATE TABLE IF NOT EXISTS deployment_held (
  revision      INTEGER NOT NULL REFERENCES deployment_set (revision),
  strategy_id   TEXT    NOT NULL,
  package_id    TEXT    NOT NULL REFERENCES package_record (package_id),
  PRIMARY KEY (revision, package_id)
) STRICT;

CREATE TRIGGER IF NOT EXISTS deployment_held_no_update
  BEFORE UPDATE ON deployment_held
  BEGIN SELECT RAISE(ABORT, 'deployment_held is immutable'); END;
CREATE TRIGGER IF NOT EXISTS deployment_held_no_delete
  BEFORE DELETE ON deployment_held
  BEGIN SELECT RAISE(ABORT, 'deployment_held is immutable'); END;

-- The only mutable row in this file. Moving it is the activation; that single
-- UPDATE is the compare-and-swap. Its absence means nothing has ever been
-- activated, which is a distinguishable fact and not revision 0.
CREATE TABLE IF NOT EXISTS active_pointer (
  id       INTEGER NOT NULL PRIMARY KEY CHECK (id = 1),
  revision INTEGER NOT NULL REFERENCES deployment_set (revision)
) STRICT;
