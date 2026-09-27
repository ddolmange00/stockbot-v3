@echo off
rem One desk data job (scripts\ops\data_jobs\<job>.py) - what each Windows task calls.
rem Copy to C:\stock\bin\data-job.cmd. Usage: data-job.cmd <job> [job arguments]
rem   e.g. data-job.cmd surface_refresh
rem        data-job.cmd market_context --phase session
rem        data-job.cmd company_analysis --market KR --limit 8
rem        data-job.cmd analysis_requests --watch-seconds 55
rem Interpreter lives OUTSIDE the repository: the cutover inventory counts any interpreter under the
rem legacy root as a legacy candidate (rust/stock-host/README.md "Monday cutover", data jobs).
rem Every job is idempotent, holds its own lock (an overlapping launch is a logged skip, exit 0) and
rem logs to data\state\logs\<job>\<UTC date>.log. No job has trading authority.
setlocal
set REPO=C:\Users\ddolm\orca\stockbot-v3
set PYTHONPATH=%REPO%\python;%REPO%
set PYTHONUTF8=1
cd /d %REPO%
set JOB=%1
shift
set ARGS=
:collect
if "%~1"=="" goto run
set ARGS=%ARGS% %1
shift
goto collect
:run
"C:\stock\venv-desk\Scripts\python.exe" "%REPO%\scripts\ops\data_jobs\%JOB%.py" %ARGS%
exit /b %ERRORLEVEL%
