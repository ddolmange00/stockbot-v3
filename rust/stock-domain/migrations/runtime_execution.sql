-- Runtime-only capital accounting. Opening is explicit, never inferred from a
-- broker balance difference. Revisions fence competing admission decisions.
CREATE TABLE IF NOT EXISTS execution_accounts (
  account_id TEXT NOT NULL PRIMARY KEY,
  market TEXT NOT NULL CHECK(market IN ('KR','US')),
  currency TEXT NOT NULL CHECK(currency IN ('KRW','USD')),
  scale INTEGER NOT NULL CHECK(scale BETWEEN 0 AND 18),
  opening_raw INTEGER NOT NULL CHECK(opening_raw >= 0),
  cash_raw INTEGER NOT NULL,
  reserved_raw INTEGER NOT NULL CHECK(reserved_raw >= 0),
  deployed_raw INTEGER NOT NULL CHECK(deployed_raw >= 0),
  fees_raw INTEGER NOT NULL CHECK(fees_raw >= 0),
  realized_pnl_raw INTEGER NOT NULL,
  revision INTEGER NOT NULL CHECK(revision >= 0),
  CHECK(opening_raw = cash_raw + reserved_raw + deployed_raw + fees_raw - realized_pnl_raw)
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
