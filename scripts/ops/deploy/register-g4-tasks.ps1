<#
.SYNOPSIS
  G4 install (2026-10-19): the scheduled tasks of the G4 runbook 8-5 that deploy-20261006.ps1 does not own - the
  new data tasks and the action changes. Run as the account that owns the \STOCK\ tasks (the runtime's, -RuntimeSid):
    powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\ddolm\orca\stockbot-v3\scripts\ops\deploy\register-g4-tasks.ps1
        the default: a dry run - every task it would create or change (action, trigger, principal, settings,
        readiness); nothing is created, changed, archived or logged
    ... -Apply                                  create / update / change what is ready
    ... -Apply -Only us_filings,kr_filings       only these (keys or task names; a comma list is split here)
    ... -Rollback C:\stock\bin\archive-g4-tasks-<stamp> [-Apply]
                                                re-register the archived XML, delete the tasks that run created

.DESCRIPTION
  Source: docs/research/handoff-20261018/g4-runbook.md 8-5 (the owner-approved list) and the 6e-lead lines it cites
  (handoff-20261014/6e-lead.md, "6E:n" below).

  Every new task is what every \STOCK\ data task is (their XML read 2026-10-19): \STOCK\, one action
  C:\stock\bin\stock-launch.exe C:\stock\bin\<wrapper> <args> (no window; the wrapper's exit is the task result),
  the runtime's account Interactive (InteractiveToken) and Limited, MultipleInstances IgnoreNew, StartWhenAvailable,
  the default battery and idle settings, no Hidden flag. Its execution limit is the sum of the job's own step
  timeouts (plus its lock wait) rounded up, so the job's own timeout stops a step and commits first. Times are KST
  as the runbook gives them; KR jobs Mon-Fri and US jobs Tue-Sat where the runbook says so (weekly triggers, as the
  existing KR / US tasks - the job reads its own calendar on a holiday), otherwise daily. A trigger's first start is
  its next occurrence after the run, so StartWhenAvailable never fires one at registration.

  New (key - task - trigger - action after C:\stock\bin\stock-launch.exe):
    m1_kr_recheck          STOCK Ingest M1 KR recheck               Mon-Fri 09:35  minute-kr-recheck.cmd (6E:169)
    us_filings             STOCK Data open_data us_filings          Tue-Sat 16:00  data-job.cmd open_data --phase us_filings (6E:161; runbook 19:10)
    kr_filings             STOCK Data open_data kr_filings          daily   19:55  ... --phase kr_filings (19:40 = dart_ds005's DART key)
    us_treasury            STOCK Data open_data us_treasury         Tue-Sat 07:20  ... --phase us_treasury (6E:151)
    us_macro               STOCK Data open_data us_macro            daily   07:25  ... --phase us_macro (us_fred withdrawn)
    us_official            STOCK Data open_data us_official         daily   06:40  ... --phase us_official (6E:199)
    us_13f                 STOCK Data open_data us_13f              Sun     12:00  ... --phase us_13f (6E:202; runbook 05:30)
    us_ftd                 STOCK Data open_data us_ftd              Sun     14:30  ... --phase us_ftd (6E:202; runbook 06:30)
    sec_filings_us         STOCK Data runner_inputs sec_filings_us  Tue-Sat 10:00  data-job.cmd runner_inputs --phase sec_filings_us --universe data\state\us_universe
                                                                                   (runbook 09:30)
    kr_index_membership    STOCK Data kr_index_membership           Mon-Fri 18:30  data-job.cmd kr_index_membership (6E:165)
    statements_kr          STOCK Data statements KR                 Mon-Fri 20:20  data-job.cmd statements --market KR --env-file env\trade.env --max-calls 2500
    statements_kr_weekend  STOCK Data statements KR weekend         Sat,Sun 20:20  ... --max-calls 12000 (6E:195: daily 20:20, 8,000 - split for the DART budget)
    statements_us          STOCK Data statements US                 daily   06:45  data-job.cmd statements --market US --env-file env\trade.env (runbook 06:00)
    ownership_kr / _us     STOCK Data ownership KR / US             daily 18:20 / 07:30  data-job.cmd ownership --market KR|US --env-file env\trade.env + the runner pair
                                                                                   (6E:191; KR adds --max-calls 300 - per fetch verb, 4 verbs)
    business_reports_kr/_us STOCK Data business_reports KR / US     daily 19:00 / 08:30  data-job.cmd business_reports --market KR|US --env-file env\trade.env (6E:108, 192)
    finnhub                STOCK Data finnhub                       daily   07:00  data-job.cmd finnhub --env-file env\trade.env + the runner pair
                                                                                   (6E:188; the job caps its deadline at 08:25 KST; owner 2026-10-28: stays at 07:00)
    grade_inputs_kr        STOCK Data grade_inputs KR               Mon-Fri 07:40  data-job.cmd grade_inputs --market KR --runtime-state C:/stock/state
                                                                                   --env-file env\trade.env --deadline-kst 08:12 (owner 2026-10-28)
    grade_inputs_us        STOCK Data grade_inputs US               Mon-Fri 22:00  ... --market US ... --deadline-after-min 20 (08:00 ET of the session: EtAt and
                                                                                   us_task_clock.py, 21:00 KST under EDT; Tue-Sat until 11-03)
    mover_capture_kr / _us STOCK Data mover_capture KR / US         daily 19:10 / 08:10  data-job.cmd mover_capture --market KR|US (6E:111)
    open_gap_forecast      STOCK Data open_gap_forecast             Mon-Fri 07:40  data-job.cmd open_gap_forecast (FIX-1025, owner 2026-10-25)
    kr_sector_indexes      STOCK Ingest D1 KR sector indexes        Mon-Fri 18:45  kr-sector-indexes.cmd (6E:112: "after 18:30")
    credit_balance         STOCK Data credit_balance KR             Mon-Fri 17:40  credit-balance.cmd (stock-stream --credit-daily, 6E:190)
    kis_consensus          STOCK Data kis_consensus KR              daily   18:10  kis-consensus.cmd (both KIS TRs, then stock-analysis
                                                                                   consensus --market KR --mode commit, 6E:188, 194)
    kis_etf_holdings       STOCK Data kis_etf_holdings KR           Mon-Fri 18:40  kis-etf-holdings.cmd (6E:203)
    kr_daily_match         STOCK Data kr_daily_match KR             Mon-Fri 18:50  data-job.cmd kr_daily_match --env-file env\trade.env (DESK-1101-RUN P1-6(a):
                                                                                   evening KIS KRX-only daily vs the next morning's official D1; a check only)
    ai_select_kr_am        STOCK AI select KR morning               Mon-Fri 08:33  ai-select.cmd KR (the KR selection, once before the session - owner
                                                                                   2026-11-03: no 21:30 run; 'STOCK AI select KR' stays Disabled, not this script's;
                                                                                   08:33 after the 08:15 D1 and the main scan, OVERHAUL-1103 O-6)
    ai_select_us           STOCK AI select US                       Mon-Fri 22:06  ai-select.cmd US (08:06 ET of the session, EtAt and us_task_clock.py; Tue-Sat until 11-03)
    ai_measure_kr / _us    STOCK Data ai_measure KR / US            daily 19:20 / 08:20  ai-measure.cmd KR|US (DESK-1101-RUN P1-9: the AI verdicts'
                                                                                   3/5/10-session outcome after each market's D1 commit; measurement only)
    ir_notices             STOCK Data ir_notices KR                 daily 08:00 and 19:00  ir-notices.cmd (6E:208)
  The runner pair = --runtime-state C:/stock/state --shadow-config C:/stock/deploy/shadow_config.json. The four
  wrappers above (scripts\ops\bin\*.cmd) take the collector's env file and token cache (stockctl.toml [collector]).

  Changed - the action's arguments only (trigger, settings, principal and Enabled state as they are; refused when
  the arguments are neither the old nor the new ones - somebody else changed the task):
    analysis_scores        STOCK Ref analysis_scores             data-job.cmd analysis_scores -> analysis-scores.cmd (6E:160)
    owner_requests         STOCK Data owner_requests             data-job.cmd owner_requests -> owner-requests.cmd: one action swap
                                                                 = the Python job off and the Rust one on in the same step (6E:204)
    us_av_est              STOCK Data open_data us_av_est        + the runner pair (6E:211)
    sem_calendar           STOCK Sem calendar                    + the runner pair (6E:184, 211; it stays Disabled - LLM jobs off)
    us_daily_standing      STOCK Data us_identity standing apply + --analysis-lake data\lake\analysis --kis-dictionary
                                                                 data\state\symbol_dictionary.json (T4.12 3, 6E:163)
    dart_annual_backfill   STOCK Data dart_annual_backfill       --daily-cap 9000 -> 200 (the DART budget below; not a runbook line)
    dart_ds005             STOCK Data kr_events dart_ds005       + --max-calls 1000 (the DART budget below; not a runbook line)

  Budgets (lead 2026-10-19: DART at most 20,000 calls a KST day with 10 % headroom; no two SEC batch jobs at once).
  DART - the cap each run can spend (measured where a job has none), a day:
      Mon-Fri: dart_annual_backfill 200 (finished 10-18: 15,778 done, 0 pending; a strict subset of statements KR - the
               same fnlttSinglAcntAll reports under the same provider_cache key financial_<corp>_<year>_11011_<CFS|OFS>)
               + company_analysis KR 4,200 (14 x --daily-budget 300) + ir_notices 400 + Own KR ~300 (measured <= 105 a
               run, no cap) + disclosures_kr 4,000 (with Shadow, its --daily-cap default) + ownership KR 1,200
               + business_reports KR 600 + ACC inputs KR ~100 (measured <= 56) + dart_ds005 1,000 (+ its few list
               pages) + kr_filings 3,000 (dart-filings' default; open_data.py passes no --max-calls) + statements KR
               2,500 = 17,510 (12 % left for analysis_requests).
      Sat, Sun: 200 + 400 + 1,200 + 600 + 3,000 + statements KR weekend 12,000 = 17,400 (the Mon-Fri users are off).
  SEC - 10 requests/s for the host. The Rust stock-filings readers and the legacy sec_edgar_client share one
      cross-process pace (%TEMP%\stockbot-sec-edgar-user, 100 ms): two of them at once is slower, not faster. The
      stockbot_io SecClient (ACC inputs US, Own US, the 8-K poller: sec_filings_us, disclosures_us) paces only itself
      (0.12 s): a Python reader beside any other is over the limit. So: us_filings 16:00 (its first runs take 40-70
      min; 19:10 ran into ACC inputs US, 19:30-~19:56, 5,091 calls); statements US 06:45 (after company_analysis US
      05:40, measured 42-58 min); sec_filings_us 10:00 (after business_reports US 08:30); us_13f Sun 12:00 and us_ftd
      Sun 14:30 (the empty Sunday window between Own US 11:30 and 21:00). Left: us_nport Sun 05:00 beside
      company_analysis US 05:40 on a new quarter (both share the pace), and the 300 s poll disclosures_us
      (Mon-Sat 18:00-08:00 with Shadow) beside every overnight SEC job - only putting SecClient on the shared pace
      file fixes that, not a time.

  Not here, on purpose: what deploy-20261006.ps1 owns (desk_collect, desk_sections, surface_refresh, the watchdog, the
  step m runner inputs - disclosures_us among them -, stack-boot, US universe monthly, the live / paper execd tasks
  and their password prompt); STOCK Data k1_naver_purge (its definition stays; only daily.ps1 changes, 8-4); the
  tasks kept Disabled (us_cboe, us_shint, short_volume US, massive_ca, us_identity lists, market_context US cnn,
  open_gap capture); us_regsho (not registered, 6E:155); and the runbook lines with nothing to schedule here -
  listed at the end of every run, with the wrappers to copy into C:\stock\bin.

  Readiness: each entry names what it runs - the wrapper in C:\stock\bin (byte-equal to the repository's
  scripts\ops\bin copy: an old copy is worse than none), the job file under the repository C:\stock\bin\data-job.cmd
  runs (REPO=), the release's binaries (a byte marker only this release's build holds) and the stockcore wheel where
  the runbook says so. -Apply refuses an entry that is not ready, by name (exit 2), and does the rest: run it after
  deploy step f (binaries, wheel), 8-0 (the main tree at the release) and 8-4 (the hand copies; every run prints the
  wrappers to copy and their state) - before that a registered task would fail at every run. What a byte check cannot
  see is printed as a note on the entry (e.g. a name an env file must hold - env files are never read here).

  Idempotent: an entry already as specified is left alone; a new task found different is rewritten to the
  specification with its Enabled state kept. Every existing task is exported to -ArchiveDir before it is changed;
  manifest.json there lists what the run created and archived. Never: run, end, enable or disable a task (a
  disabled task stays disabled), prompt for a password, read an env or secret file (env files are named by path only).

  Elevation: the \STOCK\ folder and its data tasks are owned by the runtime's account, RunLevel Limited - no elevation
  is needed. -Apply refuses an unelevated run only when a target task is owned by another account or runs Highest.
  From an elevated shell the new tasks are owned by Administrators (this account unelevated may then only read them).
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [switch]$Apply,
    [string[]]$Only = @(),
    [string]$Repo = 'C:\Users\ddolm\orca\stockbot-v3',
    [string]$Bin = 'C:\stock\bin',
    [string]$Wheel = 'C:\stock\venv-desk\Lib\site-packages\stockcore\stockcore.pyd',
    [string]$RuntimeSid = 'S-1-5-21-1367474777-677569335-3138092759-1001',
    [string]$ArchiveDir = '',
    [string]$Rollback = ''
)
$ErrorActionPreference = 'Stop'
$script:Ps = $PSCmdlet
if (-not $Apply) { $WhatIfPreference = $true }
$Dry = [bool]$WhatIfPreference
$Stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
if (-not $ArchiveDir) { $ArchiveDir = Join-Path $Bin "archive-g4-tasks-$Stamp" }
$TaskPath = '\STOCK\'
$Launcher = Join-Path $Bin 'stock-launch.exe'
$DataJob = Join-Path $Bin 'data-job.cmd'
$Jobs = Join-Path $Repo 'scripts\ops\data_jobs'
$LogFile = "C:\stock\logs\register-g4-tasks-$Stamp.log"
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)
# The runner's state and deployment file, as desk_sections and company_analysis pass them.
$Pair = '--runtime-state C:/stock/state --shadow-config C:/stock/deploy/shadow_config.json'
# The data jobs' credential file (named loading, trading names dropped - the DART / SEC jobs and the existing
# dart_annual_backfill / symbol_dictionary tasks pass the same file). Named by path only; never read here.
$EnvArg = '--env-file env\trade.env'
$MonFri = @('Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday')
$TueSat = @('Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday')
$Sunday = @('Sunday')
$EveryDay = @()
# The KST HH:mm of an America/New_York morning time for the next 24 hours (us_task_clock.py's rule: KST - New York
# = 13 h under EDT, 14 h under EST). A task anchored there is registered at its place in the season of the run;
# us_task_clock.py moves it at a DST change. Only a time that stays on the same calendar day in KST (ET before 10:00)
# - the weekdays are then the same in both zones (DESK-1101-RUN P1-6, 11-03: 21:00 / 22:06 KST Tue-Sat were the ET
# mornings of Tuesday-Saturday, so the Monday US session had no grade fill and no AI run).
function EtAt([string]$Et) {
    $ny = [System.TimeZoneInfo]::FindSystemTimeZoneById('Eastern Standard Time')
    $behind = 9 - $ny.GetUtcOffset([DateTime]::UtcNow.AddHours(24)).TotalHours
    $t = [datetime]::ParseExact($Et, 'HH:mm', [System.Globalization.CultureInfo]::InvariantCulture)
    $kst = $t.AddHours($behind)
    if ($kst.Date -ne $t.Date) { throw "EtAt $Et crosses midnight in KST - its weekdays would differ" }
    return $kst.ToString('HH:mm')
}

function Say([string]$Line) {
    Write-Host $Line
    if (-not $Dry) { [System.IO.File]::AppendAllText($LogFile, $Line + "`r`n", $Utf8NoBom) }
}
function Invoke-Change([string]$What, [scriptblock]$Action) {
    if ($script:Ps.ShouldProcess($What)) { & $Action }
}

# --- rollback ---------------------------------------------------------------------------------------------------
if ($Rollback) {
    $manifestFile = Join-Path $Rollback 'manifest.json'
    if (-not (Test-Path -LiteralPath $manifestFile)) { throw "no manifest.json in $Rollback" }
    $m = Get-Content -Raw -LiteralPath $manifestFile | ConvertFrom-Json
    $all = @($m.created) + @($m.archived | ForEach-Object { $_.name })
    foreach ($n in @($all | Where-Object { $_ })) {
        $t = Get-ScheduledTask -TaskPath $TaskPath -TaskName $n -ErrorAction SilentlyContinue
        if ($t -and [string]$t.State -eq 'Running') { throw "$n is running now - roll back when it is not" }
    }
    foreach ($n in @($m.created | Where-Object { $_ })) {
        if (Get-ScheduledTask -TaskPath $TaskPath -TaskName $n -ErrorAction SilentlyContinue) {
            Invoke-Change "delete $TaskPath$n (created by $($m.stamp))" { Unregister-ScheduledTask -TaskPath $TaskPath -TaskName $n -Confirm:$false }
        } else { Write-Host "already absent: $n" }
    }
    foreach ($a in @($m.archived | Where-Object { $_ })) {
        $xml = Join-Path $Rollback $a.file
        Invoke-Change "re-register $TaskPath$($a.name) from $xml (was $($a.state))" {
            Register-ScheduledTask -TaskPath $TaskPath -TaskName $a.name -Xml ([System.IO.File]::ReadAllText($xml)) -Force | Out-Null
            $t = Get-ScheduledTask -TaskPath $TaskPath -TaskName $a.name
            Write-Host ("restored  {0}: {1} {2} ({3})" -f $a.name, $t.Actions[0].Execute, $t.Actions[0].Arguments, $t.State)
        }
    }
    return
}

# --- what each entry needs --------------------------------------------------------------------------------------
function Need([string]$Path, [string]$Why, [string]$Marker = '', [string]$SameAs = '') {
    [pscustomobject]@{ Path = $Path; Why = $Why; Marker = $Marker; SameAs = $SameAs }
}
# A wrapper the task runs: in C:\stock\bin and byte-equal to the repository's scripts\ops\bin copy (8-4).
function WrapperNeed([string]$Name, [string]$Why = 'the wrapper (runbook 8-4 copy)') {
    Need (Join-Path $Bin $Name) $Why '' (Join-Path $Repo "scripts\ops\bin\$Name")
}
function JobNeed([string]$Job, [string]$Marker = '') {
    Need (Join-Path $Jobs "$Job.py") "the job C:\stock\bin\data-job.cmd runs (the main tree at the release, 8-0)" $Marker
}
$NeedLauncher = Need $Launcher 'the launcher every \STOCK\ task runs'
$NeedDataJob = Need $DataJob 'the data-job wrapper'
$NeedFilings = Need (Join-Path $Bin 'stock-filings.exe') 'stock-filings.exe (runbook 0-3: not in the deploy $Exes - add it, or copy it in 8-4)'
$NeedAnalysis = Need (Join-Path $Bin 'stock-analysis.exe') "this release's stock-analysis.exe (deploy step f)" 'risk-factors'
$NeedSurface = Need (Join-Path $Bin 'stock-surface.exe') "this release's stock-surface.exe (deploy step f; interest-symbols)" 'interest-symbols'
function FilingsNeed([string]$Verb) {
    Need (Join-Path $Bin 'stock-filings.exe') "stock-filings.exe with $Verb (runbook 0-3)" $Verb
}
# sec-form4 and sec-10k read SEC_USER_AGENT from the env file alone until ab0f48ab0 (2026-10-19), which gave them the
# other SEC readers' fallback to the process environment (sec_user_agent()); the data jobs' logs of 2026-10-17 load
# that name from the process environment, none from env\trade.env. A build cannot be told from the bytes (no new
# string) and the env file is never read here - a note.
$SecAgentNote = 'needs stock-filings.exe built from ab0f48ab0 or later: an older build''s sec-form4 / sec-10k read SEC_USER_AGENT from env\trade.env only, and the 10-17 logs show the name only in the process environment - it would exit SEC_USER_AGENT_MISSING'
function WheelNeed([string]$Marker) {
    Need $Wheel "this release's stockcore wheel in venv-desk (deploy step f)" $Marker
}

function NewTask([string]$Key, [string]$Name, [string]$Arguments, [string[]]$Days, [string[]]$At, [string]$Limit,
                 [string]$What, [object[]]$Needs, [string]$Note = '') {
    [pscustomobject]@{
        Kind = 'new'; Key = $Key; Name = $Name; Execute = $Launcher; Arguments = $Arguments; Days = @($Days)
        At = @($At); Limit = [System.Xml.XmlConvert]::ToString([System.Xml.XmlConvert]::ToTimeSpan($Limit))
        Description = "Desk data job (no trading authority), G4 2026-10-19 (register-g4-tasks.ps1) - $What"
        Needs = @($NeedLauncher) + @($Needs); Note = $Note
    }
}
function ChangeTask([string]$Key, [string]$Name, [string]$Execute, [string]$From, [string]$To, [object[]]$Needs, [string]$Note = '') {
    [pscustomobject]@{ Kind = 'change'; Key = $Key; Name = $Name; Execute = $Execute; From = $From; To = $To; Note = $Note; Needs = @($Needs) }
}
function OpenData([string]$Key, [string]$Phase, [string[]]$Days, [string]$At, [string]$Limit, [string]$What) {
    NewTask $Key "STOCK Data open_data $Phase" "$DataJob open_data --phase $Phase" $Days @($At) $Limit $What `
        @($NeedDataJob, (JobNeed 'open_data' "`"$Phase`""), $NeedFilings)
}

$StandingBase = '/c cd /d C:\Users\ddolm\orca\stockbot-v3 && C:\stock\bin\stock-migrate.exe symbols us-daily --standing --archive data\state\us_identity\archive --lists-dir data\state\us_identity\lists --lake-root data\lake\canonical --daily-dir data\state\symbol_master\us_daily --universe-dir data\state\us_universe --standing-approval C:\stock\state\approvals\us-daily-standing.txt'
$StandingLog = ' >> C:\stock\logs\us-daily-standing.log 2>&1'

# Limits: the job's own step timeouts summed (open_data: its 900 s lock wait + the phase's stock-filings timeout;
# statements 7200 + 1800; business_reports 7200 + 3 x 1800; ownership 300 + fetch verbs x 3600 + produce verbs x 1800;
# finnhub 300 + 2 x 5400 + 1800; mover_capture 3 sessions x 1800), rounded up.
$Specs = @(
    (NewTask 'm1_kr_recheck' 'STOCK Ingest M1 KR recheck' (Join-Path $Bin 'minute-kr-recheck.cmd') $MonFri @('09:35') 'PT1H' `
        'KR minute days the evening ingest deferred or left incomplete, judged again at the next session 09:35 (RECHECK_MISSED exit 4 when it does not run)' `
        @((WrapperNeed 'minute-kr-recheck.cmd'),
          (Need (Join-Path $Bin 'py-module.cmd') 'the py-module wrapper'),
          (Need (Join-Path $Repo 'scripts\ops\backfill_minute_bars.py') 'the minute ingest at the release (8-0)' '--recheck-incomplete'),
          (WheelNeed 'symbol_listing_states'))),
    (OpenData 'us_filings' 'us_filings' $TueSat '16:00' 'PT1H50M' 'SEC submissions of every US filer -> analysis sec_filings.v1 / sec_filers.v1 (85 min self-stop)'),
    (OpenData 'kr_filings' 'kr_filings' $EveryDay '19:55' 'PT1H20M' 'OpenDART filing list -> analysis dart_filings.v1 (19:55: 19:40 is dart_ds005 on the same DART key)'),
    (OpenData 'us_treasury' 'us_treasury' $TueSat '07:20' 'PT30M' 'U.S. Treasury par yield curve, 13 tenors -> features MKT:US'),
    (OpenData 'us_macro' 'us_macro' $EveryDay '07:25' 'PT30M' 'Fed H.10 dollar indices and FX, EIA WTI / Brent -> features MKT:US (no FRED)'),
    (OpenData 'us_official' 'us_official' $EveryDay '06:40' 'PT50M' 'ClinicalTrials.gov, openFDA, USAspending of the US analysis coverage, a week apart per ticker (the producer spaces it)'),
    (OpenData 'us_13f' 'us_13f' $Sunday '12:00' 'PT2H20M' 'SEC Form 13F windows the analysis lake lacks'),
    (OpenData 'us_ftd' 'us_ftd' $Sunday '14:30' 'PT50M' 'SEC fails-to-deliver half months the analysis lake lacks'),
    (NewTask 'sec_filings_us' 'STOCK Data runner_inputs sec_filings_us' "$DataJob runner_inputs --phase sec_filings_us --universe data\state\us_universe" $TueSat @('10:00') 'PT1H' `
        'SEC 8-K/10-K/10-Q/4 of every US universe filer, last 100 days (the record the hot-demand poll never builds)' `
        @($NeedDataJob, (JobNeed 'runner_inputs' '"sec_filings_us"'),
          (Need (Join-Path $Repo 'python\stockbot_io\jobs\poll_adverse_disclosures.py') "the release's 8-K poller (its --universe takes the versions folder, 8-0)" 'versions folder'),
          (WheelNeed 'sec_fetch_receipts'),
          (Need (Join-Path $Repo 'data\state\us_universe') 'the US universe versions folder'))),
    (NewTask 'kr_index_membership' 'STOCK Data kr_index_membership' "$DataJob kr_index_membership" $MonFri @('18:30') 'PT30M' `
        'KOSPI200 / KOSDAQ150 constituents from the KIS masters -> relations kis_master_index (keyless)' `
        @($NeedDataJob, (JobNeed 'kr_index_membership'), (WheelNeed 'rows_snapshot_commit')) `
        'first: data-job.cmd kr_index_membership --dry-run once - counts 201 / 150, non_stock_flagged 0 (6E:165, runbook D14)'),
    (NewTask 'statements_kr' 'STOCK Data statements KR' "$DataJob statements --market KR $EnvArg --max-calls 2500" $MonFri @('20:20') 'PT2H40M' `
        'OpenDART full statements (dart-statements, 2,500 calls on a weekday - the DART budget) -> statements.v1' @($NeedDataJob, (JobNeed 'statements'), $NeedFilings, $NeedAnalysis)),
    (NewTask 'statements_kr_weekend' 'STOCK Data statements KR weekend' "$DataJob statements --market KR $EnvArg --max-calls 12000" @('Saturday', 'Sunday') @('20:20') 'PT2H40M' `
        'OpenDART full statements (dart-statements, 12,000 calls on Sat / Sun, when the weekday DART users are off) -> statements.v1' @($NeedDataJob, (JobNeed 'statements'), $NeedFilings, $NeedAnalysis)),
    (NewTask 'statements_us' 'STOCK Data statements US' "$DataJob statements --market US $EnvArg" $EveryDay @('06:45') 'PT2H40M' `
        'SEC companyfacts (sec-facts, 6,000 calls) -> statements.v1, before the 07:30 ownership US SEC reads' @($NeedDataJob, (JobNeed 'statements'), $NeedFilings, $NeedAnalysis)),
    (NewTask 'ownership_kr' 'STOCK Data ownership KR' "$DataJob ownership --market KR $EnvArg $Pair --max-calls 300" $EveryDay @('18:20') 'PT5H40M' `
        'DART ownership, company, dilution, risk (300 calls each) -> ownership.v1 / dilution.v1 / risk_factors.v1 (scope = interest + stored analyses)' `
        @($NeedDataJob, (JobNeed 'ownership'), $NeedFilings, $NeedAnalysis, $NeedSurface)),
    (NewTask 'ownership_us' 'STOCK Data ownership US' "$DataJob ownership --market US $EnvArg $Pair" $EveryDay @('07:30') 'PT3H40M' `
        'SEC Form 4, 10-K Item 1A, SEC documents -> ownership.v1, sec_documents.v1 (scope = interest + stored analyses)' `
        @($NeedDataJob, (JobNeed 'ownership'), $NeedFilings, $NeedAnalysis, $NeedSurface) $SecAgentNote),
    (NewTask 'business_reports_kr' 'STOCK Data business_reports KR' "$DataJob business_reports --market KR $EnvArg" $EveryDay @('19:00') 'PT3H40M' `
        'DART business reports of every KR name (600 calls / 600 MB a run) -> relations, segments, risk_factors' @($NeedDataJob, (JobNeed 'business_reports'), $NeedFilings, $NeedAnalysis)),
    (NewTask 'business_reports_us' 'STOCK Data business_reports US' "$DataJob business_reports --market US $EnvArg" $EveryDay @('08:30') 'PT3H40M' `
        'SEC 10-K of every US filer (4,000 calls / 3,000 MB a run) -> relations, segments, risk_factors' @($NeedDataJob, (JobNeed 'business_reports'), $NeedFilings, $NeedAnalysis) `
        $SecAgentNote),
    (NewTask 'finnhub' 'STOCK Data finnhub' "$DataJob finnhub $EnvArg $Pair" $EveryDay @('07:00') 'PT3H40M' `
        'Finnhub pass + earnings (the job caps its deadline at the next KR session, 08:25 KST, reads stop 08:22) then consensus.v1 US; stays at 07:00 (owner 2026-10-28 21:1x: the evening move needs an elevated shell - not changed)' `
        @($NeedDataJob, (JobNeed 'finnhub' 'next_session_ns'), $NeedFilings, $NeedAnalysis, $NeedSurface)),
    (NewTask 'grade_inputs_kr' 'STOCK Data grade_inputs KR' "$DataJob grade_inputs --market KR --runtime-state C:/stock/state $EnvArg --deadline-kst 08:12" $MonFri @('07:40') 'PT2H10M' `
        'stock grade inputs of the KR survivors (candidate_day A/B + held): Naver news (K1 prune first) and DART statements of the names that lack them, then their grade records (data\state\grade_inputs\KR-<date>.records.json) before the 08:30 order pass; owner 2026-10-28' `
        @($NeedDataJob, (JobNeed 'grade_inputs' 'DART_STATEMENTS'),
          (Need (Join-Path $Bin 'stock-analysis.exe') "this release's stock-analysis.exe (grade-inputs, deploy step f)" 'grade_records.v1'),
          (Need (Join-Path $Bin 'stock-filings.exe') 'stock-filings.exe with dart-statements --grade-fill' '--grade-fill'),
          (Need (Join-Path $Bin 'stock-surface.exe') 'stock-surface.exe with kr-company-news --grade-fill' '--grade-fill')) `
        'env\trade.env must hold DART_API_KEY, NAVER_CLIENT_ID, NAVER_CLIENT_SECRET (nothing here reads it); the morning chain step 5b refreshes the records on the S-1 board'),
    (NewTask 'grade_inputs_us' 'STOCK Data grade_inputs US' "$DataJob grade_inputs --market US --runtime-state C:/stock/state $EnvArg --deadline-after-min 20" $MonFri @((EtAt '08:00')) 'PT2H10M' `
        'stock grade inputs of the US survivors: Finnhub earnings and news of the names that lack them, consensus, then their grade records (data\state\grade_inputs\US-<date>.records.json) - 08:00 ET of the session (Mon-Fri ET = Mon-Fri KST; registered at the current season''s KST place, us_task_clock.py moves it with New York), after the US story run is readable, before the order pass; a US holiday asks nothing (US_NOT_A_SESSION_DAY)' `
        @($NeedDataJob, (JobNeed 'grade_inputs' 'DART_STATEMENTS'),
          (Need (Join-Path $Bin 'stock-analysis.exe') "this release's stock-analysis.exe (grade-inputs, deploy step f)" 'grade_records.v1'),
          (Need (Join-Path $Bin 'stock-filings.exe') 'stock-filings.exe with finnhub-earnings / finnhub-pass --grade-fill' '--grade-fill')) `
        'env\trade.env must hold FINNHUB_API_KEY (nothing here reads it)'),
    (NewTask 'mover_capture_kr' 'STOCK Data mover_capture KR' "$DataJob mover_capture --market KR" $EveryDay @('19:10') 'PT1H40M' `
        'missed movers of the last 3 settled KR sessions -> analysis mover_capture (measurement only)' @($NeedDataJob, (JobNeed 'mover_capture'), $NeedAnalysis)),
    (NewTask 'mover_capture_us' 'STOCK Data mover_capture US' "$DataJob mover_capture --market US" $EveryDay @('08:10') 'PT1H40M' `
        'missed movers of the last 3 settled US sessions -> analysis mover_capture (measurement only)' @($NeedDataJob, (JobNeed 'mover_capture'), $NeedAnalysis)),
    (NewTask 'open_gap_forecast' 'STOCK Data open_gap_forecast' "$DataJob open_gap_forecast" $MonFri @('07:40') 'PT30M' `
        'KOSPI open-gap forecast from the US closes settled before 08:00 KST (walk-forward validated, OBSERVE_ONLY) -> state open_gap_forecast.json; no retry after 08:00 (later inputs are refused)' `
        @($NeedDataJob, (JobNeed 'open_gap_forecast'))),
    (NewTask 'kr_sector_indexes' 'STOCK Ingest D1 KR sector indexes' (Join-Path $Bin 'kr-sector-indexes.cmd') $MonFri @('18:45') 'PT30M' `
        'the 46 KIS sector indexes of the atlas KR sectors as lake D1 bars, last 5 sessions (after the 18:30 official close)' `
        @((WrapperNeed 'kr-sector-indexes.cmd' 'the wrapper (not in the runbook 8-4 copy list - add it)'),
          $NeedDataJob, (JobNeed 'kr_sector_indexes'))),
    (NewTask 'credit_balance' 'STOCK Data credit_balance KR' (Join-Path $Bin 'credit-balance.cmd') $MonFri @('17:40') 'PT30M' `
        'KIS credit balances of every KR instrument of the shadow config (stock-stream --credit-daily, ~2,850 calls at 8/s) -> credit_balance.v1' `
        @((WrapperNeed 'credit-balance.cmd'), (Need (Join-Path $Bin 'stock-stream.exe') "this release's stock-stream.exe (--credit-daily, deploy step f; its schema name - the flag is compared as integers, no string in the image)" 'credit_balance.v1')) `
        'a second stock-stream.exe beside the collector for ~6 min: the standalone supervisor waits 60 s before restarting its collector while it runs (standalone.rs 370-379), and deploy step c would see it as a service image - keep installs clear of 17:40'),
    (NewTask 'report_worker' 'STOCK Desk report-worker' (Join-Path $Bin 'report-worker.cmd') $EveryDay `
        @('00:00', '01:00', '02:00', '03:00', '04:00', '05:00', '06:00', '07:00', '08:00', '09:00', '10:00', '11:00',
          '12:00', '13:00', '14:00', '15:00', '16:00', '17:00', '18:00', '19:00', '20:00', '21:00', '22:00', '23:00') 'PT23H50M' `
        'the desk''s AI requests (company report, AI insight) - resident worker holding the one LLM key; hourly triggers restart it after an RSS-cap exit (IgnoreNew keeps one)' `
        @((WrapperNeed 'report-worker.cmd'),
          (Need (Join-Path $Bin 'stock-surface.exe') "this release's stock-surface.exe (report-worker, AI insight - DESK-1101 P2-3)" 'ai_insight.v1'),
          (Need (Join-Path $Repo 'config\company_report.v1.json') 'the report configuration ($10 a request, $200 a month)' 'monthly_cap_usd')) `
        'FIX-1025 E15, owner approval 2026-10-25 05h (cloud model on desk request only). env\llm.env must hold ANTHROPIC_API_KEY (the owner sets it; nothing here reads it)'),
    (NewTask 'ai_select_kr_am' 'STOCK AI select KR morning' "$(Join-Path $Bin 'ai-select.cmd') KR" $MonFri @('08:33') 'PT20M' `
        'AI final selection of the KR session, once before it (owner 2026-11-03: no 21:30 run): stock-grade S/A/B candidates reviewed by Claude after the 08:15 D1 of the session before and the main scan it starts (OVERHAUL-1103 O-6: at 08:14 the AI read the session before last) and before the 08:45 order pass (deadline 08:44 in the configuration), the verdicts in data\state\ai_selection\KR-<session>.json for the runner; reviewed keys are reused with no call' `
        @((WrapperNeed 'ai-select.cmd'),
          (Need (Join-Path $Bin 'stock-surface.exe') "this release's stock-surface.exe (ai-select)" 'ai_selection.v1'),
          (Need (Join-Path $Repo 'config\ai_selection.v1.json') 'the selection configuration ($10 a day, $200 a month)' 'daily_usd')) `
        'owner 2026-11-01 (the candidate pipeline step 4, once before the session automatically) and 2026-11-03 (one KR run, pre-open). env\llm.env must hold ANTHROPIC_API_KEY (nothing here reads it)'),
    (NewTask 'ai_select_us' 'STOCK AI select US' "$(Join-Path $Bin 'ai-select.cmd') US" $MonFri @((EtAt '08:06')) 'PT30M' `
        'AI final selection of the next US session: 08:06 ET, after the grade fill (08:00 ET, done by 08:04 - at 07:58 it saw a third to a half of the S/A the runner judges, audit 11-01) and before the runner''s US batch (65 min before the open = 08:25 ET, which judges each candidate once; deadline 08:20 ET, every call ends by it); Mon-Fri ET = Mon-Fri KST, registered at the current season''s KST place, us_task_clock.py moves it with New York; a US holiday calls nothing (AI_NOT_A_SESSION_DAY)' `
        @((WrapperNeed 'ai-select.cmd'),
          (Need (Join-Path $Bin 'stock-surface.exe') "this release's stock-surface.exe (ai-select)" 'ai_selection.v1'))),
    (NewTask 'ai_measure_kr' 'STOCK Data ai_measure KR' "$(Join-Path $Bin 'ai-measure.cmd') KR" $EveryDay @('19:20') 'PT30M' `
        'what the AI final selection''s KR verdicts were worth (DESK-1101-RUN P1-9): every data\state\ai_selection\KR-<session>.json at its open, 3/5/10 sessions on the lake D1 knowable now (after the 18:30 KR D1, beside mover_capture 19:10) -> analysis ai_selection_outcome (measurement only, no key, no network)' `
        @((WrapperNeed 'ai-measure.cmd' 'the wrapper (not in the runbook 8-4 copy list - add it)'),
          (Need (Join-Path $Bin 'stock-analysis.exe') "this release's stock-analysis.exe (ai-measure, deploy step f)" 'ai_selection_outcome'),
          (Need (Join-Path $Jobs '_job_run.py') 'the job record writer at the release (8-0)' '"ai_measure"')) `
        'first: stock-analysis ai-measure --market KR --data-root <repo>\data (dry-run, the default) once - its log line counts files, verdicts and rows'),
    (NewTask 'ai_measure_us' 'STOCK Data ai_measure US' "$(Join-Path $Bin 'ai-measure.cmd') US" $EveryDay @('08:20') 'PT30M' `
        'what the AI final selection''s US verdicts were worth: as KR, after the US final D1 (beside mover_capture US 08:10)' `
        @((WrapperNeed 'ai-measure.cmd' 'the wrapper (not in the runbook 8-4 copy list - add it)'),
          (Need (Join-Path $Bin 'stock-analysis.exe') "this release's stock-analysis.exe (ai-measure, deploy step f)" 'ai_selection_outcome'),
          (Need (Join-Path $Jobs '_job_run.py') 'the job record writer at the release (8-0)' '"ai_measure"'))),
    (NewTask 'kis_consensus' 'STOCK Data kis_consensus KR' (Join-Path $Bin 'kis-consensus.cmd') $EveryDay @('18:10') 'PT1H' `
        'KIS analysts opinions, both TRs (~5,400 calls at 5/s, ~18 min), then stock-analysis consensus --market KR --mode commit -> consensus.v1' `
        @((WrapperNeed 'kis-consensus.cmd'), (FilingsNeed 'kis-consensus'), $NeedAnalysis) `
        'shares the KIS quote key with STOCK Ref investor_flow KR close (18:10, a Python data job ~14/s): the wrapper runs at --rest-rate 5, so 5 + 14 stays under the key''s 20/s (lead 2026-10-19)'),
    (NewTask 'kis_etf_holdings' 'STOCK Data kis_etf_holdings KR' (Join-Path $Bin 'kis-etf-holdings.cmd') $MonFri @('18:40') 'PT30M' `
        'KR ETF constituents from KIS (~1,000 calls at 8/s, at most 1,500) -> the analysis lake' `
        @((WrapperNeed 'kis-etf-holdings.cmd'), (FilingsNeed 'kis-etf-holdings')) `
        'first: kis-etf-holdings.cmd --dry-run once (the ETF count); the first run''s JSON sample goes to 8f - no KR model reads the dataset until its units are confirmed (6E:203)'),
    (NewTask 'kr_daily_match' 'STOCK Data kr_daily_match KR' "$DataJob kr_daily_match $EnvArg" $MonFri @('18:50') 'PT40M' `
        'DESK-1101-RUN P1-6(a): the evening KIS KRX-only daily bars (FHKST03010100 J, raw prices, ~2,700 calls at the quote client''s pace, after the 18:00 after-hours single price) -> data\state\kr_daily_match\KIS-<session>.parquet, then stock-analysis kr-daily-match against the next morning''s KRX official D1 -> report.json (5 sessions MATCH in a row = the evidence to move the KR selection to the evening; this task moves nothing)' `
        @($NeedDataJob, (JobNeed 'kr_daily_match' 'FHKST03010100'),
          (Need (Join-Path $Bin 'stock-analysis.exe') "this release's stock-analysis.exe (kr-daily-match, deploy step f)" 'kr_daily_match.v1')) `
        'env\trade.env must hold KIS_QUOTE_* (the account-less quote key; nothing here reads it)'),
    (NewTask 'ir_notices' 'STOCK Data ir_notices KR' (Join-Path $Bin 'ir-notices.cmd') $EveryDay @('08:00', '19:00') 'PT30M' `
        'IR notices among the DART poll''s filings of the last 7 days, documents read (200 DART calls a run) -> events source=dart_ir' `
        @((WrapperNeed 'ir-notices.cmd'), (FilingsNeed 'ir-notices')) `
        'its input is the DART poll (events source=dart_list_poll, the disclosures_kr task deploy step m turns on with Shadow): before Shadow it reads nothing'),
    (ChangeTask 'analysis_scores' 'STOCK Ref analysis_scores' $Launcher "$DataJob analysis_scores" (Join-Path $Bin 'analysis-scores.cmd') `
        @((WrapperNeed 'analysis-scores.cmd'),
          (Need (Join-Path $Bin 'stock-analysis.exe') "this release's stock-analysis.exe (scores)" 'scores --markets')) `
        'first: stock-analysis scores --markets KR,US --data-root <repo>\data --mode dry-run, failed count (6E:160 3)'),
    (ChangeTask 'owner_requests' 'STOCK Data owner_requests' $Launcher "$DataJob owner_requests" (Join-Path $Bin 'owner-requests.cmd') `
        @((WrapperNeed 'owner-requests.cmd' 'the wrapper (8-4: in the same step as the new stock-surface.exe)'),
          (Need (Join-Path $Bin 'stock-surface.exe') "this release's stock-surface.exe (owner-requests)" 'owner-requests')) `
        'the .cmd fixes --notify-env-file env\trade.env: the owner settles DAILY_DIGEST_ENV_FILE first (runbook 9-6)'),
    (ChangeTask 'us_av_est' 'STOCK Data open_data us_av_est' $Launcher "$DataJob open_data --phase us_av_est" "$DataJob open_data --phase us_av_est $Pair" `
        @((JobNeed 'open_data' '--runtime-state'))),
    (ChangeTask 'sem_calendar' 'STOCK Sem calendar' $Launcher "$DataJob semantic_calendar" "$DataJob semantic_calendar $Pair" `
        @((JobNeed 'semantic_calendar' '--runtime-state')) 'stays Disabled (LLM jobs off until the owner resumes them)'),
    (ChangeTask 'us_daily_standing' 'STOCK Data us_identity standing apply' 'C:\Windows\System32\cmd.exe' "$StandingBase$StandingLog" `
        "$StandingBase --analysis-lake data\lake\analysis --kis-dictionary data\state\symbol_dictionary.json$StandingLog" `
        @((Need (Join-Path $Bin 'stock-migrate.exe') "this release's stock-migrate.exe (--kis-dictionary)" 'kis-dictionary'),
          (Need (Join-Path $Repo 'data\state\symbol_dictionary.json') 'the KIS symbol dictionary'),
          (Need (Join-Path $Repo 'data\lake\analysis') 'the analysis lake')) `
        'an existing cmd.exe task (not through stock-launch); only its arguments change'),
    (ChangeTask 'dart_annual_backfill' 'STOCK Data dart_annual_backfill' $Launcher `
        "$DataJob dart_annual_backfill --data-root data --daily-cap 9000 $EnvArg" "$DataJob dart_annual_backfill --data-root data --daily-cap 200 $EnvArg" `
        @((JobNeed 'dart_annual_backfill' '"--daily-cap"')) 'the DART budget (not a runbook line): finished on 10-18 (0 pending) and a subset of statements KR - 200 a day keeps new filers covered'),
    (ChangeTask 'dart_ds005' 'STOCK Data kr_events dart_ds005' $Launcher "$DataJob kr_events --phase dart_ds005" "$DataJob kr_events --phase dart_ds005 --max-calls 1000" `
        @((JobNeed 'kr_events' '"--max-calls"')) 'the DART budget (not a runbook line): detail calls 3,000 -> 1,000 a run (measured 89 on 10-16; the list pages are not counted)')
)

# The runbook 8-5 lines this script does not register, and why (printed at the end of every run).
$LeftOut = @(
    '--hot-demand on STOCK Ingest M1 KR / US (optional): minute-kr-daily.cmd passes no arguments, minute-us.cmd only %1 %2 - a task argument never reaches backfill_minute_bars',
    'kr-sector-indexes --history-sessions 300 and the sec_filings_us 731-day backfill (runner_inputs --phase sec_filings_us --universe data\state\us_universe --us-since-days 731, 6E:161 5): one-off runs, not schedules',
    'disclosures_us: left as it is (deploy step m enables it with Shadow) - it and sec_filings_us write the same runner input (events source=sec_edgar + sec_fetch_receipts); it is the only 300 s path for held / pending US names, sec_filings_us the daily universe-wide record beside it',
    'STOCK Data company_analysis US (existing): its new pre-fetch runs ownership.py --fetch-only (sec-form4 / sec-10k) - the same stock-filings.exe build note as ownership US (ab0f48ab0 or later)',
    'restart of the two standalone tasks, the K1 purge path (daily.ps1), its removal 3 weeks after: not task definitions here'
)
# Never touched here: the runbook's "Disabled as they are", what the deploy script owns, and the K1 purge task.
$Untouchable = @(
    'STOCK Data open_data us_cboe', 'STOCK Data open_data us_shint', 'STOCK Ref short_volume US', 'STOCK Data kr_events massive_ca',
    'STOCK Data us_identity lists', 'STOCK Data market_context US cnn', 'STOCK Ref open_gap capture', 'STOCK Data k1_naver_purge',
    'STOCK Data runner_inputs disclosures_us', 'STOCK Data runner_inputs disclosures_kr', 'STOCK Data symbol_features kr_status_hot',
    'STOCK Data desk_collect', 'STOCK Data desk_sections', 'STOCK Data surface_refresh', 'STOCK Stack watchdog',
    'STOCK US universe monthly', 'STOCK Live execd', 'STOCK Paper execd', 'STOCK Rust runner')
$RetiredTokens = @('us_regsho', 'finra', 'us_cboe', 'cboe', 'us_shint', 'massive', 'cnn', 'yahoo', 'yfinance', 'fred', 'fetch_us_identity')
foreach ($s in $Specs) {
    if ($Untouchable -contains $s.Name) { throw "internal: $($s.Name) is not this script's" }
    $text = if ($s.Kind -eq 'new') { $s.Arguments } else { $s.To }
    foreach ($tok in $RetiredTokens) { if ($text.ToLower().Contains($tok)) { throw "internal: $($s.Name) names a retired source ($tok)" } }
}

# --- -Only ------------------------------------------------------------------------------------------------------
$Only = @($Only | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
if ($Only.Count -gt 0) {
    foreach ($o in $Only) {
        if (-not ($Specs | Where-Object { $_.Key -eq $o -or $_.Name -eq $o })) {
            throw "-Only $o is not an entry here; keys: $(($Specs | ForEach-Object { $_.Key }) -join ', ')"
        }
    }
    $Specs = @($Specs | Where-Object { $Only -contains $_.Key -or $Only -contains $_.Name })
}

# --- readiness probes -------------------------------------------------------------------------------------------
$script:Probe = @{}
$Wanted = @{}
foreach ($s in $Specs) { foreach ($n in $s.Needs) { if ($n.Marker) { $Wanted[$n.Path] = @($Wanted[$n.Path]) + $n.Marker } } }
function Test-Marker([string]$Path, [string]$Marker) {
    $k = "$Path|$Marker"
    if (-not $script:Probe.ContainsKey($k)) {
        # One read per file for every marker asked of it; Latin-1 keeps one char per byte (an ordinal search of an
        # ASCII marker in a binary or a UTF-8 script).
        $text = [System.Text.Encoding]::GetEncoding(28591).GetString([System.IO.File]::ReadAllBytes($Path))
        foreach ($m in @($Wanted[$Path] | Where-Object { $_ }) + $Marker) {
            $script:Probe["$Path|$m"] = ($text.IndexOf($m, [System.StringComparison]::Ordinal) -ge 0)
        }
        $text = $null
        [System.GC]::Collect()
    }
    return $script:Probe[$k]
}
# A wrapper copy against the repository's: 'same', 'missing', 'differs from <repo copy>' or 'no repository copy yet (8-0)'.
function Get-CopyState($Need) {
    if (-not (Test-Path -LiteralPath $Need.SameAs)) { return "no repository copy yet (8-0)" }
    if (-not (Test-Path -LiteralPath $Need.Path)) { return 'missing' }
    $a = (Get-FileHash -LiteralPath $Need.Path -Algorithm SHA256).Hash
    $b = (Get-FileHash -LiteralPath $Need.SameAs -Algorithm SHA256).Hash
    if ($a -eq $b) { return 'same' }
    return "differs from $($Need.SameAs)"
}
function Get-NotReady($Spec) {
    $out = @()
    foreach ($n in $Spec.Needs) {
        if (-not (Test-Path -LiteralPath $n.Path)) { $out += "missing $($n.Path) - $($n.Why)" }
        elseif ($n.Marker -and -not (Test-Marker $n.Path $n.Marker)) { $out += "$($n.Path) has no '$($n.Marker)' - $($n.Why)" }
        elseif ($n.SameAs) {
            $state = Get-CopyState $n
            if ($state -ne 'same') { $out += "$($n.Path) $state - $($n.Why)" }
        }
    }
    return $out
}

# --- principals, triggers, settings -----------------------------------------------------------------------------
$DayBits = [ordered]@{ Sunday = 1; Monday = 2; Tuesday = 4; Wednesday = 8; Thursday = 16; Friday = 32; Saturday = 64 }
function Format-DayMask([int]$Mask) {
    (@($DayBits.Keys | Where-Object { $Mask -band $DayBits[$_] } | ForEach-Object { $_.Substring(0, 3) }) -join ',')
}
function Get-DayMask([string[]]$Days) {
    $m = 0
    foreach ($d in $Days) { $m = $m -bor $DayBits[$d] }
    return $m
}
function Get-PrincipalSid($Principal) {
    $u = [string]$Principal.UserId
    try { return (New-Object System.Security.Principal.NTAccount($u)).Translate([System.Security.Principal.SecurityIdentifier]).Value }
    catch { return $u }
}
function Get-TriggerSig($Trigger) {
    # Local (KST) time of day: an in-memory trigger carries UTC ('...Z'), a registered one '+09:00' or no offset.
    $at = '?'
    if ([string]$Trigger.StartBoundary) {
        $at = [System.Xml.XmlConvert]::ToDateTime([string]$Trigger.StartBoundary, [System.Xml.XmlDateTimeSerializationMode]::Local).ToString('HH:mm')
    }
    $cls = [string]$Trigger.CimClass.CimClassName
    $s = switch ($cls) {
        'MSFT_TaskDailyTrigger' { "daily/$($Trigger.DaysInterval) $at" }
        'MSFT_TaskWeeklyTrigger' { "weekly/$($Trigger.WeeksInterval) $(Format-DayMask ([int]$Trigger.DaysOfWeek)) $at" }
        default { "$cls $at" }
    }
    if ($Trigger.Repetition -and $Trigger.Repetition.Interval) { $s += " every $($Trigger.Repetition.Interval) for $($Trigger.Repetition.Duration)" }
    if ($Trigger.Enabled -eq $false) { $s += ' (trigger off)' }
    return $s
}
function Get-SpecSig($Spec) {
    $sigs = foreach ($at in $Spec.At) {
        if ($Spec.Days.Count -eq 0) { "daily/1 $at" } else { "weekly/1 $(Format-DayMask (Get-DayMask $Spec.Days)) $at" }
    }
    return (@($sigs) -join ' | ')
}
# The next occurrence of HH:mm after now (+2 minutes): a start boundary in the past would let StartWhenAvailable
# run the task at registration.
function Get-FirstStart([string]$At) {
    $now = Get-Date
    $d = $now.Date.Add([datetime]::ParseExact($At, 'HH:mm', [System.Globalization.CultureInfo]::InvariantCulture).TimeOfDay)
    if ($d -le $now.AddMinutes(2)) { $d = $d.AddDays(1) }
    return $d
}
function New-SpecTriggers($Spec) {
    foreach ($at in $Spec.At) {
        $first = Get-FirstStart $at
        if ($Spec.Days.Count -eq 0) { New-ScheduledTaskTrigger -Daily -DaysInterval 1 -At $first }
        else { New-ScheduledTaskTrigger -Weekly -WeeksInterval 1 -DaysOfWeek $Spec.Days -At $first }
    }
}
function New-SpecSettings($Spec, [bool]$Enabled) {
    $set = New-ScheduledTaskSettingsSet -MultipleInstances IgnoreNew -StartWhenAvailable `
        -ExecutionTimeLimit ([System.Xml.XmlConvert]::ToTimeSpan($Spec.Limit))
    if (-not $Enabled) { $set.Enabled = $false }
    return $set
}
# What differs between a registered task and a new-task entry (empty = the same).
function Get-Diffs($Task, $Spec) {
    $d = @()
    $acts = @($Task.Actions)
    if ($acts.Count -ne 1) { $d += "$($acts.Count) actions" }
    elseif ($acts[0].Execute -ne $Spec.Execute -or $acts[0].Arguments -ne $Spec.Arguments) { $d += "action '$($acts[0].Execute) $($acts[0].Arguments)'" }
    $sig = (@($Task.Triggers | Where-Object { $_ } | ForEach-Object { Get-TriggerSig $_ }) -join ' | ')
    if ($sig -ne (Get-SpecSig $Spec)) { $d += "trigger '$sig'" }
    if ([string]$Task.Settings.ExecutionTimeLimit -ne $Spec.Limit) { $d += "limit $($Task.Settings.ExecutionTimeLimit)" }
    if ([string]$Task.Settings.MultipleInstances -ne 'IgnoreNew') { $d += "instances $($Task.Settings.MultipleInstances)" }
    if (-not $Task.Settings.StartWhenAvailable) { $d += 'StartWhenAvailable off' }
    if ([bool]$Task.Settings.Hidden) { $d += 'hidden' }
    $p = $Task.Principal
    if ((Get-PrincipalSid $p) -ne $RuntimeSid -or [string]$p.LogonType -ne 'Interactive' -or [string]$p.RunLevel -ne 'Limited') {
        $d += "principal $($p.UserId) $($p.LogonType) $($p.RunLevel)"
    }
    return $d
}

$Svc = New-Object -ComObject Schedule.Service
$Svc.Connect()
function Get-OwnerSid([string]$Name) {
    $sddl = if ($Name) { $Svc.GetFolder($TaskPath.TrimEnd('\')).GetTask($Name).GetSecurityDescriptor(1) } else { $Svc.GetFolder($TaskPath.TrimEnd('\')).GetSecurityDescriptor(1) }
    if ($sddl -match '^O:([^:]+?)(G:|D:|S:|$)') { return $Matches[1] }
    return ''
}

# --- context ----------------------------------------------------------------------------------------------------
$me = [System.Security.Principal.WindowsIdentity]::GetCurrent()
$mySid = $me.User.Value
$elevated = (New-Object System.Security.Principal.WindowsPrincipal($me)).IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)
$RuntimeUser = (New-Object System.Security.Principal.SecurityIdentifier($RuntimeSid)).Translate([System.Security.Principal.NTAccount]).Value
$mode = if ($Dry) { 'DRY RUN (no -Apply): nothing is changed' } else { "APPLY - log $LogFile, archive $ArchiveDir" }
Say "register-g4-tasks $Stamp - $mode"
$head = ''
try { $head = (& git -C $Repo rev-parse --short HEAD 2>$null | Out-String).Trim() } catch { }
Say "  repo $Repo at $head; bin $Bin; principal $RuntimeUser ($RuntimeSid) Interactive Limited"
Say "  this shell: $($me.Name) ($mySid), elevated=$elevated"
$global = @()
foreach ($w in @($DataJob, (Join-Path $Bin 'py-module.cmd'))) {
    if (Test-Path -LiteralPath $w) {
        $line = @([System.IO.File]::ReadAllLines($w) | Where-Object { $_ -match '^\s*set\s+REPO=' } | Select-Object -First 1)
        if ($line.Count -eq 1) {
            $r = ($line[0] -replace '^\s*set\s+REPO=', '').Trim()
            if ($r -ne $Repo) { $global += "$w runs REPO=$r, not -Repo $Repo" }
        }
    }
}
foreach ($g in $global) { Say "  NOT READY (every entry): $g" }
# The principal the existing launcher tasks run as - the one copied.
$ref = @(Get-ScheduledTask -TaskPath $TaskPath | Where-Object { @($_.Actions).Count -eq 1 -and $_.Actions[0].Execute -eq $Launcher })
$refGroups = $ref | Group-Object { '{0} {1} {2}' -f (Get-PrincipalSid $_.Principal), $_.Principal.LogonType, $_.Principal.RunLevel }
foreach ($g in $refGroups) { Say ("  reference: {0} launcher task(s) under {1} run as {2}" -f $g.Count, $TaskPath, $g.Name) }
if (-not ($refGroups | Where-Object { $_.Name -eq "$RuntimeSid Interactive Limited" })) {
    $global += "no existing launcher task runs as $RuntimeSid Interactive Limited - check -RuntimeSid"
    Say "  NOT READY (every entry): $($global[-1])"
}

# --- plan -------------------------------------------------------------------------------------------------------
$plan = @()
foreach ($s in $Specs) {
    $task = Get-ScheduledTask -TaskPath $TaskPath -TaskName $s.Name -ErrorAction SilentlyContinue
    $item = [pscustomobject]@{ Spec = $s; Task = $task; Status = ''; Detail = @(); NotReady = @(); Admin = '' }
    if ($s.Kind -eq 'new') {
        if (-not $task) { $item.Status = 'NEW' }
        else {
            $item.Detail = @(Get-Diffs $task $s)
            $item.Status = if ($item.Detail.Count -eq 0) { 'SAME' } else { 'UPDATE' }
        }
    } else {
        if (-not $task) { $item.Status = 'REFUSED'; $item.Detail = @('task not found') }
        else {
            $acts = @($task.Actions)
            if ($acts.Count -ne 1) { $item.Status = 'REFUSED'; $item.Detail = @("$($acts.Count) actions") }
            elseif ($acts[0].Execute -ne $s.Execute) { $item.Status = 'REFUSED'; $item.Detail = @("executes $($acts[0].Execute), expected $($s.Execute)") }
            elseif ($acts[0].Arguments -eq $s.To) { $item.Status = 'SAME' }
            elseif ($acts[0].Arguments -eq $s.From) { $item.Status = 'CHANGE' }
            else { $item.Status = 'REFUSED'; $item.Detail = @("arguments are neither the old nor the new ones: $($acts[0].Arguments)") }
        }
    }
    if (@('NEW', 'UPDATE', 'CHANGE') -contains $item.Status) {
        $item.NotReady = @($global) + @(Get-NotReady $s)
        if ($task) {
            $owner = Get-OwnerSid $s.Name
            if ($owner -ne $mySid) { $item.Admin = "owned by $owner" }
            elseif ([string]$task.Principal.RunLevel -eq 'Highest') { $item.Admin = 'runs Highest' }
        } elseif ((Get-OwnerSid '') -ne $mySid) { $item.Admin = "folder $TaskPath owned by $(Get-OwnerSid '')" }
    }
    $plan += $item
}

foreach ($i in $plan) {
    $s = $i.Spec
    $state = if ($i.Task) { [string]$i.Task.State } else { 'absent' }
    Say ''
    Say ("[{0}] {1}  (key {2}, now {3})" -f $i.Status, $s.Name, $s.Key, $state)
    if ($s.Kind -eq 'new') {
        Say "    action    $($s.Execute) $($s.Arguments)"
        $firsts = (@($s.At | ForEach-Object { (Get-FirstStart $_).ToString('yyyy-MM-ddTHH:mm') }) -join ', ')
        Say "    trigger   $(Get-SpecSig $s)  (start boundary $firsts)"
        Say "    principal $RuntimeUser Interactive Limited; IgnoreNew, StartWhenAvailable, limit $($s.Limit), not hidden"
    } else {
        Say "    action    $($s.Execute) $($s.From)"
        Say "         ->   $($s.Execute) $($s.To)"
        if ($i.Task) {
            Say "    trigger   $((@($i.Task.Triggers | Where-Object { $_ } | ForEach-Object { Get-TriggerSig $_ }) -join ' | ')) (kept)"
            Say "    principal $($i.Task.Principal.UserId) $($i.Task.Principal.LogonType) $($i.Task.Principal.RunLevel); limit $($i.Task.Settings.ExecutionTimeLimit) (kept)"
        }
    }
    if ($s.Note) { Say "    note      $($s.Note)" }
    foreach ($d in $i.Detail) { Say "    differs   $d" }
    if (@('NEW', 'UPDATE', 'CHANGE') -contains $i.Status) {
        if ($i.NotReady.Count -eq 0) { Say '    ready     yes' } else { foreach ($n in $i.NotReady) { Say "    NOT READY $n" } }
        if ($i.Admin) { Say "    needs an elevated shell: $($i.Admin)" }
    }
}

# --- apply ------------------------------------------------------------------------------------------------------
$todo = @($plan | Where-Object { @('NEW', 'UPDATE', 'CHANGE') -contains $_.Status -and $_.NotReady.Count -eq 0 })
$refused = @($plan | Where-Object { $_.Status -eq 'REFUSED' -or (@('NEW', 'UPDATE', 'CHANGE') -contains $_.Status -and $_.NotReady.Count -gt 0) })
if (-not $Dry -and $todo.Count -gt 0) {
    if ($mySid -ne $RuntimeSid -and -not $elevated) { throw "the tasks run as ${RuntimeUser} - run this as that account (or elevated)" }
    $needAdmin = @($todo | Where-Object { $_.Admin })
    if ($needAdmin.Count -gt 0 -and -not $elevated) {
        throw ("run this from an elevated (administrator) PowerShell: " + (($needAdmin | ForEach-Object { "$($_.Spec.Name) ($($_.Admin))" }) -join '; '))
    }
    if ($needAdmin.Count -eq 0) { Say ''; Say 'elevation not required (the targets are owned by this account, RunLevel Limited)' }
    if ($elevated) { Say 'WARNING: elevated - the tasks this run creates are owned by Administrators' }
    New-Item -ItemType Directory -Force -Path $ArchiveDir | Out-Null
    $manifest = [ordered]@{ schema = 'stock_g4_tasks_manifest.v1'; stamp = $Stamp; by = $me.Name; repo_commit = $head; created = @(); archived = @() }
    $writeManifest = { [System.IO.File]::WriteAllText((Join-Path $ArchiveDir 'manifest.json'), ($manifest | ConvertTo-Json -Depth 5), $Utf8NoBom) }
    $principal = New-ScheduledTaskPrincipal -UserId $RuntimeUser -LogonType Interactive
    foreach ($i in $todo) {
        $s = $i.Spec
        $before = if ($i.Task) { [string]$i.Task.State } else { '' }
        if ($i.Task) {
            $file = ($s.Name -replace '[^A-Za-z0-9_.-]', '_') + '.xml'
            [System.IO.File]::WriteAllText((Join-Path $ArchiveDir $file), (Export-ScheduledTask -TaskPath $TaskPath -TaskName $s.Name), [System.Text.Encoding]::Unicode)
            $manifest.archived += [ordered]@{ name = $s.Name; file = $file; state = $before }
            & $writeManifest
        }
        switch ($i.Status) {
            'NEW' {
                $action = New-ScheduledTaskAction -Execute $s.Execute -Argument $s.Arguments
                Register-ScheduledTask -TaskPath $TaskPath -TaskName $s.Name -Action $action -Trigger @(New-SpecTriggers $s) `
                    -Settings (New-SpecSettings $s $true) -Principal $principal -Description $s.Description | Out-Null
                $manifest.created += $s.Name
                & $writeManifest
            }
            'UPDATE' {
                $action = New-ScheduledTaskAction -Execute $s.Execute -Argument $s.Arguments
                Set-ScheduledTask -TaskPath $TaskPath -TaskName $s.Name -Action $action -Trigger @(New-SpecTriggers $s) `
                    -Settings (New-SpecSettings $s ($before -ne 'Disabled')) -Principal $principal | Out-Null
            }
            'CHANGE' {
                $old = $i.Task.Actions[0]
                $action = if ([string]$old.WorkingDirectory) {
                    New-ScheduledTaskAction -Execute $s.Execute -Argument $s.To -WorkingDirectory $old.WorkingDirectory
                } else { New-ScheduledTaskAction -Execute $s.Execute -Argument $s.To }
                Set-ScheduledTask -TaskPath $TaskPath -TaskName $s.Name -Action $action | Out-Null
            }
        }
        # Read back: as specified, and in the state it had (a new one Ready).
        $got = Get-ScheduledTask -TaskPath $TaskPath -TaskName $s.Name
        $now = [string]$got.State
        if ($before -eq 'Disabled' -and $now -ne 'Disabled') {
            # Restores what the operator had; never a new decision.
            Disable-ScheduledTask -TaskPath $TaskPath -TaskName $s.Name | Out-Null
            Say "  $($s.Name): was Disabled, read back $now - disabled again as it was"
            $now = [string](Get-ScheduledTask -TaskPath $TaskPath -TaskName $s.Name).State
        }
        if ($s.Kind -eq 'new') {
            $left = @(Get-Diffs $got $s)
            if ($left.Count -gt 0) { throw "$($s.Name) reads back different: $($left -join '; ')" }
        } elseif (@($got.Actions).Count -ne 1 -or $got.Actions[0].Execute -ne $s.Execute -or $got.Actions[0].Arguments -ne $s.To) {
            throw "$($s.Name) reads back as: $($got.Actions[0].Execute) $($got.Actions[0].Arguments)"
        }
        if ($before -eq '' -and $now -ne 'Ready') { throw "$($s.Name) is $now after registration" }
        if ($before -eq 'Disabled' -and $now -ne 'Disabled') { throw "$($s.Name) is $now, was Disabled" }
        if ($before -and $before -ne 'Disabled' -and $now -eq 'Disabled') { throw "$($s.Name) is Disabled, was $before" }
        Say ("  done {0} {1}: {2} {3}; {4}; {5}" -f $i.Status, $s.Name, $got.Actions[0].Execute, $got.Actions[0].Arguments,
            ((@($got.Triggers | Where-Object { $_ } | ForEach-Object { Get-TriggerSig $_ })) -join ' | '), $now)
    }
    Say "archive and manifest: $ArchiveDir (rollback: -Rollback $ArchiveDir -Apply)"
}

# --- retired tasks ----------------------------------------------------------------------------------------------
# A task an owner decision retired: disabled, never deleted - its XML exported beside this run's archive first, so
# Enable-ScheduledTask (or a re-register from the XML) brings it back as it was.
$RetiredTasks = @(
    [pscustomobject]@{ Name = 'STOCK AI select KR'
        Why = 'owner 2026-11-03: the KR AI selection runs once, pre-open (STOCK AI select KR morning) - no 21:30 run' }
)
Say ''
foreach ($r in $RetiredTasks) {
    $t = Get-ScheduledTask -TaskPath $TaskPath -TaskName $r.Name -ErrorAction SilentlyContinue
    if (-not $t) { Say "retired $($r.Name): absent"; continue }
    $st = [string]$t.State
    if ($st -eq 'Disabled') { Say "retired $($r.Name): Disabled"; continue }
    if ($Dry) { Say "retired $($r.Name): $st - -Apply would disable it ($($r.Why))"; continue }
    if ($st -eq 'Running') { Say "retired $($r.Name): Running now - left for the next run"; continue }
    New-Item -ItemType Directory -Force -Path $ArchiveDir | Out-Null
    $file = ($r.Name -replace '[^A-Za-z0-9_.-]', '_') + '.retired.xml'
    [System.IO.File]::WriteAllText((Join-Path $ArchiveDir $file),
        (Export-ScheduledTask -TaskPath $TaskPath -TaskName $r.Name), [System.Text.Encoding]::Unicode)
    Invoke-Change "disable $TaskPath$($r.Name) ($($r.Why))" {
        Disable-ScheduledTask -TaskPath $TaskPath -TaskName $r.Name | Out-Null
    }
    $now = [string](Get-ScheduledTask -TaskPath $TaskPath -TaskName $r.Name).State
    Say "retired $($r.Name): $st -> $now ($($r.Why)); XML $(Join-Path $ArchiveDir $file)"
    if ($now -ne 'Disabled') { throw "$($r.Name) is $now after disabling" }
}

# --- summary ----------------------------------------------------------------------------------------------------
Say ''
Say 'left as they are (read only):'
foreach ($n in $Untouchable) {
    $t = Get-ScheduledTask -TaskPath $TaskPath -TaskName $n -ErrorAction SilentlyContinue
    $st = if ($t) { [string]$t.State } else { 'absent' }
    Say "    $n - $st"
}
Say ''
Say 'runbook 8-5 lines not registered here:'
foreach ($l in $LeftOut) { Say "    $l" }
# Every wrapper an entry of this run names, from the repository (the main tree at the release, 8-0) into C:\stock\bin
# (8-4: never over a .cmd a task is running).
$copies = @($Specs | ForEach-Object { $_.Needs } | Where-Object { $_.SameAs } | Sort-Object Path -Unique)
if ($copies.Count -gt 0) {
    Say ''
    Say 'copy these to C:\stock\bin (runbook 8-4, while no task runs them):'
    foreach ($c in $copies) { Say ("    {0} -> {1}: {2}" -f $c.SameAs, $c.Path, (Get-CopyState $c)) }
}
Say ''
$counts = ($plan | Group-Object Status | ForEach-Object { "$($_.Name) $($_.Count)" }) -join ', '
if ($Dry) {
    Say "summary (dry run - nothing changed): $counts; -Apply would do $($todo.Count) now and refuse $($refused.Count)"
    $verb = 'would refuse'
} else {
    Say "summary: $counts; applied $($todo.Count), refused $($refused.Count)"
    $verb = 'refused'
}
foreach ($r in $refused) {
    $why = if ($r.NotReady.Count -gt 0) { "not ready ($($r.NotReady.Count))" } else { ($r.Detail -join '; ') }
    Say "  ${verb}: $($r.Spec.Name) ($($r.Spec.Key)) - $why"
}
if (-not $Dry -and $refused.Count -gt 0) { exit 2 }
