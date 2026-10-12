@echo off
rem One-off (lead 46, 2026-10-12, after the Shadow boot): the briefing memo's section 8 probes - KIS industry-index
rem quotes for the atlas KR fields' 46 codes (FHPUP02100000, plus one FHPUP02140000 call) and 3 calls of the 30-code
rem multi-price (FHKST11300006). About 50 read-only quote calls at 5/s; nothing is written to the lake or a store.
rem Credentials: the data jobs' producer view of env\trade.env (trading names dropped, KIS_QUOTE_* kept); no value is
rem printed. Results: data\state\logs\probe_sector_intraday\<UTC stamp>.jsonl and the job log beside it.
rem Copy to C:\stock\bin\ and run through the one-off task; exit 0 = every call answered, 2 = a call failed (see jsonl).
call C:\stock\bin\data-job.cmd probe_sector_intraday --part both
exit /b %ERRORLEVEL%
