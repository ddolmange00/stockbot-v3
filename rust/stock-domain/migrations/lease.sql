-- writer_lease  --  applied to every state database *before* its own DDL.
--
-- The lease is what makes "single writer" true at runtime rather than by
-- convention, so it is created and claimed first: a process that loses the race
-- must not get as far as migrating tables it does not own.
--
-- lease_token is a fencing token. It increments on every acquisition, so a
-- writer that was paused long enough to be taken over discovers it on its next
-- renew instead of writing with stale authority.
-- A fenced release sets pid = 0 (no process owner), retaining the row so the
-- next acquisition increments the token instead of reusing an old generation.
--
-- Times are unix **nanoseconds**, not seconds. The owner boundary is exact —
-- 30.000s still holds the lease and only >30.000s may be taken over — and a
-- whole-second column cannot represent 29.999 / 30.000 / 30.001 at all, so the
-- decision would be made on a rounded number (GPT-REPLY-8c-0002 Decision 3).

CREATE TABLE IF NOT EXISTS writer_lease (
  lease_id        TEXT    NOT NULL PRIMARY KEY,
  writer          TEXT    NOT NULL
                    CHECK (writer IN ('STOCK_RUNTIME', 'STOCK_EXECD', 'STOCK_SURFACE')),
  pid             INTEGER NOT NULL,
  lease_token     INTEGER NOT NULL,
  acquired_at_ns  INTEGER NOT NULL CHECK (acquired_at_ns >= 0),
  heartbeat_ns    INTEGER NOT NULL CHECK (heartbeat_ns >= 0)
) STRICT;
