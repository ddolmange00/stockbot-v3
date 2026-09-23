# stock-host services

`stock-runtime` and `stock-execd` are long-running, **broker-write-incapable**
hosts. They own only their respective `runtime.sqlite` / `execution.sqlite`.
No provider/broker calls, credential loading, live enable, kill changes or order
submission are wired. This is an IMP-60 host composition slice, not PLATFORM-100
completion or a Windows Service Control Manager installer.
`stock-surface` is the third IMP-60 service and owns no database at all — see
[stock-surface](#stock-surface--the-read-model-process).

Run either binary with an explicit state directory. No environment file is read:

```text
stock-execd <state-directory>
stock-runtime <state-directory>
```

Without pipe configuration they continue serving health with the peer missing.
For local Windows IPC, supply the same namespace and stable session identity to
both binaries, together with the actual two Windows principals:

```text
stock-execd <state-directory> --pipe <namespace> --session <stable-id> --runtime-sid <runtime-user-or-service-SID> --execd-sid <dedicated-execd-SID>
stock-runtime <state-directory> --pipe <namespace> --session <stable-id> --runtime-sid <runtime-user-or-service-SID> --execd-sid <dedicated-execd-SID>
```

The existing `stock-ipc::windows::PipeIdentities` validates distinct, resolvable
principals and rejects broad groups/shared built-in execd accounts. Execd binds
the execution pipe; runtime reconnects. No TCP/HTTP listener is created. Restart
must retain the session ID; mismatch refuses connection/boot without discarding
outbox evidence. The default session is `stock-host.execution.v1`; explicitly
name it when operating multiple independent installations.

Stdout emits JSON health snapshots, with canonical lifecycle/missing-condition
codes, fencing, dirty restart, pending work, unacknowledged frames and reconcile
request count. Both `broker_write_capable=false` and `new_risk_blocked=true` are
unconditional in this slice, even when injected test evidence produces READY.
Health output is bounded/best effort; slow, missing or broken consumers never
block lease or execution processing. Send newline-delimited JSON to the owned
process's stdin for the small local control contract:

```json
{"request":"HEALTH"}
{"request":"DRAIN"}
{"request":"STOP"}
```

Ctrl-C also requests controlled shutdown. EOF does not stop the service.
`DRAIN` and `STOP` both run the canonical shutdown plan through STOPPED. This
channel belongs to whichever process spawned the service and holds its stdin;
under `stockctl` that is the supervisor, which uses it to mirror the runtime's
own audited drain onto execd. An **operator** drains or stops the platform with
`stockctl drain`/`stockctl stop`, which are `HumanCommand`s (`DRAIN`/`STOP`,
risk-reducing, account-scoped) carrying actor identity, command id, TTL and an
APPLIED/REJECTED receipt — IN-0093 puts a controlled shutdown on the same
ledger as every other operator action. A raw
console `RECONCILE` is refused: reconcile is an audited `HumanCommand` that the
`stock-human` console persists in `human.sqlite`, dispatches over the
authenticated human pipe and finishes from the runtime receipt; the runtime then
hands it to execd through the durable outbox. Execd stores `RECONCILE_REQUESTED`
and exposes it in health. **Receipt ACK is not broker reconciliation success.**

Runtime-only flags: `--human-pipe <namespace> --human-sid <operator SID>
--human-account <account>` bind the human control pipe (`stock-human
<human-state-directory> <namespace> <runtime-sid>` is the client);
`--boot <runtime boot inputs> --boot-sha256 <hash>` pin the provider/capability
composition. Execd refuses both groups.

## stock-surface — the read model process

```text
stock-surface <state-directory> --deployment <host_deployment.v1>
```

The third service of IMP-60 §1. It serves one deployment **read-only** and is
the producer of the `rust.stock_surface_sha256` axis of
`IMP-95-100-RELEASE.md` §1.

What it does: loads and verifies the deployment manifest, then publishes one
JSON document per change on stdout (`service`, `lifecycle_state`,
`readiness_declared`, `release_identity`, `broker_write_capable`,
`execution_connected`, `read_model_endpoint`, `next_shutdown_step`) and answers
the same `HEALTH`/`DRAIN`/`STOP` stdin contract. It stamps no time of its own:
when a document was seen is the reader's fact, and `supervisor::ChildMeta`
records it.
`DRAIN`/`STOP`/Ctrl-C run its two-step §10 plan (`RELEASE_LEASE`, `STOP`).

What it does not do, each of them a refusal rather than an omission:

- **No database and no lease.** `DurableExecution` has no file for this service,
  so the state directory is untouched — no `*.sqlite`, no marker. The
  `RELEASE_LEASE` step therefore has nothing to release yet; it gains content
  when the `human.sqlite` writer is wired.
- **No cutover.** Latching the Python fence is the authority write of the
  services that own the databases. This process never writes it.
- **No order capability.** `--pipe` is refused (`no execution transport`), so no
  execution frame can be addressed to it, and `Deployment::load` already refuses
  a manifest that grants the surface broker credentials.
- **Never READY.** IMP-60 §8 declares no readiness conditions for the surface,
  and the lifecycle kernel refuses to answer readiness for a service nobody
  wrote conditions for, so the state stays `STARTING`. A process that is up is
  not a service that is ready.
- **No HTTP/WS endpoint in the supervised service.** `read_model_endpoint` is
  `null` and there is no `--listen` (an unknown option refuses the boot rather
  than being ignored). The §14 read models are served by the standalone
  [`stock-surface serve`](#stock-surface-serve--14-read-models-over-the-legacy-importer)
  mode; the `stock-surface` *crate* stays a pure kernel with no server dependency.

`stockctl` supervises it as the third service: `stockctl start` brings it up
**after** the execution pair and its boot gate is that it is *serving*, never
that it is READY. Shutdown is the reverse — the read model is the first service
told to `STOP` and the core finishes afterwards (IMP-60 §10, *"surface 먼저 죽어도
core 는 계속 가능"*). `STOP` and not `DRAIN`: §10 gives the surface no drain of
its own, so the two requests run the same two-step plan and only `STOP` says what
happens. `surface_args` in `stockctl.toml` is the same pass-through list as
`runtime_args`/`execd_args` (`surface_exe` defaults to the sibling of the running
`stockctl`). In `stockctl health` its row carries its **own** state — `STARTING`
— and a read model that is running and fresh does not fail the report for not
being READY; `MISSING`, `UNREADABLE`, `EXITED`, `STALE` and an unparseable state
all do. The one axis not asked of it is `execution_connected`: it has no
transport, so `false` there is absent machinery, not a broken link.

### `stock-surface serve` — §14 read models over the legacy importer

```text
stock-surface serve --repo-root <repo> [--bind 127.0.0.1:9120] [--assets <dir>] [--poll-ms 1000]
```

The HTTP/WS server of `plan/UI.md` §14 (`src/surface_http*`). It is selected
only when the first argument is `serve` **and** `--repo-root` is given; every
other invocation — `stock-surface serve` alone included (a state directory
named `serve`) — is the supervised service above, unchanged. It prints one JSON
ready line (`endpoint`, `pid`) and stops on Ctrl-C. `--assets` defaults to
`<repo>/ui/desk/dist`.

| Route | Answer |
|---|---|
| `GET /api/v1/health` | `ui.health.v1` — service, build, bind, start time, pid, every source's status/mtime/bytes/parse time, published snapshot ids; per request `importer{alive, last_tick_at}` and `ws{clients, sent, dropped}` |
| `GET /api/v1/safety` | `ui.safety.v1` |
| `GET /api/v1/index-strip` | `ui.index_strip.v1` (12 items) |
| `GET /api/v1/symbols/search?q=&limit=` | `ui.symbol_search.v1` — same rows, same order as `/api/universe/search` |
| `GET /api/v1/symbols/dictionary` | `ui.symbol_dictionary.v1` — `columns` (`code`, `name`, `name_en`, `market`, `analysis_market`, `name_ko`) and `rows[[…]]`, every searchable row in index order; `name_ko` only where it differs from `name` |
| `GET /ws/v1` | `{"type":"hello","seq","topics"}`, then `{"type":"invalidate","topic","snapshot_id","seq"}` for `safety`/`index_strip`/`symbols` |
| any method on another `/api/*` or `/ws/*` path | `404` JSON |
| another method on a route above or on a static path | `405` |
| anything else | `ui/desk/dist`: an existing file; `/assets/*` strictly (missing = `404`); other paths fall back to `index.html`; `503` JSON while the directory is missing |

Every GET answers the §14 envelope (`schema`, `snapshot_id`, `generated_at`,
`source{kind:"LEGACY_IMPORT", files[]}`, `data`). `snapshot_id` = first 16 hex of
SHA-256 over the canonical JSON (keys sorted at every depth, no whitespace) of
`{"data": …, "files": [{name, path, status, blank_reason}, …]}` — a client can
re-hash it from the envelope; a rewrite with the same content (a new mtime) is
not a new snapshot, a source turning `STALE` is. `ETag` is `W/"<snapshot_id>"`;
`If-None-Match` (weak or strong, listed or `*`) answers `304`. A value nobody
produces is `null` with `blank_reason` in the same object; every time field is
RFC 3339 UTC.

**Compression.** A published body over 1 KB is compressed once when its
snapshot is built (brotli quality 10 with a window sized to the body, and gzip
level 9), and each request gets the variant its `Accept-Encoding` prefers;
every read model answers `Vary: Accept-Encoding`. Search and health bodies are
compressed per request (brotli quality 4, gzip level 6). A static file in a text format over 1 KB is compressed once
when read (`/assets/*` at start); `/assets/*` are `Cache-Control: public,
max-age=31536000, immutable`, `index.html` and the other root files `no-cache`.
The codecs are the `brotli` and `flate2` (`zlib-rs` backend) crates already in
the lock file.

Boundaries: the bind must be `127.0.0.1:<port>` (anything else refuses the
start); every request must name a loopback `Host` (`127.0.0.1`, `localhost`,
`[::1]`, any port) and a browser WebSocket a loopback `Origin`. No provider,
broker or network call, no write anywhere, no SQLite file opened. The one read
that is not a file is the runner liveness check: two read-only OS queries
through `supervisor::os` (the PID's identity and its command line) — no process
is created, signalled or terminated. Where those queries are unsupported the
answer is `null` + reason, never `false`.

**Materialisation.** A dedicated thread polls every source (`--poll-ms`),
re-reads only files whose `(length, mtime)` changed, rebuilds the models and
publishes a new snapshot only when content changed; requests serve the
published bytes. The models are re-evaluated every tick even without a file
change because several rules are clocks — the export's 5-minute staleness, a
live value's and the worker session's 5-minute age, the watchdog check's age,
VIX's 36 hours and a kill switch's `auto_release_at` — and the runner's
liveness is a process-table fact. `safety.surface_snapshot.age_sec` alone does
not republish: it is the age at `generated_at`. Each tick runs under
`catch_unwind`; `importer.alive` turns `false` when no tick has finished within
three poll intervals (at least 5 s). The large export is walked with typed
`serde` visitors that keep only the projected fields and skip the rest with
`IgnoredAny` — never a whole-document `Value`. A Windows sharing violation
keeps the previous import and retries; five consecutive denials make the source
`UNREADABLE` with one fixed reason, so a lasting denial does not republish.

**WebSocket.** Each client has a bounded queue of 64; the importer thread only
`try_send`s, so a full queue drops that client alone (the producer never waits)
and its socket is closed, even mid-write. `seq` rises by one per broadcast; a
client that sees a gap refetches every GET.

**`ui.safety.v1`** adds to the Python projections:

- `runner{alive, pid, last_check_at, heartbeat_age_sec, watchdog_verdict}`:
  `alive` = the PID file's process exists **and** its command line contains
  `stockbot.app.runner` (`DevStatusReader._proc_row`); no PID file = `false`; a
  PID file or a process that cannot be read = `null` + reason. The watchdog
  verdict and heartbeat age describe its last check: older than three check
  intervals (the stamp's `check_interval_sec`, else 300 s) both are `null` with
  "워치독 점검 N분 전 — 낡음".
- Path check: when the export's `producer_roots.state_dir_resolved` is not the
  state directory read here, `kill.active`, `entry.paused` and
  `pending_control_requests` are `null` with "경로 불일치 — 생산자 〈a〉 ≠ 표면 〈b〉".
  No env file is read to decide it.
- `market_session{kr_phase, us_phase, as_of, status, blank_reason}` from
  `quote_poll.json`; written more than 5 minutes ago → phases `null`, `STALE`.
- A stale export also sets the top-level `blank_reason`; each alert carries the
  export's time as `as_of`; an unknown `order_capability` is `null` + reason.

**Sources** (repo-relative, read-only; the Python rule each port reproduces):

| Source | File | Python rule | Staleness |
|---|---|---|---|
| `surface_snapshot` | `data/observe/surface_snapshot.json` | `SurfaceReader._build_state`, `_data_freshness`, `derive_alerts`, `AutoDeskReader._status_block` | 5 min on `generated_at_utc` → `STALE` |
| `kill_switch` | `data/state/kill_switch.json` | `kill_active_from_state` (absent = off, damaged = on) | `auto_release_at` |
| `entry_pause` | `data/state/entry_pause.json` | `risk/kill_switch.read_pause_active` (absent = off, damaged = on; no auto release) | — |
| `control_requests` | `data/state/control_requests/*.json` | `_control_state` `pending_control_requests` | — |
| `runner_pid` | `.run/trade_runner.pid` | `DevStatusReader._proc_row`: no PID file → not alive; otherwise the process table (read-only) | — |
| `runner_watchdog_stamp`, `runner_watchdog_ledger` | `data/observe/runner_watchdog_refresh.json`, `runner_watchdog.jsonl` | `OpsReader._runner_watchdog` (verdict, heartbeat age at the last check) | 3 × `check_interval_sec` → verdict `null` |
| `owner_requests` | `data/observe/owner_requests.json` | `load_owner_requests` + `project_owner_requests` | — |
| `kospi_index_history`, `kosdaq_index_history` | `data/state/{kospi,kosdaq}_index_history.json` | `/api/indices` (latest completed close) | value is `CLOSE` |
| `vix_term_structure` | `data/observe/vix_term_structure.json` | `load_term_structure` + `project_for_facts` | 36 h on `as_of` → `STALE` |
| `quote_poll` | `data/state/quote_poll.json` (`session`, `generated_at_utc` only) | worker session phases → `safety.market_session` | 5 min → `STALE` |
| `kis_sector_master`, `us_universe_master` | `data/state/kis_sector_master.json`, `us_universe_master.json` | `UniverseReader` (index order, ranking, blank reasons) | — |

`ui.index_strip.v1` items: KOSPI, KOSDAQ (`kr_index_live` first rows, else the
daily-cache close), KOSPI200 night futures, KOSPI200 perp, USD/KRW (`kr_night_live`),
SPY/QQQ/DIA (`us_market.index_live`, else `quotes`), ES=F/NQ=F
(`us_market.futures_live`), VIX, fear & greed. Status, in this order:
`MISSING` = no value (including a suspect row); `CLOSE` = a finished session's
value (`kr_index_live` blocks with `basis` `COMPLETED_DAILY_BAR` or
`LAST_MEANINGFUL_CAPTURE`, the daily-cache fallback, `us_market.quotes` — the
previous session's confirmed close, timed by its `ts_epoch` — and night futures
with `session_state == CLOSED`); `STALE` = a live value whose export or section
is `STALE`, whose time is missing or more than 5 minutes old, or VIX past 36 h;
`LIVE` otherwise. A value known only by its date carries `trade_date` and
`as_of: null` ("일봉 종가 — 시각 없음"). Night futures and the perp carry their own
`change_basis`; without it their `change`/`change_pct` are `null`. `session` is
a backend value only: the row's `session_state` (night futures, perp) or, for a
live KIS row, the worker's phase while `market_session` is fresh; everything
else is `null` with a reason.

Tests: `tests/surface_read_models.rs` (Python parity against
`tests/fixtures/legacy/python_expected.json`, goldens in
`tests/fixtures/legacy/golden/`, one reproduction per adopted review finding,
missing/corrupt/stale/empty inputs) and `tests/surface_http.rs` (envelope and
re-hash, weak `ETag`/`304`, br/gzip/identity negotiation and `Vary`, `404`/`405`,
`Host`/`Origin` guards, static files, `503` and immutable compressed assets, WS
hello/invalidate, a non-reading WS client dropped over a real socket, bind
refusal and the supervised path of `serve` alone). The fixture
sources under `tests/fixtures/legacy/sources/` are synthetic. Regenerate the
Python expectations with
`.venv/bin/python rust/stock-host/tests/fixtures/legacy/gen_python_expected.py`
(it calls the real dashboard functions) and the goldens with
`STOCK_HOST_UPDATE_GOLDEN=1 cargo test -p stock-host --test surface_read_models`
(review the diff).

The importer is transitional: it retires at S8 H, when the same read models
switch to the Rust runtime's own source.

## Cutover runbook — one order, every step verifiable (S8 H, PLAN 95)

The Python trading authority is retired by the Rust runtime writing the
authority marker (`rust-authority.v1`) into the ONE state root the Python fence
reads (`DATA_STATE_DIR`, default `<repo>/data/state`). Nothing below is a
convention: each step is either enforced by a gate or has a command that
proves it. Do not reorder.

| # | Step | Enforced by / proven by |
|---|---|---|
| 0 | **Legacy book is flat.** Every `data/state/**/runtime_state.json` has zero `positions`, `open_buys`, `pyramid_add_markers`, `ladder_leg2_markers`, `ladder_triggers`. | `stock-runtime` refuses the boot otherwise (`legacy holdings must be zero`). Pre-check: `.venv\Scripts\python.exe -c "import json,glob;[print(p,{k:len(v) for k,v in json.load(open(p,encoding='utf-8')).items() if isinstance(v,dict)}) for p in glob.glob('data/state/**/runtime_state.json',recursive=True)]"` |
| 1 | **Legacy daemons are stopped**: no process whose command line names `stockbot.app.runner`, `stock_analysis_worker`, `us_shadow_runner`, `us_order_runner`, and **no interpreter that refused inspection**. Then, once, as an administrator: `stockctl legacy-attest <state-dir> [--config stockctl.toml]` (step 3). | `stockctl start` refuses on either (`legacy_daemon_detected`, or `legacy_scan_incomplete` with the pid in `legacy.candidates`); `stockctl health` shows the scan result. Unknown is not a pass: resolve it by stopping the process, by running the supervisor with rights that can read its command line, or by narrowing `legacy_process_images`. |
| 2 | **Read-only Python consumers** (dashboard 9101, Toss read-only poller) keep running only from an interpreter **outside** the legacy tree (system Python or a separate venv). They import fenced modules read-only and write nothing (`surface_export` reads kill/pause through the display readers). | The cutover inventory counts interpreters inside `legacy_root` as legacy; `stockctl health` → `legacy_daemon=false`. |
| 3 | **Autostart residue is gone**: the Startup folder, `Run`/`RunOnce` and the **Task Scheduler store** (`%SystemRoot%\System32\Tasks`, walked recursively) are all scanned, and a marker in any of them refuses the boot. A store that cannot be **enumerated** refuses too. Individual definitions that cannot be **read** — Task Scheduler writes a per-task DACL (`SYSTEM`, `Administrators`, `NT TASK\<task>`; inheritance blocked) that it re-applies, so granting read on the folder does not open them; measured here: 296 definitions, 233 readable, 63 refused — are covered by one administrator command: `stockctl legacy-attest <state-dir>` reads **every** definition or exits 1, and seals what it read into `<state-dir>/legacy_attestation.v1.json` (`legacy_attestation.v1`: host fingerprint, store root, marker-list digest, per-file path/size/mtime/sha256/marker verdict, whole-document `sealed_sha256`). There is no allow list: an ordinary scan may skip a refused definition only while the seal accounts for exactly it. **Re-seal** whenever a sealed definition's size or last-write time changes (Windows Update servicing its own tasks does this), whenever `legacy_markers` changes, or on a different host — each of those returns the scan to `legacy_scan_incomplete` until `legacy-attest` is run again. The seal does not expire; the set comparison is its validity. | `stockctl start` refuses (`legacy_autostart_detected`, or `legacy_scan_incomplete` with the reason in `legacy.errors`); the registry walk refuses an unreadable hive, an over-long value and an enumeration that ends early. `stockctl legacy-attest` exits 1 naming the definitions it could not read, and writes nothing; a sealed definition that carries a marker is reported and still refuses the boot. A manual `schtasks /query /fo LIST /v \| findstr /i stockbot` is development evidence only — it is not completion authority for stage 95. Declaring `legacy_autostart_dirs` in `stockctl.toml` relocates the Startup-folder scan only: the task store is observed on every scan and its seal consulted whatever the configuration says (`legacy_task_store` may relocate it for a test platform, never skip it — `GPT-AUTO-CHECK-0059` P0-2). `legacy_task_store` (in `stockctl.toml` and in `host_deployment.v1`) names **where** the store is, never what may be skipped. |
| 4 | **Deployment manifest** (`host_deployment.v1`): `release_bundle` with the real `stock-runtime.exe`/`stock-execd.exe` digests, `legacy_root` = the repository that owns the retired Python deployment (must resolve), credential ownership as installed. Pass `--authority-root <repo>/data/state` so the marker lands where the fence reads. | `Deployment::load` refuses an unresolvable `legacy_root`, a dirty bundle or a credential contract violation. |
| 5 | `stockctl start <state-dir> --config stockctl.toml` — runtime boots first (verify rollback → inventory → cutover → open → verify_storage → select_release → observe_host), then execd, then the read model. | Marker exists: `<authority-root>\rust-authority.v1`. The runtime's own cold-boot inventory observes the task store through the same function as the supervisor's scan, so a service started **by hand** refuses on an unobserved store too (`cold boot inventory is incomplete`). Fence latched: `.venv\Scripts\python.exe -c "from stockbot.shared.legacy_retirement import rust_selected; print(rust_selected())"` → `True`; `python -m stockbot.app.runner` → `LegacyAuthorityRetired`. |
| 6 | `stockctl health` — `stockctl.json` SERVING with `legacy_scan_incomplete=false` and `legacy_attestation=not_needed` or `matched(N)`, both execution services RUNNING with `host_safety_verified=true` and `stock-surface.json` `STARTING`. `READY` is **not** reachable in this slice (`CALENDAR_LOADED`, `COMMON_TRUTH_HEALTH`, execd broker conditions have no producer yet) and the health document says so instead of faking evidence. | `stockctl health --json` (exit 1 on MISSING/STALE/legacy, and on `LEGACY_UNKNOWN` — a document that does not publish `legacy_scan_incomplete` is read as incomplete, and one that does not publish `legacy.attested` reports `legacy_attestation=unknown`). `absent(N unread)` means step 3's `legacy-attest` has not been run; `mismatch` means it must be run again. |
| 7 | **Rollback** = `stockctl stop`. Reviving the Python authority is an owner decision, never automatic: the fence stays latched while any of `rust-authority.v1`, `runtime.sqlite`, `execution.sqlite` exists in the state root. | `legacy_retirement.py` (`_AUTHORITY_ARTIFACTS`). |

### Rolling back to a previous ReleaseBundle

`IMP-95-100-RELEASE.md` §3's rollback is a seven-step procedure —
`NEW_RISK_DRAIN → COMPATIBILITY_RECONCILE → ARTIFACT_CHECKSUM →
ACTIVE_POINTER_SWAP → SERVICE_RESTART_IF_REQUIRED → BROKER_RECONCILE → READY` —
and it spans a drain, a pointer swap, a restart and a broker reconcile, so no
booting process can perform it for itself. A rollback deployment therefore
carries both halves:

- `rollback_from_revision` — the deployment revision being restored. The boot
  checksums the installed `stock-runtime.exe`/`stock-execd.exe` against that
  revision's bundle and refuses to start on a mismatch.
- `rollback_receipt` — `{ "path": ..., "sha256": ... }`, a content-addressed
  reference to a `host_rollback_receipt.v1` document. Its `steps` are replayed
  through `stock_runtime::release::RollbackPlan`, so a missing, partial,
  duplicated or reordered sequence, an artifact from another bundle, disagreeing
  digests, or a receipt that does not name this revision and both the previous
  and superseded bundle ids all refuse. Each step's `evidence_sha256` is the
  address of a `rollback_step_evidence.v1` object under
  `<state-dir>/rollback/evidence/<sha256>`; the `ARTIFACT_CHECKSUM` step
  additionally carries `artifact`, `release_bundle_id`, `expected_sha256` and
  `observed_sha256`, and its `expected_sha256` must be the digest the previous
  bundle recorded and the digest its evidence object names.

#### Step evidence

Each object repeats this rollback's revision and both bundle ids, carries a
`produced_at_ns` that must rise strictly across the seven steps, and names in
`source` the **durable record that step left behind**. The boot re-derives that
record's digest from the live store and refuses when the record is absent, names
another rollback, or says the step did not happen. There is no new producer
here: every record below is one the platform already writes.

| Step | `source.kind` | Record | `ref` | Refused when |
|---|---|---|---|---|
| `NEW_RISK_DRAIN` | `HUMAN_COMMAND_RECEIPT` | `human.sqlite` `human_commands` (immutable — `human_control.sql` triggers) | `command_id` | absent, not `APPLIED`, or a kind that does not stop new risk (`DRAIN`/`STOP`/`PAUSE_NEW_RISK`) |
| `COMPATIBILITY_RECONCILE` | `STATE_COMPATIBILITY` | the restored bundle's identity beside the `PRAGMA user_version` `runtime.sqlite`/`execution.sqlite` actually carry, and `stock_ipc::PROTOCOL_VERSION` | release identity | a database is absent, or the generation/identity differs |
| `ARTIFACT_CHECKSUM` | `RELEASE_BUNDLE_ARTIFACT` | the restored `ReleaseBundle` manifest | `stock-runtime` / `stock-execd` | the digest is not the one that bundle recorded, or the receipt checksums a different artifact |
| `ACTIVE_POINTER_SWAP` | `DEPLOYMENT_ACTIVE_POINTER` | `runtime.sqlite` `active_pointer` joined to its immutable `deployment_set` row | revision | the pointer does not name the restored revision, or that revision shipped another bundle |
| `SERVICE_RESTART_IF_REQUIRED` | `SUPERVISOR_LOCK_RECORD` | `<state-dir>/stockctl.owner.json`, written once when the supervisor took the lock | supervisor pid | no supervisor owns the directory, or it is a different one |
| `BROKER_RECONCILE` | `EXECUTION_RECONCILE_OBSERVATION` | `execution.sqlite` `execution_reconcile` | `reconcile_id` | absent, not `MATCHED`, or still unresolved |
| `READY` | `PUBLISHED_HEALTH` | `<state-dir>/health/stockctl.json` | `stockctl.json` | the document is absent, publishes no supervisor identity, or names a supervisor that does not own this directory |

`READY` is the one step with no byte-stable artifact: a health document carries
`observed_at_ns` and is republished every tick, so what is pinned is the
publisher's identity (`pid`, `start_time_ns`) rather than the document's bytes.
`stock_host::cutover::RollbackEvidence::from_*` builds each object from its
record and `publish` writes it atomically, so the executor that drives the
procedure and the boot that verifies it render the same bytes.

An unproven rollback does **not** kill the service — it produces no host sample,
so `host_safety_verified` stays false, `READY` is unreachable and `stockctl
health` exits non-zero, while health, drain and reconcile stay available to
finish the procedure. Every refused host sample names itself: the refusal code
is published on the snapshot as `fault` (`stockctl health` prints it as
`fault=<reason>`), and the next accepted sample clears it.

`stockctl reconcile`, `stockctl drain` and `stockctl stop` are all the same
audited path — a `HumanCommand` through `stock-human` and the authenticated
human pipe — and they are the only one: a raw console `RECONCILE` is refused,
and no file anywhere in the state directory can drain or stop the platform.
They therefore need the runtime's human pipe arguments:
`stockctl stop <state-dir> --namespace <n> --runtime-sid <sid> --account <id>`.

## Clock health (OPS-17, IN-0014 P0-6)

Durations, deadlines, retries and lease ages are on the monotonic clock. The
wall clock is read only to say what time it is, and every instant the host
publishes carries a clock-health verdict taken from **two** axes, both of which
must pass:

1. **Local self-consistency** — the wall reading against the monotonic
   projection of this process's lease anchor. Budget = the lease heartbeat
   interval. This catches a *step*: an NTP correction, an operator edit, a
   resume from sleep.
2. **External agreement** — the offset an authoritative time source measured.
   `src/clock_sync.rs` is an RFC 4330 SNTP client (plain UDP, 48-octet message,
   `offset = ((t2-t1)+(t3-t4))/2`, `delay = (t4-t1)-(t3-t2)`). It runs on its own
   thread, once at boot and then once per sample interval, so a slow or absent
   time server never delays the tick that renews the lease. All declared servers
   are asked and the lowest round trip wins. A reply is refused — never averaged
   in, never rounded to zero — when it is shorter than 48 octets, is not mode 4,
   is not version 3/4, carries LI = 3 (server unsynchronised), stratum 0
   (kiss-o'-death) or a reserved stratum, does not echo the exact originate
   timestamp that was sent, carries a zero transmit timestamp, or travelled
   longer than `max_rtt_ns`.

Axis 1 alone provably cannot see a machine that came up wrong: its wall and
monotonic clocks then advance together and the measured offset is zero forever.
That is why axis 2 exists and why no local comparison substitutes for it.

| `clock.status` | meaning | new risk | protect / reduce / exit / reconcile / drain / kill |
|---|---|---|---|
| `HEALTHY` | measured, inside `skew_budget_ns` and `max_age_ns` | admitted | callable |
| `UNKNOWN` | no measurement has ever been accepted | **refused** | callable |
| `SKEWED` | measured outside `skew_budget_ns` | **refused** | callable |
| `STALE` | newest measurement older than `max_age_ns` | **refused** | callable |

`clock.healthy` = axis 1 AND `status == HEALTHY`, and it is the single fact
`submit_execution_plan` and the OPS-15 `clock_healthy` gauge read. A failed
measurement does **not** discard the held one: it records `clock.sync_fault`
(`CLOCK_SYNC_NO_REPLY`, `CLOCK_SYNC_KISS_OF_DEATH`, …) and the held measurement
ages into `STALE` on its own, so ordinary packet loss does not stop trading and
a source that has genuinely gone away does. A skewed or unmeasured clock never
fences the writer and never takes away an exit.

Manifest field (`host_deployment.v1`, all defaults apply when `clock_sync` is
absent; an empty server list or a non-positive deadline refuses the boot):

```json
"clock_sync": {
  "servers": ["time.windows.com:123", "time.nist.gov:123"],
  "timeout_ns": 2000000000,
  "max_rtt_ns": 250000000,
  "skew_budget_ns": 1000000000,
  "max_age_ns": 300000000000
}
```

`skew_budget_ns` = 1 s is **`[U]` — unmeasured**. IN-0014 P0-6 requires an
allowed skew budget and names no number, and this repository holds no prior for
one; 1 s is the declared starting value and fixing it after measurement is a
manifest edit, not a code change. `max_age_ns` = five sample intervals, derived
from `MEASUREMENT_INTERVAL_NS`, not measured. On a domain-joined machine declare
the domain controller; on an isolated host declare the local time appliance.
Only `stock-runtime` runs the producer: it owns the one admission point for new
risk. `stock-execd` drives intents that are already durably admitted and
capital-reserved, and gating those would strand them.

## Composition and authority

- `service.rs`: `HostService` composes the existing `ServiceFsm`/`ShutdownPlan`.
  `step` accepts `Clock`, `ReadinessSource` and `StopSource`; `tick` accepts a
  deterministic time/evidence/stop sample. No hidden clock in composition.
- `service/durable.rs`: existing SQLite `initialize`, `load_session` validation,
  `enqueue`, `acknowledge_peer`, `persist_inbound`, `load_unacked`; existing
  `Session<Execution>` checkpoint/ambiguity rules. Semantic receipts reuse
  `idempotency_keys` under a host reconcile scope. No second IPC store/schema.
- `clock_sync.rs`: the RFC 4330 SNTP client above. No dependency on the rest of
  the host; `interpret` is pure and takes the two local instants as inputs.
- `research.rs`: `TrialSpec`/`ReproCapsule` registration on the same leased
  `runtime.sqlite` writer (`STRATEGY.md` §11, IN-0098). The kernel projects the
  rows (`stock_runtime::lake_pins`), `stock_domain::sqlite::research` stores
  them, and this module is the composition of the two; a writer of another role
  is refused. It is what makes the generation-8 authority that lake GC reads its
  pins from non-empty. No caller inside `HostService` yet — the runtime does not
  run trials; the offline research loop writes through
  `stockcore.{record_trial,record_capsule}`, which opens the same file under the
  same lease rules and is refused while this host holds it.
- `local.rs`: clock sampling, the clock-sync worker thread, local pipe task and
  bounded control/health I/O.
  Execution uses its own task/queues; telemetry/surface is not in its dependency
  path. Partial writes retain the stock-ipc connection-poisoning behavior.

Every inbound effect and consumer ACK watermark commits in one writer
transaction **before** an ACK can be returned. Every outbound frame commits
before transport sees it. Handshake peer ACK commits before narrowing replay.
Only unacknowledged frames replay; ambiguous/duplicate deliveries must verify
the durable logical receipt. Unsupported payloads fail closed. Outstanding
execution admission is bounded at 64 frames, local pipe queues at 32 messages,
stdin at 16 requests/1024 bytes each, health output at one snapshot. The OS tick
is 50 ms and connection/partial-frame deadline is 2 seconds; these are host
liveness defaults, not trading parameters.

Runtime schema readiness follows migration + SQLite quick_check. Empty domain
state can be recovered locally; nonempty state requires an injected recovery
producer. Calendar/common truth and execd credential/broker-read/reconcile/mode
evidence have **no production producer in this slice**. The default OS adapter
supplies none: runtime remains RECOVERING, execd STARTING. Connected IPC alone
cannot make either READY. Evidence is a complete current snapshot; producers
must withdraw expired evidence. Execd loss withdraws runtime broker truth and
handshake and degrades a previously ready instance.

The existing lease policy drives heartbeat cadence and missed-heartbeat limits.
Monotonic and persisted lease health are checked before renewal or mutation;
clock/lease/persistence failure latches fencing with no revival or early release.
An exclusive OS file lock supplements the existing PID/writer/fencing token,
preventing a second host (including a reused/same PID) from bypassing an active
owner. `may_reap` requires the existing child PID/start identity plus canonical
owner/parent/lease predicate; no process reaper is launched.

Shutdown blocks new risk first, flushes committed state, waits for durable IPC
handoff and pending orders/reservations, then releases the lease and stops.
Nonempty execd broker state additionally requires current credential/read/
reconcile evidence. Missing evidence leaves DRAINING with its lease held;
there is no forced-success timeout. An unreleased lease marks a dirty restart.
An abrupt process death leaves its SQLite lease to expire under the existing
policy (normally 30 seconds), then checkpoints/outbox/receipts are restored.

## Shadow execution adapter (`execution/shadow_adapter.rs`, IMP-80)

`ShadowExecutionAdapter` is the first non-test `ExecutionAdapter`. It answers the
three seam questions and nothing else: `preflight` projects one injected
`MarketSnapshot` into the four `PreflightInput` observations (a `STALE`/`MISSING`
lane and a quote-less continuous point travel through unchanged, so the gate
denies rather than the adapter guessing); `build_payload` emits the KIS
`order-cash` request — envelope `path`/`method`/`tr_id` plus the six-field body
`CANO`/`ACNT_PRDT_CD`/`PDNO`/`ORD_DVSN`/`ORD_QTY`/`ORD_UNPR`, the only order
payload canon in this repository (`stockbot/execution/brokers/kis_order_client.py`,
whose own header states those names are documentation-sourced and not
live-confirmed, so they are `[U]`); `simulate` runs all three `IMP-80` §9 arms on
one `MarketPath` and returns the REALISTIC arm as `OrderEvent`s (`Ack`, `Fill`
per simulated fill, `CancelRequested`+`CancelAck` for a TIF/session expiry, since
`OrderState` has no `EXPIRED`). All three arms are then written to
`execution_shadow_results` (execd, schema generation 5) by `DurableExecution::drive`
— one transaction, before the headline arm's fills enter the ledger, with the
submission instant and a `market_path_hash` digest of the tape they were priced on
— so the table, not `ShadowExecutionAdapter::arms`, is the authority for the
`IMP-80` §13 triple; `HostService::shadow_results` reads it back and
`ShadowExecutionAdapter::restore` seats it into a restarted process's projection.
The table is append-only (`UPDATE`/`DELETE` triggers) and its `intent_id` is a
foreign key into `execution_would_submits`, so no arm result can exist without the
payload the same chain wrote before `simulate` was reached. `observe()` produces the venue's own
`ReconcileObservation` at `ObservationScope::AllOrders` from execd's record
replayed through the same `reduce_order`, so no second state machine exists.

Declared, unmeasured parameters (`STRATEGY.md` §15, all `[U]`): the caller states
the `StressProfile`, both latencies, the session end, the broker lot size and the
`StaleThresholds`; the arms inherit `QUEUE_SHARE_PPM` 25% and `MAX_CARRY_POINTS`
5 from `stock-execution`; per-fill fees are rounded **up** to the account's money
scale, a stated convention until §15 U7 measures the real one. No arm result is
`calibrated` before `IMP-80` §8.

Gaps this slice does not close: `OrderEvent` still carries no arm, so the order FSM
and the position ledger see the REALISTIC fills alone and the other two arms are
read from `execution_shadow_results`; no composition root calls
`ShadowExecutionAdapter::restore` yet, so the restart projection is exercised by
`tests/shadow_adapter.rs` and not by a running process; `build_payload` refuses a
non-KR order (the overseas body needs an `OVRS_EXCG_CD` nothing here supplies)
and a non-`DAY` TIF (the KR body has no TIF field and `ORD_DVSN` has no sourced
IOC/FOK code); every observation — market tape, capital snapshot, venue symbol —
is injected and has no production producer yet.

## Validation and remaining integration

`tests/service.rs` exercises injected startup permutations, crash/ACK windows,
logical deduplication, rollback, protocol/partial-frame isolation, lease fencing,
clock jumps, ownership, pending shutdown, telemetry isolation and absent peers.
`tests/shadow_adapter.rs` drives the Shadow adapter end to end through
`HostService`: realistic-cost market fill with three diverging arms, limit
no-touch/queue-share partial with lot attribution, auction/halt/VI/closed denies,
session-end expiry, payload-and-event determinism, `ALL_ORDERS` reconciliation
against execd's book, stale/quote-less/unobserved refusals, and the three arms'
durability: all three rows written with the headline flagged, a byte-identical
triple restored after an execd restart, append-only `UPDATE`/`DELETE`/orphan
refusals, and the REALISTIC row's quantity and price matching the fill ledger.
`tests/process_service.rs` runs the exact built binaries with temporary DBs and
temporary pipe namespaces, including real Windows reconnect, controlled stop,
stdin EOF and blocked health output. `tests/research.rs` records a trial and its
capsule through the leased writer, restarts the connection and checks that the
pins produced from disk equal the pins produced from the in-memory
`TrialRegistry`. The SQLite bootstrap regression is
`stock-domain/tests/bootstrap_lease.rs`.

Offline validation (set `PROTOC` to the supplied local executable):

```text
cargo test --offline --locked -p stock-host -p stock-ipc -p stock-domain -p stock-runtime --tests
cargo test --offline --locked -p stock-host -p stock-ipc -p stock-domain -p stock-runtime -p stock-strategy --all-targets
cargo clippy --offline --locked -p stock-host -p stock-ipc -p stock-domain -p stock-runtime -p stock-strategy --all-targets -- -D warnings
cargo fmt --all --check
git diff --check
```

Remaining: production recovery/calendar/common-truth producers; credential and
broker read/reconcile adapters; real order/feedback domain consumers; SCM
identity/deployment/recovery; the supervised read model's own endpoint (the §14
HTTP/WS server exists only as the standalone `serve` mode over the legacy
importer) and its `human.sqlite` writer; HumanCommand audit/stockctl integration; retention/compaction of historical IPC and reconcile receipts;
operational soak/restore/live-dry evidence. No PLATFORM-100 gate is
declared complete merely because these host tests pass.
