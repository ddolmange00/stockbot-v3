@echo off
rem Daily after the US close: the last 5 XNYS sessions of D1 for the whole atlas roster (~6,158 symbols, ~6.2k KIS
rem quote calls, ~15 min). The runner reads only its deployment universe from these partitions (daily-feed filter).
call C:\stock\bin\py-module.cmd scripts.ops.backfill_us_daily --lake-root data\lake\canonical --state-dir data\state --sessions 5 --chunk-symbols 1000
exit /b %ERRORLEVEL%
