@echo off
rem KR IR notices (8f RPT-G7-L2, stock-filings ir-notices): the IR notices among the DART poll's filings of the last
rem 7 days (lake events market=KR/source=dart_list_poll - written by the runner-input task disclosures_kr, which deploy
rem step m turns on with Shadow: before that there is nothing to read), each one's document.xml read once, one events
rem row each under market=KR/source=dart_ir (IR_SCHEDULED, the report calendar's confirmed earnings release) - daily
rem 08:00 and 19:00 KST (runbook 8-5, 6e-lead 208), at most 200 DART calls a run (the key's 20,000 a day is shared with
rem the other DART jobs - register-g4-tasks.ps1's budget). DART_API_KEY by name from env\trade.env (never printed).
rem First live check: the unread (DEGRADED) causes.
rem Copy to C:\stock\bin\ir-notices.cmd; a task runs it as  C:\stock\bin\stock-launch.exe C:\stock\bin\ir-notices.cmd
rem Usage: ir-notices.cmd [--dry-run] [--days N] [--max-calls N]  (later flags override the defaults below).
rem Its JSON line and errors append to C:\stock\logs\ir-notices.log. Exit = stock-filings' (0 done, 1 usage, 2 a source
rem failed - what was read is committed, 3 the lake refused), stamped in C:\stock\logs\data-job-exits.log like data-job.cmd.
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
"C:\stock\bin\stock-filings.exe" ir-notices --data-root "%REPO%\data" --env-file "%REPO%\env\trade.env" --days 7 --max-calls 200 %ARGS% >> "C:\stock\logs\ir-notices.log" 2>&1
set RC=%ERRORLEVEL%
>> "C:\stock\logs\data-job-exits.log" echo %date% %time% +09:00 ir_notices%ARGS% exit=%RC%
exit /b %RC%
