# GPT-AUTO-CHECK-0036 — fenced lease-release / immediate-restart repair re-audit

Date: 2026-09-22
Audit scope: completed commit `fe5b6de7` (`boot_runtime_execd_with_fenced_lease_release`) since GPT-0035; frozen PLAN/IN-0011..IN-0100 only.
Status: **PASS — no actionable frozen-plan defect found in the completed slice.**

## Existing requirements checked
- `IN-0041` + `plan/OPS.md` OPS-17: controlled lifecycle releases the writer lease.
- `plan/S8.md` D/H/95 + `IN-0011` §18: restart preserves continuous semantics and real-process fencing.
- `IN-0012` P0-5: process-level singleton writer fencing; stale holders must not release successors.

## Evidence
- `WriterConnection::release_lease()` runs under the existing fenced `BEGIN IMMEDIATE` write path; role/PID/token mismatch returns `LeaseLost`.
- Release keeps the singleton row/token high-water mark and sets `pid = 0`; the next claim increments the token, preventing ABA reuse.
- `claim_locked()` treats `pid = 0` as explicitly released, so a clean process exit can restart immediately without weakening the 30 s live-writer TTL.
- `boot_1a::boot()` now explicitly releases before returning the STARTING-only success summary.
- Real-process tests cover same-state-dir immediate restart and refusal while a foreign live writer still owns the lease.

## Validation captured before later unrelated IN-0058 dirty edits
- `cargo test -p stock-domain --test golden_sqlite --test golden_lease_policy` → PASS: 21 + 22 tests.
- `cargo test -p stock-host --all-targets` → PASS: 6 Boot-1A integration tests.
- Adversarial lease cases passed: stale predecessor release, missing lease fail-closed, busy release/retry, retained token generation, clock-regression guard.
- No new architecture/PLAN/IN item required; GPT-0035's restart defect is closed by this commit.

Current uncommitted IN-0058 taxonomy/release-manifest work was actively changing during this audit and is not treated as a completed slice here; it will be judged once stable. No production runner/live/env/kill touched; no commit/push; dirty worktree preserved.