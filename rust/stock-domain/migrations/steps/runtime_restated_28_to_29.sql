-- runtime.sqlite generation 28 -> 29, FIX-1025 A4/A9/A10 (staged with store's B7): the
-- account identity gains the broker's restatement term and the restatements arrive, empty.
-- The old table is renamed out of the way first so the new one is created under its own name
-- with the text migrations/runtime_execution.sql has, byte for byte (a rename of the new
-- table would store a quoted name). Every row is carried verbatim with restated_raw = 0,
-- which satisfies the new identity the moment it is written: nothing was restated before.
ALTER TABLE execution_accounts RENAME TO execution_accounts_28;
CREATE TABLE execution_accounts (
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
  restated_raw INTEGER NOT NULL,
  CHECK(open_fee_basis_raw <= accrued_fee_raw),
  CHECK(opening_raw + restated_raw = cash_raw + reserved_raw + deployed_raw
                      + open_fee_basis_raw - realized_pnl_raw)
) STRICT;
INSERT INTO execution_accounts
  (account_id, market, currency, scale, opening_raw, cash_raw, reserved_raw, deployed_raw,
   open_fee_basis_raw, accrued_fee_raw, realized_pnl_raw, revision, restated_raw)
  SELECT account_id, market, currency, scale, opening_raw, cash_raw, reserved_raw,
         deployed_raw, open_fee_basis_raw, accrued_fee_raw, realized_pnl_raw, revision, 0
  FROM execution_accounts_28;
DROP TABLE execution_accounts_28;
CREATE TABLE IF NOT EXISTS execution_restatements (
  restatement_seq INTEGER PRIMARY KEY AUTOINCREMENT,
  account_id TEXT NOT NULL,
  kind TEXT NOT NULL CHECK(kind IN ('LOT_BOOK','LOT_FEE','CASH','LOT_ADOPTED')),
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
                                  AND before_raw = 0 AND after_raw > 0))
) STRICT;
CREATE INDEX IF NOT EXISTS ix_execution_restatements_pair
  ON execution_restatements(account_id, instrument_id, restatement_seq);
