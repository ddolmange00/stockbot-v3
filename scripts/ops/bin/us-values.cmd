@echo off
rem STRATEGY 2 US floors and 6 participation ADV: the official traded value of each recent US session whose daily
rem bar shows a trade but carries none (scripts/ops/backfill_us_values.py - written beside the bars in daily_values,
rem the bars untouched). Daily after the US backfill (us-daily-atlas.cmd, ~07:33 KST). Only sessions not yet valued
rem are called, so after the first fill a run calls a few names (a DEGRADED KIS row, a migrated session still inside
rem the 25-session window). Exit 0 = done, 4 = names left (a re-run calls only them), 2 = KIS refused the first
rem calls (credentials, network), 3 = lake.
call C:\stock\bin\py-module.cmd scripts.ops.backfill_us_values --lake-root data\lake\canonical --state-dir data\state
exit /b %ERRORLEVEL%
