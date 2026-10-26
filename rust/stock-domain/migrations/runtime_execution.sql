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
--
-- restated_raw (generation 29, FIX-1025 A9/A10, 정민님 2026-10-25 "보유·평단·현금의
-- 정답은 증권사 조회 값") = the sum of every execution_restatements row that moves the
-- identity: a lot's book set to the broker's holding row (LOT_BOOK, its cost delta) and
-- the free cash set to the broker's orderable cash (CASH, its delta). It is the one term
-- the broker's statement is written into, so neither a fill, a fee nor realized P&L is
-- rewritten to make the ledger agree with the broker.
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
  restated_raw INTEGER NOT NULL,
  CHECK(open_fee_basis_raw <= accrued_fee_raw),
  CHECK(opening_raw + restated_raw = cash_raw + reserved_raw + deployed_raw
                      + open_fee_basis_raw - realized_pnl_raw)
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

-- The broker's statements the ledger took (generation 29, FIX-1025 A4/A9/A10), append-only,
-- one row each, in the order they were applied:
--
--   LOT_BOOK  a lot's shares and cost basis set to the broker's holding row of its pair
--             (qty_before/qty_after, before_raw/after_raw = the cost basis). Its cost delta
--             is in restated_raw: a restated lot moves no cash by itself.
--   LOT_FEE   one fill's fee set to its share, by notional, of the broker's fees and tax of
--             that day (before_raw/after_raw = the fee). Not in restated_raw: the fee left the
--             broker's cash, so the ledger's cash moves with it (the identity's fee terms).
--   CASH      the account's free cash set to the broker's orderable cash less the buys sent
--             since that answer (before_raw/after_raw = the ledger's free cash). Its delta is
--             in restated_raw.
--   LOT_ADOPTED a holding the broker states that no lot of the system accounts for (the
--             owner's own shares, 정민님 2026-10-25 "직접산거도 관리에 들어가게하자") taken in
--             as a lot of its own, origin MANUAL: qty_before 0, qty_after the adopted shares,
--             before_raw 0, after_raw their cost basis from the broker. No order and no fill
--             stands behind it. Its cost is in restated_raw: the shares were never bought
--             with the ledger's cash.
--   FILL_PRICE one fill's price set to the one the broker's own record states, where the
--             ledger took a wrong one (generation 30, 정민님 2026-10-27: the 10-26 US paper
--             notice's point-less CNTG_UNPR read without its four implied places). fill_id the
--             lot event's, lot_id the lot it was applied to first, before_raw/after_raw the
--             price at scale. The lot event and execd's fill row keep what was received; every
--             rebuild of the lot book replays the fill at the latest row's after_raw. Not in
--             restated_raw: the fill's proceeds move the realized P&L, so the cash moves with it.
--
-- after_causal_seq is the last execution_lot_events row of the pair (0 for none, and for a
-- CASH row the account's last) the ledger had absorbed when the row was written: a rebuild of
-- the lot book replays it there. observed_at_ns is the broker answer's own as-of, source the
-- answer it came from.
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
CREATE INDEX IF NOT EXISTS ix_execution_restatements_pair
  ON execution_restatements(account_id, instrument_id, restatement_seq);
