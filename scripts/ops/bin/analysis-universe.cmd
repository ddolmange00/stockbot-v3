@echo off
rem Stage-1 analysis of every listed instrument of one market (lake Parquet + Rust stock-analysis).
rem Usage: analysis-universe.cmd KR|US [extra args, e.g. --sec-limit 7000]
rem KR after the evening KR D1 ingest, US after the US D1 ingest (scheduled tasks STOCK Analysis universe *).
setlocal
set MKT=%1
shift
set ARGS=
:collect
if "%~1"=="" goto run
set ARGS=%ARGS% %1
shift
goto collect
:run
call C:\stock\bin\data-job.cmd analysis_universe --market %MKT% --env-file env\trade.env --compute-bin C:\stock\bin\stock-analysis.exe %ARGS%
exit /b %ERRORLEVEL%
