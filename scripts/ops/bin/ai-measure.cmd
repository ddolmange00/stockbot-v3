@echo off
rem What the AI final selection's verdicts were worth (DESK-1101-RUN P1-9, owner 2026-11-01 "AI FINAL vs WATCH.REJECT(S/A)
rem 3.5.10세션 초과수익.손절률.MFE, AI 시나리오 vs 원래 시나리오 반사실"): `stock-analysis ai-measure` reads every
rem data\state\ai_selection\<M>-<session>.json and data\state\ai_selection.sqlite read-only, the lake D1 bars knowable now,
rem and commits data\lake\analysis\ai_selection_outcome\market=<M> (the whole market re-measured; an unchanged run writes no
rem generation). Measurement only - no trading path reads it; no key, no network. Usage: ai-measure.cmd KR | US
rem Its run goes to %STOCK_STATE_DIR%\health\jobs\ai_measure.<KR|US>.json (job_run.v1, the status board, E14); its lines
rem to C:\stock\logs\ai-measure-<M>.log, the exit code to C:\stock\logs\data-job-exits.log as data-job.cmd does:
rem 0 done, 1 usage, 2 an input did not read, 3 the lake refused the commit.
setlocal
set REPO=C:\Users\ddolm\orca\stockbot-v3
set PYTHONUTF8=1
if not defined STOCK_STATE_DIR set STOCK_STATE_DIR=C:\stock\state
set M=%~1
if /I not "%M%"=="KR" if /I not "%M%"=="US" (
  >> "C:\stock\logs\data-job-exits.log" echo %date% %time% +09:00 ai_measure %M% exit=2 bad-market
  exit /b 2
)
cd /d %REPO%
"C:\stock\venv-desk\Scripts\python.exe" "%REPO%\scripts\ops\data_jobs\_job_run.py" start ai_measure --market %M%
"C:\stock\bin\stock-analysis.exe" ai-measure --market %M% --data-root "%REPO%\data" --mode commit >> "C:\stock\logs\ai-measure-%M%.log" 2>&1
set RC=%ERRORLEVEL%
"C:\stock\venv-desk\Scripts\python.exe" "%REPO%\scripts\ops\data_jobs\_job_run.py" end %RC% ai_measure --market %M%
>> "C:\stock\logs\data-job-exits.log" echo %date% %time% +09:00 ai_measure --market %M% exit=%RC%
exit /b %RC%
