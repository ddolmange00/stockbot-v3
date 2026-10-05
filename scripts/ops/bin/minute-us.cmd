@echo off
rem US minute bars (lake tf=M1, regular session, DEGRADED - KIS minute volume is not the consolidated tape) for the
rem top-N US names by the last session's turnover. Usage: minute-us.cmd <sessions> <top-n>
rem   one-off 2026-09-28: minute-us.cmd 5 500 / daily after the US close: minute-us.cmd 1 500
rem The runner's universe: the version of data\state\us_universe valid today (us-universe.cmd, monthly).
rem --chunk-symbols 500: each commit is a cumulative snapshot of the day's partition, so ~2,600 names in chunks of
rem 50 would write ~52 growing generations a day (~550 MB, estimated from 10-02's 4.1 MB per 500 names); 500 = ~6.
setlocal
set LOG=C:\Users\ddolm\orca\stockbot-v3\data\state\logs\minute_us.log
echo ==== %DATE% %TIME% us minute sessions=%1 top=%2 >> %LOG%
call C:\stock\bin\py-module.cmd scripts.ops.backfill_minute_bars --market US --lake-root data\lake\canonical --state-dir data\state --sessions %1 --top-turnover %2 --universe-file data\state\us_universe --chunk-symbols 500 >> %LOG% 2>&1
set RC=%ERRORLEVEL%
echo ==== %DATE% %TIME% us minute exit=%RC% >> %LOG%
rem The job's own code (was exit /b 0, which hid every failure from the task result).
exit /b %RC%
