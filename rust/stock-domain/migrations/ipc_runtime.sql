-- The runtime's local outgoing transport evidence (runtime.sqlite generation 27,
-- plan/impl/STAGE-BOUNDARIES.md §9-5): migrations/ipc.sql with one more channel,
-- EXECUTION_LIVE — the runtime's second execution link, to the live accounts'
-- execd. execution.sqlite keeps migrations/ipc.sql: an execd holds one link, its
-- EXECUTION channel, whichever accounts it owns.
-- All sequence values are unsigned, fixed-width big-endian BLOBs.
CREATE TABLE IF NOT EXISTS ipc_session_state (
  channel           TEXT NOT NULL PRIMARY KEY
                      CHECK (channel IN ('EXECUTION', 'EXECUTION_LIVE', 'TELEMETRY')),
  session_id        TEXT NOT NULL CHECK (length(trim(session_id)) > 0),
  last_sent_seq     BLOB NOT NULL CHECK (length(last_sent_seq) = 8),
  last_acked_seq    BLOB NOT NULL CHECK (length(last_acked_seq) = 8),
  peer_last_acked   BLOB NOT NULL CHECK (length(peer_last_acked) = 8),
  last_received_seq BLOB NOT NULL CHECK (length(last_received_seq) = 8),
  updated_at_ns     INTEGER NOT NULL CHECK (updated_at_ns >= 0),
  UNIQUE (channel, session_id),
  CHECK (peer_last_acked <= last_sent_seq),
  CHECK (last_acked_seq <= last_received_seq)
) STRICT;

CREATE TABLE IF NOT EXISTS ipc_outbox (
  channel       TEXT NOT NULL
                  CHECK (channel IN ('EXECUTION', 'EXECUTION_LIVE', 'TELEMETRY')),
  session_id    TEXT NOT NULL CHECK (length(trim(session_id)) > 0),
  seq           BLOB NOT NULL CHECK (length(seq) = 8 AND seq > X'0000000000000000'),
  frame         BLOB NOT NULL,
  created_at_ns INTEGER NOT NULL CHECK (created_at_ns >= 0),
  acked_at_ns   INTEGER CHECK (acked_at_ns >= 0),
  PRIMARY KEY (channel, session_id, seq),
  FOREIGN KEY (channel, session_id) REFERENCES ipc_session_state (channel, session_id)
) STRICT;

CREATE INDEX IF NOT EXISTS ix_ipc_outbox_unacked
  ON ipc_outbox (channel, session_id, seq) WHERE acked_at_ns IS NULL;
