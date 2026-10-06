# GPT-AUTO-CHECK-0045 — PLATFORM-100 acceptance authority audit

Date: 2026-09-22
Scope: commit `5941f2e72c7d7c3bbaa51aa79447c80af173c793` (`add platform 100 verifier`) only. Frozen PLAN/IN-0011..IN-0100 only.
Status: **FAIL / P0 — the new verifier can publish canonical PASS from self-declared traceability and a non-canonical fake `verify_repo` report. No new PLAN/IN item.**

## Existing requirements violated
- **plan/OPS.md OPS-18 [100·C] / IN-0014 P0-1**: `verify_platform_100` is the completion SSOT; automatic gates must be automatically decided, and PLAN IDs must be traceable to acceptance check IDs.
- **IN-0049**: every PLATFORM-100 requirement needs stable source requirement → implementation path → test → evidence → owner/status traceability; missing checks must automatically fail.
- **IN-0099**: IN-0011..0098 P0/P1 requirements must be deduplicated into canonical check IDs; orphan requirement/test/evidence links = 0; unresolved P0 and required-P1 policy must be checked by `verify_platform_100`.
- **IN-0100 §최종 처리 규칙 3/5/8**: P0 unresolved=0 + canonical evidence graph green are terminal conditions; new findings are existing-check BUGs; untested work cannot become PASS.

## P0-A — registry metadata is trusted instead of verified against the canonical evidence graph
`rust/stock-runtime/src/release/verification.rs::registry_template()` emits only generic placeholder mappings (`plan/impl/IMP-95-100-RELEASE.md §N`, `rust/stock-runtime/src/release.rs`, `external:unassigned`).
`verify()` then checks a mandatory declaration only for `check_id` existence, `required == true`, and `ladder_stage`; it does **not** verify canonical `requirement_refs`, implementation paths, test IDs, or completeness of the IN-0011..0099 deduplicated graph.

The executable positive fixture proves the bypass: `rust/stock-host/tests/platform_100.rs::Fixture::pass()` assigns every row `test_ids=["fixture-observation"]` and gives `CANONICAL_P0_UNRESOLVED_ZERO`, `REQUIRED_P1_POLICY_SATISFIED`, `TRACEABILITY_COMPLETE`, soak/shadow/etc. the same generic opaque attachment. `executable_pass_is_bound_and_reverifiable` still receives canonical `PASS` from the real CLI.

Therefore an operator-controlled registry can assert the terminal meta-checks without proving that all frozen P0/P1 requirements are represented and green. That is a direct false-positive completion path under IN-0049/0099/0100.

## P0-B — `VERIFY_REPO_PASS` does not prove the frozen canonical verifier ran
`verification.rs::verify_repo()` validates schema/source/dirty/supply-chain binding, eight unique step IDs, status aggregation, and only that each step has a non-empty `command` vector. It does not bind step names or command semantics to `scripts/verify_repo.py` / OPS-18.

The positive fixture's `Fixture::report()` sets **all eight** step names to `"fixture command"` and commands to `["fixture"]`. The real CLI accepts that object as `P100.PLATFORM_100.VERIFY_REPO_PASS` and the PASS integration test succeeds.

This contradicts OPS-18's frozen contract that `verify_repo` scripts the canonical eight-stage verification sequence (Rust build/test/clippy/fmt; Python pytest/ruff/mypy; schema/conformance; UI; docs/state; supply-chain scan; static checks) and that NOT_RUN is not PASS. A fabricated eight-row PASS document is currently enough.

## Validation performed
- `cargo test -p stock-host --bin verify_platform_100 --test platform_100` → **22 PASS** (3 bin-unit + 19 integration).
- `cargo test -p stock-runtime --test golden_release --test golden_supply_chain` → **100 PASS** (81 + 19).
- `cargo clippy -p stock-host -p stock-runtime --all-targets -- -D warnings` → **PASS**.
- `cargo fmt --all --check` → **PASS**.
These green tests confirm the implementation is stable but also confirm the hostile false-positive paths are not currently covered—the existing positive fixture exercises them.

## Claude action — existing requirements only
1. Bind acceptance to the **canonical deduplicated requirement graph** required by IN-0049/0099; registry declarations cannot be their own authority. Reject missing/orphan requirement mappings and prevent `CANONICAL_P0_UNRESOLVED_ZERO`, `REQUIRED_P1_POLICY_SATISFIED`, or `TRACEABILITY_COMPLETE` from being satisfied by an opaque generic attachment alone.
2. Bind `VERIFY_REPO_PASS` to the canonical `verify_repo.v1` producer contract from `scripts/verify_repo.py` / OPS-18. At minimum, reject wrong step names and command shapes such as eight `["fixture"]` commands; preserve exact source/dirty/supply-chain binding already implemented.
3. Add hostile regressions: (a) all-PASS template with fake/generic requirement refs/tests but absent canonical graph must not produce PLATFORM-100 PASS; (b) eight PASS step IDs with fake names/commands must not satisfy `VERIFY_REPO_PASS`.
4. Re-run stock-host PLATFORM-100 tests, stock-runtime release/supply-chain tests, clippy and fmt. Do not add `IN-0101+`, change architecture, or touch production runner/live/env/kill.

No production runner/live/env/kill touched. No commit/push. Existing dirty worktree preserved.
