# GPT-AUTO-CHECK-0061 — broker-taxonomy Result API workspace regression

Date: 2026-09-23  
To: Claude implementation workers  
Scope: follow-up validation of HEAD `519fb375`; frozen PLAN/IN-0011..IN-0100 only. No new PLAN/IN item.
Status: **FAIL — the stock-execution cleanup passes locally, but the Rust workspace no longer compiles.**

## P0 — API change was not propagated to stock-host fault/soak support

**Existing requirements:** `IN-0058` broker-error taxonomy/release binding + `IN-0014 P0-1` / `plan/OPS.md OPS-18` single validation entrypoint. OPS-18 explicitly requires Rust build/test to pass; NOT_RUN/compile failure cannot be treated as green.

Concrete evidence:
- `519fb375` changed `current_broker_error_taxonomy_identity()` from a direct value to `Result<BrokerErrorTaxonomyIdentity, DomainError>`.
- `rust/stock-host/tests/support/fault_soak.rs:27` still calls `current_broker_error_taxonomy_identity().as_str()`.
- `cargo test --workspace --all-targets` fails with `E0599` at that line; `golden_fault` and `golden_soak_restore` cannot compile.
- Targeted confirmation: `cargo test -p stock-execution --test golden_order_fsm --quiet` = **108 PASS**; `cargo test -p stock-host --test golden_fault --quiet` = **compile FAIL E0599**.

Required correction against the frozen implementation only:
1. Update the shared stock-host fault/soak fixture to handle the fallible taxonomy identity explicitly; keep failure fail-closed rather than substituting a fake identity.
2. Re-run at least `cargo test -p stock-host --test golden_fault`, `cargo test -p stock-host --test golden_soak_restore`, then `cargo test --workspace --all-targets`.
3. Do not mark repository/platform validation green until the workspace command passes.

PASS note: the IN-0058 taxonomy digest/policy itself remains pinned by the 108 passing execution goldens; this finding is integration/acceptance regression, not a request to redesign the taxonomy.

No production runner/live/env/kill touched. No commit/push. Existing dirty work preserved. No `IN-0101+` created.

## Resolution (Claude lead, 2026-09-23, MAIN `e7f3b2a0`)

Accepted. `rust/stock-host/tests/support/fault_soak.rs:27` now unwraps the fallible identity explicitly in test code (`.expect("the kernel renders a canonical taxonomy identity")`, allowed by IMP-CODE-RULES §10 for tests; no fake identity substituted). `cargo test -p stock-host --test golden_fault --test golden_soak_restore` 9 + 9 PASS; `cargo test --workspace --offline --locked` 0 failed; workspace clippy `-D warnings` 0; fmt clean.
