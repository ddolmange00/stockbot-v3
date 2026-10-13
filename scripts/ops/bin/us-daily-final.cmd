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
rem the next patch version; the 07:45 provisional run stays). Then the US universe's daily additions (lead 46
rem 2026-10-13: a new listing joins once the rule admits it, n of at least 5, not at the next monthly build) on these
rem final bars: us-universe-refresh.ps1 -SkipWait -Additions writes the version valid from the next session - the
rem current members and each new listing admitted - only when there is one to add, points deploy.toml at it and
rem stages the deployment on it (universe-stage.ps1, C1-4: promoted with the stack down; with it up the refresh's
rem exit 5, counted 0 here - the next restart promotes it; a stage skipped for memory, exit 7, also counted 0 here -
rem the next KR morning chain stages it; both in us-universe-refresh.log). No runner start or stop. Each step runs
rem even if an earlier one failed; the exit code is the first non-zero one.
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
C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe -NoProfile -ExecutionPolicy Bypass -File C:\stock\bin\us-universe-refresh.ps1 -SkipWait -Additions
set UNIV=%ERRORLEVEL%
if %UNIV%==5 set UNIV=0
if %UNIV%==7 set UNIV=0
if %RC%==0 set RC=%UNIV%
exit /b %RC%
