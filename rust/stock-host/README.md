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
`DRAIN` and `STOP` both run the canonical shutdown plan through STOPPED. A raw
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
