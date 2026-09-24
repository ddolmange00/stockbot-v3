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
