@echo off
rem Second US D1 pass (lead 2026-10-07): the 07:15 KST atlas pass runs at ET 18:00-18:30 while after-hours trading is still
rem going, so its bars are exchange-only running totals (volume ~0.64x and 52% of closes off vs the Nasdaq screener on 10-05).
rem ET 07:20 (~15 h after the close) = 20:20 KST under EDT, 21:20 KST under EST - the trigger is moved on the DST switch by
rem scripts/ops/us_task_clock.py, with screen_inputs / setup_facts / core_screen US (ET 07:45 / 07:50 / 07:55) after it; the
rem Rust runner's US scan is not a clock slot - it picks the new generation up within 60 s. Finality at +15 h is checked by the next 07:15 pass (no revision = final).
rem --sessions 1 has its own progress key, so it really calls.
rem Then the instruments the atlas roster does not hold, from the same KIS TR: the market benchmark SPY (ingest-daily US
rem re-fetches its window every run; the runner-universe days are already present, so no stock call unless a member is
rem missing) and QQQ + the sector SPDRs (reference_etfs, 5-session window). Both record a changed value as a same-source
rem revision. Last, us_market_daily recomputes the US breadth from the final bars (a changed session is rewritten as
rem the next patch version; the 07:45 provisional run stays). Each step runs even if an earlier one failed; the exit
rem code is the first non-zero one.
setlocal
set RC=0
call C:\stock\bin\py-module.cmd scripts.ops.backfill_us_daily --lake-root data\lake\canonical --state-dir data\state --sessions 1 --chunk-symbols 1000
if %RC%==0 set RC=%ERRORLEVEL%
call C:\stock\bin\ingest-daily.cmd US
if %RC%==0 set RC=%ERRORLEVEL%
call C:\stock\bin\data-job.cmd reference_etfs
if %RC%==0 set RC=%ERRORLEVEL%
call C:\stock\bin\data-job.cmd us_market_daily
if %RC%==0 set RC=%ERRORLEVEL%
exit /b %RC%
