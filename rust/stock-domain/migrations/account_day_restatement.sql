-- Runtime generation 31 (정민님 2026-10-28 08:1x KST 승인 "정정 기록 추가"): a recorded
-- session close (`account_day`) corrected after the fact. The US-PAPER-1 close of 2026-10-27
-- was read at 05:00 KST, before KIS's overnight batch handed the cash its expired and
-- cancelled buys held back to 주문가능현금 — the session's record from then on waits for the
-- batch (`composition::lot_notes`), and this table carries the correction of the one before.
--
-- account_day stays as recorded (its first complete read is never rewritten — it is the
-- evidence). One row per correction, append-only: the newest correction of a close
-- (highest restatement_no) is the close its readers take, the original beside it. Money is
-- raw × 10^-scale, the scale the original row's (the writer checks it — a CHECK cannot read
-- another table). approval names who approved it and when, cause why, in one line each.
CREATE TABLE IF NOT EXISTS account_day_restatement (
  session          TEXT    NOT NULL CHECK (session GLOB
                             '[0-9][0-9][0-9][0-9]-[0-1][0-9]-[0-3][0-9]'),
  account_id       TEXT    NOT NULL CHECK (length(account_id) BETWEEN 1 AND 128),
  market           TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  restatement_no   INTEGER NOT NULL CHECK (restatement_no > 0),
  scale            INTEGER NOT NULL CHECK (scale BETWEEN 0 AND 18),
  total_eval_raw   INTEGER NOT NULL,
  cash_raw         INTEGER NOT NULL,
  orderable_raw    INTEGER,
  approval         TEXT    NOT NULL CHECK (length(approval) BETWEEN 1 AND 256),
  cause            TEXT    NOT NULL CHECK (length(cause) BETWEEN 1 AND 1000),
  applied_at_ns    INTEGER NOT NULL CHECK (applied_at_ns >= 0),
  PRIMARY KEY (session, account_id, market, restatement_no),
  FOREIGN KEY (session, account_id, market) REFERENCES account_day (session, account_id, market)
) STRICT;

CREATE TRIGGER IF NOT EXISTS account_day_restatement_no_update
  BEFORE UPDATE ON account_day_restatement
  BEGIN SELECT RAISE(ABORT, 'account_day_restatement is append-only'); END;
CREATE TRIGGER IF NOT EXISTS account_day_restatement_no_delete
  BEFORE DELETE ON account_day_restatement
  BEGIN SELECT RAISE(ABORT, 'account_day_restatement is append-only'); END;
