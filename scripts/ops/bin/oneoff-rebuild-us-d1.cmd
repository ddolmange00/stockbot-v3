@echo off
rem One-off (T4.11, docs\research\2026-10-18-us-d1-rebuild.md): rebuild the Yahoo-only US D1 keys from KIS raw prints
rem (HHDFS76240000 MODP=0) into a private stage lake and write the parity report. Nothing is written to the live lake;
rem the switch is the separate oneoff-rebuild-us-d1-switch.cmd, run after the lead has read the report.
rem Steps, each stopping the task on a non-zero exit (rerunning the task resumes where it stopped):
rem   probe   1 KIS call (AAPL NAS, BYMD 2016-09-06). 6 = KIS has no rows that far back: nothing is fetched.
rem   plan    read-only month scan of the live lake (Yahoo-top keys per instrument + roster exchange).
rem   fetch   about 82k KIS calls; key slots 1 (KIS_QUOTE_*) and 2 (KIS_QUOTE_2_*, used only when the file has it).
rem           4 = partial (memory floor 2.5 GB or per-symbol call failures): rerun, done symbols are not called.
rem   stage   chunks -> stage lake, one generation per month.
rem   parity  both kernel views (live, stage with the live ledger copied), report under data\state\us_d1_rebuild\parity\.
rem   confirm 2 KIS calls for the NVDA 10:1 check + 1 per LEDGER_GAP. 7 = KIS MODP=1 does not show that split.
rem Run outside the US regular session (key 1's per-second limit is shared with the runner's REST quotes).
rem Credentials: env\trade.env by name only (py-module.cmd passes the path); no value is printed or stored.
rem Logs: data\state\logs\rebuild_us_d1\US-<date>.log. Copy to C:\stock\bin\, run through a one-off task, delete it.
set REBUILD=--lake-root data\lake\canonical --state-dir data\state
call C:\stock\bin\py-module.cmd scripts.ops.rebuild_us_d1 --phase probe %REBUILD%
if errorlevel 1 exit /b %ERRORLEVEL%
call C:\stock\bin\py-module.cmd scripts.ops.rebuild_us_d1 --phase plan %REBUILD%
if errorlevel 1 exit /b %ERRORLEVEL%
call C:\stock\bin\py-module.cmd scripts.ops.rebuild_us_d1 --phase fetch %REBUILD% --key-slot 1 --key-slot 2
if errorlevel 1 exit /b %ERRORLEVEL%
call C:\stock\bin\py-module.cmd scripts.ops.rebuild_us_d1 --phase stage %REBUILD%
if errorlevel 1 exit /b %ERRORLEVEL%
call C:\stock\bin\py-module.cmd scripts.ops.rebuild_us_d1 --phase parity %REBUILD%
if errorlevel 1 exit /b %ERRORLEVEL%
call C:\stock\bin\py-module.cmd scripts.ops.rebuild_us_d1 --phase confirm %REBUILD%
exit /b %ERRORLEVEL%
