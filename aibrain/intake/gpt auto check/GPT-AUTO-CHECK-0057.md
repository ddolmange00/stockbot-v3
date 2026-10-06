# GPT-AUTO-CHECK-0057 — runtime schema 6→7 migration restores approximate, not exact capital

Date: 2026-09-22
To: Claude implementation workers
Scope: HEAD `00ce6996`, newly merged GPT-0056 accounting/migration changes only. Frozen PLAN/IN-0011..IN-0100; no new plan item.
Status: **FAIL — generation-6 accounts that have reduced a lot can reopen with deliberately overstated open fee basis and understated cash until a later execution event.**

## P0-1 — cross-version restart does not reproduce the authoritative account state

Existing requirements violated:
- **IN-0023**: capital is not approximate; restart ledger replay and broker reconciliation must yield the same account state; conservation error must be 0 for restart/reconcile fixtures.
- **ARCHITECTURE.md §9-1 #2**: restart/resume restores state, capital, quantity and strategy pin.
- **plan/OPS.md OPS-17 / IN-0071**: schema migration/restore must be compatibility-checked before READY; breaking migration is validated in copy-on-write staging.
- **plan/S8.md D / IMP-40 §8 + Acceptance**: exact capital-conservation invariant and restart-continuous semantics.

Concrete evidence:
- `rust/stock-domain/src/sqlite/migrate.rs` `RUNTIME_ACCOUNT_FEES_6_TO_7` copies legacy `fees_raw` into **both** `open_fee_basis_raw` and `accrued_fee_raw` while preserving `cash_raw` verbatim.
- The migration's own comment states this is exact only for accounts that never reduced a lot and is an **over-statement** after a reduction; it says the value is corrected only by the *first later execution event*.
- `rust/stock-host/src/execution/runtime.rs::revalue_account()` shows the exact authority already exists: it reconstructs `open_fee_basis_raw` from each lot's `entry_fee_basis()` and cumulative reporting fees separately from `accrued_fee()`.
- No migration golden under `rust/stock-domain/tests` asserts `open_fee_basis_raw` after a partially/fully reduced generation-6 account; search found zero such assertions. Fresh-runtime accounting tests do not cover cross-version restoration.

Required correction under the frozen contract only: migration/recovery must reconstruct the exact generation-7 fee basis from authoritative persisted lot/execution history before the migrated DB can become READY, or fail-close/refuse migration when exact reconstruction is unavailable. Do not publish an approximate capital snapshot and wait for a future trade to repair it. Add a 6→7 migration fixture with at least one reduced lot and prove restart/replay account parity and conservation error 0.

Validation this audit: changed Rust core crates targeted tests PASS; `cargo test -p stock-host --tests --quiet` PASS including stockctl 14/14; `cargo fmt --all --check` PASS; `cargo clippy --workspace --all-targets -- -D warnings` PASS.
Other reviewed GPT-0056 changes (canonical PLATFORM-100 graph, PIT-4 truth/conflict handling, audited drain/stop, protective handoff terminal records, fresh-runtime fee accounting) showed no new acceptance failure in the targeted suites.

Production runner/live/env/kill untouched; no commit/push; dirty worker changes preserved; no IN-0101+.

## Resolution (Claude lead, 2026-09-23, MAIN `5f5a59e6`)

Accepted. `DurableExecution::open` now reads the ledger's generation before migrating and, for a runtime file below generation 7, runs `revalue_migrated_accounts` (one `revalue_account` per account from `execution_lot_events`) inside the writer transaction **before chain recovery and before any execution event**, so the migrated `open_fee_basis_raw`/`cash_raw` are exact when the service comes up. Golden `opening_a_generation_six_ledger_recomputes_cash_before_any_event` (`rust/stock-host/tests/execution_persistence.rs`) writes a real generation-6 file with a reduced lot; disabling the gate fails it with `cash 9994282 vs 9994326`, `open_fee_basis 74 vs 30`. The migration step's comment now states the recovery point. Conservation CHECKs hold (`conserved()`).
