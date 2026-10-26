-- runtime.sqlite generation 29 -> 30 (정민님 2026-10-27): execution_restatements admits
-- FILL_PRICE, a fill's price set to the one the broker's own record states. SQLite cannot widen
-- a CHECK in place, so the table is rebuilt the way 28 -> 29 rebuilt the accounts: the old one
-- renamed out of the way, the new one created under its own name with the text
-- migrations/runtime_execution.sql has, byte for byte, every row carried verbatim (its
-- restatement_seq included), the old one dropped with its index and the index created again.
ALTER TABLE execution_restatements RENAME TO execution_restatements_29;
CREATE TABLE IF NOT EXISTS execution_restatements (
  restatement_seq INTEGER PRIMARY KEY AUTOINCREMENT,
  account_id TEXT NOT NULL,
  kind TEXT NOT NULL CHECK(kind IN ('LOT_BOOK','LOT_FEE','CASH','LOT_ADOPTED','FILL_PRICE')),
  instrument_id TEXT,
  lot_id TEXT,
  fill_id TEXT,
  qty_before INTEGER,
  qty_after INTEGER,
  before_raw INTEGER NOT NULL,
  after_raw INTEGER NOT NULL,
  scale INTEGER NOT NULL CHECK(scale BETWEEN 0 AND 18),
  after_causal_seq INTEGER NOT NULL CHECK(after_causal_seq >= 0),
  observed_at_ns INTEGER NOT NULL,
  applied_at_ns INTEGER NOT NULL,
  source TEXT NOT NULL,
  CHECK(kind = 'CASH' OR (instrument_id IS NOT NULL AND lot_id IS NOT NULL)),
  CHECK(kind <> 'CASH' OR (instrument_id IS NULL AND lot_id IS NULL AND fill_id IS NULL
                           AND qty_before IS NULL AND qty_after IS NULL)),
  CHECK(kind <> 'LOT_BOOK' OR (fill_id IS NULL AND qty_before >= 0 AND qty_after >= 0
                               AND before_raw >= 0 AND after_raw >= 0)),
  CHECK(kind <> 'LOT_FEE' OR (fill_id IS NOT NULL AND qty_before IS NULL
                              AND qty_after IS NULL AND before_raw >= 0 AND after_raw >= 0)),
  CHECK(kind <> 'LOT_ADOPTED' OR (fill_id IS NULL AND qty_before = 0 AND qty_after > 0
                                  AND before_raw = 0 AND after_raw > 0)),
  CHECK(kind <> 'FILL_PRICE' OR (fill_id IS NOT NULL AND qty_before IS NULL
                                 AND qty_after IS NULL AND before_raw > 0 AND after_raw > 0))
) STRICT;
INSERT INTO execution_restatements
  (restatement_seq, account_id, kind, instrument_id, lot_id, fill_id, qty_before, qty_after,
   before_raw, after_raw, scale, after_causal_seq, observed_at_ns, applied_at_ns, source)
  SELECT restatement_seq, account_id, kind, instrument_id, lot_id, fill_id, qty_before,
         qty_after, before_raw, after_raw, scale, after_causal_seq, observed_at_ns,
         applied_at_ns, source
  FROM execution_restatements_29;
DROP TABLE execution_restatements_29;
CREATE INDEX IF NOT EXISTS ix_execution_restatements_pair
  ON execution_restatements(account_id, instrument_id, restatement_seq);
