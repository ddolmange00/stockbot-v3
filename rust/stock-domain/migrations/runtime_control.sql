-- Account controls and command receipts are committed with kill_switch by the
-- runtime writer. Missing or contradictory pairs are unreadable, never OFF.
CREATE TABLE IF NOT EXISTS human_account_control (
  account_id TEXT PRIMARY KEY,
  revision INTEGER NOT NULL CHECK(revision >= 0),
  paused INTEGER NOT NULL CHECK(paused IN (0,1)),
  reconcile_requested INTEGER NOT NULL CHECK(reconcile_requested IN (0,1)),
  last_command_id TEXT NOT NULL,
  updated_at_ns INTEGER NOT NULL CHECK(updated_at_ns > 0)
) STRICT;
CREATE TABLE IF NOT EXISTS human_runtime_receipts (
  command_id TEXT PRIMARY KEY,
  account_id TEXT NOT NULL,
  request_json TEXT NOT NULL,
  receipt_json TEXT NOT NULL
) STRICT;
CREATE TRIGGER IF NOT EXISTS human_receipt_no_update BEFORE UPDATE ON human_runtime_receipts
  BEGIN SELECT RAISE(ABORT, 'human_runtime_receipts is immutable'); END;
CREATE TRIGGER IF NOT EXISTS human_receipt_no_delete BEFORE DELETE ON human_runtime_receipts
  BEGIN SELECT RAISE(ABORT, 'human_runtime_receipts is immutable'); END;
-- Controlled handoff is an intent, never evidence of a broker fill.
CREATE TABLE IF NOT EXISTS human_execution_handoffs (
  command_id TEXT PRIMARY KEY REFERENCES human_runtime_receipts(command_id),
  account_id TEXT NOT NULL,
  handoff_json TEXT NOT NULL,
  enqueued INTEGER NOT NULL DEFAULT 0 CHECK(enqueued IN (0,1))
) STRICT;
CREATE TRIGGER IF NOT EXISTS human_handoff_identity BEFORE UPDATE ON human_execution_handoffs
  WHEN NEW.command_id IS NOT OLD.command_id OR NEW.account_id IS NOT OLD.account_id
    OR NEW.handoff_json IS NOT OLD.handoff_json OR NEW.enqueued < OLD.enqueued
  BEGIN SELECT RAISE(ABORT, 'human_execution_handoffs is immutable'); END;
CREATE TRIGGER IF NOT EXISTS human_handoff_no_delete BEFORE DELETE ON human_execution_handoffs
  BEGIN SELECT RAISE(ABORT, 'human_execution_handoffs is immutable'); END;
-- How a handoff stopped being a live claim on a lot — or, for a person's order
-- (generation 26, `plan/impl/STAGE-BOUNDARIES.md` §9-3), how the runner acted on it.
--
-- `human_execution_handoffs` is append-only history and says only whether the
-- row reached the transport. Without a separate terminal fact, "this position
-- already has a handoff" is true forever and the first protective command a lot
-- ever receives is the last one it can receive. That is the opposite of the
-- protection invariant, so the terminal fact is durable, keyed by the command
-- that created the handoff, and append-only in its own right.
--
-- `resolution` is the fact that ended the claim, never a status the operator
-- set:
--   FILL      an execution fill reduced the named lot to (at or below) the
--             quantity the command asked to be left standing;
--   RECONCILE a matched broker observation confirmed that same reduction;
--   EXPIRY    the command's own `expires_at_ns` passed, so the handoff can no
--             longer be acted on by anyone;
--   ISSUED    (generation 26) the runner issued the order a person's command
--             asked for — an entry, an add, a cancel, a correction's
--             replacement — in the same transaction as the order's
--             reservation (`commit_tick`); what the order then does is its
--             own record's;
--   REFUSED   (generation 26) the runner refused to act on a person's command
--             before any order of it went out, or a correction could not be
--             carried through (its cancel refused, its replacement not issued).
--   APPLIED   (generation 26) the runner applied a person's command that sends
--             no order — a stop raise (STOP_RAISE, lead 6e 10-15) — in the
--             tick's commit, with the lot's new state.
-- A cancel is deliberately absent: a protective attempt that is cancelled with
-- the lot still held has not protected anything, so it keeps its claim until it
-- expires. It becomes a resolution the day a protect handoff produces a real
-- exit order (physical submission is locked).
--
-- `cause` names the fact: the fill id, the observation id, the command id
-- whose TTL elapsed, the intent issued, or what refused.
--
-- `code` (generation 26) is the registered code of the case: required for
-- ISSUED, REFUSED and APPLIED, and it may name the case of another resolution (a
-- correction whose order filled before its replacement: FILL +
-- MODIFY_FILLED_NO_REPLACE). No row written before generation 26 has one.
CREATE TABLE IF NOT EXISTS human_handoff_resolutions (
  command_id TEXT PRIMARY KEY REFERENCES human_execution_handoffs(command_id),
  account_id TEXT NOT NULL,
  position_id TEXT NOT NULL,
  resolution TEXT NOT NULL
    CHECK(resolution IN ('FILL','RECONCILE','EXPIRY','ISSUED','REFUSED','APPLIED')),
  cause TEXT NOT NULL,
  resolved_at_ns INTEGER NOT NULL CHECK(resolved_at_ns > 0),
  code TEXT CHECK(code IS NULL OR length(trim(code)) > 0),
  CHECK(resolution NOT IN ('ISSUED','REFUSED','APPLIED') OR code IS NOT NULL)
) STRICT;
CREATE INDEX IF NOT EXISTS ix_human_handoff_resolutions_account
  ON human_handoff_resolutions(account_id, position_id);
CREATE TRIGGER IF NOT EXISTS human_handoff_resolution_no_update
  BEFORE UPDATE ON human_handoff_resolutions
  BEGIN SELECT RAISE(ABORT, 'human_handoff_resolutions is immutable'); END;
CREATE TRIGGER IF NOT EXISTS human_handoff_resolution_no_delete
  BEFORE DELETE ON human_handoff_resolutions
  BEGIN SELECT RAISE(ABORT, 'human_handoff_resolutions is immutable'); END;

-- A person's order handoff the runner holds back, its TTL permitting, for a brake
-- that clears by itself (generation 26, `plan/impl/STAGE-BOUNDARIES.md` §9-3, lead
-- 6e 10-15): the clock blocking new risk, the account's new risk not ready (its
-- broker cash or tradable list; never LIVE_OFF, which needs a person and is refused
-- at once), its link taking no frame. A current statement, not history: written by
-- the tick that holds the handoff back (`since_ns` its first, `updated_at_ns` its
-- latest change), deleted by the tick that resolves it. `code` and `cause` are the
-- refusal it would be were its TTL to run out still waiting — the resolution that
-- tick then writes (REFUSED, never EXPIRY); the desk's receipt reads
-- "대기: <cause's head>".
CREATE TABLE IF NOT EXISTS human_handoff_waits (
  command_id TEXT PRIMARY KEY REFERENCES human_execution_handoffs(command_id),
  account_id TEXT NOT NULL,
  code TEXT NOT NULL CHECK(length(trim(code)) > 0),
  cause TEXT NOT NULL CHECK(length(trim(cause)) > 0),
  since_ns INTEGER NOT NULL CHECK(since_ns > 0),
  updated_at_ns INTEGER NOT NULL CHECK(updated_at_ns > 0)
) STRICT;
