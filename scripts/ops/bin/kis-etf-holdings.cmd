@echo off
rem KR ETF constituents (stock-filings kis-etf-holdings): every KR ETF's component list from KIS, weekdays 18:40 KST
rem (runbook 8-5, 6e-lead 203) - ~1,000 calls at --rest-rate 8 = 2-3 min, at most --max-calls 1,500 (the producer's
rem default), stops after 20 failures in a row, commits every 200, a same-day re-run reads only what it has not.
rem Quote key only: KIS_QUOTE_* from env\trade.env, the file the collector reads (C:\stock\deploy\stockctl.toml
rem [collector]); the token through the collector's cache, data\state (its --token-cache-dir).
rem Before the task's first run (6e-lead 203): kis-etf-holdings.cmd --dry-run once (the ETF count), and the first
rem run's JSON "sample" (public quotes, no key) goes to 8f - no KR model reads the dataset until its units are confirmed.
rem Copy to C:\stock\bin\kis-etf-holdings.cmd; a task runs it as  C:\stock\bin\stock-launch.exe C:\stock\bin\kis-etf-holdings.cmd
rem Usage: kis-etf-holdings.cmd [--dry-run] [--max-calls N]. Its JSON line and errors append to
rem C:\stock\logs\kis-etf-holdings.log. Exit = stock-filings' (0 done, 1 usage, 2 the source refused or did not read,
rem 3 the lake refused), stamped in C:\stock\logs\data-job-exits.log like data-job.cmd.
setlocal
set REPO=C:\Users\ddolm\orca\stockbot-v3
cd /d %REPO%
set ARGS=
:collect
if "%~1"=="" goto run
set ARGS=%ARGS% %1
shift
goto collect
:run
"C:\stock\bin\stock-filings.exe" kis-etf-holdings --data-root "%REPO%\data" --env-file "%REPO%\env\trade.env" --token-cache-dir "%REPO%\data\state" --rest-rate 8 %ARGS% >> "C:\stock\logs\kis-etf-holdings.log" 2>&1
set RC=%ERRORLEVEL%
>> "C:\stock\logs\data-job-exits.log" echo %date% %time% +09:00 kis_etf_holdings%ARGS% exit=%RC%
exit /b %RC%
