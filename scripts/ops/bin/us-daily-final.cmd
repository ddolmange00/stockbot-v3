@echo off
rem Second US D1 pass (lead 2026-10-07): the 07:15 KST atlas pass runs at ET 18:00-18:30 while after-hours trading is still
rem going, so its bars are exchange-only running totals (volume ~0.64x and 52% of closes off vs the Nasdaq screener on 10-05).
rem 21:30 KST = ET 08:30 (07:30 after DST): the last session again, final values committed before the US open; the runner
rem picks the new generation up within 60 s. --sessions 1 has its own progress key, so it really calls.
call C:\stock\bin\py-module.cmd scripts.ops.backfill_us_daily --lake-root data\lake\canonical --state-dir data\state --sessions 1 --chunk-symbols 1000
exit /b %ERRORLEVEL%