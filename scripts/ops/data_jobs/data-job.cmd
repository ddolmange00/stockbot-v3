@echo off
rem One desk data job (scripts\ops\data_jobs\<job>.py) - what each Windows task calls.
rem Copy to C:\stock\bin\data-job.cmd. Usage: data-job.cmd <job> [job arguments]
rem   e.g. data-job.cmd desk_sections
rem        data-job.cmd market_context --phase session
rem        data-job.cmd company_analysis --market KR --limit 8
rem        data-job.cmd analysis_requests --watch-seconds 55
rem Interpreter lives OUTSIDE the repository: the cutover inventory counts any interpreter under the
rem legacy root as a legacy candidate (rust/stock-host/README.md "Monday cutover", data jobs).
rem Every job is idempotent, holds its own lock (an overlapping launch is a logged skip, exit 0) and
rem logs to data\state\logs\<job>\<UTC date>.log. No job has trading authority.
rem Around the job, _job_run.py writes its last run for the desk's status board (FIX-1025 E14):
rem %STOCK_STATE_DIR%\health\jobs\<job>[.<phase>][.<market>].json (job_run.v1, the Korean label in that file).
rem It never changes the job's exit code.
rem A task runs it as  C:\stock\bin\stock-launch.exe C:\stock\bin\data-job.cmd <job> [args]  (no window; the
rem job's exit code below is the task's LastTaskResult). Not through conhost --headless: that returned 0 for
rem every child (scripts\ops\deploy\relaunch-tasks.ps1 converts the registered tasks).
setlocal
set REPO=C:\Users\ddolm\orca\stockbot-v3
set PYTHONPATH=%REPO%\python;%REPO%
set PYTHONUTF8=1
if not defined STOCK_STATE_DIR set STOCK_STATE_DIR=C:\stock\state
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
"C:\stock\venv-desk\Scripts\python.exe" "%REPO%\scripts\ops\data_jobs\_job_run.py" start %JOB%%ARGS%
"C:\stock\venv-desk\Scripts\python.exe" "%REPO%\scripts\ops\data_jobs\%JOB%.py" %ARGS%
set RC=%ERRORLEVEL%
"C:\stock\venv-desk\Scripts\python.exe" "%REPO%\scripts\ops\data_jobs\_job_run.py" end %RC% %JOB%%ARGS%
rem The job's own exit, stamped when python returned (lead 2026-10-07): a task result the scheduler records later
rem (e.g. 0x8007042B after a clean job) is then told apart from a job that failed or never returned. Local time (the
rem host is KST, +09:00) - no extra process per job.
>> "C:\stock\logs\data-job-exits.log" echo %date% %time% +09:00 %JOB%%ARGS% exit=%RC%
exit /b %RC%
