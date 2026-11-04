<#
.SYNOPSIS
  2026-10-06 redeploy of the Rust Shadow stack - the successor of deploy-20261005.ps1, whose partial run of
  2026-10-04 22:45 (-Step b,c,d,e,f,g,j at 31dcbb64) installed binaries, desk and deploy files but never started
  the runner: runtime.sqlite / execution.sqlite are still at the 09-29 release's generations and migrate to the
  release's (RUNTIME_SCHEMA_VERSION / EXECUTION_SCHEMA_VERSION of rust/stock-domain/src/sqlite.rs at the release
  commit, read from git; no generation number is written in this script) at the first runner start, step h.

.DESCRIPTION
  One function per step, each checked before and after; the first failed check stops the run
  (nothing is rolled back automatically -- that is the lead's call: -Rollback).

    a  build      cargo build --release (CARGO_BUILD_JOBS=-BuildJobs, default 6) of every installed binary; the release's stockcore
                  wheel (reused from <WheelRoot>\<commit> when no stock-py build input differs from the release -
                  crates' tests/, benches/ and examples/ aside - the one venv-desk holds first; else built with
                  maturin into <WheelRoot>\<release>); desk dist into a staging dir; C:\stock\src checked out at the
                  release commit
    b  quiet      disable "\STOCK\STOCK Stack watchdog", "\STOCK\STOCK Data desk_sections" (registered by hand
                  2026-10-04 23:07) and "\STOCK\STOCK Data desk_collect" (2026-10-14) - the first reads
                  runtime.sqlite, the second runs bin\stock-surface.exe, which f replaces
    c  processes  no runner/desk process (stops the enabled standalone collector / Toss reader - started again
                  when the run ends - and the desk serve only with -StopDesk)
    d  backup     SQLite backup API -> C:\stock\backup\pre-deploy-<stamp>\ (size, sha256, quick_check, and the
                  live file's sha256 for a resumed d); the source generation must be at most the release's (a newer
                  one cannot be opened by it) and is recorded in backup_manifest.json - the rollback restores exactly that.
                  With -FreshState: the Shadow state's databases and caches deleted instead, the rest backed up as
                  always (see "Fresh state" below)
    e  archive    current binaries, deploy files, deploy.toml, watchdog, the US universe wrappers, desk dist, surface_refresh /
                  desk_sections / desk_collect task XML -> C:\stock\bin\archive-<stamp>\ (this run's record; -Rollback
                  restores -RollbackArchive); and, before anything else, the ACL backup step p restores from
                  (Save-AclBackup: icacls /save of the whole C:\stock tree and of each env file, token cache directory
                  and lake root the installed deploy.toml / shadow_config.json name outside it ->
                  C:\stock\state\acl-backup-<stamp>\ with acl_backup.json; -RestoreAcl <stamp> puts them back)
    f  install    binaries (desk copy included; a binary a task is running - stock-launch.exe runs every \STOCK\ task -
                  is renamed aside, never overwritten), watchdog, us-universe.cmd, us-universe-refresh.ps1,
                  us-universe-monthly.cmd and the task "STOCK US universe monthly" (the 1st at 08:00, the monthly
                  wrapper: build + deploy.toml + deploy init; registered once us-universe.exe is in place), desk dist, the stockcore wheel into every -WheelVenvs
                  environment whose stockcore.pyd is not the wheel's (the loaded one renamed aside likewise, busy or
                  not; its pip, or uv pip where it has none - venv-desk), ReleaseBundle, deploy.toml (release_bundle +
                  [supervisor] start_timeout_ms + log_dir (rotated stack.log); unless -SkipHistory the S04 grade's D1
                  history: an exported calendar C:\stock\etc\calendar_<start>_<end>.json (made with the wheel's
                  stockcore), [paths] calendar +
                  analysis_lake + features_lake, [calendar] range/revisions, daily_history_from, the KR LAKE_D1
                  universe window; [markets.US] universe = the file of the US liquidity universe's version valid on
                  the next US session, us-universe.exe latest, or the 135-name file with a WARNING while no version
                  exists; [deployment] paper_identity_exemption = the owner's of 2026-10-05, written when absent,
                  kept when the same, any other one stopping the step; unless -NoLiveConnect, the owner's live
                  connect of 2026-10-25 - [deployment] live_same_principal, identities.live_execd_sid = the runtime's
                  SID and, when no [[live]] is declared, KR-LIVE-1 / US-LIVE-1 on the broker view's Toss env file and
                  token cache, opening cash 0, caps 30% per order / 100% a day of the broker evaluation, every account
                  OFF until LIVE_ENABLE; Set-LiveDeclaration) -> stockctl deploy init; its S04 history
                  warnings are reported; host_deployment.json must carry the exemption (and the release, one principal
                  pinned, stockctl.toml's [live_execd] with no task). Before f installs anything:
                  the desk asset manifest C:\stock\etc\desk-asset-manifest-<release8>.txt, the US universe task
                  and the exported calendar against what exists - a conflict stops f with nothing changed
    g  warm       sequential read of runtime.sqlite and execution.sqlite; row counts of the tables the first start
                  rewrites (skipped while -FreshState left them absent)
    p  live-task  M4 (2026-10-25): before its first icacls, the ACL backup again (Save-AclBackup) for what this release's
                  files name that step e did not save (f writes the [[live]] block) - an entry is saved once per stamp,
                  so the backup holds the ACL before this install's first pass; a save that writes nothing stops p
                  with no ACL changed. -Step p -WhatIf prints every icacls command p would run (and each /save)
                  without running one; run it after f (before f shadow_config.json names no [[live]] env file or
                  token cache, so only the C:\stock pass is shown).
                  Always: execd's files out of state into its own state\paper-execd (item A, Move-ExecdState: with the
                  platform and the desk stopped, idempotent; execution.sqlite checkpointed, then one rename; its emptied
                  -wal / -shm and paper_venue_status.json after it; a book in both places stops the step) - this
                  release's execd runs there and refuses to start beside an unmoved file, and o / h check it first.
                  With [[live]] in deploy.toml: C:\stock under explicit ACEs (re-audit 1a: inheritance from C:\ off -
                  Authenticated Users had modify on the whole tree): SYSTEM and Administrators full, the runtime's
                  principal (every \STOCK\ task's) modify, Users read+execute; the live execd's account read+execute
                  on bin and deploy, read on the files of state (runtime.sqlite, human.sqlite, their -wal/-shm,
                  hot_demand), modify on state\live-execd and on each [[live]] token cache directory (hardened the
                  same way when it lies outside C:\stock); every folder under C:\stock holding a token, a credential
                  or a broker token cache (named by deploy.toml / shadow_config.json, or found by file name) loses Users
                  and its inherited entries and is held to SYSTEM, Administrators, the runtime and the principal that
                  uses it (item B); every explicit write entry for Everyone, Authenticated Users, Users or Interactive
                  anywhere under C:\stock is removed and logged (its read+execute put back where the object inherits
                  nothing), a named non-broad writer (CodexSandboxUsers in a venv) only warned (item C); the live
                  account read+execute on exactly the canonical lake root shadow_config.json names (outside
                  C:\stock: its capital-action ledger and tape bars), no other entry there changed (item E); then the
                  whole tree read back - an explicit write grant to
                  Everyone, Authenticated Users, Users, Interactive or the live account outside its own directories,
                  or a writer of bin / deploy / state other than SYSTEM, Administrators, TrustedInstaller and the
                  runtime, or a secret folder the live account (or a group it carries) may read - its own Toss token
                  cache and env file aside - stops the step. The live execd's scheduled task "\STOCK\STOCK Live execd" must be the
                  one deploy init rendered (C:\stock\deploy\live_execd_task.xml): its principal's SID is
                  identities.live_execd_sid (and host_deployment.json's live_identity pin), its one action
                  stock-execd-live.exe --stockctl-config <stockctl.toml>, LogonType Password, and its own security
                  descriptor owned by Administrators or SYSTEM, writable by them alone, the runtime read+run only
                  (re-audit 1d) - else the step stops with the registration command. It is registered (or
                  replaced) only with -RegisterLiveTask, in an interactive Administrator session: schtasks /Create
                  /XML ... /RU <account> /RP * prompts for that account's password itself - this script never reads,
                  stores or passes one. A Disabled task (a rollback disables it) is enabled again. stockctl adopts the
                  process the task starts; it is started and stopped only through the task.
                  Under the owner's same-principal release (deploy.toml live_same_principal, 2026-10-25) the live
                  execd is the runtime's own user, spawned by stockctl: no live account, no task - the same ACL pass
                  runs (every live execd input held to SYSTEM, Administrators, TrustedInstaller and the runtime's
                  writers, the broker view's token cache narrowed the same way, no grant for a live account), a live
                  task left from before is disabled, and each [[live]] env file not private already is scoped to
                  SYSTEM, Administrators and the runtime's user (that one file: the broker view still reads it as that
                  user), then read back - still exposed is a WARNING (LIVE_ENV_EXPOSED: that venue opens DISABLED),
                  never a stop.
                  With [deployment] isolated_service_identity = true ([[live]] forces it; owner decision 7, 2026-10-15)
                  the Shadow / paper execd runs as its own account too: the same ACL pass runs with or without [[live]]
                  (the paper account - host_deployment.json's paper_identity pin, identities.execd_sid - read+execute
                  on bin and deploy, read on the files of state, modify on state\paper-execd and its token caches,
                  read on the lakes it reads), each [[paper]] env_file must be a copy readable by that account, SYSTEM
                  and Administrators alone (a reader beside them, or none for the account, stops the step; an absent
                  file is a WARNING - PAPER_ENV_MISSING), and its task "\STOCK\STOCK Paper execd" must be the one
                  deploy init rendered (C:\stock\deploy\paper_execd_task.xml), checked like the live one; it is
                  registered only with -RegisterPaperTask (interactive Administrator session, /RP *). It is stopped
                  only through stockctl (its control pipe; schtasks /End is stockctl's own last resort) - a rollback,
                  with no paper holding, ends and disables its task
    o  package    [Shadow] the -PackageSet packages ACTIVE (absent: the release 2026-10-13 set - S04 1.6.0, S04R 1.1.0,
                  S03S 1.2.0, S06 1.1.0, S09 1.1.0, S10 1.1.0, S11 1.0.0, S07/S08 1.0.0 - lead 46 2026-10-13;
                  -PackageStrategy@-PackageVersion: a set of one) and
                  -RetireStrategies (ACC_HIDDEN_GEM, owner 2026-10-06) RETIRED, in one registry revision, before the
                  runner starts (scripts\ops\deploy\package-set.ps1, which the DB-copy rehearsal runs too): deploy.toml's
                  packages array rewritten to the set (the retired lines out) and its [capabilities] tables to what the
                  set binds (deploy.rs plan: a table nothing binds goes, a missing one is written from package-set.ps1's
                  templates with the declaring packages' max_staleness_ms; -NoCapabilityReconcile: checked only) and
                  [runner] corporate_action_revision recomputed as in f (what was committed since the install - the
                  IDENTITY_CHANGE verdicts - is what this runner reads), then deploy init rehearses it; a first boot
                  without the runner (stockctl.first-boot.toml) migrates the
                  databases when they are behind, since stockctl packages reads only this release's generation;
                  stockctl packages handover per strategy (read-only) - an open lot of a re-versioned or retired
                  strategy stops the run with the drain order; else one register of the new packages, a re-versioned
                  strategy's open candidates closed SUPERSEDED by its new version (stockctl packages supersede, refused
                  while an entry is past its trigger or a working order remains), the handovers read again (clear) and
                  one activate, every other member as it was - a failure after a supersession says the runner must not
                  start before o is run again. RETIRED is terminal: the revision before o comes back only with -Rollback
                  (the pre-deploy database backup), not with stockctl packages rollback
    v  compact    the state databases with nothing holding them (FIX-1025 B7): every stack process gone (60 s, as in
                  h), then state_db.py compact on runtime.sqlite and execution.sqlite (each where Get-StateDbPath
                  finds it) - a file any other process holds open (an idle reader too: Windows share mode) is
                  refused after 120 s with its holders named; wal_checkpoint(TRUNCATE), VACUUM, the closing
                  checkpoint and quick_check; the generation unchanged; seconds and bytes before / after logged. Right
                  after o, whose first boot migrates: generation 29 drops the tape and journal tables (a copy of the
                  installed file 2026-10-25: 8.35 GB -> 179 MB, migration 18.7 s, VACUUM 4.4 s). Left out of the
                  install phase without -ShadowStart, as o is (no migration ran, the desk may hold the file)
    h  start      [Shadow] schtasks /run "STOCK Rust runner"; stockctl health until SERVING; HOST_OPEN_STAGE
                  host_migrate for both services; user_version = the release's generations
    i  desk-data  desk_sections_seed, one desk_sections run and one desk_collect run, the tasks "STOCK Data
                  desk_sections" (Python, every 15 minutes, --env-file) and "STOCK Data desk_collect" (Rust, every
                  minute) registered, rewritten when their action or repetition differ, or enabled again; "STOCK Data
                  surface_refresh" deleted (step i ran by hand 2026-10-04 23:07: harmless again)
    j  desk       desk-serve.cmd headless; 127.0.0.1:9120/api/v1/health = 200; desk_sections and desk_collect back on
                  when they were on before b (the install phase runs no i)
    k  watchdog   enable the watchdog again (new script installed in f) and run it once - over a serving stack, or
                  over a runner stockctl.json states STOPPED (the watchdog never starts what the operator stopped)
    m  inputs     [Shadow] enable the runner-input tasks kept off until Shadow (kr_status_hot, disclosures_kr,
                  disclosures_us - found by the --phase their wrapper takes, one task each under \STOCK\)
    n  logon      [Shadow] stack-boot.cmd's runner line back from -StackBootBackup (held as a rem line since
                  2026-10-04, so a logon starts no runner)
    l  summary

  [Shadow] steps start the runner or make it start on its own: the owner's Shadow approval. They run only with
  -ShadowStart. Without -Step the run is the install phase - a b c d e f g p j k l; with -ShadowStart every step.
  The Shadow phase over an installed release: -Step b,c,g,o,v,h,i,j,k,m,n,l -StopDesk -ShadowStart - the desk is
  down while the runner boots (h refuses a desk serve process; on 09-29 execd's lease health failed under the
  desk's load) and comes back in j.

  What the first start brings since 31dcbb64 (the lead's redeploy list, 2026-10-05):
    - runtime generation 10 -> 17, execution 5 -> 8 (as of be7d5171; read from git, so a later bump is followed).
      execution 7 -> 8 rewrites orders and execution_would_submits, runtime 15 -> 16 rebuilds runtime_heartbeat,
      each in one transaction; the rest is additive DDL and retention indexes. deploy init's rehearsal runs in a
      scratch directory, so nothing has timed this on the live files: g prints the rows, -StartTimeoutMs bounds
      the boot - a supervisor timeout mid-migration rolls the migration back and every retry pays it again.
    - <state>\regular_sessions\regular_sessions_<market>.arrow: the runner's regular-session totals cache
      (local.rs names it under the runtime's state directory and creates it; derived - a refused file is read
      from the lake again and rewritten; not in the backup).
    - the collector's windows reach the extended sessions (KR 08:50-20:10 KST, US 03:50-20:10 ET clamped to the
      KR windows) and the extended minutes go to bars_rest_ext: code, live with the collector at h.
    - paths.features_lake (f): without it every KR new entry is refused DESIGNATION_UNKNOWN.

  Rollback (-Rollback): REFUSED while a paper account holds a position or a working order, or while that cannot
  be read (paper-holding.ps1, SB-48 D1 2026-10-13; the restored databases would lose the lot) -> watchdog off ->
  desk_sections and desk_collect off -> desk stop -> stockctl stop (audited human
  pipe, re-issued every 15 s while a stack process lives) -> DB restore from this run's backup, each file where it was
  backed up from (a backup taken before step p's move restores execution.sqlite into state, and execd's own
  state\paper-execd goes aside with the post-deploy files; the live and the isolated paper execd's tasks ended and
  disabled) -> the files of
  -RollbackArchive (default archive-20261005: the 09-29 release as it served until 2026-10-04 - the generations
  this run's backup holds) -> its tasks as it holds them, re-registered from its XML (surface_refresh back,
  desk_sections and desk_collect absent) -> m and n
  undone (input tasks off, the logon runner line held again) -> the previous release started only if this
  deploy's h started a runner (or -RollbackStart), never with -RollbackNoStart -> desk -> watchdog on. The
  stockcore wheel in the venvs stays:
  the Python jobs run the repository's code, which needs the repository's stockcore. us-universe.exe, its
  wrappers and the task "STOCK US universe monthly" stay too (no archive before this run holds them): the
  monthly build writes a data file the previous release does not read.

  Fresh state (-FreshState, owner decision 2026-10-19: the install starts Shadow from an empty book; the old state is
  deleted, not backed up - "why back up the old one to go back to it"). Step d deletes from state: runtime.sqlite and
  execution.sqlite with their -wal / -shm (in state or in paper-execd - the two only go together: their IPC
  checkpoints bind them, and a first boot makes an absent file at the release's generation, an empty execd counting as
  recovered), the runner's caches regular_sessions\, runner_observations\ and hot_demand.v1.json, and the account
  status files paper_account_status.json and paper_venue_status.json (state or paper-execd); then it backs up what
  stays as a normal d does (human.sqlite, the live-view caches, the small files - SQLite backup API into
  backup\pre-deploy-<Stamp>). Everything else stays where it is. Refused while anything that writes state runs (stack,
  standalone collector / Toss reader, desk serve, desk_sections) or the watchdog is on, while a kill or pause is engaged
  (a fresh runtime opens with none: deleting the file would release it, and a kill release is the owner's), a paper
  account holds a position or a working order, a state\live-execd exists, or this stamp's runner already ran. The
  receipt <Work>\fresh_state_receipt.json (each deleted name, its size, the databases' generations, the times) is
  written before the first deletion and after each, so a stopped d finishes the receipt's list and nothing else; once
  DELETED a resumed d deletes nothing (o may have made the new files by then). Step g skips the warm while the
  databases are absent; step p finds nothing to move; step o's first boot makes both databases. -Rollback is REFUSED
  while the receipt exists: the old state is gone, and the old binaries cannot read this release's generations - fix
  forward, or install again.

  NO BINARY-ONLY ROLLBACK past commit a6b3860e (pyramiding) once any lot has pyramided: its
  position_state sidecar carries risk_anchor and PYRAMID rungs a pre-a6b3860e binary refuses to
  restore (deny_unknown_fields - kept, it is a safety contract), so that runtime would not boot.
  Roll back only with -Rollback (it restores the pre-deploy database backup, which holds no such
  lot), or fix forward.

  NO BINARY-ONLY ROLLBACK past LIVE-12 (corporate actions on held lots: runtime generation 21)
  once any capital action has been applied to a lot: its position_state
  carries a 'rebases' list a pre-LIVE-12 binary refuses to restore (deny_unknown_fields), and an
  older build would rebuild the execution lots from fills alone, dropping the action (a quantity
  the broker does not hold). Lots no action reached keep their bytes (the field is omitted while
  empty). Roll back only with -Rollback (the pre-deploy database backup), or fix forward.

  Windows PowerShell 5.1. ASCII only (a BOM-less non-ASCII .ps1 is read as the ANSI code page).

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\ops\deploy\deploy-20261006.ps1 -WhatIf
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\ops\deploy\deploy-20261006.ps1 -StopDesk
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\ops\deploy\deploy-20261006.ps1 -Step b,c,g,o,h,i,j,k,m,n,l -StopDesk -ShadowStart
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\ops\deploy\deploy-20261006.ps1 -Rollback
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\ops\deploy\deploy-20261006.ps1 -Stamp <stamp> -Step p -WhatIf
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\ops\deploy\deploy-20261006.ps1 -RestoreAcl <stamp> -WhatIf
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    # Steps to run: a..p or v, or 1..17 in run order (a b c d e f g p o v h i j k m n l); several allowed. Absent = the install
    # phase (a b c d e f g p j k l), every step with -ShadowStart.
    [string[]]$Step = @(),
    # Release commit. Absent = HEAD of -Repo, which must be clean under rust/ and ui/desk/.
    [string]$Commit = '',
    [string]$Repo = 'C:\Users\ddolm\orca\stockbot-v3',
    # Cargo target directory. Absent = <Repo>\rust\target (the shared one).
    [string]$TargetDir = '',
    [string]$StockRoot = 'C:\stock',
    [string]$Stamp = '20261019',
    [int]$StartTimeoutMs = 900000,
    # cargo jobs of step a (RUNNER-LOOP-1020 E1; was a fixed 2).
    [int]$BuildJobs = 6,
    # [supervisor] log_dir / log_max_bytes / log_keep written into deploy.toml when it names no log_dir (step f).
    [string]$StackLogDir = 'C:/stock/logs',
    [long]$StackLogMaxBytes = 67108864,
    [int]$StackLogKeep = 14,
    # Stop a running desk serve process in step c (it is not supervised; read-only).
    [switch]$StopDesk,
    # Skip the desk dist rebuild in a/f (the installed dist stays as it is).
    [switch]$SkipDeskBuild,
    # The owner's Shadow approval: the steps that start the runner or make it start on its own (h, m, n).
    [switch]$ShadowStart,
    [switch]$Rollback,
    # What -Rollback restores (a directory with archive_manifest.json): the 09-29 release as installed before the
    # 2026-10-04 partial run - the last release that served, at the generations this run's backup holds.
    [string]$RollbackArchive = 'C:\stock\bin\archive-20261005',
    # -Rollback starts the previous release even when this deploy's step h started no runner.
    [switch]$RollbackStart,
    # -Rollback leaves the previous release stopped even when this deploy's step h started a runner: the release
    # rolled back to never served Shadow (5ac7ef4f before fd444624, 2026-10-11), so starting it would be a Shadow
    # start of a release nobody approved. Wins over -RollbackStart.
    [switch]$RollbackNoStart,
    # Human pipe identity for `stockctl stop` (stockctl.toml / deploy.toml [identities]).
    [string]$Namespace = 'stockbot-shadow',
    [string]$RuntimeSid = 'S-1-5-21-1367474777-677569335-3138092759-1001',
    [string]$Account = 'KR-PAPER-1',
    # Step f, before deploy init: the D1 history the S04 grade reads (2-F). -SkipHistory leaves deploy.toml's
    # daily_history_from, calendar, KR universe window and analysis_lake as they are.
    [switch]$SkipHistory,
    # First D1 day the runner's backfill reads, both markets (the grade reads every bar within 620 / 700 calendar
    # days of the last session: KR 445 / US 501 D1 bars, derive_grade.rs daily_depth).
    [string]$HistoryFrom = '2024-09-02',
    # The KR LAKE_D1 universe keeps its own window (a ticker with a D1 row from this day on) while the history
    # reaches back - otherwise every ticker delisted since HistoryFrom joins the universe. '' = no window key.
    [string]$UniverseFrom = '2025-06-02',
    # paths.analysis_lake (instrument_reference: the grade's sector membership and market caps).
    [string]$AnalysisLake = 'C:/Users/ddolm/orca/stockbot-v3/data/lake/analysis',
    # paths.features_lake (the KR designation gate A16 reads kr_status, the grade reads the screener input tags;
    # without it every KR new entry is refused DESIGNATION_UNKNOWN). Written after analysis_lake.
    [string]$FeaturesLake = 'C:/Users/ddolm/orca/stockbot-v3/data/lake/features',
    # The exported calendar (stockbot_io.jobs.export_calendar from the release checkout) -> C:\stock\etc.
    [string]$CalendarStart = '2024-07-01',
    # The furthest end the export reaches: exchange_calendars 4.13.2 answers one year ahead of the day it runs
    # (through 2027-10-01 XKRX / 2027-10-04 XNYS from 2026-10-04). XKRX opens 2027-01-04 at 10:00 and KRX
    # announces that day's phases in mid-December (2023-12-14 / 2024-12-17 / 2025-12-18); until then
    # kr_special_sessions.v1.json carries it as a provisional [U] row (lead 2026-10-05, the cited 2024-2026
    # first-session table), without which the export refuses any end after 2027-01-03. The 2027 KR closures
    # the package lacks (2027-05-03, 2027-07-19, KASA's 2027 official calendar) are in KR_AD_HOC_CLOSURES; the 2027 CSAT day
    # (MOE plan ~2027-03, KRX hours ~2027-10) lies after this end. Deploy init warns while the end is under
    # 90 days ahead (deploy.rs CALENDAR_HORIZON_DAYS).
    [string]$CalendarEnd = '2027-09-30',
    # Special KR sessions on or before this day without a cited table stay on the standard 09:00 grid. Since
    # 4479a328 the cited table (kr_special_sessions.v1.json) states 2024-01-02, 2025-01-02 and 2026-01-02 (10:00
    # open) and the CSAT days, so no day of 2024-07-01.. falls back to the grid; a later special session
    # needs a cited table or a provisional [U] row (2026-11-19 and 2027-01-04 have the latter).
    [string]$StandardGridThrough = '2026-10-02',
    # stockcore wheels, one directory per commit (<WheelRoot>\<commit>\stockcore-*.whl, built from that commit's
    # clean tree), and the Python environments that import stockcore. Absent = venv-desk, venv-dev, <Repo>\.venv.
    [string]$WheelRoot = 'C:\stock\wheels',
    [string[]]$WheelVenvs = @(),
    # maturin, for a release no wheel serves yet. Absent = maturin on PATH.
    [string]$Maturin = '',
    # uv, for a -WheelVenvs environment without pip (uv created venv-desk; it has none). Absent = uv on PATH.
    [string]$Uv = '',
    # stack-boot.cmd as it was before its runner line was held (2026-10-04).
    [string]$StackBootBackup = 'C:\stock\bin\stack-boot.cmd.bak-20261004',
    # The standalone collector / Toss reader script steps c and the end of a run call (stop, then register and
    # start again). Absent = C:\stock\bin\register-collector-standalone.ps1. The ops buttons pass their pinned copy
    # (scripts\ops\opsbuttons: a Highest task must not run a script any signed-in user can edit).
    [string]$StandaloneScript = '',
    # Step o: the strategy packages the Shadow phase deploys ACTIVE before the runner starts, '<strategy>@<version>'
    # each (source <Repo>\strategies\packages\<strategy>\<version>\strategy.toml). The STR-31 set (owner decision
    # 2026-10-11: the setup catalogue before Shadow; lead 97 2026-10-11; plan/impl/STR-31-setups.md 2): S04 1.5.1, whose
    # discovery is the setup pairs, and the seven setup packages. Decision c (owner 2026-10-12, contract v1.14): S04
    # 1.5.1 and S10 1.0.1 are 1.5.0 and 1.0.0 without A4 and E2 (the capital table ranks only these versions). S04 goes
    # from the deployed 1.0.0 straight to 1.5.1 - contract v1.5 0's "1.4.0 NO_NEW when 1.5.0 is activated" does not
    # apply, 1.4.0 was never deployed. STR-31 v1.15 (owner 2026-10-12): S03S 1.1.0 = 1.0.0 plus the C3 ladder profile
    # (SWING_PM_V5); with an S03S lot open step o stops before any write (drain, contract v1.15 7). A comma list is
    # split (powershell -File passes -PackageSet a,b as one string). Release 2026-10-13 (lead 46, STR-32): the six
    # playbook versions S04 1.6.0, S04R 1.1.0, S03S 1.2.0, S06 1.1.0, S09 1.1.0, S10 1.1.0 (their setup_priority rows,
    # c2 0f226030; US reads the trigger_tf M15 lane until SB-47, c2 103ab128) and S11 1.0.0 (PB-MOM, no setup pair, no
    # capital row) on every account; S07 and S08 stay at 1.0.0. Lead 6e 2026-10-14: the setup packages' D1 warmup 60 and
    # W1 warmup 12 (a lane under 260 bars - a new listing, a fresh mover - was refused at the capability gate): S04 1.6.2,
    # S04R 1.1.1, S03S 1.2.1, S07 / S08 / S10 1.1.1, and S06 / S09 1.2.0 with the same change.
    # STAGE-BOUNDARIES 9-3 (lead 6e X4, 2026-10-14): HUMAN_MANUAL 1.0.0, the package of every lot a person opens
    # by an order - no discovery rule, ACTIVE in every set; the registry refuses to drop, re-version or retire it
    # while a lot pinned to it is managed (packages.rs OPEN_LOTS). Release 2026-10-19 (lead a2, T1.9 + V6 round,
    # FINAL-FORM): SWING_PM_V6 S03S / S06 / S09 1.3.0, the T4 hold S04R / S08 1.2.0, the setup-type risk tiers S04
    # 1.7.0 / S07 / S10 1.2.0 / S11 1.1.0, and the new S12 / S13 / S14 1.0.0. Release FIX-1021 (owner 2026-10-21):
    # resting limits at E, no setup hold, M15 optional - S04 1.8.0, S04R 1.3.0, S03S / S06 / S09 1.4.0, S10 1.3.0,
    # S12 1.1.0 (installed on a fresh state 2026-10-22: no lot of an older version to drain). Release FIX-1025 (owner
    # 2026-10-25, C6(d) V2-pin round): all twelve strategies re-versioned; a deployed version that still owns an open
    # lot is kept NO_NEW beside its new version by package-set.ps1 (C6(c) - the lot keeps its own rules).
    # Release V3 score tables (owner 2026-10-26, 'unknown = neutral'): the ten strategies on PLAYBOOK_SCORE_V2
    # re-versioned onto PLAYBOOK_SCORE_V3 (only the score pin moves) - S03S / S06 / S09 1.6.0, S04 1.10.0, S04R /
    # S10 1.5.0, S11 / S12 1.3.0, S13 / S14 1.2.0; S07 / S08 stay at 1.3.0 (playbook PM, no score pin).
    # Release 10-28 (owner 2026-10-28, stock grade S / A only): the ten strategies with a playbook card re-versioned with
    # [entry] stock_grades = ["S", "A"] (only that key moves) - S03S / S06 / S09 1.7.0, S04 1.11.0, S04R / S10 1.6.0,
    # S11 / S12 1.4.0, S13 / S14 1.3.0; S07 / S08 1.4.0 the same key (their stock grade read without a card).
    # Release 10-29 15:40 (the lead's PM-2, the YouTube rulebook, inside the audit's #6): all twelve strategies
    # re-versioned with [position_policy] hard_stop_cushion_atr 0.25 -> 1.0 - the intraday H = X - 1.0 D1 ATR, X still
    # judged on the D1 close (only that key moves; a new pm axis, its priority rows carried)
    # - S03S / S06 / S09 1.8.0, S04 1.13.0, S04R / S10 1.7.0, S07 / S08 / S11 / S12 / S13 1.5.0, S14 1.4.0; every
    # predecessor that owns an open lot stays NO_NEW beside its new version (C6(c)).
    # Release 10-29 evening (the lead, the grade diagnosis's G2): the ten strategies on PLAYBOOK_SCORE_V3 re-versioned
    # onto PLAYBOOK_SCORE_V4 (only the score pin moves: the stock story without the up/down volume) - S03S / S06 / S09
    # 1.9.0, S04 1.14.0, S04R / S10 1.8.0, S11 / S12 / S13 1.6.0, S14 1.5.0; S07 / S08 stay at 1.5.0 (no score pin).
    # Release 11-04 (owner 2026-11-03 23:0x, OVERHAUL-1103 O-18): S09 1.10.0 = 1.9.0 with [entry] d3_filter_markets =
    # ["KR"] (a KR D3 entry on a stock the D3 filter hits does not enter; the same pm axis). S09 1.9.0 owns open lots,
    # so package-set.ps1 holds it NO_NEW beside 1.10.0 (kind 'hold'), and the versions the registry already holds
    # (S09 1.5.0, S03S 1.6.0 / 1.7.0, ...) stay held while they own lots - this set names the new member only.
    # Release 11-04 (owner 2026-11-02 '무효화는 셋업 조건 미달로, 가격은 손절선만', measured 11-04, OVERHAUL-1103 O-27): S03S
    # 1.10.0, S09 1.11.0, S12 1.7.0, S04R 1.9.0 = S03S 1.9.0, S09 1.10.0, S12 1.6.0, S04R 1.8.0 with markets = ["KR"] on the
    # invalidation_line_close_break row (a US lot is not judged on the X close break - its hard stop H only; S03S / S09
    # bind the measured setups only, markets_setups: S03S T4 six, S09 D3 + E4). The
    # predecessors that own lots are held NO_NEW beside them by package-set.ps1 and keep the X close break for those lots.
    [string[]]$PackageSet = @('S03S_SWING_PULLBACK_BUY@1.10.0', 'S04_SWING_BREAKOUT@1.14.0', 'S04_SWING_RETEST@1.9.0',
                              'S06_SWING_TREND_FOLLOW@1.9.0', 'S07_EVENT_GAP_FILL@1.5.0', 'S08_EVENT_CONTINUATION@1.5.0',
                              'S09_VALUE_PULLBACK_BUY@1.11.0', 'S10_WYCKOFF_SPRING@1.8.0', 'S11_INTRADAY_MOMENTUM@1.6.0',
                              'S12_STRUCTURE_PULLBACK@1.7.0', 'S13_EARLY_UPTREND@1.6.0', 'S14_ADVERSE_ABSORB@1.5.0',
                              'HUMAN_MANUAL@1.0.0'),
    # Step o, the path before 2026-10-11: either one given = a set of that one package (owner decision 2026-10-06:
    # S04 1.4.0, the no-holding-time structural ladder - PLAN STR-28); not with -PackageSet.
    [string]$PackageStrategy = 'S04_SWING_BREAKOUT',
    [string]$PackageVersion = '1.4.0',
    # Step o [Shadow]: strategies that leave the deployment for good, in the set's registry revision - their deploy.toml
    # package line goes and the registry marks them RETIRED (terminal). ACC_HIDDEN_GEM: owner decision 2026-10-06, no
    # separate long-hold path, Shadow without it (docs/research/2026-10-06-owner-decision-no-holding-time.md, PLAN STR-23).
    [string[]]$RetireStrategies = @('ACC_HIDDEN_GEM'),
    # Step o: deploy.toml's [capabilities] tables are left as they are - the step then stops before any write when they
    # are not exactly what the set binds (deploy init would refuse them).
    [switch]$NoCapabilityReconcile,
    # Step f, deploy.toml [markets.US] universe: the US liquidity universe the owner decided. Absent = the version
    # of -UsUniverseDir valid on the session the deployment trades next (us-universe.exe latest --next-session,
    # deploy init's own date), its file path written so the version logged is the one deploy reads; a file is
    # written as given, a folder resolved the same way. A folder that is absent or holds no version valid yet
    # keeps -UsUniverseFallback (the 135 legacy names) with a WARNING; a refused folder stops the step.
    [string]$UsUniverse = '',
    [string]$UsUniverseDir = 'C:/Users/ddolm/orca/stockbot-v3/data/state/us_universe',
    [string]$UsUniverseFallback = 'C:/Users/ddolm/orca/stockbot-v3/python/stockbot_io/universe/us_legacy_chart_series.v1.json',
    # Step p: register (or replace) the live execd's task from the rendered XML when it is missing or differs. Interactive
    # Administrator session only: schtasks prompts for the live account's password; nothing here handles it.
    [switch]$RegisterLiveTask,
    # Step p: the same for the isolated paper execd's task (owner decision 7: isolated_service_identity = true) - the
    # paper account's password is typed into schtasks's own prompt.
    [switch]$RegisterPaperTask,
    # Step f: leave deploy.toml's live accounts as they are. Without it step f declares the Toss account's two markets as
    # live accounts KR-LIVE-1 and US-LIVE-1 under the owner's same-principal release (Set-LiveDeclaration, owner decision
    # 2026-10-25: "no new account, connect it to the desk, ON/OFF"). Declared is OFF until LIVE_ENABLE on the desk; a
    # declaration already in the file is never rewritten.
    [switch]$NoLiveConnect,
    # Owner decision 2026-10-19: the install starts the Shadow state anew and the old one is deleted, not backed up.
    # Step d deletes the runner's and execd's state (receipt: names, sizes, generations, times) and backs up the rest as
    # always; g skips the warm; o's first boot makes the databases at the release's generation; -Rollback refuses (the
    # old state is gone). See "Fresh state" in .DESCRIPTION.
    [switch]$FreshState,
    # -FreshState while a paper account holds a position or a working order (owner 2026-10-21: wipe the bot DB, with
    # KR-PAPER-1 holding 068270): who approved and when, recorded in the receipt; the holding stays at the broker
    # with no record until it is entered again. Without it such a fresh state is refused.
    [string]$FreshStateHoldingApproval = '',
    # M4 (F25 LIVE-5, 2026-10-25): restore every ACL steps e and p saved under <state>\acl-backup-<stamp>\ (icacls
    # /restore, in the order saved: the C:\stock tree first), then stop - no step runs. With -WhatIf: the commands only.
    [string]$RestoreAcl = ''
)

$ErrorActionPreference = 'Stop'
$script:Ps = $PSCmdlet

# ---------------------------------------------------------------- constants
$Bin        = Join-Path $StockRoot 'bin'
$DeployDir  = Join-Path $StockRoot 'deploy'
$Etc        = Join-Path $StockRoot 'etc'
$State      = Join-Path $StockRoot 'state'
$Logs       = Join-Path $StockRoot 'logs'
$BackupDir  = Join-Path $StockRoot "backup\pre-deploy-$Stamp"
$ArchiveDir = Join-Path $Bin "archive-$Stamp"
# M4: the ACL backup steps e and p write before the first ACL pass (Save-AclBackup), -RestoreAcl's input.
$AclBackupDir = Join-Path $State "acl-backup-$Stamp"
$Work       = Join-Path $StockRoot "tmp\deploy-$Stamp"
# -FreshState (owner decision 2026-10-19): what step d deleted of the old Shadow state - no backup of it is kept.
$FreshReceipt = Join-Path $Work 'fresh_state_receipt.json'
# The ops install task (a pinned copy that passes fixed arguments) cannot pass -FreshState: the lead writes
# <state>\ops\install-fresh.<Stamp>.json (stock_install_fresh.v1: stamp, fresh_state true, holding_approval
# '<who> <YYYY-MM-DD>' or empty) beside the install request; this stamp's run then is -FreshState. Owner 2026-10-21.
$FreshRequest = Join-Path $State ("ops\install-fresh.{0}.json" -f $Stamp)
if (-not $FreshState -and (Test-Path -LiteralPath $FreshRequest)) {
    $freshDoc = [System.IO.File]::ReadAllText($FreshRequest) | ConvertFrom-Json
    if ([string]$freshDoc.schema -ne 'stock_install_fresh.v1' -or [string]$freshDoc.stamp -cne $Stamp -or $freshDoc.fresh_state -ne $true) {
        throw "$FreshRequest is not a stock_install_fresh.v1 request of stamp $Stamp with fresh_state true"
    }
    $FreshState = [switch]$true
    if ($freshDoc.holding_approval) {
        $FreshStateHoldingApproval = [string]$freshDoc.holding_approval
        if ($FreshStateHoldingApproval -cnotmatch '^[A-Za-z0-9 ._-]{3,80} 20\d\d-\d\d-\d\d$') {
            throw "$FreshRequest holding_approval '$FreshStateHoldingApproval' is not '<who> <YYYY-MM-DD>' (ASCII)"
        }
    }
}
$StateFile  = Join-Path $Work 'deploy-state.json'
$script:LogFile = Join-Path $Logs "deploy-$Stamp.log"
$VenvPy     = Join-Path $StockRoot 'venv-desk\Scripts\python.exe'
$StateDbPy  = Join-Path $PSScriptRoot 'state_db.py'
$NewWatchdog = Join-Path $PSScriptRoot 'stack-watchdog.ps1'
$StackBoot  = Join-Path $Bin 'stack-boot.cmd'
$SrcTree    = Join-Path $StockRoot 'src'
# The register-g4-tasks.ps1 keys step f registers (DESK-1101 P0-5): the desk report writer, the AI final selection and
# its outcome measurement (P1-9). ai_select_kr (21:30) retired by the owner 2026-11-03: the KR selection runs once,
# pre-open (ai_select_kr_am); the register script disables the old task (its retired list). kr_daily_match (DESK-1101-RUN
# P1-6(a), 11-03): the evening KIS KRX-only daily against the next morning's official D1 - a check, it moves no schedule.
# grade_inputs_us and ai_select_us (11-03): Mon-Fri at the season's KST place of 08:00 / 08:06 ET (were Tue-Sat).
$G4InstallKeys = @('report_worker', 'ai_select_kr_am', 'ai_select_us', 'ai_measure_kr', 'ai_measure_us', 'kr_daily_match', 'grade_inputs_us')
$OperatorToml = Join-Path $Etc 'deploy.toml'
$Ctl        = Join-Path $Bin 'stockctl.exe'
$CtlCfg     = (Join-Path $DeployDir 'stockctl.toml')
$FirstBootCfg = Join-Path $DeployDir 'stockctl.first-boot.toml'
$StackErrLog = Join-Path $Logs 'stack.err.log'
$DeskExe    = Join-Path $Bin 'desk\stock-surface.exe'
$DeskDist   = Join-Path $Repo 'ui\desk\dist'
if (-not $TargetDir) { $TargetDir = Join-Path $Repo 'rust\target' }
$ReleaseDir = Join-Path $TargetDir 'release'
# The repository's own .venv is not a target (AGENTS 5: a repo-tree interpreter counts as the old trading daemon to
# the runner cutover guard and blocks Shadow entries) - the desk's and the dev venv only.
if ($WheelVenvs.Count -eq 0) { $WheelVenvs = @((Join-Path $StockRoot 'venv-desk'), (Join-Path $StockRoot 'venv-dev')) }

# stock-filings: the SEC / DART / open-data collectors the Python jobs call at C:\stock\bin\stock-filings.exe
# (open_data, ownership, statements, ...) - installed, archived and rolled back with the rest.
$Exes = @('stockctl', 'stock-runtime', 'stock-execd', 'stock-surface', 'stock-human', 'stock-stream',
          'stock-broker-view', 'stock-analysis', 'stock-filings', 'stock-migrate', 'release_bundle', 'stock-launch',
          'us-universe', 'stock-research', 'stock-standalone')
$CargoPackages = @('stock-host', 'stock-stream', 'stock-broker-view', 'stock-analysis', 'stock-filings', 'stock-migrate')
# PAPER venue (plan/LIVE.md LIVE-13): with [[paper]] in deploy.toml - declared, off until the owner brings the key
# (no env file = DISABLED PAPER_ENV_MISSING, Shadow runs) - the release also carries the read-only
# kis-paper-probe (stock-broker-kis feature net, no order sender), installed beside the services and
# hashed, archived and installed like every other binary, so the key day needs no build.
$PaperDeclared = (Test-Path -LiteralPath $OperatorToml) -and
                 [regex]::IsMatch((Get-Content -Raw -LiteralPath $OperatorToml), '(?m)^\s*\[\[paper\]\]\s*$')
if ($PaperDeclared) { $Exes += 'kis-paper-probe' }
# LIVE venue (plan/impl/STAGE-BOUNDARIES.md 9-5): with [[live]] in deploy.toml the release also carries
# stock-execd-live.exe - a byte copy of the stock-execd build with kis-paper-order and toss-live-order, under its own
# image name: the live accounts' execd (stockctl.toml [live_execd], --execd-role live, state <state>\live-execd),
# which stockctl starts and stops with execd. Declared = every live account OFF until the owner's LIVE_ENABLE. It needs
# the isolated service identity and never the paper identity exemption - or the owner's same-principal release
# (deploy.toml [deployment] live_same_principal, owner decision 2026-10-25; Assert-LiveIdentity before the build, deploy
# init refuses the same in f): the live execd then runs as the runtime's own user, spawned by stockctl as its own child
# (no scheduled task, no live_execd_task.xml), beside the paper exemption. Unless -NoLiveConnect, step f declares the
# two Toss live accounts and the release (Set-LiveDeclaration), so this release is built and installed with them.
$LiveConnect = -not $NoLiveConnect
$OperatorText = if (Test-Path -LiteralPath $OperatorToml) { Get-Content -Raw -LiteralPath $OperatorToml } else { '' }
$LiveDeclared = $LiveConnect -or [regex]::IsMatch($OperatorText, '(?m)^\s*\[\[live\]\]\s*$')
$LiveSamePrincipal = $LiveDeclared -and ($LiveConnect -or [regex]::IsMatch($OperatorText, '(?m)^\s*live_same_principal\s*='))
if ($LiveDeclared) { $Exes += 'stock-execd-live' }
$LiveExecdState = Join-Path $State 'live-execd'
# Item A (lead 6e 2026-10-14): execd's own state directory (deploy.rs PAPER_EXECD_STATE_DIR) - its execution.sqlite,
# process lock and paper_venue_status.json. stockctl.toml execd_state_dir starts it there; step p moves an install's
# files in (Move-ExecdState); execd refuses to start while execution.sqlite still lies in state (EXECD_STATE_NOT_MOVED).
$PaperExecdState = Join-Path $State 'paper-execd'
# Re-audit 4: how long Stop-LiveTask waits for a live BUY whose cancel is in flight before it ends the task (stockctl's
# own wait is live_config::LIVE_BUY_CANCEL_GRACE, the same minute).
$LiveBuyCancelGraceSeconds = 60
$DeployFiles = @('boot.json', 'shadow_config.json', 'host_deployment.json', 'stockctl.toml',
                 'stockctl.first-boot.toml', 'us_venues.json')
# The isolated live execd runs as its own Windows principal (safety audit HIGH-1): its scheduled task starts it,
# registered once from deploy init's live_execd_task.xml (step p), and stockctl adopts it (run/end through the task,
# control pipe). It is started and stopped only through this task - never Start-Process / Stop-Process. Under the
# same-principal release there is no such task: stockctl spawns it, and step p disables a task left from before (it
# would start a second live execd).
$TaskLiveExecd = @{ Path = '\STOCK\'; Name = 'STOCK Live execd' }
$LiveTaskXml = Join-Path $DeployDir 'live_execd_task.xml'
if ($LiveDeclared -and -not $LiveSamePrincipal) { $DeployFiles += 'live_execd_task.xml' }
# Owner decision 7 (2026-10-15): with [deployment] isolated_service_identity = true ([[live]] forces it) the Shadow /
# paper execd runs as its own Windows account (identities.execd_sid): its scheduled task starts it, registered once from
# deploy init's paper_execd_task.xml (step p), and stockctl adopts it (stockctl.toml [execd_task]: run/end through the
# task, control pipe). It is stopped only through stockctl - its control pipe, schtasks /End as stockctl's own last
# resort; a rollback (no paper holding, its step 0) ends and disables its task. Without the isolation execd is spawned
# by stockctl exactly as before and nothing here touches a paper task.
$IsolatedDeclared = (Test-Path -LiteralPath $OperatorToml) -and
                    [regex]::IsMatch((Get-Content -Raw -LiteralPath $OperatorToml), '(?m)^\s*isolated_service_identity\s*=\s*true\b')
$TaskPaperExecd = @{ Path = '\STOCK\'; Name = 'STOCK Paper execd' }
$PaperTaskXml = Join-Path $DeployDir 'paper_execd_task.xml'
if ($IsolatedDeclared) { $DeployFiles += 'paper_execd_task.xml' }
$ServiceImages = @('stockctl.exe', 'stock-runtime.exe', 'stock-execd.exe', 'stock-stream.exe',
                   'stock-broker-view.exe', 'stock-surface.exe', 'stock-human.exe', 'stock-execd-live.exe')
# The state databases this deploy migrates, and the release constant each one's generation is
# (rust/stock-domain/src/sqlite.rs). The generations themselves are read from the release commit
# (Get-ReleaseGenerations) and from the files (Get-Generations); the backup must be taken before the
# migration and records what it saved (Step-D-Backup).
$StateDbs = [ordered]@{ 'runtime.sqlite' = 'RUNTIME_SCHEMA_VERSION'; 'execution.sqlite' = 'EXECUTION_SCHEMA_VERSION' }
# -FreshState: what step d deletes from state (paths relative to it; "Fresh state" in .DESCRIPTION) - the runner's and
# execd's own state and what they derive from it. Every database name carries its -wal / -shm: a -wal left beside the
# new file would be replayed into it.
$FreshMoveFiles = @(
    'runtime.sqlite', 'runtime.sqlite-wal', 'runtime.sqlite-shm',
    'execution.sqlite', 'execution.sqlite-wal', 'execution.sqlite-shm',
    'paper-execd\execution.sqlite', 'paper-execd\execution.sqlite-wal', 'paper-execd\execution.sqlite-shm',
    'hot_demand.v1.json', 'paper_account_status.json', 'paper_venue_status.json', 'paper-execd\paper_venue_status.json')
$FreshMoveDirs = @('regular_sessions', 'runner_observations')
$GenerationSource = 'rust/stock-domain/src/sqlite.rs'
# The newest generation change this redeploy's notes describe (runtime 17, the runner's display facts); a
# release must contain it - a later one is read, not listed.
$BaselineCommit = '813a9277'
# C:\stock\bin\stack-watchdog.ps1 as installed 2026-09-29 10:21 (restart-budget rule).
$OldWatchdogSha = '1823368953bf5e30117b880deb40edb4e62789079c19e94b194bc995cc1cff53'
# Every watchdog an earlier install put there (step f replaces any of them; anything else is a hand edit): the 09-29
# one, and the 2026-10-04 partial run's (31dcbb640, ASCII only) - installed since, sha of that commit's file; then the
# desk-hold one (68f794082) and the wedged-desk restart (87c4892de, installed 2026-10-19 until F4 changed it 10-25),
# each the commit's file as the working tree holds it (CRLF), which is what Copy-Verified installs.
$KnownWatchdogShas = @($OldWatchdogSha, '668460ea6bb8f8462276725b63cbc080288302f99cea48f5dd20239bba3bc181',
                       'f0f005306763af5a0e1fbfbb154e22d6261fb357b96bdb9108ad94bf9f97ad02',
                       'a1ed2c4254e50fda210bef6d5222dee8c9962230bd2fe3ea8ad7d478a84ab1fc')
$TaskWatchdog = @{ Path = '\STOCK\'; Name = 'STOCK Stack watchdog' }
$TaskRunner   = 'STOCK Rust runner'
$TaskDeskSections = @{ Path = '\STOCK\'; Name = 'STOCK Data desk_sections' }
# The desk's network axes and fast market-data axes in Rust (stock-surface desk-collect, lead 6e 2026-10-14): every
# minute through desk-collect.cmd; desk_sections keeps the slower Python axes every 15 minutes.
$TaskDeskCollect = @{ Path = '\STOCK\'; Name = 'STOCK Data desk_collect' }
# DESK-1101 P0-5: the resident report worker (register-g4-tasks.ps1 report_worker, hourly trigger, PT23H50M) runs
# bin\stock-surface.exe under stock-launch, which c / f / o count as a data job: off from b to j like desk_collect.
$TaskReportWorker = @{ Path = '\STOCK\'; Name = 'STOCK Desk report-worker' }
$TaskSurfaceRefresh = @{ Path = '\STOCK\'; Name = 'STOCK Data surface_refresh' }
# STRATEGY 2's US universe, built monthly (owner 2026-10-05): the 1st at 08:00 KST, us-universe-monthly.cmd (step f) =
# us-universe-refresh.ps1 -SkipWait: us-universe.cmd builds, deploy.toml names the version, deploy init. The task ran
# us-universe.cmd alone until 2026-10-06, which left deploy.toml on the version step f had pinned.
$TaskUsUniverse = @{ Path = '\STOCK\'; Name = 'STOCK US universe monthly' }
# Step f, deploy.toml [deployment] paper_identity_exemption: the owner's decision of 2026-10-05 - execd may hold the
# KIS paper keys as the runtime's own Windows user (deploy.rs paper_identity). The approver is built from code
# points: this script stays ASCII.
$PaperExemptionBy = -join ([char[]]@(0xB300, 0xD45C, 0xB2D8))
$PaperExemptionOn = '2026-10-05'
# Step f, deploy.toml [deployment] live_same_principal and the two [[live]] accounts' approver: the owner's decision of
# 2026-10-25 (Set-LiveDeclaration; deploy.rs live_same_principal) - code points, as above.
$LiveReleaseBy = -join ([char[]]@(0xC815, 0xBBFC))
$LiveReleaseOn = '2026-10-25'
# The runner-input tasks registered disabled on 2026-10-04, to run once Shadow runs: matched by the --phase their
# wrapper takes (scripts/ops/data_jobs/symbol_features.py, runner_inputs.py) - the task names are not in the repo.
$ShadowInputPhases = @('kr_status_hot', 'disclosures_kr', 'disclosures_us')
# What no crate's library build reads (no src/ or build.rs include reaches into them - checked 2026-10-05): a
# change there leaves a stockcore wheel as it was. The 6b97a409 rehearsal test (rust/stock-domain/tests) made
# step a rebuild a wheel whose inputs had not moved.
$WheelInputExcludes = @(':(exclude,glob)rust/*/tests/**', ':(exclude,glob)rust/*/benches/**', ':(exclude,glob)rust/*/examples/**')
# The task runs the wrapper through stock-launch.exe (no window; the wrapper's exit code is the task result -
# `conhost --headless cmd /c` reported 0 for every child, lead 2026-10-04). Other tasks: relaunch-tasks.ps1.
$Launcher = 'C:\stock\bin\stock-launch.exe'
# desk_sections: the producer names from env\trade.env (named loading, trading names dropped - the DART jobs pass the
# same file; the task ran without it until 2026-10-14, lead 6e), the runner's holdings for holding_events.
$DeskSectionsArgs = "C:\stock\bin\data-job.cmd desk_sections --env-file $Repo\env\trade.env --runtime-state C:\stock\state --shadow-config C:\stock\deploy\shadow_config.json"
$DeskSectionsMinutes = 15
$DeskCollectCmd = 'C:\stock\bin\desk-collect.cmd'
$DeskCollectMinutes = 1
$UsUniverseCmd = 'C:\stock\bin\us-universe.cmd'
$UsUniverseRefresh = 'C:\stock\bin\us-universe-refresh.ps1'
$UsUniverseMonthlyCmd = 'C:\stock\bin\us-universe-monthly.cmd'
$Conhost = 'C:\Windows\System32\conhost.exe'
$Schtasks = 'C:\Windows\System32\schtasks.exe'
$CmdExe = 'C:\Windows\System32\cmd.exe'
$DeskHealthUrl = 'http://127.0.0.1:9120/api/v1/health'
$MinFreeMemoryMb = 1536
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)
# Step o's package set: the shared functions (the DB-copy rehearsal dot-sources the same file) and the names -
# -PackageSet, or the one package -PackageStrategy / -PackageVersion name.
. (Join-Path $PSScriptRoot 'package-set.ps1')
# -Rollback's paper check (Get-PaperHoldingReason, shared with the ops buttons; SB-48 D1). Missing = the rollback
# refuses (Invoke-Rollback); nothing else reads it.
$PaperHoldingScript = Join-Path $PSScriptRoot 'paper-holding.ps1'
if (Test-Path -LiteralPath $PaperHoldingScript) { . $PaperHoldingScript }
$PackageSingle = $PSBoundParameters.ContainsKey('PackageStrategy') -or $PSBoundParameters.ContainsKey('PackageVersion')
if ($PackageSingle -and $PSBoundParameters.ContainsKey('PackageSet')) { throw 'step o: -PackageSet, or -PackageStrategy / -PackageVersion - not both' }
$PackageNames = @(if ($PackageSingle) { '{0}@{1}' -f $PackageStrategy, $PackageVersion } else {
                      $PackageSet | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ } })
$RetireNames = @($RetireStrategies | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })

# ---------------------------------------------------------------- helpers
function Log([string]$Message) {
    $text = '{0} {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $Message
    Write-Host $text
    try { [System.IO.File]::AppendAllText($script:LogFile, $text + "`r`n", $Utf8NoBom) } catch { }
}

function Fail([string]$Message) {
    Log "FAILED: $Message"
    throw $Message
}

# A precondition / postcondition. Under -WhatIf a failed check is logged and the dry run goes on.
function Assert([bool]$Condition, [string]$Message) {
    if ($Condition) { return }
    if ($WhatIfPreference) { Log "WHATIF: check would stop the run: $Message"; return }
    Fail $Message
}

# Every state-changing action goes through here: -WhatIf prints it instead.
function Invoke-Change([string]$What, [scriptblock]$Action) {
    if ($script:Ps.ShouldProcess($What)) { & $Action } else { Log "WHATIF: $What" }
}

# Runs a native program; stderr is captured as text (no NativeCommandError under 'Stop').
function Invoke-Native([string]$FilePath, [string[]]$ArgumentList = @(), [string]$OutFile = '') {
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    # Our binaries write UTF-8. PowerShell decodes a native program's output with the console's encoding
    # (cp949 here): 2026-10-21 `stockctl health --json` carried Korean text (stock-stream's investor_interest
    # cut) and the mis-decoded string broke the JSON - steps h and i read the serving stack as down.
    $encoding = $null
    try { $encoding = [Console]::OutputEncoding; [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false) } catch { $encoding = $null }
    try {
        $lines = @(& $FilePath @ArgumentList 2>&1 | ForEach-Object { "$_" })
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $previous
        if ($encoding) { try { [Console]::OutputEncoding = $encoding } catch { } }
    }
    if ($OutFile) { [System.IO.File]::WriteAllText($OutFile, ($lines -join "`r`n") + "`r`n", $Utf8NoBom) }
    return [pscustomobject]@{ ExitCode = $code; Lines = $lines; Text = ($lines -join "`n") }
}

function Get-Sha([string]$Path) {
    # Read-only, and computed with .NET directly: Windows PowerShell 5.1's Get-FileHash resolves paths
    # through ``ForEach-Object ProviderPath``, which -WhatIf skips, so the hash came back null under -WhatIf.
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $null }
    $stream = [System.IO.File]::OpenRead((Get-Item -LiteralPath $Path).FullName)
    try {
        $sha = [System.Security.Cryptography.SHA256]::Create()
        try { return ([System.BitConverter]::ToString($sha.ComputeHash($stream))).Replace('-', '').ToLowerInvariant() }
        finally { $sha.Dispose() }
    } finally { $stream.Dispose() }
}

function Get-TextSha([string]$Text) {
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $bytes = $Utf8NoBom.GetBytes($Text)
    return (($sha.ComputeHash($bytes) | ForEach-Object { $_.ToString('x2') }) -join '')
}

function Read-Json([string]$Path) {
    return ([System.IO.File]::ReadAllText($Path, [System.Text.Encoding]::UTF8) | ConvertFrom-Json)
}

function Write-Utf8([string]$Path, [string]$Text) {
    [System.IO.File]::WriteAllText($Path, $Text, $Utf8NoBom)
}

function Get-DeployState {
    if (Test-Path -LiteralPath $StateFile) { return Read-Json $StateFile }
    return [pscustomobject]@{}
}

function Set-DeployState([string]$Key, $Value) {
    $current = Get-DeployState
    $current | Add-Member -NotePropertyName $Key -NotePropertyValue $Value -Force
    if (-not $WhatIfPreference) {
        New-Item -ItemType Directory -Force -Path $Work | Out-Null
        Write-Utf8 $StateFile ($current | ConvertTo-Json -Depth 8)
    }
}

function Wait-FreeMemory {
    for ($i = 0; $i -lt 60; $i++) {
        $freeMb = [int]((Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1024)
        if ($freeMb -ge $MinFreeMemoryMb) { Log "free physical memory $freeMb MB"; return }
        Log "free physical memory $freeMb MB < $MinFreeMemoryMb MB - waiting 30 s ($($i + 1)/60)"
        Start-Sleep -Seconds 30
    }
    Fail "free physical memory stayed below $MinFreeMemoryMb MB for 30 minutes"
}

function Get-StackProcesses {
    $found = @()
    $launchers = @(Get-CimInstance Win32_Process -Filter "Name='stock-launch.exe'" | ForEach-Object { $_.ProcessId })
    # pid -> parent pid of every process: stock-launch.exe runs a job's .cmd through cmd.exe, so the stack binary's
    # direct parent is cmd.exe, not the launcher (10-27 install b: stock-stream.exe --credit-daily, started 17:40:00
    # under stock-launch -> cmd.exe, read as a stack process; step c re-sent the stop for 5 min and aborted).
    $parents = @{}
    Get-CimInstance Win32_Process | ForEach-Object { $parents[[int]$_.ProcessId] = [int]$_.ParentProcessId }
    $underLauncher = {
        param([int]$processId)
        $at = $processId
        for ($depth = 0; $depth -lt 4; $depth++) {
            if (-not $parents.ContainsKey($at)) { return $false }
            $at = $parents[$at]
            if ($launchers -contains $at) { return $true }
        }
        return $false
    }
    foreach ($image in $ServiceImages) {
        $found += @(Get-CimInstance Win32_Process -Filter "Name='$image'" | ForEach-Object {
            # A data job runs a stack binary under stock-launch.exe (a scheduled task: e.g. stock-stream.exe
            # --credit-daily at 17:40 KST) - not a stockctl child, so no stockctl stop ends it (10-22 install j: step c
            # re-sent the stop for 4 min over a credit job).
            [pscustomobject]@{ Pid = $_.ProcessId; Name = $_.Name; CommandLine = $_.CommandLine; Path = $_.ExecutablePath
                               DataJob = (& $underLauncher $_.ProcessId) }
        })
    }
    return $found
}

# The runner-less supervisors of two stockctl children (C:\stock\bin\stock-standalone.exe). A deploy
# replaces their binaries, so step c stops the enabled ones (stop file + task disabled) and the run's
# end starts them again. 10-06/07 the lead stopped them by hand and did not restart them after an
# install: the desk live view and the US quote tape lost about three hours of the US session.
$Standalones = @(
    @{ Child = 'collector';   Task = 'STOCK Collector standalone' },
    @{ Child = 'broker_view'; Task = 'STOCK Broker view standalone' }
)
$script:StandaloneResume = @()

function Invoke-StandaloneScript([string]$Child, [string]$Switch) {
    $script = if ($StandaloneScript) { $StandaloneScript } else { Join-Path (Join-Path $StockRoot 'bin') 'register-collector-standalone.ps1' }
    $r = Invoke-Native 'powershell.exe' @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $script, '-Child', $Child, $Switch)
    foreach ($line in $r.Lines) { Log "  standalone ${Child}: $line" }
    return $r.ExitCode
}

function Stop-Standalones {
    foreach ($s in $Standalones) {
        $task = Get-TaskOrNull '\STOCK\' $s.Task
        if ($null -eq $task -or $task.State -eq 'Disabled') { continue }
        Invoke-Change "stop standalone $($s.Child) for the install (restarted at the end of this run)" {
            Assert ((Invoke-StandaloneScript $s.Child '-Stop') -eq 0) "standalone $($s.Child) did not stop"
        }
        $script:StandaloneResume += $s.Child
    }
}

function Resume-Standalones {
    foreach ($child in $script:StandaloneResume) {
        Invoke-Change "re-register and start standalone $child" {
            $code = Invoke-StandaloneScript $child '-Run'
            if ($code -ne 0) { Log "WARNING standalone $child did not start (exit $code) - run C:\stock\bin\register-collector-standalone.ps1 -Child $child -Run" }
        }
    }
}

function Get-DeskServeProcesses {
    return @(Get-CimInstance Win32_Process -Filter "Name='stock-surface.exe'" |
        Where-Object { $_.CommandLine -and $_.CommandLine -match ' serve ' })
}

function Get-Health([string]$Config = 'C:/stock/deploy/stockctl.toml') {
    $result = Invoke-Native $Ctl @('health', 'C:/stock/state', '--config', $Config, '--json')
    try { return ($result.Text | ConvertFrom-Json) } catch { return $null }
}

# The core of the stack serves: supervisor SERVING, runtime and execd linked, host safety verified, no fault.
function Test-CoreServing($Health) {
    if (-not $Health) { return $false }
    $sup = $Health.documents.stockctl
    $rt = $Health.documents.'stock-runtime'.snapshot
    $ex = $Health.documents.'stock-execd'.snapshot
    if (-not $sup -or -not $rt -or -not $ex) { return $false }
    return ($sup.phase -eq 'SERVING' -and $rt.host_safety_verified -eq $true -and $ex.host_safety_verified -eq $true -and
            $rt.execution_connected -eq $true -and $ex.execution_connected -eq $true -and
            $null -eq $rt.fault -and $null -eq $ex.fault)
}

function Get-HealthRows {
    $result = Invoke-Native $Ctl @('health', 'C:/stock/state', '--config', 'C:/stock/deploy/stockctl.toml')
    return $result.Text
}

# Item A: where a state database is, relative to state - execution.sqlite in execd's own directory once step p moved
# it there (deploy.rs execd_state_dir, the readers' rule), else in state (an install not moved yet); every other
# directly in state.
function Get-StateDbRel([string]$Name) {
    if ($Name -eq 'execution.sqlite' -and (Test-Path -LiteralPath (Join-Path $PaperExecdState $Name) -PathType Leaf)) {
        return "paper-execd\$Name"
    }
    return $Name
}

function Get-StateDbPath([string]$Name) {
    return (Join-Path $State (Get-StateDbRel $Name))
}

function Get-Generations {
    $dbArgs = @($StateDbPy, 'generation')
    foreach ($name in $StateDbs.Keys) { $dbArgs += @('--db', (Get-StateDbPath $name)) }
    $result = Invoke-Native $VenvPy $dbArgs
    Assert ($result.ExitCode -eq 0) "generation read failed: $($result.Text)"
    $doc = $result.Text | ConvertFrom-Json
    $out = @{}
    foreach ($name in $StateDbs.Keys) { $out[$name] = $doc.generations.(Get-StateDbPath $name) }
    return $out
}

# The generations the release opens the databases at: its own constants, read from the release commit
# (deploy-state.json's, recorded by step a; else -Commit; else HEAD of -Repo). Read-only.
function Get-ReleaseGenerations {
    $st = Get-DeployState
    $rev = if ($st.commit) { [string]$st.commit } elseif ($Commit) { $Commit } else { 'HEAD' }
    $src = Invoke-Native 'git' @('-C', $Repo, 'show', "${rev}:$GenerationSource")
    if ($src.ExitCode -ne 0) { Fail "cannot read $GenerationSource at ${rev}: $($src.Text)" }
    $out = @{}
    foreach ($name in $StateDbs.Keys) {
        $const = $StateDbs[$name]
        $hit = [regex]::Match($src.Text, "pub const $const\s*:\s*i64\s*=\s*(\d+)\s*;")
        if (-not $hit.Success) { Fail "$const not found in $GenerationSource at $rev" }
        $out[$name] = [int]$hit.Groups[1].Value
    }
    return $out
}

function Get-TaskOrNull([string]$Path, [string]$Name) {
    return (Get-ScheduledTask -TaskPath $Path -TaskName $Name -ErrorAction SilentlyContinue)
}

# Re-audit 1d: why an adopted execd's task's own security descriptor ($Spec: $TaskLiveExecd, or $TaskPaperExecd - owner
# decision 7) is not the rendered one, or $null when it is - its owner Administrators or SYSTEM (an owner may rewrite the
# DACL), write or delete for them alone (a task anybody else may change would run any command as that execd's account),
# the runtime's principal read and run at most. Read through the Task Scheduler service (the registered task's SDDL,
# owner and DACL).
function Get-ExecdTaskSddlFault($Spec, [string]$RuntimeSid) {
    try {
        $service = New-Object -ComObject 'Schedule.Service'
        $service.Connect()
        $folder = $service.GetFolder($Spec.Path.TrimEnd('\'))
        $registered = $folder.GetTask($Spec.Name)
        $sddl = [string]$registered.GetSecurityDescriptor(5)
        $sd = New-Object System.Security.AccessControl.RawSecurityDescriptor($sddl)
    } catch { return "its security descriptor does not read: $($_.Exception.Message)" }
    $owner = if ($sd.Owner) { $sd.Owner.Value } else { '<none>' }
    if (@('S-1-5-32-544', 'S-1-5-18') -notcontains $owner) { return "its owner is $owner, not Administrators or SYSTEM ($sddl)" }
    if ($null -eq $sd.DiscretionaryAcl) { return "it has a NULL DACL: everybody may change it ($sddl)" }
    # Write data, append, write EA, delete child, write attributes, DELETE, WRITE_DAC, WRITE_OWNER, generic all/write.
    $writeOrDelete = [long](0x2 -bor 0x4 -bor 0x10 -bor 0x40 -bor 0x100 -bor 0x10000 -bor 0x40000 -bor 0x80000 -bor 0x10000000 -bor 0x40000000)
    # FRFX (file read + file execute) and generic read / execute: what the runtime may hold.
    $readRun = [long]0x1200A9 + [long]0x20000000 + [long]2147483648
    foreach ($ace in @($sd.DiscretionaryAcl)) {
        if ($ace.AceQualifier -eq [System.Security.AccessControl.AceQualifier]::AccessDenied) { continue }
        if ($ace -isnot [System.Security.AccessControl.CommonAce] -or
            $ace.AceQualifier -ne [System.Security.AccessControl.AceQualifier]::AccessAllowed) {
            return "its DACL holds an entry this check does not read ($sddl)"
        }
        $who = $ace.SecurityIdentifier.Value
        $mask = [long][BitConverter]::ToUInt32([BitConverter]::GetBytes([int]$ace.AccessMask), 0)
        if (@('S-1-5-32-544', 'S-1-5-18') -contains $who) { continue }
        if ($who -eq $RuntimeSid) {
            if (($mask -band (-bnot $readRun)) -ne 0) { return "the runtime's principal holds more than read and run on it ($sddl)" }
            continue
        }
        if (($mask -band $writeOrDelete) -ne 0) { return "$who may write or delete it ($sddl)" }
    }
    return $null
}

# An adopted execd's task ($Spec) as deploy init rendered it (step p): principal SID, its one action, password logon, and
# (re-audit 1d, with $RuntimeSid) its own security descriptor (Get-ExecdTaskSddlFault).
function Test-ExecdTask($Spec, $Task, [string]$Sid, [string]$Execute, [string]$Arguments, [string]$RuntimeSid = '') {
    if (-not $Task) { return $false }
    if ($RuntimeSid) {
        $fault = Get-ExecdTaskSddlFault $Spec $RuntimeSid
        if ($fault) { Log "$($Spec.Name) task security: $fault"; return $false }
    }
    $user = [string]$Task.Principal.UserId
    $taskSid = ''
    try {
        $taskSid = if ($user -match '^S-1-') { $user } else {
            ([System.Security.Principal.NTAccount]$user).Translate([System.Security.Principal.SecurityIdentifier]).Value
        }
    } catch { $taskSid = '' }
    $actions = @($Task.Actions)
    return ($taskSid -eq $Sid) -and ($actions.Count -eq 1) -and ([string]$actions[0].Execute -eq $Execute) -and
           ([string]$actions[0].Arguments -eq $Arguments) -and ([string]$Task.Principal.LogonType -eq 'Password')
}

# Re-audit 4: the BUYs the live execd's status file states may still work at the broker (venues[].working_buys, each
# with its account). $null when the file does not read, is another schema, states no working_buys (an older execd) or
# is older than $MaxAgeSeconds (a live execd that no longer writes it): what works is then unknown.
function Get-LiveWorkingBuys([int]$MaxAgeSeconds = 90) {
    $path = Join-Path $LiveExecdState 'live_venue_status.json'
    if (-not (Test-Path -LiteralPath $path)) { return $null }
    try { $doc = [System.IO.File]::ReadAllText($path) | ConvertFrom-Json } catch { return $null }
    if ([string]$doc.schema -ne 'live_venue_status.v1') { return $null }
    $nowNs = [long]([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()) * 1000000
    if (($nowNs - [long]$doc.produced_at_ns) -gt ([long]$MaxAgeSeconds * 1000000000)) { return $null }
    $buys = New-Object System.Collections.ArrayList
    foreach ($venue in @($doc.venues)) {
        if ($null -eq $venue.PSObject.Properties['working_buys']) { return $null }
        foreach ($buy in @($venue.working_buys | Where-Object { $null -ne $_ })) {
            [void]$buys.Add([pscustomobject]@{ Account = [string]$venue.account_id; Intent = [string]$buy.intent_id
                                                Order = [string]$buy.order_id; State = [string]$buy.state
                                                CancelSent = [bool]$buy.cancel_sent })
        }
    }
    return ,$buys.ToArray()
}

# Re-audit 4: what a forced end of the live execd's task may leave working - stated loudly here and recorded beside its
# state (live_forced_stop.json, schema live_forced_stop.v1, the record stockctl writes too). The next boot states it and
# restates every order that worked from its own row before a fill is stepped. $Buys = Get-LiveWorkingBuys's answer.
function Write-LiveForcedStop($Buys) {
    $nowNs = [long]([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()) * 1000000
    $unknown = $null
    $list = $null
    if ($null -eq $Buys) {
        $unknown = 'the live status file does not read, is stale or states no working_buys'
        Log 'LIVE_EXECD_FORCED_STOP: the BUYs the live execd may leave working are UNKNOWN - check the broker screen now'
    } else {
        $list = @($Buys | ForEach-Object { [ordered]@{ account_id = $_.Account; intent_id = $_.Intent; order_id = $_.Order
                                                       state = $_.State; cancel_sent = $_.CancelSent } })
        foreach ($b in @($Buys)) {
            Log ("LIVE_EXECD_FORCED_STOP: BUY {0} of {1} (order {2}, {3}, cancel sent {4}) may still work at the broker and fill while the stack is down - check the broker screen now" -f
                 $b.Intent, $b.Account, $b.Order, $b.State, $b.CancelSent)
        }
    }
    $record = [ordered]@{ schema = 'live_forced_stop.v1'; forced_by = 'deploy-20261006.ps1 Stop-LiveTask'
                          forced_at_ns = $nowNs; working_buys = $list; unknown_reason = $unknown }
    $file = Join-Path $LiveExecdState 'live_forced_stop.json'
    Invoke-Change "record $file" { Write-Utf8 $file ($record | ConvertTo-Json -Depth 5) }
}

# Stops the live execd through its task (Stop-ScheduledTask; never Stop-Process) and waits up to $Seconds for its
# process to leave. $true when no live execd process is left (or there is no task and none runs). Re-audit 4: the task is
# not ended while the live execd's status file states a BUY whose cancel is in flight (a draining live execd cancels its
# BUYs first), for at most $LiveBuyCancelGraceSeconds; a BUY still working then - or none known - is stated loudly and
# recorded for the next boot before the task ends.
function Stop-LiveTask([int]$Seconds) {
    $task = Get-TaskOrNull $TaskLiveExecd.Path $TaskLiveExecd.Name
    $live = { @(Get-CimInstance Win32_Process -Filter "Name='stock-execd-live.exe'") }
    if (@(& $live).Count -eq 0) { return $true }
    if (-not $task -and -not $LiveSamePrincipal) { Log 'a stock-execd-live.exe process runs but no live execd task exists to stop it'; return $false }
    $graceUntil = (Get-Date).AddSeconds($LiveBuyCancelGraceSeconds)
    while (-not $WhatIfPreference -and (Get-Date) -lt $graceUntil) {
        if (@(& $live).Count -eq 0) { Log 'live execd left while its BUY cancels settled'; return $true }
        $buys = Get-LiveWorkingBuys
        $inFlight = if ($null -eq $buys) { 0 } else { @($buys | Where-Object { $_.CancelSent }).Count }
        if ($inFlight -eq 0) { break }
        Log "live execd: $inFlight BUY cancel(s) in flight - its task is not ended yet"
        Start-Sleep -Seconds 2
    }
    $buys = Get-LiveWorkingBuys
    if ($null -eq $buys -or @($buys).Count -gt 0) { Write-LiveForcedStop $buys }
    if ($task) { return (Stop-ExecdTask $TaskLiveExecd 'stock-execd-live.exe' $Seconds) }
    # The same-principal release: the runtime's own user's process, stockctl's child, left after stockctl - ended as
    # stockctl's own last resort ends it (the forced-stop record above first).
    foreach ($p in @(& $live)) {
        Invoke-Change "stop stock-execd-live.exe pid $($p.ProcessId) (stockctl's child left without it; same-principal release)" {
            Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue
        }
    }
    $until = (Get-Date).AddSeconds($Seconds)
    while (-not $WhatIfPreference -and @(& $live).Count -gt 0 -and (Get-Date) -lt $until) { Start-Sleep -Seconds 1 }
    return ($WhatIfPreference -or @(& $live).Count -eq 0)
}

# Ends an adopted execd's task ($Spec: Stop-ScheduledTask; never Stop-Process - it runs as another account, and the task
# is its one handle) and waits up to $Seconds for its image ($Image) to leave. $true when none is left (or there is no
# task and none runs). Stop-LiveTask's end; the isolated paper execd's only in a rollback (Invoke-Rollback, no paper
# holding) - otherwise it stops through stockctl's control pipe.
function Stop-ExecdTask($Spec, [string]$Image, [int]$Seconds) {
    $up = { @(Get-CimInstance Win32_Process -Filter "Name='$Image'") }
    if (@(& $up).Count -eq 0) { return $true }
    $full = "$($Spec.Path)$($Spec.Name)"
    if (-not (Get-TaskOrNull $Spec.Path $Spec.Name)) { Log "a $Image process runs but no task $full exists to stop it"; return $false }
    Invoke-Change "Stop-ScheduledTask $full" { Stop-ScheduledTask -TaskPath $Spec.Path -TaskName $Spec.Name }
    if ($WhatIfPreference) { return $true }
    for ($i = 0; $i -lt $Seconds; $i += 2) {
        if (@(& $up).Count -eq 0) { Log "$Image stopped through its task $full"; return $true }
        Start-Sleep -Seconds 2
    }
    Log "$Image is still up $Seconds s after Stop-ScheduledTask $full"
    return $false
}

function Wait-TaskIdle([string]$Path, [string]$Name, [int]$Seconds) {
    for ($i = 0; $i -lt $Seconds; $i += 5) {
        $task = Get-TaskOrNull $Path $Name
        if (-not $task -or $task.State -ne 'Running') { return $true }
        Start-Sleep -Seconds 5
    }
    return $false
}

function Read-LogFrom([string]$Path, [long]$Offset) {
    $stream = New-Object System.IO.FileStream($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read,
        ([System.IO.FileShare]::ReadWrite -bor [System.IO.FileShare]::Delete))
    try {
        if ($Offset -gt $stream.Length) { $Offset = 0 }
        [void]$stream.Seek($Offset, [System.IO.SeekOrigin]::Begin)
        $reader = New-Object System.IO.StreamReader($stream, [System.Text.Encoding]::UTF8)
        return $reader.ReadToEnd()
    } finally { $stream.Dispose() }
}

# The stack's own log. With stockctl.toml [log] (deploy.toml [supervisor] log_dir, step f) `stockctl start` points its
# stderr at a pipe before any child starts and drains every child's lines into <dir>\stack.log, rotated at
# max_bytes / each local day (rust/stock-host/src/supervisor/log_capture.rs); runner-start.cmd's stack.err.log then
# holds only its own markers and stockctl's final error. Without [log] the children write into stack.err.log.
function Get-StackLogPath([string]$Config = $CtlCfg) {
    if (Test-Path -LiteralPath $Config) {
        $toml = [System.IO.File]::ReadAllText($Config)
        $table = [regex]::Match($toml, '(?ms)^\[log\]\s*$(?<body>.*?)(?=^\[|\z)')
        if ($table.Success) {
            $dir = [regex]::Match($table.Groups['body'].Value, '(?m)^dir\s*=\s*["''](?<d>[^"'']+)["'']')
            if ($dir.Success) { return (Join-Path $dir.Groups['d'].Value.Replace('/', '\') 'stack.log') }
        }
    }
    return $StackErrLog
}

# What the stack wrote to $Path since $Offset (its length before the start), across a rotation: log_capture renames
# the live file to <stem>.<YYYYMMDD-HHMMSS>[-N].log and opens a new one, so the rest of the file the offset belongs to
# is the oldest rotated file written since $Since, then every later one, then the live file from its start. Returns
# the text and the files read (for a check that finds nothing to say where it looked).
function Read-StackLogSince([string]$Path, [long]$Offset, [datetime]$Since) {
    $dir = Split-Path -Parent $Path
    $stem = [System.IO.Path]::GetFileNameWithoutExtension($Path)
    $shape = '^{0}\.\d{{8}}-\d{{6}}(-\d+)?\.log$' -f [regex]::Escape($stem)
    $rotated = @(Get-ChildItem -LiteralPath $dir -File -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -match $shape -and $_.LastWriteTime -ge $Since } | Sort-Object LastWriteTime, Name)
    $text = ''
    $read = @()
    for ($i = 0; $i -lt $rotated.Count; $i++) {
        $from = if ($i -eq 0) { $Offset } else { 0 }
        $text += Read-LogFrom $rotated[$i].FullName $from
        $read += ('{0} from byte {1}' -f $rotated[$i].FullName, $from)
    }
    if (Test-Path -LiteralPath $Path) {
        # A live file shorter than the offset is a new one (Read-LogFrom then reads it whole).
        $from = if ($rotated.Count -gt 0) { 0 } else { $Offset }
        $text += Read-LogFrom $Path $from
        $read += ('{0} from byte {1} of {2}' -f $Path, $from, (Get-Item -LiteralPath $Path).Length)
    } else {
        $read += "$Path (absent)"
    }
    return [pscustomobject]@{ Text = $text; Read = $read }
}

# The cutover inventory's interpreter rule (rust/stock-host/src/cutover.rs role_of): a python.exe / pythonw.exe /
# python3.exe / pythonw3.exe / py.exe whose image lies under host_deployment.json's legacy_root - the repository, so
# a session's pytest on its .venv included - or whose image cannot be read is a legacy daemon. The runtime then
# refuses its boot ("old Python daemon count must be zero"), which costs the supervisor's restart budget, and
# withdraws READY while one runs. Checked before a start so the run stops with the list instead.
function Get-LegacyInterpreters {
    $hd = Read-Json (Join-Path $DeployDir 'host_deployment.json')
    $root = [System.IO.Path]::GetFullPath(([string]$hd.legacy_root).Replace('/', '\')).TrimEnd('\') + '\'
    $names = @('python.exe', 'pythonw.exe', 'python3.exe', 'pythonw3.exe', 'py.exe')
    return @(Get-CimInstance Win32_Process | Where-Object { $names -contains ([string]$_.Name).ToLowerInvariant() } |
        Where-Object { -not $_.ExecutablePath -or $_.ExecutablePath.StartsWith($root, [StringComparison]::OrdinalIgnoreCase) } |
        ForEach-Object { [pscustomobject]@{ Pid = $_.ProcessId; Image = $_.ExecutablePath; Parent = $_.ParentProcessId } })
}

function Assert-NoLegacyInterpreters([string]$Before) {
    $found = @(Get-LegacyInterpreters)
    foreach ($p in $found) {
        Log ("  legacy interpreter #{0} (parent #{1}): {2}" -f $p.Pid, $p.Parent, $(if ($p.Image) { $p.Image } else { '(image unreadable - counted, as the runtime counts it)' }))
    }
    Assert ($found.Count -eq 0) ("{0}: {1} interpreter(s) under the legacy root or unreadable (listed above) - the runtime would refuse its boot; stop them (a development session runs C:\stock\venv-dev\Scripts\python.exe instead) and run this step again" -f $Before, $found.Count)
}

function Copy-Verified([string]$Source, [string]$Destination) {
    $want = Get-Sha $Source
    Assert ($null -ne $want) "missing $Source"
    Invoke-Change "copy $Source -> $Destination" {
        $dir = Split-Path -Parent $Destination
        if (-not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
        Copy-Item -LiteralPath $Source -Destination $Destination -Force
    }
    if (-not $WhatIfPreference) {
        Assert ((Get-Sha $Destination) -eq $want) "copy of $Source to $Destination does not match its sha256"
    }
    return $want
}

function Invoke-Robocopy([string]$Source, [string]$Destination) {
    $result = Invoke-Native 'C:\Windows\System32\robocopy.exe' @($Source, $Destination, '/MIR', '/NFL', '/NDL', '/NP', '/R:2', '/W:2')
    Assert ($result.ExitCode -lt 8) "robocopy $Source -> $Destination exit $($result.ExitCode)"
}

# A running image cannot be overwritten but it can be renamed (measured 2026-10-05): a binary a task is running -
# stock-launch.exe runs every \STOCK\ task, stock-analysis.exe the edge and screen-input jobs - is renamed aside and
# the new build copied in. The running process keeps the renamed file, the next start takes the new one; l lists
# what is left to delete.
function Test-FileInUse([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $false }
    try { $s = [System.IO.File]::Open($Path, 'Open', 'ReadWrite', 'None'); $s.Dispose(); return $false } catch { return $true }
}

function Install-Binary([string]$Source, [string]$Destination) {
    $want = Get-Sha $Source
    if ($null -ne $want -and (Get-Sha $Destination) -eq $want) { return $want }
    if (Test-FileInUse $Destination) {
        $aside = '{0}.replaced-{1}-{2}' -f (Split-Path -Leaf $Destination), $Stamp, (Get-Date -Format 'HHmmss')
        Invoke-Change "rename $Destination (in use) -> $aside" { Rename-Item -LiteralPath $Destination -NewName $aside }
    }
    return (Copy-Verified $Source $Destination)
}

function Get-TreeManifest([string]$Root) {
    $rootFull = (Resolve-Path -LiteralPath $Root).Path.TrimEnd('\')
    $lines = Get-ChildItem -LiteralPath $rootFull -Recurse -File | ForEach-Object {
        $relative = './' + $_.FullName.Substring($rootFull.Length + 1).Replace('\', '/')
        [pscustomobject]@{ Rel = $relative; Sha = (Get-Sha $_.FullName) }
    } | Sort-Object -Property Rel -CaseSensitive | ForEach-Object { '{0} *{1}' -f $_.Sha, $_.Rel }
    return (($lines -join "`n") + "`n")
}

function Get-RunnerProcesses {
    return @(Get-StackProcesses | Where-Object { -not $_.DataJob -and ($_.Name -ne 'stock-surface.exe' -or -not ($_.CommandLine -match ' serve ')) })
}

# Step c: a data job holding a stack binary (Get-StackProcesses .DataJob) is waited for - the install replaces that
# binary, and a job ends on its own in minutes - up to $Seconds; one still running then is named and the step fails
# (10-22: a credit job sat at 0 CPU for 10 min - hung - and was ended by hand). Never ended here: its writes are its own.
# 1200 s: the 17:40 credit job ran 633-818 s from 10-19 to 10-27.
function Wait-DataJobs([int]$Seconds = 1200) {
    $jobs = @(Get-StackProcesses | Where-Object { $_.DataJob })
    if ($jobs.Count -eq 0) { return }
    Log ("data job(s) on stack binaries, waiting up to {0} s: {1}" -f $Seconds, (($jobs | ForEach-Object { "$($_.Name)#$($_.Pid) $($_.CommandLine)" }) -join '; '))
    if ($WhatIfPreference) { return }
    $started = Get-Date
    while (((Get-Date) - $started).TotalSeconds -lt $Seconds) {
        Start-Sleep -Seconds 10
        $jobs = @(Get-StackProcesses | Where-Object { $_.DataJob })
        if ($jobs.Count -eq 0) { Log ("data jobs done after {0:n0} s" -f ((Get-Date) - $started).TotalSeconds); return }
    }
    Fail ("data job(s) still running after {0} s - a hung job is ended by hand (Stop-Process) and its task run again later: {1}" -f $Seconds,
          (($jobs | ForEach-Object { "$($_.Name)#$($_.Pid) $($_.CommandLine)" }) -join '; '))
}

# The audited stop, re-issued every $RetrySeconds while a stack process is alive, up to $TimeoutSeconds.
# One `stockctl stop` can fail with "human IPC timeout; command remains recoverable" when the runtime's
# loop is slow (2026-10-04: five in a row, the sixth applied). Re-issuing is safe: each attempt is a new
# audited STOP command (60 s TTL), stock-human first re-sends every command still pending in human.sqlite,
# and a runtime that already took a STOP returns its receipt instead of taking it again.
# Owner decision 7: an isolated paper execd (stock-execd.exe under isolated_service_identity = true) stops through
# stockctl's control pipe alone - this function never ends its task, except with -EndPaperTask, which only a rollback
# passes (no paper holding or working order, Invoke-Rollback step 0); without it one left up without stockctl is named
# and the stop fails.
# The audited stop's documented recovery when it strands (2026-10-12 step o, 2026-10-23 install 20261023a): the
# runtime already exited, and stockctl (phase FAILED) holds only an execd whose drain waits at
# RECONCILE_PENDING_BROKER on findings no exited runtime can resolve - every further stop is refused with "human
# runtime pipe unavailable". Only then, and only past step c's holding check (a paper account's positions alone, every
# held market shut), the two are ended: execd's books are durable (the next boot opens with dirty_restart and reconciles
# with the broker), and nothing could fill meanwhile. Any other process left, or another fault, stays a refusal.
function Stop-StrandedDrain {
    $alive = @(Get-RunnerProcesses)
    if ($alive.Count -eq 0) { return $true }
    $names = @($alive | ForEach-Object { $_.Name } | Sort-Object -Unique)
    $others = @($names | Where-Object { $_ -ne 'stockctl.exe' -and $_ -ne 'stock-execd.exe' })
    if ($others.Count -gt 0) { Log ("stranded-drain recovery not taken: other processes alive ({0})" -f ($others -join ', ')); return $false }
    $health = 'C:\stock\state\health\stockctl.json'
    $doc = $null
    try { $doc = [System.IO.File]::ReadAllText($health) | ConvertFrom-Json } catch { Log "stranded-drain recovery not taken: $health unread - $_"; return $false }
    if ([string]$doc.phase -ne 'FAILED' -or [string]$doc.fault -notmatch 'STOCK_EXECD next RECONCILE_PENDING_BROKER held') {
        Log ("stranded-drain recovery not taken: stockctl phase {0}, fault {1}" -f $doc.phase, $doc.fault)
        return $false
    }
    Log ("stranded drain - runtime exited, stockctl FAILED ({0}); ending {1}" -f $doc.fault,
         (($alive | ForEach-Object { "$($_.Name)#$($_.Pid)" }) -join ', '))
    foreach ($p in $alive) {
        Invoke-Change "end $($p.Name)#$($p.Pid) (stranded drain)" { Stop-Process -Id $p.Pid -Force -ErrorAction SilentlyContinue }
    }
    if ($WhatIfPreference) { return $true }
    $until = (Get-Date).AddSeconds(30)
    while ((Get-Date) -lt $until) {
        if (@(Get-RunnerProcesses).Count -eq 0) { Log 'stack stopped (stranded drain ended)'; return $true }
        Start-Sleep -Seconds 2
    }
    Log ("stranded drain: still alive after 30 s: {0}" -f ((@(Get-RunnerProcesses) | ForEach-Object { "$($_.Name)#$($_.Pid)" }) -join ', '))
    return $false
}

function Stop-Stack([int]$TimeoutSeconds, [int]$RetrySeconds = 15, [string]$Config = 'C:/stock/deploy/stockctl.toml',
                    [switch]$EndPaperTask) {
    $alive = @(Get-RunnerProcesses)
    if ($alive.Count -eq 0) { Log 'stack: no runner process'; return $true }
    Log ("stack processes: " + (($alive | ForEach-Object { "$($_.Name)#$($_.Pid)" }) -join ', '))
    $started = Get-Date
    $attempt = 0
    while ($true) {
        $attempt++
        $issued = Get-Date
        Invoke-Change "stockctl stop (audited human pipe), attempt $attempt" {
            $r = Invoke-Native $Ctl @('stop', 'C:/stock/state', '--namespace', $Namespace, '--runtime-sid', $RuntimeSid,
                                      '--account', $Account, '--config', $Config)
            Log ("stockctl stop attempt {0} exit={1} after {2:N0} s: {3}" -f $attempt, $r.ExitCode, ((Get-Date) - $issued).TotalSeconds, $r.Text)
        }
        if ($WhatIfPreference) { return $true }
        # Until the next attempt is due: poll the processes every 2 s.
        while (((Get-Date) - $issued).TotalSeconds -lt $RetrySeconds) {
            if (@(Get-RunnerProcesses).Count -eq 0) { Log "stack stopped (attempt $attempt)"; return $true }
            if (((Get-Date) - $started).TotalSeconds -ge $TimeoutSeconds) { break }
            Start-Sleep -Seconds 2
        }
        $alive = @(Get-RunnerProcesses)
        if ($alive.Count -eq 0) { Log "stack stopped (attempt $attempt)"; return $true }
        # stockctl is gone and only the live execd is left (not adopted, or its STOP not followed): it is stopped
        # through its own task - never Stop-Process (it runs as another account, and the task is its one handle).
        # An isolated paper execd left with it is ended through its task only with -EndPaperTask (a rollback).
        $paperLeft = @($alive | Where-Object { $IsolatedDeclared -and $_.Name -eq 'stock-execd.exe' })
        if (@($alive | Where-Object { $_.Name -ne 'stock-execd-live.exe' -and $paperLeft -notcontains $_ }).Count -eq 0) {
            if ($paperLeft.Count -gt 0 -and -not $EndPaperTask) {
                Log ("the isolated paper execd ({0}) is up without stockctl: it stops through stockctl's control pipe - start the stack and stop it again, or -Rollback (which ends its task once no paper holding remains)" -f
                     (($paperLeft | ForEach-Object { "$($_.Name)#$($_.Pid)" }) -join ', '))
            } else {
                $paperDown = ($paperLeft.Count -eq 0) -or (Stop-ExecdTask $TaskPaperExecd 'stock-execd.exe' 60)
                $through = if ($paperLeft.Count -gt 0) { 'the adopted execds through their tasks' } else { 'the live execd through its task' }
                if ($paperDown -and (Stop-LiveTask 60)) { Log "stack stopped (attempt $attempt; $through)"; return $true }
            }
        }
        if (((Get-Date) - $started).TotalSeconds -ge $TimeoutSeconds) {
            Log ("stack still alive after {0} s and {1} stop attempts: {2}" -f $TimeoutSeconds, $attempt,
                 (($alive | ForEach-Object { "$($_.Name)#$($_.Pid)" }) -join ', '))
            return $false
        }
        Log ("stack still alive after attempt {0}: {1}" -f $attempt, (($alive | ForEach-Object { "$($_.Name)#$($_.Pid)" }) -join ', '))
    }
}

# ---------------------------------------------------------------- stockcore wheel
# The workspace crates of a `cargo tree -p stock-py --prefix none --format {p}` listing, as repository paths, with
# the workspace files every build reads: the inputs of the stock-py build.
function ConvertTo-StockPyInputs([string[]]$Lines, [string]$RustRoot) {
    $root = $RustRoot.TrimEnd('\') + '\'
    $found = @{}
    foreach ($l in $Lines) {
        $m = [regex]::Match($l, '\((?<p>[A-Za-z]:\\[^)]+)\)')
        if ($m.Success -and $m.Groups['p'].Value.StartsWith($root, [System.StringComparison]::OrdinalIgnoreCase)) {
            $found['rust/' + $m.Groups['p'].Value.Substring($root.Length).Replace('\', '/')] = $true
        }
    }
    if (-not $found.ContainsKey('rust/stock-py')) { return @() }
    return @(@($found.Keys | Sort-Object) + @('rust/Cargo.toml', 'rust/Cargo.lock', 'rust/rust-toolchain.toml', 'rust/.cargo'))
}

# cargo tree resolves the crates from Cargo.lock; nothing is built.
function Get-StockPyInputs {
    Push-Location (Join-Path $Repo 'rust')
    try {
        $r = Invoke-Native 'cargo' @('tree', '--locked', '--offline', '-p', 'stock-py', '-e', 'normal,build', '--prefix', 'none', '--format', '{p}')
    } finally { Pop-Location }
    Assert ($r.ExitCode -eq 0) "cargo tree -p stock-py exit $($r.ExitCode): $($r.Text)"
    $inputs = ConvertTo-StockPyInputs $r.Lines (Join-Path $Repo 'rust')
    Assert ($inputs.Count -gt 0) "cargo tree -p stock-py named no rust/stock-py: $($r.Text)"
    return $inputs
}

# The stockcore.pyd digest inside a wheel, and in an environment.
function Get-WheelPydSha([string]$WheelPath) {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [System.IO.Compression.ZipFile]::OpenRead($WheelPath)
    try {
        $entry = $zip.Entries | Where-Object { $_.FullName -eq 'stockcore/stockcore.pyd' } | Select-Object -First 1
        if (-not $entry) { return $null }
        $s = $entry.Open()
        try { return ((([System.Security.Cryptography.SHA256]::Create().ComputeHash($s)) | ForEach-Object { $_.ToString('x2') }) -join '') }
        finally { $s.Dispose() }
    } finally { $zip.Dispose() }
}

function Get-VenvPydSha([string]$Venv) {
    return (Get-Sha (Join-Path $Venv 'Lib\site-packages\stockcore\stockcore.pyd'))
}

# The wheel this release uses: one under -WheelRoot whose directory names a commit (an ancestor of the release)
# from which no stock-py build input differs ($WheelInputExcludes aside) - first the one whose stockcore.pyd
# venv-desk already holds (f then installs nothing; a rebuild from the same inputs is another pyd, its PE
# timestamp), then the release's own directory, then the newest such commit - or, none, one built here from this
# tree (clean under rust/, checked in a) into <WheelRoot>\<release short>. A directory's name is the commit its
# wheel was built from, on a clean tree: the convention this relies on. Step a picks again on every run, so a
# re-run replaces the wheel deploy-state.json recorded.
function Resolve-ReleaseWheel([string]$Release) {
    $inputs = Get-StockPyInputs
    Log ("stock-py build inputs: {0} (less {1})" -f ($inputs -join ' '), ($WheelInputExcludes -join ' '))
    $held = Get-VenvPydSha (Join-Path $StockRoot 'venv-desk')
    $best = $null
    $dirs = @(if (Test-Path -LiteralPath $WheelRoot) { Get-ChildItem -LiteralPath $WheelRoot -Directory })
    foreach ($dir in $dirs) {
        $files = @(Get-ChildItem -LiteralPath $dir.FullName -Filter 'stockcore-*.whl' -File)
        if ($files.Count -ne 1) { continue }
        $rev = Invoke-Native 'git' @('-C', $Repo, 'rev-parse', '--verify', '--quiet', "$($dir.Name)^{commit}")
        if ($rev.ExitCode -ne 0) { continue }
        $commit = $rev.Text.Trim()
        if ((Invoke-Native 'git' @('-C', $Repo, 'merge-base', '--is-ancestor', $commit, $Release)).ExitCode -ne 0) { continue }
        $same = Invoke-Native 'git' (@('-C', $Repo, 'diff', '--quiet', $commit, $Release, '--') + $inputs + $WheelInputExcludes)
        if ($same.ExitCode -ne 0) { Log "  wheel $($dir.Name): stock-py inputs differ from the release"; continue }
        $time = [long]((Invoke-Native 'git' @('-C', $Repo, 'log', '-1', '--format=%ct', $commit)).Text.Trim())
        $own = ($commit -eq $Release)
        $pyd = $null
        try { $pyd = Get-WheelPydSha $files[0].FullName } catch { }
        $inVenv = ($null -ne $held -and $pyd -eq $held)
        $better = (-not $best) -or ($inVenv -and -not $best.InVenv) -or
                  ($inVenv -eq $best.InVenv -and (($own -and -not $best.Own) -or ($own -eq $best.Own -and $time -gt $best.Time)))
        if ($better) {
            $best = [pscustomobject]@{ Path = $files[0].FullName; Commit = $commit; Time = $time; Own = $own; InVenv = $inVenv }
        }
    }
    if ($best) {
        $why = if ($best.InVenv) { 'venv-desk holds its stockcore.pyd' } elseif ($best.Own) { "the release's own" } else { 'the newest with the same inputs' }
        Log ("stockcore wheel {0} (built at {1}; no stock-py input differs in the release; {2}) sha256 {3}" -f $best.Path, $best.Commit.Substring(0, 8), $why, (Get-Sha $best.Path))
        return $best.Path
    }
    $out = Join-Path $WheelRoot $Release.Substring(0, 8)
    $tool = if ($Maturin) { $Maturin } else { [string](Get-Command maturin -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty Source) }
    Assert ([bool]$tool) 'no maturin (-Maturin, or maturin on PATH) for a release no wheel serves yet'
    $mArgs = @('build', '--release', '--locked', '--offline', '--manifest-path', (Join-Path $Repo 'rust\stock-py\Cargo.toml'),
               '--interpreter', $VenvPy, '--out', $out)
    Invoke-Change "maturin $($mArgs -join ' ') (CARGO_TARGET_DIR=$TargetDir)" {
        New-Item -ItemType Directory -Force -Path $out | Out-Null
        # rustup resolves rust\rust-toolchain.toml from the working directory, as for cargo build above.
        Push-Location (Join-Path $Repo 'rust')
        try { $r = Invoke-Native $tool $mArgs (Join-Path $Work 'maturin-build.log') } finally { Pop-Location }
        Assert ($r.ExitCode -eq 0) "maturin build exit $($r.ExitCode); see $(Join-Path $Work 'maturin-build.log')"
    }
    if ($WhatIfPreference) { return (Join-Path $out 'stockcore-<version>-cp312-abi3-win_amd64.whl') }
    $built = @(Get-ChildItem -LiteralPath $out -Filter 'stockcore-*.whl' -File)
    Assert ($built.Count -eq 1) "expected one stockcore wheel in $out, found $($built.Count)"
    Log ("stockcore wheel built: {0} sha256 {1}" -f $built[0].FullName, (Get-Sha $built[0].FullName))
    return $built[0].FullName
}

# An environment's Python processes: its Scripts\python.exe / pythonw.exe launchers (the interpreter each starts is
# its child). Counted for the log: they keep the stockcore.pyd they loaded until they exit.
function Get-VenvPythons([string]$Venv) {
    $scripts = (Join-Path $Venv 'Scripts').TrimEnd('\') + '\'
    return @(Get-CimInstance Win32_Process -Filter "Name='python.exe' OR Name='pythonw.exe'" |
        Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($scripts, [System.StringComparison]::OrdinalIgnoreCase) })
}

# How the wheel goes into the environment whose python is $Python: its own pip when `python -m pip --version`
# answers; else uv (an environment uv created has no pip - venv-desk), `uv pip install --python <that python>`.
# Asked before anything is renamed, so an environment with neither stops the step with its stockcore.pyd in place.
function Get-WheelInstaller([string]$Python) {
    $pip = Invoke-Native $Python @('-m', 'pip', '--version', '--disable-pip-version-check')
    if ($pip.ExitCode -eq 0) {
        return [pscustomobject]@{ Name = 'pip'; Exe = $Python
                                  Args = @('-m', 'pip', 'install', '--force-reinstall', '--no-deps', '--no-index', '--disable-pip-version-check') }
    }
    $tool = if ($Uv) { $Uv } else { [string](Get-Command uv -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty Source) }
    Assert ([bool]$tool) "no pip in $Python ($($pip.Text.Trim())) and no uv (-Uv, or uv on PATH) to install the wheel with"
    return [pscustomobject]@{ Name = 'uv pip'; Exe = $tool; Args = @('pip', 'install', '--python', $Python, '--reinstall', '--no-deps', '--offline') }
}

# The wheel into every -WheelVenvs environment whose stockcore.pyd is not the wheel's, busy or not: venv-desk is
# never idle (the analysis_requests watcher, hours of minute backfill). The loaded stockcore.pyd is renamed aside
# first - Windows refuses to overwrite a loaded image, not to rename it, and a job holding it keeps the renamed
# file - then the environment's installer (Get-WheelInstaller: pip --force-reinstall --no-deps --no-index, or uv
# pip install --reinstall --no-deps --offline where there is no pip; each skips the RECORD path that is gone) puts
# the new one in, it is read back and imported once, and the renamed files nothing holds are deleted; one still
# held stays for a later sweep (Remove-OldPyds; l lists them). A failed install puts the renamed pyd back. A job
# starting in those seconds can miss the module once; the import here is the guard that the environment imports
# again.
function Install-WheelIntoVenvs([string]$WheelPath) {
    $want = Get-WheelPydSha $WheelPath
    Assert ($null -ne $want) "$WheelPath holds no stockcore/stockcore.pyd"
    foreach ($venv in $WheelVenvs) {
        $py = Join-Path $venv 'Scripts\python.exe'
        Assert (Test-Path -LiteralPath $py) "missing $py (-WheelVenvs)"
        $have = Get-VenvPydSha $venv
        if ($null -ne $have -and $have -eq $want) { Log "  stockcore in $venv is the wheel's"; Remove-OldPyds $venv; continue }
        $installer = Get-WheelInstaller $py
        $pyd = Join-Path $venv 'Lib\site-packages\stockcore\stockcore.pyd'
        $aside = $null
        if (Test-Path -LiteralPath $pyd -PathType Leaf) {
            $aside = '{0}.old-{1}-{2}' -f $pyd, $Stamp, (Get-Date -Format 'HHmmss')
            $busy = @(Get-VenvPythons $venv).Count
            Invoke-Change "rename $pyd -> $(Split-Path -Leaf $aside) ($busy python process(es) of $venv running)" {
                Rename-Item -LiteralPath $pyd -NewName (Split-Path -Leaf $aside)
            }
        }
        Invoke-Change ("{0} {1} {2} (into {3})" -f $installer.Exe, ($installer.Args -join ' '), $WheelPath, $venv) {
            $r = Invoke-Native $installer.Exe ($installer.Args + @($WheelPath))
            if ($r.ExitCode -ne 0 -and $aside -and -not (Test-Path -LiteralPath $pyd) -and (Test-Path -LiteralPath $aside)) {
                Rename-Item -LiteralPath $aside -NewName (Split-Path -Leaf $pyd)
                Log "  $($installer.Name) failed: the previous stockcore.pyd is back in $venv"
            }
            Assert ($r.ExitCode -eq 0) "$($installer.Name) install into $venv exit $($r.ExitCode): $($r.Text)"
        }
        if (-not $WhatIfPreference) {
            $now = Get-VenvPydSha $venv
            Assert ($now -eq $want) "stockcore.pyd in $venv is $now after the install, the wheel's is $want"
            $probe = Invoke-Native $py @('-c', 'import stockcore; print(stockcore.__file__)')
            Assert ($probe.ExitCode -eq 0) "import stockcore in ${venv}: $($probe.Text)"
            Log "  stockcore in $venv replaced ($have -> $want): $($probe.Text.Trim())"
            Remove-OldPyds $venv
        }
    }
}

# The renamed stockcore.pyd files of an environment: deleted when nothing holds them any more; one a running job
# still holds is left, and said, for a later sweep.
function Remove-OldPyds([string]$Venv) {
    $dir = Join-Path $Venv 'Lib\site-packages\stockcore'
    foreach ($old in @(Get-ChildItem -LiteralPath $dir -Filter 'stockcore.pyd.old-*' -File -ErrorAction SilentlyContinue)) {
        if (Test-FileInUse $old.FullName) { Log "  $($old.FullName) is still held by a running job - left for a later sweep"; continue }
        Invoke-Change "delete $($old.FullName) (nothing holds it)" { Remove-Item -LiteralPath $old.FullName -Force }
    }
}

# ---------------------------------------------------------------- Shadow start
# The runner-input tasks kept off until Shadow, by the --phase their wrapper takes ($ShadowInputPhases): phase ->
# the \STOCK\ tasks whose action names it (m wants exactly one each).
function Get-ShadowInputTasks {
    $all = @(Get-ScheduledTask -TaskPath '\STOCK\' -ErrorAction SilentlyContinue)
    $out = [ordered]@{}
    foreach ($phase in $ShadowInputPhases) {
        $pattern = '--phase(=|\s+){0}(\s|$)' -f [regex]::Escape($phase)
        $out[$phase] = @($all | Where-Object { @($_.Actions | Where-Object { ('{0} {1}' -f $_.Execute, $_.Arguments) -match $pattern }).Count -gt 0 })
    }
    return $out
}

# stack-boot.cmd against -StackBootBackup, the file before its runner line was held: HELD when the two differ only
# in runner lines (schtasks /run "STOCK Rust runner") turned into comments, RESTORED when they are the same and the
# runner line is live, else what differs (a merge by hand).
function Get-StackBootState {
    $isRunner = { param($l) $l -match 'schtasks(\.exe)?"?\s+/run\b' -and $l -match 'STOCK Rust runner' }
    $isComment = { param($l) $l -match '^\s*(@?rem\b|::)' }
    if (-not (Test-Path -LiteralPath $StackBoot)) { return [pscustomobject]@{ State = 'MISSING'; Why = "$StackBoot is missing" } }
    if (-not (Test-Path -LiteralPath $StackBootBackup)) { return [pscustomobject]@{ State = 'NO_BACKUP'; Why = "$StackBootBackup is missing" } }
    $now = @([System.IO.File]::ReadAllLines($StackBoot))
    $was = @([System.IO.File]::ReadAllLines($StackBootBackup))
    if ($now.Count -ne $was.Count) {
        return [pscustomobject]@{ State = 'DIFFERENT'; Why = "$StackBoot has $($now.Count) lines, $StackBootBackup $($was.Count)" }
    }
    $held = @()
    for ($i = 0; $i -lt $now.Count; $i++) {
        if ($now[$i] -ceq $was[$i]) { continue }
        if (-not ((& $isRunner $was[$i]) -and (& $isComment $now[$i]))) {
            return [pscustomobject]@{ State = 'DIFFERENT'; Why = ("line {0} is '{1}', the backup's '{2}' - not a held runner line" -f ($i + 1), $now[$i], $was[$i]) }
        }
        $held += ($i + 1)
    }
    if ($held.Count -gt 0) { return [pscustomobject]@{ State = 'HELD'; Why = "runner line $($held -join ', ') held" } }
    $live = @($now | Where-Object { (& $isRunner $_) -and -not (& $isComment $_) })
    if ($live.Count -gt 0) { return [pscustomobject]@{ State = 'RESTORED'; Why = 'the backup as it was, runner line live' } }
    return [pscustomobject]@{ State = 'DIFFERENT'; Why = 'the same as the backup, which has no live runner line' }
}

# ---------------------------------------------------------------- S04 history (2-F)
# Replaces every match of $Pattern (multiline) in $Text by $Line, after checking it matches exactly $Count
# times. The evaluator form keeps '$' in $Line literal; [^\r\n] keeps a CRLF file CRLF.
function Set-TomlLine([string]$Text, [string]$Pattern, [string]$Line, [int]$Count, [string]$What) {
    $found = [regex]::Matches($Text, $Pattern, 'Multiline').Count
    Assert ($found -eq $Count) "deploy.toml: expected $Count $What line(s), found $found"
    $evaluator = [System.Text.RegularExpressions.MatchEvaluator] { param($hit) $Line }
    return [regex]::Replace($Text, $Pattern, $evaluator, 'Multiline')
}

# The exported calendar over CalendarStart..CalendarEnd: generated by the release checkout's
# stockbot_io.jobs.export_calendar (venv-desk's python; no network) with the release's stockcore - the dated
# calendar binding the export reads - unpacked from $Wheel ahead of every environment's own, since step f exports
# before it installs anything. Generated into the work directory (a temp file under -WhatIf, removed again) and
# installed as a new file in C:\stock\etc; an existing one must be the same bytes (checked under -WhatIf too).
function Export-HistoryCalendar([string]$Wheel) {
    $daysLeft = ([datetime]::ParseExact($CalendarEnd, 'yyyy-MM-dd', $null) - (Get-Date).Date).Days
    if ($daysLeft -lt 90) {
        $text = 'WARNING: calendar ends {0}, {1} days ahead (under 90): sessions after it are CALENDAR_UNKNOWN - ' +
                'export a longer range (-CalendarEnd) once the next special session is cited, and redeploy before then'
        Log ($text -f $CalendarEnd, $daysLeft)
    }
    $name = 'calendar_{0}_{1}.json' -f $CalendarStart.Replace('-', ''), $CalendarEnd.Replace('-', '')
    $target = Join-Path $Etc $name
    $module = Join-Path $SrcTree 'python\stockbot_io\jobs\export_calendar.py'
    Assert (Test-Path -LiteralPath $module) "$module is missing - step a checks the release out into $SrcTree"
    $stage = if ($WhatIfPreference) { Join-Path ([System.IO.Path]::GetTempPath()) "deploy-$Stamp-$name" } else { Join-Path $Work $name }
    $unpacked = if ($WhatIfPreference) { Join-Path ([System.IO.Path]::GetTempPath()) "deploy-$Stamp-stockcore" } else { Join-Path $Work 'stockcore-wheel' }
    $exportArgs = @('-m', 'stockbot_io.jobs.export_calendar', '--start', $CalendarStart, '--end', $CalendarEnd,
                    '--kr-standard-grid-through', $StandardGridThrough, '--output', $stage)
    $savedPath = $env:PYTHONPATH
    $savedUtf8 = $env:PYTHONUTF8
    try {
        # .NET directly: Remove-Item honours -WhatIf.
        if (Test-Path -LiteralPath $unpacked) { [System.IO.Directory]::Delete($unpacked, $true) }
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        [System.IO.Compression.ZipFile]::ExtractToDirectory($Wheel, $unpacked)
        $env:PYTHONPATH = "$unpacked;$SrcTree\python;$SrcTree"
        $env:PYTHONUTF8 = '1'
        $r = Invoke-Native $VenvPy $exportArgs
    } finally {
        $env:PYTHONPATH = $savedPath
        $env:PYTHONUTF8 = $savedUtf8
        try { if (Test-Path -LiteralPath $unpacked) { [System.IO.Directory]::Delete($unpacked, $true) } }
        catch { Log "  $unpacked was not removed: $($_.Exception.Message)" }
    }
    Assert ($r.ExitCode -eq 0) "calendar export exit $($r.ExitCode): $($r.Text)"
    $doc = if (Test-Path -LiteralPath $stage) { Read-Json $stage } else { $null }
    $version = if ($doc) { [string]$doc.source_revisions.exchange_calendars } else { 'unknown' }
    if ($doc) {
        Log ("calendar export: kr {0} days {1}..{2}, us {3} days, standard-grid special sessions [{4}], exchange_calendars {5}, stockcore of {6}" -f
             $doc.kr.Count, $doc.kr[0], $doc.kr[-1], $doc.us.Count, (@($doc.source_revisions.kr_standard_grid_days) -join ', '), $version, $Wheel)
    }
    if ((Test-Path -LiteralPath $target) -and (Test-Path -LiteralPath $stage)) {
        Assert ((Get-Sha $target) -eq (Get-Sha $stage)) "$target exists with other content - move it aside or pick another -CalendarEnd (nothing is installed yet)"
    }
    if ($WhatIfPreference) {
        Log "WHATIF: install $target (generated to $stage for this dry run, removed)"
        # .NET directly: Remove-Item honours -WhatIf and would leave the temp file behind.
        if (Test-Path -LiteralPath $stage) { [System.IO.File]::Delete($stage) }
    } elseif (Test-Path -LiteralPath $target) {
        Log "calendar $target already installed (same bytes)"
    } else {
        [void](Copy-Verified $stage $target)
    }
    return [pscustomobject]@{ Path = $target.Replace('\', '/'); Version = $version }
}

# deploy.toml with the history settings (Step f, before deploy init).
function Get-HistoryOperatorText([string]$Text, $Calendar) {
    $range = "$CalendarStart..$CalendarEnd"
    $Text = Set-TomlLine $Text "^calendar = '[^']*'[^\r\n]*" ("calendar = '{0}'   # stockbot_io.jobs.export_calendar --kr-standard-grid-through {1}, see [calendar]" -f $Calendar.Path, $StandardGridThrough) 1 'calendar'
    $Text = Set-TomlLine $Text '^start = "[^"]*"' ('start = "{0}"' -f $CalendarStart) 1 '[calendar] start'
    $Text = Set-TomlLine $Text '^end = "[^"]*"' ('end = "{0}"' -f $CalendarEnd) 1 '[calendar] end'
    $Text = Set-TomlLine $Text '^kr_revision = "[^"]*"' ('kr_revision = "XKRX:exchange_calendars-{0}:{1}:standard-grid-through-{2}"' -f $Calendar.Version, $range, $StandardGridThrough) 1 'kr_revision'
    $Text = Set-TomlLine $Text '^us_revision = "[^"]*"' ('us_revision = "XNYS-rule:{0}"' -f $range) 1 'us_revision'
    $Text = Set-TomlLine $Text '^daily_history_from = "[^"]*"[^\r\n]*' ('daily_history_from = "{0}"                      # the S04 grade reads every D1 bar within 620 (KR) / 700 (US) calendar days' -f $HistoryFrom) 2 'daily_history_from'
    if ($UniverseFrom) {
        $Text = Set-TomlLine $Text '^universe = \{ source = "LAKE_D1"[^}\r\n]*\}' ('universe = {{ source = "LAKE_D1", from = "{0}" }}' -f $UniverseFrom) 1 'KR LAKE_D1 universe'
    }
    $lakeLine = "analysis_lake = '{0}'   # instrument_reference: the S04 grade's sector membership and market caps" -f $AnalysisLake
    if ([regex]::Matches($Text, "^analysis_lake = ", 'Multiline').Count -gt 0) {
        $Text = Set-TomlLine $Text "^analysis_lake = '[^']*'[^\r\n]*" $lakeLine 1 'analysis_lake'
    } else {
        $pattern = "^(acc_inputs = '[^']*'[^\r\n]*)(\r?\n)"
        Assert ([regex]::Matches($Text, $pattern, 'Multiline').Count -eq 1) 'deploy.toml: expected one [paths] acc_inputs line to put analysis_lake after'
        $evaluator = [System.Text.RegularExpressions.MatchEvaluator] { param($hit) $hit.Groups[1].Value + $hit.Groups[2].Value + $lakeLine + $hit.Groups[2].Value }
        $Text = [regex]::Replace($Text, $pattern, $evaluator, 'Multiline')
    }
    $featuresLine = "features_lake = '{0}'   # kr_status (A16 designation gate) and the screener input tags" -f $FeaturesLake
    if ([regex]::Matches($Text, "^features_lake = ", 'Multiline').Count -gt 0) {
        $Text = Set-TomlLine $Text "^features_lake = '[^']*'[^\r\n]*" $featuresLine 1 'features_lake'
    } else {
        $pattern = "^(analysis_lake = '[^']*'[^\r\n]*)(\r?\n)"
        Assert ([regex]::Matches($Text, $pattern, 'Multiline').Count -eq 1) 'deploy.toml: expected one [paths] analysis_lake line to put features_lake after'
        $evaluator = [System.Text.RegularExpressions.MatchEvaluator] { param($hit) $hit.Groups[1].Value + $hit.Groups[2].Value + $featuresLine + $hit.Groups[2].Value }
        $Text = [regex]::Replace($Text, $pattern, $evaluator, 'Multiline')
    }
    return $Text
}

# Step f's deploy.toml [markets.US] universe path: a -UsUniverse file as given; else the folder's (-UsUniverse or
# -UsUniverseDir) version valid on the session the deployment trades next, as deploy init reads it -
# us-universe.exe latest --dir <folder> --next-session: exit 0 = that version's path on stdout, 3 = none valid
# yet, anything else = refused (a folder that does not exist is a refusal too, so it is checked first). No folder
# or no valid version keeps -UsUniverseFallback, said with a WARNING; a refusal stops. Returns the path written
# and how it was chosen; $null under -WhatIf before the reader is installed.
function Resolve-UsUniverse {
    $given = if ($UsUniverse) { $UsUniverse } else { $UsUniverseDir }
    if (Test-Path -LiteralPath $given -PathType Leaf) {
        return [pscustomobject]@{ Path = $given.Replace('\', '/'); How = 'the file -UsUniverse names' }
    }
    $fallback = [pscustomobject]@{ Path = $UsUniverseFallback.Replace('\', '/'); How = 'the 135-name fallback' }
    if (-not (Test-Path -LiteralPath $given -PathType Container)) {
        Log "WARNING: US universe: $given does not exist - deploy.toml keeps $($fallback.How) $($fallback.Path)"
        return $fallback
    }
    $reader = Join-Path $Bin 'us-universe.exe'
    if (-not (Test-Path -LiteralPath $reader)) {
        if ($WhatIfPreference) {
            Log "WHATIF: the US universe version is read with $reader once step f has installed it"
            return $null
        }
        Fail "missing $reader (step f installs it with the other binaries)"
    }
    $r = Invoke-Native $reader @('latest', '--dir', $given.Replace('\', '/'), '--next-session')
    if ($r.ExitCode -eq 0) {
        $path = [string](@($r.Lines | ForEach-Object { "$_".Trim() } | Where-Object { $_ -match '\.json$' }) | Select-Object -Last 1)
        Assert ($path -and (Test-Path -LiteralPath $path -PathType Leaf)) "us-universe latest printed no version file: $($r.Text.Trim())"
        return [pscustomobject]@{ Path = $path.Replace('\', '/'); How = "the version of $given valid on the next US session" }
    }
    if ($r.ExitCode -eq 3) {
        Log "WARNING: US universe: no version of $given is valid on the next US session ($($r.Text.Trim())) - deploy.toml keeps $($fallback.How) $($fallback.Path)"
        return $fallback
    }
    Fail "us-universe latest --dir $given refused (exit $($r.ExitCode)): $($r.Text.Trim())"
}

# [[live]] (STAGE-BOUNDARIES 9-5) needs an execd declared to hold broker keys under its own service identity, with the
# live execd's own Windows principal, and no paper identity exemption (deploy.rs live_identity): checked before the
# build, so a refused declaration costs no build - deploy init refuses the same again in step f.
function Assert-LiveIdentity {
    $text = Get-Content -Raw -LiteralPath $OperatorToml
    if ($LiveSamePrincipal) {
        # The owner's same-principal release (2026-10-25, deploy.rs live_same_principal): the live execd runs as the
        # runtime's own user beside the paper exemption - no isolation, execd holding no other key, live_execd_sid (when
        # the file names it yet; step f writes it) the runtime's.
        Assert (-not [regex]::IsMatch($text, '(?m)^\s*isolated_service_identity\s*=\s*true\b')) 'deploy.toml declares the live same-principal release beside isolated_service_identity = true - state one of the two: refused'
        Assert (-not [regex]::IsMatch($text, '(?m)^\s*execd_has_broker_credentials\s*=\s*true\b')) 'deploy.toml declares the live same-principal release with execd_has_broker_credentials = true - the release covers the live execd''s Toss keys alone: refused'
        $hit = [regex]::Match($text, '(?m)^\s*live_execd_sid\s*=\s*"(?<s>[^"]*)"')
        if ($hit.Success) { Assert ($hit.Groups['s'].Value -eq $RuntimeSid) "deploy.toml identities.live_execd_sid is $($hit.Groups['s'].Value): under the live same-principal release it is the runtime's own SID ($RuntimeSid) - refused" }
        return
    }
    Assert ([regex]::IsMatch($text, '(?m)^\s*isolated_service_identity\s*=\s*true\b')) 'deploy.toml declares [[live]] without [deployment] isolated_service_identity = true - the live execd holds Toss keys: refused'
    Assert (-not [regex]::IsMatch($text, '(?m)^\s*execd_has_broker_credentials\s*=\s*false\b')) 'deploy.toml declares [[live]] with execd_has_broker_credentials = false - the live execd holds broker keys: refused'
    Assert (-not [regex]::IsMatch($text, '(?m)^\s*paper_identity_exemption\b')) 'deploy.toml declares [[live]] beside paper_identity_exemption - no exemption covers live keys: refused'
    Assert ([regex]::IsMatch($text, '(?m)^\s*live_execd_sid\s*=\s*"S-1-[0-9-]+"')) 'deploy.toml declares [[live]] without identities.live_execd_sid (the live execd''s own Windows principal): refused'
}

# Owner decision 7 (2026-10-15): isolated_service_identity = true runs the Shadow / paper execd as its own account, so
# identities.execd_sid must be that account's SID, declared at install (S-1-5-21-...; the NT SERVICE\W32Time S-1-5-80-...
# placeholder no process holds is refused), not the runtime's, and no paper identity exemption stands beside the
# isolation (deploy.rs paper_execd_identity, paper_identity): checked before any build - deploy init refuses the same in f.
function Assert-IsolatedIdentity {
    $text = Get-Content -Raw -LiteralPath $OperatorToml
    $hit = [regex]::Match($text, '(?m)^\s*execd_sid\s*=\s*"(?<s>[^"]*)"')
    $sid = if ($hit.Success) { $hit.Groups['s'].Value } else { '' }
    Assert ($sid -match '^S-1-5-21-[0-9-]+$') "deploy.toml declares isolated_service_identity = true with identities.execd_sid '$sid' - declare the paper execd account's SID (S-1-5-21-..., Get-LocalUser <name> | Select-Object Sid): refused"
    Assert ($sid -ne $RuntimeSid) "deploy.toml names the runtime's own SID ($RuntimeSid) as identities.execd_sid beside isolated_service_identity = true: nothing is isolated - refused"
    Assert (-not [regex]::IsMatch($text, '(?m)^\s*paper_identity_exemption\b')) 'deploy.toml declares isolated_service_identity = true beside paper_identity_exemption - an isolated execd needs no exemption: remove it'
}

# Step f's deploy.toml [deployment] paper_identity_exemption = { approved_by, decided_on }, the owner's (constants
# above). Absent - no line names the key, as a key, a dotted key or a table - it is written on the line after
# [deployment]'s isolated_service_identity, in that line's own line ending. Present as one inline table with the
# same approver and date (spacing and a trailing comment aside): left as it is. Present in any other form, or with
# another approver or date: the step stops before deploy init - a recorded exemption is the owner's to change.
function Set-PaperIdentityExemption([string]$Text) {
    $named = [regex]::Matches($Text, '^[ \t]*\[*[ \t]*(?:deployment[ \t]*\.[ \t]*)?["'']?paper_identity_exemption\b[^\r\n]*', 'Multiline')
    if ($named.Count -eq 0) {
        $line = ('paper_identity_exemption = {{ approved_by = "{0}", decided_on = "{1}" }}   # owner decision: execd may ' +
                 'hold the [[paper]] venues'' KIS keys as the runtime''s own user; no other broker key') -f $PaperExemptionBy, $PaperExemptionOn
        $pattern = '^(isolated_service_identity = (?:true|false)[^\r\n]*)(\r?\n)'
        Assert ([regex]::Matches($Text, $pattern, 'Multiline').Count -eq 1) 'deploy.toml: expected one [deployment] isolated_service_identity line to put paper_identity_exemption after'
        $evaluator = [System.Text.RegularExpressions.MatchEvaluator] { param($hit) $hit.Groups[1].Value + $hit.Groups[2].Value + $line + $hit.Groups[2].Value }
        return [regex]::Replace($Text, $pattern, $evaluator, 'Multiline')
    }
    $inline = [regex]::Match($Text, ('^[ \t]*paper_identity_exemption[ \t]*=[ \t]*\{[ \t]*approved_by[ \t]*=[ \t]*"([^"\\\r\n]*)"[ \t]*,' +
                                     '[ \t]*decided_on[ \t]*=[ \t]*"([^"\\\r\n]*)"[ \t]*\}[ \t]*(?:#[^\r\n]*)?(?=\r?$)'), 'Multiline')
    $seen = @($named | ForEach-Object { $_.Value.Trim() }) -join ' | '
    Assert ($named.Count -eq 1 -and $inline.Success) "deploy.toml names paper_identity_exemption in a form step f does not read ($seen) - a recorded exemption is the owner's to change: check it by hand"
    if (-not $inline.Success) { return $Text }
    $by = $inline.Groups[1].Value
    $on = $inline.Groups[2].Value
    Assert ($by -ceq $PaperExemptionBy -and $on -ceq $PaperExemptionOn) "deploy.toml records paper_identity_exemption approved_by=$by decided_on=$on, not $PaperExemptionBy $PaperExemptionOn - a recorded exemption is the owner's to change"
    Log "  deploy.toml keeps paper_identity_exemption ($by, $on)"
    return $Text
}

# Step f, deploy.toml: the owner's live connect of 2026-10-25 ($LiveReleaseBy, $LiveReleaseOn; -NoLiveConnect leaves the
# file as it is) - the Toss account's two markets as live accounts, the live execd as the runtime's own user (deploy.rs
# live_same_principal). [deployment] live_same_principal goes on the line after isolated_service_identity = false
# (present with the same approver and date: left; in another form or with others: the step stops - a recorded release
# is the owner's to change); [identities] live_execd_sid = -RuntimeSid on the line after operator_sid (present and
# another: the step stops); and, when the file declares no [[live]], KR-LIVE-1 (KR, KRW, money scale 0) and US-LIVE-1
# (US, USD, scale 4) at its end - each on the broker view's env file and token cache directory (one Toss client id keeps
# one token, re-audit 3; the account sequence is the broker's, resolved when the venue opens), its market's fee
# schedule, opening cash 0 (sizing reads the broker's cash), caps 30% per order and 100% a day of the broker evaluation
# (order_notional_cap_ppm / daily_new_risk_cap_ppm, owner 2026-10-25). Declared is OFF: no approval is written here and
# nothing turns on until LIVE_ENABLE. A file that declares [[live]] already keeps it as it is (named in the log).
function Set-LiveDeclaration([string]$Text) {
    $nl = if ($Text -match "`r`n") { "`r`n" } else { "`n" }
    $named = [regex]::Matches($Text, '^[ \t]*\[*[ \t]*(?:deployment[ \t]*\.[ \t]*)?["'']?live_same_principal\b[^\r\n]*', 'Multiline')
    if ($named.Count -eq 0) {
        $line = ('live_same_principal = {{ approved_by = "{0}", decided_on = "{1}" }}   # owner decision: the live execd runs ' +
                 'as the runtime''s own user, in its own process, with no paper key; every live account OFF until LIVE_ENABLE') -f $LiveReleaseBy, $LiveReleaseOn
        $pattern = '^(isolated_service_identity = false[^\r\n]*)(\r?\n)'
        Assert ([regex]::Matches($Text, $pattern, 'Multiline').Count -eq 1) 'deploy.toml: expected one [deployment] isolated_service_identity = false line to put live_same_principal after (the release stands where the isolation would)'
        $evaluator = [System.Text.RegularExpressions.MatchEvaluator] { param($hit) $hit.Groups[1].Value + $hit.Groups[2].Value + $line + $hit.Groups[2].Value }
        $Text = [regex]::Replace($Text, $pattern, $evaluator, 'Multiline')
    } else {
        $inline = [regex]::Match($Text, ('^[ \t]*live_same_principal[ \t]*=[ \t]*\{[ \t]*approved_by[ \t]*=[ \t]*"([^"\\\r\n]*)"[ \t]*,' +
                                         '[ \t]*decided_on[ \t]*=[ \t]*"([^"\\\r\n]*)"[ \t]*\}[ \t]*(?:#[^\r\n]*)?(?=\r?$)'), 'Multiline')
        $seen = @($named | ForEach-Object { $_.Value.Trim() }) -join ' | '
        Assert ($named.Count -eq 1 -and $inline.Success) "deploy.toml names live_same_principal in a form step f does not read ($seen) - a recorded release is the owner's to change: check it by hand"
        if ($inline.Success) {
            $by = $inline.Groups[1].Value
            $on = $inline.Groups[2].Value
            Assert ($by -ceq $LiveReleaseBy -and $on -ceq $LiveReleaseOn) "deploy.toml records live_same_principal approved_by=$by decided_on=$on, not $LiveReleaseBy $LiveReleaseOn - a recorded release is the owner's to change"
            Log "  deploy.toml keeps live_same_principal ($by, $on)"
        }
    }
    $sid = [regex]::Match($Text, '(?m)^[ \t]*live_execd_sid[ \t]*=[ \t]*"(?<s>[^"]*)"')
    if ($sid.Success) {
        Assert ($sid.Groups['s'].Value -eq $RuntimeSid) "deploy.toml identities.live_execd_sid is $($sid.Groups['s'].Value) - under the same-principal release it is the runtime's own SID ($RuntimeSid): the owner's to change"
    } else {
        $line = 'live_execd_sid = "{0}"   # the runtime''s own user: [deployment] live_same_principal (owner decision 2026-10-25)' -f $RuntimeSid
        $pattern = '^(operator_sid = "[^"]*"[^\r\n]*)(\r?\n)'
        Assert ([regex]::Matches($Text, $pattern, 'Multiline').Count -eq 1) 'deploy.toml: expected one [identities] operator_sid line to put live_execd_sid after'
        $evaluator = [System.Text.RegularExpressions.MatchEvaluator] { param($hit) $hit.Groups[1].Value + $hit.Groups[2].Value + $line + $hit.Groups[2].Value }
        $Text = [regex]::Replace($Text, $pattern, $evaluator, 'Multiline')
    }
    if ([regex]::IsMatch($Text, '(?m)^[ \t]*\[\[live\]\]')) {
        $ids = @([regex]::Matches($Text, '(?m)^[ \t]*account_id[ \t]*=[ \t]*"(?<a>[A-Z]+-LIVE-[^"]*)"') | ForEach-Object { $_.Groups['a'].Value })
        Log "  deploy.toml declares [[live]] already ($($ids -join ', ')): left as it is"
        return $Text
    }
    $section = {
        param([string]$Name)
        $m = [regex]::Match($Text, ('(?ms)^\[' + [regex]::Escape($Name) + '\][ \t]*\r?$(?<b>.*?)(?=^\[|\z)'))
        if ($m.Success) { $m.Groups['b'].Value } else { $null }
    }
    $value = {
        param([string]$Body, [string]$Key)
        if (-not $Body) { return $null }
        $m = [regex]::Match($Body, ('(?m)^[ \t]*' + $Key + '[ \t]*=[ \t]*[''"](?<v>[^''"]*)[''"]'))
        if ($m.Success) { $m.Groups['v'].Value } else { $null }
    }
    $view = & $section 'broker_view'
    Assert ($null -ne $view) 'deploy.toml has no [broker_view]: the live accounts run on its Toss credential (one client id, one token)'
    $envFile = & $value $view 'env_file'
    Assert ([bool]$envFile) 'deploy.toml [broker_view] names no env_file'
    $cache = & $value $view 'token_cache_dir'
    if (-not $cache) {
        # deploy.rs BROKER_VIEW_TOKEN_CACHE_REL: the broker view's default, under paths.repo.
        $repo = & $value (& $section 'paths') 'repo'
        Assert ([bool]$repo) 'deploy.toml [paths] names no repo'
        $cache = $repo.TrimEnd('/', '\') + '/data/state/toss_token'
    }
    $krFee = & $value (& $section 'markets.KR') 'fee_schedule'
    $usFee = & $value (& $section 'markets.US') 'fee_schedule'
    Assert ($krFee -and $usFee) 'deploy.toml [markets.KR] / [markets.US] name no fee_schedule'
    $block = {
        param([string]$Id, [string]$Market, [string]$Currency, [int]$Scale, [string]$Fee)
        @('',
          ('[[live]]   # {0}: the Toss account (owner decision 2026-10-25) - OFF until LIVE_ENABLE on the desk' -f $Id),
          ('account_id = "{0}"' -f $Id),
          'venue = "TOSS"',
          ('market = "{0}"' -f $Market),
          ('currency = "{0}"' -f $Currency),
          ("env_file = '{0}'   # the broker view's: one Toss client id, one token" -f $envFile),
          ("token_cache_dir = '{0}'   # the broker view's" -f $cache),
          ('fee_schedule = "{0}"' -f $Fee),
          ('opening_cash = {{ raw = 0, scale = {0} }}   # sizing reads the broker''s cash' -f $Scale),
          'order_notional_cap_ppm = 300000    # 30% of the broker evaluation (cash + holdings) per order',
          'daily_new_risk_cap_ppm = 1000000   # 100% of it per KST trade date',
          ('approved_by = "{0}"' -f $LiveReleaseBy),
          'submit_wait_ms = 5_000',
          'cash_max_age_ms = 30_000',
          'cash_validity_ms = 60_000',
          'unknown_escalate_after_ms = 600_000',
          'backup_stop_buffer_bp = 300') -join $nl
    }
    Log "  deploy.toml: [[live]] KR-LIVE-1 and US-LIVE-1 on $envFile, token cache $cache - OFF until LIVE_ENABLE"
    return $Text.TrimEnd("`r", "`n") + $nl + (& $block 'KR-LIVE-1' 'KR' 'KRW' 0 $krFee) + $nl +
           (& $block 'US-LIVE-1' 'US' 'USD' 4 $usFee) + $nl
}

# The monthly US universe task as XML: ScheduledTasks in Windows PowerShell 5.1 has no monthly trigger. The 1st of
# every month at 08:00 local (KST), from the next such instant after $Now (registering it never runs it at once);
# stock-launch.exe runs the wrapper, as for every \STOCK\ task; the runtime's interactive user; 1 hour limit,
# IgnoreNew, StartWhenAvailable (a 1st the PC was off runs once it is on).
function Get-UsUniverseTaskXml([datetime]$Now) {
    $first = Get-Date -Year $Now.Year -Month $Now.Month -Day 1 -Hour 8 -Minute 0 -Second 0 -Millisecond 0
    if ($Now -ge $first) { $first = $first.AddMonths(1) }
    $user = (New-Object System.Security.Principal.SecurityIdentifier($RuntimeSid)).Translate([System.Security.Principal.NTAccount]).Value
    $months = (@('January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October',
                 'November', 'December') | ForEach-Object { "<$_ />" }) -join ''
    $start = $first.ToString('yyyy-MM-ddTHH:mm:ss') + (Get-Date -Date $first -Format 'zzz')
    return @"
<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.3" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>STRATEGY 2 US universe, monthly (owner 2026-10-05): us-universe-monthly.cmd builds data\state\us_universe\US_LIQUIDITY_FLOOR@valid_from.json, names the version valid on the next US session in deploy.toml and re-runs deploy init (no runner start, no trading authority)</Description>
  </RegistrationInfo>
  <Triggers>
    <CalendarTrigger>
      <StartBoundary>$start</StartBoundary>
      <Enabled>true</Enabled>
      <ScheduleByMonth>
        <DaysOfMonth><Day>1</Day></DaysOfMonth>
        <Months>$months</Months>
      </ScheduleByMonth>
    </CalendarTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>$user</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <StartWhenAvailable>true</StartWhenAvailable>
    <ExecutionTimeLimit>PT1H</ExecutionTimeLimit>
    <Enabled>true</Enabled>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>$Launcher</Command>
      <Arguments>$UsUniverseMonthlyCmd</Arguments>
    </Exec>
  </Actions>
</Task>
"@
}

# The desk asset manifest step f writes for the release: the tree of the staged dist step a built, which f
# installs as it is - or, with -SkipDeskBuild, of the installed dist f leaves alone. $null under -WhatIf when the
# staged dist is not there (step a builds it).
function Get-AssetManifestText($State) {
    $root = if ($State.desk_stage) { [string]$State.desk_stage } else { $DeskDist }
    if (-not (Test-Path -LiteralPath $root -PathType Container)) {
        if ($WhatIfPreference) { Log "WHATIF: the desk asset manifest is read from $root once step a has built it"; return $null }
        Fail "missing $root (the desk dist step f installs)"
    }
    return (Get-TreeManifest $root)
}

# A "STOCK US universe monthly" task already registered must run the wrapper Register-UsUniverseTask would give it:
# checked before step f installs anything, so a different task stops f with nothing changed.
function Assert-UsUniverseTask {
    $existing = Get-TaskOrNull $TaskUsUniverse.Path $TaskUsUniverse.Name
    if (-not $existing) { return }
    Assert ($existing.Actions[0].Execute -eq $Launcher -and $existing.Actions[0].Arguments -eq $UsUniverseMonthlyCmd) ("task {0} exists with another action: {1} {2} (nothing is installed yet)" -f
            $TaskUsUniverse.Name, $existing.Actions[0].Execute, $existing.Actions[0].Arguments)
}

# Step f: the monthly US universe task, registered once us-universe.exe and its wrappers are installed. A task
# already there must run the same wrapper the same way; it is left as it is (its state too).
function Register-UsUniverseTask {
    $exe = Join-Path $Bin 'us-universe.exe'
    if (-not $WhatIfPreference) {
        Assert (Test-Path -LiteralPath $exe) "missing ${exe}: the monthly task is registered only after it is installed"
        foreach ($w in @($UsUniverseCmd, $UsUniverseRefresh, $UsUniverseMonthlyCmd)) {
            Assert (Test-Path -LiteralPath $w) "missing ${w}: the monthly task is registered only after it is installed"
        }
    }
    $existing = Get-TaskOrNull $TaskUsUniverse.Path $TaskUsUniverse.Name
    if ($existing) {
        Assert ($existing.Actions[0].Execute -eq $Launcher -and $existing.Actions[0].Arguments -eq $UsUniverseMonthlyCmd) ("task {0} exists with another action: {1} {2}" -f
                $TaskUsUniverse.Name, $existing.Actions[0].Execute, $existing.Actions[0].Arguments)
        Log "task $($TaskUsUniverse.Name) already registered ($($existing.State))"
    } else {
        Invoke-Change "register task $($TaskUsUniverse.Path)$($TaskUsUniverse.Name) (the 1st of each month, 08:00)" {
            Register-ScheduledTask -TaskPath $TaskUsUniverse.Path -TaskName $TaskUsUniverse.Name -Xml (Get-UsUniverseTaskXml (Get-Date)) | Out-Null
        }
    }
    if (-not $WhatIfPreference) {
        $t = Get-ScheduledTask -TaskPath $TaskUsUniverse.Path -TaskName $TaskUsUniverse.Name
        $xml = [xml](Export-ScheduledTask -TaskPath $TaskUsUniverse.Path -TaskName $TaskUsUniverse.Name)
        $trigger = $xml.Task.Triggers.CalendarTrigger
        Assert ($t.Actions[0].Execute -eq $Launcher -and $t.Actions[0].Arguments -eq $UsUniverseMonthlyCmd) "task action: $($t.Actions[0].Execute) $($t.Actions[0].Arguments)"
        Assert ($null -ne $trigger -and [string]$trigger.ScheduleByMonth.DaysOfMonth.Day -eq '1' -and ([string]$trigger.StartBoundary) -match 'T08:00:00') "task trigger is not the 1st at 08:00: $($xml.Task.Triggers.OuterXml)"
        Assert ($t.Settings.ExecutionTimeLimit -eq 'PT1H' -and [string]$t.Settings.MultipleInstances -eq 'IgnoreNew' -and $t.Settings.StartWhenAvailable) "task settings: limit $($t.Settings.ExecutionTimeLimit), $($t.Settings.MultipleInstances), StartWhenAvailable $($t.Settings.StartWhenAvailable)"
        Log ("  task {0}: {1}, next run {2}" -f $TaskUsUniverse.Name, $t.State, (Get-ScheduledTaskInfo -TaskPath $TaskUsUniverse.Path -TaskName $TaskUsUniverse.Name).NextRunTime)
    }
}

# The three warnings deploy init gives while the S04 grade's history is short (deploy.rs generate): reported,
# not fatal - the benchmark one stays until the benchmark backfill (ingest_benchmarks --from) has committed.
function Write-HistoryWarnings([string[]]$Lines) {
    $checks = [ordered]@{
        'history shorter than the grade window' = 'the S04 grade reads every D1 bar'
        'benchmark under 401 sessions' = 'residual momentum \(COUNTER_TREND_LEADER\) needs'
        'no analysis lake' = 'paths\.analysis_lake names no analysis lake'
        'no features lake' = 'paths\.features_lake names no features lake'
    }
    foreach ($name in $checks.Keys) {
        $hits = @($Lines | Where-Object { $_ -match '^WARNING' -and $_ -match $checks[$name] })
        if ($hits.Count) { foreach ($h in $hits) { Log "  S04 history warning ($name): $h" } }
        else { Log "  S04 history warning ($name): absent" }
    }
}

# ---------------------------------------------------------------- steps
function Step-A-Build {
    Wait-FreeMemory
    $git = 'git'
    $head = (Invoke-Native $git @('-C', $Repo, 'rev-parse', 'HEAD')).Text.Trim()
    $target = if ($Commit) { (Invoke-Native $git @('-C', $Repo, 'rev-parse', "$Commit^{commit}")).Text.Trim() } else { $head }
    Assert ($target -match '^[0-9a-f]{40}$') "cannot resolve release commit '$Commit'"
    Assert ($head -eq $target) "$Repo HEAD is $head, release commit is ${target} - check it out first (the build reads this tree)"
    $base = Invoke-Native $git @('-C', $Repo, 'merge-base', '--is-ancestor', $BaselineCommit, $target)
    Assert ($base.ExitCode -eq 0) "release commit $target does not contain $BaselineCommit (the generation change of this redeploy)"
    # python/ too: the data jobs import stockbot_io from this checkout (data-job.cmd PYTHONPATH) beside the release.
    $dirty = (Invoke-Native $git @('-c', 'core.fsmonitor=false', '-C', $Repo, 'status', '--porcelain', '--untracked-files=all', '--', 'rust', 'ui/desk', 'scripts/ops', 'python')).Text.Trim()
    Assert ($dirty -eq '') "rust/, ui/desk/, scripts/ops/ or python/ differ from $target in ${Repo}:`n$dirty"
    Log "release commit $target"
    # Owner decision 7: an isolated deployment's execd account, before anything is built.
    if ($IsolatedDeclared) { Assert-IsolatedIdentity }

    $started = Get-Date
    # Step c has made sure no stack process runs, so the build has the machine: the two release
    # builds of stock-host (the --bins build, the paper execd) took 10m43s and 9m30s at two jobs
    # (2026-10-20, RUNNER-LOOP-1020 E1). -BuildJobs lowers it when another session builds too.
    $env:CARGO_BUILD_JOBS = "$BuildJobs"
    $env:CARGO_TARGET_DIR = $TargetDir
    $cargoArgs = @('build', '--release', '--locked', '--manifest-path', (Join-Path $Repo 'rust\Cargo.toml'))
    foreach ($p in $CargoPackages) { $cargoArgs += @('-p', $p) }
    $cargoArgs += '--bins'
    Invoke-Change "cargo $($cargoArgs -join ' ') (CARGO_TARGET_DIR=$TargetDir)" {
        New-Item -ItemType Directory -Force -Path $Work | Out-Null
        # rustup resolves rust\rust-toolchain.toml from the working directory, not --manifest-path.
        Push-Location (Join-Path $Repo 'rust')
        try { $r = Invoke-Native 'cargo' $cargoArgs (Join-Path $Work 'cargo-build.log') } finally { Pop-Location }
        Assert ($r.ExitCode -eq 0) "cargo build exit $($r.ExitCode); see $(Join-Path $Work 'cargo-build.log')"
    }
    # PAPER venue (plan/LIVE.md LIVE-13): an execd that is to open a KIS paper venue is built with the
    # kis-paper-order feature; a default build opens a declared venue DISABLED (PAPER_ORDER_FEATURE_ABSENT)
    # and Shadow runs on. Only stock-execd.exe is rebuilt, after the --bins build and before the hashes
    # below, so $built, the archive (Step e copies $Bin) and the install (Step f copies $ReleaseDir) all
    # carry this execd. No later cargo build may touch $ReleaseDir\stock-execd.exe. The read-only probe
    # (its own package and bin, no order sender) is built first and leaves stock-execd.exe alone.
    if ($PaperDeclared) {
        $probeArgs = @('build', '--release', '--locked', '--manifest-path', (Join-Path $Repo 'rust\Cargo.toml'),
                       '-p', 'stock-broker-kis', '--bin', 'kis-paper-probe', '--features', 'net')
        Invoke-Change "cargo $($probeArgs -join ' ') (deploy.toml declares [[paper]]; CARGO_TARGET_DIR=$TargetDir)" {
            Push-Location (Join-Path $Repo 'rust')
            try { $r = Invoke-Native 'cargo' $probeArgs (Join-Path $Work 'cargo-build-paper-probe.log') } finally { Pop-Location }
            Assert ($r.ExitCode -eq 0) "cargo build (kis-paper-probe, net) exit $($r.ExitCode); see $(Join-Path $Work 'cargo-build-paper-probe.log')"
        }
        $execdArgs = @('build', '--release', '--locked', '--manifest-path', (Join-Path $Repo 'rust\Cargo.toml'),
                       '-p', 'stock-host', '--bin', 'stock-execd', '--features', 'kis-paper-order')
        Invoke-Change "cargo $($execdArgs -join ' ') (deploy.toml declares [[paper]]; CARGO_TARGET_DIR=$TargetDir)" {
            Push-Location (Join-Path $Repo 'rust')
            try { $r = Invoke-Native 'cargo' $execdArgs (Join-Path $Work 'cargo-build-execd-paper.log') } finally { Pop-Location }
            Assert ($r.ExitCode -eq 0) "cargo build (stock-execd, kis-paper-order) exit $($r.ExitCode); see $(Join-Path $Work 'cargo-build-execd-paper.log')"
        }
    } else {
        Log 'deploy.toml declares no [[paper]]: stock-execd keeps the default build'
    }
    # LIVE venue (STAGE-BOUNDARIES 9-5): one stock-execd for both roles - kis-paper-order and toss-live-order - rebuilt
    # after the paper build above (which it supersedes), then copied as stock-execd-live.exe, the live role's image (the
    # inventory tells the two execds apart by image name). Its bytes are stock-execd.exe's: a rollback serves it only so.
    if ($LiveDeclared) {
        Assert-LiveIdentity
        $liveArgs = @('build', '--release', '--locked', '--manifest-path', (Join-Path $Repo 'rust\Cargo.toml'),
                      '-p', 'stock-host', '--bin', 'stock-execd', '--features', 'kis-paper-order,toss-live-order')
        Invoke-Change "cargo $($liveArgs -join ' ') (deploy.toml declares [[live]]; CARGO_TARGET_DIR=$TargetDir)" {
            Push-Location (Join-Path $Repo 'rust')
            try { $r = Invoke-Native 'cargo' $liveArgs (Join-Path $Work 'cargo-build-execd-live.log') } finally { Pop-Location }
            Assert ($r.ExitCode -eq 0) "cargo build (stock-execd, kis-paper-order,toss-live-order) exit $($r.ExitCode); see $(Join-Path $Work 'cargo-build-execd-live.log')"
        }
        [void](Copy-Verified (Join-Path $ReleaseDir 'stock-execd.exe') (Join-Path $ReleaseDir 'stock-execd-live.exe'))
    }
    $built = [ordered]@{}
    foreach ($e in $Exes) {
        $path = Join-Path $ReleaseDir "$e.exe"
        $sha = Get-Sha $path
        Assert ($null -ne $sha) "build output missing: $path"
        if ($sha) { $built[$e] = $sha; Log ("  {0,-18} {1}  {2:yyyy-MM-dd HH:mm}" -f $e, $sha, (Get-Item $path).LastWriteTime) }
    }
    if (-not $WhatIfPreference) {
        $help = Invoke-Native (Join-Path $ReleaseDir 'stock-analysis.exe') @('--help')
        Assert ($help.Text -match '\bedge\b') "stock-analysis --help names no 'edge' subcommand"
        $help = Invoke-Native (Join-Path $ReleaseDir 'stock-migrate.exe') @('--help')
        Assert ($help.Text -match 'listing-dates') "stock-migrate --help names no 'listing-dates' subcommand"
    }
    Log ("cargo build {0:n0} s" -f ((Get-Date) - $started).TotalSeconds)

    $started = Get-Date
    $wheel = Resolve-ReleaseWheel $target
    Log ("stockcore wheel {0:n0} s" -f ((Get-Date) - $started).TotalSeconds)

    $deskStage = Join-Path $Work 'desk-dist'
    if (-not $SkipDeskBuild) {
        $started = Get-Date
        Invoke-Change "vite build ui/desk -> $deskStage" {
            $r = Invoke-Native 'pnpm.cmd' @('--dir', (Join-Path $Repo 'ui\desk'), 'exec', 'vite', 'build',
                                            '--outDir', $deskStage, '--emptyOutDir') (Join-Path $Work 'desk-build.log')
            Assert ($r.ExitCode -eq 0) "desk build exit $($r.ExitCode); see $(Join-Path $Work 'desk-build.log')"
            Assert (Test-Path (Join-Path $deskStage 'index.html')) "desk build wrote no index.html"
        }
        Log ("desk build {0:n0} s" -f ((Get-Date) - $started).TotalSeconds)
    }

    # The ReleaseBundle is taken from a clean checkout of the release commit (release_bundle refuses a
    # dirty tree; the working repository carries untracked files) - the same tree as on 09-28/09-29.
    Invoke-Change "git -C $SrcTree checkout --detach $target" {
        $r = Invoke-Native $git @('-C', $SrcTree, 'checkout', '-q', '--detach', $target)
        Assert ($r.ExitCode -eq 0) "checkout of $SrcTree failed: $($r.Text)"
    }
    if (-not $WhatIfPreference) {
        Assert ((Invoke-Native $git @('-C', $SrcTree, 'rev-parse', 'HEAD')).Text.Trim() -eq $target) "$SrcTree is not at $target"
        Assert ((Invoke-Native $git @('-c', 'core.fsmonitor=false', '-C', $SrcTree, 'status', '--porcelain')).Text.Trim() -eq '') "$SrcTree is dirty"
    }
    Set-DeployState 'commit' $target
    Set-DeployState 'built' ([pscustomobject]$built)
    Set-DeployState 'desk_stage' $(if ($SkipDeskBuild) { $null } else { $deskStage })
    Set-DeployState 'wheel' $wheel
}

function Step-B-Quiet {
    $task = Get-TaskOrNull $TaskWatchdog.Path $TaskWatchdog.Name
    Assert ($null -ne $task) "task $($TaskWatchdog.Path)$($TaskWatchdog.Name) not found"
    Assert (Wait-TaskIdle $TaskWatchdog.Path $TaskWatchdog.Name 300) "the watchdog is still running after 5 minutes"
    # Its state before this deploy (the first step b of this stamp), for an aborted run to put back (Restore-Quieted).
    $wdBefore = (Get-DeployState).watchdog_state
    if (-not $wdBefore) { $wdBefore = [string]$task.State; Set-DeployState 'watchdog_state' $wdBefore }
    $script:QuietBefore['watchdog_state'] = [string]$wdBefore
    Invoke-Change "disable $($TaskWatchdog.Name)" {
        Disable-ScheduledTask -TaskPath $TaskWatchdog.Path -TaskName $TaskWatchdog.Name | Out-Null
    }
    if (-not $WhatIfPreference) {
        Assert ((Get-TaskOrNull $TaskWatchdog.Path $TaskWatchdog.Name).State -eq 'Disabled') 'watchdog task is not Disabled'
    }
    Log 'watchdog disabled'
    # desk_sections (registered by hand 2026-10-04 23:07, every 2 minutes) reads runtime.sqlite: off through the
    # backup, the install and the first start - step i turns it on again. Its state before is what e archives.
    $ds = Get-TaskOrNull $TaskDeskSections.Path $TaskDeskSections.Name
    if ($ds) {
        $dsBefore = (Get-DeployState).desk_sections_state
        if (-not $dsBefore) { $dsBefore = [string]$ds.State; Set-DeployState 'desk_sections_state' $dsBefore }
        $script:QuietBefore['desk_sections_state'] = [string]$dsBefore
        Invoke-Change "disable $($TaskDeskSections.Name)" {
            Disable-ScheduledTask -TaskPath $TaskDeskSections.Path -TaskName $TaskDeskSections.Name | Out-Null
        }
        if (-not $WhatIfPreference) {
            Assert (Wait-TaskIdle $TaskDeskSections.Path $TaskDeskSections.Name 600) 'desk_sections still running after 10 minutes'
            Assert ((Get-TaskOrNull $TaskDeskSections.Path $TaskDeskSections.Name).State -eq 'Disabled') 'desk_sections task is not Disabled'
        }
        Log "desk_sections disabled (was $($ds.State))"
    }
    # desk_collect (2026-10-14) reads no runner state (kr_earnings reads the analysis lake) but runs
    # bin\stock-surface.exe every minute, which f replaces: off the same way.
    $dc = Get-TaskOrNull $TaskDeskCollect.Path $TaskDeskCollect.Name
    if ($dc) {
        $dcBefore = (Get-DeployState).desk_collect_state
        if (-not $dcBefore) { $dcBefore = [string]$dc.State; Set-DeployState 'desk_collect_state' $dcBefore }
        $script:QuietBefore['desk_collect_state'] = [string]$dcBefore
        Invoke-Change "disable $($TaskDeskCollect.Name)" {
            Disable-ScheduledTask -TaskPath $TaskDeskCollect.Path -TaskName $TaskDeskCollect.Name | Out-Null
        }
        if (-not $WhatIfPreference) {
            Assert (Wait-TaskIdle $TaskDeskCollect.Path $TaskDeskCollect.Name 600) 'desk_collect still running after 10 minutes'
            Assert ((Get-TaskOrNull $TaskDeskCollect.Path $TaskDeskCollect.Name).State -eq 'Disabled') 'desk_collect task is not Disabled'
        }
        Log "desk_collect disabled (was $($dc.State))"
    }
    # The report worker holds no state between requests (worker.rs): disabled here, ended in c if it runs.
    $rw = Get-TaskOrNull $TaskReportWorker.Path $TaskReportWorker.Name
    if ($rw) {
        $rwBefore = (Get-DeployState).report_worker_state
        if (-not $rwBefore) { $rwBefore = [string]$rw.State; Set-DeployState 'report_worker_state' $rwBefore }
        $script:QuietBefore['report_worker_state'] = [string]$rwBefore
        Invoke-Change "disable $($TaskReportWorker.Name)" {
            Disable-ScheduledTask -TaskPath $TaskReportWorker.Path -TaskName $TaskReportWorker.Name | Out-Null
        }
        if (-not $WhatIfPreference) {
            # A running resident worker reads 'Running' once disabled - its instance runs on until c ends it
            # (11-02 15:40: install e aborted here on 'Running'): the task's own flag says it is off.
            $rwNow = Get-TaskOrNull $TaskReportWorker.Path $TaskReportWorker.Name
            Assert ($rwNow.State -eq 'Disabled' -or ($rwNow.State -eq 'Running' -and -not $rwNow.Settings.Enabled)) 'report-worker task is not Disabled'
        }
        Log "report-worker disabled (was $($rw.State))"
    }
}

# What step b turned off, as it was before (deploy-state.json keeps the same across -Step runs of one stamp; a -WhatIf
# run writes none, so this run's own record comes first).
$script:QuietBefore = @{}

# An aborted run puts back the tasks step b turned off (FIX-1021 D1): 2026-10-21 03:11 an install aborted in step c
# ("processes present") with the watchdog disabled, and when the stack died at 04:50 nothing restarted it. The
# watchdog only recovers an unclean death and never starts a runner the operator stopped (stack-watchdog.ps1), so it
# goes back on after an abort in any step but f and a rollback - there binaries may be half copied and it could start
# the desk from them; that case is logged with what to re-enable. desk_sections / desk_collect go back the same way
# (step f turns them on itself once its copy is done, so after f they are found on and left alone).
function Restore-Quieted([string]$AbortedIn) {
    $tasks = @(@{ Task = $TaskWatchdog; Key = 'watchdog_state' }, @{ Task = $TaskDeskSections; Key = 'desk_sections_state' },
               @{ Task = $TaskDeskCollect; Key = 'desk_collect_state' }, @{ Task = $TaskReportWorker; Key = 'report_worker_state' })
    $st = Get-DeployState
    foreach ($d in $tasks) {
        $before = if ($script:QuietBefore.ContainsKey($d.Key)) { [string]$script:QuietBefore[$d.Key] } else { [string]$st.($d.Key) }
        if (-not $before -or $before -eq 'Disabled') { continue }
        $task = Get-TaskOrNull $d.Task.Path $d.Task.Name
        if (-not $task) { continue }
        # The task's own flag, not its state: a disabled task whose instance still runs reads 'Running' (11-02 15:40 -
        # the abort left the running report worker disabled).
        if (-not $WhatIfPreference -and $task.Settings.Enabled) { continue }
        if (@('f', 'rollback') -contains $AbortedIn) {
            Log ("{0} stays Disabled (it was {1} before step b): aborted in step {2}, binaries may be half copied - after the fix or -Rollback: Enable-ScheduledTask -TaskPath '{3}' -TaskName '{0}'" -f $d.Task.Name, $before, $AbortedIn, $d.Task.Path)
            continue
        }
        Invoke-Change "enable $($d.Task.Name) (it was $before before step b)" {
            Enable-ScheduledTask -TaskPath $d.Task.Path -TaskName $d.Task.Name | Out-Null
        }
        if (-not $WhatIfPreference) { Log "$($d.Task.Name) enabled again (it was $before before step b)" }
    }
}

function Step-C-NoProcesses {
    Stop-Standalones
    # The report worker first (resident, no state between requests - worker.rs): it is a stock-surface.exe the stop's
    # process list counts, and no stockctl stop ends it (11-02: install g's stop waited 300 s on it and aborted).
    $rw = Get-TaskOrNull $TaskReportWorker.Path $TaskReportWorker.Name
    if ($rw -and [string]$rw.State -eq 'Running') {
        Invoke-Change "end $($TaskReportWorker.Name) (resident, no state between requests)" {
            Stop-ScheduledTask -TaskPath $TaskReportWorker.Path -TaskName $TaskReportWorker.Name
        }
        if (-not $WhatIfPreference) {
            Assert (Wait-TaskIdle $TaskReportWorker.Path $TaskReportWorker.Name 60) 'report-worker still running 60 s after Stop-ScheduledTask'
            Start-Sleep -Seconds 2
        }
    }
    # Ending the task ends report-worker.cmd, not the stock-surface.exe it started (11-02 15:44: install f stopped
    # the stack, then found the worker alive with its task Ready): that one is ended by its command line.
    $workers = @(Get-CimInstance Win32_Process -Filter "Name='stock-surface.exe'" |
        Where-Object { $_.CommandLine -and $_.CommandLine -match '\sreport-worker\s' })
    foreach ($w in $workers) {
        Invoke-Change "stop report-worker pid $($w.ProcessId) (its task ended, the process did not)" { Stop-Process -Id $w.ProcessId -Force }
    }
    if ($workers.Count -gt 0 -and -not $WhatIfPreference) { Start-Sleep -Seconds 2 }
    $desk = @(Get-DeskServeProcesses)
    if ($desk.Count -gt 0 -and $StopDesk) {
        foreach ($p in $desk) {
            Invoke-Change "stop desk serve pid $($p.ProcessId)" { Stop-Process -Id $p.ProcessId -Force }
        }
        if (-not $WhatIfPreference) { Start-Sleep -Seconds 3 }
    }
    $left = @(Get-StackProcesses)
    # An install that starts the runner again (-ShadowStart) takes a serving stack down itself, through the audited
    # stop (owner 2026-10-21: the lead runs installs end to end). A paper account's position or working order keeps
    # the ops buttons' refusal (Get-PaperHoldingReason: a stop halts its protective exits) - except a position alone
    # (no working order) while its market is shut, when no protective exit could fill anyway: the KR paper venue
    # outside 08:00-20:00 KST on a weekday (NXT's day), or a weekend. Anything unread still refuses.
    if ($left.Count -gt 0 -and $ShadowStart) {
        $holding = if (Get-Command Get-PaperHoldingReason -ErrorAction SilentlyContinue) {
            Get-PaperHoldingReason $State $VenvPy (Join-Path $DeployDir 'shadow_config.json')
        } else { "missing $PaperHoldingScript - not stopping blind" }
        if ($holding) {
            $kst = [System.TimeZoneInfo]::ConvertTimeBySystemTimeZoneId((Get-Date).ToUniversalTime(), 'Korea Standard Time')
            $weekend = $kst.DayOfWeek -eq [DayOfWeek]::Saturday -or $kst.DayOfWeek -eq [DayOfWeek]::Sunday
            # KR paper orders go out in the regular session only - KIS paper takes no after-hours order
            # (AccountGates::extended_orders = shadow only): shut from 15:40 (the closing call done) to 08:00
            # KST, or on a weekend (lead 2026-10-22, owner: install after the KR close).
            $kstMin = $kst.Hour * 60 + $kst.Minute
            $krShut = $weekend -or $kstMin -lt 480 -or $kstMin -ge 940
            # US paper orders go out in the regular session only (09:30-16:00 ET): shut outside 09:00-16:30 ET or on an
            # ET weekend (lead 2026-10-22: US-PAPER-1 holds lots; install 20261022g refused at 06:48 KST, US shut).
            $et = [System.TimeZoneInfo]::ConvertTimeBySystemTimeZoneId((Get-Date).ToUniversalTime(), 'Eastern Standard Time')
            $etMin = $et.Hour * 60 + $et.Minute
            $usShut = $et.DayOfWeek -eq [DayOfWeek]::Saturday -or $et.DayOfWeek -eq [DayOfWeek]::Sunday -or $etMin -lt 540 -or $etMin -ge 990
            $acct = '(KR|US)-[A-Za-z0-9_-]+'
            # A working order of a shut market is a DAY order its session already ended (paper venues take no
            # after-hours order): the ledger's state is settled by the restart's reconcile, nothing can fill
            # (lead 2026-10-22: five KR PENDING_CANCEL buys of the 09:03 / 15:19 cancels held install i at 15:55).
            $positionOnly = ($holding -match "positions: $acct x\d+(, $acct x\d+)*; working orders: (none|$acct x\d+(, $acct x\d+)*)") -or
                            ($holding -match "^paper account\(s\) $acct(, $acct)*: the broker shows holdings")
            $marketsHeld = @([regex]::Matches($holding, '\b(KR|US)-[A-Za-z0-9_]+(-[A-Za-z0-9_]+)*') | ForEach-Object { $_.Groups[1].Value } | Sort-Object -Unique)
            $allShut = $marketsHeld.Count -gt 0 -and -not (($marketsHeld -contains 'KR' -and -not $krShut) -or ($marketsHeld -contains 'US' -and -not $usShut))
            Assert ($positionOnly -and $allShut) ("the runner is serving and a paper account holds risk; the install stops it only while every market it holds or works in is shut (KR: weekday 15:40-08:00 KST, weekend; US: outside 09:00-16:30 ET, ET weekend) - now {0:yyyy-MM-dd HH:mm} KST / {1:HH:mm} ET: {2}" -f $kst, $et, $holding)
            Log ("paper positions kept across the stop - every held market is shut ({0:yyyy-MM-dd HH:mm} KST / {1:HH:mm} ET): {2}" -f $kst, $et, $holding)
        }
        $stopMs = 120000
        $hit = [regex]::Match([System.IO.File]::ReadAllText('C:\stock\deploy\stockctl.toml'), '(?m)^stop_timeout_ms\s*=\s*(\d+)')
        if ($hit.Success) { $stopMs = [int64]$hit.Groups[1].Value }
        $down = Stop-Stack ([int](2 * $stopMs / 1000 + 60))
        if (-not $down) { $down = Stop-StrandedDrain }
        Assert $down 'the audited stop did not take the stack down'
        $left = @(Get-StackProcesses)
    }
    Wait-DataJobs
    $left = @(Get-StackProcesses)
    $jobs = @(Get-CimInstance Win32_Process -Filter "Name='python.exe'" |
        Where-Object { $_.CommandLine -and $_.CommandLine -match 'desk_sections|session_brief' })
    $list = (@($left | ForEach-Object { "$($_.Name)#$($_.Pid) $($_.CommandLine)" }) + @($jobs | ForEach-Object { "python#$($_.ProcessId) $($_.CommandLine)" })) -join "`n  "
    Assert ($left.Count -eq 0 -and $jobs.Count -eq 0) "processes present - stop them first (lead decision; -StopDesk stops only the desk serve; a stock-execd-live.exe left alone stops only through its task: Stop-ScheduledTask -TaskPath '$($TaskLiveExecd.Path)' -TaskName '$($TaskLiveExecd.Name)'; an isolated paper execd (stock-execd.exe, $($TaskPaperExecd.Path)$($TaskPaperExecd.Name)) stops through stockctl's control pipe - start and stop the stack, or end its task by hand once no paper order works):`n  $list"
    $rows = Get-HealthRows
    $line = ($rows -split "`n" | Where-Object { $_ -match '^stockctl\.json' } | Select-Object -First 1)
    Log "health: $line"
    Assert (-not ($line -match '^stockctl\.json\s+(SERVING|STARTING|RUNNING|OK)\b')) 'stockctl.json says the supervisor is up'
    Log 'no runner/desk process'
}

# ---------------------------------------------------------------- fresh state (-FreshState, owner decision 2026-10-19)
# What step d deletes from $Root, each present one once ($FreshMoveFiles, $FreshMoveDirs).
function Get-FreshStateItems([string]$Root) {
    $items = @()
    foreach ($rel in $FreshMoveFiles) {
        if (Test-Path -LiteralPath (Join-Path $Root $rel) -PathType Leaf) {
            $items += [pscustomobject]@{ rel = $rel; kind = 'file' }
        }
    }
    foreach ($rel in $FreshMoveDirs) {
        if (Test-Path -LiteralPath (Join-Path $Root $rel) -PathType Container) { $items += [pscustomobject]@{ rel = $rel; kind = 'dir' } }
    }
    return @($items)
}

function Write-FreshReceipt($Doc, [string]$Path) {
    if ($WhatIfPreference) { return }
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $Path) | Out-Null
    Write-Utf8 $Path ($Doc | ConvertTo-Json -Depth 6)
}

# Nothing that writes state runs: the stack (the collector and the Toss reader among its images), the standalone
# supervisors, the desk serve and the desk_sections / session_brief jobs, and the watchdog is off (it could start a
# runner mid-deletion). This step stops none of them: the lead and the owner do (step b / c, the standalone tasks).
function Assert-FreshStateQuiet {
    $left = @(Get-StackProcesses)
    $standalone = @(Get-CimInstance Win32_Process -Filter "Name='stock-standalone.exe'")
    $jobs = @(Get-CimInstance Win32_Process -Filter "Name='python.exe'" |
        Where-Object { $_.CommandLine -and $_.CommandLine -match 'desk_sections|session_brief' })
    $tasks = @($Standalones | ForEach-Object { Get-TaskOrNull '\STOCK\' $_.Task } | Where-Object { $_ -and [string]$_.State -eq 'Running' })
    $list = (@($left | ForEach-Object { "$($_.Name)#$($_.Pid)" }) + @($standalone | ForEach-Object { "stock-standalone#$($_.ProcessId)" }) +
             @($jobs | ForEach-Object { "python#$($_.ProcessId) $($_.CommandLine)" }) + @($tasks | ForEach-Object { "task $($_.TaskName) Running" })) -join "`n  "
    Assert ($left.Count -eq 0 -and $standalone.Count -eq 0 -and $jobs.Count -eq 0 -and $tasks.Count -eq 0) "fresh state REFUSED: these write $State - stop them first (the lead / the owner; step c stops the enabled standalones, -StopDesk the desk serve):`n  $list"
    $wd = Get-TaskOrNull $TaskWatchdog.Path $TaskWatchdog.Name
    Assert (-not $wd -or [string]$wd.State -eq 'Disabled') 'fresh state REFUSED: the watchdog is not disabled (step b) - it could start a runner mid-deletion'
    $line = ((Get-HealthRows) -split "`n" | Where-Object { $_ -match '^stockctl\.json' } | Select-Object -First 1)
    Assert (-not ($line -match '^stockctl\.json\s+(SERVING|STARTING|RUNNING|OK)\b')) "fresh state REFUSED: stockctl.json says the supervisor is up: $line"
}

# A kill (account or scoped) or a pause engaged in runtime.sqlite: a fresh runtime opens with none (an absent control is
# the open state, control.rs kill_view), so deleting the file would release them - a kill release is the owner's own
# act. $null when none is engaged; a database that does not read refuses (nothing is deleted blind).
function Get-FreshStateControlReason([string]$Db) {
    if (-not (Test-Path -LiteralPath $Db -PathType Leaf)) { return $null }
    $path = $Db.Replace('\', '/')
    $code = @"
import json, sqlite3
c = sqlite3.connect("file:${path}?mode=ro", uri=True)
have = {r[0] for r in c.execute("SELECT name FROM sqlite_master WHERE type = 'table'")}
out = {"kill": [], "scoped": [], "paused": []}
if "kill_switch" in have:
    out["kill"] = [r[0] for r in c.execute("SELECT account_id FROM kill_switch WHERE engaged = 1")]
if "kill_scopes" in have:
    out["scoped"] = ["%s %s:%s" % r for r in c.execute("SELECT account_id, scope_kind, scope_id FROM kill_scopes WHERE engaged = 1")]
if "human_account_control" in have:
    out["paused"] = [r[0] for r in c.execute("SELECT account_id FROM human_account_control WHERE paused = 1")]
print(json.dumps(out))
"@
    try {
        $text = ($code | & $VenvPy -I - 2>&1 | Out-String).Trim()
        $rc = $LASTEXITCODE
    } catch { return "the kill / pause controls of $Db could not be read ($($_.Exception.Message)) - nothing is deleted blind" }
    if ($rc -ne 0) { return "the kill / pause controls of $Db could not be read ($text) - nothing is deleted blind" }
    try { $r = $text | ConvertFrom-Json } catch { return "the kill / pause controls of $Db could not be read ($text) - nothing is deleted blind" }
    $held = @()
    if (@($r.kill).Count) { $held += "kill engaged: $(@($r.kill) -join ', ')" }
    if (@($r.scoped).Count) { $held += "scoped kill engaged: $(@($r.scoped) -join ', ')" }
    if (@($r.paused).Count) { $held += "new risk paused: $(@($r.paused) -join ', ')" }
    if ($held.Count -eq 0) { return $null }
    return ("{0} - a fresh runtime opens with none, so deleting the file would release them; release them through their commands first (the owner's call), or keep the state" -f ($held -join '; '))
}

# Deletes every item of the receipt not deleted yet, the receipt written after each - a stopped d finishes the
# receipt's own list and nothing else.
function Remove-FreshItems($Doc, [string]$Root, [string]$ReceiptPath) {
    foreach ($item in @($Doc.items)) {
        if ($item.deleted) { continue }
        $p = Join-Path $Root ([string]$item.rel)
        if (Test-Path -LiteralPath $p) {
            Invoke-Change "delete $p ($([string]$item.kind), $([int64]$item.size) B)" {
                if ([string]$item.kind -eq 'dir') { Remove-Item -LiteralPath $p -Recurse -Force }
                else { Remove-Item -LiteralPath $p -Force }
            }
        }
        if ($WhatIfPreference) { continue }
        Assert (-not (Test-Path -LiteralPath $p)) "fresh state: $p is still there after its deletion"
        $item.deleted = $true
        $item.deleted_at = (Get-Date).ToString('s')
        Write-FreshReceipt $Doc $ReceiptPath
        Log ("  deleted {0,-40} {1,16:n0} B" -f $item.rel, [int64]$item.size)
    }
}

# Step d with -FreshState: the old Shadow state deleted ("Fresh state" in .DESCRIPTION); the caller then backs up what
# stays, as a normal d does.
function Invoke-FreshStateDelete {
    Assert (Test-Path $VenvPy) "missing $VenvPy"
    if (Test-Path -LiteralPath $FreshReceipt) {
        $doc = Read-Json $FreshReceipt
        Assert ([string]$doc.schema -eq 'stockbot.fresh_state_receipt.v2') "$FreshReceipt is not a stockbot.fresh_state_receipt.v2 receipt"
        Assert ([string]$doc.state_dir -eq [System.IO.Path]::GetFullPath($State)) "$FreshReceipt is of $($doc.state_dir), not $State"
        if ([string]$doc.status -eq 'DELETED') {
            # Step o may have made the new files under these names since: nothing of the list is deleted again.
            Log "fresh state: the old Shadow state was deleted at $($doc.finished_at) ($FreshReceipt) - nothing to delete"
            return
        }
        Log "fresh state: receipt $FreshReceipt ($($doc.status)) - finishing its list"
        Assert-FreshStateQuiet
        Assert (-not (Get-DeployState).runner_started) "fresh state REFUSED: this stamp's step h started a runner since the deletion began - resolve by hand"
    } else {
        Assert-FreshStateQuiet
        Assert (-not (Get-DeployState).runner_started) "fresh state REFUSED: this stamp's step h already started a runner on the old state - a fresh state takes a new -Stamp"
        Assert (-not (Test-Path -LiteralPath $LiveExecdState)) "fresh state REFUSED: $LiveExecdState exists - the live execd's book is linked to this runtime and is real money; a fresh state does not touch it (resolve by hand, or keep the state)"
        Assert (Test-Path -LiteralPath $PaperHoldingScript) "fresh state REFUSED: $PaperHoldingScript is missing - the paper holdings cannot be read"
        $paper = Get-PaperHoldingReason $State $VenvPy (Join-Path $DeployDir 'shadow_config.json')
        if ($paper -and $FreshStateHoldingApproval.Trim()) {
            Log ("WARNING fresh state with a paper holding ({0}) - approved: {1}; the position stays at the broker with no record until it is entered again" -f $paper, $FreshStateHoldingApproval.Trim())
        } else {
            Assert (-not $paper) "fresh state REFUSED: $paper - a paper position or order would stay at the broker with its record deleted (-FreshStateHoldingApproval '<who> <date>' when the owner decided it)"
        }
        $control = Get-FreshStateControlReason (Join-Path $State 'runtime.sqlite')
        Assert (-not $control) "fresh state REFUSED: $control"
        Log 'fresh state: no stack process, no paper holding or working order, no kill or pause engaged'
        $gen = Get-Generations
        $dbs = @(foreach ($name in $StateDbs.Keys) {
            [pscustomobject]@{ name = $name; rel = (Get-StateDbRel $name); user_version = $gen[$name] }
        })
        $doc = [pscustomobject]@{
            schema = 'stockbot.fresh_state_receipt.v2'
            stamp = $Stamp
            state_dir = [System.IO.Path]::GetFullPath($State)
            decided = 'owner decision 2026-10-19: the install starts the Shadow state anew; the old state is deleted, not backed up'
            paper_holding = $(if ($paper) { [string]$paper } else { $null })
            paper_holding_approved = $(if ($paper) { $FreshStateHoldingApproval.Trim() } else { $null })
            status = 'DELETING'
            started_at = (Get-Date).ToString('s')
            finished_at = $null
            databases = $dbs
            items = @(Get-FreshStateItems $State | ForEach-Object {
                $p = Join-Path $State $_.rel
                $isDir = [string]$_.kind -eq 'dir'
                $bytes = if ($isDir) { [int64](@(Get-ChildItem -LiteralPath $p -File -Recurse -Force | Measure-Object -Property Length -Sum).Sum) } else { [int64](Get-Item -LiteralPath $p).Length }
                $count = if ($isDir) { @(Get-ChildItem -LiteralPath $p -File -Recurse -Force).Count } else { 1 }
                [pscustomobject]@{ rel = [string]$_.rel; kind = [string]$_.kind; size = $bytes; files = $count
                                   modified = (Get-Item -LiteralPath $p).LastWriteTime.ToString('s'); deleted = $false; deleted_at = $null } })
        }
        foreach ($d in $dbs) { Log ("  {0,-17} {1} generation {2}" -f $d.name, $d.rel, $(if ($null -eq $d.user_version) { 'absent' } else { $d.user_version })) }
        foreach ($i in @($doc.items)) { Log ("  to delete {0,-40} {1,16:n0} B ({2} file(s))" -f $i.rel, [int64]$i.size, $i.files) }
        Write-FreshReceipt $doc $FreshReceipt
    }
    Remove-FreshItems $doc $State $FreshReceipt
    if ($WhatIfPreference) { return }
    $left = @(Get-FreshStateItems $State)
    Assert ($left.Count -eq 0) "fresh state: still in ${State}: $(($left | ForEach-Object { $_.rel }) -join ', ')"
    $doc.status = 'DELETED'
    $doc.finished_at = (Get-Date).ToString('s')
    Write-FreshReceipt $doc $FreshReceipt
    $total = [int64]0
    foreach ($i in @($doc.items)) { $total += [int64]$i.size }
    Set-DeployState 'fresh_state' ([pscustomobject]@{ receipt = $FreshReceipt; items = @($doc.items).Count; bytes = $total; at = [string]$doc.finished_at })
    Log ("fresh state: {0} item(s), {1:n0} B of the old Shadow state deleted (receipt {2}); the rest is backed up as always" -f
         @($doc.items).Count, $total, $FreshReceipt)
}

function Step-D-Backup {
    if ($FreshState) { Invoke-FreshStateDelete }
    elseif (Test-Path -LiteralPath $FreshReceipt) {
        Fail "this stamp's step d deleted the Shadow state ($FreshReceipt): run step d with -FreshState"
    }
    Assert (Test-Path $VenvPy) "missing $VenvPy"
    $manifest = Join-Path $BackupDir 'backup_manifest.json'
    if (Test-Path -LiteralPath $manifest) {
        Log "backup exists: $manifest - verifying it still describes the live files"
        $doc = Read-Json $manifest
        foreach ($db in $doc.databases) {
            if ($FreshState -and $StateDbs.Contains([string]$db.name)) { Log "  $($db.name): deleted by -FreshState since this backup"; continue }
            # sha256 is the copy's: the backup API writes the copy's own header (the file change counter), so it
            # never equals the source. source_sha256 / source_wal_sha256 are the live files as the backup read them.
            Assert ($null -ne $db.source_sha256) "$manifest has no source_sha256 (written before state_db.py recorded the live files): it cannot show $($db.name) unchanged - move that backup aside and run d again"
            $path = Get-StateDbPath $db.name
            $live = Get-Sha $path
            $wal = $path + '-wal'
            $liveWal = if ((Test-Path -LiteralPath $wal -PathType Leaf) -and (Get-Item -LiteralPath $wal).Length -gt 0) { Get-Sha $wal } else { $null }
            # Item A: step p moved execution.sqlite into execd's own directory after this backup, its -wal checkpointed
            # into it first - the same database, other bytes. Its move record says what it found and what it left.
            $moved = (Get-DeployState).execd_state_moved
            $sameMoved = $db.name -eq 'execution.sqlite' -and -not $db.dir -and $moved -and
                         [string]$moved.source_sha256 -eq [string]$db.source_sha256 -and
                         [string]$moved.source_wal_sha256 -eq [string]$db.source_wal_sha256 -and
                         [string]$moved.moved_sha256 -eq $live -and $null -eq $liveWal
            if ($sameMoved) { Log "  $($db.name): moved into $PaperExecdState by step p since the backup (checkpointed; the move record matches)"; continue }
            Assert ($live -eq $db.source_sha256 -and $liveWal -eq $db.source_wal_sha256) "$($db.name) changed since the backup in $BackupDir (move that backup aside and run d again)"
        }
        $v = Invoke-Native $VenvPy @($StateDbPy, 'verify', '--manifest', $manifest)
        Assert ($v.ExitCode -eq 0) "backup verify failed: $($v.Text)"
        Set-DeployState 'backup_manifest' $manifest
        return
    }
    $release = Get-ReleaseGenerations
    $now = Get-Generations
    foreach ($name in $StateDbs.Keys) {
        $found = $now[$name]
        if ($FreshState) {
            # Deleted (under -WhatIf: what would be deleted - the files are still there).
            if (-not $WhatIfPreference) { Assert ($null -eq $found) "$name is in $State after the fresh-state deletion" }
            continue
        }
        Assert ($null -ne $found) "$name is missing in $State"
        # Older or equal: the release migrates it forward (or opens it as it is). Newer: the release cannot
        # open it, and a backup taken now would not be a pre-migration one.
        Assert ([int]$found -ge 1 -and [int]$found -le $release[$name]) ("{0} is at generation {1}; the release opens generation {2} - at most that is backed up" -f $name, $found, $release[$name])
        Log ("  {0}: generation {1} -> release {2}" -f $name, $found, $release[$name])
    }
    $need = 0
    if (-not $FreshState) { foreach ($name in $StateDbs.Keys) { $need += (Get-Item (Get-StateDbPath $name)).Length } }
    $free = (Get-PSDrive -Name ($StockRoot.Substring(0, 1))).Free
    Assert ($free -gt (2 * $need + 5GB)) ("free {0:n1} GB < 2 x {1:n1} GB + 5 GB" -f ($free / 1GB), ($need / 1GB))
    $started = Get-Date
    $dbArgs = @($StateDbPy, 'backup', '--state-dir', $State, '--out-dir', $BackupDir, '--quick-check', '--copy-extra')
    # The generation each file has now: state_db.py refuses the copy if it moved before the copy began. Item A: a file
    # in execd's own directory is named by its folder too (paper-execd/execution.sqlite) - the manifest keeps the name
    # and records the folder, where a restore puts it back.
    if (-not $FreshState) { foreach ($name in $StateDbs.Keys) { $dbArgs += @('--db', ("{0}={1}" -f (Get-StateDbRel $name).Replace('\', '/'), $now[$name])) } }
    $dbArgs += @('--db', 'human.sqlite')
    # The desk live-view cache: v1 until the collector writes live_view.v2.sqlite (10-level KR book, b7 2026-10-08);
    # back up whichever exists - a fresh install has no v2 yet, an upgraded one keeps the old v1 next to it.
    foreach ($lv in @('live_view.v1.sqlite', 'live_view.v2.sqlite')) {
        if (Test-Path -LiteralPath (Join-Path $State $lv)) { $dbArgs += @('--db', $lv) }
    }
    Invoke-Change "SQLite backup $State -> $BackupDir" {
        $r = Invoke-Native $VenvPy $dbArgs (Join-Path $Work 'backup.json')
        Assert ($r.ExitCode -eq 0) "backup failed (exit $($r.ExitCode)): $($r.Text)"
        $doc = $r.Text | ConvertFrom-Json
        foreach ($db in $doc.databases) {
            Log ("  {0,-20} gen {1,2}  {2,14:n0} B  sha256 {3}  backup {4} s  quick_check {5} ({6} s)" -f $db.name, $db.user_version, $db.size, $db.sha256, $db.backup_seconds, $db.quick_check, $db.quick_check_seconds)
        }
    }
    Log ("backup {0:n0} s" -f ((Get-Date) - $started).TotalSeconds)
    Set-DeployState 'backup_manifest' $manifest
}

function Step-E-Archive {
    # M4: the ACLs step p changes, before anything else (idempotent: what this stamp saved already is kept).
    Save-AclBackup 'e'
    $manifestPath = Join-Path $ArchiveDir 'archive_manifest.json'
    if (Test-Path -LiteralPath $manifestPath) {
        Log "archive exists: $manifestPath - checking it against the installed files"
        $doc = Read-Json $manifestPath
        foreach ($item in $doc.files) {
            if ($item.source -like '*\ui\desk\dist*') { continue }
            Assert ((Get-Sha $item.source) -eq $item.sha256 -or (Get-Sha $item.archived) -eq $item.sha256) "archive entry $($item.archived) does not match"
        }
        Set-DeployState 'archive_manifest' $manifestPath
        return
    }
    $pairs = @()
    foreach ($e in $Exes) { $pairs += ,@((Join-Path $Bin "$e.exe"), (Join-Path $ArchiveDir "$e.exe")) }
    $pairs += ,@((Join-Path $Bin 'stock-analysis.exe.new'), (Join-Path $ArchiveDir 'stock-analysis.exe.new'))
    $pairs += ,@($DeskExe, (Join-Path $ArchiveDir 'desk\stock-surface.exe'))
    $pairs += ,@((Join-Path $Bin 'stack-watchdog.ps1'), (Join-Path $ArchiveDir 'stack-watchdog.ps1'))
    foreach ($w in @($UsUniverseCmd, $UsUniverseRefresh, $UsUniverseMonthlyCmd)) { $pairs += ,@($w, (Join-Path $ArchiveDir (Split-Path -Leaf $w))) }
    foreach ($f in $DeployFiles) { $pairs += ,@((Join-Path $DeployDir $f), (Join-Path $ArchiveDir "deploy\$f")) }
    $pairs += ,@($OperatorToml, (Join-Path $ArchiveDir 'etc\deploy.toml'))
    $files = @()
    foreach ($pair in $pairs) {
        if (-not (Test-Path -LiteralPath $pair[0])) { Log "  (absent, not archived) $($pair[0])"; continue }
        $sha = Copy-Verified $pair[0] $pair[1]
        $files += [pscustomobject]@{ source = $pair[0]; archived = $pair[1]; sha256 = $sha; size = (Get-Item -LiteralPath $pair[0]).Length }
    }
    if (Test-Path -LiteralPath $DeskDist) {
        Invoke-Change "archive desk dist $DeskDist" { Invoke-Robocopy $DeskDist (Join-Path $ArchiveDir 'desk-dist') }
        $files += [pscustomobject]@{ source = $DeskDist; archived = (Join-Path $ArchiveDir 'desk-dist'); sha256 = (Get-TextSha (Get-TreeManifest $DeskDist)); size = 0 }
    }
    $sr = Get-TaskOrNull $TaskSurfaceRefresh.Path $TaskSurfaceRefresh.Name
    if ($sr) {
        Invoke-Change "export task $($TaskSurfaceRefresh.Name)" {
            Write-Utf8 (Join-Path $ArchiveDir 'task-surface_refresh.xml') (Export-ScheduledTask -TaskPath $TaskSurfaceRefresh.Path -TaskName $TaskSurfaceRefresh.Name)
            Write-Utf8 (Join-Path $ArchiveDir 'task-surface_refresh.state') ([string]$sr.State)
        }
    }
    # desk_sections in its state before step b (deploy-state.json), for a rollback to this archive.
    $ds = Get-TaskOrNull $TaskDeskSections.Path $TaskDeskSections.Name
    if ($ds) {
        $before = (Get-DeployState).desk_sections_state
        $dsState = if ($before) { [string]$before } else { [string]$ds.State }
        Invoke-Change "export task $($TaskDeskSections.Name) ($dsState)" {
            Write-Utf8 (Join-Path $ArchiveDir 'task-desk_sections.xml') (Export-ScheduledTask -TaskPath $TaskDeskSections.Path -TaskName $TaskDeskSections.Name)
            Write-Utf8 (Join-Path $ArchiveDir 'task-desk_sections.state') $dsState
        }
    }
    $dc = Get-TaskOrNull $TaskDeskCollect.Path $TaskDeskCollect.Name
    if ($dc) {
        $before = (Get-DeployState).desk_collect_state
        $dcState = if ($before) { [string]$before } else { [string]$dc.State }
        Invoke-Change "export task $($TaskDeskCollect.Name) ($dcState)" {
            Write-Utf8 (Join-Path $ArchiveDir 'task-desk_collect.xml') (Export-ScheduledTask -TaskPath $TaskDeskCollect.Path -TaskName $TaskDeskCollect.Name)
            Write-Utf8 (Join-Path $ArchiveDir 'task-desk_collect.state') $dcState
        }
    }
    Invoke-Change "write $manifestPath" {
        Write-Utf8 $manifestPath ([pscustomobject]@{ schema = 'stockbot.deploy_archive.v1'; stamp = $Stamp; files = $files } | ConvertTo-Json -Depth 5)
    }
    Log "archived $($files.Count) entries into $ArchiveDir"
    Set-DeployState 'archive_manifest' $manifestPath
}

function Step-F-Install {
    $st = Get-DeployState
    Assert ($null -ne $st.commit -and $null -ne $st.built) 'step a has not recorded a build (deploy-state.json)'
    Assert ($null -ne $st.backup_manifest -and (Test-Path -LiteralPath ([string]$st.backup_manifest))) 'step d has not recorded a backup - nothing is installed before the backup'
    Assert ($null -ne $st.archive_manifest -and (Test-Path -LiteralPath ([string]$st.archive_manifest))) 'step e has not recorded an archive'
    Assert (@(Get-StackProcesses).Count -eq 0) 'a runner/desk process is up (step c)'
    $wdTask = Get-TaskOrNull $TaskWatchdog.Path $TaskWatchdog.Name
    Assert ($wdTask -and $wdTask.State -eq 'Disabled') 'the watchdog is not disabled (step b)'
    $commitFull = if ($st.commit) { [string]$st.commit } else { (Invoke-Native 'git' @('-C', $Repo, 'rev-parse', 'HEAD')).Text.Trim() }
    $short = $commitFull.Substring(0, 8)

    # 0. what f would otherwise refuse halfway, checked before anything is installed - a conflict stops f with
    #    nothing changed: the desk asset manifest, named per release (desk-asset-manifest-<release8>.txt: a later
    #    run of this script with another release writes its own file), against an existing one; the US universe
    #    task's action; the exported calendar (Export-HistoryCalendar, with the wheel's stockcore) against an
    #    existing calendar file, installed only when it is new.
    $assetManifest = Join-Path $Etc "desk-asset-manifest-$short.txt"
    $assetText = Get-AssetManifestText $st
    if ($null -ne $assetText -and (Test-Path -LiteralPath $assetManifest)) {
        Assert ([System.IO.File]::ReadAllText($assetManifest) -ceq $assetText) "$assetManifest exists with other content - move it aside (nothing is installed yet)"
    }
    Assert-UsUniverseTask
    $wheel = [string]$st.wheel
    $haveWheel = [bool]($wheel -and (Test-Path -LiteralPath $wheel))
    Assert $haveWheel "step a has not recorded an existing stockcore wheel (deploy-state.json wheel = '$wheel')"
    $calendar = $null
    if (-not $SkipHistory -and $haveWheel) { $calendar = Export-HistoryCalendar $wheel }

    # 1. binaries (+ the desk's own copy; the staged stock-analysis.exe.new is replaced by this build); one a task
    #    is running is renamed aside (Install-Binary)
    foreach ($e in $Exes) {
        $src = Join-Path $ReleaseDir "$e.exe"
        Assert ((Get-Sha $src) -eq $st.built.$e) "$src changed since step a"
        [void](Install-Binary $src (Join-Path $Bin "$e.exe"))
    }
    [void](Install-Binary (Join-Path $ReleaseDir 'stock-surface.exe') $DeskExe)
    if (Test-Path -LiteralPath (Join-Path $Bin 'stock-analysis.exe.new')) {
        Invoke-Change 'remove the staged stock-analysis.exe.new (archived in e; this build carries edge)' {
            Remove-Item -LiteralPath (Join-Path $Bin 'stock-analysis.exe.new') -Force
        }
    }
    # 2. watchdog script (the task is disabled, step b)
    $installedWd = Get-Sha (Join-Path $Bin 'stack-watchdog.ps1')
    $newWd = Get-Sha $NewWatchdog
    Assert (($KnownWatchdogShas -contains $installedWd) -or $installedWd -eq $newWd) "C:\stock\bin\stack-watchdog.ps1 is neither an installed release's version (09-29, 10-04) nor this one (sha $installedWd) - merge by hand"
    [void](Copy-Verified $NewWatchdog (Join-Path $Bin 'stack-watchdog.ps1'))
    # 2b. STRATEGY 2's US universe, monthly (owner 2026-10-05): the release's us-universe.cmd, us-universe-refresh.ps1
    #     and us-universe-monthly.cmd beside us-universe.exe (installed in 1), then the task "STOCK US universe
    #     monthly" - registered only once all are in place
    foreach ($w in @($UsUniverseCmd, $UsUniverseRefresh, $UsUniverseMonthlyCmd)) {
        [void](Copy-Verified (Join-Path $SrcTree ('scripts\ops\bin\' + (Split-Path -Leaf $w))) $w)
    }
    Register-UsUniverseTask
    # 2c. Wrappers the tasks call that live beside the binaries (installed by hand on 2026-10-06, now part of the
    #     release): the KR morning chain ("STOCK Ingest D1 KR morning", owner 2026-10-06 - KR main scan right after
    #     KRX publishes, STRATEGY 12), the standalone collector / Toss reader supervisors' launchers and the second
    #     US D1 pass ("STOCK Ingest D1 US final", 20:20 KST - the 07:15 pass is mid after-hours, 2026-10-07) and the
    #     desk's Rust collection ("STOCK Data desk_collect", 2026-10-14).
    #     And the morning chain's step 8 (universe-stage.cmd calls universe-stage.ps1 beside it): the .cmd was
    #     installed by hand without its .ps1, so every run since ended -196608 (PowerShell: -File not found).
    #     And the desk's AI tasks (DESK-1101 P0-5, owner 2026-11-01): the report writer and the AI final selection,
    #     registered at the end of this step.
    foreach ($leaf in @('kr-morning-chain.cmd', 'collector-standalone.cmd', 'broker-view-standalone.cmd', 'register-collector-standalone.ps1', 'us-daily-final.cmd', 'desk-collect.cmd', 'universe-stage.cmd', 'universe-stage.ps1', 'report-worker.cmd', 'ai-select.cmd', 'ai-measure.cmd')) {
        [void](Copy-Verified (Join-Path $SrcTree ('scripts\ops\bin\' + $leaf)) (Join-Path (Join-Path $StockRoot 'bin') $leaf))
    }
    # 3. desk dist
    if ($st.desk_stage) {
        Invoke-Change "install desk dist $($st.desk_stage) -> $DeskDist" { Invoke-Robocopy ([string]$st.desk_stage) $DeskDist }
        if (-not $WhatIfPreference) {
            Assert ((Get-TreeManifest ([string]$st.desk_stage)) -eq (Get-TreeManifest $DeskDist)) 'installed desk dist differs from the staged build'
        }
    }
    Invoke-Change "write $assetManifest" {
        $text = Get-TreeManifest $DeskDist
        Assert ($text -ceq $assetText) "the installed desk dist is not the tree checked before the install ($assetManifest)"
        if (-not (Test-Path -LiteralPath $assetManifest)) { Write-Utf8 $assetManifest $text }
    }
    # 4. stockcore: the release's wheel (step a) into every -WheelVenvs environment whose stockcore.pyd is not the
    #    wheel's, then the ReleaseBundle, which records it
    $wheelPyd = $null
    $wheelSha = $null
    if ($haveWheel) {
        Install-WheelIntoVenvs $wheel
        $wheelPyd = Get-WheelPydSha $wheel
        $wheelSha = Get-Sha $wheel
    }
    $venvPyd = Get-VenvPydSha (Join-Path $StockRoot 'venv-desk')
    Assert ($null -ne $wheelPyd -and $wheelPyd -eq $venvPyd) "venv-desk stockcore.pyd ($venvPyd) is not the wheel's ($wheelPyd)"
    $pyVersion = ((Invoke-Native $VenvPy @('--version')).Text.Trim() -replace '^Python\s+', '')
    Assert ($pyVersion -match '^3\.12\.\d+$') "venv-desk python version '$pyVersion'"
    $bundle = $null
    foreach ($suffix in @('', '-b', '-c', '-d')) {
        $candidate = Join-Path $DeployDir "release-bundle-$short$suffix.json"
        if (-not (Test-Path -LiteralPath $candidate)) { $bundle = $candidate; break }
        $doc = Read-Json $candidate
        if ($doc.rust.stock_runtime_sha256 -eq (Get-Sha (Join-Path $Bin 'stock-runtime.exe')) -and
            $doc.rust.stock_execd_sha256 -eq (Get-Sha (Join-Path $Bin 'stock-execd.exe')) -and
            $doc.rust.stock_surface_sha256 -eq (Get-Sha (Join-Path $Bin 'stock-surface.exe')) -and
            $doc.ui.asset_manifest_sha256 -eq (Get-Sha $assetManifest) -and
            $doc.python.stockcore_wheel_sha256 -eq $wheelSha) {
            Log "reusing $candidate (same artifacts)"; $bundle = $candidate; break
        }
    }
    Assert ($null -ne $bundle) "no free release-bundle-$short*.json name"
    $bundleFwd = $bundle.Replace('\', '/')
    if (-not (Test-Path -LiteralPath $bundle)) {
        Invoke-Change "release_bundle -> $bundle" {
            $r = Invoke-Native (Join-Path $Bin 'release_bundle.exe') @('--repo', $SrcTree.Replace('\', '/'), '--target', 'x86_64-pc-windows-msvc',
                '--out', $bundleFwd, '--artifact-dir', $Bin.Replace('\', '/'), '--python-version', $pyVersion,
                '--stockcore-wheel', $wheel.Replace('\', '/'), '--asset-manifest', $assetManifest.Replace('\', '/'))
            Log "release_bundle: $($r.Text)"
            Assert ($r.ExitCode -eq 0) "release_bundle exit $($r.ExitCode)"
        }
    }
    if (-not $WhatIfPreference) {
        $doc = Read-Json $bundle
        Assert ($doc.source.git_commit -eq $commitFull -and -not $doc.source.dirty) "bundle source $($doc.source.git_commit) dirty=$($doc.source.dirty)"
        Assert ($doc.rust.stock_runtime_sha256 -eq (Get-Sha (Join-Path $Bin 'stock-runtime.exe'))) 'bundle stock-runtime digest differs from the installed binary'
        Assert ($doc.rust.stock_execd_sha256 -eq (Get-Sha (Join-Path $Bin 'stock-execd.exe'))) 'bundle stock-execd digest differs from the installed binary'
        Assert ($doc.rust.stock_surface_sha256 -eq (Get-Sha (Join-Path $Bin 'stock-surface.exe'))) 'bundle stock-surface digest differs from the installed binary'
        Assert ($doc.python.stockcore_wheel_sha256 -eq $wheelSha) 'bundle wheel digest differs'
        Log "bundle $($doc.release_bundle_id) commit $($doc.source.git_commit)"
    }
    # 5. operator file: release_bundle + [supervisor] start_timeout_ms, then deploy init (as 09-28/09-29)
    $before = [System.IO.File]::ReadAllText($OperatorToml, [System.Text.Encoding]::UTF8)
    $rbPattern = "(?m)^release_bundle = '[^']*'"
    $toPattern = '(?m)^start_timeout_ms = [0-9_]+'
    Assert ([regex]::Matches($before, $rbPattern).Count -eq 1) "deploy.toml: expected one release_bundle line"
    Assert ([regex]::Matches($before, $toPattern).Count -eq 1) "deploy.toml: expected one start_timeout_ms line"
    $after = [regex]::Replace($before, $rbPattern, "release_bundle = '$bundleFwd'")
    $after = [regex]::Replace($after, $toPattern, ('start_timeout_ms = {0}' -f $StartTimeoutMs))
    $edits = "release_bundle, start_timeout_ms=$StartTimeoutMs"
    # [supervisor] log_dir (stockctl.toml [log]): the stack's stderr into C:\stock\logs\stack.log, rotated at
    # 64 MiB / each local day, 14 kept - stack.err.log keeps only runner-start.cmd's markers and the final error.
    # Added once; a deploy.toml that already names log_dir is left as it is.
    if (-not [regex]::IsMatch($after, '(?m)^log_dir = ')) {
        $nl = if ($after -match "`r`n") { "`r`n" } else { "`n" }
        $logLines = "log_dir = '$StackLogDir'{0}log_max_bytes = {1}{0}log_keep = {2}" -f $nl, $StackLogMaxBytes, $StackLogKeep
        $after = ([regex]'(?m)^(start_timeout_ms = [0-9_]+[^\r\n]*)').Replace($after, ('$1' + $nl + $logLines), 1)
        $edits += ", log_dir=$StackLogDir"
    }
    if (-not $SkipHistory) {
        # 5a. the S04 grade's D1 history (2-F): calendar file (exported and checked in 0), [calendar],
        #     daily_history_from, KR universe window, analysis_lake. The archive (step e) holds the previous
        #     deploy.toml; -Rollback restores it.
        $after = Get-HistoryOperatorText $after $calendar
        $edits += ", daily_history_from=$HistoryFrom, calendar=$($calendar.Path), universe from=$UniverseFrom, analysis_lake=$AnalysisLake, features_lake=$FeaturesLake"
    }
    # 5b. [markets.US] universe: the US liquidity universe's version valid on the next US session (Resolve-UsUniverse)
    $us = Resolve-UsUniverse
    if ($us) {
        Log "  US universe: $($us.Path) ($($us.How))"
        $after = Set-TomlLine $after '^universe = \{ source = "FILE", path = ''[^'']*'' \}' ("universe = {{ source = `"FILE`", path = '{0}' }}" -f $us.Path) 1 '[markets.US] FILE universe'
        $edits += ", US universe=$($us.Path)"
    }
    # 5c. [deployment] paper_identity_exemption: the owner's of 2026-10-05, for the new binaries' deploy init to
    #     validate (Set-PaperIdentityExemption; the ea03c83f binaries refuse the field, so the live file is not
    #     edited by hand and -Rollback's deploy.toml from the archive has none)
    #     Not while the isolated service identity is declared, or [[live]] without the same-principal release: an
    #     isolated execd needs none (owner decision 7), no exemption covers live keys, and deploy init refuses one beside
    #     the isolation. Under the release (owner 2026-10-25) the exemption stays: the paper keys are the paper execd's.
    $exempted = if ($IsolatedDeclared -or ($LiveDeclared -and -not $LiveSamePrincipal)) { $after } else { Set-PaperIdentityExemption $after }
    if ($exempted -cne $after) { $edits += ', paper_identity_exemption' }
    $after = $exempted
    # 5c'. the owner's live connect (2026-10-25): [deployment] live_same_principal, identities.live_execd_sid and the two
    #     Toss live accounts, OFF until LIVE_ENABLE (Set-LiveDeclaration; -NoLiveConnect: not written).
    if ($LiveConnect) {
        $declared = Set-LiveDeclaration $after
        if ($declared -cne $after) { $edits += ', live_same_principal + [[live]] KR-LIVE-1 US-LIVE-1' }
        $after = $declared
    }
    # 5d. [runner] corporate_action_revision: the trial's ledger label by content (readiness follow-up 4, lead
    #     2026-10-11) - the release's PRICE_POLICY_RULE and a digest of the committed corporate_actions,
    #     break_verdicts and symbol_master generations, computed read-only by the release checkout's
    #     corporate_action_revision.py right before deploy init (the trial's lake pins hold market data only).
    $lakeHit = [regex]::Match($after, "(?m)^lake_root = '([^']*)'")
    Assert $lakeHit.Success 'deploy.toml: no [paths] lake_root line'
    $caScript = Join-Path $SrcTree 'scripts\ops\deploy\corporate_action_revision.py'
    Assert (Test-Path -LiteralPath $caScript) "missing $caScript - the release checkout predates the label script"
    $caOut = Join-Path $Work 'corporate-action-revision.txt'
    $ca = Invoke-Native $VenvPy @('-I', $caScript, '--lake-root', $lakeHit.Groups[1].Value, '--repo', $SrcTree) $caOut
    Assert ($ca.ExitCode -eq 0) "corporate_action_revision.py exit $($ca.ExitCode); output in $caOut"
    $caLabel = @($ca.Lines | Where-Object { $_ -match '^price-policy\.[^|]+\|ledger-sha256:[0-9a-f]{16}$' }) | Select-Object -Last 1
    Assert ($null -ne $caLabel) "corporate_action_revision.py printed no label; output in $caOut"
    $after = Set-TomlLine $after '^corporate_action_revision = "[^"]*"[^\r\n]*' ('corporate_action_revision = "{0}"   # by content: scripts/ops/deploy/corporate_action_revision.py (lead 2026-10-11)' -f $caLabel) 1 '[runner] corporate_action_revision'
    $edits += ", corporate_action_revision=$caLabel"
    if ($after -ne $before) {
        $changed = @(Compare-Object @($before -split "`r?`n") @($after -split "`r?`n") | ForEach-Object { '{0} {1}' -f $_.SideIndicator, $_.InputObject })
        foreach ($c in $changed) { Log "  deploy.toml $c" }
        Invoke-Change "edit $OperatorToml ($edits)" {
            Write-Utf8 $OperatorToml $after
            Assert ([System.IO.File]::ReadAllText($OperatorToml, [System.Text.Encoding]::UTF8) -ceq $after) 'deploy.toml read back is not the text written'
        }
    }
    $started = Get-Date
    Invoke-Change "stockctl deploy init $OperatorToml" {
        $r = Invoke-Native $Ctl @('deploy', 'init', $OperatorToml.Replace('\', '/')) (Join-Path $Work 'deploy-init.txt')
        foreach ($l in $r.Lines) { if ($l -match 'WARNING|refus|rehearsal|instruments|shadow config sha256|D1 bars') { Log "  $l" } }
        Assert ($r.ExitCode -eq 0) "deploy init exit $($r.ExitCode); output in $(Join-Path $Work 'deploy-init.txt')"
        Assert ($r.Text -match 'rehearsal: Runner::boot passed') 'deploy init did not pass its rehearsal'
        if (-not $SkipHistory) { Write-HistoryWarnings $r.Lines }
    }
    Log ("deploy init {0:n0} s" -f ((Get-Date) - $started).TotalSeconds)
    if (-not $WhatIfPreference) {
        $hd = Read-Json (Join-Path $DeployDir 'host_deployment.json')
        Assert (([string]$hd.release_bundle).Replace('\', '/') -eq $bundleFwd) "host_deployment.json names $($hd.release_bundle)"
        # deploy.rs writes the exemption there only once the new binaries' deploy init has read and validated it
        $exemption = $hd.credentials.paper_identity_exemption
        $exemptionText = if ($exemption) { "$($exemption.approved_by), $($exemption.decided_on)" } else { 'absent' }
        if ($IsolatedDeclared -or ($LiveDeclared -and -not $LiveSamePrincipal)) {
            # [[live]] / the isolation: the isolated identity covers every key; no exemption beside it.
            Assert (-not $exemption) "host_deployment.json credentials.paper_identity_exemption is $exemptionText beside the isolated service identity"
            Assert ([bool]$hd.credentials.isolated_service_identity) 'host_deployment.json does not state the isolated service identity deploy.toml declares'
        } else {
            Assert ($exemption -and [string]$exemption.approved_by -ceq $PaperExemptionBy -and [string]$exemption.decided_on -ceq $PaperExemptionOn) "host_deployment.json credentials.paper_identity_exemption is $exemptionText, not $PaperExemptionBy, $PaperExemptionOn"
        }
        Log "host_deployment.json paper_identity_exemption ($exemptionText)"
        if ($LiveSamePrincipal) {
            # The owner's same-principal release (2026-10-25): recorded in the manifest, one principal pinned, the live
            # execd spawned by stockctl ([live_execd] names no task), no task definition written.
            $release = $hd.credentials.live_same_principal
            $releaseText = if ($release) { "$($release.approved_by), $($release.decided_on)" } else { 'absent' }
            Assert ($release -and [string]$release.approved_by -ceq $LiveReleaseBy -and [string]$release.decided_on -ceq $LiveReleaseOn) "host_deployment.json credentials.live_same_principal is $releaseText, not $LiveReleaseBy, $LiveReleaseOn"
            Assert ($null -ne $hd.live_identity -and [string]$hd.live_identity.live_execd_sid -eq $RuntimeSid -and [string]$hd.live_identity.runtime_sid -eq $RuntimeSid) "host_deployment.json pins no live_identity of the runtime's own SID $RuntimeSid on both sides"
            $liveTable = [regex]::Match([System.IO.File]::ReadAllText($CtlCfg), '(?ms)^\[live_execd\][ \t]*\r?$(?<b>.*?)(?=^\[|\z)')
            Assert ($liveTable.Success -and $liveTable.Groups['b'].Value -notmatch '(?m)^(task|sid)\s*=') 'stockctl.toml [live_execd] names a task or a principal though deploy.toml records the same-principal release (stockctl spawns it)'
            Log "host_deployment.json live_same_principal ($releaseText): the live execd runs as $RuntimeSid, spawned by stockctl"
        }
        $toml = [System.IO.File]::ReadAllText($CtlCfg)
        Assert ($toml -match ("(?m)^start_timeout_ms = {0}\s*$" -f $StartTimeoutMs)) "stockctl.toml start_timeout_ms is not $StartTimeoutMs"
        Assert ($toml -match '(?m)^\[log\]\s*$') 'stockctl.toml has no [log] table (deploy.toml [supervisor] log_dir)'
        if ($LiveDeclared) { Assert ($toml -match '(?m)^\[live_execd\]\s*$') 'stockctl.toml has no [live_execd] table though deploy.toml declares [[live]]' }
        # Owner decision 7: the isolated paper execd is adopted ([execd_task]) and pinned (paper_identity); without the
        # isolation stockctl spawns it as before - no [execd_task], no pin.
        if ($IsolatedDeclared) {
            Assert ($toml -match '(?m)^\[execd_task\]\s*$') 'stockctl.toml has no [execd_task] table though deploy.toml declares isolated_service_identity = true'
            Assert ($null -ne $hd.paper_identity -and [string]$hd.paper_identity.runtime_sid -eq $RuntimeSid -and [string]$hd.paper_identity.execd_sid -like 'S-1-5-21-*') "host_deployment.json pins no paper_identity of this run's -RuntimeSid $RuntimeSid and an account SID"
            Assert (Test-Path -LiteralPath $PaperTaskXml) "$PaperTaskXml is missing though deploy.toml declares isolated_service_identity = true"
            Log "isolated paper execd: [execd_task], pinned $($hd.paper_identity.execd_sid); its task is checked in step p"
        } else {
            Assert ($toml -notmatch '(?m)^\[execd_task\]\s*$') 'stockctl.toml adopts execd ([execd_task]) though deploy.toml declares no isolation'
        }
        $shadowSha = Get-Sha (Join-Path $DeployDir 'shadow_config.json')
        Assert ($toml -match $shadowSha) 'stockctl.toml does not pin the shadow_config.json on disk'
        Assert ((Get-Sha $DeskExe) -eq (Get-Sha (Join-Path $Bin 'stock-surface.exe'))) 'desk copy is not the installed stock-surface build'
        $rows = Get-HealthRows
        Assert ($rows -match 'stockctl\.json') "the new stockctl cannot read its config: $rows"
        Log "shadow_config sha256 $shadowSha"
    }
    # The ops buttons run pinned copies in the admin-only C:\stock\bin\ops (register-ops-tasks.ps1); refresh them from
    # this release, elevated as this run is (owner 2026-10-21: the lead installs without an admin prompt). Without it
    # the shadow stop button kept the paper-holding check that missed a reconciled-only position.
    $opsRegister = Join-Path $Repo 'scripts\ops\opsbuttons\register-ops-tasks.ps1'
    if ((Test-Path -LiteralPath 'C:\stock\bin\ops') -and (Test-Path -LiteralPath $opsRegister)) {
        Invoke-Change "refresh the ops buttons' pinned copies ($opsRegister -CopyOnly)" {
            $out = & $opsRegister -CopyOnly 2>&1 | Out-String
            Log ("ops copies: " + $out.Trim())
        }
    }
    Set-DeployState 'bundle' $bundleFwd
}

function Step-G-Warm {
    # -FreshState: step d deleted the databases and step o's first boot makes them - nothing to warm.
    $absent = @($StateDbs.Keys | Where-Object { -not (Test-Path -LiteralPath (Get-StateDbPath $_) -PathType Leaf) })
    if ($absent.Count -gt 0 -and ($FreshState -or (Test-Path -LiteralPath $FreshReceipt))) {
        Log "warm skipped: $($absent -join ', ') absent - step d deleted the Shadow state ($FreshReceipt); the first boot (step o) makes them at the release's generation"
        return
    }
    $started = Get-Date
    $dbArgs = @($StateDbPy, 'warm')
    foreach ($name in $StateDbs.Keys) { $dbArgs += @('--db', (Get-StateDbPath $name)) }
    $r = Invoke-Native $VenvPy $dbArgs
    Assert ($r.ExitCode -eq 0) "warm failed: $($r.Text)"
    foreach ($w in ($r.Text | ConvertFrom-Json).warmed) { Log ("  warmed {0} {1:n0} MB in {2} s" -f $w.path, ($w.bytes / 1MB), $w.seconds) }
    Log ("warm {0:n0} s" -f ((Get-Date) - $started).TotalSeconds)
    # The tables the release's first start rewrites, each in one transaction (execution 7 -> 8: orders and
    # execution_would_submits; runtime 15 -> 16: runtime_heartbeat): their rows bound step h's migration, which
    # deploy init's rehearsal (a scratch directory) never timed. Reported, not fatal.
    $countArgs = @($StateDbPy, 'count',
                   '--db', ((Get-StateDbPath 'execution.sqlite') + '=orders,execution_would_submits'),
                   '--db', ((Join-Path $State 'runtime.sqlite') + '=runtime_heartbeat'))
    $c = Invoke-Native $VenvPy $countArgs
    Log ("  rows the first start rewrites: {0}" -f $(if ($c.ExitCode -eq 0) { ($c.Text -replace '\s+', ' ').Trim() } else { "unavailable ($($c.Text))" }))
}

# ---------------------------------------------------------------- strategy packages (step o)
# One `stockctl packages <verb>` of the installed stockctl, parsed (package-set.ps1 Invoke-PackagesCli).
function Invoke-PackagesJson([string[]]$PackageArgs) {
    return (Invoke-PackagesCli $Ctl $PackageArgs)
}

# deploy init over the edited deploy.toml: the rehearsal registers and activates the listed packages in a scratch
# directory and boots the runner over the real lake (deploy.rs step 6), so a package that does not compile or boot is
# refused here, before the live registry is touched. Its "Runner::boot passed with <strategy@version, ...> active" line
# must name every -Expect package and no strategy of -Absent.
function Invoke-DeployInit([string]$OutName, [string[]]$Expect, [string[]]$Absent = @()) {
    $out = Join-Path $Work $OutName
    $started = Get-Date
    Invoke-Change ("stockctl deploy init {0} (rehearses {1})" -f $OperatorToml, ($Expect -join ', ')) {
        $r = Invoke-Native $Ctl @('deploy', 'init', $OperatorToml.Replace('\', '/')) $out
        foreach ($l in $r.Lines) { if ($l -match 'WARNING|refus|rehearsal|shadow config sha256') { Log "  $l" } }
        Assert ($r.ExitCode -eq 0) "deploy init exit $($r.ExitCode); output in $out"
        $passed = [regex]::Match($r.Text, 'rehearsal: Runner::boot passed with (?<set>[^\r\n]*?) active;')
        Assert $passed.Success 'deploy init did not pass its rehearsal'
        $rehearsed = @($passed.Groups['set'].Value -split ',' | ForEach-Object { $_.Trim() } | Where-Object { $_ })
        foreach ($e in @($Expect)) { Assert ($rehearsed -ccontains $e) "deploy init's rehearsal names no $e (it rehearsed $($rehearsed -join ', '))" }
        foreach ($a in @($Absent | Where-Object { $_ })) {
            Assert (@($rehearsed | Where-Object { $_.StartsWith("$a@") }).Count -eq 0) "deploy init still rehearses $a"
        }
    }
    Log ("deploy init {0:n0} s" -f ((Get-Date) - $started).TotalSeconds)
    if (-not $WhatIfPreference) {
        $toml = [System.IO.File]::ReadAllText($CtlCfg)
        Assert ($toml -match ("(?m)^start_timeout_ms = {0}\s*$" -f $StartTimeoutMs)) "stockctl.toml start_timeout_ms is not $StartTimeoutMs"
        Assert ($toml -match (Get-Sha (Join-Path $DeployDir 'shadow_config.json'))) 'stockctl.toml does not pin the shadow_config.json on disk'
    }
}

# The first-boot platform's stop (SB-27, 2026-10-12 Shadow start): one audited STOP, then stockctl is left to come
# down by itself. Once execution.sqlite holds any state (orders, fills or execution_reconcile rows - 7,039 resolved
# ones on 10-12), execd leaves RECONCILE_PENDING_BROKER only on credential, broker-read and reconcile statements
# (service.rs shutdown_hold_for), and a first boot has nothing that states them (no venue, no --shadow-config). So
# stockctl turns FAILED stop_timeout_ms after the STOP, and its own exit path (supervisor.rs shutdown) sends STOP
# again, waits stop_timeout_ms more and terminates execd: at most twice stop_timeout_ms (10-12: 16:27:13 STOP,
# 16:29:14 FAILED, 16:31:14 execd terminated). A stop re-sent after the runtime left only fails ("human runtime pipe
# unavailable"), which is why this does not use Stop-Stack's resend loop. The next start reports execd's
# dirty_restart (its lease was not released) - not a refusal: a lease is refused only while its heartbeat lives.
function Stop-FirstBoot([string]$Config) {
    $alive = @(Get-RunnerProcesses)
    if ($alive.Count -eq 0) { Log 'first boot: no runner process'; return $true }
    Log ("first-boot processes: " + (($alive | ForEach-Object { "$($_.Name)#$($_.Pid)" }) -join ', '))
    $stopMs = 120000
    $hit = [regex]::Match([System.IO.File]::ReadAllText($Config.Replace('/', '\')), '(?m)^stop_timeout_ms\s*=\s*(\d+)')
    if ($hit.Success) { $stopMs = [int64]$hit.Groups[1].Value }
    $budget = 2 * $stopMs / 1000 + 60
    $issued = Get-Date
    Invoke-Change "stockctl stop (audited human pipe), once; then up to $budget s for stockctl to come down by itself" {
        $r = Invoke-Native $Ctl @('stop', 'C:/stock/state', '--namespace', $Namespace, '--runtime-sid', $RuntimeSid,
                                  '--account', $Account, '--config', $Config)
        Log ("stockctl stop exit={0} after {1:N0} s: {2}" -f $r.ExitCode, ((Get-Date) - $issued).TotalSeconds, $r.Text)
    }
    if ($WhatIfPreference) { return $true }
    $execdDoc = Join-Path $State 'health\stock-execd.json'
    $seen = @{}
    while (((Get-Date) - $issued).TotalSeconds -lt $budget) {
        if (@(Get-RunnerProcesses).Count -eq 0) { break }
        $h = Get-Health $Config
        $sup = if ($h) { $h.documents.stockctl } else { $null }
        $hold = $null
        try { $hold = (Read-Json $execdDoc).snapshot.shutdown_hold } catch { }
        foreach ($line in @(
                $(if ($sup -and $sup.phase) { "stockctl phase $($sup.phase)" }),
                $(if ($sup -and $sup.fault) { "stockctl fault: $($sup.fault)" }),
                $(if ($hold) { "execd shutdown hold: $hold" }))) {
            if ($line -and -not $seen.ContainsKey($line)) {
                $seen[$line] = $true
                Log ("  +{0:N0} s first-boot stop: {1}" -f ((Get-Date) - $issued).TotalSeconds, $line)
            }
        }
        Start-Sleep -Seconds 2
    }
    $left = @(Get-RunnerProcesses)
    if ($left.Count -gt 0) {
        Log ("first boot still alive {0} s after the stop: {1}" -f $budget, (($left | ForEach-Object { "$($_.Name)#$($_.Pid)" }) -join ', '))
        return $false
    }
    $took = ((Get-Date) - $issued).TotalSeconds
    if ($took -gt $stopMs / 1000) {
        Log ("first boot down after {0:N0} s: stockctl's own exit path ended it after the hold above (execd terminated) - the next start reports execd dirty_restart=true" -f $took)
    } else {
        Log ("first boot down after {0:N0} s (audited stop)" -f $took)
    }
    return $true
}

# The first-boot platform (stockctl.first-boot.toml: runtime and execd without the Shadow runner, its venue or the
# collector - deploy.rs `stockctl_files`) opens both databases, so each migrates to this release's generation as at a
# runner start (HOST_OPEN_STAGE host_migrate, the runtime's own repairs), and nothing discovers, decides or trades.
# Then the audited stop. `stockctl packages` reads and writes only a file at this build's generation and never
# migrates one (packages.rs `inspect`, "Never migrated"), which is why this comes first.
function Invoke-FirstBoot {
    $want = Get-ReleaseGenerations
    Assert (Test-Path -LiteralPath $FirstBootCfg) "missing $FirstBootCfg (deploy init writes it, step f)"
    Assert-ExecdStateMoved
    # This stockctl runs as this script does: its runtime's cutover inventory sees what this check sees.
    Assert-NoLegacyInterpreters 'first boot (step o)'
    $cfg = $FirstBootCfg.Replace('\', '/')
    $t0ns = [int64]([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()) * 1000000
    $started = Get-Date
    Invoke-Change "stockctl start C:/stock/state --config $cfg (first boot: no runner, venue or collector)" {
        $script:FirstBoot = Start-Process -FilePath $Ctl -ArgumentList @('start', 'C:/stock/state', '--config', $cfg) -WindowStyle Hidden -PassThru `
            -RedirectStandardOutput (Join-Path $Work 'first-boot.out.log') -RedirectStandardError (Join-Path $Work 'first-boot.err.log')
        Log "  first-boot supervisor pid $($script:FirstBoot.Id)"
    }
    if ($WhatIfPreference) { return }
    $deadline = $started.AddMilliseconds($StartTimeoutMs + 180000)
    $ready = $false
    $phase = ''
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Seconds 5
        $h = Get-Health $cfg
        $sup = if ($h) { $h.documents.stockctl } else { $null }
        if ($sup -and [int64]$sup.started_at_ns -ge ($t0ns - 5000000000)) {
            if ([string]$sup.phase -ne $phase) {
                $phase = [string]$sup.phase
                Log ("  +{0:n0} s first boot: phase {1}" -f ((Get-Date) - $started).TotalSeconds, $phase)
            }
            if (@('FAILED', 'STOPPED', 'STOPPING') -contains $phase) { Fail "first boot: stockctl phase ${phase}: $($sup.fault)" }
            if ($phase -eq 'SERVING') { $ready = $true; break }
        } elseif ($script:FirstBoot -and $script:FirstBoot.HasExited) {
            Fail "first boot: stockctl exited with $($script:FirstBoot.ExitCode) (see $(Join-Path $Work 'first-boot.err.log'))"
        }
    }
    $gen = Get-Generations
    Log ("  generations after the first boot: runtime {0}, execution {1}" -f $gen['runtime.sqlite'], $gen['execution.sqlite'])
    $stopped = Stop-FirstBoot $cfg
    Assert $stopped 'the first-boot platform did not stop within twice its stop timeout - stop it by hand, then run o again'
    Assert $ready ("the first-boot platform was not SERVING within {0:n0} s (last phase '{1}')" -f (($StartTimeoutMs + 180000) / 1000), $phase)
    foreach ($name in $StateDbs.Keys) {
        Assert ($gen[$name] -eq $want[$name]) "$name is at generation $($gen[$name]) after the first boot, the release's is $($want[$name])"
    }
}

# Step o: the Shadow trial's corporate-action label recomputed over the lake as it is now - the same computation as
# step f 5d (the release checkout's corporate_action_revision.py, read-only: PRICE_POLICY_RULE and a digest of the
# committed corporate_actions, break_verdicts and symbol_master generations), right before the deploy init the Shadow
# runner starts under. Step f wrote it before the install's deploy init; what is committed between the two - the
# install day's IDENTITY_CHANGE verdicts (2026-10-12), which need the installed release - is what this runner reads.
# Step f is left as it is (it runs the install).
function Set-ShadowLedgerLabel([string]$Text) {
    $lakeHit = [regex]::Match($Text, "(?m)^lake_root = '([^']*)'")
    Assert $lakeHit.Success 'deploy.toml: no [paths] lake_root line'
    $caScript = Join-Path $SrcTree 'scripts\ops\deploy\corporate_action_revision.py'
    Assert (Test-Path -LiteralPath $caScript) "missing $caScript - the release checkout predates the label script"
    if (-not $lakeHit.Success -or -not (Test-Path -LiteralPath $caScript)) { return $Text }
    $caOut = if ($WhatIfPreference) { '' } else { Join-Path $Work 'corporate-action-revision-o.txt' }
    $ca = Invoke-Native $VenvPy @('-I', $caScript, '--lake-root', $lakeHit.Groups[1].Value, '--repo', $SrcTree) $caOut
    Assert ($ca.ExitCode -eq 0) "corporate_action_revision.py exit $($ca.ExitCode): $($ca.Text)"
    $label = @($ca.Lines | Where-Object { $_ -match '^price-policy\.[^|]+\|ledger-sha256:[0-9a-f]{16}$' }) | Select-Object -Last 1
    Assert ($null -ne $label) "corporate_action_revision.py printed no label: $($ca.Text)"
    if ($null -eq $label) { return $Text }
    $old = [regex]::Match($Text, '(?m)^corporate_action_revision = "(?<v>[^"]*)"')
    Log ("  [runner] corporate_action_revision {0}" -f $(if ($old.Success -and $old.Groups['v'].Value -ceq $label) { "$label (unchanged)" } else { "$($old.Groups['v'].Value) -> $label" }))
    return (Set-TomlLine $Text '^corporate_action_revision = "[^"]*"[^\r\n]*' ('corporate_action_revision = "{0}"   # by content: scripts/ops/deploy/corporate_action_revision.py (lead 2026-10-11)' -f $label) 1 '[runner] corporate_action_revision')
}

# Step o [Shadow]: the package set ACTIVE and -RetireStrategies RETIRED in one registry revision before the runner
# starts (package-set.ps1; packages.rs module doc, "Handing a strategy to a new version"). The registry deploys one
# package per strategy, refuses to re-version one that still owns open candidates or lots and to retire one that owns a
# lot: open candidates and no lot are closed SUPERSEDED by the new version (`stockctl packages supersede`), an open lot
# stops this with the drain order (the old version NO_NEW, the runtime run until nothing is open - a runtime start the
# owner approves - then step o again). Every other member keeps its version and state.
# Re-audit 1a: the rights that write an object or let it be replaced (write data / add file, append / add subdirectory,
# delete child, DELETE, WRITE_DAC, WRITE_OWNER, generic all, generic write) - the live execd's own mask
# (live_config::acl, LIVE_INPUT_WRITABLE).
$AclWriteMask = [long](0x2 -bor 0x4 -bor 0x40 -bor 0x10000 -bor 0x40000 -bor 0x80000 -bor 0x10000000 -bor 0x40000000)
# Broad principals that may never write under C:\stock: Everyone, Authenticated Users, Users, Interactive.
$AclBroadSids = @('S-1-1-0', 'S-1-5-11', 'S-1-5-32-545', 'S-1-5-4')
# The writers the live execd admits for its inputs (LIVE_INPUT_TRUSTED_SIDS) beside the runtime's principal.
$AclTrustedSids = @('S-1-5-18', 'S-1-5-32-544', 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464')
# Item B (lead 6e 2026-10-14): the rights that read a file's data - read data / list, generic read, generic all.
$AclReadMask = [long](0x1 -bor 0x80000000 -bor 0x10000000)
# Item B: the well-known groups a non-administrator local account started by a task (a batch logon) carries - the broad
# ones, BATCH, Local account, LOCAL, This Organization: an entry for one of them on a secret lets the live account in.
$AclLiveGroupSids = $AclBroadSids + @('S-1-5-3', 'S-1-5-113', 'S-1-2-0', 'S-1-5-15')
# Item B: the file names a token, a credential or a broker token cache is found by under C:\stock - by name only,
# nothing is opened: the KIS and Toss token caches' files, env files, salts.
$SecretNamePatterns = @('kis_token*', 'toss_token*', '*.env', '*.salt')

# The allow entries of $Path that write it (Get-AclWriteGrants: explicit only, or every one with -All), by SID - with
# the entry's inheritance as icacls spells it, whether it also reads, and whether $Path inherits nothing (item C).
function Get-AclWriteGrants([string]$Path, [bool]$IsDirectory, [switch]$All) {
    $section = [System.Security.AccessControl.AccessControlSections]::Access
    $acl = if ($IsDirectory) { [System.IO.Directory]::GetAccessControl($Path, $section) } else { [System.IO.File]::GetAccessControl($Path, $section) }
    foreach ($rule in $acl.GetAccessRules($true, [bool]$All, [System.Security.Principal.SecurityIdentifier])) {
        if ($rule.AccessControlType -ne [System.Security.AccessControl.AccessControlType]::Allow) { continue }
        $rights = [long]([int]$rule.FileSystemRights)
        if (($rights -band $AclWriteMask) -eq 0) { continue }
        $flags = ''
        if (($rule.InheritanceFlags -band [System.Security.AccessControl.InheritanceFlags]::ObjectInherit) -ne 0) { $flags += '(OI)' }
        if (($rule.InheritanceFlags -band [System.Security.AccessControl.InheritanceFlags]::ContainerInherit) -ne 0) { $flags += '(CI)' }
        if (($rule.PropagationFlags -band [System.Security.AccessControl.PropagationFlags]::InheritOnly) -ne 0) { $flags += '(IO)' }
        if (($rule.PropagationFlags -band [System.Security.AccessControl.PropagationFlags]::NoPropagateInherit) -ne 0) { $flags += '(NP)' }
        [pscustomobject]@{ Path = $Path; Sid = $rule.IdentityReference.Value; Rights = [string]$rule.FileSystemRights
                           Inherited = $rule.IsInherited; IsDirectory = $IsDirectory; Flags = $flags
                           Reads = (($rights -band $AclReadMask) -ne 0); Protected = $acl.AreAccessRulesProtected }
    }
}

# Item C (lead 6e 2026-10-14): every explicit write entry for Everyone, Authenticated Users, Users or Interactive under
# C:\stock ($Scan, Get-TreeWriteGrants - old ones deep in venv-dev, venv-desk and tmp failed every read-back) is
# removed, each logged. icacls /remove:g takes the principal's whole explicit grant on that object, so where the object
# inherits nothing its read+execute is put back with the entry's own inheritance (the read was never the fault; where it
# inherits, the root's Users read+execute reaches it). What cannot be removed is logged and left to the read-back,
# which fails on it. -WhatIf logs every removal and changes nothing.
function Repair-BroadWriteGrants($Scan) {
    $done = @{}
    $removed = 0
    foreach ($g in @($Scan.Grants | Where-Object { $AclBroadSids -contains $_.Sid })) {
        $key = "$($g.Path)|$($g.Sid)"
        if ($done.ContainsKey($key)) { continue }
        $done[$key] = $true
        $readBack = if ($g.Protected -and $g.Reads) { "; its read+execute put back ($($g.Flags)RX, the object inherits nothing)" } else { '' }
        Log "  $($g.Path): removing $($g.Sid)'s explicit write entry ($($g.Flags)$($g.Rights))$readBack"
        Invoke-Change "icacls $($g.Path) /remove:g *$($g.Sid)$readBack" {
            $r = Invoke-Native 'icacls.exe' @($g.Path, '/remove:g', "*$($g.Sid)")
            if ($r.ExitCode -ne 0) { Log "  WARNING: $($g.Path): $($g.Sid)'s entry was not removed (icacls exit $($r.ExitCode): $($r.Text.Trim())) - the read-back fails on it"; return }
            $script:BroadRemoved++
            if ($readBack) {
                $back = Invoke-Native 'icacls.exe' @($g.Path, '/grant', "*$($g.Sid):$($g.Flags)RX")
                if ($back.ExitCode -ne 0) { Log "  WARNING: $($g.Path): $($g.Sid)'s read+execute was not put back (icacls exit $($back.ExitCode): $($back.Text.Trim()))" }
            }
        }
        $removed++
    }
    Log ("broad write entries under {0}: {1} found, {2} removed" -f $StockRoot, $removed, $(if ($WhatIfPreference) { '0 (WhatIf)' } else { $script:BroadRemoved }))
}
$script:BroadRemoved = 0

# Every explicit write grant under $Root (the root's own included; an inherited grant is checked where it is explicit),
# the entries whose security did not read, and the files whose name says they hold a secret ($SecretNamePatterns,
# item B). Reparse points are judged, not entered.
function Get-TreeWriteGrants([string]$Root) {
    $grants = New-Object System.Collections.ArrayList
    $failed = New-Object System.Collections.ArrayList
    $secrets = New-Object System.Collections.ArrayList
    foreach ($g in @(Get-AclWriteGrants $Root $true)) { [void]$grants.Add($g) }
    $stack = New-Object System.Collections.Stack
    $stack.Push($Root)
    while ($stack.Count -gt 0) {
        $dir = [string]$stack.Pop()
        try { $entries = [System.IO.Directory]::GetFileSystemEntries($dir) } catch { [void]$failed.Add("${dir}: $($_.Exception.Message)"); continue }
        foreach ($entry in $entries) {
            try {
                $attributes = [System.IO.File]::GetAttributes($entry)
                $isDir = ($attributes -band [System.IO.FileAttributes]::Directory) -ne 0
                foreach ($g in @(Get-AclWriteGrants $entry $isDir)) { [void]$grants.Add($g) }
                if ($isDir -and ($attributes -band [System.IO.FileAttributes]::ReparsePoint) -eq 0) { $stack.Push($entry) }
                if (-not $isDir) {
                    $leaf = [System.IO.Path]::GetFileName($entry)
                    if (@($SecretNamePatterns | Where-Object { $leaf -like $_ }).Count -gt 0) { [void]$secrets.Add($entry) }
                }
            } catch { [void]$failed.Add("${entry}: $($_.Exception.Message)") }
        }
    }
    return [pscustomobject]@{ Grants = $grants.ToArray(); Failed = $failed.ToArray(); Secrets = $secrets.ToArray() }
}

function Test-PathUnder([string]$Path, [string[]]$Roots) {
    $full = [System.IO.Path]::GetFullPath($Path).TrimEnd('\')
    foreach ($root in $Roots) {
        $r = [System.IO.Path]::GetFullPath($root).TrimEnd('\')
        if ($full.Equals($r, [StringComparison]::OrdinalIgnoreCase) -or $full.StartsWith("$r\", [StringComparison]::OrdinalIgnoreCase)) { return $true }
    }
    return $false
}

function Invoke-Icacls([string]$Path, [string[]]$Arguments) {
    Invoke-Change "icacls $Path $($Arguments -join ' ')" {
        $r = Invoke-Native 'icacls.exe' (@($Path) + $Arguments)
        Assert ($r.ExitCode -eq 0) "icacls $Path exit $($r.ExitCode): $($r.Text.Trim())"
    }
}

# Invoke-Icacls that never stops the run (M4): a failure is a WARNING and $false - for the same-principal env files,
# whose venue then opens DISABLED LIVE_ENV_EXPOSED while Shadow and paper run on. $true under -WhatIf.
function Invoke-IcaclsSoft([string]$Path, [string[]]$Arguments) {
    $script:IcaclsSoftOk = $true
    Invoke-Change "icacls $Path $($Arguments -join ' ')" {
        $r = Invoke-Native 'icacls.exe' (@($Path) + $Arguments)
        if ($r.ExitCode -ne 0) {
            $script:IcaclsSoftOk = $false
            Log "  WARNING: icacls $Path $($Arguments -join ' ') exit $($r.ExitCode): $($r.Text.Trim())"
        }
    }
    return [bool]$script:IcaclsSoftOk
}

# M4 (F25 LIVE-5, 2026-10-25): step p is this host's first ACL pass - inheritance off C:\stock, broad write entries
# removed, secret folders and the [[live]] env files narrowed - and nothing could put the ACLs back. Every ACL p may
# change is saved first (icacls /save, links not followed) into $AclBackupDir (state stays writable): the whole C:\stock
# tree, and outside it each env file, salt file and token cache directory deploy.toml and shadow_config.json name and
# each lake root p may grant on (the root's own entry: restoring it propagates to what inherits below it). Names only;
# no file is opened. Get-AclBackupTargets lists them: Path, Tree (/t), Why.
function Get-AclBackupTargets {
    $byPath = [ordered]@{}
    $add = {
        param([string]$Path, [bool]$Tree, [string]$Why)
        if (-not $Path) { return }
        $full = [System.IO.Path]::GetFullPath($Path.Replace('/', '\')).TrimEnd('\')
        # The tree save (the first entry) covers everything under C:\stock.
        if ($byPath.Count -gt 0 -and (Test-PathUnder $full @($StockRoot))) { return }
        $key = $full.ToLowerInvariant()
        if (-not $byPath.Contains($key)) { $byPath[$key] = [pscustomobject]@{ Path = $full; Tree = $Tree; Why = $Why } }
    }
    & $add $StockRoot $true 'the install root'
    if (Test-Path -LiteralPath $OperatorToml) {
        $text = [System.IO.File]::ReadAllText($OperatorToml)
        foreach ($m in [regex]::Matches($text, '(?m)^[ \t]*(?<k>env_file|salt_file|collector_env_file|token_cache_dir)[ \t]*=[ \t]*[''"](?<v>[^''"]+)[''"]')) {
            & $add $m.Groups['v'].Value ($m.Groups['k'].Value -eq 'token_cache_dir') "deploy.toml $($m.Groups['k'].Value)"
        }
    }
    $shadowPath = Join-Path $DeployDir 'shadow_config.json'
    if (Test-Path -LiteralPath $shadowPath) {
        $shadow = Read-Json $shadowPath
        foreach ($section in @('live', 'paper')) {
            foreach ($item in @($shadow.$section | Where-Object { $_ })) {
                & $add ([string]$item.env_file) $false "[[$section]] env_file"
                & $add ([string]$item.token_cache_dir) $true "[[$section]] token cache"
                & $add ([string]$item.contest_lake_root) $false "[[$section]] contest lake root"
            }
        }
        & $add ([string]$shadow.lake_root) $false 'shadow_config.json lake_root'
    }
    return @($byPath.Values)
}

# Saves each target not saved under this stamp yet into $AclBackupDir and records it in acl_backup.json
# (stockbot.acl_backup.v1): path, tree, why, file, restore_dir - icacls /save records names relative to the parent of
# what it saved, so /restore is given that parent - the step and the instant. A target saved once is never saved again
# under its stamp: the backup is the ACL before this install's first pass. An absent target is logged and skipped. A
# save that writes nothing stops the step (icacls exits 0 for a path it could not read); a non-zero exit with entries
# written is a WARNING (the entries it could not read are not in the backup). -WhatIf: each command is printed only.
function Save-AclBackup([string]$InStep) {
    $manifestPath = Join-Path $AclBackupDir 'acl_backup.json'
    $entries = New-Object System.Collections.ArrayList
    if (Test-Path -LiteralPath $manifestPath) {
        $doc = Read-Json $manifestPath
        Assert ([string]$doc.schema -eq 'stockbot.acl_backup.v1') "$manifestPath is not stockbot.acl_backup.v1"
        foreach ($e in @($doc.entries | Where-Object { $_ })) { [void]$entries.Add($e) }
    }
    $saved = @{}
    foreach ($e in $entries) { $saved[([string]$e.path).ToLowerInvariant()] = $true }
    $script:AclSavedNow = 0
    foreach ($t in @(Get-AclBackupTargets)) {
        if ($saved.ContainsKey($t.Path.ToLowerInvariant())) { continue }
        if (-not (Test-Path -LiteralPath $t.Path)) { Log "  ACL backup: $($t.Path) ($($t.Why)) does not exist - nothing to save"; continue }
        if (-not (Test-Path -LiteralPath $AclBackupDir)) {
            Invoke-Change "create $AclBackupDir" { New-Item -ItemType Directory -Force -Path $AclBackupDir | Out-Null }
        }
        $kind = if ($t.Tree) { 'tree' } elseif ([System.IO.Directory]::Exists($t.Path)) { 'dir' } else { 'file' }
        $file = Join-Path $AclBackupDir ('{0:d3}-{1}.acl' -f ($entries.Count + $script:AclSavedNow + 1), $kind)
        $restoreDir = [System.IO.Path]::GetDirectoryName($t.Path)
        $icaclsArgs = @($t.Path, '/save', $file) + @(if ($t.Tree) { '/t' }) + @('/c', '/l')
        Invoke-Change "icacls $($icaclsArgs -join ' ') (ACL backup of $($t.Why); restore: icacls $restoreDir /restore $file /c /l)" {
            $r = Invoke-Native 'icacls.exe' $icaclsArgs
            $size = if (Test-Path -LiteralPath $file) { (Get-Item -LiteralPath $file).Length } else { 0 }
            Assert ($size -gt 0) "the ACL backup of $($t.Path) wrote nothing (icacls exit $($r.ExitCode)) - step $InStep changes no ACL without it"
            if ($r.ExitCode -ne 0) {
                Log "  WARNING: ACL backup of $($t.Path): icacls exit $($r.ExitCode) - entries it could not read are not in $file"
            }
            [void]$entries.Add([pscustomobject]@{
                path = $t.Path; tree = [bool]$t.Tree; why = $t.Why; file = $file; restore_dir = $restoreDir
                saved_in_step = $InStep; saved_at = (Get-Date -Format 'o'); icacls_exit = $r.ExitCode; bytes = $size
            })
            Write-Utf8 $manifestPath ([pscustomobject]@{ schema = 'stockbot.acl_backup.v1'; stamp = $Stamp; entries = $entries.ToArray() } | ConvertTo-Json -Depth 4)
            Log ("  ACL backup: {0} ({1}) -> {2} ({3:n0} bytes)" -f $t.Path, $t.Why, $file, $size)
        }
        $script:AclSavedNow += 1
    }
    Log ("ACL backup {0}: {1} entr(ies) saved in step {2}, {3} saved before" -f $AclBackupDir, $script:AclSavedNow, $InStep, $saved.Count)
}

# -RestoreAcl <stamp>: icacls /restore of every entry acl_backup.json lists, in the order saved (the C:\stock tree
# first). Each failure is named; any failure fails the run after the rest were tried. Run it elevated, with the stack
# stopped or not (an ACL is put back, nothing is moved). -WhatIf: the commands only.
function Invoke-RestoreAcl([string]$Which) {
    if ($Which -cnotmatch '^[A-Za-z0-9_-]{1,40}$') { Fail "-RestoreAcl '$Which' is not a stamp" }
    $dir = Join-Path $State "acl-backup-$Which"
    $manifestPath = Join-Path $dir 'acl_backup.json'
    if (-not (Test-Path -LiteralPath $manifestPath)) { Fail "no ACL backup $manifestPath (steps e and p of stamp $Which write it)" }
    $doc = Read-Json $manifestPath
    if ([string]$doc.schema -ne 'stockbot.acl_backup.v1') { Fail "$manifestPath is not stockbot.acl_backup.v1" }
    Log "==== RESTORE ACL from $dir ($(@($doc.entries).Count) entries)"
    $failed = New-Object System.Collections.ArrayList
    foreach ($e in @($doc.entries | Where-Object { $_ })) {
        $file = [string]$e.file
        if (-not (Test-Path -LiteralPath $file)) { [void]$failed.Add("$($e.path): $file is missing"); continue }
        $restoreArgs = @([string]$e.restore_dir, '/restore', $file, '/c', '/l')
        Invoke-Change "icacls $($restoreArgs -join ' ') ($($e.path), saved in step $($e.saved_in_step) at $($e.saved_at))" {
            $r = Invoke-Native 'icacls.exe' $restoreArgs
            if ($r.ExitCode -ne 0) { [void]$failed.Add("$($e.path): icacls exit $($r.ExitCode): $($r.Text.Trim())") }
            else { Log "  restored $($e.path)" }
        }
    }
    foreach ($f in $failed) { Log "  WARNING: not restored: $f" }
    Assert ($failed.Count -eq 0) "$($failed.Count) ACL backup entr(ies) of $dir were not restored (named above)"
}

# Re-audit 1a: C:\stock under explicit ACEs, idempotent (every grant /grant:r, inheritance removed), then read back.
# Inventory (2026-10-14, read-only): every \STOCK\ scheduled task and "\STOCK Rust runner" runs as the runtime's principal
# (identities.runtime_sid; Interactive, Limited or Highest), the tasks this script registers too (US universe monthly,
# desk_sections, desk_collect; the standalone collector / Toss reader by register-collector-standalone.ps1); stockctl
# spawns runtime, execd, surface, collector and broker view as that principal; no Windows service is registered. So the
# runtime's principal keeps modify on the whole tree and nothing that runs today loses access; Users keep read+execute
# everywhere but the secret folders (item B, below).
# The live execd's account: read+execute on bin and deploy, read on the files of state - runtime.sqlite, human.sqlite and
# their -wal / -shm (SQLite opens a WAL file read-only through a read-only -shm while the runtime holds it; write on -shm
# is not granted: a writer could corrupt the runtime's WAL index, and with the runtime down the read fails closed), and
# hot_demand - modify on state\live-execd and on each [[live]] token cache directory. With
# isolated_service_identity = true and identities.execd_sid an account (S-1-5-21-...), that account (the paper execd's)
# gets read+execute on bin and deploy, read on the files of state as the live account has, modify on state\paper-execd -
# execd's own state directory since item A, where its execution.sqlite lies - and on each [[paper]] token cache
# directory, and read+execute on the canonical lake and each contest lake. It is never granted write on state itself:
# the live execd refuses a writer of state other than SYSTEM, Administrators, TrustedInstaller and the runtime.
#
# Item B (lead 6e 2026-10-14): Users keep read+execute on the tree and the live account is a member of Users, so it
# could read the paper broker's token (state\kis-paper\kis_token.paper.*.json) - paper and live credentials in one
# process. Every folder under C:\stock that holds a token, a credential or a broker token cache (Get-SecretFolders: what
# the deployment names, and what a name scan finds) loses Users and every inherited entry and is held to SYSTEM,
# Administrators, the runtime's principal (the owner's own tools - kis-paper-probe and the one-name paper test - and today
# every service) and the principal that uses it: a [[paper]] token cache the paper execd's own account when it runs
# isolated, a [[live]] token cache the live execd's (Protect-SecretFolder). The read-back fails when the live account,
# or a group it carries, may read one - its own Toss token cache and its own env file aside.
#
# $Ctx: LiveSid, Runtime, TokenCaches ([[live]] token caches), PaperSid ('' unless the paper execd runs isolated),
# PaperCaches and PaperEnvs (every [[paper]] token cache / env file), LiveEnvs (every [[live]] env file), and Secrets
# (Get-SecretFolders, filled here).

# The principals a secret folder admits: SYSTEM, Administrators, the runtime and the ones its own grants name.
function Get-SecretAllowed($Folder, [string]$Runtime) {
    $sids = @('S-1-5-18', 'S-1-5-32-544', $Runtime)
    foreach ($grant in @($Folder.Extra)) {
        $hit = [regex]::Match([string]$grant, '^\*(?<s>S-1-[0-9-]+):')
        if ($hit.Success) { $sids += $hit.Groups['s'].Value }
    }
    return $sids
}

# A secret folder and every entry below it (reparse points judged, not entered).
function Get-SecretEntries([string]$Dir) {
    $out = New-Object System.Collections.ArrayList
    [void]$out.Add($Dir)
    $stack = New-Object System.Collections.Stack
    $stack.Push($Dir)
    while ($stack.Count -gt 0) {
        $d = [string]$stack.Pop()
        foreach ($entry in [System.IO.Directory]::GetFileSystemEntries($d)) {
            [void]$out.Add($entry)
            $attributes = [System.IO.File]::GetAttributes($entry)
            if (($attributes -band [System.IO.FileAttributes]::Directory) -ne 0 -and
                ($attributes -band [System.IO.FileAttributes]::ReparsePoint) -eq 0) { $stack.Push($entry) }
        }
    }
    return $out.ToArray()
}

# Every allow entry of $Path (explicit and inherited; inherit-only ones grant nothing on it) whose rights meet $Mask, and
# its owner (an owner may grant itself access).
function Get-AclAllows([string]$Path, [long]$Mask) {
    $sections = [System.Security.AccessControl.AccessControlSections]::Access -bor [System.Security.AccessControl.AccessControlSections]::Owner
    $acl = if ([System.IO.Directory]::Exists($Path)) { [System.IO.Directory]::GetAccessControl($Path, $sections) }
           else { [System.IO.File]::GetAccessControl($Path, $sections) }
    $allows = @()
    foreach ($rule in $acl.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier])) {
        if ($rule.AccessControlType -ne [System.Security.AccessControl.AccessControlType]::Allow) { continue }
        if (([long]([int]$rule.FileSystemRights) -band $Mask) -eq 0) { continue }
        if (($rule.PropagationFlags -band [System.Security.AccessControl.PropagationFlags]::InheritOnly) -ne 0) { continue }
        $allows += [pscustomobject]@{ Sid = $rule.IdentityReference.Value; Rights = [string]$rule.FileSystemRights; Inherited = $rule.IsInherited }
    }
    $owner = $acl.GetOwner([System.Security.Principal.SecurityIdentifier])
    return [pscustomobject]@{ Allows = $allows; Owner = $(if ($owner) { $owner.Value } else { '' }) }
}

# Item B: the folders that hold a token, a credential or a broker token cache, by name only (nothing is opened). The
# deployment names them - deploy.toml env_file, salt_file, collector_env_file (their folders), token_cache_dir and
# authority_root (the collector's REST tape token cache, deploy.rs stockctl_files), shadow_config.json [[paper]] /
# [[live]] env_file and token_cache_dir - and $Found, the files under C:\stock whose name says they hold one
# ($SecretNamePatterns, Get-TreeWriteGrants), names the rest. Each: Path, Why, Extra (the grants beside SYSTEM,
# Administrators and the runtime's), Under (inside C:\stock: narrowed here; outside: only read back).
function Get-SecretFolders($Ctx, [string[]]$Found) {
    $byPath = [ordered]@{}
    $note = {
        param([string]$Dir, [string]$Why, [string[]]$Extra)
        if (-not $Dir) { return }
        $full = [System.IO.Path]::GetFullPath($Dir.Replace('/', '\')).TrimEnd('\')
        $key = $full.ToLowerInvariant()
        if (-not $byPath.Contains($key)) {
            $byPath[$key] = [pscustomobject]@{ Path = $full; Why = @(); Extra = @(); Under = (Test-PathUnder $full @($StockRoot)) }
        }
        $item = $byPath[$key]
        if ($item.Why -notcontains $Why) { $item.Why += $Why }
        foreach ($e in @($Extra | Where-Object { $_ })) { if ($item.Extra -notcontains $e) { $item.Extra += $e } }
    }
    $text = [System.IO.File]::ReadAllText($OperatorToml)
    foreach ($m in [regex]::Matches($text, '(?m)^[ \t]*(?<k>env_file|salt_file|collector_env_file)[ \t]*=[ \t]*[''"](?<v>[^''"]+)[''"]')) {
        & $note ([System.IO.Path]::GetDirectoryName($m.Groups['v'].Value.Replace('/', '\'))) "deploy.toml $($m.Groups['k'].Value)" @()
    }
    foreach ($m in [regex]::Matches($text, '(?m)^[ \t]*(?<k>token_cache_dir|authority_root)[ \t]*=[ \t]*[''"](?<v>[^''"]+)[''"]')) {
        & $note $m.Groups['v'].Value "deploy.toml $($m.Groups['k'].Value)" @()
    }
    $paperRead = @(if ($Ctx.PaperSid) { "*$($Ctx.PaperSid):(OI)(CI)RX" })
    $paperModify = @(if ($Ctx.PaperSid) { "*$($Ctx.PaperSid):(OI)(CI)M" })
    foreach ($env in @($Ctx.PaperEnvs)) { & $note ([System.IO.Path]::GetDirectoryName($env)) '[[paper]] env_file' $paperRead }
    foreach ($dir in @($Ctx.PaperCaches)) { & $note $dir '[[paper]] token cache' $paperModify }
    foreach ($dir in @($Ctx.TokenCaches)) { & $note $dir '[[live]] token cache' @(if ($Ctx.LiveSid) { "*$($Ctx.LiveSid):(OI)(CI)M" }) }
    foreach ($file in @($Found)) { & $note ([System.IO.Path]::GetDirectoryName($file)) "found by name: $([System.IO.Path]::GetFileName($file))" @() }
    return @($byPath.Values)
}

# A folder every service shares: a secret directly in it is not narrowed (the stack would lose it) - the read-back
# names it, to be moved into a folder of its own.
function Test-SharedFolder([string]$Path) {
    return (@(@($StockRoot, $Bin, $DeployDir, $State, $LiveExecdState) | Where-Object { $_.TrimEnd('\') -ieq $Path.TrimEnd('\') }).Count -gt 0)
}

# Item B: one secret folder inside C:\stock held to SYSTEM, Administrators, the runtime and its own grants, inheritance
# removed (Users with it); an explicit entry below it that lets another principal read or write is removed. $Keep:
# files whose ACL is another's to set (a [[live]] env file, private to the live account - LIVE_ENV_EXPOSED), untouched.
function Protect-SecretFolder($Folder, [string]$Runtime, [string[]]$Keep) {
    if (-not $Folder.Under) { return }
    if (Test-SharedFolder $Folder.Path) {
        Log "  WARNING: $($Folder.Path) holds a secret ($($Folder.Why -join '; ')) and every service shares it - not narrowed (the read-back names it)"
        return
    }
    if (-not (Test-Path -LiteralPath $Folder.Path)) {
        if (@($Folder.Why | Where-Object { $_ -like '*token*' }).Count -eq 0) { Log "  $($Folder.Path) does not exist ($($Folder.Why -join '; ')): nothing to narrow"; return }
        Invoke-Change "create $($Folder.Path)" { New-Item -ItemType Directory -Force -Path $Folder.Path | Out-Null }
    }
    Log ("  secret folder {0} ({1}): SYSTEM, Administrators, the runtime{2}; Users and every inherited entry removed" -f
         $Folder.Path, ($Folder.Why -join '; '), $(if (@($Folder.Extra).Count) { ', ' + ($Folder.Extra -join ', ') } else { '' }))
    Invoke-Icacls $Folder.Path (@('/grant:r', '*S-1-5-18:(OI)(CI)F', '*S-1-5-32-544:(OI)(CI)F', "*${Runtime}:(OI)(CI)M") + @($Folder.Extra))
    Invoke-Icacls $Folder.Path @('/inheritance:r')
    if (-not (Test-Path -LiteralPath $Folder.Path)) { return }
    $allowed = Get-SecretAllowed $Folder $Runtime
    foreach ($entry in @(Get-SecretEntries $Folder.Path | Select-Object -Skip 1)) {
        if ($Keep -contains $entry) { continue }
        try { $read = Get-AclAllows $entry ($AclReadMask -bor $AclWriteMask) }
        catch { Log "  WARNING: ${entry}: security does not read ($($_.Exception.Message)) - the read-back names it"; continue }
        foreach ($sid in @($read.Allows | Where-Object { -not $_.Inherited -and $allowed -notcontains $_.Sid } | ForEach-Object { $_.Sid } | Select-Object -Unique)) {
            Log "  ${entry}: removing ${sid}'s explicit entry (a secret folder's)"
            Invoke-Icacls $entry @('/remove:g', "*$sid")
        }
    }
}

# Item E (lead 6e 2026-10-14): the live execd reads the canonical lake the shadow config names (shadow_config.json
# lake_root, what local.rs passes to host.enable_share_actions): its capital-action ledger - unreadable, every live
# account reports CA_LEDGER_UNREADABLE and its pyramid adds are blocked - and its tape venues' bars (ShadowConfig::venue,
# the same root). The lake lies outside C:\stock. Its account gets read+execute on exactly that root, inherited by
# everything below it, and nothing else: icacls /grant:r replaces that account's own explicit grant there and no other
# entry; inheritance is left as it is. Every entry for another principal, inherited ones included, as one sorted
# signature (Get-OtherAces) - the read-back holds the root to the signature it had before the grant. $Sids: every
# account step p grants there (the live account's, an isolated paper account's - item A), so one grant never reads as a
# change beside the other.
function Get-OtherAces([string]$Path, [string[]]$Sids) {
    $acl = [System.IO.Directory]::GetAccessControl($Path, [System.Security.AccessControl.AccessControlSections]::Access)
    $sig = foreach ($rule in $acl.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier])) {
        if ($Sids -contains $rule.IdentityReference.Value) { continue }
        '{0}|{1}|{2}|{3}|{4}|{5}' -f $rule.IdentityReference.Value, $rule.AccessControlType, [int]$rule.FileSystemRights,
            $rule.InheritanceFlags, $rule.PropagationFlags, $rule.IsInherited
    }
    return ((@($sig) | Sort-Object) -join "`n") + "`nprotected=$($acl.AreAccessRulesProtected)"
}

# Item E: the lake root's read for $Sid ((OI)(CI)RX, /grant:r), the other entries' signature taken first.
function Grant-LakeRead([string]$Sid, [string]$Root, [string]$Who, [string[]]$Granted) {
    Assert ([System.IO.Directory]::Exists($Root)) "the lake root $Root (shadow_config.json lake_root) does not exist"
    if (-not [System.IO.Directory]::Exists($Root)) { return $null }
    $before = Get-OtherAces $Root (@($Sid) + @($Granted))
    Log "  $Who reads the lake root $Root (read+execute, inherited below; no other entry there changes - propagating to every file below may take minutes)"
    Invoke-Icacls $Root @('/grant:r', "*${Sid}:(OI)(CI)RX")
    return $before
}

# Item E: the read-back of one lake grant - $Sid's own explicit entry is read+execute, inherited by files and folders and
# applying to the root, and writes nothing; every other entry is what it was before the grant ($Before, when this run
# granted it); a folder one or two levels below that inherits nothing must grant $Sid read itself.
function Test-LakeRead([string]$Sid, [string]$Root, [string]$Before, [string]$Who, [string[]]$Granted) {
    $out = @()
    if (-not [System.IO.Directory]::Exists($Root)) { return @("${Root}: the lake root $Who reads does not exist") }
    $acl = [System.IO.Directory]::GetAccessControl($Root, [System.Security.AccessControl.AccessControlSections]::Access)
    $own = @($acl.GetAccessRules($true, $false, [System.Security.Principal.SecurityIdentifier]) |
             Where-Object { $_.IdentityReference.Value -eq $Sid -and $_.AccessControlType -eq [System.Security.AccessControl.AccessControlType]::Allow })
    $both = [System.Security.AccessControl.InheritanceFlags]::ContainerInherit -bor [System.Security.AccessControl.InheritanceFlags]::ObjectInherit
    $reads = @($own | Where-Object { (([long]([int]$_.FileSystemRights)) -band 0x1200A9) -eq 0x1200A9 -and $_.InheritanceFlags -eq $both -and
                                     ($_.PropagationFlags -band [System.Security.AccessControl.PropagationFlags]::InheritOnly) -eq 0 })
    if ($reads.Count -eq 0) { $out += "${Root}: $Who has no explicit inherited read+execute on the lake root" }
    foreach ($r in $own) {
        if ((([long]([int]$r.FileSystemRights)) -band $AclWriteMask) -ne 0) { $out += "${Root}: $Who may write the lake root ($($r.FileSystemRights)); read only was granted" }
    }
    if ($Before -and (Get-OtherAces $Root (@($Sid) + @($Granted))) -ne $Before) { $out += "${Root}: an entry for another principal changed beside $Who's grant" }
    $dirs = New-Object System.Collections.ArrayList
    try { $top = @([System.IO.Directory]::GetDirectories($Root)) } catch { return $out + @("security does not read: ${Root}: $($_.Exception.Message)") }
    foreach ($t in $top) {
        [void]$dirs.Add($t)
        try { foreach ($c in [System.IO.Directory]::GetDirectories($t)) { [void]$dirs.Add($c) } }
        catch { $out += "${t}: cannot be listed ($($_.Exception.Message))" }
    }
    foreach ($dir in $dirs) {
        try {
            $d = [System.IO.Directory]::GetAccessControl($dir, [System.Security.AccessControl.AccessControlSections]::Access)
            if (-not $d.AreAccessRulesProtected) { continue }
            $granted = @($d.GetAccessRules($true, $false, [System.Security.Principal.SecurityIdentifier]) |
                         Where-Object { $_.IdentityReference.Value -eq $Sid -and ((([long]([int]$_.FileSystemRights)) -band 0x1) -ne 0) })
            if ($granted.Count -eq 0) { $out += "${dir}: inherits nothing from the lake root and grants $Who no read" }
        } catch { $out += "security does not read: ${dir}: $($_.Exception.Message)" }
    }
    return $out
}

# Owner decision 7, item 7: the problems of each [[paper]] env file an isolated paper execd reads ($Ctx.PaperEnvs, read as
# $Ctx.PaperSid) - the live env file's rule (live_config.rs env_file_private): every allow entry that reads it, writes it
# or lets its holder re-grant access names SYSTEM, Administrators or the paper account, its owner is one of them, and the
# paper account may read it. Read through its security descriptor alone (the file is never opened) and nothing is changed:
# the owner places the copy and sets it (the install steps). An absent file is a WARNING, not a problem.
function Test-PaperEnvFiles($Ctx) {
    $out = @()
    $ok = @('S-1-5-18', 'S-1-5-32-544', $Ctx.PaperSid)
    $hint = "place a copy the paper account alone reads and name it in deploy.toml [[paper]] env_file: icacls <copy> /setowner *S-1-5-32-544, then icacls <copy> /inheritance:r /grant:r *S-1-5-18:F *S-1-5-32-544:F *$($Ctx.PaperSid):R"
    foreach ($env in @($Ctx.PaperEnvs)) {
        if (-not (Test-Path -LiteralPath $env -PathType Leaf)) {
            Log "  WARNING: ${env} does not exist: the isolated paper execd reads no key there (PAPER_ENV_MISSING) - $hint"
            continue
        }
        try { $acl = Get-AclAllows $env ($AclReadMask -bor $AclWriteMask) }
        catch { $out += "security does not read: ${env}: $($_.Exception.Message)"; continue }
        foreach ($sid in @($acl.Allows | Where-Object { $ok -notcontains $_.Sid } | ForEach-Object { $_.Sid } | Select-Object -Unique)) {
            $out += "${env}: $sid may read or write the paper env file - only the paper account ($($Ctx.PaperSid)), SYSTEM and Administrators may; $hint"
        }
        if ($ok -notcontains $acl.Owner) { $out += "${env}: owned by '$($acl.Owner)', who may grant itself the key; $hint" }
        $reads = @((Get-AclAllows $env $AclReadMask).Allows | Where-Object { $_.Sid -eq $Ctx.PaperSid })
        if ($reads.Count -eq 0) { $out += "${env}: the paper account ($($Ctx.PaperSid)) may not read it (PAPER_ENV_MISSING); $hint" }
    }
    return $out
}

# The same-principal release (owner 2026-10-25): each [[live]] env file is the broker view's own Toss credential, read by
# the runtime's user. The live execd opens a venue only when the file is private to it (live_config.rs
# env_file_private: owner SYSTEM, Administrators or the runtime's user, and every entry that reads it, writes it or
# re-grants access one of them) - else that venue is DISABLED LIVE_ENV_EXPOSED and Shadow runs. Scoped to that one file
# (the folder and its other files untouched; never opened, its key never read): when it is not private already, the
# runtime's user keeps modify (the broker view reads it as that user, the owner edits it as that user), SYSTEM and
# Administrators full, then inheritance is removed and every other principal's explicit entry; an owner outside the
# three becomes the runtime's user. The descriptor before is logged (icacls output) so the change can be undone by hand.
# Read back after: still not private is a WARNING (that venue opens DISABLED), never a stop - Shadow and paper run on.
function Set-LiveEnvFilesSamePrincipal($Ctx) {
    $ok = @('S-1-5-18', 'S-1-5-32-544', $Ctx.Runtime)
    $state = {
        param([string]$File)
        $acl = Get-AclAllows $File ($AclReadMask -bor $AclWriteMask)
        [pscustomobject]@{
            Others = @($acl.Allows | Where-Object { $ok -notcontains $_.Sid } | ForEach-Object { $_.Sid } | Select-Object -Unique)
            Owned = ($ok -contains $acl.Owner); Owner = $acl.Owner
        }
    }
    # M4: every icacls here is Invoke-IcaclsSoft and the whole of one file's pass is caught - a failure is a WARNING
    # naming the file (its venue opens DISABLED), never a stop of step p.
    $exposed = " - the live venue opens DISABLED LIVE_ENV_EXPOSED until it is private"
    foreach ($env in @($Ctx.LiveEnvs)) {
      try {
        if (-not (Test-Path -LiteralPath $env -PathType Leaf)) {
            Log "  WARNING: ${env} does not exist: the live venue reads no Toss key there (LIVE_ENV_INVALID)"
            continue
        }
        try { $before = & $state $env }
        catch { Log "  WARNING: ${env}: security does not read ($($_.Exception.Message))"; continue }
        if ($before.Others.Count -eq 0 -and $before.Owned) { Log "  live env file ${env}: private to SYSTEM, Administrators and the runtime's user"; continue }
        Log ("  live env file {0} before: {1}" -f $env, ((Invoke-Native 'icacls.exe' @($env)).Text -replace '\s+', ' ').Trim())
        if (-not $before.Owned -and -not (Invoke-IcaclsSoft $env @('/setowner', "*$($Ctx.Runtime)"))) { Log "  WARNING: ${env}: its owner was not set, left as it is$exposed"; continue }
        if (-not (Invoke-IcaclsSoft $env @('/grant:r', '*S-1-5-18:F', '*S-1-5-32-544:F', "*$($Ctx.Runtime):M"))) { Log "  WARNING: ${env}: the grants were not set, left as they are$exposed"; continue }
        if (-not (Invoke-IcaclsSoft $env @('/inheritance:r'))) { Log "  WARNING: ${env}: inheritance was not removed$exposed"; continue }
        if ($WhatIfPreference) { continue }
        try { $mid = & $state $env } catch { Log "  WARNING: ${env}: security does not read ($($_.Exception.Message))"; continue }
        foreach ($sid in @($mid.Others)) { [void](Invoke-IcaclsSoft $env @('/remove:g', "*${sid}")) }
        try { $after = & $state $env } catch { Log "  WARNING: ${env}: security does not read ($($_.Exception.Message))"; continue }
        if ($after.Others.Count -eq 0 -and $after.Owned) { Log "  live env file ${env}: now private to SYSTEM, Administrators and the runtime's user"; continue }
        Log ("  WARNING: live env file {0}: still {1}{2}{3}" -f $env,
             $(if ($after.Others.Count) { 'readable or writable by ' + ($after.Others -join ', ') } else { '' }),
             $(if (-not $after.Owned) { "$(if ($after.Others.Count) { '; ' })owned by '$($after.Owner)'" } else { '' }), $exposed)
      } catch { Log "  WARNING: live env file ${env}: $($_.Exception.Message)$exposed" }
    }
}

function Set-StockAcl($Ctx) {
    $LiveSid = $Ctx.LiveSid
    $Runtime = $Ctx.Runtime
    $PaperSid = $Ctx.PaperSid
    $owners = @("*S-1-5-18:(OI)(CI)F", "*S-1-5-32-544:(OI)(CI)F", "*${Runtime}:(OI)(CI)M")
    # The root: explicit grants first, then inheritance from C:\ removed (its Authenticated Users modify with it).
    Invoke-Icacls $StockRoot (@('/grant:r') + $owners + @('*S-1-5-32-545:(OI)(CI)RX'))
    Invoke-Icacls $StockRoot @('/inheritance:r')
    # The live account's grants while [[live]] is declared ($LiveSid ''; owner decision 7: an isolated paper execd
    # without [[live]] runs this pass too, for its own grants below).
    if ($LiveSid) {
        Invoke-Icacls $Bin @('/grant:r', "*${LiveSid}:(OI)(CI)RX")
        Invoke-Icacls $DeployDir @('/grant:r', "*${LiveSid}:(OI)(CI)RX")
        # Files directly in state, stated for the live account itself (it reads the rest of the tree only as a member
        # of Users, whose read+execute is kept for the accounts that read C:\stock today).
        Invoke-Icacls $State @('/grant:r', "*${LiveSid}:(OI)(NP)R")
        Invoke-Icacls $LiveExecdState @('/grant:r', "*${LiveSid}:(OI)(CI)M")
    }
    foreach ($dir in @($Ctx.TokenCaches)) {
        if (-not (Test-Path -LiteralPath $dir)) {
            Invoke-Change "create $dir" { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
        }
        if (-not (Test-PathUnder $dir @($StockRoot))) {
            # Outside C:\stock (the broker view's default lies in the repository, whose state inherits write for
            # other accounts): the same explicit owners, the live account, inheritance removed - the live execd refuses
            # a token cache another principal may write (LIVE_TOKEN_CACHE_EXPOSED). Inside, Protect-SecretFolder.
            Invoke-Icacls $dir (@('/grant:r') + $owners + @(if ($LiveSid) { "*${LiveSid}:(OI)(CI)M" }))
            Invoke-Icacls $dir @('/inheritance:r')
        }
    }
    if ($PaperSid) {
        Invoke-Icacls $Bin @('/grant:r', "*${PaperSid}:(OI)(CI)RX")
        Invoke-Icacls $DeployDir @('/grant:r', "*${PaperSid}:(OI)(CI)RX")
        # Item A: an isolated paper execd writes in its own state directory alone - modify there (and on its token
        # caches, Protect-SecretFolder) - and reads the files directly in state the way the live account does (the
        # runtime's kill rows in runtime.sqlite and its -wal / -shm, hot_demand); never write on state itself, which the
        # live execd holds to the runtime's writers (LIVE_INPUT_WRITABLE).
        if (-not (Test-Path -LiteralPath $PaperExecdState)) {
            Invoke-Change "create $PaperExecdState" { New-Item -ItemType Directory -Force -Path $PaperExecdState | Out-Null }
        }
        Invoke-Icacls $PaperExecdState @('/grant:r', "*${PaperSid}:(OI)(CI)M")
        Invoke-Icacls $State @('/grant:r', "*${PaperSid}:(OI)(NP)R")
        # A [[paper]] token cache outside C:\stock: the paper account's modify, nothing else changed there (inside,
        # Protect-SecretFolder).
        foreach ($dir in @($Ctx.PaperCaches | Where-Object { -not (Test-PathUnder $_ @($StockRoot)) })) {
            if (Test-Path -LiteralPath $dir) { Invoke-Icacls $dir @('/grant:r', "*${PaperSid}:(OI)(CI)M") }
        }
        # It reads the canonical lake (capital actions, its tapes) and each paper contest's lake, as the live account
        # does (item E's grant, the same rule).
        $Ctx.PaperLakeBefore = @{}
        foreach ($root in @(@($Ctx.LakeRoot) + @($Ctx.PaperLakes) | Select-Object -Unique)) {
            $Ctx.PaperLakeBefore[$root] = Grant-LakeRead $PaperSid $root 'the paper account' @($LiveSid | Where-Object { $_ })
        }
    }
    # Item E: the live account reads the canonical lake the shadow config names.
    if ($LiveSid) { $Ctx.LakeBefore = Grant-LakeRead $LiveSid $Ctx.LakeRoot 'the live account' @($PaperSid | Where-Object { $_ }) }
    # Item C: the broad explicit write entries anywhere under C:\stock removed; item B: the secret folders, by what the
    # deployment names and what a name scan of C:\stock finds. One walk of the tree serves both. An env file private to
    # the account that reads it - a [[live]] one, and (owner decision 7) an isolated paper execd's - is the owner's to
    # set and is left as it is.
    Log "scanning $StockRoot for broad write entries and secret folders (file names only) ..."
    $scan = Get-TreeWriteGrants $StockRoot
    Repair-BroadWriteGrants $scan
    $Ctx.Secrets = @(Get-SecretFolders $Ctx $scan.Secrets)
    $keep = @($Ctx.LiveEnvs) + @(if ($PaperSid) { @($Ctx.PaperEnvs) })
    foreach ($folder in $Ctx.Secrets) { Protect-SecretFolder $folder $Runtime $keep }
}

# Re-audit 1a: the read-back. Stops the step (a WhatIf run logs) when any explicit grant under C:\stock lets Everyone,
# Authenticated Users, Users or Interactive write, or the live account write outside its own directories; when bin,
# deploy, state, their files or a [[live]] token cache directory may be written by another principal than the live
# execd admits; or when an entry of those does not read. Item B: when a secret folder (Get-SecretFolders, found again
# by this scan), its entries or files may be read or written by the live account (its own token cache and env files
# aside) or a group it carries ($AclLiveGroupSids), or - inside C:\stock - by anyone but SYSTEM, Administrators, the
# runtime and the folder's own principals, or are owned by another; or when a secret lies directly in a folder every
# service shares.
function Assert-StockAcl($Ctx) {
    $LiveSid = $Ctx.LiveSid
    $Runtime = $Ctx.Runtime
    $TokenCaches = @($Ctx.TokenCaches)
    $problems = New-Object System.Collections.ArrayList
    $rootAcl = [System.IO.Directory]::GetAccessControl($StockRoot)
    if (-not $rootAcl.AreAccessRulesProtected) { [void]$problems.Add("$StockRoot still inherits from its parent") }
    Log "reading back every ACL under $StockRoot ..."
    $scan = Get-TreeWriteGrants $StockRoot
    $liveOwn = @($LiveExecdState) + @($TokenCaches | Where-Object { Test-PathUnder $_ @($StockRoot) })
    $paperOwn = @($PaperExecdState) + @($Ctx.PaperCaches | Where-Object { Test-PathUnder $_ @($StockRoot) })
    $inputs = @($Bin, $DeployDir, $State)
    $named = @{}
    foreach ($g in $scan.Grants) {
        if ($AclBroadSids -contains $g.Sid) {
            [void]$problems.Add("$($g.Path): $($g.Sid) may write ($($g.Rights))")
        } elseif ($g.Sid -eq $LiveSid -and -not (Test-PathUnder $g.Path $liveOwn)) {
            [void]$problems.Add("$($g.Path): the live account may write outside its own directories ($($g.Rights))")
        } elseif ($Ctx.PaperSid -and $g.Sid -eq $Ctx.PaperSid -and -not (Test-PathUnder $g.Path $paperOwn)) {
            # Item A: the isolated paper account writes its own state directory and its token caches alone.
            [void]$problems.Add("$($g.Path): the paper account may write outside its own directories ($($g.Rights))")
        } elseif (($AclTrustedSids + @($Runtime, $LiveSid)) -notcontains $g.Sid -and
                  ($inputs -contains $g.Path -or
                   (-not $g.IsDirectory -and $inputs -contains [System.IO.Path]::GetDirectoryName($g.Path)))) {
            [void]$problems.Add("$($g.Path): $($g.Sid) may write an input of the live execd ($($g.Rights))")
        } elseif (($AclTrustedSids + @($Runtime, $LiveSid, $Ctx.PaperSid)) -notcontains $g.Sid) {
            # Item C: a named principal that is not broad (CodexSandboxUsers in a venv, say) - told, not removed.
            if (-not $named.ContainsKey($g.Sid)) { $named[$g.Sid] = New-Object System.Collections.ArrayList }
            [void]$named[$g.Sid].Add("$($g.Path) ($($g.Rights))")
        }
    }
    foreach ($sid in $named.Keys) {
        $name = try { ([System.Security.Principal.SecurityIdentifier]$sid).Translate([System.Security.Principal.NTAccount]).Value } catch { $sid }
        $list = $named[$sid]
        Log ("  WARNING: {0} ({1}) may write {2} entr(ies) under {3} - a named principal, left as it is: {4}{5}" -f $name, $sid,
             $list.Count, $StockRoot, (@($list | Select-Object -First 5) -join '; '), $(if ($list.Count -gt 5) { '; ...' } else { '' }))
    }
    foreach ($f in $scan.Failed) {
        if (Test-PathUnder ($f -replace ': .*$', '') @($Bin, $DeployDir, $State)) { [void]$problems.Add("security does not read: $f") }
        else { Log "  WARNING: security does not read: $f" }
    }
    foreach ($dir in $TokenCaches) {
        if (-not (Test-Path -LiteralPath $dir)) { [void]$problems.Add("${dir}: the token cache directory does not exist"); continue }
        foreach ($g in @(Get-AclWriteGrants $dir $true -All)) {
            if (@('S-1-5-18', 'S-1-5-32-544', $Runtime, $LiveSid) -notcontains $g.Sid) {
                [void]$problems.Add("${dir}: $($g.Sid) may write the token cache ($($g.Rights))")
            }
        }
    }
    # Item E: the live account's read of the canonical lake.
    if ($LiveSid) {
        foreach ($p in @(Test-LakeRead $LiveSid $Ctx.LakeRoot $Ctx.LakeBefore 'the live account' @($Ctx.PaperSid | Where-Object { $_ }))) { [void]$problems.Add($p) }
    }
    if ($Ctx.PaperSid) {
        # Item A: the isolated paper account - modify on its own state directory, read on the lakes it reads.
        $own = if (Test-Path -LiteralPath $PaperExecdState) { @((Get-AclAllows $PaperExecdState $AclWriteMask).Allows | Where-Object { $_.Sid -eq $Ctx.PaperSid }) } else { @() }
        if ($own.Count -eq 0) { [void]$problems.Add("${PaperExecdState}: the paper account may not write its own state directory") }
        foreach ($root in @(@($Ctx.LakeRoot) + @($Ctx.PaperLakes) | Select-Object -Unique)) {
            $before = if ($Ctx.PaperLakeBefore) { $Ctx.PaperLakeBefore[$root] } else { $null }
            foreach ($p in @(Test-LakeRead $Ctx.PaperSid $root $before 'the paper account' @($LiveSid | Where-Object { $_ }))) { [void]$problems.Add($p) }
        }
        # Owner decision 7, item 7: each [[paper]] env file is read by the paper account, so it is a copy (deploy.toml
        # [[paper]] env_file names it - the owner's own under the profile is not readable by that account) readable by
        # it, SYSTEM and Administrators alone, the live env file's rule: no other principal may read it, write it or
        # re-grant itself access, its owner is one of them, and the paper account reads it. Read through its security
        # descriptor only - the file is never opened. Absent (the key day not come): a WARNING, PAPER_ENV_MISSING is
        # the execd's own answer.
        foreach ($p in @(Test-PaperEnvFiles $Ctx)) { [void]$problems.Add($p) }
    }
    # Item B: the secret folders.
    $secrets = @(Get-SecretFolders $Ctx $scan.Secrets)
    foreach ($f in $secrets) {
        if (-not (Test-Path -LiteralPath $f.Path)) { continue }
        if ($f.Under -and (Test-SharedFolder $f.Path)) {
            [void]$problems.Add("$($f.Path): a secret lies directly in a folder every service shares ($($f.Why -join '; ')) - move it into a folder of its own")
            continue
        }
        $allowed = Get-SecretAllowed $f $Runtime
        $liveOwnCache = @($TokenCaches | Where-Object { $_.TrimEnd('\') -ieq $f.Path }).Count -gt 0
        # Inside C:\stock every entry below the folder; outside it (nothing there is changed) the folder, the files the
        # deployment names in it and the files whose name says they hold a secret.
        $entries = if ($f.Under) { @(Get-SecretEntries $f.Path) } else {
            @($f.Path) + @([System.IO.Directory]::GetFiles($f.Path) | Where-Object {
                $leaf = [System.IO.Path]::GetFileName($_)
                (@($SecretNamePatterns | Where-Object { $leaf -like $_ }).Count -gt 0) -or
                (@($Ctx.PaperEnvs) + @($Ctx.LiveEnvs)) -contains $_ })
        }
        $why = $f.Why -join '; '
        # The folder of a [[live]] env file may be listed by the live account (its files are judged one by one).
        $liveEnvFolder = @(@($Ctx.LiveEnvs) | Where-Object { [System.IO.Path]::GetDirectoryName($_) -ieq $f.Path }).Count -gt 0
        foreach ($entry in $entries) {
            try { $read = Get-AclAllows $entry ($AclReadMask -bor $AclWriteMask) } catch { [void]$problems.Add("security does not read: ${entry}: $($_.Exception.Message)"); continue }
            $liveEnv = (@($Ctx.LiveEnvs) -contains $entry) -or ($liveEnvFolder -and $entry -ieq $f.Path)
            $ok = if ($liveEnv) { @('S-1-5-18', 'S-1-5-32-544', $LiveSid) } else { $allowed }
            foreach ($a in @($read.Allows)) {
                if ($a.Sid -eq $LiveSid) {
                    if (-not $liveOwnCache -and -not $liveEnv) { [void]$problems.Add("${entry}: the live account may read a secret folder ($why; $($a.Rights))") }
                } elseif (-not $Ctx.SamePrincipal -and $AclLiveGroupSids -contains $a.Sid) {
                    # A group the live account carries reads it (moot under the same-principal release: there is no
                    # live account apart from the runtime's user).
                    [void]$problems.Add("${entry}: $($a.Sid) may read a secret folder, the live account with it ($why; $($a.Rights))")
                } elseif ($f.Under -and $ok -notcontains $a.Sid) {
                    [void]$problems.Add("${entry}: $($a.Sid) may read or write a secret folder ($why; $($a.Rights))")
                }
            }
            if ($f.Under -and $read.Owner -and $ok -notcontains $read.Owner) {
                [void]$problems.Add("${entry}: owned by $($read.Owner), who may grant itself the secret ($why)")
            }
        }
        Log ("  secret folder {0} ({1}){2}: read back" -f $f.Path, $why, $(if ($f.Under) { '' } else { ', outside C:\stock' }))
    }
    foreach ($p in @($StockRoot, $Bin, $DeployDir, $State, $LiveExecdState, $PaperExecdState) + @($TokenCaches) + @($secrets | ForEach-Object { $_.Path })) {
        if (Test-Path -LiteralPath $p) { Log ("  icacls {0}: {1}" -f $p, ((Invoke-Native 'icacls.exe' @($p)).Text -replace '\s+', ' ').Trim()) }
    }
    Log ("ACL read-back: {0} explicit write grant(s) under {1}, {2} entr(ies) unread, {3} secret folder(s), {4} problem(s)" -f
         @($scan.Grants).Count, $StockRoot, @($scan.Failed).Count, $secrets.Count, $problems.Count)
    if ($problems.Count -gt 0) {
        foreach ($p in $problems) { Log "  ACL: $p" }
        if ($WhatIfPreference) { Log "WHATIF: step p would stop on $($problems.Count) ACL problem(s)" }
        else { Fail "C:\stock ACL read-back: $($problems.Count) problem(s), listed above (re-audit 1a, items B)" }
    }
}

# Item A (lead 6e 2026-10-14): execd's files out of state into its own directory, $PaperExecdState - with the platform
# and the desk stopped, idempotent, every run of step p (with [[live]] or without). execution.sqlite is checkpointed
# first (state_db.py checkpoint: PRAGMA wal_checkpoint(TRUNCATE) on a database nothing holds), so the main file alone is
# the database and ONE rename on one volume moves it whole. Moving it with its -wal and -shm would be three renames,
# not atomic: a crash between them parts committed WAL frames from their database (lost, or replayed into the wrong
# file). The emptied -wal and the derived -shm, when SQLite leaves them, follow it; a run interrupted after the rename
# leaves only those, and the next run moves them (execd refuses to start while any lies in state). Then
# paper_venue_status.json; the process lock STOCK_EXECD.lock stays (no process holds it, the new execd keeps its own).
# What it found and left is recorded (deploy-state.json execd_state_moved): step d's resume check reads it - the bytes
# differ after a checkpoint, the database does not. An execution.sqlite in both places stops the step: nothing is
# chosen between two books. -WhatIf says what it would do and moves nothing.
# Rollback: Invoke-Rollback restores the pre-deploy backup where it was taken (state for a backup taken before this
# move) and moves $PaperExecdState aside with the post-deploy files.
function Move-ExecdState {
    $main = Join-Path $State 'execution.sqlite'
    $target = Join-Path $PaperExecdState 'execution.sqlite'
    $hasMain = Test-Path -LiteralPath $main -PathType Leaf
    $hasTarget = Test-Path -LiteralPath $target -PathType Leaf
    $companions = @('execution.sqlite-wal', 'execution.sqlite-shm' | Where-Object { Test-Path -LiteralPath (Join-Path $State $_) })
    if (-not $hasMain -and $companions.Count -eq 0) {
        if ($hasTarget) { Log "execd's execution.sqlite is in $PaperExecdState" }
        else { Log "no execution.sqlite in $State or $PaperExecdState (no execd has run): nothing to move" }
    } else {
        Assert (-not ($hasMain -and $hasTarget)) "both $main and $target exist - one of them is not execd's book; resolve by hand (nothing is chosen)"
        Assert ($hasMain -or $hasTarget) "$($companions -join ', ') in $State without their database, and none in $PaperExecdState - resolve by hand"
        Assert (@(Get-StackProcesses).Count -eq 0) "a stack process is up: execd's files move only while the platform is stopped (step c)"
        Assert (@(Get-DeskServeProcesses).Count -eq 0) 'the desk serve process is up and reads execution.sqlite - stop it (-StopDesk, step c) first'
        if ($hasMain) {
            $mainSha = Get-Sha $main
            $wal = "$main-wal"
            $walSha = if ((Test-Path -LiteralPath $wal -PathType Leaf) -and (Get-Item -LiteralPath $wal).Length -gt 0) { Get-Sha $wal } else { $null }
            Log ("execd's execution.sqlite ({0:n0} bytes; -wal {1}): checkpoint, then one rename into {2}" -f
                 (Get-Item -LiteralPath $main).Length, $(if ($walSha) { 'with frames' } else { 'empty or absent' }), $PaperExecdState)
            Invoke-Change "checkpoint $main (state_db.py checkpoint) and move it to $target" {
                $r = Invoke-Native $VenvPy @($StateDbPy, 'checkpoint', '--db', $main) (Join-Path $Work 'execd-checkpoint.json')
                Assert ($r.ExitCode -eq 0) "checkpoint of $main failed (exit $($r.ExitCode)): $($r.Text)"
                $doc = $r.Text | ConvertFrom-Json
                Log ("  checkpointed in {0} s: busy {1}, wal frames {2}, copied {3}; -wal left {4} bytes, -shm left {5}" -f
                     $doc.seconds, $doc.busy, $doc.wal_frames, $doc.checkpointed, $doc.wal_left_bytes, $doc.shm_left)
                if (-not (Test-Path -LiteralPath $PaperExecdState)) { New-Item -ItemType Directory -Force -Path $PaperExecdState | Out-Null }
                Move-Item -LiteralPath $main -Destination $target
                Set-DeployState 'execd_state_moved' ([pscustomobject]@{
                    from = $main; to = $target; source_sha256 = $mainSha; source_wal_sha256 = $walSha
                    moved_sha256 = [string]$doc.after_sha256; at = (Get-Date).ToString('s') })
                Log "  moved: $target (sha256 $($doc.after_sha256))"
            }
        }
        if (-not $WhatIfPreference) {
            foreach ($name in @('execution.sqlite-wal', 'execution.sqlite-shm')) {
                $from = Join-Path $State $name
                if (-not (Test-Path -LiteralPath $from)) { continue }
                $to = Join-Path $PaperExecdState $name
                if ($name -like '*-wal') {
                    Assert ((Get-Item -LiteralPath $from).Length -eq 0) "$from holds frames while its database is in $PaperExecdState - resolve by hand"
                }
                Assert (-not (Test-Path -LiteralPath $to)) "$to exists beside $from - resolve by hand"
                Invoke-Change "move $from to $to (emptied by the checkpoint / derived)" { Move-Item -LiteralPath $from -Destination $to }
            }
        }
    }
    $status = Join-Path $State 'paper_venue_status.json'
    if ((Test-Path -LiteralPath $status) -and (Test-Path -LiteralPath $target -PathType Leaf)) {
        $to = Join-Path $PaperExecdState 'paper_venue_status.json'
        if (Test-Path -LiteralPath $to) { Log "  $status left: execd's own $to exists" }
        else { Invoke-Change "move $status to $to" { Move-Item -LiteralPath $status -Destination $to } }
    }
    if (Test-Path -LiteralPath (Join-Path $State 'STOCK_EXECD.lock')) { Log "  $(Join-Path $State 'STOCK_EXECD.lock') left as it is (a process lock no process holds)" }
}

# Item A: this release's execd runs in $PaperExecdState and refuses to start while its execution file lies in state
# (EXECD_STATE_NOT_MOVED) - say so before a start rather than after it.
function Assert-ExecdStateMoved {
    $left = @(@('execution.sqlite', 'execution.sqlite-wal', 'execution.sqlite-shm') | Where-Object { Test-Path -LiteralPath (Join-Path $State $_) })
    Assert ($left.Count -eq 0) "$($left -join ', ') still in ${State}: this release's execd runs in $PaperExecdState and refuses to start beside them (EXECD_STATE_NOT_MOVED) - run step p first, which moves them"
}

# Step p, owner decision 7: an adopted execd's task ($Spec: $TaskLiveExecd, $TaskPaperExecd) must be the one deploy init
# rendered ($Xml): its principal the SID host_deployment.json pins ($PinnedSid), its one action, password logon, and its
# own security descriptor owned by Administrators or SYSTEM, writable by them alone, the runtime read+run only
# (Test-ExecdTask, re-audit 1d). Otherwise the step stops with the registration command - registered (or replaced) only
# with $Register ($Switch), in an interactive Administrator session: schtasks /Create /XML ... /RU <account> /RP * prompts
# for that account's password itself; this script never reads, stores or passes one. A Disabled task (a rollback
# disables it) is enabled again.
function Assert-ExecdTask($Spec, [string]$Xml, [string]$PinnedSid, [string]$Runtime, [bool]$Register, [string]$Switch) {
    $full = "$($Spec.Path)$($Spec.Name)"
    Assert (Test-Path -LiteralPath $Xml) "$Xml is missing: deploy init (step f) writes it"
    if (-not (Test-Path -LiteralPath $Xml)) { return }
    $want = [xml](Get-Content -Raw -LiteralPath $Xml -Encoding Unicode)
    $sid = [string]$want.Task.Principals.Principal.UserId
    $exe = [string]$want.Task.Actions.Exec.Command
    $arguments = [string]$want.Task.Actions.Exec.Arguments
    Assert ($sid -match '^S-1-[0-9-]+$') "$Xml names no numeric principal SID"
    Assert ($sid -eq $PinnedSid) "host_deployment.json pins $PinnedSid for $full, the task XML names $sid"
    $task = Get-TaskOrNull $Spec.Path $Spec.Name
    if (-not (Test-ExecdTask $Spec $task $sid $exe $arguments $Runtime)) {
        $found = if ($task) { "principal $([string]$task.Principal.UserId), action $(@($task.Actions | ForEach-Object { "$($_.Execute) $($_.Arguments)" }) -join '; ')" } else { 'absent' }
        $command = "schtasks /Create /F /TN `"$full`" /XML `"$Xml`" /RU <the account of $sid> /RP *"
        if (-not $Register) {
            Assert $false "the task $full is not the rendered one ($found) - register it once, as Administrator, in an interactive session: $command (or run step p with $Switch); the account must not be an administrator"
            return
        }
        Assert ([Environment]::UserInteractive) "$Switch needs an interactive session: schtasks prompts for the password"
        $account = ([System.Security.Principal.SecurityIdentifier]$sid).Translate([System.Security.Principal.NTAccount]).Value
        Invoke-Change "register $full from $Xml as $account (schtasks prompts for its password; this script never sees it)" {
            & $Schtasks /Create /F /TN $full /XML $Xml /RU $account /RP '*'
            Assert ($LASTEXITCODE -eq 0) "schtasks /Create exit $LASTEXITCODE"
        }
        $task = Get-TaskOrNull $Spec.Path $Spec.Name
        Assert (Test-ExecdTask $Spec $task $sid $exe $arguments $Runtime) "the task $full is still not the rendered one after its registration"
    }
    if ($task -and [string]$task.State -eq 'Disabled') {
        Invoke-Change "enable $full" { Enable-ScheduledTask -TaskPath $Spec.Path -TaskName $Spec.Name | Out-Null }
    }
    Log "task $full - principal $sid, action $exe $arguments, state $(if ($task) { $task.State } else { 'n/a' })"
}

function Step-P-LiveTask {
    # Item A: execd's own state directory, whatever the deployment declares.
    Move-ExecdState
    if (-not $LiveDeclared -and -not $IsolatedDeclared) {
        Log 'deploy.toml declares neither [[live]] nor isolated_service_identity = true: no execd task, execd spawned by stockctl'
        return
    }
    # The principals host_deployment.json pins (re-audit 1c; owner decision 7): each adopted execd holds itself to them.
    $hd = Read-Json (Join-Path $DeployDir 'host_deployment.json')
    $runtime = $RuntimeSid
    $liveSid = ''
    if ($LiveDeclared) {
        $pin = $hd.live_identity
        Assert ($null -ne $pin) 'host_deployment.json pins no live_identity - deploy init (step f) writes it while [[live]] is declared'
        $liveSid = [string]$pin.live_execd_sid
        $runtime = [string]$pin.runtime_sid
        Assert ($runtime -eq $RuntimeSid) "host_deployment.json pins runtime_sid $runtime, this run's -RuntimeSid is $RuntimeSid"
        if ($LiveSamePrincipal) {
            # The same-principal release: the live execd is the runtime's own user - no account of its own to grant, its
            # reads and writes are the runtime's (the ACL pass below holds every input to the runtime's writers).
            Assert ($liveSid -eq $runtime) "host_deployment.json pins live_execd_sid $liveSid beside the same-principal release: it must be the runtime's ($runtime)"
            $liveSid = ''
        }
    }
    # Owner decision 7: the isolated paper execd's account, the one host_deployment.json pins (deploy init refuses any
    # but an account SID while the isolation is declared).
    $paperSid = ''
    if ($IsolatedDeclared) {
        Assert ([bool]$hd.credentials.isolated_service_identity) 'host_deployment.json does not state the isolated service identity deploy.toml declares - run step f'
        $paperPin = $hd.paper_identity
        Assert ($null -ne $paperPin) 'host_deployment.json pins no paper_identity - deploy init (step f) writes it while isolated_service_identity = true'
        if ($paperPin) {
            $paperSid = [string]$paperPin.execd_sid
            Assert ([string]$paperPin.runtime_sid -eq $RuntimeSid) "host_deployment.json pins paper_identity runtime_sid $($paperPin.runtime_sid), this run's -RuntimeSid is $RuntimeSid"
            Assert ($paperSid -like 'S-1-5-21-*' -and $paperSid -ne $runtime -and $paperSid -ne $liveSid) "host_deployment.json pins paper_identity execd_sid ${paperSid}: not an account of its own"
        }
    }
    $shadow = Read-Json (Join-Path $DeployDir 'shadow_config.json')
    $caches = @(@($shadow.live) | ForEach-Object { $_.token_cache_dir } | Where-Object { $_ } | ForEach-Object { ([string]$_).Replace('/', '\') } | Select-Object -Unique)
    # The declared paths, full and with backslashes (item B: every [[paper]] token cache and env file, every [[live]]
    # env file - whatever principal runs the paper execd).
    $declaredPaths = { param($Items, [string]$Key) @(@($Items) | Where-Object { $_ } | ForEach-Object { $_.$Key } | Where-Object { $_ } |
              ForEach-Object { [System.IO.Path]::GetFullPath(([string]$_).Replace('/', '\')).TrimEnd('\') } | Select-Object -Unique) }
    $ctx = [pscustomobject]@{
        LiveSid = $liveSid; Runtime = $runtime; TokenCaches = $caches; PaperSid = $paperSid; SamePrincipal = [bool]$LiveSamePrincipal
        PaperCaches = @(& $declaredPaths $shadow.paper 'token_cache_dir'); PaperEnvs = @(& $declaredPaths $shadow.paper 'env_file')
        LiveEnvs = @(& $declaredPaths $shadow.live 'env_file'); Secrets = @()
        # Item E: the canonical lake the live execd reads (shadow_config.json lake_root), and its other entries before.
        LakeRoot = [System.IO.Path]::GetFullPath(([string]$shadow.lake_root).Replace('/', '\')).TrimEnd('\'); LakeBefore = $null
        # Item A: the paper contests' lakes an isolated paper execd reads beside it, and their other entries before.
        PaperLakes = @(& $declaredPaths $shadow.paper 'contest_lake_root'); PaperLakeBefore = $null
    }
    # Each adopted execd's own state directory - its task's working directory (Task Scheduler refuses a task whose
    # directory does not exist) and where it writes execution.sqlite, its status file and logs\. Before re-audit 1a every
    # account could write all of C:\stock (Authenticated Users modify, inherited from C:\); Set-StockAcl gives each account
    # modify there and on its token caches, read where it reads, and nothing else.
    $ownDirs = @()
    if ($liveSid -or $LiveSamePrincipal) { $ownDirs += $LiveExecdState }
    if ($paperSid) { $ownDirs += $PaperExecdState }
    foreach ($dir in $ownDirs) {
        if (-not (Test-Path -LiteralPath $dir)) {
            Invoke-Change "create $dir" { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
        }
    }
    # M4: what this release's files name and step e did not save, before the first icacls.
    Save-AclBackup 'p'
    Set-StockAcl $ctx
    Assert-StockAcl $ctx
    if ($LiveSamePrincipal) {
        # stockctl spawns the live execd: a task left from an isolated release would start a second one as another
        # account - disabled. Its env files, read through their security descriptors only (never opened), are told.
        $stale = Get-TaskOrNull $TaskLiveExecd.Path $TaskLiveExecd.Name
        if ($stale -and [string]$stale.State -ne 'Disabled') {
            Invoke-Change "disable $($TaskLiveExecd.Path)$($TaskLiveExecd.Name) (the same-principal release: stockctl spawns the live execd)" {
                Disable-ScheduledTask -TaskPath $TaskLiveExecd.Path -TaskName $TaskLiveExecd.Name | Out-Null
            }
        }
        Set-LiveEnvFilesSamePrincipal $ctx
    } elseif ($LiveDeclared) { Assert-ExecdTask $TaskLiveExecd $LiveTaskXml $liveSid $runtime ([bool]$RegisterLiveTask) '-RegisterLiveTask' }
    if ($IsolatedDeclared) { Assert-ExecdTask $TaskPaperExecd $PaperTaskXml $paperSid $runtime ([bool]$RegisterPaperTask) '-RegisterPaperTask' }
}

function Step-O-Packages {
    Assert (@(Get-StackProcesses).Count -eq 0) 'a runner/desk process is up (step c): the registry is written only while the platform is stopped'
    $wd = Get-TaskOrNull $TaskWatchdog.Path $TaskWatchdog.Name
    Assert ($wd -and $wd.State -eq 'Disabled') 'the watchdog is not disabled (step b)'
    $st = Get-DeployState
    $release = if ($st.commit) { [string]$st.commit } else { (Invoke-Native 'git' @('-C', $Repo, 'rev-parse', 'HEAD')).Text.Trim() }
    $retire = @($RetireNames)
    $targets = @(Resolve-PackageTargets $PackageNames $retire $Repo)
    Log ("  set {0}; retire {1}; release {2}" -f (($targets | ForEach-Object { $_.Target }) -join ' '),
         $(if ($retire.Count) { $retire -join ' ' } else { '(none)' }), $release)

    # 1. every package is the release's, byte for byte
    foreach ($t in $targets) {
        Assert (Test-Path -LiteralPath $t.Source) "missing $($t.Source)"
        Assert ((Invoke-Native 'git' @('-C', $Repo, 'diff', '--quiet', $release, '--', $t.Rel)).ExitCode -eq 0) "$($t.Rel) in $Repo differs from the release $release"
        $dirty = (Invoke-Native 'git' @('-c', 'core.fsmonitor=false', '-C', $Repo, 'status', '--porcelain', '--untracked-files=all', '--', $t.Rel)).Text.Trim()
        Assert ($dirty -eq '') "$($t.Rel) has uncommitted changes in ${Repo}: $dirty"
    }
    # ... and so is the setup packages' capital priority table deploy init pins into the shadow config (deploy.rs
    # setup_priority: paths.setup_priority, else the repository's), when deploy.toml names no other
    $priorityRel = 'strategies/capital/setup_priority.v1.json'
    if ([System.IO.File]::ReadAllText($OperatorToml, [System.Text.Encoding]::UTF8) -notmatch '(?m)^[ \t]*setup_priority[ \t]*=') {
        Assert ((Invoke-Native 'git' @('-C', $Repo, 'diff', '--quiet', $release, '--', $priorityRel)).ExitCode -eq 0) "$priorityRel in $Repo differs from the release $release"
        $dirty = (Invoke-Native 'git' @('-c', 'core.fsmonitor=false', '-C', $Repo, 'status', '--porcelain', '--untracked-files=all', '--', $priorityRel)).Text.Trim()
        Assert ($dirty -eq '') "$priorityRel has uncommitted changes in ${Repo}: $dirty"
    }

    # 2. deploy.toml names the set and states what it binds (package-set.ps1 Edit-PackageSetOperatorText: every check
    #    before the write) and the trial's ledger label as the lake holds it now (Set-ShadowLedgerLabel), and deploy
    #    init rehearses it - a refusal stops before the live registry. Run again whenever this run's last passing
    #    deploy init was over other bytes: a refused init leaves the edited file behind, and the next run must not take
    #    it as rehearsed.
    $text = [System.IO.File]::ReadAllText($OperatorToml, [System.Text.Encoding]::UTF8)
    $edit = Edit-PackageSetOperatorText -Text $text -Targets $targets -Retire $retire -Derivable (Get-DerivedVocabulary $Repo $release) `
        -Templates (Get-CapabilityTemplates) -NoReconcile:$NoCapabilityReconcile
    foreach ($line in $edit.Report) { Log "  $line" }
    $edited = Set-ShadowLedgerLabel $edit.Text
    $changed = $edited -cne $text
    if ($changed) {
        Invoke-Change "edit $OperatorToml (the package set, its capability tables and the ledger label, above)" { Write-Utf8 $OperatorToml $edited }
    }
    $sha = Get-TextSha $edited
    $init = $st.package_init
    if ($changed -or -not $init -or [string]$init.operator_sha -ne $sha) {
        Invoke-DeployInit 'deploy-init-package.txt' @($targets | ForEach-Object { $_.Target }) $retire
        if (-not $WhatIfPreference) {
            Set-DeployState 'package_init' ([pscustomobject]@{ operator_sha = $sha; members = $edit.Members; at = (Get-Date).ToString('s') })
        }
    } else {
        Log "  deploy.toml names the set and this run's deploy init passed over these bytes (sha256 $sha)"
    }

    # 3. the databases at this release's generations: a first boot without the runner when they are not
    $gen = Get-Generations
    $want = Get-ReleaseGenerations
    if (@($StateDbs.Keys | Where-Object { $gen[$_] -ne $want[$_] }).Count -gt 0) {
        Log ("  generations runtime {0} / execution {1}, the release's {2} / {3}: a first boot migrates them" -f
             $gen['runtime.sqlite'], $gen['execution.sqlite'], $want['runtime.sqlite'], $want['execution.sqlite'])
        Invoke-FirstBoot
        if ($WhatIfPreference) {
            Log ("WHATIF: the handovers are read after the first boot (stockctl packages reads generation {0} only); then one register of the new packages, the open candidates of a re-versioned strategy with no open lot superseded, and one activate: the set ACTIVE, {1} RETIRED, every other member as it is" -f
                 $want['runtime.sqlite'], $(if ($retire.Count) { $retire -join ', ' } else { 'none' }))
            return
        }
    }

    # 4. the registry, one revision (package-set.ps1 Invoke-PackageSetRegistry)
    $r = Invoke-PackageSetRegistry $Ctl ($State.Replace('\', '/')) $targets $retire
    if ($r -and -not $WhatIfPreference) {
        Set-DeployState 'packages' ([pscustomobject]@{ previous_revision = $r.Previous; revision = $r.Revision; members = $r.Members })
    }

    # 5. the ledger's fill restatements (owner 2026-10-27, runtime generation 30): each fill the release's file names,
    #    taken at a wrong price, set to the broker's price and fee - the account replayed, its later closes corrected
    #    (stockctl paper restate-fill, one transaction). The file is the release's bytes. A fill already restated is
    #    UNCHANGED, so a resumed o writes nothing again. A refusal writes nothing and is a WARNING, never a stop: the
    #    ledger stays as it was and the runner boots on it (the US daily loss limit then measures from the uncorrected
    #    close - see the log line).
    $restateRel = 'scripts/ops/deploy/fill-restatements.v1.json'
    $restateFile = Join-Path $Repo $restateRel
    if (Test-Path -LiteralPath $restateFile -PathType Leaf) {
        Assert ((Invoke-Native 'git' @('-C', $Repo, 'diff', '--quiet', $release, '--', $restateRel)).ExitCode -eq 0) "$restateRel in $Repo differs from the release $release"
        Invoke-Change "stockctl paper restate-fill $restateRel" {
            $rr = Invoke-Native $Ctl @('paper', 'restate-fill', ($State.Replace('\', '/')), '--file', $restateFile) (Join-Path $Work 'restate-fill.json')
            $doc = $null
            try { $doc = $rr.Text | ConvertFrom-Json } catch { }
            if ($rr.ExitCode -eq 0 -and $doc -and $doc.ok -eq $true) {
                foreach ($f in @($doc.fills)) {
                    Log ("  restate-fill {0} {1}: {2}, price {3} -> {4}, realized {5}, closes {6}" -f $f.account_id, $f.fill_id,
                         $f.outcome, $f.price_before, $f.price_after, $f.realized_change, $(if (@($f.closes).Count) { (@($f.closes)) -join ' ' } else { 'none' }))
                }
            } else {
                Log ("  WARNING restate-fill exit {0}: {1} - nothing written, the ledger stays as it was" -f $rr.ExitCode, $rr.Text)
            }
        }
    }

    # 6. the recorded closes' corrections (owner 2026-10-28 08:1x KST, runtime generation 31): each close the release's
    #    file names - its recorded account_day row must still say the file's original, scale included - gets one
    #    account_day_restatement row (stockctl paper restate-day, one transaction); the row itself stays as recorded.
    #    The file is the release's bytes. A close already corrected so is UNCHANGED, so a resumed o writes nothing again.
    #    A refusal writes nothing and is a WARNING, never a stop: the desk's P&L then shows the recorded close.
    $dayRel = 'scripts/ops/deploy/account-day-restatements.v1.json'
    $dayFile = Join-Path $Repo $dayRel
    if (Test-Path -LiteralPath $dayFile -PathType Leaf) {
        Assert ((Invoke-Native 'git' @('-C', $Repo, 'diff', '--quiet', $release, '--', $dayRel)).ExitCode -eq 0) "$dayRel in $Repo differs from the release $release"
        Invoke-Change "stockctl paper restate-day $dayRel" {
            $rd = Invoke-Native $Ctl @('paper', 'restate-day', ($State.Replace('\', '/')), '--file', $dayFile) (Join-Path $Work 'restate-day.json')
            $doc = $null
            try { $doc = $rd.Text | ConvertFrom-Json } catch { }
            if ($rd.ExitCode -eq 0 -and $doc -and $doc.ok -eq $true) {
                foreach ($d in @($doc.days)) {
                    Log ("  restate-day {0} {1} {2}: {3} #{4}, total {5} -> {6}" -f $d.account_id, $d.market, $d.session,
                         $d.outcome, $d.restatement_no, $d.total_before, $d.total_after)
                }
            } else {
                Log ("  WARNING restate-day exit {0}: {1} - nothing written, the recorded closes stay as they were" -f $rd.ExitCode, $rd.Text)
            }
        }
    }
}

# Step v (FIX-1025 B7): VACUUM each state database right after o's first boot migrated it - generation 29 frees the
# tape and journal tables' pages (2026-10-25 copy of the installed runtime.sqlite: 8.35 GB, 1,993,477 free pages;
# VACUUM 4.4 s to 179 MB) and SQLite gives none of them back by itself. state_db.py compact refuses a file any
# other process holds open (Windows share mode: an idle reader counts; it waits 120 s, then names the holders) and
# checks the generation and quick_check after; nothing is changed when it refuses. Run again over a compact file it
# only rewrites the live pages (seconds).
function Step-V-Compact {
    # o's first boot exits just before the next step checks (see Step-H-Start): wait up to 60 s for it.
    $deadline = (Get-Date).AddSeconds(60)
    while (@(Get-StackProcesses | Where-Object { -not $_.DataJob }).Count -gt 0 -and (Get-Date) -lt $deadline) { Start-Sleep -Seconds 2 }
    $left = @(Get-StackProcesses | Where-Object { -not $_.DataJob })
    Assert ($left.Count -eq 0) ("a runner/desk process is up (after 60 s): " + (($left | ForEach-Object { "$($_.Name) pid $($_.Pid)" }) -join ', ') + " - stop it, then run v again")
    foreach ($name in $StateDbs.Keys) {
        $path = Get-StateDbPath $name
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { Log "  $name absent at $path - nothing to compact"; continue }
        Invoke-Change "state_db.py compact $path (checkpoint, VACUUM, checkpoint, quick_check)" {
            $r = Invoke-Native $VenvPy @($StateDbPy, 'compact', '--db', $path) (Join-Path $Work "compact-$name.json")
            $doc = $null
            try { $doc = $r.Text | ConvertFrom-Json } catch { }
            if ($r.ExitCode -ne 0 -or -not $doc) { Fail "compact $name exit $($r.ExitCode): $($r.Text)" }
            Log ("  {0}: {1:N0} -> {2:N0} bytes (-wal {3:N0} before), free pages {4:N0} -> {5:N0}, generation {6}" -f
                 $name, [int64]$doc.bytes_before, [int64]$doc.bytes_after, [int64]$doc.wal_bytes_before,
                 [int64]$doc.freelist_pages_before, [int64]$doc.freelist_pages_after, $doc.user_version)
            Log ("  {0}: checkpoint {1} s, vacuum_seconds {2} s, closing checkpoint {3} s, quick_check {4} in {5} s; {6} s in all (waited {7} s for sole access)" -f
                 $name, $doc.checkpoint_seconds, $doc.vacuum_seconds, $doc.checkpoint_after_seconds, $doc.quick_check,
                 $doc.quick_check_seconds, $doc.seconds, $doc.waited_seconds)
        }
    }
}

function Step-H-Start {
    # Step o's first boot exits just before h checks: 2026-10-20 20:42:51 (stamp 20261020g) h refused 2 s after
    # o finished with nothing left up a minute later. Wait up to 60 s for those processes to be gone.
    $deadline = (Get-Date).AddSeconds(60)
    while (@(Get-StackProcesses | Where-Object { -not $_.DataJob }).Count -gt 0 -and (Get-Date) -lt $deadline) { Start-Sleep -Seconds 2 }
    $left = @(Get-StackProcesses | Where-Object { -not $_.DataJob })
    Assert ($left.Count -eq 0) ("a runner/desk process is already up (after 60 s): " + (($left | ForEach-Object { "$($_.Name) pid $($_.Pid)" }) -join ', '))
    Assert-ExecdStateMoved
    # Owner decision 7: stockctl runs the isolated paper execd's task where it would spawn execd, and a task that does
    # not run refuses the boot (PAPER_EXECD_TASK_RUN_FAILED) - say so before the start (step p checks and registers it).
    if ($IsolatedDeclared) {
        $paperTask = Get-TaskOrNull $TaskPaperExecd.Path $TaskPaperExecd.Name
        Assert ($null -ne $paperTask -and [string]$paperTask.State -ne 'Disabled') "the isolated paper execd's task $($TaskPaperExecd.Path)$($TaskPaperExecd.Name) is $(if ($paperTask) { $paperTask.State } else { 'not registered' }) - run step p (-RegisterPaperTask) first"
    }
    # Its stderr goes to its own rotated files (logs\paper-execd.log in its state directory), not the stack log.
    $paperLog = Join-Path $PaperExecdState 'logs\paper-execd.log'
    $paperOffset = if ($IsolatedDeclared -and (Test-Path -LiteralPath $paperLog)) { (Get-Item -LiteralPath $paperLog).Length } else { 0 }
    $hd = Read-Json (Join-Path $DeployDir 'host_deployment.json')
    $st = Get-DeployState
    if ($st.bundle) { Assert (([string]$hd.release_bundle).Replace('\', '/') -eq [string]$st.bundle) 'host_deployment.json does not name the bundle step f wrote' }
    $gen = Get-Generations
    Log ("generations before start: runtime {0}, execution {1}" -f $gen['runtime.sqlite'], $gen['execution.sqlite'])
    Assert-NoLegacyInterpreters 'step h'
    $stackLog = Get-StackLogPath
    $offset = if (Test-Path -LiteralPath $stackLog) { (Get-Item -LiteralPath $stackLog).Length } else { 0 }
    $errOffset = if (Test-Path -LiteralPath $StackErrLog) { (Get-Item -LiteralPath $StackErrLog).Length } else { 0 }
    Log "stack log: $stackLog (offset $offset); launcher log $StackErrLog (offset $errOffset)"
    $t0ns = [int64]([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()) * 1000000
    $started = Get-Date
    Invoke-Change "schtasks /run /tn `"$TaskRunner`"" {
        $r = Invoke-Native $Schtasks @('/run', '/tn', $TaskRunner)
        Assert ($r.ExitCode -eq 0) "schtasks /run failed: $($r.Text)"
        # A rollback starts the previous release only after this (Invoke-Rollback 7).
        Set-DeployState 'runner_started' $true
    }
    if ($WhatIfPreference) { return }
    $deadline = $started.AddMilliseconds($StartTimeoutMs + 180000)
    $serving = $false
    $lastNote = ''
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Seconds 10
        $h = Get-Health
        if (-not $h) { continue }
        $sup = $h.documents.stockctl
        $fresh = $sup -and ([int64]$sup.started_at_ns -ge ($t0ns - 5000000000))
        if (-not $fresh) {
            if (((Get-Date) - $started).TotalSeconds -gt 180 -and @(Get-StackProcesses).Count -eq 0) { Fail "no stockctl process 3 minutes after schtasks /run (see $StackErrLog and $stackLog)" }
            continue
        }
        $rt = $h.documents.'stock-runtime'.snapshot
        $ex = $h.documents.'stock-execd'.snapshot
        $note = "phase=$($sup.phase) runtime=$($rt.lifecycle_state)/$($rt.host_safety_verified)/$($rt.fault) execd=$($ex.lifecycle_state)/$($ex.host_safety_verified)/$($ex.fault) ok=$($h.ok)"
        if ($note -ne $lastNote) { Log ("  +{0:n0} s {1}" -f ((Get-Date) - $started).TotalSeconds, $note); $lastNote = $note }
        if ($sup.phase -in @('FAILED', 'STOPPED', 'STOPPING')) { Fail "stockctl phase $($sup.phase): $($sup.fault)" }
        if (Test-CoreServing $h) { $serving = $true; break }
    }
    Assert $serving ("not SERVING within {0} s; last: {1}" -f (($StartTimeoutMs + 180000) / 1000), $lastNote)
    Log ("SERVING after {0:n0} s" -f ((Get-Date) - $started).TotalSeconds)
    # Whole-stack green (`ok`) also needs the collector IDLE/STREAMING and the account reader SYNCED;
    # those depend on KIS/Toss answering, so they are waited for (3 min) and reported, not fatal.
    for ($i = 0; $i -lt 18; $i++) {
        $h = Get-Health
        if ($h -and $h.ok -eq $true) { break }
        Start-Sleep -Seconds 10
    }
    if (-not ($h -and $h.ok -eq $true)) { Log "WARNING: core SERVING but stockctl health ok=false (collector / account reader):`n$(Get-HealthRows)" }
    $segment = Read-StackLogSince $stackLog $offset $started
    $text = $segment.Text
    $read = @($segment.Read)
    if ($stackLog -ne $StackErrLog) {
        # The launcher's stack.err.log too: runner-start.cmd's markers and stockctl's final error land there, and a
        # line the [log] pipe could not take goes to the original stderr instead (log_capture.rs "What is never lost").
        if (Test-Path -LiteralPath $StackErrLog) { $text += Read-LogFrom $StackErrLog $errOffset }
        $read += ('{0} from byte {1}' -f $StackErrLog, $errOffset)
    }
    if ($IsolatedDeclared) {
        # The adopted paper execd's HOST_OPEN_STAGE lines are in its own log (owner decision 7).
        $paperSegment = Read-StackLogSince $paperLog $paperOffset $started
        $text += $paperSegment.Text
        $read += @($paperSegment.Read)
    }
    $where = $read -join '; '
    Log "stack log read: $where"
    $stages = @($text -split "`n" | Where-Object { $_ -match '"event":"(HOST_OPEN_STAGE|SHADOW_BOOT_STAGE|SHADOW_RUNNER_BOOTED|SHADOW_BOOT_REFUSED|HOST_COMPOSITION_REFUSED|HOST_INTEGRITY_CHECK)"' })
    foreach ($l in $stages) { Log "  $($l.Trim())" }
    foreach ($svc in @('STOCK_RUNTIME', 'STOCK_EXECD')) {
        Assert (@($stages | Where-Object { $_ -match "`"service`":`"$svc`"" -and $_ -match '"stage":"host_migrate"' }).Count -ge 1) "no HOST_OPEN_STAGE host_migrate line for $svc in $where (the runner is serving - see the log, then -Step i,j,k,m,n,l)"
    }
    Assert (@($stages | Where-Object { $_ -match 'SHADOW_RUNNER_BOOTED' }).Count -ge 1) "no SHADOW_RUNNER_BOOTED line in $where"
    Assert (@($stages | Where-Object { $_ -match 'SHADOW_BOOT_REFUSED|HOST_COMPOSITION_REFUSED' }).Count -eq 0) "a boot refusal was logged in $where"
    $gen = Get-Generations
    Log ("generations after start: runtime {0}, execution {1}" -f $gen['runtime.sqlite'], $gen['execution.sqlite'])
    $release = Get-ReleaseGenerations
    foreach ($name in $StateDbs.Keys) { Assert ($gen[$name] -eq $release[$name]) "$name is at generation $($gen[$name]), expected the release's $($release[$name])" }
    Log (Get-HealthRows)
}

function Step-I-DeskData {
    $h = Get-Health
    Assert (Test-CoreServing $h) 'the runner is not serving (step h)'
    $snapshot = Join-Path $Repo 'data\observe\surface_snapshot.json'
    Assert (Test-Path -LiteralPath $snapshot) "missing $snapshot (the seed's input)"
    $dataJob = Join-Path $Bin 'data-job.cmd'
    $started = Get-Date
    Invoke-Change 'data-job.cmd desk_sections_seed' {
        $r = Invoke-Native $CmdExe @('/c', $dataJob, 'desk_sections_seed') (Join-Path $Work 'desk_sections_seed.txt')
        Log "  seed exit=$($r.ExitCode): $(($r.Lines | Select-Object -Last 3) -join ' | ')"
        Assert ($r.ExitCode -eq 0) 'desk_sections_seed failed'
    }
    Log ("seed {0:n0} s" -f ((Get-Date) - $started).TotalSeconds)
    $started = Get-Date
    Invoke-Change 'data-job.cmd desk_sections (first run)' {
        $r = Invoke-Native $CmdExe @('/c', $dataJob, 'desk_sections', '--env-file', "$Repo\env\trade.env", '--runtime-state', 'C:\stock\state', '--shadow-config', 'C:\stock\deploy\shadow_config.json') (Join-Path $Work 'desk_sections_first.txt')
        Log "  desk_sections exit=$($r.ExitCode): $(($r.Lines | Select-Object -Last 3) -join ' | ')"
        Assert ($r.ExitCode -eq 0) 'desk_sections first run failed'
    }
    Log ("desk_sections first run {0:n0} s" -f ((Get-Date) - $started).TotalSeconds)
    $started = Get-Date
    Invoke-Change 'desk-collect.cmd (first run)' {
        $r = Invoke-Native $CmdExe @('/c', $DeskCollectCmd) (Join-Path $Work 'desk_collect_first.txt')
        Log "  desk_collect exit=$($r.ExitCode)"
        Assert ($r.ExitCode -eq 0) 'desk_collect first run failed (C:\stock\logs\desk-collect.err.log)'
    }
    Log ("desk_collect first run {0:n0} s" -f ((Get-Date) - $started).TotalSeconds)
    Set-DeskDataTask $TaskDeskSections $DeskSectionsArgs $DeskSectionsMinutes 'Desk data job desk_sections - the slower Python axes (no trading authority), 2026-10-05 redeploy, 15 minutes 2026-10-14'
    Set-DeskDataTask $TaskDeskCollect $DeskCollectCmd $DeskCollectMinutes 'Desk collection in Rust - network and fast market-data axes (no trading authority), 2026-10-14'
    $sr = Get-TaskOrNull $TaskSurfaceRefresh.Path $TaskSurfaceRefresh.Name
    if ($sr) {
        Assert (Test-Path -LiteralPath (Join-Path $ArchiveDir 'task-surface_refresh.xml')) 'surface_refresh task XML is not archived (step e)'
        Invoke-Change "delete task $($TaskSurfaceRefresh.Name)" {
            Unregister-ScheduledTask -TaskPath $TaskSurfaceRefresh.Path -TaskName $TaskSurfaceRefresh.Name -Confirm:$false
        }
        if (-not $WhatIfPreference) { Assert ($null -eq (Get-TaskOrNull $TaskSurfaceRefresh.Path $TaskSurfaceRefresh.Name)) 'surface_refresh task still exists' }
    }
    Log 'desk data: seeded, desk_sections and desk_collect scheduled, surface_refresh removed'
}

# A desk data task as this release runs it, through the launcher every $Minutes: registered when absent; its action
# and repetition rewritten when they differ (2026-10-14: desk_sections 2 -> 15 minutes and --env-file); enabled
# again when step b turned it off. The rollback re-registers the archived XML.
function Set-DeskDataTask($Task, [string]$Argument, [int]$Minutes, [string]$Description) {
    $want = "PT$($Minutes)M"
    # Not $action: Invoke-Change's own parameter $Action (a scriptblock) would shadow it inside the block (10-19 step i).
    $taskAction = New-ScheduledTaskAction -Execute $Launcher -Argument $Argument
    $trigger = New-ScheduledTaskTrigger -Daily -At ([datetime]'2026-10-05T00:00:00')
    $repeat = New-ScheduledTaskTrigger -Once -At ([datetime]'2026-10-05T00:00:00') -RepetitionInterval (New-TimeSpan -Minutes $Minutes) -RepetitionDuration (New-TimeSpan -Hours 23 -Minutes 59)
    $trigger.Repetition = $repeat.Repetition
    $existing = Get-TaskOrNull $Task.Path $Task.Name
    if ($existing) {
        $same = $existing.Actions[0].Execute -eq $Launcher -and $existing.Actions[0].Arguments -eq $Argument -and $existing.Triggers[0].Repetition.Interval -eq $want
        if ($same) {
            Log "task $($Task.Name) already registered ($($existing.State))"
        } else {
            Invoke-Change "rewrite $($Task.Name): every $Minutes min, $Argument (was every $($existing.Triggers[0].Repetition.Interval), $($existing.Actions[0].Arguments))" {
                Set-ScheduledTask -TaskPath $Task.Path -TaskName $Task.Name -Action $taskAction -Trigger $trigger | Out-Null
            }
        }
        if ($existing.State -eq 'Disabled') {
            Invoke-Change "enable $($Task.Name) (off since step b)" {
                Enable-ScheduledTask -TaskPath $Task.Path -TaskName $Task.Name | Out-Null
            }
        }
    } else {
        Invoke-Change "register task $($Task.Path)$($Task.Name)" {
            $settings = New-ScheduledTaskSettingsSet -MultipleInstances IgnoreNew -ExecutionTimeLimit (New-TimeSpan -Minutes 10) -StartWhenAvailable
            $user = (New-Object System.Security.Principal.SecurityIdentifier($RuntimeSid)).Translate([System.Security.Principal.NTAccount]).Value
            $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive
            Register-ScheduledTask -TaskPath $Task.Path -TaskName $Task.Name -Action $taskAction -Trigger $trigger `
                -Settings $settings -Principal $principal -Description $Description | Out-Null
        }
    }
    if (-not $WhatIfPreference) {
        $t = Get-ScheduledTask -TaskPath $Task.Path -TaskName $Task.Name
        Log "  task action: $($t.Actions[0].Execute) $($t.Actions[0].Arguments) every $($t.Triggers[0].Repetition.Interval)"
        Assert ($t.Actions[0].Execute -eq $Launcher) "task executes $($t.Actions[0].Execute)"
        Assert ($t.Actions[0].Arguments -eq $Argument) "task arguments differ: $($t.Actions[0].Arguments)"
        Assert ($t.Triggers[0].Repetition.Interval -eq $want) "task repetition $($t.Triggers[0].Repetition.Interval)"
        Assert ($t.Settings.ExecutionTimeLimit -eq 'PT10M') "task limit $($t.Settings.ExecutionTimeLimit)"
        Assert ([string]$t.Settings.MultipleInstances -eq 'IgnoreNew') "task multiple instances $($t.Settings.MultipleInstances)"
        Assert (@('Ready', 'Running') -contains [string]$t.State) "task state $($t.State)"
    }
}

function Start-Desk {
    Invoke-Change 'start desk-serve.cmd (headless)' {
        Start-Process -FilePath $Conhost -ArgumentList '--headless', 'cmd.exe', '/c', 'C:\stock\bin\desk-serve.cmd' -WindowStyle Hidden
    }
    if ($WhatIfPreference) { return }
    # 900 s: the desk's first answer took 171 s (10-26), 269 s (10-27 a) and 427 s (10-27 b, under memory
    # pressure) - install 20261027b aborted in step j at 300 s with the desk still warming.
    $started = Get-Date
    while (((Get-Date) - $started).TotalSeconds -lt 900) {
        Start-Sleep -Seconds 5
        try {
            $r = Invoke-WebRequest $DeskHealthUrl -UseBasicParsing -TimeoutSec 10
            if ($r.StatusCode -eq 200) {
                $body = [string]$r.Content
                Log ("desk 9120 up after {0:n0} s: {1}" -f ((Get-Date) - $started).TotalSeconds, $body.Substring(0, [Math]::Min(300, $body.Length)))
                return
            }
        } catch { }
    }
    Fail 'desk 127.0.0.1:9120/api/v1/health did not answer 200 within 900 s'
}

function Step-J-Desk {
    Assert (@(Get-DeskServeProcesses).Count -eq 0) 'a desk serve process is already running'
    Assert ((Get-Sha $DeskExe) -eq (Get-Sha (Join-Path $Bin 'stock-surface.exe'))) 'desk copy differs from bin\stock-surface.exe'
    Start-Desk
    if (-not $WhatIfPreference) {
        $p = @(Get-DeskServeProcesses)
        Assert ($p.Count -ge 1 -and $p[0].ExecutablePath -eq $DeskExe) "desk serve runs $($p[0].ExecutablePath)"
    }
    # desk_sections and desk_collect back on as they were before b: the install phase runs no i (in the Shadow phase
    # i turned them on).
    foreach ($d in @(@{ Task = $TaskDeskSections; Key = 'desk_sections_state' }, @{ Task = $TaskDeskCollect; Key = 'desk_collect_state' },
                     @{ Task = $TaskReportWorker; Key = 'report_worker_state' })) {
        $before = [string](Get-DeployState).($d.Key)
        $task = Get-TaskOrNull $d.Task.Path $d.Task.Name
        if ($task -and [string]$task.State -eq 'Disabled' -and $before -and $before -ne 'Disabled') {
            Invoke-Change "enable $($d.Task.Name) (it was $before before step b)" {
                Enable-ScheduledTask -TaskPath $d.Task.Path -TaskName $d.Task.Name | Out-Null
            }
        }
    }
}

function Step-K-WatchdogOn {
    Assert ((Get-Sha (Join-Path $Bin 'stack-watchdog.ps1')) -eq (Get-Sha $NewWatchdog)) 'installed watchdog is not this release'
    $h = Get-Health
    if (-not (Test-CoreServing $h)) {
        # The install phase: the watchdog brings the desk back and leaves a runner the operator STOPPED alone
        # (stack-watchdog.ps1); over any other phase it could start one.
        $line = ((Get-HealthRows) -split "`n" | Where-Object { $_ -match '^stockctl\.json' } | Select-Object -First 1)
        Assert ($line -match 'phase=STOPPED\b') "the runner is neither serving nor STOPPED - the watchdog could start it: $line"
        Log "runner STOPPED - the watchdog leaves it alone: $line"
    }
    $before = if (Test-Path (Join-Path $Logs 'watchdog.log')) { (Get-Item (Join-Path $Logs 'watchdog.log')).Length } else { 0 }
    Invoke-Change "enable $($TaskWatchdog.Name) and run it once" {
        Enable-ScheduledTask -TaskPath $TaskWatchdog.Path -TaskName $TaskWatchdog.Name | Out-Null
        Start-ScheduledTask -TaskPath $TaskWatchdog.Path -TaskName $TaskWatchdog.Name
    }
    if ($WhatIfPreference) { return }
    Start-Sleep -Seconds 5
    [void](Wait-TaskIdle $TaskWatchdog.Path $TaskWatchdog.Name 180)
    $t = Get-TaskOrNull $TaskWatchdog.Path $TaskWatchdog.Name
    Assert ($t.State -eq 'Ready') "watchdog task state $($t.State)"
    $info = Get-ScheduledTaskInfo -TaskPath $TaskWatchdog.Path -TaskName $TaskWatchdog.Name
    $new = if (Test-Path (Join-Path $Logs 'watchdog.log')) { Read-LogFrom (Join-Path $Logs 'watchdog.log') $before } else { '' }
    Log "watchdog run result $($info.LastTaskResult); new log lines: $($new.Trim())"
    Assert (-not ($new -match 'restart runner|restart desk')) 'the watchdog restarted something right after the deploy'
}

function Step-M-ShadowInputs {
    Assert (Test-CoreServing (Get-Health)) 'the runner is not serving (step h) - these tasks feed it'
    $enabled = @((Get-DeployState).shadow_tasks_enabled | Where-Object { $_ })
    $found = Get-ShadowInputTasks
    foreach ($phase in $found.Keys) {
        $hits = @($found[$phase])
        Assert ($hits.Count -eq 1) ("--phase {0}: {1} task(s) under \STOCK\ ({2})" -f $phase, $hits.Count, (($hits | ForEach-Object { $_.TaskName }) -join ', '))
        if ($hits.Count -ne 1) { continue }
        $task = $hits[0]
        if ($task.State -eq 'Disabled') {
            Invoke-Change "enable $($task.TaskName) (--phase $phase)" { Enable-ScheduledTask -TaskPath $task.TaskPath -TaskName $task.TaskName | Out-Null }
            if ($enabled -notcontains $task.TaskName) { $enabled += $task.TaskName }
        } else {
            Log "  $($task.TaskName) (--phase $phase) is already $($task.State)"
        }
        if (-not $WhatIfPreference) {
            $now = (Get-ScheduledTask -TaskPath $task.TaskPath -TaskName $task.TaskName).State
            Assert (@('Ready', 'Running') -contains [string]$now) "$($task.TaskName) is $now after enabling"
            Log "  $($task.TaskName): $now - $($task.Actions[0].Execute) $($task.Actions[0].Arguments)"
        }
    }
    Set-DeployState 'shadow_tasks_enabled' $enabled
}

function Step-N-LogonRunner {
    Assert (Test-CoreServing (Get-Health)) 'the runner is not serving (step h) - the logon line would start a release that has not served'
    $s = Get-StackBootState
    Log "stack-boot.cmd: $($s.State) - $($s.Why)"
    if ($s.State -eq 'RESTORED') { return }
    Assert ($s.State -eq 'HELD') "stack-boot.cmd is not the held form of $StackBootBackup - merge by hand"
    if ($s.State -ne 'HELD') { return }
    $keep = Join-Path $Work 'stack-boot.cmd.held'
    [void](Copy-Verified $StackBoot $keep)
    [void](Copy-Verified $StackBootBackup $StackBoot)
    Set-DeployState 'stack_boot_held' $keep
    if (-not $WhatIfPreference) {
        $after = Get-StackBootState
        Assert ($after.State -eq 'RESTORED') "stack-boot.cmd after the restore: $($after.State) - $($after.Why)"
    }
    Log "stack-boot.cmd: runner line restored (the held file kept as $keep)"
}

function Register-G4Tasks {
    # DESK-1101 P0-5 (owner 2026-11-01): the desk's AI tasks (register-g4-tasks.ps1 owns them) are registered by the
    # install, elevated as this run is, so a new task no longer waits for a hand run - in step l, after the stack is up
    # (audit 11-01: registered in f, the hourly report worker started under stock-launch before o, which then refused
    # 'a runner/desk process is up'), reading the binaries and wrappers f installed. Only these keys; the others keep
    # their runbook. All its output streams are logged (Write-Host is stream 6, which 2>&1 missed). A refusal or an error
    # is logged and recorded (deploy-state g4_tasks, step l prints it) and does not undo the install.
    $g4Register = Join-Path $Repo 'scripts\ops\deploy\register-g4-tasks.ps1'
    if (Test-Path -LiteralPath $g4Register) {
        Invoke-Change "register the desk AI tasks ($g4Register -Apply -Only $($G4InstallKeys -join ','))" {
            $g4State = 'ok'
            try {
                $global:LASTEXITCODE = 0
                $out = & $g4Register -Apply -Only $G4InstallKeys -Repo $Repo -Bin $Bin *>&1 | Out-String
                Log ("g4 tasks: " + $out.Trim())
                if ($LASTEXITCODE -ne 0) { $g4State = "refused (exit $LASTEXITCODE) - see the g4 tasks lines above" }
            } catch {
                $g4State = "failed: $($_.Exception.Message)"
            }
            if ($g4State -ne 'ok') { Log "WARN G4 TASKS NOT REGISTERED: $g4State" }
            Set-DeployState 'g4_tasks' $g4State
        }
    }
    # The report worker is the install's own task (registered here): it runs enabled. Step b's record of
    # its state before can say Disabled when an install was ended between b and j (11-02 00:37 after the
    # 23:47 run was stopped in a), so j left it off; here it goes back on whatever b recorded.
    $rw = Get-TaskOrNull $TaskReportWorker.Path $TaskReportWorker.Name
    if ($rw -and [string]$rw.State -eq 'Disabled') {
        Invoke-Change "enable $($TaskReportWorker.Name) (the install's own task)" {
            Enable-ScheduledTask -TaskPath $TaskReportWorker.Path -TaskName $TaskReportWorker.Name | Out-Null
        }
    }
}

function Step-L-Summary {
    Register-G4Tasks
    $st = Get-DeployState
    Log '==== summary'
    Log "commit   $($st.commit)"
    Log "bundle   $($st.bundle)"
    Log ("g4 tasks {0} ({1})" -f $(if ($st.g4_tasks) { $st.g4_tasks } else { 'not run' }), ($G4InstallKeys -join ', '))
    Log "backup   $($st.backup_manifest)"
    if ($st.fresh_state) {
        Log ("fresh    {0} item(s), {1:n0} B of the old Shadow state deleted {2} ({3})" -f
             $st.fresh_state.items, [int64]$st.fresh_state.bytes, $st.fresh_state.at, $st.fresh_state.receipt)
    }
    Log "archive  $($st.archive_manifest)"
    foreach ($e in $Exes) { Log ("  {0,-18} {1}" -f $e, (Get-Sha (Join-Path $Bin "$e.exe"))) }
    Log ("  {0,-18} {1}" -f 'desk copy', (Get-Sha $DeskExe))
    foreach ($dir in @($Bin, (Split-Path -Parent $DeskExe))) {
        foreach ($f in @(Get-ChildItem -LiteralPath $dir -Filter "*.replaced-$Stamp-*" -File -ErrorAction SilentlyContinue)) {
            Log "  renamed aside in f (delete once its process has exited): $($f.FullName)"
        }
    }
    Log "wheel    $($st.wheel)"
    if ($st.wheel -and (Test-Path -LiteralPath ([string]$st.wheel))) {
        $wantPyd = Get-WheelPydSha ([string]$st.wheel)
        foreach ($venv in $WheelVenvs) {
            Log ("  stockcore {0}: {1}" -f $venv, $(if ((Get-VenvPydSha $venv) -eq $wantPyd) { 'the wheel' } else { 'NOT the wheel' }))
            foreach ($old in @(Get-ChildItem -LiteralPath (Join-Path $venv 'Lib\site-packages\stockcore') -Filter 'stockcore.pyd.old-*' -File -ErrorAction SilentlyContinue)) {
                Log "    renamed aside in f, delete once its job has exited: $($old.FullName)"
            }
        }
    }
    $gen = Get-Generations
    Log ("generations runtime {0} execution {1}" -f $gen['runtime.sqlite'], $gen['execution.sqlite'])
    Log (Get-HealthRows)
    foreach ($t in @($TaskWatchdog, $TaskDeskSections, $TaskDeskCollect, $TaskSurfaceRefresh, $TaskUsUniverse)) {
        $task = Get-TaskOrNull $t.Path $t.Name
        Log ("task {0}: {1}" -f $t.Name, $(if ($task) { $task.State } else { 'absent' }))
    }
    $inputs = Get-ShadowInputTasks
    foreach ($phase in $inputs.Keys) {
        $hits = @($inputs[$phase])
        Log ("task --phase {0}: {1}" -f $phase, $(if ($hits.Count) { ($hits | ForEach-Object { "$($_.TaskName) $($_.State)" }) -join ', ' } else { 'absent' }))
    }
    $boot = Get-StackBootState
    Log ("stack-boot.cmd: {0} - {1}" -f $boot.State, $boot.Why)
    $pk = Invoke-PackagesJson @('list', 'C:/stock/state')
    if ($pk.ok -eq $true -and $pk.active) {
        Log ("packages revision {0}: {1}" -f $pk.active.revision, ((@($pk.active.members) | ForEach-Object { "$($_.strategy)=$($_.state)" }) -join ' '))
    } else {
        Log "packages: not read ($($pk.reason))"
    }
    $desk = @(Get-DeskServeProcesses)
    Log ("desk serve: {0}" -f $(if ($desk.Count) { "pid $($desk[0].ProcessId)" } else { 'not running' }))
}

# ---------------------------------------------------------------- rollback
function Invoke-Rollback {
    Log '==== ROLLBACK'
    Log "ACLs are not part of the rollback: -RestoreAcl $Stamp restores what steps e and p saved in $AclBackupDir (run it after this, elevated)"
    # -FreshState (owner decision 2026-10-19): step d deleted the old Shadow state rather than back it up, and the
    # binaries rolled back to cannot read this release's generations - there is nothing to restore. Before anything.
    if (Test-Path -LiteralPath $FreshReceipt) { Fail "rollback REFUSED: this install started the Shadow state anew (-FreshState, $FreshReceipt) - the old state was deleted and cannot be restored, and the previous release cannot read this release's databases; fix forward, or install again" }
    $archiveManifest = Join-Path $RollbackArchive 'archive_manifest.json'
    $backupManifest = Join-Path $BackupDir 'backup_manifest.json'
    $st = Get-DeployState
    Log "the files of $RollbackArchive, the databases of $BackupDir"
    Assert (Test-Path -LiteralPath $archiveManifest) "no archive manifest $archiveManifest"
    Assert (Test-Path -LiteralPath $backupManifest) "no backup manifest $backupManifest"
    # 0. no paper holding or working order (SB-48 D1, lead 46 2026-10-13), before anything is touched and whether
    #    the stack runs or not: the rollback stops the stack (no protective exit meanwhile) and restores the
    #    pre-deploy databases, which hold no lot or order opened since - a paper position would stay at the broker
    #    with its record gone. Fail-closed, no override: kill, flatten and let the working orders end first.
    Assert (Test-Path -LiteralPath $PaperHoldingScript) "rollback REFUSED: $PaperHoldingScript is missing - the paper holdings cannot be read"
    $paper = Get-PaperHoldingReason $State $VenvPy (Join-Path $DeployDir 'shadow_config.json')
    Assert (-not $paper) "rollback REFUSED: $paper"
    Log 'paper accounts: no holding or working order'
    # 0b. the live execd's book (STAGE-BOUNDARIES 9-5) holds no order, no fill and no backup stop (toss_backup_stops:
    #     a row is a broker conditional SELL that stands or may stand - safety audit CRIT-1): they are real-money
    #     records the restored databases would not know. Fail-closed while it cannot be read; an empty one is moved
    #     aside in step 3 - its link session would not match the restored runtime's.
    #     T2.4 (lead 10-18): this is the one procedure that clears state\live-execd, and toss_backup_stops stays out
    #     of it - a backup row is never discarded here (refused above while one stands). A state\live-execd lost any
    #     other way: the live execd's protective SELL while the account is OFF takes the holding from a fresh broker
    #     answer bounded by the runtime's lots (else LIVE_HOLDING_UNPROVEN, re-issued after the runtime's backoff), and
    #     a conditional of ours left standing at Toss is BACKUP_STOP_ORPHAN - the operator cancels it in the Toss app
    #     and the venue places a new one at the next sync (no other command).
    $liveDb = Join-Path $LiveExecdState 'execution.sqlite'
    if (Test-Path -LiteralPath $liveDb) {
        $c = Invoke-Native $VenvPy @($StateDbPy, 'count', '--db', "$liveDb=orders,fills,toss_backup_stops")
        Assert ($c.ExitCode -eq 0) "rollback REFUSED: the live execd's book $liveDb cannot be read ($($c.Text.Trim()))"
        $held = 0
        foreach ($db in (($c.Text | ConvertFrom-Json).rows.PSObject.Properties)) {
            foreach ($table in $db.Value.PSObject.Properties) { $held += [int]$table.Value }
        }
        Assert ($held -eq 0) "rollback REFUSED: the live execd's book holds $held order/fill/backup-stop row(s) - hand the live accounts over and cancel their conditionals first"
        Log 'live execd: no order, fill or backup stop'
    }
    # 1. nothing restarts or reads behind us
    if (Get-TaskOrNull $TaskWatchdog.Path $TaskWatchdog.Name) {
        Invoke-Change 'disable watchdog' { Disable-ScheduledTask -TaskPath $TaskWatchdog.Path -TaskName $TaskWatchdog.Name | Out-Null }
    }
    if (Get-TaskOrNull $TaskDeskSections.Path $TaskDeskSections.Name) {
        Invoke-Change 'disable desk_sections task' {
            Disable-ScheduledTask -TaskPath $TaskDeskSections.Path -TaskName $TaskDeskSections.Name | Out-Null
        }
        if (-not $WhatIfPreference) { Assert (Wait-TaskIdle $TaskDeskSections.Path $TaskDeskSections.Name 600) 'desk_sections still running after 10 minutes' }
    }
    if (Get-TaskOrNull $TaskDeskCollect.Path $TaskDeskCollect.Name) {
        Invoke-Change 'disable desk_collect task' {
            Disable-ScheduledTask -TaskPath $TaskDeskCollect.Path -TaskName $TaskDeskCollect.Name | Out-Null
        }
        if (-not $WhatIfPreference) { Assert (Wait-TaskIdle $TaskDeskCollect.Path $TaskDeskCollect.Name 600) 'desk_collect still running after 10 minutes' }
    }
    foreach ($p in @(Get-DeskServeProcesses)) {
        Invoke-Change "stop desk serve pid $($p.ProcessId)" { Stop-Process -Id $p.ProcessId -Force }
    }
    # 2. the runner, through its audited stop - an isolated paper execd left without stockctl ended through its task
    #    (owner decision 7; no paper holding or working order, step 0)
    $stopped = Stop-Stack 300 -EndPaperTask
    Assert $stopped 'the stack did not stop within 5 minutes - stop it by hand (lead decision), then run -Rollback again'
    Assert (@(Get-StackProcesses).Count -eq 0 -or $WhatIfPreference) 'stack processes remain'
    # 2b. the live execd's task runs no binary of the release rolled back to: ended (its book is empty, 0b) and
    #     disabled - step p enables it again with a release that declares [[live]]
    $liveTask = Get-TaskOrNull $TaskLiveExecd.Path $TaskLiveExecd.Name
    if ($liveTask) {
        Assert (Stop-LiveTask 120) "the live execd did not stop through its task"
        if ([string]$liveTask.State -ne 'Disabled') {
            Invoke-Change "disable $($TaskLiveExecd.Path)$($TaskLiveExecd.Name)" {
                Disable-ScheduledTask -TaskPath $TaskLiveExecd.Path -TaskName $TaskLiveExecd.Name | Out-Null
            }
        }
    }
    # 2c. owner decision 7: the isolated paper execd's task likewise - ended (no paper holding or working order, step 0)
    #     and disabled; the release rolled back to spawns execd itself, and step p enables the task again with a release
    #     that declares the isolation.
    $paperTask = Get-TaskOrNull $TaskPaperExecd.Path $TaskPaperExecd.Name
    if ($paperTask) {
        Assert (Stop-ExecdTask $TaskPaperExecd 'stock-execd.exe' 120) 'the isolated paper execd did not stop through its task'
        if ([string]$paperTask.State -ne 'Disabled') {
            Invoke-Change "disable $($TaskPaperExecd.Path)$($TaskPaperExecd.Name)" {
                Disable-ScheduledTask -TaskPath $TaskPaperExecd.Path -TaskName $TaskPaperExecd.Name | Out-Null
            }
        }
    }
    # 3. databases: the post-deploy files (with their -wal/-shm) are moved aside as evidence, the
    #    pre-deploy backup is copied back byte for byte
    $keep = Join-Path $BackupDir ('post-deploy-' + (Get-Date -Format 'yyyyMMdd-HHmmss'))
    Invoke-Change "restore databases from $BackupDir (current files kept in $keep)" {
        $r = Invoke-Native $VenvPy @($StateDbPy, 'restore', '--manifest', $backupManifest, '--state-dir', $State, '--keep-current', $keep)
        Log "restore: $($r.Text)"
        Assert ($r.ExitCode -eq 0) 'database restore failed'
    }
    # Item A: a backup taken before step p moved execd's files holds execution.sqlite where the release rolled back to
    # reads it - in state, where the restore just put it. Execd's own directory, with this release's book in it, goes
    # aside with the other post-deploy files (evidence, never deleted). A backup taken after the move restored the file
    # into that directory (its entry's dir), which then stays.
    $execEntry = @((Read-Json $backupManifest).databases | Where-Object { $_.name -eq 'execution.sqlite' }) | Select-Object -First 1
    if ($execEntry -and -not $execEntry.dir -and (Test-Path -LiteralPath $PaperExecdState)) {
        Invoke-Change "move execd's own state $PaperExecdState aside into $keep (the restored execution.sqlite is in $State)" {
            New-Item -ItemType Directory -Force -Path $keep | Out-Null
            Move-Item -LiteralPath $PaperExecdState -Destination (Join-Path $keep 'paper-execd')
        }
    }
    if (Test-Path -LiteralPath $LiveExecdState) {
        Invoke-Change "move the live execd's state $LiveExecdState aside into $keep (its book is empty, step 0b)" {
            New-Item -ItemType Directory -Force -Path $keep | Out-Null
            Move-Item -LiteralPath $LiveExecdState -Destination (Join-Path $keep 'live-execd')
        }
    }
    if (-not $WhatIfPreference) {
        # Exactly the generation the backup saved (backup_manifest.json), whatever it was.
        $gen = Get-Generations
        $saved = @{}
        foreach ($db in (Read-Json $backupManifest).databases) { $saved[[string]$db.name] = [int]$db.user_version }
        foreach ($name in $StateDbs.Keys) {
            Assert ($saved.ContainsKey($name)) "$name is not in $backupManifest"
            Assert ($gen[$name] -eq $saved[$name]) "$name restored at generation $($gen[$name]), the backup saved $($saved[$name])"
        }
    }
    # 4. binaries, deploy files, operator file, watchdog, desk dist
    $doc = Read-Json $archiveManifest
    foreach ($item in $doc.files) {
        if ($item.source -eq $DeskDist) {
            Invoke-Change "restore desk dist" { Invoke-Robocopy ([string]$item.archived) $DeskDist }
            continue
        }
        [void](Install-Binary ([string]$item.archived) ([string]$item.source))
    }
    # The previous release opens the restored 2.2 GB execution.sqlite with two whole-file walks
    # (cold: host_integrity 91 s + host_verify 96 s on 10-01); 300 s left no margin for the boot order.
    # Only this supervisor key changes; the shadow config digest stockctl.toml pins is untouched.
    $cfgText = [System.IO.File]::ReadAllText($CtlCfg)
    $patched = [regex]::Replace($cfgText, '(?m)^start_timeout_ms = \d+', ('start_timeout_ms = {0}' -f $StartTimeoutMs))
    if ($patched -ne $cfgText) {
        Invoke-Change "stockctl.toml (previous release) start_timeout_ms -> $StartTimeoutMs" { Write-Utf8 $CtlCfg $patched }
    }
    Step-G-Warm
    # 5. surface_refresh / desk_sections / desk_collect as the rollback archive holds them: re-registered from its XML
    #    (step i may have rewritten a present task's action and repetition) in its state, or deleted when it holds
    #    none (archive-20261005: surface_refresh back, no desk_sections and no desk_collect - the 09-29 desk)
    foreach ($t in @(@{ Task = $TaskSurfaceRefresh; Key = 'surface_refresh' }, @{ Task = $TaskDeskSections; Key = 'desk_sections' }, @{ Task = $TaskDeskCollect; Key = 'desk_collect' })) {
        $xml = Join-Path $RollbackArchive "task-$($t.Key).xml"
        $present = Get-TaskOrNull $t.Task.Path $t.Task.Name
        if (Test-Path -LiteralPath $xml) {
            $was = [System.IO.File]::ReadAllText((Join-Path $RollbackArchive "task-$($t.Key).state")).Trim()
            Invoke-Change "$($t.Task.Name) as archived ($was)" {
                Register-ScheduledTask -TaskPath $t.Task.Path -TaskName $t.Task.Name -Xml ([System.IO.File]::ReadAllText($xml)) -Force | Out-Null
                if ($was -eq 'Disabled') { Disable-ScheduledTask -TaskPath $t.Task.Path -TaskName $t.Task.Name | Out-Null }
                else { Enable-ScheduledTask -TaskPath $t.Task.Path -TaskName $t.Task.Name | Out-Null }
            }
        } elseif ($present) {
            Invoke-Change "delete $($t.Task.Name) (the rollback archive holds none)" { Unregister-ScheduledTask -TaskPath $t.Task.Path -TaskName $t.Task.Name -Confirm:$false }
        }
    }
    # 6. this deploy's Shadow-start steps undone: the input tasks m enabled off again, the logon runner line n
    #    restored held again (after a rollback the lead decides the logon start anew)
    foreach ($name in @($st.shadow_tasks_enabled | Where-Object { $_ })) {
        Invoke-Change "disable $name (enabled by step m)" { Disable-ScheduledTask -TaskPath '\STOCK\' -TaskName $name | Out-Null }
    }
    if ($st.stack_boot_held -and (Test-Path -LiteralPath ([string]$st.stack_boot_held))) {
        [void](Copy-Verified ([string]$st.stack_boot_held) $StackBoot)
        Log 'stack-boot.cmd: runner line held again'
    }
    Log 'the stockcore wheel in the venvs stays (the Python jobs run the repository, which needs its own stockcore)'
    # 7. the previous release runs again only if this deploy's h started a runner (Shadow had been approved), or
    #    with -RollbackStart; before Shadow the runner stays down
    if ($RollbackNoStart) {
        Log ("previous release left stopped (-RollbackNoStart; this deploy's step h started a runner: {0})" -f [bool]$st.runner_started)
    } elseif ($RollbackStart -or $st.runner_started) {
        $offset = if (Test-Path -LiteralPath $StackErrLog) { (Get-Item -LiteralPath $StackErrLog).Length } else { 0 }
        Step-H-StartPrevious $offset
    } else {
        Log 'previous release left stopped: this deploy started no runner (-RollbackStart starts it)'
    }
    Start-Desk
    Invoke-Change 'enable watchdog' { Enable-ScheduledTask -TaskPath $TaskWatchdog.Path -TaskName $TaskWatchdog.Name | Out-Null }
    Log '==== ROLLBACK done'
    Log (Get-HealthRows)
}

function Step-H-StartPrevious([long]$Offset) {
    $t0ns = [int64]([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()) * 1000000
    $started = Get-Date
    Invoke-Change "schtasks /run /tn `"$TaskRunner`" (previous release)" {
        $r = Invoke-Native $Schtasks @('/run', '/tn', $TaskRunner)
        Assert ($r.ExitCode -eq 0) "schtasks /run failed: $($r.Text)"
    }
    if ($WhatIfPreference) { return }
    $cfgText = [System.IO.File]::ReadAllText($CtlCfg)
    $timeout = if ($cfgText -match '(?m)^start_timeout_ms = (\d+)') { [int]$Matches[1] } else { 300000 }
    $deadline = $started.AddMilliseconds($timeout + 180000)
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Seconds 10
        $h = Get-Health
        if (-not $h) { continue }
        $sup = $h.documents.stockctl
        if (-not ($sup -and [int64]$sup.started_at_ns -ge ($t0ns - 5000000000))) { continue }
        if ($sup.phase -in @('FAILED', 'STOPPED', 'STOPPING')) { Fail "previous release: stockctl phase $($sup.phase): $($sup.fault)" }
        if (Test-CoreServing $h) { Log ("previous release SERVING after {0:n0} s" -f ((Get-Date) - $started).TotalSeconds); return }
    }
    Fail 'previous release did not reach SERVING'
}

# ---------------------------------------------------------------- main
$order = [ordered]@{
    'a' = { Step-A-Build }; 'b' = { Step-B-Quiet }; 'c' = { Step-C-NoProcesses }; 'd' = { Step-D-Backup }
    'e' = { Step-E-Archive }; 'f' = { Step-F-Install }; 'g' = { Step-G-Warm }; 'p' = { Step-P-LiveTask }
    'o' = { Step-O-Packages }
    'v' = { Step-V-Compact }
    'h' = { Step-H-Start }
    'i' = { Step-I-DeskData }; 'j' = { Step-J-Desk }; 'k' = { Step-K-WatchdogOn }; 'm' = { Step-M-ShadowInputs }
    'n' = { Step-N-LogonRunner }; 'l' = { Step-L-Summary }
}
$letters = @($order.Keys)
# [Shadow] steps: the runner starts (h), or starts on its own later (m feeds it, n at the next logon), or the package
# it starts with changes (o).
$shadowSteps = @('o', 'h', 'm', 'n')
$selected = @()
if ($Step.Count -eq 0) {
    # The install phase leaves out the Shadow steps and what needs a serving runner (o, h, i, m, n) unless -ShadowStart,
    # and v with o (no first boot migrated, and the desk may still hold the files).
    $selected = if ($ShadowStart) { $letters } else { @($letters | Where-Object { @('o', 'v', 'h', 'i', 'm', 'n') -notcontains $_ }) }
} else {
    foreach ($s in ($Step | ForEach-Object { $_ -split ',' })) {
        $k = $s.Trim().ToLowerInvariant()
        if ($k -match '^\d+$') { $n = [int]$k; if ($n -ge 1 -and $n -le $letters.Count) { $k = $letters[$n - 1] } }
        if (-not $order.Contains($k)) { throw "unknown step '$s' (a..p or v, or 1..$($letters.Count) in run order $($letters -join ' '))" }
        $selected += $k
    }
}
$gated = @($selected | Where-Object { $shadowSteps -contains $_ })
if (-not $Rollback -and -not $ShadowStart -and $gated.Count -gt 0) {
    throw "step(s) $($gated -join ',') start the runner or make it start on its own - the owner's Shadow approval: add -ShadowStart"
}

if (-not (Test-Path -LiteralPath $Logs)) { New-Item -ItemType Directory -Force -Path $Logs | Out-Null }
if (-not $WhatIfPreference -and -not (Test-Path -LiteralPath $Work)) { New-Item -ItemType Directory -Force -Path $Work | Out-Null }
Log ("==== deploy-$Stamp {0} by {1} (WhatIf={2}, ShadowStart={3}) steps={4}" -f $(if ($RestoreAcl) { "RESTORE-ACL $RestoreAcl" } elseif ($Rollback) { 'ROLLBACK' } else { 'deploy' }), $env:USERNAME, [bool]$WhatIfPreference, [bool]$ShadowStart, ($selected -join ','))
$current = ''
try {
    if ($RestoreAcl) {
        $current = 'restore-acl'
        Invoke-RestoreAcl $RestoreAcl
    } elseif ($Rollback) {
        $current = 'rollback'
        Invoke-Rollback
    } else {
        foreach ($k in $selected) {
            $current = $k
            $t = Get-Date
            Log "---- step $k"
            & $order[$k]
            Log ("---- step $k done ({0:n0} s)" -f ((Get-Date) - $t).TotalSeconds)
        }
    }
    Resume-Standalones
    exit 0
} catch {
    Log "ABORTED in step ${current}: $($_.Exception.Message)"
    try { Restore-Quieted $current } catch { Log "WARNING the tasks step b turned off were not put back: $($_.Exception.Message)" }
    # Before step f nothing is installed: the standalones step c stopped start again on the binaries they ran.
    if (@('a', 'b', 'c', 'd', 'e') -contains $current) {
        try { Resume-Standalones } catch { Log "WARNING standalones not restarted: $($_.Exception.Message)" }
        $script:StandaloneResume = @()
    }
    Log 'Nothing else was rolled back automatically. Resume with -Step <next>, or -Rollback.'
    foreach ($child in $script:StandaloneResume) {
        Log "standalone $child stays stopped (binaries may be mid-install): after the fix or rollback run C:\stock\bin\register-collector-standalone.ps1 -Child $child -Run"
    }
    exit 1
}
