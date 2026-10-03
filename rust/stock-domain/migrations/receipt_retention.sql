-- Bounded retention of broker-truth restatement receipts, shared by both
-- execution peers (runtime generation 13, execution generation 7).
--
-- Every `Wire::ExecutionTruth` frame leaves one `idempotency_keys` row in the
-- file that sent it and one in the file that received it, and before this
-- generation nothing ever removed them: 2,764,671 rows in each file on the
-- 2026-10-01 copy (99.9 % of them restatements of an unchanged answer). The
-- owner of the rows (`stock-host` `service::durable`, scope
-- `stock-host.reconcile.v1`) deletes those older than the acknowledged-outbox
-- retention in short chunks; this range index is what lets each chunk seek to
-- the oldest rows instead of scanning the table. No other receipt class is
-- covered: intents, execution events, cancels, reconcile requests and human
-- handoffs keep their receipts for the life of the file.
CREATE INDEX IF NOT EXISTS ix_idempotency_truth_retention
  ON idempotency_keys (created_at_ns)
  WHERE outcome = 'EXECUTION_TRUTH' AND scope = 'stock-host.reconcile.v1';
