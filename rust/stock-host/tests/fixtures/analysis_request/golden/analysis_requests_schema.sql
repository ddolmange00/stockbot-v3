CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS requests (
  request_id TEXT PRIMARY KEY,
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  symbol TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('QUEUED', 'RUNNING', 'DONE', 'FAILED', 'EXPIRED')),
  requested_at_us INTEGER NOT NULL,
  started_at_us INTEGER,
  completed_at_us INTEGER,
  detail TEXT,
  analysis_id TEXT
) STRICT;
CREATE INDEX IF NOT EXISTS requests_by_instrument ON requests (market, symbol, requested_at_us);
CREATE INDEX IF NOT EXISTS requests_waiting ON requests (requested_at_us) WHERE state = 'QUEUED';
CREATE UNIQUE INDEX IF NOT EXISTS requests_one_active ON requests (market, symbol) WHERE state IN ('QUEUED', 'RUNNING');
CREATE TABLE IF NOT EXISTS worker (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  checked_at_us INTEGER NOT NULL,
  pid INTEGER NOT NULL,
  watch_until_us INTEGER,
  current_request_id TEXT,
  current_started_at_us INTEGER
) STRICT;
INSERT OR IGNORE INTO meta (key, value) VALUES ('schema', 'analysis_requests.v1');
