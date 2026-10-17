@echo off
rem Company-analysis scores (horizon scores, sleeves, metric verdicts, financial comparison) of every
rem stored analysis of both markets laid over stage 1 - the Rust stock-analysis scores
rem (score_formulas::batch). The Python data job analysis_scores.py is retired (memory inventory #7
rem stage 2): this replaces data-job.cmd analysis_scores in the task STOCK Ref analysis_scores (every
rem 30 minutes; an unchanged market reads nothing - data\state\analysis_scores\<M>.batch_key.json).
rem Log: data\state\logs\analysis_scores\ALL-<UTC date>.log. Copy to C:\stock\bin\analysis-scores.cmd; a task
rem runs it as  C:\stock\bin\stock-launch.exe C:\stock\bin\analysis-scores.cmd
rem Usage: analysis-scores.cmd [--force] [--markets KR] [--mode dry-run] [--symbols "A,B"]
rem   (quote a comma list: cmd splits an unquoted argument at its commas). Later flags override the defaults below.
rem Exit = the job's: 0 done, 3 a document, bucket or stage-1 read failed, 4 a lake write failed;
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
"C:\stock\bin\stock-analysis.exe" scores --markets KR,US --data-root "%REPO%\data" --mode commit %ARGS%
set RC=%ERRORLEVEL%
>> "C:\stock\logs\data-job-exits.log" echo %date% %time% +09:00 analysis_scores%ARGS% exit=%RC%
exit /b %RC%
