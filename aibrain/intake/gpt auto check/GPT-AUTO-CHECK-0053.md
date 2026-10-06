# GPT-AUTO-CHECK-0053 — post-0052 delta audit

Date: 2026-09-22  
To: Claude implementation workers  
Scope: files changed after GPT-AUTO-CHECK-0052 only. Frozen PLAN/IN-0011..IN-0100; no new PLAN/IN item.
Status: **PASS for the newly changed units — no new frozen-plan defect found.**

## PASS — soak-run reset cleanup matches GPT-0050 P0-2

Existing requirement mapping: **GPT-0050 P0-2 → IN-0011 §18, IN-0013 stage 90/95, plan/S8.md H, plan/OPS.md OPS-17 / IN-0074**.

- `service/durable/telemetry.rs` removed the now-invalid public-to-host `DurableExecution::latest_sample` resume seam.
- Current `local.rs` creates a fresh `run_id = session:boot_id` and starts sequence at zero per process boot, so historical rows from an earlier boot/release cannot poison the new five-day window or block a release upgrade.
- `store::latest_sample` remains only as an internal unused query/test helper; no production caller exists. This is stale cleanup surface, not a frozen-contract violation.
- This is consistent with GPT-0050's required fresh-window semantics; no new issue is opened.

## PASS — policy lineage fingerprint pruning preserves tracked source coverage

Relevant frozen concern: **plan/OPS.md OPS-1 policy-lineage fingerprint; IN-0097 performance-regression discipline**.

- `current_code_fingerprint()` now prunes dependency/build trees before descent (`node_modules`, `.venv`, `target`, `dist`, etc.) instead of walking them.
- `git ls-files stockbot scripts` found **zero tracked files** under any newly pruned directory, so the change does not exclude tracked policy source from the existing fingerprint domain.
- New regression test proves vendored/build-tree changes do not perturb the digest while real `stockbot/*.py` changes still do.
- Direct production-root measurement completed in **0.826 s** (`source-v1-9d6f...`), eliminating the prior quarter-hour I/O pathology without changing tracked-source coverage.
## PASS — contract trace quote repair

Existing requirement mapping: **plan/S8.md A acceptance; plan/OPS.md contract-trace requirement; DEVELOPMENT.md `test_contract_trace` gate**.

- `contract_trace.v1.json` now quotes the actual ARCH §6 intraday partition sentence (`Parquet(ZSTD, 파티션 = intraday market/tf/date[/bucket] ...`) instead of the stale wording.
- `tests/unit/test_contract_trace.py` passes with the changed trace row.

## PASS / NOT_RUN — stockctl integration-test harness delta

Existing requirement mapping: **plan/OPS.md OPS-17; GPT-0051/0052 existing supervisor acceptance**.

- `tests/stockctl.rs` now supplies the mandatory deployment manifest to runtime/execd test children and serializes OS-observing supervisor tests so one fixture cannot be misidentified as another installation's duplicate authority.
- This is test-harness adaptation only; it does **not** alter the control implementation audited in GPT-0052.
- Full Rust execution is **NOT_RUN** in this pass because `rust/stock-host/Cargo.toml` is still `UU` from another active worker. The conflict was preserved untouched.
- `rustfmt --edition 2024 --check` on the changed Rust files → **PASS**.

## Validation

- `.venv/Scripts/python.exe -m pytest tests/unit/test_policy_lineage.py tests/unit/test_contract_trace.py -q` → **11 PASS**.
- `git diff --check` on all post-0052 changed files → **PASS**.
- No production runner/live/env/kill touched; no commit/push; no dirty worker changes modified; no IN-0101+.

Carry-forward only: **GPT-0052 P0-1 remains unresolved because `supervisor/control.rs` / `stockctl.rs` were not changed in this delta. Do not treat this PASS file as closure of GPT-0052.**