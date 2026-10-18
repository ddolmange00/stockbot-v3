@echo off
rem The next KR session at 09:35: the minute days the evening ingest could not take whole (incomplete) and has not
rem judged yet, fetched again from the incomplete ledger (<state-dir>\backfill_minute\incomplete.KR.json). Complete
rem now = SOURCE_LATE_FILL (the source filled the day late, the bars are written); still short = SOURCE_PERMANENT_GAP
rem (af 2026-10-13, lead 46). Only those names and days; nothing to do when the ledger holds none.
rem T4.6 (2026-10-18): the evening run defers (exit 0, pending_judgement) a day the source gave no rows for while that
rem session's D1 board was not in yet; this run judges it with the board now in - halted / off the board / not listed
rem yet = STRUCTURAL_* (no call, exit 0), closed per the symbol master = LISTING_CLOSED, else fetched as above (a traded
rem day still short = exit 4). A deferred day still unjudged after its 09:35 is closed RECHECK_MISSED by the next run
rem and exits 4 once, so this task not running cannot hide a gap. Register it for KR sessions at 09:35 (install step).
call C:\stock\bin\py-module.cmd scripts.ops.backfill_minute_bars --market KR --lake-root data\lake\canonical --state-dir data\state --recheck-incomplete
exit /b %ERRORLEVEL%
