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
--human-account <account>…` bind the human control pipe (`stock-human
<human-state-directory> <namespace> <runtime-sid>` is the client).
`--human-account` repeats once per account the deployment opened (one per
market); a command names one of them or is refused. Kill, pause, release,
resume and reconcile act on the account they name; DRAIN/STOP act on the whole
process under whichever served account records them;
`--boot <runtime boot inputs> --boot-sha256 <hash>` pin the provider/capability
composition. Execd refuses both groups.

Both execution services take `--shadow-config <path> --shadow-config-sha256
<hash>` ([Shadow deployment config](#shadow-deployment-config-shadow_configrs---shadow-config)):
the runtime then runs the Shadow runner and execd the Shadow venue. Without it
both behave as above.

## `stockctl packages` — the strategy registry in `runtime.sqlite`

```text
stockctl packages register <state-dir> <strategy.toml>...
stockctl packages activate <state-dir> <strategy_id@version[=ACTIVE|NO_NEW|RETIRED]>... --expected-revision N
stockctl packages list <state-dir>
stockctl packages rollback <state-dir> --to-revision N --expected-revision M
```

The operator path into the registry `stock_strategy::registry::store` gates
(`src/packages.rs`, golden `tests/stockctl_packages.rs`). `register` compiles
each source under `packages::context` — the builtin registries with
`stock_strategy::COMPILER_VERSION` / `ENGINE_VERSION` — and records it,
content-addressed: the same package again (a comment-only edit included) is
`ALREADY_REGISTERED` and writes nothing, and a batch is all-or-nothing (every
source is compiled, and replayed against its registered row, before the first
row is written). `activate` names the **full desired set**, one token per
strategy, each with its own state (`ACTIVE` when omitted); the new revision
deploys exactly those packages if `--expected-revision` is still the active
revision (`0` = nothing activated yet). `rollback` re-activates revision N's
membership as a new revision (IMP-95 §3: a new pointer, no rewritten row or
pin). `list` reads the active revision and its members.

Each outcome is **one JSON line** on stdout — `{"verb":"packages.<verb>",
"ok":true,…}` or `{"verb":…,"ok":false,"reason":<code>,"detail":…}` — and the
exit code is 1 unless `ok`. After the compare-and-swap the command is `ok` even
if reading the new revision back fails: `active` is then `null` and
`readback_error` says why, because the pointer moved.

**The platform is stopped.** `list` claims nothing and works while the platform
runs. The three writers claim `runtime.sqlite`'s writer lease as
`STOCK_RUNTIME`, and only a released lease (the row a clean stop leaves,
`pid = 0`): a lease naming a process — a running runtime, or one that died
without releasing it and whose next boot must still report the dirty restart —
is `LEASE_HELD` and is never taken over. The clock is read immediately before
the claim, and the lease is released after every command, refused or panicking
included. `runtime.sqlite` is never created (it is a cutover artifact; open with
`mode=rw`) and never migrated (another generation is `SCHEMA_GENERATION`; the
runtime migrates its own file with its repairs). Registry decisions record the
actor `stockctl:<Windows SID>` (`stockctl` off Windows).

**Gates**, all before the pointer moves: every package is re-proved from its
stored bytes (`load_spkg`) and must prove the package it was looked up as;
the store's pins, ABI window, execution semantics and feature contract; a
strategy the set **drops or re-versions** while it still has open lots
(`open_positions`, `qty_raw <> 0`) or open candidates (`candidate_record`,
`state <> 'CLOSED'`) on a package the set no longer loads is `OPEN_OWNERS` — an
older version held `NO_NEW` beside the new `ACTIVE` one (`S04@1.8.0=NO_NEW
S04@1.9.0`, FIX-1025 C6(c), table `deployment_held`, listed with `"held":true`)
keeps them on its own rules while the new version takes the new entries; a package any revision ever deployed
`RETIRED` cannot be `ACTIVE` or `NO_NEW` again (`RETIRED_TERMINAL` — register a
new version); `RETIRED` while the strategy owns open lots is
`RETIRE_WITH_OPEN_POSITIONS` (`packages::OpenLots`). `rollback` passes the same
gates for its target.

| reason | meaning |
|---|---|
| `USAGE` | malformed command line (a package named twice included) |
| `CLOCK` / `IDENTITY` | the host clock / the operator's Windows principal could not be read |
| `SOURCE_UNREADABLE` / `COMPILE_REFUSED` | a source cannot be read / the compiler refused it (`<stage>/<code>` in `detail`) |
| `RUNTIME_DB_MISSING` / `SCHEMA_GENERATION` | no `runtime.sqlite` the runtime initialised / another schema generation |
| `LEASE_HELD` / `LEASE_RELEASE` | the lease is not released / it could not be released after the command |
| `NOT_REGISTERED` / `DUPLICATE_PACKAGE` | no such `strategy_id@version` / that identity holds another package |
| `NOT_READY` | the package does not verify or is incompatible with this build (IN-0075) |
| `OPEN_OWNERS` / `RETIRED_TERMINAL` / `RETIRE_WITH_OPEN_POSITIONS` | the membership gates above |
| `STALE_REVISION` / `UNKNOWN_REVISION` | the expected revision is not active / the rollback target was never activated |
| `CORRUPT` / `STORAGE` / `REGISTRIES` | the ledger contradicts itself / SQLite failed / the builtin registries did not build |

The runtime's Shadow runner reads the active set at boot through
`HostService::active_set(packages::context(now))` — the same context the
packages were registered under here — so what is activated here is what it
loads, re-verified.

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

The HTTP/WS server of `plan/UI.md` §14 and the briefing read models of §15
(`src/surface_http*`). It is selected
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
| `GET /api/v1/briefing` | `ui.briefing.v1` (§15) |
| `GET /api/v1/sector-flow` | `ui.sector_flow.v1` |
| `GET /api/v1/calendar` | `ui.calendar.v1` |
| `GET /api/v1/events` | `ui.event_radar.v1` |
| `GET /api/v1/automation/summary` | `ui.automation.v1` (summary) |
| `GET /api/v1/candidates?view=top5\|full` | `ui.candidate_row.v1` — default `top5`; another `view` is `422` |
| `GET /api/v1/briefing/reports` | `ui.session_report_index.v1` |
| `GET /api/v1/briefing/report?date=&kind=[&sequence=]` | `ui.session_report.v1` — the last sequence by default; `422` for a malformed parameter (`date` must be a calendar date), `404` for no such brief; a body that breaks the contract is `200` with `data: null` and the reason on its file entry; a brief that cannot be read right now (contention, a vanished file) is `503` with `Retry-After: 1` |
| `GET /api/v1/briefing/report/facts?date=&kind=[&sequence=]&section=&label=[&offset=0][&limit=50]` | `ui.session_report_facts.v1` — `limit` 1–200; the brief must pass the body's checks (else `200`, `data: null`, the reason on its file entry); a missing section/label or a fact that is not a list is `404`; a failed read `503` |
| `GET /api/v1/market-context` | `ui.market_context.v1` — market-scope lake features (`MKT:KR` · `MKT:US`, `plan/DAT.md` DAT-22) |
| `GET /api/v1/market-session` | `ui.market_session.v1` — both markets' session from the boot calendars, computed on request (not a WS topic; see below) |
| `GET /ws/v1` | `{"type":"hello","seq","topics"}`, then `{"type":"invalidate","topic","snapshot_id","seq"}` for `safety`/`index_strip`/`symbols`/`briefing`/`sector_flow`/`calendar`/`event_radar`/`automation`/`candidates_top5`/`candidates_full`/`session_reports`/`market_context`. A client may send `{"type":"watch","market":"KR\|US","symbol"[,"venue","days"]}` / `{"type":"unwatch"}` (one instrument per client, ≤ 30 changes a minute): the server writes the collector's `ui_demand.v1` lease into the first `--runtime-state` and pushes `{"type":"live",market,symbol,watch,quote,day_bar,columns,bars,reload}` to that client whenever the collector's `live_view.v1.sqlite` cache changes (polled every 200 ms; `reload` = more than 240 minutes changed, ask the chart again); a refusal is `{"type":"live_error",code,message}` (`src/surface_http/live.rs`) |
| `GET /api/v1/instrument/chart?…&tf=M1\|M5[&ext=0\|1]` | intraday = lake `bars/…/tf=M1` merged with the collector's live cache (a lake minute wins); every row labelled `sessions[]` (`DAY`/`PRE`/`REGULAR`/`AFTER`) and `row_sources[]` (`LAKE`/`LIVE`), `forming_last`; `ext=1` adds the extended sessions (cache only — never the lake, never the runner); `D1` stays the regular session — its first page (and the `W1`/`MN1` roll-up, the drawer's mini chart) ends with the forming daily bar of the session not committed yet, summed from those regular minutes (`forming_daily`, `forming_last`; never across a basis cut, never an overlay input) |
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
RFC 3339 UTC — in a producer row or block passed through as written too: a
string under a time key (`*_at`, `*_utc`, `*_asof`, `as_of`, `asof`, `at`) is
re-spelled, one without an offset (ambiguous) or unparseable is `null` with the
reason in that object's `blank_reason`, and a date-only value stays a date. No
envelope is larger than 1 MB uncompressed: a larger `data` has its largest
lists cut from the end, the object holding a cut list gets `<key>_total_count`
and `<key>_truncated: true`, and `snapshot_id` is the hash of what is served.
A published reason names an absolute KST time — "마지막 export
2026-09-23 12:00:00 KST — …", "기준시각 〈KST〉 — 실시간 값 5분 기준 초과", "관측 〈KST〉 —
36시간 기준 초과" — never "N분 전", so a snapshot changes when a threshold is
crossed, not every minute; the ages stay in structured fields. The ported Python
sentences keep their own wording inside `legacy_import::rules` (the parity tests
compare them) and are rewritten when published.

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
VIX's 36 hours, a kill switch's `auto_release_at`, a scan's `scan_freshness`,
a candidate file's `expires_at` and the KST date (today's trade-event
partition, `today_kst`) — and the runner's liveness is a process-table fact.
`safety.surface_snapshot.age_sec` alone does not republish: it is the age at
`generated_at`. Each tick runs under `catch_unwind`; `importer.alive` turns
`false` when no tick has finished within three poll intervals (at least 5 s),
the finish being the wall clock at the tick's end (a long import does not age
it), and a stopped importer's reason names that time in KST.
No file is parsed while it is open (§15 D11 correction: a handle held through
the export's 0.6 s parse makes the producer's `os.replace` fail on Windows,
`WinError 5`): every file — the 150 MB export, a brief head, body or facts page
— is read whole (a brief head: its first 64 KiB) and closed, then parsed from
memory, the buffer released as soon as the parse returns. The export goes
through typed `serde` visitors that keep only the projected fields, reduce the
large lists as they pass (counts, the rows a model shows, the latest filing
day) and skip the rest with `IgnoredAny`; the length/mtime recorded are the
opened file's own. A Windows sharing violation keeps the previous import and
retries; five consecutive denials make the source `UNREADABLE` with one fixed
reason, so a lasting denial does not republish. The session-report bodies are
the one read made at request time (off the async threads); when the index or
the AI commentary date changes, the tick builds the latest brief of each kind
ahead, before its invalidations go out. The last eight bodies that were read
and passed are kept in an LRU keyed by (path, length, mtime, AI date); a
refused body is served but not kept, and a failed read is `503`.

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
  "워치독 점검 〈KST〉 — 낡음(점검 주기 N초의 3배 초과)".
- Path check: when the export's `producer_roots.state_dir_resolved` is not the
  state directory read here, `kill.active`, `entry.paused` and
  `pending_control_requests` are `null` with "경로 불일치 — 생산자 〈a〉 ≠ 표면 〈b〉".
  No env file is read to decide it.
- A stale export also sets the top-level `blank_reason`; each alert carries the
  export's time as `as_of`; an unknown `order_capability` is `null` + reason.
- Alert occurrences (§15 D12): `id` = first 16 hex of SHA-256 of
  `code|onset`, with `onset` (RFC 3339) and `onset_basis`. An alert that stays
  keeps the onset it began with (a re-armed kill switch is the same
  occurrence); one that clears is forgotten. A new alert is `PRODUCER` when a
  producer fact in force dates it — the kill switch's `activated_at` and the
  pause's `at` only while that file says `active: true`, a stale export's
  `generated_at_utc` + 5 min; otherwise `FIRST_SEEN` — a damaged export
  (`DATA_BROKEN`) the tick it was first seen, any other the first export that
  showed it. While the export is unreadable, the onsets of the alerts it
  reported are remembered (not shown). A restart begins a new `FIRST_SEEN`
  occurrence (accepted limit). The id does not change with `detail`.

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
| `kis_sector_master`, `us_universe_master` | `data/state/kis_sector_master.json`, `us_universe_master.json` | `UniverseReader` (index order, ranking, blank reasons); the §15 name dictionary | — |
| `us_shadow_book` | `data/us/state/us_shadow_book.json` | `UsEntryDenyReader._book` (pending legs, `band_state` counts), `UsShadowPerfReader._open_rows` (open positions) | — |
| `kr_trade_events`, `us_trade_events` | `data/{,us/}ledger/counterfactual/trade_events-<KST date>.jsonl` (today's partition) | `_iter_jsonl` + `AutoDeskReader._trade_event` (`FILL`/`PARTIAL_FILL`) | — |
| `market_briefs` | `data/state/market_briefs/**/*.json` | `MarketBriefStore.catalog` / `parse_market_brief` (head rules and messages at index time; section rules when a body is read) | — |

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
a backend value only: the row's `session_state` (night futures, perp);
everything else is `null` with a reason (a live KIS row: "행에 세션 값 없음 — 장
구분은 거래소 달력(ui.market_session.v1)").

**`ui.market_session.v1`** (`src/surface_http/market_session.rs`, `GET
/api/v1/market-session`, the T4 session chip) is computed on request from the
calendars the runner boots on — the deployment's `boot.json` calendar read
through `--shadow-config` (`ShadowConfig::market_calendar`): the KR open days
with their dated `kr_session_hours` (a KRX-cited CSAT day's 10:00 open) and the
NYSE rule. Per market: `state` (`SessionState` code), `session_date`, `day`
(`TRADING_DAY|WEEKEND|HOLIDAY|AD_HOC_CLOSURE`) + `day_reason` (the table names
no holiday, none is invented), the day's `phases[{state, from, until}]` and
`session_complete`, `special{note, changes[{boundary, standard, stated}]}` when
the day's hours differ from the standard table, `next{state, at}` (this day or
the next trading day, at most 14 days ahead), `calendar_revision`. No
deployment, an unreadable one, a market it does not trade or a date outside
the table is `NOT_READY` + reason — never closed. It replaced the legacy quote
worker's `quote_poll.json` session block, whose writer was deleted (STR-25 S3).

**§15 briefing read models** (`src/surface_http/briefing.rs`). Both markets
in one response (every row carries `market`; the screen filters). A block read
from one export section carries `state{status, health, error_code, as_of,
as_of_date, as_of_basis, blank_reason}` — the producer's `status`, the export
envelope's `health`/`error_code`/`as_of`; `as_of_basis` is `EXPORT_CUTOFF` when
the section's `as_of` is the export's `generated_at_utc` (the producer filled it
from the cutoff), else `SECTION`; a date-only `as_of` goes to `as_of_date`.
Staleness is only what a producer declares: the export's 5 minutes, a section
`health == STALE`, `scan_freshness` re-evaluated from the section's own time
(≤ 26 h fresh, ≤ 90 h recent), a candidate file's `expires_at`, and two
comparisons of producer dates: `session_summary.status = STALE` when the
interpretation's `kst_date` precedes the briefing `session_date`, and
`scan.before_session` when the scan's `trading_date` does. Names come from the
two universe masters (the producer's own name when the dictionary has none);
otherwise `name: null` and the row says why. URLs are carried only when
`https://`. No response carries a rule sentence — text a producer's rule
composes from the codes and numbers beside it (D4): a public-figure reaction's
`confirmation_ko` (for a reading that is no verdict — `PENDING`, `INCOMPLETE`,
`UNAVAILABLE`, `NOT_COLLECTED` — the text says why and becomes the block's
`blank_reason`), the calendar interpretation's `summary` and fixed
`counter_case`, the flow analysis's `headline`, `highlights` and each row's
`interpretation`; the codes and numbers they restate are carried, as are
producer disclaimers, status reasons, measurement-basis labels, source text
and AI output marked as such. `ui.briefing.v1`: header (`briefing_session`), gap forecast,
session summary (`interpretation`, marked AI), report status
(`market_briefs`, no bodies), research-only externals (night tokenized perps,
position consensus without `top_positions`/`recent_trades`, context signals:
the six scores farthest from 50; no tokenized-markets block since the Bybit
reads went, 2026-10-18).
`ui.sector_flow.v1`: KR sector RS, US sectors live and daily kept apart, board
flows (`as_of_session`), sector flows, the producer's price/flow analysis;
`us_flows: null` with `us_flows_blank_reason`; every sector, board and
analysis row carries `market`. A board's two z-scores and its
`foreign_cum{5,20}_kshares` come from the export's market context: KIS
`FHPTJ04040000` net-bought **quantities** in thousand shares (the producer
names the sums `foreign_cum{5,20}_krw`; the surface renames them). For
`flows.source_contract` `kis_market_investor(FHPTJ04040000)` a board has
`qty_unit: "THOUSAND_SHARES"`, `qty_unit_verified: true` and `z_basis` (what
the z-score is, in words); with any other or no source contract they are
`null` and why. The board's won amounts come from the KR market totals
(`investor_flow.py`, `market_investor_flow.v1`, the TR's `*_ntby_tr_pbmn` in
million won): `refdata::RefFiles::augment_sector_flow` adds `amount_session`,
`foreign_cum{5,20}_krw` and `institution_cum{5,20}_krw` (the last 5 / 20
settled rows × 1,000,000) with `unit: "KRW"`, `unit_verified: true` and
`unit_basis`; absent totals, a short history or a row without the amount
leave a sum `null` with why (never 0). The units (million won, thousand
shares) are the TR's, verified 2026-10-25 against the per-stock TR's spec and
the sum over every stock (`refdata::MARKET_FLOW_UNIT_BASIS`); a producer file
that states another verified unit gets no unit. `ui.calendar.v1`: US and KR
releases, both markets' earnings (`{KR|US}:EARN:{symbol}:{date}`), the foreign
schedule; `date` is the KST date of `at` (the producer's date when there is no
time); ordered by date, then time; `today_kst`. `ui.event_radar.v1`:
disclosures, KR/US news, public-figure posts (LOW excluded) and today's
ownership filings, newest first by instant (`at`, else `seen_at`, else the KST
midnight of `date`); `date` is the KST date of `at` (a filing without a time:
its filing date), the producer's filing date is `filed_date`; interpretation
from sources only (findings, the identity-matched document digest, the post
digest, stance and the reaction's `confirmation` code), never the template
sentences; title-based AI memos as `ai_note`; a post's shapes are fixed
(other keys pass; another shape is `null` with the reason): `key_changes` =
the digest's `key_points[]`, `{topic, point}` (`public_figure_digest._validate`:
`topic` one of the digest topics, `point` ≤ 300 characters), and
`reaction.axis_rows[]` = `{axis, label_ko, basis, p5, p30, gap}` from
`interpret_post_reactions` — `p5`/`p30` are the axis's percentage change
(percent, rounded to 4 places — not percentage points, not basis points) from
the close of the last 5-minute bar completed at or before the release instant
to the close of the latest 5-minute bar ending in the five minutes up to
release + 5 / + 30 minutes (`macro_reaction_collector.compute_reaction_points`;
`null` when no such bar); `US2Y` is the sign-inverted change of the 2-year note futures
price `ZT=F`, a yield-direction proxy, not basis points; `USDKRW` up = won
weaker; `p30` is the verdict window; `basis` names the series and `gap` says
why an axis has no value (no completed pre-release bar, or no bar covering
+30 minutes), else `null`;
`top5` = today's CRITICAL/HIGH disclosures and HIGH posts by importance then
time, topped up with MEDIUM. `ui.automation.v1`: holdings, waiting entries (KR
WATCHING + READY, US pending legs), `lane_counts{lane: count}` with the
producer's `lane_status{lane: {status, missing_capability}}` — a lane the
producer declares `UNSUPPORTED`, or one without an item list, counts `null`,
and `waiting_count` is `null` unless both waiting lanes are counted — today's
fills (`fill_partition_date`; a missing partition is 0 with the newest
partition named, an unreadable one or an unlistable ledger directory `null`),
and `as_of` with `as_of_basis` (KR `EXPORT_CUTOFF`, US `FILE_MTIME` — the book
has no write time). `ui.candidate_row.v1`: KR rows by `display_rank`, US rows
in file order (four columns); top 5 or all, published as two topics; the US
scan has no producer freshness rule (`freshness: null` + reason), and a US file
that fails the `data_quality`, scan-evidence or run-id checks shows
`funnel: null` with the reason (its rows stay). Session reports: the index
reads each brief only up to its `sections` key and keeps one brief per (date,
kind, sequence) — a body that passes, then the later `data_cutoff`, then the
later path; a body cuts list facts at 50 (`total_count`, `truncated`), carries
`ai{available, kst_date, blank_reason}` — `true` when the export's
interpretation `kst_date` is the report's `session_date`, `false` with
"해석 브리핑은 〈kst_date〉 것 — 이 리포트 날짜의 해설 이력 없음" otherwise, `null` with the
reason when there is no interpretation or no `kst_date` — and the facts page
returns the rest after the same checks.

**Lake market context** (`src/surface_http/market_context.rs`,
`ui.market_context.v1`). Not the legacy export: the collector jobs' market-scope
features in `data/lake/features` (`stockbot_io.jobs.ingest_market_context`,
`plan/DAT.md` DAT-22), read with sha256 verification for the current UTC month
and the twelve before it, a partition again only when its `CURRENT` moved; a
quarantined file makes the market's source `UNREADABLE`, never an empty
success. Per market: the latest row of every feature (value columns by kind,
`ts`, `available_at`, quality, `stale`, `market_closed`) and a series for VKOSPI,
KOSPI, KOSDAQ, the daily KOSPI fear-greed index and the CNN index (260 points,
change from the previous point, percentile rank within the window), rebuilt only
when a partition's generation moved; a feature restated under a higher
`feature_version` wins at the same instant (restated without a value, the instant
leaves no series point). Each value names its age rule
(`stale_rule`): KR follows the KRX sessions of `stock_data::calendar::session`
and the collector's `kr_mkt_open_day` holiday verdicts (values that move only in
the session are 15 minutes old at most in it and the last session's close
outside it, marked `market_closed`; daily closes — the KRX close counts of
advancers and decliners (`kr_breadth_*_close`) among them — are due the morning after;
pre-open expectations stand until the open), the US values 36 hours. The
market's `health` leaves out the pre-open expectations, the day verdicts and the
optional daily fear-greed components.

Tests: `tests/surface_read_models.rs` (Python parity against
`tests/fixtures/legacy/python_expected.json`, goldens in
`tests/fixtures/legacy/golden/`, one reproduction per adopted review finding,
missing/corrupt/stale/empty inputs), `tests/surface_briefing.rs` (§15: Python
parity for `scan_freshness`, the lane/holding/fill/US-book counts, the US
candidate reader and the brief catalog; goldens of every model; the top-5 rule,
the two date comparisons, the report cap and facts page, identity and damage
of the candidate file, alert occurrence ids; one reproduction per adopted
finding of the stage-1 review — onsets in force, unknown lane counts, an
unlistable ledger, the US funnel and freshness, passed-through times and
markets, event dates, the report `ai` block, briefs built ahead and only good
ones kept, rule sentences in no response, the unit of the board flows, the
shapes of a post), `tests/surface_market_context.rs` (lake market context:
rows committed the collector's way, latest values and series, the KR session and
holiday verdicts, missing and quarantined partitions, a moved generation, the
golden the desk fixtures read) and `tests/surface_http.rs`
(envelope and re-hash, weak `ETag`/`304`, br/gzip/identity negotiation and
`Vary`, `404`/`405`/`422` (a non-calendar date), `503` + `Retry-After` for a
brief that cannot be read now, a refused brief's facts page, `Host`/`Origin`
guards, static files, `503` and immutable compressed assets, WS
hello/invalidate, a non-reading WS client dropped over a real socket, bind
refusal and the supervised path of `serve` alone). The fixture sources under `tests/fixtures/legacy/sources/` are
synthetic; the §15 part is rebuilt by
`.venv/bin/python rust/stock-host/tests/fixtures/legacy/gen_stage1_sources.py`
(the producer's own section builders on synthetic inputs, then its
`_finalize_surface_snapshot`). Regenerate the Python expectations with
`.venv/bin/python rust/stock-host/tests/fixtures/legacy/gen_python_expected.py`
(it calls the real dashboard functions) and the goldens with
`STOCK_HOST_UPDATE_GOLDEN=1 cargo test -p stock-host --test surface_read_models --test surface_briefing`
(review the diff).

The importer is transitional: it retires at S8 H, when the same read models
switch to the Rust runtime's own source.

## The collector under `stockctl` (`stock-stream <state-dir>`, `composition/hot_set.rs`)

`stock-stream` is the KIS websocket collector that commits the intraday `S1`
bars (and, with `--quotes`, the KRX book) the Shadow runner's tails read. Under
`stockctl` it is a fourth, optional child, declared by a `[collector]` table:

```toml
[collector]
exe = 'C:/stock/bin/stock-stream.exe'   # optional: default = stock-stream.exe beside stockctl
args = [
  "--env-file", 'C:/stock/env/stream.env',        # KIS_QUOTE_* (account-less) preferred
  "--market", "KR",                               # or "KR,US"
  "--calendar", 'C:/stock/deploy/boot.json',      # the runtime's boot document (its `calendar`)
  "--lake-root", 'C:/stock/data/lake/canonical',  # the shadow config's lake_root
  "--quotes",                                     # KRX book → quotes.v1 (runner.quotes = LAKE)
  # "--us-venues", 'C:/stock/deploy/us_venues.json',  # {"AAPL":"NAS"} for bare US tickers
  # "--symbols", "KRX:005930",                        # operator ON_DEMAND_UI extras
]
```

The supervisor starts it with the state directory first, like every child
(`stock-stream <state-dir> …`), which selects the supervised mode:

* **Sessions.** It serves each market's window in turn, from the boot
  document's calendar in the market's own zone: KR 08:50–15:40 KST (continuous
  open − 10 min … session complete + 10 min), US 09:20–16:10 ET (13:10 on an
  early close; 22:20–05:10 KST in summer, 23:20–06:10 in winter). Each window
  gets its own session date, pipeline, HOT set with the whole 40-subscription
  cap and connection; between windows no socket is held. A date the KR table
  does not cover is `CALENDAR_UNKNOWN`, never a holiday.
* **HOT set.** The runtime's Shadow runner writes `<state-dir>/hot_demand.v1.json`
  (`composition/hot_set.rs`, atomic, rewritten on change and every 30 s): open
  lots → `OPEN_POSITION`, working entries and a person's unplaced order →
  `PENDING_ORDER`, `OBSERVING` / `SCENARIO_READY` candidates →
  `ENTRY_NEAR_CANDIDATE` with their distance to `E` in ATR (FIX-1021 §2-5: the
  socket takes the held names and working orders, then the candidates nearest
  `E`, none beyond one ATR; the ten-level book only for held names; FIFO from
  the instant they began observing, then the id). The collector polls it every 2 s and lets the IN-0065
  allocator decide what fits: KR costs 2 feeds per instrument, 3 with
  `--quotes` (≈13 instruments), US 2. Every demanded instrument is listed in
  the collector's health with `SUBSCRIBED`, `REJECTED` (+ allocator reason) or
  `UNSUPPORTED` (+ why) — what does not fit has no intraday facts and the
  runner reads it as not ready. A feed KIS refuses holds its instrument out
  for 5 minutes. A subscription is held only once KIS acknowledges it; a
  refused unsubscribe reconnects the socket (GPT-AUTO-CHECK B-0016).
* **Ids.** A demand id is read as its wire identity: `KRX:005930` or `005930`
  (KR), `NAS:AAPL` / `NYS:…` / `AMS:…` (US), or a bare US ticker with its venue
  from `--us-venues`. Anything else is `UNSUPPORTED`, never guessed. The bars it
  commits are keyed by the raw ticker (`005930`), as before.
* **Control.** `HEALTH` prints its snapshot; `DRAIN`/`STOP` and the end of its
  stdin (the supervisor is gone) close the socket, close the open second,
  commit what is held and exit 0. Logs go to stderr.
* **Supervision.** Started after the read model (gate: `lifecycle_state`
  `STARTING` — it declares no readiness), told `STOP` first at shutdown,
  restarted under `restart_limit`/`restart_backoff_ms`, and — owning no
  execution state — a collector that exhausts the budget is a failed row in
  `stockctl health`, never a failed platform. A collector left by a crashed
  supervisor is reaped from `stockctl.collector.json` under the reaper's rule
  (parent gone, identity pid+start time, heartbeat older than the lease TTL).

`stockctl health` gives it the fifth row, `stock-stream.json`, whose status is
its `collector_state`. Green only for `IDLE` (no window, or nothing demanded)
and `STREAMING`; `CONNECTING`, `FEED_STALE`, `DEMAND_MISSING`, `DEMAND_STALE`,
`DEMAND_INVALID`, `CAPACITY_BREACH` (an open position without a feed),
`SESSION_FAILED` (e.g. a refused approval, retried every 60 s) and
`CALENDAR_UNKNOWN` fail the report.

## The Toss account reader under `stockctl` (`stock-broker-view <state-dir>`, crate `stock-broker-view`)

The real Toss account, **read only**, in one Rust process. It replaces the
Python pair `scripts/ops/toss_position_poller.py` (credentialed GET) +
`scripts/ops/toss_snapshot_consumer.py` (keyless follow-up) and their JSON
files with one store the desk's account page (`ui.account.v1`) reads.

```toml
[broker_view]
exe = 'C:/stock/bin/stock-broker-view.exe'   # optional: default = beside stockctl
args = [
  "--repo-root", 'C:/Users/ddolm/orca/stockbot-v3',  # the store: <repo>/data/state/toss_account.sqlite
  "--env-file", '<the dedicated Toss env file>',     # exactly TOSS_CLIENT_ID, TOSS_CLIENT_SECRET
  "--salt-file", '<the pseudonymisation salt file>',
  "--account-seq", "1",
]
```

`stockctl deploy init` renders it from the operator file's `[broker_view]`
(`env_file`, `salt_file`, `account_seq`; paths passed through, never read).

* **Authority.** Four `GET`s (`/api/v1/accounts`, `/holdings`, `/buying-power`
  KRW+USD, `/orders` OPEN+CLOSED history, ≤ 5 pages) and the OAuth
  client-credentials `POST`. The client has no other request builder; every
  call is recorded and re-checked against the allowlist before a commit
  (`order_endpoint_calls` in each attempt row). The env file must hold exactly
  the two Toss keys — a KIS key or a trading flag refuses the start. No value
  of it, the salt, the token or the raw account number is printed. The token
  lives in memory until 30 s before it expires.
* **Cadence.** One cycle at start, then every 90 s while a KR (08:00–20:00 KST)
  or US (04:00–20:00 ET) weekday window is open and every 300 s otherwise, or at
  once when a JSON marker lands in `data/state/toss_refresh_requests/` — the
  Python poller's rule.
* **One cycle.** attempt `STARTED` → accounts → holdings → buying power →
  snapshot (the Python identities: `snapshot_id`, `position_id`, `event_id`,
  `sync_id`, and Python's `Decimal` text) → diff against the latest (events
  another receipt recorded are dropped) → attempt `COMMITTING` → receipt +
  events + snapshot in **one** transaction → order history upsert → attempt
  `SUCCEEDED`. Then the consumer's follow-up: a `NEW` position opens its entry
  review and queues an `analyze_symbol_job.v1` in `data/state/analysis_jobs/`
  (the queue `data_jobs/company_analysis.py` drains), `INCREASED` counts a
  scale-in; today's `toss_pnl_sample.v1`; today's `capital_snapshot.v2`
  (holdings from the positions, USD ones at the rate; USD/KRW from Yahoo only
  when USD cash or a USD holding ≠ 0 — the v1 samples kept from before
  2026-09-28 left the US holdings out, `stock-broker-view recompute-capital`
  restates the later ones) and at most one `capital_flow.v1`; the buy-score
  freeze (the current analysis and its stored
  `company_analysis_scores.v1` from the analysis lake, `data/lake/analysis`
  `analysis_deep` · `analysis_scores` — a score document that lags its analysis
  freezes nothing that cycle; a lake that cannot be read fails the step). The
  consumer's legacy surface rebuild is gone: `surface_snapshot.json` has its own
  producer (`surface_refresh`, every 2 min) and the account page reads the store.
* **Store.** `data/state/toss_account.sqlite` (WAL, schema `toss_account.v1`):
  `snapshot_latest`, `snapshot_history` (each distinct `snapshot_id`),
  `sync_receipts` + `position_events` (the event id is the de-duplication
  key), `sync_attempts`, `orders`, `entry_reviews`, `pnl_samples`,
  `capital_samples`, `capital_flows` (append-only). Each row keeps the document
  the Python pair wrote as a file. The desk opens it read-only and re-reads it
  when `PRAGMA data_version` moves. Growth ≈ one attempt + one receipt row per
  cycle (≈ 1 KB; ≈ 0.5 MB a day at the live cadence).
* **Health.** `stockctl health` row `stock-broker-view.json`, status =
  `broker_state`: green only for `SYNCED` (the last sync committed);
  `PENDING` (no cycle yet), `SYNC_FAILED` (Toss/transport/contract — retried
  on the next cycle), `CREDENTIALS_REFUSED`, `STORE_UNAVAILABLE` fail it. A
  credential or store refusal keeps the process up with the reason in its
  health (retried at each due time) instead of a restart loop.
* **Supervision.** As the collector: started after it (gate: serving),
  told `STOP` before it, restarted under `restart_limit`, never the reason the
  core goes down; orphan record `stockctl.broker_view.json`.
* **Measured** (2026-09-28, release build, one US holding, 100 orders, live
  GETs into an isolated root): working set 19 MB, private 5.5 MB, flat between
  cycles; a cycle 1.1–2.1 s wall (0.9–1.6 s sync), 0.09 s CPU for two cycles.
  The Python pair at the same time: poller 27 MB WS / 37 MB private (332 s CPU
  in 1.2 h; sync median 7.3 s, p90 211 s — it re-read all 24k receipt files
  every cycle), consumer 724 MB WS / 2,374 MB private (977 s CPU in 1.2 h).

### Moving the account over (one order; the lead runs it)

1. Build and install `stock-broker-view.exe` beside `stockctl.exe`; regenerate
   the deployment with `[broker_view]` in the operator file (`stockctl deploy
   init`), or add the table by hand to the installed `stockctl.toml`.
2. `stock-broker-view --contract-check --repo-root <repo> --env-file … --salt-file …`
   — the credentials load and the store opens; no network call.
3. Stop the Python poller and consumer (their own PIDs; identities =
   command lines with `scripts/ops/toss_position_poller.py` /
   `toss_snapshot_consumer.py`, cwd = the repository) — and whatever launches
   them (`scripts/ops/stock_desk.py --ensure`) must not start them again.
4. `stock-broker-view migrate --repo-root <repo>` — writes
   `data/state/toss_account.sqlite` (refuses if it exists), reads every legacy
   file back and prints per table: seen / accepted / skipped / stored and the
   two SHA-256 digests; exit 0 only when every table is equal. Measured on the
   operational data: 24,356 attempts, 24,036 receipts (3 events), 100 orders,
   2 reviews, 43 P&L samples, 14 capital samples, 0 flows — all equal, 52 MB;
   9 s warm, 206 s with a cold file cache.
5. Start it under `stockctl` (the stack restart that loads the new
   `stockctl.toml`), or `stock-broker-view --once …` for one manual cycle.
6. Check: `stockctl health` row `stock-broker-view.json` `SYNCED`; the desk's
   account page `broker.status` `LIVE` with `source.files[].path`
   `data/state/toss_account.sqlite#…`; `snapshot_id` equal to the last Python
   snapshot's when prices did not move.
7. The legacy files (the snapshot JSON, `toss_orders/`, `toss_entry_reviews/`,
   `toss_pnl_samples/`, `capital_samples/`, `capital_flows*.jsonl`,
   `external_broker_sync_receipts/`, `toss_followup_requests/`) are no longer
   written; their deletion is a separate, approved step.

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
| 5 | `stockctl start <state-dir> --config stockctl.toml` — runtime boots first (verify rollback → inventory → cutover → open (one quick_check) → select_release → watch_integrity → observe_host), then execd, then the read model. | Marker exists: `<authority-root>\rust-authority.v1`. The runtime's own cold-boot inventory observes the task store through the same function as the supervisor's scan, so a service started **by hand** refuses on an unobserved store too (`cold boot inventory is incomplete`). Fence latched: `.venv\Scripts\python.exe -c "from stockbot.shared.legacy_retirement import rust_selected; print(rust_selected())"` → `True`; `python -m stockbot.app.runner` → `LegacyAuthorityRetired`. |
| 6 | `stockctl health` — `stockctl.json` SERVING with `legacy_scan_incomplete=false` and `legacy_attestation=not_needed` or `matched(N)`, both execution services RUNNING with `host_safety_verified=true` and `stock-surface.json` `STARTING` (and, with a `[collector]`, `stock-stream.json` `IDLE` or `STREAMING`). Green is **serving only** (GPT-AUTO-CHECK A-0070/B-0072): a runtime or execd that is `DEGRADED`, `DRAINING` or `STOPPED`, or a read model in any state but `STARTING`, fails the report with that state as its status. `READY` is **not** reachable in this slice (execd's `EXECUTION_MODE_LOADED` has no producer yet — in Shadow its `CREDENTIAL_HEALTH`, `BROKER_READ` and `RECONCILE` are stated from the venues' own books, `shadow_config::VenueReadiness`; `CALENDAR_LOADED` and `COMMON_TRUTH_HEALTH` have one only while the runtime runs the Shadow runner, `--shadow-config`) and the health document says so instead of faking evidence. | `stockctl health --json` (exit 1 on MISSING/STALE/legacy, and on `LEGACY_UNKNOWN` — a document that does not publish `legacy_scan_incomplete` is read as incomplete, and one that does not publish `legacy.attested` reports `legacy_attestation=unknown`). `absent(N unread)` means step 3's `legacy-attest` has not been run; `mismatch` means it must be run again. |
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
| `BROKER_RECONCILE` | `EXECUTION_RECONCILE_OBSERVATION` | `execution.sqlite` `execution_reconcile` — the broker read recorded after the restore (복원 뒤 증권사 조회 기록됨, FIX-1025 A12); its verdict is not a gate | `reconcile_id` | absent, or a human handoff was never applied |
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

## Monday cutover — `stockctl deploy init` (`src/deploy.rs`)

The runbook above needs five files that pin one another — `boot.json` (whose
runtime snapshot pins its own registry, fault profile and calendar),
`shadow_config.json` (pins the boot digest), `host_deployment.json` (names the
`ReleaseBundle`), and `stockctl.toml` plus `stockctl.first-boot.toml` (pin the
shadow config digest) — and the collector's `us_venues.json`. None is written
by hand:

```text
stockctl deploy init <operator.toml> [--at <RFC 3339>]
```

reads one operator file (`stock_deploy_operator.v1`; the complete Monday file
is [`deploy/operator.example.toml`](deploy/operator.example.toml) — replace the
three SIDs), writes the files into its `paths.output_dir`, loads each back
through the loader that reads it on the day (`BootInputs::load`, the
collector's `schedule::calendars_from_boot` and `load_us_venues`,
`ShadowConfig::load`, `Deployment::load`, `supervisor::config::Config::parse`),
then **rehearses the runtime's boot** in a scratch state directory it removes
afterwards: a clean-stop `runtime.sqlite`, the packages registered and activated
through `packages::{register, activate}`, the accounts opened and
`Runner::boot` over the real lake. It prints every digest, the bindings, what
the packages declare that nothing produces, the rehearsal's D1 depth per market
and the ordered commands below. `--at` rehearses as of another instant (the
cutover's): a D1 generation is knowable from its commit instant, and a first
boot's backfill admits what is knowable at the boot instant (a restart keeps
the instant the journal's runner took). A market whose history the rehearsal's
runner holds none of refuses, naming the commit instants against the boot's;
instruments of a market that hold none are listed as a warning — never a
silent zero. A refusal writes nothing when it
comes before the files are rendered, and names the file and loader otherwise.
It starts no process, opens no socket and never reads the collector's env file.

What it derives, and from where:

| output | rule |
|---|---|
| bindings per market (`kr-s1`, `us-structure-zones`, …) | compiled from `paths.packages` (`packages::context`): `OHLCV.S1` always (the tails), every other intraday `OHLCV.<TF>` a package declares as a `REGULAR_ONLY` bar lane, `OHLCV.D1`/`W1` (daily feed, backfill, weekly lane), every capability a package declares that `derive.rs`/`derive_acc.rs` derive, and `FEATURE.atr_14` (read by `discovery.rs` and `manage.rs`, declared by no package). S04 + ACC today: `S1 M15 M30 H1 D1 W1 FEATURE.atr_14 STRUCTURE.BREAKOUT STRUCTURE.ZONES SESSION.ACTIVITY BENCHMARK.MA50_MA200 HIDDEN_GEM.GRADE CALENDAR.TRADING_DAYS THESIS.INVALIDATION ACCUMULATION.TRANCHE_DUE`, the same list for KR and US (`HIDDEN_GEM.GRADE` and `THESIS.INVALIDATION` from `paths.acc_inputs`, `composition/acc_inputs.rs`; ④ and the weekly tranche schedule per the owner's 2026-09-27 ruling). A declared capability nothing produces (ACC's `PROMOTION.SWING_TO_ACCUMULATE` — condition ② has no source — and `SECTOR_RS.MAP`) is bound to nothing and listed: the package stays `DATA_NOT_READY` on it |
| route semantics, freshness, providers | stated once per capability (`[capabilities."<id>"]`, mirrored to every market) and per provider (`[providers.<id>]`: registry budget and fault row); the generator refuses a missing or an extra entry. The example's freshness is the tightest `max_staleness_ms` S04/ACC declare (session time); `S1` and `FEATURE.atr_14` are `[U]` |
| calendar | KR = the file's `kr` days over `[calendar] start..=end`, which must reach the Monday of the KR `daily_history_from` (the backfill and the weekly lane refuse a day the table does not hold); the kernel's `KR_AD_HOC_CLOSURES` still close 2026-06-03 and 2026-07-17 (a warning). US = the NYSE rule (`calendar.us` absent: the collector's `--calendar` reader takes no US table); the file's `us` days and `us_early_closes` must agree with the rule over the range, or it refuses |
| universe | instrument ids are the lake's **raw** tickers (`005930`, `AAPL`). `{ source = "LAKE_D1" }` = every id with a committed `D1` row from `daily_history_from` through the last session before today (KR; the benchmark excluded); `{ source = "FILE", path }` = a `stockbot_universe.v1` file whose ids must each have such a row (a prefixed `NAS:AAPL` is refused), US exchanges from `kis_excd` `NAS`/`NYS`/`AMS` → `NASD`/`NYSE`/`AMEX`, the collector's `us_venues.json` from the same codes. Every row the backfill will read goes through `lake_daily::daily_fact_labelled` first: a row it refuses (a closed day, a day the calendar does not know, a bar received before its session completed) refuses the deployment, all of them listed; a row labelled off its session's regular open (the KRX board's 10:00 on a delayed-open day) is read by its session date and counted in a warning (DAT-6) |
| benchmarks | `benchmarks.v1.json` → `runner.derivations.benchmarks` (context, never `instruments`); fewer than 200 D1 rows is a warning (the gate stays unknown) |
| shadow config | accounts as stated; `TAIL` feeds, daily feeds and daily history per market on `GENERATION_COMMIT`; `quotes` `LAKE` with the collector's 16 buckets; venues with `shadow_config.rs`'s stated `[U]` priors (lot 1, no added latency, stress ×2/÷2/×2 + 1,000 ppm, routing `SHADOW-BOOK`/`01`, 16 S1 buckets); `trial.universe_snapshot` = `instruments-sha256:<digest of the instruments array>` |
| `stockctl.toml` | exes in `install_dir`; runtime `--deployment --authority-root --pipe --runtime-sid --execd-sid --human-pipe --human-sid --human-account --shadow-config --shadow-config-sha256`, execd the same less the human pipe, surface `--deployment`; `[collector]` `--env-file --market KR,US --calendar <boot.json> --lake-root --quotes --us-venues`; with an operator `[broker_view]`, `[broker_view]` `--repo-root <paths.repo> --env-file --salt-file --account-seq` (Shadow file only); `restart_limit` as stated (the example's 10: the collector runs for weeks, each restart waits `restart_backoff_ms`) |
| `stockctl.first-boot.toml` | the same platform without `--shadow-config` and without the collector: it creates `runtime.sqlite` so the packages can be registered before the runner first boots — a runner boot that fails leaves the writer lease held, which `packages register` never takes over |

The desk's HTTP server is **not** a supervised child: `stockctl` starts
`stock-surface <state-dir> --deployment …`, which serves no HTTP by design; the
§14/§16 read models are `stock-surface serve`, started by hand (step 9).

### The order (Windows, `C:/stock`; runbook steps in brackets)

1. **Build and install.** `cargo build --release -p stock-host -p stock-stream`,
   then copy `stockctl.exe`, `stock-runtime.exe`, `stock-execd.exe`,
   `stock-surface.exe`, `stock-human.exe`, `stock-stream.exe` and
   `release_bundle.exe` into `C:/stock/bin`.
2. **Calendar export** reaching back past the backfill (`calendar_2026H2.json`
   starts 2026-06-01; `daily_history_from = 2025-06-02` needs 2025):
   `.venv\Scripts\python.exe -c "import json,exchange_calendars as xc; s,e='2025-01-02','2027-03-31'; d={}; [d.update({k:[x.strftime('%Y-%m-%d') for x in c.sessions_in_range(s,e)], k+'_early_closes':[x.strftime('%Y-%m-%d') for x in c.early_closes if s<=x.strftime('%Y-%m-%d')<=e]}) for k,c in (('kr',xc.get_calendar('XKRX',start=s,end=e)),('us',xc.get_calendar('XNYS',start=s,end=e)))]; json.dump(d,open('C:/stock/etc/calendar_2025_2027.json','w'))"`
3. **ReleaseBundle** [4] — from a **clean** checkout of the release commit
   (`release_bundle` refuses a dirty tree, and the working repository carries
   untracked files): `git worktree add C:/stock/src <commit>`, then
   `C:/stock/bin/release_bundle.exe --repo C:/stock/src --target x86_64-pc-windows-msvc --out C:/stock/deploy/release-bundle.json --artifact-dir C:/stock/bin --python-version <3.12.x> --stockcore-wheel C:/stock/wheels/stockcore-0.1.0-cp312-abi3-win_amd64.whl --asset-manifest <the desk build's file>`.
4. **Generate** — `C:/stock/bin/stockctl.exe deploy init C:/stock/etc/deploy.toml --at 2026-09-28T07:30:00+09:00`
   (and again without `--at` on the day). Resolve every refusal; read the warnings.
5. **Legacy preconditions** [0–3]: book flat, daemons stopped (a live
   `stock_analysis_worker` refuses the start), read-only consumers outside the
   legacy tree, then as administrator, once for this state directory:
   `stockctl legacy-attest C:/stock/state --config C:/stock/deploy/stockctl.toml`.
6. **First boot = the cutover** [5–6]: `stockctl start C:/stock/state --config C:/stock/deploy/stockctl.first-boot.toml`
   (foreground; its own console), then in another console
   `stockctl health C:/stock/state --config C:/stock/deploy/stockctl.first-boot.toml`
   (runtime/execd `RUNNING`, surface `STARTING`, marker in `authority_root`), then
   `stockctl stop C:/stock/state --namespace stockbot-shadow --runtime-sid <runtime_sid> --account KR --config C:/stock/deploy/stockctl.first-boot.toml`.
7. **Packages**, platform stopped:
   `stockctl packages register C:/stock/state <repo>/strategies/packages/S04_SWING_BREAKOUT/1.0.0/strategy.toml <repo>/strategies/packages/ACC_HIDDEN_GEM/1.0.0/strategy.toml`,
   then `stockctl packages activate C:/stock/state S04_SWING_BREAKOUT@1.0.0 ACC_HIDDEN_GEM@1.0.0 --expected-revision 0`
   (`packages list` to confirm).
8. **Shadow start** [5–6]: `stockctl start C:/stock/state --config C:/stock/deploy/stockctl.toml`
   (stderr: `SHADOW_RUNNER_BOOTED`, `SHADOW_VENUE_OPENED` with the config digest),
   then `stockctl health C:/stock/state --config C:/stock/deploy/stockctl.toml` —
   green adds `stock-stream.json` `IDLE` (outside a window) or `STREAMING`.
9. **Desk**: `C:/stock/bin/stock-surface.exe serve --repo-root <repo> --runtime-state C:/stock/state --shadow-config C:/stock/deploy/shadow_config.json`.
10. **Rollback** [7]: `stockctl stop C:/stock/state --namespace stockbot-shadow --runtime-sid <runtime_sid> --account KR --config C:/stock/deploy/stockctl.toml`.

`deploy init` prints steps 6–10 with the operator file's own paths and
identities. Golden: `tests/deploy.rs` (a KR + US lake, S04 + ACC, every loader
and the rehearsal; a prefixed id and a calendar short of the backfill refuse
before anything is written).

### Data jobs that replace the analysis worker (step 5)

Step 5 stops `scripts/ops/stock_analysis_worker.py` (a live one refuses
`stockctl start`), and the legacy runner has been stopped since 09-23. The desk
still reads files those two wrote (`stock-surface serve`, `LEGACY_IMPORT`), so
each producer the desk needs runs as a scheduled **data job**:
`scripts/ops/data_jobs/<job>.py`, one idempotent run per trigger, no trading
authority (no retired module, no fenced store, no trading credential in the
process — the env file is read with every `KIS_*` name except `KIS_QUOTE_*`/
`KIS_ENV`, every `TOSS_*` name and the trading flags dropped), its own lock (an
overlapping launch is a logged skip, exit 0), a log under
`data/state/logs/<job>/`, exit 0 ok · 1 config · 2 provider · 3 write · 5
fenced. The interpreter is `C:\stock\venv-desk` (outside the legacy tree, like
`ingest-daily.cmd`); every task calls the template
`scripts/ops/data_jobs/data-job.cmd` copied to `C:\stock\bin`:
`C:\stock\bin\data-job.cmd <job> [args]`. The fence was checked, not assumed:
before this, `stockbot/surface/surface_export.py` imported the retired
`stockbot.app.runtime.control_requests` at module level, so the surface export,
the retired `scripts/analyze_stock.py` (company analysis is now `stock-analysis company-kr` /
`company-us`, `stock_analysis::company_kr` · `company_us`) and `scripts/ops/toss_snapshot_consumer.py` could
not be imported once the Rust marker existed; that read is now lazy and says
"retired" after cutover (`tests/unit/test_data_jobs.py` loads every job under
`STOCKBOT_TRADING_AUTHORITY=rust`).

| job | writes (desk source) | market | phase | local time (Task Scheduler, KST) | command |
|---|---|---|---|---|---|
| `surface_refresh` | `data/observe/surface_snapshot.json` (every `LEGACY_IMPORT` section: calendar, events, macro, news, index strip, watchlist…) and the desk market-data axes it refreshes when their own cadence is due (`desk_source_health.sqlite3`) | KR+US | all | every 2 min, all day (the snapshot is `STALE` after 5 min) | `data-job.cmd surface_refresh` |
| `owner_requests` | `data/observe/owner_requests.json` (`/api/v1/safety` `owner_requests`) | KR+US | all | every 5 min, all day | `data-job.cmd owner_requests`; its Rust replacement `scripts/ops/bin/owner-requests.cmd` (`stock-surface owner-requests`, `desk_collect::owner_requests`: the same ledger and lock; a notice is marked in the ledger before it is sent, a recorded failure retried once) takes the task when it is switched |
| `market_context` | lake `features` `MKT:KR` (`/api/v1/market-context`) | KR | 장전 daily closes | 07:30 Mon–Fri | `data-job.cmd market_context --phase daily` |
| `market_context` | KRX options put/call · close breadth + daily fear-greed, then the KR market breadth from the lake's KR D1 (`kr_breadth_<kospi|kosdaq|all>_*_close`, since 2026-10-04 — the desk fallback reads it instead of rebuilding from `market_ohlcv_history/KR_*.json`) | KR | 장전 · 장마감 | 07:45 and 18:30 Mon–Fri (KRX publication time unmeasured, DAT-22 ⑧ — each run re-reads 5 sessions) | `data-job.cmd market_context --phase krx` (`--phase kr_breadth` = the breadth alone, keyless) |
| `market_context` | ECOS rates + daily fear-greed | KR | 장전 · 장마감 | 07:50 and 18:40 Mon–Fri (ECOS publication unmeasured, ⑨) | `data-job.cmd market_context --phase ecos` |
| `market_context` | pre-open expectations 08:30–09:00 · breadth, live indices, live fear-greed 09:01–15:40 | KR | 장전 · 장중 | every 5 min 08:25–15:45 Mon–Fri (KIS holiday lookup inside; leave 수능일 and the first session of the year out, ⑤) | `data-job.cmd market_context --phase session` |
| `market_context` | lake `features` `MKT:US` (CNN fear-greed) | US | all | hourly at :05 | `data-job.cmd market_context --phase cnn` |
| `company_analysis` | `data/lake/analysis/analysis_deep/market=KR/*` (`/api/v1/instrument`) | KR | 장전 · 장중 · 장마감 | 06:40, 12:10, 16:10 Mon–Fri | `data-job.cmd company_analysis --market KR --limit 8` |
| `company_analysis` | `data/lake/analysis/analysis_deep/market=US/*` | US | pre-market · session · after close (ET) | 21:40, 01:30, 05:40 KST while EDT (08:40 / 12:30 / 16:40 ET; +1 h KST from 11-02 EST) | `data-job.cmd company_analysis --market US --limit 8` |
| `us_market_daily` | `data/us/observe/universe/nasdaq_screener.json` (sector, market cap) and lake `features` `MKT:US` `us_breadth_*` derived from the lake's US D1 (since 2026-10-04 — no yfinance, no per-date JSON; the frozen `us_market_ohlcv_history/` and `us_breadth_daily.json` history is moved by `scripts/ops/migrate_us_ledgers.py`) — inputs of the US core screen, the atlas and the session briefs | US | after the atlas D1 ingest | a session is derived only once the lake holds it as a cross-section (`STOCK Ingest D1 US atlas`), once — a run with nothing due exits at once, so the task can repeat after the atlas run | `data-job.cmd us_market_daily` |
| `data_completeness` | `data/learning/data_completeness/KR_*.json` (system data page) — since 2026-10-04 the axes are the running producers (scheduled jobs' lake output + the runner's candidates, `stockbot.market_data.data_requirements`), not the retired scan's candidate files | KR | 장마감 | 16:50 Mon–Fri | `data-job.cmd data_completeness --market KR --runtime-state C:\stock\state --shadow-config C:\stock\deploy\shadow_config.json` (without the two runner arguments the runner axis reads "not measurable") |
| `data_completeness` | `data/us/learning/data_completeness/US_*.json` | US | pre-market | 22:00 KST Mon–Fri | `data-job.cmd data_completeness --market US --runtime-state C:\stock\state --shadow-config C:\stock\deploy\shadow_config.json` |

Retired with the worker, on purpose:

- **KR scan export** (`desk-kr-research-scan`, `KR_<mode>_<date>.json`): the
  legacy scan cannot run after cutover — `stockbot.app.scan.scan_runner` imports
  `stockbot.app.runtime.shadow_lifecycle`, which imports a retired module, and
  the scan enqueues into the fenced scenario queue (the legacy trader's input)
  and sizes plans from the shadow sizing context. KR candidates on the desk come
  from the Rust runner's discovery (`/api/v1/discover` `runner` block); the KR
  scan block, funnel, facets, screener receipts and the briefing's KR candidate
  rows show their "no producer" reason (plan/UI.md §17 note).
- **Runner watchdog** (`desk-runner-watchdog`,
  `data/observe/runner_watchdog_refresh.json`, `runner_watchdog.jsonl`): it only
  watched `stockbot.app.runner` and restarted it through `scripts/restart_bot.py`,
  which the fence refuses after cutover. The runtime's own health is
  `stockctl health`.
- **US watchlist curation after a scan**: it edits the desk watchlist (a
  curation decision), not data.

The other worker slots belong to the producers of the briefing, the semantic
digests, flows/reference data and marks; each lists its own task.

### 2026-10-05 redeploy (the release's runtime / execution generations)

`scripts/ops/deploy/deploy-20261005.ps1` (Windows PowerShell 5.1; `-WhatIf`,
`-Step a..l`, `-Rollback`; log `C:\stock\logs\deploy-20261005.log`, step state
`C:\stock\tmp\deploy-20261005\deploy-state.json`). It repeats the 09-28/09-29
order — binaries into `C:\stock\bin`, a `ReleaseBundle` from the clean
`C:\stock\src` checkout, `deploy.toml`'s `release_bundle` (and now
`[supervisor] start_timeout_ms = 900000`) edited, `stockctl deploy init`
regenerating every deployment file — and adds what the generation change needs:
the opening migrates `runtime.sqlite` and `execution.sqlite` from the installed
generations (10 / 5 on 2026-10-03) to the release's — `RUNTIME_SCHEMA_VERSION` /
`EXECUTION_SCHEMA_VERSION` of `rust/stock-domain/src/sqlite.rs` at the release
commit, which the script reads from git rather than states (14 / 7 since U5
`43ed241b`'s `counterfactual_arm` ledger; 13 / 7 at `4872bbdb`) — after which the
previous binaries cannot open them, so a pre-migration backup is the rollback.
Times are the 2026-10-03 rehearsal on copies (warm cache, release at 13 / 7);
cold adds the 10-01 figures in brackets.

| step | what | checked | time |
|---|---|---|---|
| a | `cargo build --release --locked -p stock-host -p stock-stream -p stock-broker-view -p stock-analysis -p stock-migrate --bins` (`CARGO_BUILD_JOBS=2`); desk `vite build` into a staging dir; `C:\stock\src` at the release commit | HEAD = release commit ⊇ `4872bbdb`, `rust/ ui/desk/ scripts/ops/` clean; `stock-analysis --help` names `edge`, `stock-migrate --help` `listing-dates` | 12.5 min from scratch (incremental less); desk 7 s |
| b | disable `\STOCK\STOCK Stack watchdog` | state `Disabled` | s |
| c | no `stockctl`/`stock-*` process, no desk serve (`-StopDesk` stops only that), no `desk_sections`/`session_brief` job | `stockctl.json` not up | s |
| d | `state_db.py backup` (SQLite backup API) → `C:\stock\backup\pre-deploy-20261005\` | source `user_version` at most the release's (newer refused — the release could not open it), unchanged while copied, recorded per file in `backup_manifest.json`; `quick_check` ok; size + sha256 | 20 s (3.8 GB) |
| e | archive binaries, desk copy, `stock-analysis.exe.new`, watchdog, `C:\stock\deploy\*`, `deploy.toml`, desk dist, `surface_refresh` task XML → `C:\stock\bin\archive-20261005\` | sha256 per file | s |
| f | install (desk copy = same build), watchdog, desk dist, `release-bundle-<commit8>.json`, `deploy.toml`, `deploy init` | bundle digests = installed binaries, wheel = venv-desk `stockcore.pyd`; `rehearsal: Runner::boot passed`; `host_deployment.json` names the bundle; `stockctl.toml` pins `shadow_config.json` | deploy init 19 s |
| g | sequential read of both databases | | s–1 min |
| h | `schtasks /run /tn "STOCK Rust runner"`, poll `stockctl health --json` | `SERVING`, runtime + execd `host_safety_verified`, linked, no fault; `HOST_OPEN_STAGE host_migrate` for `STOCK_RUNTIME` and `STOCK_EXECD`; `SHADOW_RUNNER_BOOTED`; `user_version` = the release's generations | 68 s (runtime migrate 2.8 s + integrity 8 s; execd migrate 27.4 s + integrity 11.6 s + recover 5.3 s) [cold: integrity up to 91 s] |
| i | `data-job.cmd desk_sections_seed`, one `desk_sections` run, task `\STOCK\STOCK Data desk_sections` (`conhost --headless cmd /c data-job.cmd desk_sections --runtime-state C:\stock\state --shadow-config C:\stock\deploy\shadow_config.json`, every 2 min, IgnoreNew, 10 min limit), `surface_refresh` deleted | exit 0; `Actions[0].Arguments` read back | seed 0.9 s; offline run 0.8 s; networked run (keyless, isolated `--cwd`, `C:\stock\state` read-only) 59 s on 2026-10-04 — exit 0, 16 market-data axes attempted, none failed |
| j | `desk-serve.cmd` headless | `127.0.0.1:9120/api/v1/health` 200, process = `bin\desk\stock-surface.exe` | 9–12 s |
| k | enable the watchdog (now also restarts a Shadow `FAILED` "execution handshake was not re-established", 5 min old, twice in 6 h) and run it once | no restart logged | s |

**Rollback** (`-Rollback`): watchdog and `desk_sections` off → desk stopped →
`stockctl stop … --namespace stockbot-shadow --runtime-sid <sid> --account KR-SHADOW-1`
(the audited human pipe; a stack that does not stop is left to the operator) →
`state_db.py restore` (the post-deploy files with their `-wal`/`-shm` are moved
into `pre-deploy-20261005\post-deploy-<time>\`, the backup copied back and
checked by sha256 and by `user_version` against the generation the backup
manifest recorded) → archived binaries, deployment files,
`deploy.toml`, watchdog and desk dist → `surface_refresh` re-registered as it was
(disabled) → `start_timeout_ms` 900000 in the restored `stockctl.toml` (the old
execd walks the 2.2 GB file twice) → warm → runner, desk, watchdog. The restored
`runtime.sqlite` still points at the previous bundle, so no rollback receipt is
involved. Rehearsed: restore 7.6 s, the previous release `SERVING` in 58 s.

**No binary-only rollback past `a6b3860e` once a lot has pyramided.** From
`a6b3860e` (⑥.5 pyramiding) a lot that took an add carries a `risk_anchor`
in its `position_state` sidecar and `PYRAMID` rungs whose unfilled ends do
not count toward the three adds. The sidecar and the plan are read with
`deny_unknown_fields` and the plan's geometry gate (a safety contract, not
relaxed for compatibility), so a binary from before that commit refuses to
restore such a lot — and a runtime that cannot restore one lot does not
boot. Roll back only with `-Rollback`'s database restore (the pre-deploy
backup holds no such lot; everything after the deploy is discarded with
it), or fix forward.

**Rehearsal on copies** (what ran on 2026-10-03, nothing operational touched):
backup of `C:\stock\state` into a scratch root, the bundle from a clean checkout,
the operator file with `install_dir`/`state_dir`/`authority_root`/`output_dir`
moved there, `pipe_namespace = "stockbot-rehearsal"` and `[deployment]
legacy_task_store` pointing at an empty directory (a non-elevated scan cannot
read every task definition; production runs elevated), `deploy init`, then
`stockctl start` with the generated `stockctl.toml` minus `[collector]` and
`[broker_view]` (no KIS/Toss session) plus the same `legacy_task_store`, a desk
on `--bind 127.0.0.1:9121 --assets <staged dist>` over that state, the seed and
an offline `desk_sections` run (`--cwd` copy, no env file), `stockctl stop`, the
restore and the previous release booted on it. Not rehearsable before Monday:
the elevated task-store scan, `schtasks` registration/deletion, the collector and
the account reader, the cold file cache, the networked `desk_sections` run.

### Logs and their rotation (audit 2026-10-04)

`C:\stock\logs\stack.err.log` reached 67 MB over 2026-09-27..10-01 without
rotation: `runner-start.cmd` redirects `stockctl`'s stderr into it, and every
child inherits that stderr (mostly the collector's per-commit `INFO` lines).
What writes where now:

| log | writer | rotation | kept |
|---|---|---|---|
| `C:\stock\logs\stack.log` | `stockctl start` with `stockctl.toml` `[log]` (from `deploy.toml` `[supervisor] log_dir`/`log_max_bytes`/`log_keep`, `supervisor::log_capture`): `stockctl` points its stderr handle at a pipe before any child starts, the children inherit it, one thread drains it line by line | renamed to `stack.<YYYYMMDD-HHMMSS>[-N].log` (local time) at 64 MiB and at every local day change; a line is never split; the live file is only appended to and renamed, never truncated; a line the log cannot take goes to the launcher's stderr | newest 14 rotated |
| `C:\stock\logs\stack.err.log` | `runner-start.cmd` (unchanged) | none — it receives the `==== start/exit` markers, a refusal before `[log]` is read, `stockctl`'s final error (written to both), and a copy of the error stream (`log_capture::Mirror`, 2026-10-27: a panic's header and its lines, a fatal runtime error, an `ERROR` event, a child's refusal, `STOCKCTL_CHILD_EXITED` — every child exit). On 2026-10-26 the 14 × 64 MiB rotated `stack.log` files reached back only ~5 hours (`SHADOW_RUNNER_TICK` lines were ~99 % of the bytes), so the 07:57 stock-runtime exit had no text left; its copy now stays here | the 67 MB file of 09-27..10-01 is left as it is (deleting it is the owner's call) |
| `C:\stock\logs\watchdog.log` | `stack-watchdog.ps1` | renamed to `watchdog.<yyyyMMdd-HHmmss>.log` at 2 MB; the restart budgets read the current and the newest rotated file | newest 5 rotated |
| `data/state/logs/<job>/[<prefix>-]<YYYY-MM-DD>.log` | the data jobs (`_common.run_job`, `_refdata.JobLog`) | one file per day (already) | 90 days by the date in the name (`_logkeep.py`); other names untouched |

`deploy-20261005.ps1` step f adds `log_dir = 'C:/stock/logs'`, `log_max_bytes`
and `log_keep` under `[supervisor]` of a `deploy.toml` that names no `log_dir`
and checks the generated `stockctl.toml` has `[log]`. The first-boot file keeps
the launcher's stderr. One consequence of the pipe: a child that outlives a
crashed `stockctl` (an orphan the next start reaps) writes into a closed pipe,
and Rust's `eprintln!` panics on that — the child is already orphaned then.
The log volume itself (the collector's per-commit `INFO`) is unchanged.

### Scheduled tasks: the job's exit code is the task result

The `\STOCK\` tasks ran `conhost.exe --headless cmd.exe /c <wrapper>.cmd …` so
no window opened, but `conhost --headless` exits 0 whatever its child returned
(a job that failed with 3 was recorded `LastTaskResult 0`, lead 2026-10-04).
`stock-launch.exe` (`src/bin/stock-launch.rs`, std only) replaces it: a
GUI-subsystem program (no console, nothing flashes) that starts the wrapper
with `CREATE_NO_WINDOW`, waits and exits with the wrapper's code — the full
32-bit value; 120 = no program named or it could not start
(`tests/stock_launch.rs`). A task runs `C:\stock\bin\stock-launch.exe
C:\stock\bin\<wrapper>.cmd [args]`.

- The deploy builds and installs it with the other binaries (`$Exes`) and
  registers `desk_sections` on it (step i).
- `scripts/ops/deploy/relaunch-tasks.ps1` converts the registered tasks whose
  only action is `conhost.exe --headless cmd[.exe] /c <path>.cmd [args]` with
  no `& | < > " %` in the arguments (76 of the 83 `\STOCK\` tasks on
  2026-10-04), after exporting each task's XML to
  `C:\stock\bin\archive-relaunch-<time>\`; `-WhatIf` lists, `-Rollback <dir>`
  re-registers the exports. Left as they are: `Ollaya serve`, `Deploy tiered
  tape` and the watchdog (`conhost --headless` on an exe/PowerShell),
  `edge stats KR/US` (`stock-analysis.exe` directly), the two one-off `cmd.exe
  /c … &&` tasks.
- The wrappers the tasks call now have repository sources:
  `scripts/ops/data_jobs/data-job.cmd` and `scripts/ops/bin/*.cmd` (copies of
  `C:\stock\bin` on 2026-10-04). `minute-us.cmd` ended `exit /b 0` — it now
  returns the job's code, so a partial minute backfill (exit 4) shows as a
  failed run instead of a success.

### Calendar horizon

`deploy init` warns while `[calendar] end` is under 90 days ahead
(`CALENDAR_HORIZON_DAYS`; it was 45). The furthest end the export reaches on
2026-10-04 is 2027-01-03: XKRX opens 2027-01-04 at 10:00 and
`export_calendar` refuses that session until its phase table is cited in
`python/stockbot_io/normalize/kr_special_sessions.v1.json` (KRX announced the
2024–2026 first sessions on 12-14 / 12-17 / 12-18 of the year before) or
stated as a `provisional` `[U]` row by the owner's decision; the refusal
names the last reachable end. exchange_calendars 4.13.2 itself answers
through 2027-10-01 (XKRX) / 2027-10-04 (XNYS). With the 2027-01-04 table
the export to 2027-09-30 runs (794 KR, 816 US sessions — probed 2026-10-04
with a scratch table, not committed).

### HIDDEN_GEM inputs in the analysis lake

`ingest_acc_inputs` wrote one `acc_inputs.v1` JSON per run (KR ≈ 22 MB/day) and
every runner boot re-read each file. The producer now also commits the snapshot
to `data/lake/analysis/acc_inputs/market=<M>/snapshot=<as_of>.<produced_at_ns>`
(`acc_inputs_rows.v1`, `stock_analysis::acc_inputs`, stockcore
`acc_inputs_put`): the 2026-10-02 KR file, 22,363,286 bytes, is 2,064,920 bytes
there (18,468 rows), put in 0.49 s and rebuilt in 0.33 s (release build). The
document read back is the same `acc_inputs.v1` document, and the runner's
parser takes it into the same inputs (`tests/acc_inputs_lake.rs`, both
fixtures). Until the runner reads the lake the producer keeps writing the JSON
too; the old files stay (deleting them is the owner's call; `--import-json
FILE…` copies them into the lake without a provider call).

The reader switch is in `composition/acc_inputs.rs` (`AccInputBook::refresh`):
the directory listing becomes `stock_analysis::acc_inputs::snapshot_names(lake,
market.code())` (the same `<as_of>.<ns>.acc_inputs.v1.json` names, oldest
first) and the file read in `read()` becomes
`stock_analysis::acc_inputs::snapshot_bytes(lake, market.code(), &name)`, with
`dir` naming the analysis lake root (`paths.analysis_lake`) instead of
`paths.acc_inputs`. A snapshot's id digest is then of the canonical bytes, not
the file's. After that switch the scheduled `ACC inputs` tasks take `--no-json`.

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
   are asked; with three or more answers the median offset wins (one wrong server
   sits at an end of the order and cannot move it; an even count takes the middle
   answer with the shorter round trip), with one or two the shortest round trip
   wins. A server that answered with a kiss-o'-death is not asked again for
   `max_age_ns`, and a name lookup has the exchange deadline (`timeout_ns`,
   refused as `CLOCK_SYNC_RESOLVE_TIMEOUT`). A reply is refused — never averaged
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
  "servers": ["time.windows.com:123", "time.nist.gov:123", "time.cloudflare.com:123", "time.google.com:123"],
  "timeout_ns": 2000000000,
  "max_rtt_ns": 200000000,
  "skew_budget_ns": 1000000000,
  "max_age_ns": 900000000000
}
```

`skew_budget_ns` = 1 s is **`[U]` — unmeasured**. IN-0014 P0-6 requires an
allowed skew budget and names no number, and this repository holds no prior for
one; 1 s is the declared starting value and fixing it after measurement is a
manifest edit, not a code change. The other defaults are `[U]` priors derived,
not measured: `max_age_ns` = fifteen sample intervals (a 100 ppm oscillator drifts
at most 90 ms in 15 minutes, and 15 minutes is where IMP-40 §17 stops new entries
on stale data); `max_rtt_ns` = 200 ms bounds the SNTP offset error at 100 ms
(RFC 5905 §8, half the round trip); four independent public servers (RFC 8633
§3.2, §3.6). On a domain-joined machine declare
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
  bounded control/health I/O; with `--shadow-config`, one runner tick
  (runtime) or one venue roll and driver tick (execd) per loop.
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

Runtime schema readiness follows migration + SQLite quick_check. The open runs
the whole-file `quick_check` once (`host_integrity`; `host_verify` reads the
generation only). The process service then moves the per-sample read off its
loop (`HostService::watch_integrity`, `service/integrity.rs`): a thread with its
own read-only connection checks every 300 s after the previous check ends, and a
sample verifies storage while the last passing check started no more than 900 s
ago. A failed check fences (`DURABLE_STATE_FAILED`) as the inline read did; no
pass within 900 s refuses the sample (`STORAGE_INTEGRITY_STALE`) — READY →
DEGRADED, no fence. The snapshot carries `storage_integrity` (start, length and
verdict of the last pass, the last check and any failure). Without a monitor
(the deterministic drivers) the read stays inline per sample. Restatement
receipts (`idempotency_keys`, `EXECUTION_TRUTH`) are kept as long as acknowledged
outbox frames (one trading day — the last 24 hours, FIX-1025 B9) and pruned by both peers in 2,000-row chunks, the order chain's own receipts (intent, execution event, cancel) of a terminal order with them
(runtime generation 13, execution generation 7). Since FIX-1025 A11 the class's
one frame is `BROKER_CASH`: execd's per-pair broker answers (`execution_truth`)
are its own, and no `EXECUTION_TRUTH` or `EXECUTION_TRUTH_RENEWAL` frame, receipt
or outbox row is made of them; the runtime judges new risk by the account's
broker reads (`BrokerReadStatus`, FIX-1025 D2) and still takes a truth frame an
older release left in the outbox. Empty domain
state can be recovered locally; nonempty state requires a recovery producer:
the Shadow runner (`--shadow-config`) states `STATE_RECOVERED` once it rebuilt
its state from the file, and its common truth answers `CALENDAR_LOADED` and
`COMMON_TRUTH_HEALTH`. Execd credential/broker-read/reconcile/mode evidence has
**no production producer in this slice**, and without the runner the default
OS adapter supplies none: runtime remains RECOVERING, execd STARTING. Connected IPC alone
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
Execd's drain waits for nothing else (FIX-1025 A1/A2, 2026-10-25): a broker
reconcile finding is evidence, not work, and the broker's readiness
statements do not hold a drain — what rests at the broker is the broker's and
the drain's record (`execd_drain_left.json`) names it with the age of the
last broker balance and open-orders read of each account. There is no
forced-success timeout. An unreleased lease marks a dirty restart.
What holds a step is published on the snapshot as `shutdown_hold`
(`PENDING_WORK` or `UNACKED_HANDOFF`), and `stockctl stop` and the
supervisor's stop faults repeat it. The
runtime drains and stops before execd, so execd's handoff wait counts every
unacknowledged frame while the runtime is connected and, once it is gone, only
frames that carry more than a broker-truth restatement: a restatement in flight
when the runtime left stays in the outbox and is replayed at the next
handshake, where the next reconcile supersedes it; an execution event still
holds the step. In Shadow the reconcile evidence is the whole-book comparison
of execd's durable book with the venues' (`ExecdDriver::reconcile_book`:
orders that reached the broker, positions, cash), made every step while execd
drains; the driver stops routine per-pair restatements while draining.
An abrupt process death leaves its SQLite lease to expire under the existing
policy (normally 30 seconds), then checkpoints/outbox/receipts are restored.

## Shadow runner (`composition/{runner,derive,lake_daily,lake_tail,discovery}.rs`)

`Runner` is the runtime process's Shadow decision loop over the parts in
`composition/` — the only one of them that talks to `HostService`.

- `Runner::boot(&mut host, RunnerConfig, now)` after the host is open: the
  active set re-verified under `packages::context`, `ScanRuntime` and
  `ManageRuntime` restored from `runner_state()`, the engine sequence and tick
  number from their high-water marks, the provider daily history backfilled up
  to what the journal's runner held — a first boot's own instant, a restart's
  carried instant or the journal replay's start when that is later
  (`lake_daily::LakeDailyBackfill`) — and today's
  `runner_journal` replayed from local midnight through the same drain loop as
  a live tick (no re-deciding), then `note_state_recovered`. The runner is the
  host's `ReadinessSource`.
- `Runner::tick(&mut host, &mut clock, TickBudget)`, bounded, one
  `commit_tick`: market inputs (lake feeds, tails, the current month's
  provider D1 partition re-read when a new generation commits, calendar
  `SessionClose`) are journaled and applied; each drained view goes
  `bars.observe` →
  `derive::Derivation::on_view` → `publish_derived` → drain again; execution
  events → `manage.on_execution`; manage decides for existing lots first
  (bar / mark / clock / kill / human protect); the package's `DecisionInputs`
  (`discovery::DiscoveryPlanner`, selected per package by its discovery policy
  pin) turns views into discovery signals, scenario facts, Family and closes
  (each with its code); `scan.on_timer` + `scan.on_views`; the planner gets the
  outbox room left after manage's frames (`frame_budget`), so exits never wait
  behind entries; each plan's lot opens in the same tick. A refused or fenced
  commit restores Scan and Manage from `runner_state()`, and the next tick
  commits exits first. A session's end seals its run
  (`run:<account>:<session date>`) and registers the Shadow trial declared at
  the run's open with the lake generations it read.
- `TickReport` carries the counts, the receipt, `reaction_ns` / `position_ns`
  (engine monotonic, for `Sampler::note_reaction/note_position`) and the
  escalations (`LEDGER_BEHIND`, `REISSUE_BACKOFF`,
  `RECONCILE_UNREPRESENTABLE`, `LOT_CONTRADICTION`) that need a human.
- `RunnerConfig.quote_max_age_ns` must be the execd venue's
  `StaleThresholds::quote_ns`: the planner sizes only on a quote preflight
  accepts.
- `quotes`: `LakeQuotes::new(<lake root>)` is a `QuoteSource` over the
  `quotes` dataset `stock-stream --quotes` commits (one end-of-second top of
  book per instrument per second with a book, `stock_stream::quotes`). The
  answer is the newest committed row of today's partition (market-local date)
  with `pit_available_at_ns <= at`: `NORMAL`/`STALE`/`LOCKED` →
  `HEALTHY`/`STALE`/`DEGRADED`, as of the book's own event time; a
  `CROSSED`/`ONE_SIDED`/`EMPTY` book, no row, or none knowable yet → `None`
  (never the book before it). Lake read failures, unverified files and rows
  breaking the row contract are errors. A book reaches the runner only after
  the collector's commit (`batch_interval_ns`, 5 s default), so the quote's
  age at the runner includes that delay.
- `lake_tail` (`TailFeed`, a source `tail:<market>`): the day's `S1` prints
  as the collector commits them — what a runtime started before the open
  trades on; a lake feed replays one dated generation pinned at boot.
  `LakeTailSource` reads every `bucket=…` partition of
  `bars/market=<M>/tf=S1/date=<D>`, `D` the date of the session the instant
  belongs to (today's until it is over, then the next trading day's; never
  back), probing each `CURRENT` at most once per `TAIL_PROBE_NS` = 1 s `[U]`
  (the collector commits every 5 s) and decoding the partitions whose
  generation moved. Every row once, as `NormalizedFact::from_bar` under the
  row's own receipt clock (`bars.v2`), in the replay's delivery order (receipt
  instant, then availability, then identity — a bar received late never holds
  back one received before it), each once its ingest instant is due — a
  re-read snapshot hands out
  only identities not taken, and a correction of an earlier second comes when
  knowable, as a replay emits it. A date not started or a partition without
  `CURRENT` is no data; a generation that cannot be read (lake failure, a file
  that did not verify, a schema other than `bars.v1`/`bars.v2`, a `bars.v1`
  generation, a row that cannot be a fact) is refused whole, reported
  `TAIL_FEED_NOT_READ` while the tick goes on, and read again once its
  `CURRENT` moves. A restart hands the tail back every fact of today's
  journal under its name, so it continues after them. A run's trial pins,
  per partition a tail read, only the newest generation (a snapshot of every
  row before it). One tail per market, none on a lake feed's route.
- `lake_daily`: provider D1 rows (`market=<M>/tf=D1/period=YYYY-MM`) become
  `OHLCV.D1` facts at the calendar's session completion (available =
  `pit_available_at_ns`); W1 is `resample_sessions` over that lane
  (`with_weekly_from_daily`), never S1-derived.
- `derive`: per instrument, from the bar store — `FEATURE.atr_14`,
  `FEATURE.avg_volume_20`, `STRUCTURE.BREAKOUT` (detections live for five
  trading days), `STRUCTURE.ZONES` (nearest support below, republished on each
  H1 close) and KR `SESSION.ACTIVITY` (session volume/turnover, RVOL pace and
  band, the 5,000,000,000 KRW fixed turnover floor) on derived routes
  (`with_derived_facts`); undercounted prints only ever lower the activity
  figures.
- Readiness and age (`scan`): an `OHLCV.<TF>` lane is warm by its completed
  depth in the bar store (backfill counts); every age is regular-session time
  on the market calendar, in common truth as in the scan gate; only the
  entry trigger lane and `SESSION.ACTIVITY` start over at a session open.

## Runner seam (`service/durable/{runner,tick,research}.rs`, `execution/{tick,view}.rs`)

The Shadow runner's planners are pure; the runner reaches `runtime.sqlite` only
through these `HostService` calls (the tables are `stock-domain/migrations/lifecycle.sql`,
generation 9).

- **Reads never write and never fence.** They run on the writer's own
  connection: `capital_view(account, now)` (the account snapshot and its
  revision, kill `Absent`/`Clear`/`Engaged`/`Unreadable`, paused, clock health,
  draining, and the instruments with fresh truth, held or with an open BUY, and
  already registered intents), `open_lots`, `working_orders`
  (`cancel_requested` = a cancel attempt is in flight),
  `execution_events_after(cursor, limit)` (limit 1..=1024),
  `unresolved_protect_handoffs`, and `runner_state()` — the engine sequence
  high-water mark, every candidate record and position state with its row
  version, the latest Family per instrument, the unsealed runs, the last
  journal number and the last tick number.
- **One tick, one transaction** (`commit_tick`): journal entries, candidate and
  position rows (compare-and-swap on the row version read), Family facts,
  no-trade rows, the capital allocation, runs opened, tape links (pushed run by
  run in `OrderingKey` order), execution plans (reserved and handed to execd)
  and cancels. A tick is judged before it is written: a plan that forms no order
  or fails a reserve precondition against the batch, an overflowing
  reservation, a stale row version, a backwards link, or a plan without its
  `ORDER_INTENT` link (same tick, or already recorded in an open run of its
  account) is `HostError::Contract` with nothing written and the writer
  untouched. Only a failure inside the transaction fences.
- **Tick identity.** `tick_seq` counts from 1 and strictly increases. The last
  tick that wrote something leaves its number, digest and receipt in
  `idempotency_keys`: the same tick handed in again returns its receipt
  (`replayed: true`) and writes nothing; the same number with other content, a
  lower number or 0 is refused. Rows a retried tick repeats (an intent, run,
  link, allocation, no-trade row) are compared byte for byte and skipped.
  `issued_seq` is the single `engine_delivery_seq` high-water mark: never below
  the stored mark, and every new link numbered above the old mark and at or
  below the new one.
- **Cancels are attempts, never releases.** `Wire::Cancel{intent_id, reason,
  attempt}`: attempt n+1 only while the order is working and after a
  `CancelRejected` was applied for every earlier attempt; execd refuses an
  out-of-order attempt and treats a replay of an answered one as a no-op; each
  attempt is settled in the transaction of the event that answers it
  (`CANCEL_REFUSED`, `ACKNOWLEDGED`, `MOOT`). A `PENDING_CANCEL` is asked again
  no sooner than `CANCEL_REDRIVE_INTERVAL_NS` = 1 s `[U]` (a backstop against a
  lost venue answer, not a pacing rule). Capital is released only by a
  `CancelAck`.
- **Execd** learns what a received `Intent` or `Cancel` frame asked of it from
  `drive_queue(now)` (never submitted, awaiting a cancel answer past the
  re-drive interval, or holding an admissible cancel attempt) and runs each
  through `drive_execution`. Every `ExecutionUpdate` carries its
  `PreflightRecord` (warning codes, `needs_operator`), so a protective exit that
  passed without a usable quote keeps `QUOTE_ABSENT`/`PROTECTIVE_OVERRIDE` on
  the durable record.
- `seal_run(run_id, opening, now)` closes a run's tape and returns
  `(causal_hash, accounting_hash)`; a log that does not replay or books that do
  not balance are refused with nothing written. `note_state_recovered` records a
  restart. `record_trial`/`record_capsule` judge conflicts with a read first (a
  known hash with another spec or instant, a capsule without its trial, a second
  capsule for a trial and mode) and refuse them as `Contract`: a research
  conflict never fences the trading writer.

## Execd driver and the Shadow market feed (`execution/{driver,market_feed}.rs`)

`ExecdDriver::tick(host, now)` is the execd process's bounded work per tick; it
has no clock of its own. On its first tick it seats a restarted venue from
execd's book (`HostService::execution_book` → `ShadowExecutionAdapter::restore_order`:
each order's handoff with its plan, its record, execd's attribution of its
fills to the lots and `orders.submitted_at_ns`) and the three-arm results of the
sealed orders. Each tick it advances the feed to `now` (never
beyond — no look-ahead), restates execution truth for the pairs of its
reconcile scope that are due,
then drives `drive_queue(now)` (new intents, cancels) and
`progress_queue(now)` (working orders the venue is polled about, every
`PROGRESS_INTERVAL_NS` = 1 s `[U]`), at most `MAX_DRIVES_PER_TICK` = 16.
Reconcile runs before the drives and again after every venue answer, not on a
timer alone: every execution event puts the pair's truth back to `RECOVERING`,
and preflight admits only protective exits on `RECOVERING`, so a second order
on the same instrument in one tick would otherwise be refused for good. The
timer is `RECONCILE_INTERVAL_NS` = 5 s `[U]` and an observation is valid for
three intervals. A drive starts only while the outbox has room for it
(`OUTBOX_BUDGET` = 64 − 18 frames), and each reconcile is priced before it
runs (two events per working order plus one): half a reconcile would strand
orders. Reconcile answers are named
`shadow-reconcile:<account>:<instrument>:<observed_at_ns>:<n>`, unique across
restarts (a restarted venue that numbered its answers from 1 again made execd
fence itself on a reused id).

**Reconcile scope.** Truth is restated for the pairs something is at stake
on, not for the universe (`STRATEGY.md` §9 "전 유니버스 금지"): a pair the
venue's book trades (every order and position of the session,
`ShadowExecutionAdapter::booked_pairs`), a pair something moved and that was
not restated since, a pair of the runner's HOT demand (`hot_demand.v1`, the
file the collector follows: open positions, pending orders, candidates
`OBSERVING`/`SCENARIO_READY` — `ExecdDriver::set_demand`, read by
`ShadowExecd::following_demand` at most once a second), and a pair watched
outright (`ExecdDriver::watch`). Every universe pair is registered (fed,
drivable) and its truth lapses at the end of its last answer's validity when
it leaves the scope — which is the gate refusing new risk on it, not a gap.
The pair of a new intent whose truth at execd is not fresh is answered on
the intent's request before the drive (`DriverReport::reconcile_requested`);
when that cannot be made in the tick, preflight judges the intent on the
truth there is (an entry is refused, a protective exit is not). An
unreadable or stale (`HOT_DEMAND_STALE_NS`) demand is the `demand_fault`
condition while the last demand read is followed. Measured on a copy of the
real state (full KR board + US, 2,983 pairs): the empty demand of a weekend
leaves the scope at 0 (it was 2,983, answered at ~48 a second, 7 % fresh at
any instant); an 80-pair demand is restated at 16 a second with 100 % of the
pairs fresh at both execd and the runtime over five minutes.

**Confirmations.** A restatement that only repeats the pair's `MATCHED`
answer — same position and orders, no working order, only the name and
instants moved — once this process has written that answer's rows, moves
`execution_truth` (no receipt and no frame, FIX-1025 A11), and writes no copy of
the `execution_reconcile` rows already on file (pair row and settled-order
findings). A changed answer, a divergence, a working order and the first
answer after a restart write their rows as before, so a rollback's
`BROKER_RECONCILE` evidence (the broker read recorded after the restore,
FIX-1025 A12) still finds a row newer than the restart. The
counts taken after every frame read two partial indexes
(`ix_idempotency_reconcile_requested`, `ix_reconcile_unresolved`; created by
the DDL at open, no generation change) instead of scanning every receipt.

The venue prices a working order as the tape grows, not once at submission:
`ExecutionAdapter::progress(order, now)` (default: no news) re-walks the
order on the tape up to `now` and answers only what execd's record lacks, so
a resting LIMIT fills on a later trade-through and a MARKET on a later print.
An order refused at preflight (`REJECTED`, no broker id) is left out of the
venue's order list without marking its pair `DIVERGED_UNKNOWN`.

`ShadowMarketFeed` reads committed `S1` lake partitions read-only. A bar goes
on the tape when it is knowable — `max(pit_available_at_ns, the end of its
second)` — and never ahead of an earlier bar; it becomes `POINTS_PER_BAR` = 4
points at the quarter seconds, O→L→H→C when the close is at or above the open,
else O→H→L→C (a bar-path convention, `[U]`), each printing `floor(volume / 4)`
shares `[U]` at `BarOnly` precision. A second with no trade is no point
(never zero-filled); the session close adds a `CLOSED` point; one advance reads
at most `MAX_BARS_PER_ADVANCE` = 4,096 bars; the tape digest (the book
included) and the lake generations read are on the report.

`ShadowMarketFeed::with_book(quotes, max_age_ns)` puts the collector's book
on every point: the `QuoteSource` answer at the point's instant — `LakeQuotes`,
the runner's own reader of the `quotes` dataset, so the planner and the
venue's preflight and fills see one book (the newest row knowable at the
point, `NORMAL`/`STALE`/`LOCKED` → `HEALTHY`/`STALE`/`DEGRADED`, a
`CROSSED`/`ONE_SIDED`/`EMPTY` book none at all, never the one before it).
The collector writes a book only when it changes, so later points keep the
last one, each dated at the book's own event instant
(`MarketSnapshot::with_book_at`): preflight dates the quote there, so check 13
holds a carried book to `max_age_ns` (the deployment's quote tolerance) at its
true age — a discretionary order is refused `QUOTE_STALE`, a protective
`MARKET` `SELL` passes with `QUOTE_PAST_TOLERANCE`. The fill models have no
age, so a book older than `max_age_ns` at a point is stated `STALE` there and
no fill prices on it (`books_past_tolerance` counts them). With a book a
MARKET order prices off the touch and its displayed size and a LIMIT meets the
book at its price (crossing the displayed opposite size, or joining the queue
shown at its own); the prints stay bar prints. A book that cannot be read is
reported (`degraded`, once per
instrument and advance) and the instrument's points of that advance carry
none; without a book the tape states none and check 13 refuses a
non-protective `MARKET` order (`QUOTE_REQUIRED`).

Impact hints for MARKET orders come from
`LakeDailyHints` — daily volume = the floor of the mean of the last 20
completed D1 volumes, volatility = the sample σ of their 20 daily log returns
(ppm), only D1 rows knowable at the point's instant — or from `NoImpactHints`;
without hints a MARKET order fills nothing at that point and waits (counted on
the report, never invented).

The venue is the broker in Shadow and books the account itself:
`ExecdDriver::new(venue, feed, &ShadowAccountConfig)` opens every declared
account with its cash (no default — it must be the runtime's
`initialize_execution_account` opening), and `ShadowExecutionAdapter::account`
answers preflight from the venue's own fills: cash less notional and fee,
working BUYs holding their notional at the limit (a MARKET BUY at the plan's
reservation price), an overdraft stated as held so every buy is refused, and
each lot's revision = the fills applied to it (execd's `FillAllocator` over the
plan). Preflight check 12 holds an intent to the revision of each lot it trades
(`PreflightIntent::with_lots`, `CapitalAccountSnapshot::position_revision_of`).
An order is priced from its submission instant (the `Submitted` event's). The
three-arm result is priced once, when the venue's answer seals the order, on
the order's life on the tape (last touch before the submission → last fill,
deadline, or the cancel instant), and held by the venue's process only:
execution generation 10 keeps no three-arm row (FIX-1025 B7), so a restart
re-derives the triple of an order it restores and a reconcile seals the order
with none written. The runtime's
`open_positions.state_revision` counts the same fills per lot, so a manage exit
decided on it meets the venue's figure.

The process wiring — one venue per session, the account config, the watch list
and execd's calendar — is the Shadow deployment config's (below); the venue's
kill latch is not wired.

## Shadow deployment config (`shadow_config.rs`, `--shadow-config`)

`stock-runtime` and `stock-execd` are started with the same pair:

```text
--shadow-config <shadow_config.v1 path> --shadow-config-sha256 <sha256 of its bytes>
```

Both flags or neither; `stock-surface` refuses them, and the runtime refuses
`--boot` beside them (the file pins the boot document). The file is read,
hashed and validated before any database or transport opens, so the two
processes read the same bytes or refuse to start. It holds what both must
agree on — each account's opening cash (the runtime's
`initialize_execution_account` and the venue's `ShadowAccountConfig`), the one
`quote_max_age_ns` (`RunnerConfig::quote_max_age_ns` and the venue's
`StaleThresholds::quote_ns`), the book both read (`runner.quotes`), the boot
document whose calendar both read — and
each side's own part: the runner's `S1` feeds, daily feeds, history, daily
backfill, bar lanes, derivations and trial axes; the venue's market, lot
size, latencies, stress profile, routing and S1 bucket count; the instrument
universe with its venue symbols. `runner.feeds` names each feed by its `kind`:
`{"kind": "TAIL", "market", "route", "provider"}` follows the market's day as
the collector commits it (`TailFeed`, the live deployment's), and
`{"kind": "REPLAY", "partition", "route", "provider", "ingest"}` replays one
dated partition's generation as committed at boot; one tail per market, no
`REPLAY` on a tail's route. Every key is required (`daily_history` and
`bar_lanes` take an explicit `null`), unknown keys are refused, paths are
absolute and nothing defaults: a KR deployment continuing the legacy Shadow
states its 20,000,000 KRW capital (`stockbot/app/runtime/shadow_lifecycle.py:271-302`).
The schema, an example and the full validation list are the module doc.

Derived, not stated: the release identity (the deployment's ReleaseBundle);
the trial's `execution_model_version` (`realistic_fill.v3`) and
`cost_model_version` (the venue fee schedule's version tag, which is also how
the file names the schedule — no rate is restated); the venue's §17 stale
tiers; the daily backfill's last day (the last trading day before the boot's
market-local date); the runner's decision inputs (`DiscoveryPlanner`), with no
named source. `runner.quotes` names the book: `{"source": "LAKE", "lake_root",
"buckets"}` is `LakeQuotes` over the `quotes` dataset `stock-stream --quotes`
commits (normally below the same lake root; `buckets` is the collector's, 16
by default) — the runner's, and on execd's tape (`ShadowMarketFeed::with_book`
under `quote_max_age_ns`) — and `{"source": "NONE"}` is `NoQuotes` — no book,
so no Shadow entry is ever planned and the venue's tape is bars-only (a
statement, never a fallback). `quote_max_age_ns` is a `[U]`
declared input: a book reaches the runner 1–8 s after its event (the second's
close plus the collector's 5 s commit) and an unchanged book is not written
again, so it must sit well above that — 30 s, six commit intervals, is the
stated prior.

**Runtime.** After open, cutover and the clock-sync worker, every account the
runtime has not opened is opened with its stated cash; an account opened with
other cash refuses the boot, writing nothing and fencing nothing. Then
`Runner::boot`, and the runner is the host's `ReadinessSource` (the stdin
`DATA` command is refused: the runner journals every input it applies). Each
loop ends with one `Runner::tick` under the boot's queue capacity — after the
transport step, since the runner samples the clock itself and the host refuses
a monotonic step back — and its REACTION/POSITION samples go to the
`Sampler`. A fenced writer or a durable failure stops the process for its
supervisor to restart; any other error is logged and the next tick restores
from `runtime.sqlite`.

**Execd.** `ShadowExecd` answers for one trading session at a time: the
`ShadowVenue` with that session's end on the boot calendar, the lake-fed
`ShadowMarketFeed` with `LakeDailyHints` and, under a `LAKE` book, the
runner's book on its points, and the `ExecdDriver` over both,
every account opened with its stated cash, every universe symbol declared and
every (account, instrument) registered and the runner's HOT demand followed
(reconcile scope above). Each loop, after the transport work:
`roll`, then `tick`. At the first tick of a later market-local date a new venue
takes over for that date's session (the next trading day's when it has none)
with the same accounts, symbols and watched pairs, and seats execd's book back
on its first tick — unless an order submitted in the old session still works
at the venue, which keeps the old venue until it ends (judged again every
`RECONCILE_INTERVAL_NS`). A process started while such an order works opens on
that order's session, so the order expires on its own deadline instead of
being worked into another day.

Structured stderr lines, one JSON object each: `SHADOW_RUNNER_BOOTED` and
`SHADOW_VENUE_OPENED` (with the config digest), `SHADOW_RUNNER_TICK` (a
refused commit, producer refusals, escalations, closed candidates, sealed runs
and registered trials — only when there is one), `SHADOW_EXECD_TICK` (the
`DriverReport` of a step that acted: a drive other than a poll answered with
nothing, a fill, a refused drive, a restore, a session-close marker),
`SHADOW_EXECD_STATE` (a condition setting in — reconcile, drive or tape
backlog, feed degradation, refused reconciles, a clock behind the last
answer — with what the step said about it), `SHADOW_EXECD_SUMMARY` (once a
minute: the window's counts, the conditions in force, the ones that did not
recur and are cleared, the first distinct degradations and refusals),
`SHADOW_BOOK_RECONCILE` (the whole-book reconcile's verdict, when it changes), `SHADOW_VENUE_ROLLOVER`, `SHADOW_STEP_FAILED` and
`SHADOW_BOOT_REFUSED` (once per episode), `SHADOW_BOOT_STAGE` (the runner's
boot timeline: each stage's and the process's milliseconds), `SHADOW_SLOW_STEP`
(a runner tick or display step that held the loop for a second or more),
`EXECUTION_PIPE_CLOSED` (why an execution connection ended: write deadline,
write/read failure, rejected frame, closed by the host) and
`HOST_COMPOSITION_REFUSED` (the detail behind a `RUNTIME_COMPOSITION_REFUSED`
start refusal). The writer lease is renewed by a keeper thread on its own
connection (`service/lease_keeper.rs`, `HostService::keep_lease`), so a boot or
tick longer than the lease TTL costs latency, not the lease; a renewal the row
refuses, or none for three heartbeat intervals, still fences
(`tests/lease_keeper.rs`). Not wired here: the venue's kill
latch (no execd-side producer; the runtime's admission already refuses new
risk under kill). Starting the processes with the flag is a cutover step.
Goldens: `tests/shadow_config.rs` (a `TAIL` config follows the day the
collector committed), `tests/lake_tail.rs` (the tail's contract),
`tests/runner.rs` (a runtime booted before the first commit follows three
generations, a restart included, journal left in
`target/tmp/runner/lake_tail_journal.jsonl`) and `tests/execd_driver.rs`
(the book on the venue's tape, driver reports left in
`target/tmp/execd_driver/book_*.jsonl`).

## Shadow execution adapter (`execution/shadow_adapter.rs`, IMP-80)

`ShadowExecutionAdapter` is the first non-test `ExecutionAdapter`. It answers the
three seam questions and nothing else: `preflight` projects one injected
`MarketSnapshot` into the four `PreflightInput` observations (a `STALE`/`MISSING`
lane and a quote-less continuous point travel through unchanged, so the gate
denies rather than the adapter guessing; the quote is dated at its book's own
observation — the point's for `MarketSnapshot::new`, the stated instant for
`MarketSnapshot::with_book_at` — so check 13 judges a carried book's true
age); `build_payload` emits the KIS
`order-cash` request as KIS's official examples state it
(`koreainvestment/open-trading-api` `examples_llm/domestic_stock/order_cash/order_cash.py`
at `b4e62497`, 2026-08-26) — envelope `path`/`method`/`tr_id` with the
real-environment TR id of the side (`TTTC0012U` buy, `TTTC0011U` sell; the
superseded `TTTC0802U`/`TTTC0801U` survive only in that repository's `legacy/`
sample, and `KrOrderRouting` takes no TR id, so none can be configured) and all
nine body keys, always present — `CANO`, `ACNT_PRDT_CD`, `PDNO`, `ORD_DVSN`
(`00` limit, `01` market), `ORD_QTY`, `ORD_UNPR` (`0` for a market order),
`EXCG_ID_DVSN_CD` (`KRX`: the Shadow book's tape; `SOR`/`NXT` are a live
router's choice), `SLL_TYPE` (`01` 일반매도 on a sell, empty on a buy) and
`CNDT_PRIC` (empty: no stop-limit order is sent). KIS accepting it stays `[U]`
until one real order is sent, and the portal's full `ORD_DVSN` list (IOC/FOK,
stop-limit) was not readable, the page being JavaScript-only. `simulate` runs all three `IMP-80` §9 arms on
one `MarketPath` and returns the REALISTIC arm as `OrderEvent`s (`Ack`, `Fill`
per simulated fill, `CancelRequested`+`CancelAck` for a TIF/session expiry, since
`OrderState` has no `EXPIRED`). When the venue's answer seals the order, all three
arms are priced on the order's life on the tape and written to
`execution_shadow_results` (execd, schema generation 5) in the transaction of the
event that seals it — with the submission instant and a `market_path_hash` digest
of the life path — so the table, not `ShadowExecutionAdapter::arms`, is the authority for the
`IMP-80` §13 triple; `HostService::shadow_results` reads it back and
`ShadowExecutionAdapter::restore` seats it into a restarted process's projection.
The table is append-only (`UPDATE`/`DELETE` triggers) and its `intent_id` is a
foreign key into `execution_would_submits`, so no arm result can exist without the
payload the same chain wrote before `simulate` was reached. `observe()` produces the venue's own
`ReconcileObservation` at `ObservationScope::AllOrders` from execd's record
replayed through the same `reduce_order`, so no second state machine exists.

Declared, unmeasured parameters (`STRATEGY.md` §15, all `[U]`): the caller states
the `StressProfile`, both latencies, the session end, the broker lot size and the
`StaleThresholds`; the REALISTIC arm follows `realistic_fill.v3`
(`REALISTIC_FILL_RULE_ID`: a print through the limit fills it at the limit up to
that print's size, a print at the limit fills only past the queue ahead —
RiskAverse update — and an unobservable queue fills nothing; a market order
without a usable quote trades against the point's print, one without its impact
hints fills nothing at that point and stays working, and an auction without its
price fills nothing) with the `MAX_CARRY_POINTS` 5 prior from `stock-execution`;
per-fill fees are rounded **up** to the account's money
scale, a stated convention until §15 U7 measures the real one. No arm result is
`calibrated` before `IMP-80` §8.

Gaps this slice does not close: `OrderEvent` still carries no arm, so the order FSM
and the position ledger see the REALISTIC fills alone and the other two arms are
read from `execution_shadow_results`; no composition root calls
`ShadowExecutionAdapter::restore` yet, so the restart projection is exercised by
`tests/shadow_adapter.rs` and not by a running process; `build_payload` refuses a
non-KR order (the overseas body needs an `OVRS_EXCG_CD` nothing here supplies)
and a non-`DAY` TIF (the KR body has no TIF field and `ORD_DVSN` has no sourced
IOC/FOK code); the market tape (execd's lake-fed `ShadowMarketFeed`) and the venue
symbol are injected, and the account book is the venue's own.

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

Remaining: recovery/calendar/common-truth producers beyond the Shadow runner
(`--shadow-config`); credential and broker read/reconcile adapters; real order/feedback domain consumers; SCM
identity/deployment/recovery; the supervised read model's own endpoint (the §14
HTTP/WS server exists only as the standalone `serve` mode over the legacy
importer) and its `human.sqlite` writer; HumanCommand audit/stockctl integration; retention/compaction of historical IPC and reconcile receipts;
operational soak/restore/live-dry evidence. No PLATFORM-100 gate is
declared complete merely because these host tests pass.
