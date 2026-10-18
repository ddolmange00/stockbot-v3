@echo off
rem KR daily credit balances (SB-64, credit_balance.v1): stock-stream --credit-daily asks KIS FHPST04760000 for every
rem KR instrument of the deployed shadow config, once a day after the KR close - weekdays 17:40 KST, before the
rem kis-consensus run at 18:10, so the two do not split the key's 20/s (runbook 8-5, 6e-lead 190). One call a name,
rem ~2,850 at --rest-rate 8 = ~6 min. Quote key only: KIS_QUOTE_* from env\trade.env, the file the collector reads
rem (C:\stock\deploy\stockctl.toml [collector]); the app key's one token through the collector's cache, data\state
rem (its --token-cache-dir) - a process holding its own token would issue another (EGW00133). Readers: the runner's
rem record row margin_balance_change_pct, the report's market section, the KR company analysis.
rem It runs as a second stock-stream.exe beside the collector: the standalone supervisor starts no collector while
rem another stock-stream.exe runs (it waits 60 s and tries again), so a collector restart during the sweep waits.
rem Copy to C:\stock\bin\credit-balance.cmd; a task runs it as  C:\stock\bin\stock-launch.exe C:\stock\bin\credit-balance.cmd
rem Usage: credit-balance.cmd [--dry-run] [--request-date YYYY-MM-DD] [--symbols "005930,000660"]
rem   (quote a comma list: cmd splits an unquoted argument at its commas; a later --rest-rate overrides the 8 below).
rem Its one JSON line and its errors append to C:\stock\logs\credit-balance.log. Exit = stock-stream's (0 done, 1 failed),
rem stamped in C:\stock\logs\data-job-exits.log like data-job.cmd.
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
"C:\stock\bin\stock-stream.exe" --credit-daily --env-file "%REPO%\env\trade.env" --shadow-config "C:\stock\deploy\shadow_config.json" --lake-root "%REPO%\data\lake\canonical" --token-cache-dir "%REPO%\data\state" --rest-rate 8 %ARGS% >> "C:\stock\logs\credit-balance.log" 2>&1
set RC=%ERRORLEVEL%
>> "C:\stock\logs\data-job-exits.log" echo %date% %time% +09:00 credit_balance%ARGS% exit=%RC%
exit /b %RC%
