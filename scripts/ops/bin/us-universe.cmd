@echo off
rem STRATEGY 2 US universe. Monthly (owner 2026-10-05): the 1st of each month at 08:00 KST - the US evening of
rem the month's last session, after the daily US backfill (us-daily-atlas.cmd, ~07:33) collected it. Writes
rem data\state\us_universe\US_LIQUIDITY_FLOOR@<valid_from>.json and its evidence Parquet; a version is never
rem overwritten (a re-run of the same version writes nothing). Exit 0 = written or unchanged, 2 = refused (the log
rem says why - a lake not collected yet, a collection gap, no screener cap).
rem With the argument "additions" (daily, the last step of us-daily-final.cmd; lead 46 2026-10-13): us-universe.exe
rem additions - the version valid from the next session holding the current version's members and each new listing
rem the rule now admits (n of at least 5), written only when there is one to add. Exit 0 also for nothing to add or
rem deferred; the log line names each new listing judged and its code (NEW_LISTING_ADMITTED:N or
rem NEW_LISTING_PENDING:CAUSE).
setlocal
set REPO=C:\Users\ddolm\orca\stockbot-v3
set LOG=%REPO%\data\state\logs\us_universe.log
set MODE=build
if /i "%~1"=="additions" set MODE=additions
echo ==== %DATE% %TIME% us universe %MODE% >> %LOG%
"C:\stock\bin\us-universe.exe" %MODE% --lake-root %REPO%\data\lake\canonical --analysis-root %REPO%\data\lake\analysis --master %REPO%\data\state\us_universe_master.json --out-dir %REPO%\data\state\us_universe >> %LOG% 2>&1
set RC=%ERRORLEVEL%
echo ==== %DATE% %TIME% us universe %MODE% exit=%RC% >> %LOG%
exit /b %RC%
