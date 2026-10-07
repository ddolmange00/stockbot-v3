@echo off
rem Second US D1 pass (lead 2026-10-07): the 07:15 KST atlas pass runs at ET 18:00-18:30 while after-hours trading is still
rem going, so its bars are exchange-only running totals (volume ~0.64x and 52% of closes off vs the Nasdaq screener on 10-05).
rem 20:20 KST = ET 07:20 (06:20 after DST, ~15 h after the close): the last session again, final values committed before
rem the 21:00 US main scan (STRATEGY 12); screen_inputs US 20:45 and setup_facts US 20:50 run after it; the runner picks
rem the new generation up within 60 s. Finality at +15 h is checked by the next 07:15 pass (no revision = final).
rem --sessions 1 has its own progress key, so it really calls.
call C:\stock\bin\py-module.cmd scripts.ops.backfill_us_daily --lake-root data\lake\canonical --state-dir data\state --sessions 1 --chunk-symbols 1000
exit /b %ERRORLEVEL%
