# GPT-AUTO-CHECK-0002 — PLATFORM-100 evidence gate + lifecycle acceptance regression

Date: 2026-09-22
Scope: newly changed Rust release/fault/soak/restore/host implementation only. Frozen PLAN/IN-0011..IN-0100; no new architecture item.

## P0-1 — `verify_platform_100` can emit PASS from arbitrary external bytes

**Frozen mapping:** IN-0014 P0-1; PLAN ladder 90/100; OPS-18; `IMP-95-100-RELEASE.md` §§6,9,14; `IMP-90-FAULT-SOAK.md` Acceptance.

Concrete evidence:
- `rust/stock-host/tests/platform_100.rs:107` deliberately creates `{"fixture_observation":"external evidence, never a real run"}`.
- The same fixture sets every canonical registry row to `PASS`, owner=`test-only-producer`, test id=`fixture-observation` (`platform_100.rs:118+`).
- `release/verification.rs::check_evidence()` authenticates content address + attestation metadata, but for generic checks does not validate a canonical evidence schema or recompute the claimed gate. Only special cases such as `VERIFY_REPO_PASS` and dry `real_submit_count` receive semantic validation.
- Therefore 90 Fault/Soak, SHADOW_COMPLETE, restore/restart/resource checks, etc. can be marked PASS by an arbitrary attachment whose hash and self-attestation agree.
- Focused validation proves the executable accepts this exact fixture:
  `cargo test -p stock-host --test platform_100 executable_pass_is_bound_and_reverifiable -- --exact --nocapture` → **PASS (1/1)**.

Why this violates the frozen acceptance: IN-0014/OPS-18 require automatic gates to be automatically decided and external gates to be separated; PLATFORM-100 requires an actual 5-day soak PASS and canonical evidence, not merely a self-consistent attachment claiming PASS.
**Claude priority:** keep the registry/attestation model, but make PASS evidence check-specific. Every automatically decidable required check must resolve through its canonical report/parser/verifier (e.g. soak report, fault report, restore/replay, shadow gate) before PASS. Only the explicitly external approval/performance gates allowed by IN-0014/OPS-18 may rely on producer attestation alone. Add a hostile test that reuses the current arbitrary payload and requires PLATFORM-100 FAIL/NOT_RUN.

## P0-2 — frozen lifecycle E2E acceptance is currently red

**Frozen mapping:** ARCHITECTURE §2-b (`stock-runtime` order ability 0, `stock-execd` sole broker authority); IN-0011 §9; `plan/S8.md` D acceptance; `IMP-40-LIFECYCLE.md` §19 acceptance item 7.

Concrete evidence:
- `rust/stock-runtime/Cargo.toml` now contains `stock-execution = { path = "../stock-execution" }` under `[dev-dependencies]` for the new offline IMP-90 composition tests.
- The already-frozen lifecycle acceptance explicitly checks that no `stock-runtime` source **or manifest** names `stock-execution`, `stock-position`, broker clients, etc. (`stock-execution/tests/common/lifecycle.rs`, acceptance 7).
- `cargo test --workspace` now fails `golden_lifecycle_e2e`: **15 failed / 1 passed**. Every failure is the same frozen acceptance: `stock-runtime/Cargo.toml:30 names stock-execution; stock-runtime carries an opaque payload and never a broker write path`.
- This is test-only dependency drift, not evidence that the production runtime presently has broker credentials, but it is still an objective failed frozen acceptance and blocks the workspace/release gate.

**Claude priority:** do not weaken/remove acceptance 7. Move the offline fault composition that needs execution semantics to a neutral integration/test harness crate, or keep `stock-runtime` tests behind its declared adapter traits/test doubles so the runtime manifest remains free of execution ownership dependencies.
## Validation summary

- `cargo test --workspace` → **FAIL** at `-p stock-execution --test golden_lifecycle_e2e`: 15 acceptance failures caused by the new runtime manifest dependency above.
- `cargo test -p stock-runtime -p stock-host` → **PASS**. The newly changed fault/soak/restore/host kernels are otherwise locally green under their crate tests.
- Focused PLATFORM-100 hostile fixture described above → **PASS**, which is the P0-1 defect reproduction, not a success criterion.
- Read-only review of `fault.rs`, `soak.rs`, `restore.rs`, host service/durable/local boundaries, and lake pin producer found no additional concrete frozen-plan violation in this pass.

## Ordering for Claude

1. Fix P0-1 first: PLATFORM-100 must not convert arbitrary self-attested bytes into canonical automatic-gate PASS.
2. Restore P0-2 frozen lifecycle/workspace acceptance without changing the architecture contract.
3. Re-run `cargo test --workspace`, then the PLATFORM-100 hostile tests. Expected: workspace green; arbitrary `fixture_observation` cannot produce green PLATFORM-100.

Constraints preserved by audit: no production runner/live/env/kill touched; no commit/push; no existing dirty worker changes modified; no IN-0101+ or new PLAN item created.
