@echo off
rem The desk's premarket answers (FIX-1025 E12, owner 2026-10-20 "후보·점수·시나리오 장전 1회"): one pass of
rem `stock-surface desk-prepare` over every instrument with a daily lane in the lake of one market - the instrument
rem page's plan, outlook and scenario of a name the runner holds no candidate of, computed by the same functions the
rem desk's routes ran per request, stored in data\state\desk_prepared.sqlite. The desk reads the stored answer;
rem it never computes one for such a name at request time. Usage: desk-prepare.cmd KR|US
rem Its run goes to %STOCK_STATE_DIR%\health\jobs\desk_prepare.<KR|US>.json (job_run.v1, the status board, E14);
rem its JSON lines to C:\stock\logs\desk-prepare.log, the exit code to C:\stock\logs\data-job-exits.log as
rem data-job.cmd does. Reads the runner's state read-only; no trading authority, no network.
setlocal
set REPO=C:\Users\ddolm\orca\stockbot-v3
set PYTHONUTF8=1
if not defined STOCK_STATE_DIR set STOCK_STATE_DIR=C:\stock\state
set MARKET=%1
if /i not "%MARKET%"=="KR" if /i not "%MARKET%"=="US" (
  >> "C:\stock\logs\data-job-exits.log" echo %date% %time% +09:00 desk_prepare %MARKET% exit=2 usage
  exit /b 2
)
cd /d %REPO%
"C:\stock\venv-desk\Scripts\python.exe" "%REPO%\scripts\ops\data_jobs\_job_run.py" start desk_prepare --market %MARKET%
"C:\stock\bin\stock-surface.exe" desk-prepare --repo-root "%REPO%" --market %MARKET% --runtime-state C:\stock\state --shadow-config C:\stock\deploy\shadow_config.json >> "C:\stock\logs\desk-prepare.log" 2>&1
set RC=%ERRORLEVEL%
"C:\stock\venv-desk\Scripts\python.exe" "%REPO%\scripts\ops\data_jobs\_job_run.py" end %RC% desk_prepare --market %MARKET%
>> "C:\stock\logs\data-job-exits.log" echo %date% %time% +09:00 desk_prepare --market %MARKET% exit=%RC%
exit /b %RC%
