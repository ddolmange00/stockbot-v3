@echo off
rem KR sector indexes (owner decision 12, 2026-10-13): the 46 KIS sector indexes of the atlas KR sectors
rem (python\stockbot_io\universe\kr_sector_indexes.v1.json, KOSPI 00xx / KOSDAQ 10xx) as lake D1 bars, through
rem ingest_benchmarks --reference-index - the KOSPI benchmark's KIS index daily path. The runner reads them through
rem regime_basis.v1.json markets.KR.sector_indexes (rust\stock-host\src\composition\derive_sector.rs).
rem Daily: after 18:30 KST (the official close; right after 15:30 the KIS index bar is the pre-auction value), the
rem default 5-session window records a later official value as a same-source revision.
rem History once: kr-sector-indexes.cmd --history-sessions 300 (SMA200 and the 420-day regime window).
rem Usage: kr-sector-indexes.cmd [job arguments]. Credentials: KIS_QUOTE_* from env\trade.env only.
setlocal
set ARGS=
:collect
if "%~1"=="" goto run
set ARGS=%ARGS% %1
shift
goto collect
:run
call C:\stock\bin\data-job.cmd kr_sector_indexes --env-file env\trade.env %ARGS%
exit /b %ERRORLEVEL%
