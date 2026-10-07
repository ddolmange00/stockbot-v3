@echo off
rem Daily completed-D1 ingest for one market (KR or US) into the lake - run by Windows Task Scheduler.
rem Interpreter lives OUTSIDE the repository: the cutover inventory counts any interpreter under the
rem legacy root as a legacy candidate (rust/stock-host/README.md cutover runbook step 2).
rem Idempotent: a re-run that finds every session already committed makes no stock call and no generation;
rem the market benchmark (KOSPI / SPY) window is re-fetched every run (one call) so a later, final value is
rem recorded as a same-source revision (the US 07:00 run is mid after-hours - 2026-10-07).
setlocal
set REPO=C:\Users\ddolm\orca\stockbot-v3
set PYTHONPATH=%REPO%\python;%REPO%
set PYTHONUTF8=1
cd /d %REPO%
"C:\stock\venv-desk\Scripts\python.exe" "%REPO%\scripts\ops\ingest_daily.py" --market %1 --lake-root data\lake\canonical --state-dir data\state --env-file env\trade.env --catch-up 5 %2 %3 %4 %5 %6
exit /b %ERRORLEVEL%
