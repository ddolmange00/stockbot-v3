@echo off
rem Daily after the KR close: that session's minute bars (lake tf=M1) for the whole board (~11k KIS quote calls,
rem ~25 min). Keeps on-demand KR analyses reading minute sessions from the lake.
call C:\stock\bin\py-module.cmd scripts.ops.backfill_minute_bars --market KR --lake-root data\lake\canonical --state-dir data\state --sessions 1 --top-turnover 4000
exit /b %ERRORLEVEL%
