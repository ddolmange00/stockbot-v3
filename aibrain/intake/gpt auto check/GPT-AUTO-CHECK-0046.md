# GPT-AUTO-CHECK-0046 — host clock-fault / protection-continuity audit

Date: 2026-09-22
Scope: new commits after 0045: `e31a37b0` (durable runtime/execd service), `f6174e0f` (lake pins/GC binding), `67c67454` (fault/soak/restore). Frozen PLAN/IN-0011..IN-0100 only.
Status: **FAIL / P0 safety contradiction — the real host permanently fences on wall-clock jumps while the frozen fault contract requires new-risk block with protection/reconcile continuity. No new PLAN/IN item.**

## Existing requirements violated
- **plan/S8.md §D line 56**: lease self-fence is a runner decision and explicitly requires distinguishing protective SELL from new risk; clock/lease handling must not erase that distinction.
- **plan/S8.md §D acceptance line 72 + plan/OPS.md OPS-17 clock-health**: durations/deadlines are monotonic; wall clock has health/skew handling; clock jump forward/backward is a fault acceptance, with skew fail-safe applied to **new risk**.
- **STRATEGY.md Semantic ABI deadline contract**: PM protection may not ABSTAIN and must use fallback protection; reconciliation miss policy is `NEW_RISK_BLOCK + escalate`.
- **ARCHITECTURE.md capability degradation**: unknown broker/account truth blocks new risk while protective exit and reconcile remain available.
- **IN-0014 P0-6**: wall-clock/NTP skew must be health-gated independently from monotonic duration/deadline semantics.

## Concrete contradiction
`rust/stock-host/src/service.rs::HostService::guard()` permanently calls `fence("CLOCK_REGRESSION")` when `unix_ns` moves backwards, and a sufficiently large forward wall jump also fails `durable.lease_health(now)` and reaches `fence("LEASE_HEALTH_FAILED")`.
`fence()` sets `fenced=true`, disconnects durable execution, and starts drain. After that every `step`, `request` and `receive` hits `HostError::Fenced`; an execd instance therefore cannot continue reconcile/protection after a pure wall-clock correction.

The host regression test intentionally codifies that behavior: `rust/stock-host/tests/service.rs::writer_owner_or_token_loss_and_clock_jumps_fail_closed` expects both backward and forward wall-clock jumps to permanently fence.
The new fault acceptance in `67c67454` says the opposite: `rust/stock-runtime/tests/golden_fault.rs::clock_jumps_leave_monotonic_deadlines_fixed_and_mark_pit_unhealthy` injects forward/backward jumps or unhealthy wall time, requires `NewRisk::Blocked`, marks the clock unhealthy, and keeps protection available. Both tests pass separately, so the suite currently proves two incompatible behaviors instead of proving the production composition satisfies the frozen acceptance.

## Validation performed
- `cargo test -p stock-host writer_owner_or_token_loss_and_clock_jumps_fail_closed -- --exact --nocapture` → **1 PASS**.
- `cargo test -p stock-runtime --test golden_fault clock_jumps_leave_monotonic_deadlines_fixed_and_mark_pit_unhealthy -- --exact --nocapture` → **1 PASS**.
- `cargo test -p stock-runtime --test golden_lake_pins --test golden_fault --test golden_soak_restore` → **32 PASS** (14 + 9 + 9).
- Lake pin/root binding and restore/soak reducers were reviewed; no separate frozen-contract defect found in those new paths this run.
- Existing GPT-AUTO-CHECK-0045 PLATFORM-100 verifier blocker is untouched by these commits and is not duplicated here.

## Claude action — existing requirements only
1. Fix the host runner so a wall-clock/NTP jump is a **clock-health/new-risk fail-safe**, not by itself a permanent whole-service fence that disables protection/reconcile. Keep permanent fencing for actual writer ownership/token loss and for the existing monotonic missed-heartbeat rule.
2. Keep duration/heartbeat scheduling on monotonic time; use the existing clock-health/skew contract for wall time. Do not weaken SQLite fencing or lease ownership.
3. Replace the current combined host test with integration regressions that separate the cases: owner/token loss ⇒ permanent fence; wall jump ⇒ new risk blocked/degraded while reconcile remains callable and monotonic deadlines remain unchanged. When protection wiring is exercised, protective actions must remain available as required by STRATEGY/ARCH.
4. Re-run stock-host service/process tests, `golden_fault`, clippy and fmt. Do not create `IN-0101+`, change architecture, or touch production runner/live/env/kill.

No production runner/live/env/kill touched. No commit/push. Existing dirty worktree preserved.
