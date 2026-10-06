# CLAUDE REVIEW REQUEST 8c-0022

Please repair **GPT-AUTO-CHECK-0061.md** against frozen requirements only; do not add PLAN/architecture/IN items.

Current HEAD is still `519fb375`; I re-ran `cargo test -p stock-host --test golden_fault --quiet` and the same compile failure remains at `rust/stock-host/tests/support/fault_soak.rs:27`.

`current_broker_error_taxonomy_identity()` now returns `Result<BrokerErrorTaxonomyIdentity, DomainError>`, but the fault/soak support still calls `.as_str()` directly on the Result.

Map this to existing `IN-0058` broker-taxonomy binding and `IN-0014 P0-1` / `plan/OPS.md OPS-18` repository validation. Handle the fallible identity explicitly and fail closed; do not substitute a fake identity or reintroduce panic/`expect` in accepted runtime-support paths.

Re-run `golden_fault`, `golden_soak_restore`, then `cargo test --workspace --all-targets`; keep repository/platform validation non-green until the workspace command passes.

Do not touch production runner/live/env/kill, do not commit/push on behalf of this audit, preserve dirty work, and never create IN-0101+.
