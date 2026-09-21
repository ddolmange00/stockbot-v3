-- writer_lease  --  applied to every state database *before* its own DDL.
--
-- The lease is what makes "single writer" true at runtime rather than by
-- convention, so it is created and claimed first: a process that loses the race
-- must not get as far as migrating tables it does not own.
--
-- lease_token is a fencing token. It increments on every acquisition, so a
-- writer that was paused long enough to be taken over discovers it on its next
-- renew instead of writing with stale authority.

CREATE TABLE IF NOT EXISTS writer_lease (
  lease_id            TEXT    NOT NULL PRIMARY KEY,
  writer              TEXT    NOT NULL
                        CHECK (writer IN ('STOCK_RUNTIME', 'STOCK_EXECD', 'STOCK_SURFACE')),
  pid                 INTEGER NOT NULL,
  lease_token         INTEGER NOT NULL,
  acquired_at_unix_s  INTEGER NOT NULL,
  heartbeat_unix_s    INTEGER NOT NULL
) STRICT;
