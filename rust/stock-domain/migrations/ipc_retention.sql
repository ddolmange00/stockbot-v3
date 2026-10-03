-- Bounded acknowledged-frame retention: range seek in the exact deletion order.
-- Unacknowledged evidence remains in its own partial index and is never pruned.
CREATE INDEX IF NOT EXISTS ix_ipc_outbox_retention
  ON ipc_outbox (acked_at_ns, channel, session_id, seq)
  WHERE acked_at_ns IS NOT NULL;
