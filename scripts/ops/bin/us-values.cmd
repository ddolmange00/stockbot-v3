@echo off
rem One-off tool, not a scheduled job (lead 2026-10-05): the KIS daily source states a traded value on every traded
rem row (0 traded rows without one in 2026-08..10), so the gap was the migrated history only, filled once on
rem 2026-10-05. Run it again when a measurement shows traded US bars without an official value inside the window:
rem it writes each such session's official traded value beside the bar (scripts/ops/backfill_us_values.py,
rem daily_values; the bars untouched) and calls only sessions not yet valued. Exit 0 = done, 4 = names left (a
rem re-run calls only them), 2 = KIS refused the first calls (credentials, network), 3 = lake.
call C:\stock\bin\py-module.cmd scripts.ops.backfill_us_values --lake-root data\lake\canonical --state-dir data\state
exit /b %ERRORLEVEL%
