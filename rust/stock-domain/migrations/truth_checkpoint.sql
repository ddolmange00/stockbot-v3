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
