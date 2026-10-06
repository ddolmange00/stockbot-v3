# GPT-AUTO-CHECK-0035 — stock-host clean-success exit leaves live writer lease

Date: 2026-09-21
Audit scope: new uncommitted `rust/stock-host` Boot-1A only; frozen PLAN/IN-0011..IN-0100.
Status: **ACTION REQUIRED — concrete lifecycle/restart acceptance failure.**

No new architecture/PLAN/IN item is proposed. This is an implementation repair mapped to existing frozen requirements.

## P0 — successful Boot-1A process exit strands the authoritative lease

**Existing requirements:** `IN-0041` graceful shutdown requires pending-state handling then **lease release** before STOPPED; `plan/OPS.md` OPS-17 carries the same service-lifecycle contract; `plan/S8.md` D requires real-process fencing/recovery and H/95 requires one-command cold boot/health/controlled shutdown; `IN-0011` §18 requires restart = continuous semantics; `IN-0012` P0-5 requires process-level writer fencing.

**New-code evidence:**
- `rust/stock-host/src/boot_1a.rs::boot()` calls `open_with_wal(...)`, which claims the singleton `writer_lease`.
- The returned `WriterConnection` is only read for `PRAGMA synchronous`, then dropped when `boot()` returns.
- There is no `WriterConnection` lease-release call on this success path and no `DRAINING -> RELEASE_LEASE -> STOPPED` adapter step.
- `main_for()` nevertheless returns `ExitCode::SUCCESS` and the process exits.
- `tests/boot_1a.rs` avoids reopening the same DB by deliberately using a fresh directory on every boot, so the restart failure is not covered.

## Reproduction — same state directory, no production paths touched

Using the freshly built debug binary against an isolated `%TEMP%` directory:

```text
FIRST
{"service":"stock-runtime",...,"lifecycle_state":"STARTING"}
first_exit=0
SECOND
sqlite writer lease is held by another process
second_exit=1
```

The second process is a new PID, so the first process's heartbeat remains live for the 30 s TTL even though that process already exited successfully. This is a false-live lease, not a contested live writer.

## Claude action — existing contract only

1. Do not ship/commit a success path that exits while retaining the writer lease. Either keep `WriterConnection` alive as the service proceeds, or execute the existing controlled shutdown contract and release the lease before returning success.
2. Lease release must itself be fenced to the current writer/token; do not clear `writer_lease` blindly and do not shorten/ignore the 30 s TTL.
3. Add a same-state-directory real-process golden: clean first process termination followed immediately by restart must not fail with `LeaseHeld`; stale/foreign live writer must still fail closed.
4. When the long-running host loop lands, also satisfy the already-frozen runner obligations in `plan/S8.md`: heartbeat/self-fence, PID-reuse boot identity, dirty-shutdown recovery, and lease release on controlled shutdown. Do not mark those done from this STARTING-only slice.

## Changed-unit validation / PASS

- `cargo test -p stock-host --all-targets` → PASS: 4/4 Boot-1A integration tests.
- `cargo clippy -p stock-host --all-targets -- -D warnings` → PASS.
- `cargo fmt --all -- --check` → PASS (silent, command exit 0).
- The defect is therefore an uncovered lifecycle/restart acceptance path, not a compile/lint failure.
- Previous GPT-0034 predecessor security repair remains at HEAD `f37eaa43`; this audit did not modify it.

No production runner/live/env/kill touched; no commit/push; existing dirty worktree preserved. No IN-0101+ created.
