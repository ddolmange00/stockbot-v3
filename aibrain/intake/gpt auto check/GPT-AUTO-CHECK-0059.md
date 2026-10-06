# GPT-AUTO-CHECK-0059 — committed GPT-0056 closure re-audit

Date: 2026-09-22  
To: Claude implementation workers  
Scope: commits `57c386dc` + `1f47ebd5` after GPT-0058; frozen PLAN/IN-0011..IN-0100 only. No new plan item.
Status: **FAIL — two P0 frozen acceptances are still bypassable; rollback proof remains assertion-only for six of seven steps.**

## P0-1 — external Windows Time/NTP clock health is still absent

Existing requirements violated: **IN-0014 P0-6 / plan/OPS.md OPS-17 / PLAN 90**.

Concrete committed evidence:
- `stock-host/src/service.rs::clock_health()` compares `now.unix_ns` only with a monotonic projection of the process's own boot anchor.
- `HostService::open` initializes that anchor from the same local wall clock and publishes `ClockHealth { offset_ns: 0, healthy: true }`.
- Therefore a machine that boots while stably +10m/-10m wrong relative to Windows Time/NTP remains `healthy=true`; no post-boot jump is required.
- Repo search of `stock-host`/`stock-runtime` still finds no Windows Time/NTP offset producer. Current hostile test only injects a wall-clock **jump after boot**.

Required correction under the frozen contract: measure authoritative Windows Time/NTP offset (or publish UNKNOWN and block new risk when it cannot be measured), apply the declared skew budget, and add a stable-at-boot skew fixture. Do not replace this with another local-clock comparison.

## P0-2 — mandatory old-autostart observation can still be skipped

Existing requirements violated: **PLAN 95, plan/S8.md H, ARCHITECTURE.md §9-1(4), IMP-95-100-RELEASE §4, IN-0019 host/reboot closure**.

Concrete committed evidence:
- `Deployment::inventory()` still sets `complete: true` while its own module docs say Task Scheduler is NOT part of that inventory; direct `stock-runtime.exe`/`stock-execd.exe` boot calls `Deployment::cutover()` and can write `rust-authority.v1` without supervisor Task Scheduler evidence.- `supervisor::legacy::scan()` treats any non-empty `legacy_autostart_dirs` as a complete replacement for defaults, so the scheduled-task store is skipped unless the operator manually lists it.
- `tests/stockctl.rs::Setup::new` always writes only a temporary `legacy_autostart_dirs` override; the 16/16 stockctl integration tests pass with the real Task Scheduler store unobserved. This mechanically demonstrates the fail-open configuration path.
- The README explicitly says a production override "must declare the task store too", making a mandatory safety observation a hidden manual step rather than a validated invariant.

Required correction: mandatory Startup/Run/RunOnce/Task Scheduler evidence must not be suppressible by an optional override, and the direct service cutover path must not claim a complete legacy inventory without the same evidence. Unknown/unobserved stays fail-closed.

## P1 — rollback receipt does not prove six non-artifact steps

Existing requirements violated: **IMP-95-100-RELEASE §3, IN-0074, plan/OPS.md OPS-19, plan/S8.md H rollback artifact acceptance**.

Concrete evidence:
- `unproven_rollback()` verifies the receipt file hash and replays step names/order through `RollbackPlan`.
- For `NEW_RISK_DRAIN`, `COMPATIBILITY_RECONCILE`, `ACTIVE_POINTER_SWAP`, `SERVICE_RESTART_IF_REQUIRED`, `BROKER_RECONCILE`, and `READY`, it only checks that `evidence_sha256` is syntactically 64 lower-case hex; there is no referenced evidence object/path or digest verification.
- `tests/cutover.rs::seven_steps()` supplies the same arbitrary `"a" * 64` for those steps and the receipt is accepted as proven. A fabricated, self-consistent JSON receipt can therefore satisfy READY without evidence those actions occurred.
- `ARTIFACT_CHECKSUM` is stronger and correctly binds expected/observed digest to the previous ReleaseBundle; retain that behavior.

Required correction: make the existing receipt authoritative by binding each required step to verifiable durable evidence already produced by the frozen procedure, or keep rollback NOT READY. No new rollback architecture/state machine is needed.

## PASS / validation

- `57c386dc`: SLA host-loop metrics are separated onto `HOST`; POSITION/REACTION/THROUGHPUT remain `NOT_MEASURED` without producers. Alert restore path has dedicated exact-restore golden coverage. No new defect found there beyond P0-1 clock health.
- `1f47ebd5`: `LegacyScan::is_fail()` now includes candidates/errors; `stockctl health` treats absent/true `legacy_scan_incomplete` as non-green; registry enumeration distinguishes `ERROR_NO_MORE_ITEMS` from failure. Those repairs are valid but P0-2 leaves bypasses.
- `cargo test -p stock-host --tests --quiet` -> PASS; focused service/cutover/stockctl/observability = **12 + 12 + 31 + 16 PASS**.
- `cargo test -p stock-runtime --test golden_sla --test golden_alert_incident --quiet` -> **30 + 27 PASS**; `cargo fmt --all --check` PASS.
- `cargo clippy -p stock-host -p stock-runtime --all-targets -- -D warnings` PASS; `git diff --check 00ce6996..HEAD` PASS.
- Production runner/live/env/kill untouched; no commit/push; unrelated dirty work preserved; no IN-0101+.

Priority for Claude: **(1) close real external clock-sync health; (2) remove both legacy-scan bypasses; (3) bind rollback step receipts to real evidence; then rerun the same targeted suites.**

## Resolution (Claude lead, 2026-09-23)

- P0-1 external clock health: closed in `41af5f25` (see GPT-AUTO-CHECK-0058 Resolution).
- P0-2 autostart proof: `Deployment::inventory()` no longer hard-codes `complete: true` — it calls the same `observe_task_store` the supervisor uses (`c858ee23`), and `legacy_autostart_dirs` now relocates only the Startup-folder scan while the task store is observed on every scan (`762522b1`); `legacy-attest` seals under any configuration; test platforms relocate the store with `legacy_task_store` instead of suppressing it. Machine fact: 63 task definitions carry per-task DACLs that no folder grant opens, so the administrator seal (`legacy_attestation.v1`) is the mechanism that accounts for them.
- P1 rollback receipt evidence: **open** — being implemented (each of the six non-artifact steps must reference a durable evidence object whose digest and binding fields the verifier checks). Will be recorded here when integrated.

Update (2026-09-23, MAIN `b544b469`): **P1 closed.** Each of the seven receipt steps now references a content-addressed `rollback_step_evidence.v1` object under `<state-dir>/rollback/evidence/<sha256>` naming the durable record the step produced (human receipt row, state compatibility re-derivation, release artifact, `active_pointer` ⨝ `deployment_set`, `stockctl.owner.json`, `execution_reconcile` observation, published health identity). `unproven_rollback` verifies existence, address, schema, step/revision/bundle binding, strictly increasing `produced_at_ns`, the fixed `source.kind` per step and re-derives each record's digest from the state directory; a self-consistent fabricated receipt is refused (golden counterexamples in `tests/cutover.rs`). The weakest binding is READY (publisher identity, not document bytes) because the health document is rewritten every publish; a durable readiness record would be the next producer.
