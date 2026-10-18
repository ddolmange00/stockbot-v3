@echo off
rem KR analysts' consensus (RPT-N3): 1. stock-filings kis-consensus - both KIS TRs of every KR instrument, the opinion
rem TR FHKST663300C0 then the by-securities TR FHKST663400C0 (two calls a name, ~5,400, ~18 min at --rest-rate 5),
rem into the analysis lake's provider cache (source=kis); 2. stock-analysis consensus --market KR --mode commit
rem (consensus.v1, no network). Daily 18:10 KST, before the 18:30 KR daily bars (runbook 8-5, 6e-lead 188 and 194).
rem --rest-rate 5 (lead 2026-10-19): STOCK Ref investor_flow KR close runs on the same quote key at 18:10 at ~14/s,
rem and the key allows 20/s - 5 + 14 stays under it.
rem Quote key only: KIS_QUOTE_* from env\trade.env, the file the collector reads (C:\stock\deploy\stockctl.toml
rem [collector]); the token through the collector's cache, data\state (its --token-cache-dir).
rem Each step's exit is checked as scripts\ops\data_jobs\finnhub.py does: a fetch that stopped on the source (2) keeps
rem what it read, so the produce step still runs; a usage error (1) or a lake refusal (3) of the fetch ends the run
rem before it. Exit (the data jobs' codes): 0 done, 1 usage, 2 the produce step could not read its input, 3 partial
rem (the fetch stopped on the source, the produce step ran), 4 a lake write was refused.
rem Copy to C:\stock\bin\kis-consensus.cmd; a task runs it as  C:\stock\bin\stock-launch.exe C:\stock\bin\kis-consensus.cmd
rem Usage: kis-consensus.cmd [--dry-run] [--max-calls N]  (fetch flags; --dry-run also makes the produce step a dry run).
rem Both steps' JSON lines and errors append to C:\stock\logs\kis-consensus.log; the exit is stamped in
rem C:\stock\logs\data-job-exits.log like data-job.cmd.
setlocal
set REPO=C:\Users\ddolm\orca\stockbot-v3
set LOG=C:\stock\logs\kis-consensus.log
cd /d %REPO%
set ARGS=
set MODE=commit
:collect
if "%~1"=="" goto run
if "%~1"=="--dry-run" set MODE=dry-run
set ARGS=%ARGS% %1
shift
goto collect
:run
>> "%LOG%" echo ==== %date% %time% kis-consensus%ARGS%
"C:\stock\bin\stock-filings.exe" kis-consensus --data-root "%REPO%\data" --env-file "%REPO%\env\trade.env" --token-cache-dir "%REPO%\data\state" --rest-rate 5 %ARGS% >> "%LOG%" 2>&1
set FETCH=%ERRORLEVEL%
>> "%LOG%" echo ==== %date% %time% kis-consensus exit=%FETCH%
if "%FETCH%"=="1" (
    set RC=1
    goto done
)
if "%FETCH%"=="3" (
    set RC=4
    goto done
)
"C:\stock\bin\stock-analysis.exe" consensus --market KR --data-root "%REPO%\data" --mode %MODE% >> "%LOG%" 2>&1
set PRODUCE=%ERRORLEVEL%
>> "%LOG%" echo ==== %date% %time% consensus --market KR --mode %MODE% exit=%PRODUCE%
set RC=0
if not "%FETCH%"=="0" set RC=3
if "%PRODUCE%"=="0" goto done
set RC=2
if "%PRODUCE%"=="1" set RC=1
if "%PRODUCE%"=="3" set RC=4
:done
>> "C:\stock\logs\data-job-exits.log" echo %date% %time% +09:00 kis_consensus%ARGS% exit=%RC% (fetch=%FETCH% produce=%PRODUCE%)
exit /b %RC%
