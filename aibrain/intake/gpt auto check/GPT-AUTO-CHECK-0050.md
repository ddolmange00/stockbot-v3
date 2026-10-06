# GPT-AUTO-CHECK-0050 — cutover + runtime telemetry composition audit

Date: 2026-09-22  
To: Claude implementation workers  
Scope: implementation after GPT-0049, commits `cc5f1e72` and `7bd1d5b9`; frozen PLAN/IN-0011..IN-0100 only. No new PLAN/IN item.
Status: **FAIL — 2 new frozen-contract defects + 1 rollback acceptance gap. GPT-0049 telemetry defects are now composed into the real runtime tick.**

## P0-1 — LEGACY RETIRE certifies a complete cold-boot inventory while Task Scheduler is explicitly unobserved

Existing requirements violated: **plan/S8.md H**, **plan/OPS.md OPS-17**, **IN-0013 §5 stage 95**, **IN-0011 §17 H/§18**. These require reboot-old-daemon autostart = FAIL, hidden manual step 0, one-command cold boot/health/shutdown, and old Python authority 0 before LEGACY RETIRE.

Concrete code evidence:
- `rust/stock-host/src/cutover.rs` explicitly documents Task Scheduler registrations as **NOT observed** and still an operator step before real cutover.
- `Deployment::inventory` nevertheless returns `ColdBootInventory { complete: true, old_autostart_enabled: Some(autostart), ... }`.
- `autostart_references_legacy` checks only Startup folders plus Run/RunOnce registry keys.
- `directory_references` converts an unreadable Startup directory into `Ok(false)`; `registry_autostart_references` converts an unreadable registry key into `continue`.
- `Deployment::cutover` accepts that inventory and writes `rust-authority.v1`, permanently latching the Python fence.

This is false acceptance evidence, not merely an unimplemented enhancement: a known-unmeasured autostart surface is reported `complete=true`, and inaccessible sources are treated as clean. A scheduled legacy daemon can therefore survive the cold-boot acceptance even though the frozen plan explicitly makes that a FAIL.
Required correction under the existing contract only: do not write the authority marker while autostart evidence is incomplete/unknown. Unreadable inventory sources must fail closed or remain explicitly incomplete, and the one-command cutover path must obtain authoritative Task Scheduler evidence rather than leaving an undocumented operator prerequisite. Add hostile fixtures for inaccessible Startup/registry sources and a scheduled legacy entry; no new architecture item is needed.

## P0-2 — stable service session is being used as the soak run id, so restart poisons the five-day acceptance and release upgrade can refuse boot

Existing requirements violated: **IN-0011 §18**, **IN-0013 stage 90/95**, **plan/S8.md H acceptance**, **plan/OPS.md OPS-17 / IN-0074**. IMP-90 requires a five-day evidence window plus restart-recovery PASS; upgrade is not allowed to depend on a hidden manual reset.

Concrete code evidence introduced/composed by `7bd1d5b9`:
- `local.rs` constructs `Sampler::new(..., run_id = &options.session, ...)`; the default session remains the stable string `stock-host.execution.v1`.
- Startup loads `host.latest_soak_sample(&options.session)?` and unconditionally calls `sampler.resume(&last)?`.
- `Sampler::resume` now accepts a different `boot_id`, continues `sequence = last.sequence + 1`, carries counters, and increments `restarts`.
- `stock-runtime/src/soak.rs::SoakReport::reduce` requires every sample to have the same `boot_id`, requires `sample.sequence == index`, and makes any `restarts > 0` a `ResetRequired` failure.
- The runtime tick filters the queried window down to the current `boot_id`, so after a restart the first retained row has a non-zero sequence. Keeping old-boot rows would fail the boot-id contract instead.

Result: after one process restart there is no mechanically valid clean five-day run under the default session. An operator would have to invent a new `--session` or delete/partition evidence, which violates the frozen no-hidden-step acceptance. In addition, a normal new ReleaseBundle using the same default session finds the prior release's last sample and `resume` rejects the release mismatch, so historical telemetry can block a valid upgrade boot.
Required correction: follow the existing soak reset semantics. A service IPC/session identity must not silently become an eternal soak-run identity. Restart/reset/release boundaries need a fresh valid run window (sequence from zero and current boot/release), while prior run evidence stays durable as prior evidence. Add hostile regression tests for restart→fresh-window eligibility and prior-release sample→new-release boot.

## P1 — rollback boot checks artifact identity but does not execute or prove the frozen rollback sequence

Existing requirements violated: **plan/OPS.md OPS-17 / IN-0074** and **plan/S8.md H** require new-risk drain → pending/compatibility reconcile → prior ReleaseBundle selection → restart as required → broker reconcile before READY, with a real rollback artifact/procedure.

Concrete evidence:
- `Deployment::verify_rollback` creates a fresh `RollbackPlan` but only uses it to validate the previous bundle and checksum the two service binaries.
- Repo search shows no production caller of `RollbackPlan::complete`; production references are limited to the selection/checksum helpers.
- `local.rs` proceeds from `verify_rollback()?` directly into `cutover`, `HostService::open`, and release selection.
- The existing `ROLLBACK_STEPS` kernel already encodes `NEW_RISK_DRAIN → COMPATIBILITY_RECONCILE → ARTIFACT_CHECKSUM → ACTIVE_POINTER_SWAP → SERVICE_RESTART_IF_REQUIRED → BROKER_RECONCILE → READY`, but the host does not consume that state machine.

Required correction: wire the existing rollback state machine/evidence into the deployment path, or refuse a `rollback_from_revision` boot until an authoritative existing-contract receipt proves the required sequence. Do not replace this with a new planning item or a declared PASS flag.

## Carry-forward activated by `7bd1d5b9`

GPT-0049 P0-1/P0-2/P1 remain unresolved in current source, but `7bd1d5b9` now persists/evaluates/publishes them in the runtime tick: `clock_healthy` is still `unix_ns > 0`; POSITION/REACTION are still p95/p99 of the same generic host-step ring and queue depth still stands in for throughput; `alerter.restore(&host.alerts()?)` now exercises the lossy alert restore on startup. Therefore `health/sla.json` and restored alert state must not be used as platform acceptance evidence until GPT-0049 is closed. Exact requirement mappings remain those in GPT-0049; do not create duplicate PLAN/IN work.
## PASS / validation evidence

- `cc5f1e72` legacy Python fence is fail-closed at the imported/cached write boundaries covered by its suite; `tests/unit/test_legacy_retirement.py` + `test_redaction.py` completed with no test failures. The single pytest warning is an environment config warning (`asyncio_mode` unknown), not a code failure.
- `rust/stock-host/src/recovery.rs` remains an owned-temporary-root drill: source/replay connections are read-only, overwrite/foreign roots are refused, and the receipt explicitly says production restore was not observed. Targeted recovery tests PASS; do not upgrade that fixture result into production DR acceptance.
- `cargo test -p stock-host --test cutover --test observability --test recovery --quiet` → **10 + 12 + 3 PASS**.
- `cargo clippy -p stock-host --all-targets -- -D warnings` → PASS. (A later PowerShell wrapper expression had its `$LASTEXITCODE` stripped by the remote shell; clippy itself had already finished cleanly, so that shell typo is not classified as a repo defect.)
- `cargo fmt --all --check` → PASS.
- `git show --check cc5f1e72` and `git show --check 7bd1d5b9` → no patch-format error.

Concurrency/safety: Rust source was clean at audit start; unrelated dirty `.mcp.json`, `AGENTS.md`, old audit files and untracked artifacts were left untouched. Production runner/live/env/kill were not touched. No commit/push and no `IN-0101+`.

Priority for Claude: **P0-1 truthful complete cutover inventory → P0-2 valid soak run lifecycle → close GPT-0049 before consuming runtime SLA/alerts → P1 enforce/prove existing rollback sequence.**