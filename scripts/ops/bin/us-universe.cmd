@echo off
rem STRATEGY 2 US universe, monthly (owner 2026-10-05): the 1st of each month at 08:00 KST - the US evening of
rem the month's last session, after the daily US backfill (us-daily-atlas.cmd, ~07:33) collected it. Writes
rem data\state\us_universe\US_LIQUIDITY_FLOOR@<valid_from>.json and its evidence Parquet; a version is never
rem overwritten (a re-run of the same version writes nothing). Exit 0 = written or unchanged, 2 = refused (the log
rem says why - a lake not collected yet, a collection gap, no screener cap).
setlocal
set REPO=C:\Users\ddolm\orca\stockbot-v3
set LOG=%REPO%\data\state\logs\us_universe.log
echo ==== %DATE% %TIME% us universe build >> %LOG%
"C:\stock\bin\us-universe.exe" build --lake-root %REPO%\data\lake\canonical --analysis-root %REPO%\data\lake\analysis --master %REPO%\data\state\us_universe_master.json --out-dir %REPO%\data\state\us_universe >> %LOG% 2>&1
set RC=%ERRORLEVEL%
echo ==== %DATE% %TIME% us universe exit=%RC% >> %LOG%
exit /b %RC%
