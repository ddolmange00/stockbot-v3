# stock-host services

`stock-runtime` and `stock-execd` are long-running, **broker-write-incapable**
hosts. They own only their respective `runtime.sqlite` / `execution.sqlite`.
No provider/broker calls, credential loading, live enable, kill changes or order
submission are wired. This is an IMP-60 host composition slice, not PLATFORM-100
completion or a Windows Service Control Manager installer.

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

## Cutover runbook — one order, every step verifiable (S8 H, PLAN 95)

The Python trading authority is retired by the Rust runtime writing the
authority marker (`rust-authority.v1`) into the ONE state root the Python fence
reads (`DATA_STATE_DIR`, default `<repo>/data/state`). Nothing below is a
convention: each step is either enforced by a gate or has a command that
proves it. Do not reorder.

| # | Step | Enforced by / proven by |
|---|---|---|
| 0 | **Legacy book is flat.** Every `data/state/**/runtime_state.json` has zero `positions`, `open_buys`, `pyramid_add_markers`, `ladder_leg2_markers`, `ladder_triggers`. | `stock-runtime` refuses the boot otherwise (`legacy holdings must be zero`). Pre-check: `.venv\Scripts\python.exe -c "import json,glob;[print(p,{k:len(v) for k,v in json.load(open(p,encoding='utf-8')).items() if isinstance(v,dict)}) for p in glob.glob('data/state/**/runtime_state.json',recursive=True)]"` |
| 1 | **Legacy daemons are stopped**: no process whose command line names `stockbot.app.runner`, `stock_analysis_worker`, `us_shadow_runner`, `us_order_runner`. | `stockctl start` refuses (`legacy_daemon_detected`); `stockctl health` shows the scan result. |
| 2 | **Read-only Python consumers** (dashboard 9101, Toss read-only poller) keep running only from an interpreter **outside** the legacy tree (system Python or a separate venv). They import fenced modules read-only and write nothing (`surface_export` reads kill/pause through the display readers). | The cutover inventory counts interpreters inside `legacy_root` as legacy; `stockctl health` → `legacy_daemon=false`. |
| 3 | **Autostart residue is gone**: Startup folders and `Run`/`RunOnce` are scanned and refuse the boot. **Task Scheduler is a manual check** (not observable without administrator rights): `schtasks /query /fo LIST /v | findstr /i stockbot` must print nothing. | Automatic: folders and registry. Manual: Task Scheduler (follow-up = OPS-17 automatic observation). |
| 4 | **Deployment manifest** (`host_deployment.v1`): `release_bundle` with the real `stock-runtime.exe`/`stock-execd.exe` digests, `legacy_root` = the repository that owns the retired Python deployment (must resolve), credential ownership as installed. Pass `--authority-root <repo>/data/state` so the marker lands where the fence reads. | `Deployment::load` refuses an unresolvable `legacy_root`, a dirty bundle or a credential contract violation. |
| 5 | `stockctl start <state-dir> --config stockctl.toml` — runtime boots first (verify rollback → inventory → cutover → open → verify_storage → select_release → observe_host), then execd. | Marker exists: `<authority-root>\rust-authority.v1`. Fence latched: `.venv\Scripts\python.exe -c "from stockbot.shared.legacy_retirement import rust_selected; print(rust_selected())"` → `True`; `python -m stockbot.app.runner` → `LegacyAuthorityRetired`. |
| 6 | `stockctl health` — `stockctl.json` SERVING, both services RUNNING with `host_safety_verified=true`. `READY` is **not** reachable in this slice (`CALENDAR_LOADED`, `COMMON_TRUTH_HEALTH`, execd broker conditions have no producer yet) and the health document says so instead of faking evidence. | `stockctl health --json` (exit 1 on MISSING/STALE/legacy). |
| 7 | **Rollback** = `stockctl stop`. Reviving the Python authority is an owner decision, never automatic: the fence stays latched while any of `rust-authority.v1`, `runtime.sqlite`, `execution.sqlite` exists in the state root. | `legacy_retirement.py` (`_AUTHORITY_ARTIFACTS`). |

`stockctl reconcile`, `stockctl drain` and `stockctl stop` are all the same
audited path — a `HumanCommand` through `stock-human` and the authenticated
human pipe — and they are the only one: a raw console `RECONCILE` is refused,
and no file anywhere in the state directory can drain or stop the platform.
They therefore need the runtime's human pipe arguments:
`stockctl stop <state-dir> --namespace <n> --runtime-sid <sid> --account <id>`.

## Composition and authority

- `service.rs`: `HostService` composes the existing `ServiceFsm`/`ShutdownPlan`.
  `step` accepts `Clock`, `ReadinessSource` and `StopSource`; `tick` accepts a
  deterministic time/evidence/stop sample. No hidden clock in composition.
- `service/durable.rs`: existing SQLite `initialize`, `load_session` validation,
  `enqueue`, `acknowledge_peer`, `persist_inbound`, `load_unacked`; existing
  `Session<Execution>` checkpoint/ambiguity rules. Semantic receipts reuse
  `idempotency_keys` under a host reconcile scope. No second IPC store/schema.
- `local.rs`: clock sampling, local pipe task and bounded control/health I/O.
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

## Validation and remaining integration

`tests/service.rs` exercises injected startup permutations, crash/ACK windows,
logical deduplication, rollback, protocol/partial-frame isolation, lease fencing,
clock jumps, ownership, pending shutdown, telemetry isolation and absent peers.
`tests/process_service.rs` runs the exact built binaries with temporary DBs and
temporary pipe namespaces, including real Windows reconnect, controlled stop,
stdin EOF and blocked health output. The SQLite bootstrap regression is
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
identity/deployment/recovery; supervisor child spawning/reaping; HumanCommand
audit/stockctl integration; retention/compaction of historical IPC and reconcile
receipts; operational soak/restore/live-dry evidence. No PLATFORM-100 gate is
declared complete merely because these host tests pass.
