-- data/state/human.sqlite (user_version 4): the per-account live approval ledger
-- (plan/impl/STAGE-BOUNDARIES.md 9-2, 정민님 2026-10-14 14:5x).
--
-- ON = a LIVE_ENABLE{account} human command the runtime accepted (IMP-60 4: the
-- five axes, the operator SID, STALE refused); OFF = a LIVE_DISABLE{account}
-- (risk reducing, accepted even when stale). One row per accepted command,
-- appended by human.sqlite's single writer (stock-human, WriterId::StockSurface)
-- in the transaction that records the command's APPLIED receipt — a refused
-- command writes nothing. Never updated, never deleted: an account's state is
-- its latest row by sequence — LIVE_ENABLE = ON from approved_at_ns,
-- LIVE_DISABLE (or no row at all) = OFF from revoked_at_ns. ON survives every
-- restart until an OFF row follows it.
--
-- execd reads it read-only (stock-host execution::live_approval): a read that
-- cannot be made is never ON — new risk is refused — and never holds a
-- protective sell of a lot the account already holds (AGENTS.md 2; preflight
-- check 5's held-lot carve-out). No broker account number, Toss accountSeq or
-- credential is stored: account_id is the internal label of the operator
-- file's [[live]] entry, venue the live venue it was declared on.
CREATE TABLE IF NOT EXISTS live_account_approvals (
  sequence       INTEGER PRIMARY KEY,
  account_id     TEXT    NOT NULL CHECK (length(trim(account_id)) > 0),
  venue          TEXT    NOT NULL CHECK (venue IN ('TOSS')),
  event          TEXT    NOT NULL CHECK (event IN ('LIVE_ENABLE', 'LIVE_DISABLE')),
  -- The accepted command this row is the effect of, one row per command.
  command_id     TEXT    NOT NULL UNIQUE REFERENCES human_commands (command_id),
  -- Who issued it (the command's actor); never blank.
  actor          TEXT    NOT NULL CHECK (length(trim(actor)) > 0),
  -- When ON took effect (LIVE_ENABLE only).
  approved_at_ns INTEGER CHECK (approved_at_ns IS NULL OR approved_at_ns > 0),
  -- When OFF took effect (LIVE_DISABLE only).
  revoked_at_ns  INTEGER CHECK (revoked_at_ns IS NULL OR revoked_at_ns > 0),
  recorded_at_ns INTEGER NOT NULL CHECK (recorded_at_ns > 0),
  -- The account's [[live]] declaration the ON was given for (LIVE_ENABLE only):
  -- lowercase hex sha256 of stock-host live_config::LiveVenueDecl::
  -- declaration_sha256 (safety audit MED). execd reads an ON whose declaration
  -- has since changed - env file, caps, account, any key - as OFF
  -- (LIVE_APPROVAL_DECLARATION_CHANGED) until a new LIVE_ENABLE names it.
  declaration_sha256 TEXT CHECK (declaration_sha256 IS NULL OR
                       (length(declaration_sha256) = 64
                        AND declaration_sha256 NOT GLOB '*[^0-9a-f]*')),
  CHECK ((event = 'LIVE_ENABLE') = (approved_at_ns IS NOT NULL)),
  CHECK ((event = 'LIVE_DISABLE') = (revoked_at_ns IS NOT NULL)),
  CHECK ((event = 'LIVE_ENABLE') = (declaration_sha256 IS NOT NULL))
) STRICT;
CREATE INDEX IF NOT EXISTS ix_live_account_approvals_account
  ON live_account_approvals (account_id, sequence);
-- A row is the effect of a command of its own kind: an ON row names a
-- LIVE_ENABLE command, an OFF row a LIVE_DISABLE command.
CREATE TRIGGER IF NOT EXISTS live_account_approvals_command_kind
  BEFORE INSERT ON live_account_approvals
  WHEN (SELECT kind FROM human_commands WHERE command_id = NEW.command_id) IS NOT NEW.event
  BEGIN SELECT RAISE(ABORT, 'live_account_approvals row names a command of another kind'); END;
CREATE TRIGGER IF NOT EXISTS live_account_approvals_no_update
  BEFORE UPDATE ON live_account_approvals
  BEGIN SELECT RAISE(ABORT, 'live_account_approvals is append-only'); END;
CREATE TRIGGER IF NOT EXISTS live_account_approvals_no_delete
  BEFORE DELETE ON live_account_approvals
  BEGIN SELECT RAISE(ABORT, 'live_account_approvals is append-only'); END;
