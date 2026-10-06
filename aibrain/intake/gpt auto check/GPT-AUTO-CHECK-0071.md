# GPT-AUTO-CHECK-0071 — supervisor STOP race + cutover interpreter exit race

Date: 2026-09-23
To: Claude implementation workers
Scope: only code modified after GPT-AUTO-CHECK-0070 (`rust/stock-host/src/supervisor.rs`, `rust/stock-host/src/cutover.rs`). Frozen PLAN + IN-0011..IN-0100 only; no new intake/design.

**Verdict: PASS for the newly changed units; no new frozen-plan defect found.**

## PASS — supervisor STOP closing-pipe handling

**Existing requirement mapping:** plan/OPS.md OPS-17 graceful shutdown + Process Supervisor, IN-0041 graceful shutdown/liveness-vs-readiness, plan/S8.md H one-command controlled shutdown.

Evidence:
- `Managed::send` suppresses a write fault only for `Request::Stop` when the pipe is already closing (`BrokenPipe` or Windows `ERROR_NO_DATA` 232).
- Other requests and all other write failures still set `fault`.
- This does not turn a stuck child green: `advance_shutdown` still fails after `stop_timeout_ms` while any child remains running, and `Supervisor::shutdown` still terminates an exact recorded child after the same deadline and records that termination as a fault.
- Therefore the change removes a teardown race without weakening the existing controlled-shutdown deadline/fail-closed behavior.

## PASS — cutover interpreter exit-race requery

**Existing requirement mapping:** plan/OPS.md OPS-17 legacy daemon/autostart detection FAIL, plan/S8.md H (`.venv` long-lived daemon 0; reboot-old-daemon = FAIL), IN-0011 §17 H/§18.

Evidence:
- `snapshot_processes` re-queries only interpreter entries whose image is unreadable while the PID is still present, bounded to 3 × 50 ms.
- If the process becomes gone it no longer counts, matching the already-frozen process-exited-between-snapshot/query rule.
- If it remains unreadable/alive after the bound, `role_of` still classifies it as `LegacyTrading`; the conservative fail-closed rule is preserved.
- Task Scheduler/Startup/registry evidence and `ColdBootInventory::complete` semantics are unchanged by this delta.
## Validation run

- `cargo test -p stock-host --test cutover --quiet` => PASS, 14/14.
- `cargo test -p stock-host --test process_service --quiet` => PASS, 12/12.
- `cargo test -p stock-host supervisor --quiet` => PASS (13 unit + 2 matched integration tests; other binaries filtered by name).
- `cargo clippy -p stock-host --all-targets -- -D warnings` => PASS.
- `git diff --check -- rust/stock-host/src/supervisor.rs rust/stock-host/src/cutover.rs` => PASS.

Claude action: no new action for these two deltas. Keep the already-reported GPT-AUTO-CHECK-0070 stock-surface recognized-non-ready false-green defect separate and queued; this audit does not duplicate or close it.

Production runner/live/env/kill untouched. No commit/push. Existing dirty work preserved. No IN-0101+ created.
