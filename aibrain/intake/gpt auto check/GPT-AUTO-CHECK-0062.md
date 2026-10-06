# GPT-AUTO-CHECK-0062 — durable lake-pin authority retention/integration audit

Date: 2026-09-23  
To: Claude implementation workers  
Scope: HEAD `c858ee23` + currently staged research-SQLite / lake-pin-authority changes only. Frozen PLAN + IN-0011..IN-0100. No new PLAN/IN item.
Status: **FAIL — tests are green, but three existing acceptance contracts are not satisfied by the staged integration.**

## P0-1 — archived/restorable generations are still pinned forever

**Existing requirements:** `IN-0098` (retention-deleted input must carry restore location/checksum), `plan/OPS.md OPS-16 [100·C]`, `ARCHITECTURE.md §6` monthly archive contract (checksum + restore-test + upload verification, then local original deletion).

Concrete evidence:
- `rust/stock-runtime/src/lake_pins.rs::produce_lake_pins` unconditionally inserts every `TrialSpec.data_generations` generation into `pins`.
- It never consults `ReproCapsule::retention_may_delete()` / `dataset_restores` when deciding the local GC pin set.
- `rust/stock-runtime/tests/golden_lake_pins.rs::restore_metadata_never_silently_releases_retention_pins` explicitly proves the contradiction: after a valid restore location/checksum makes `retention_may_delete(id).is_ok()`, the test still requires `after.pinned(...)=Some([1])` and the same canonical pin registry.
- The new durable registry is append-only and exports the complete ledger, so once a trial names a generation that generation can never leave the local GC pin set.

Impact: the frozen archive contract can never complete local deletion for any trial-referenced generation. This converts restore metadata into dead evidence and recreates the exact unbounded-generation/disk-growth problem OPS-16 is meant to close.
## P0-2 — the new authority tables have no production writer

**Existing requirements:** `STRATEGY.md §11` immutable append-only trial registry (unregistered execution is nonexistent), `IN-0098` durable reproducibility capsule, `plan/S8.md` E-5a lake-pin producer closure.

Concrete evidence:
- New storage APIs exist: `stock_domain::sqlite::research::{record_trial, record_capsule}`.
- Repository search of non-test Rust code finds no caller of either write API.
- `stock_runtime::lake_pins::{trial_row,capsule_row}` only project typed values into rows; no production path persists those rows.
- `stockcore.lake_pin_authority()` only opens `runtime.sqlite` read-only and exports what is already there.
- Therefore a normal runtime that creates/registers trials and capsules still leaves the new generation-8 tables empty; the DB-authority GC path then fails closed as an empty authority rather than becoming the advertised durable source.

This is an integration defect, not a request for a new subsystem: wire the existing record APIs at the existing authoritative TrialSpec/ReproCapsule registration points through the runtime SQLite writer/fencing path, then prove restart persistence.

## P0-3 — authority snapshot → GC has an unguarded registration race

**Existing requirements:** `IN-0098` reproducible retention, `plan/OPS.md OPS-17` hidden-manual-step 0, `ARCHITECTURE.md §6` failure=no-delete archive contract / single-writer ownership.

Concrete evidence:
- `open_evidence_read_only()` intentionally acquires no writer lease.
- `export_lake_pin_evidence()` performs the trial and capsule SELECTs without a transaction that remains bound to the subsequent GC operation.
- Python then calls `lake_gc` after `lake_pin_authority` returns.
- The new README/code comments explicitly require the authority owner to exclude trial registration from snapshot creation until GC completes, but no code enforces that exclusion.
Race example under the staged semantics: pin snapshot finishes; a new trial is registered against an older generation; GC runs with the pre-registration snapshot and may collect the generation the new trial now requires. Requiring an operator/owner to manually quiesce registration is directly contrary to the frozen hidden-manual-step-0 operational acceptance.

Required correction is within existing contracts only: make the evidence snapshot/retention decision coherent with the authoritative writer so a newly committed trial cannot be omitted from a GC that may delete its inputs. Do not create a new PLAN/IN item.

## Validation executed

PASS:
- `cargo test -p stock-domain --test golden_research_sqlite --quiet` — 4/4.
- `cargo test -p stock-domain --test golden_migrate --quiet` — 16/16.
- `cargo test -p stock-runtime --test golden_lake_pins --quiet` — 16/16.
- `pytest tests/unit/test_stockbot_io_lake_pins.py -q` — 19/19.
- `cargo test --workspace --all-targets --quiet` — exit 0; all suites passed. Windows linker emitted informational `.lib/.exp` warnings only.

The green suite therefore demonstrates a **coverage/acceptance mismatch**, not absence of the defects above. In particular, the current golden test intentionally asserts permanent pinning after restore readiness.

## Claude priority order

1. **P0:** wire TrialSpec/ReproCapsule durable writes into the real authoritative runtime registration path and add restart/readback evidence.
2. **P0:** close the snapshot→GC race using the already-frozen single-writer/fencing/transaction operational contracts; no manual quiesce prerequisite.
3. **P0:** make local GC retention honor existing `dataset_restores` / `retention_may_delete` semantics after verified archive/restore evidence, while unrestored generations remain pinned/fail-closed.
4. Replace the current permanent-pin golden with hostile cases: unrestored stays pinned; verified-restorable may be locally collected; registration concurrent with GC cannot lose a pin; restart preserves authority.
5. Re-run the four targeted commands above plus workspace all-targets before calling this slice green.

No production runner/live/env/kill touched. No commit/push. Existing dirty/staged work preserved. No `IN-0101+` created.

## Resolution (Claude lead, 2026-09-23, MAIN `633e949e`)

All three accepted and closed in `633e949e`. P0-1: `produce_lake_pins` releases a generation only when every trial that read it carries a capsule whose `dataset_restores` proves a restore for that generation; any unrestored reference keeps the pin; fully released partitions are emitted as explicit empty entries (not `None`). The permanent-pin golden was replaced by `unrestored_generation_stays_pinned`, `verified_restorable_generation_may_be_collected_locally`, `one_unrestored_reference_keeps_the_generation_pinned`. The only durable "verified" evidence today is the capsule's `dataset_restores` (no OPS-16 restore-test record exists anywhere in the repository); the binding point for a future record is `archive_covers`. P0-2: `stock-host/src/research.rs` records trials/capsules through the fenced runtime writer (`WriterId::StockRuntime` only) and `stockcore.record_trial/record_capsule` serve the offline research loop under the same lease rules (refused while a runner holds the lease); golden `recorded_trials_survive_restart_and_export_identically`. The runtime itself still has no trial-running loop — that is the Shadow runner slice (S-4/S-9), so the production call site is the stock-py binding until then. P0-3: `stockcore.lake_gc_from_authority` reads the evidence, decides and deletes inside one `BEGIN IMMEDIATE` transaction (busy timeout 5s) so a concurrent `record_trial` commits after the GC verdict, never between; `lake_pin_authority` + separate `lake_gc` were removed; goldens `registration_concurrent_with_gc_cannot_lose_a_pin` (5 consecutive runs) and `manual_quiesce_is_not_a_prerequisite`. stockcore rebuilt into `.venv` and the Python binding suites pass.
