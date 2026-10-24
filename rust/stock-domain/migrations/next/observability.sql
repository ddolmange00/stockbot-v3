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
-- One table (generation 29, FIX-1025 B7: the soak_samples series is gone — the
-- SLA window is held in the runner's memory):
--
--   * alerts is an operator ledger. It has no delete and no storm growth:
--     one row per root-cause fingerprint, `count` accumulating
--     (stock_runtime::alert::AlertLedger), so a thousand identical events are
--     one row with count = 1000 rather than a thousand rows or one row that
--     replaced the last. A failed delivery attempt cannot remove a row,
--     because nothing here can.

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
