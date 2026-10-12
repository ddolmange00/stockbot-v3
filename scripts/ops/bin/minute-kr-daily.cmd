@echo off
rem Daily after the KR close: that session's minute bars (lake tf=M1) for the whole board (~11k KIS quote calls,
rem ~25 min). Keeps on-demand KR analyses reading minute sessions from the lake.
rem Then the evening write of the kernels' regular-session volume (regular_session_values, owner decision 2026-10-12,
rem lead 46): the session's REGULAR_MINUTES days from those minutes alone, before the daily bar lands the next
rem morning, so the runner holds them when it reads that bar. Lake only, no KIS call. It runs whatever the minute
rem ingest returned (it writes only what the committed minutes state); the exit is the minute ingest's unless that
rem was 0 and the evening write failed.
setlocal EnableDelayedExpansion
call C:\stock\bin\py-module.cmd scripts.ops.backfill_minute_bars --market KR --lake-root data\lake\canonical --state-dir data\state --sessions 1 --top-turnover 4000
set MINUTES=!ERRORLEVEL!
call C:\stock\bin\py-module.cmd scripts.ops.kr_regular_session_values --evening --lake-root data\lake\canonical --state-dir data\state
set REGULAR=!ERRORLEVEL!
if !MINUTES! EQU 0 exit /b !REGULAR!
exit /b !MINUTES!
