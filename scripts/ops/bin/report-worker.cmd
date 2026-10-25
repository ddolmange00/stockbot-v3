@echo off
rem The report worker (FIX-1025 E15, owner approval 2026-10-25 05h: AI analysis on desk request only, $10 per
rem request, $200 a KST month - config\company_report.v1.json): `stock-surface report-worker` takes the desk's
rem company report and entry opinion requests from data\state\report_requests.sqlite and holds the one LLM key
rem (env\llm.env, ANTHROPIC_API_KEY only; the desk holds none). It runs resident; above its RSS cap it exits 0 and the
rem next hourly trigger of the task starts a fresh one (IgnoreNew keeps one instance). Nothing it writes is read by
rem the runner (AGENTS 3). Its JSON lines go to C:\stock\logs\report-worker.log, the exit code to
rem C:\stock\logs\data-job-exits.log as data-job.cmd does.
setlocal
set REPO=C:\Users\ddolm\orca\stockbot-v3
"C:\stock\bin\stock-surface.exe" report-worker --repo-root "%REPO%" --runtime-state C:\stock\state --shadow-config C:\stock\deploy\shadow_config.json >> "C:\stock\logs\report-worker.log" 2>&1
set RC=%ERRORLEVEL%
>> "C:\stock\logs\data-job-exits.log" echo %date% %time% +09:00 report_worker exit=%RC%
exit /b %RC%
