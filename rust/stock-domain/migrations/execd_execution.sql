CREATE TABLE IF NOT EXISTS execution_would_submits (
  intent_id TEXT NOT NULL PRIMARY KEY REFERENCES execution_intents(intent_id),
  payload_json TEXT NOT NULL CHECK(json_valid(payload_json)),
  payload_hash TEXT NOT NULL,
  mode TEXT NOT NULL CHECK(mode IN ('REPLAY','SHADOW','LIVE_DRY_RUN')),
  created_at_ns INTEGER NOT NULL,
  real_submit_count INTEGER NOT NULL CHECK(real_submit_count = 0)
) STRICT;

-- The IMP-80 §9/§13 three-arm ShadowTradeResult, durable (user_version 5).
--
-- Before this table the REALISTIC arm reached the ledger only as the OrderEvent
-- fills it produced, and the IDEAL and STRESSED arms lived in the adapter's own
-- memory, so a restart destroyed the execution-quality evidence §8 calibration
-- and §9 promotion read. This table is the authority; an adapter's in-memory
-- triple is a projection of it.
--
-- Append-only, for the reason execution_events is: an arm result is a
-- measurement of one simulation of one intent against one tape. A second,
-- different answer for the same (intent_id, arm) is a different simulation, not
-- a correction of this one. A re-drive on the same evidence finds byte-identical
-- rows and keeps them; a differing one is refused by the writer.
--
-- intent_id references execution_would_submits, not execution_intents: the
-- payload row is written before simulate is ever reached, so an arm result whose
-- payload is absent did not come from this chain.
CREATE TABLE IF NOT EXISTS execution_shadow_results (
  intent_id          TEXT    NOT NULL REFERENCES execution_would_submits (intent_id),
  arm                TEXT    NOT NULL CHECK (arm IN ('IDEAL', 'REALISTIC', 'STRESSED')),
  -- The arm whose fills became OrderEvents, so a consumer reads the headline
  -- without restating which arm it is. REALISTIC by IMP-80 §9; the CHECK below
  -- is what stops this column from ever disagreeing with the arm it labels.
  headline           INTEGER NOT NULL CHECK (headline IN (0, 1)),
  decision_id        TEXT    NOT NULL CHECK (length(decision_id) > 0),
  fill_model_version TEXT    NOT NULL CHECK (length(fill_model_version) > 0),
  cost_model_version TEXT    NOT NULL CHECK (length(cost_model_version) > 0),
  -- The §13 measurements, mirrored out of result_json so SQL can refuse an
  -- impossible one and a calibration query needs no JSON parser. The writer
  -- derives both from one ShadowTradeResult, so they cannot drift apart.
  filled_qty_raw     INTEGER NOT NULL CHECK (filled_qty_raw >= 0),
  -- Both NULL exactly on a zero fill: there is no price at which nothing traded,
  -- and therefore no scale to state one at either.
  avg_fill_raw       INTEGER,
  price_scale        INTEGER CHECK (price_scale IS NULL OR price_scale BETWEEN 0 AND 18),
  fees_raw           INTEGER NOT NULL CHECK (fees_raw >= 0),
  pnl_raw            INTEGER NOT NULL,
  mfe_raw            INTEGER NOT NULL CHECK (mfe_raw >= 0),
  mae_raw            INTEGER NOT NULL CHECK (mae_raw <= 0),
  money_scale        INTEGER NOT NULL CHECK (money_scale BETWEEN 0 AND 18),
  precision_tier     TEXT    NOT NULL
                       CHECK (precision_tier IN ('QUOTE', 'TRADE_ONLY', 'BAR_ONLY')),
  result_json        TEXT    NOT NULL CHECK (json_valid(result_json)),
  -- The instant the arms were priced at: the submission instant preflight
  -- recorded, which is what the fill models were handed.
  simulated_at_ns    INTEGER NOT NULL CHECK (simulated_at_ns >= 0),
  -- sha256 over the whole MarketPath the three arms were priced on, field by
  -- field. Input determinism evidence: a stored result whose hash no longer
  -- reproduces was priced on evidence that has since changed.
  market_path_hash   TEXT    NOT NULL CHECK (length(market_path_hash) = 64),
  payload_hash       TEXT    NOT NULL CHECK (length(payload_hash) = 64),
  PRIMARY KEY (intent_id, arm),
  -- The ShadowTradeResult::new invariants, restated where SQL can refuse them.
  CHECK ((filled_qty_raw = 0) = (avg_fill_raw IS NULL)),
  CHECK ((avg_fill_raw IS NULL) = (price_scale IS NULL)),
  CHECK (avg_fill_raw IS NULL OR avg_fill_raw > 0),
  CHECK (filled_qty_raw > 0
         OR (fees_raw = 0 AND pnl_raw = 0 AND mfe_raw = 0 AND mae_raw = 0)),
  CHECK (pnl_raw + fees_raw BETWEEN mae_raw AND mfe_raw),
  CHECK ((arm = 'REALISTIC') = (headline = 1))
) STRICT;
CREATE TRIGGER IF NOT EXISTS execution_shadow_results_no_update
  BEFORE UPDATE ON execution_shadow_results
  BEGIN SELECT RAISE(ABORT, 'execution_shadow_results is append-only'); END;
CREATE TRIGGER IF NOT EXISTS execution_shadow_results_no_delete
  BEFORE DELETE ON execution_shadow_results
  BEGIN SELECT RAISE(ABORT, 'execution_shadow_results is append-only'); END;
