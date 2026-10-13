@echo off
rem The next KR session at 09:35: the minute days the evening ingest could not take whole (incomplete) and has not
rem judged yet, fetched again from the incomplete ledger (<state-dir>\backfill_minute\incomplete.KR.json). Complete
rem now = SOURCE_LATE_FILL (the source filled the day late, the bars are written); still short = SOURCE_PERMANENT_GAP
rem (af 2026-10-13, lead 46). Only those names and days; nothing to do when the ledger holds none.
call C:\stock\bin\py-module.cmd scripts.ops.backfill_minute_bars --market KR --lake-root data\lake\canonical --state-dir data\state --recheck-incomplete
exit /b %ERRORLEVEL%
