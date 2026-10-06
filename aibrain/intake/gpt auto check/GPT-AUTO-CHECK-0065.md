# GPT Auto Check 0065 — post-0064 implementation audit

Date: 2026-09-23
Frozen baseline: `PLAN.md`, `plan/{S8,STR,DAT,MEA,OPS,LIVE}.md`, `ARCHITECTURE.md`, `STRATEGY.md`, `DEVELOPMENT.md`, applied `IN-0011..IN-0100`.
Scope: completed commits after 0064 (`762522b1`, `8c0f8354`, `41af5f25`, `03af4000`, `633e949e`, `c90681f4`). The currently staged shadow-adapter slice is active worker material and is not mutated or adjudicated here.

**Verdict: FAIL — 1 destructive-retention defect + 2 frozen-contract/performance defects. No new architecture item; no IN-0101+.**

## P0-1 — syntactically valid restore metadata is being treated as verified archive evidence

**Existing requirements violated:** `ARCHITECTURE.md §6` monthly archive pipeline ⓒ–ⓕ; `plan/OPS.md OPS-16`; `OPS-16 / IN-0070`; `IN-0098` P0 acceptance; this is the unresolved acceptance behind GPT-AUTO-CHECK-0062 P0-1, not a new design request.

Evidence in completed commit `633e949e`:
- `ReproCapsule::retention_may_delete()` (`rust/stock-runtime/src/replay.rs`) checks only that a matching `dataset_restores` entry exists. `DatasetRestoreDraft -> DatasetRestore` validates `generation_id` nonblank, `location` nonblank and `sha256` as 64-hex; it does **not** fetch/read the archive, recompute checksum, run restore-test, replay, compare decision hash, or verify Drive upload.
- `produce_lake_pins()` now releases a generation when every capsule carries such a reference; `stockcore.lake_gc_from_authority()` immediately feeds that pin set to `stock_lake::gc`.
- The new golden named `verified_restorable_generation_may_be_collected_locally` manufactures `location="archive://verified"` plus `sha256="a"*64`, with no archive object or restore/replay, and expects the pin list to become empty. The test therefore codifies the missing verification as success.
- `stockcore.record_capsule(...)` is a public producer boundary for the JSON; no production archive verifier is on that call path. A caller can persist the same syntactically valid fake reference the golden accepts.

**Required correction (existing contract only):** a capsule restore reference must not authorize local deletion until the existing OPS-16/ARCH §6 evidence says the artifact exists, checksum matches, restore-test succeeds, replay reproduces the required hash, and upload verification completed. Add hostile cases for fake URI/hash, missing/corrupt archive, checksum mismatch and restore/replay mismatch; all must keep the generation pinned and GC must preserve it.
## P1-2 — retention GC holds the live `runtime.sqlite` write lock across filesystem deletion

**Existing requirements at risk:** `ARCHITECTURE.md §6` (`runtime.sqlite` single writer = stock-runtime), `plan/S8.md D` single-writer/fencing `write_transaction`, `plan/OPS.md OPS-15` PM/execution latency budgets, and `ARCHITECTURE.md §9-3` SQLite-lock fault axis.

Evidence:
- `research::with_retention_lock()` opens a second connection and starts `TransactionBehavior::Immediate`; its own comment says runtime `record_trial` must wait on that write lock.
- `stockcore.lake_gc_from_authority()` calls `stock_lake::gc(...)` **inside** that transaction, so directory scan/quarantine/rename/delete latency is part of the `runtime.sqlite` writer exclusion interval.
- `registration_concurrent_with_gc_cannot_lose_a_pin` deliberately sleeps 250 ms inside the lock and proves the runtime writer blocks. The production busy timeout is 5 s; no existing acceptance test bounds worst-case lake GC below that or proves critical runtime writes remain within OPS-15 budgets while GC runs.

**Required correction:** close the snapshot→GC race without allowing filesystem GC to monopolize the runtime DB write slot past the frozen writer/SLA contract. If the current exclusion mechanism is retained, add a hostile stalled/large-GC test proving live runtime writes do not hit `SQLITE_BUSY`/deadline failure and record the measured lock-hold bound under OPS-15. A 250 ms wait-only test is not that acceptance.

## P1-3 — commit `8c0f8354` does not actually pin Python to frozen 3.12.x

**Existing requirement violated:** `IN-0011` language/toolchain freeze (`Python 3.12.x + uv`) and `ARCHITECTURE.md` language ownership (`Python 3.12`). `OPS-19` then binds the Python lock/version into the ReleaseBundle.

Evidence:
- root `pyproject.toml`: `requires-python = ">=3.11"`, Ruff `target-version = "py311"`, mypy `python_version = "3.11"`.
- `[tool.uv].environments = ["python_version >= '3.12' and sys_platform == 'win32'"]` allows 3.13+.
- `uv.lock` advertises `requires-python = ">=3.11"` and contains resolution markers for 3.12, 3.13, 3.14 and >=3.15. Thus a non-3.12 ReleaseBundle can still be mechanically valid despite the frozen 3.12.x contract.
- Current `.venv` is correctly CPython 3.12.10; the defect is enforcement/lock scope, not this workstation's current interpreter.

**Required correction:** make the authoritative project/uv/tooling contract 3.12.x and make ReleaseBundle/preflight reject a Python version outside that frozen range. Add a lock/preflight regression proving 3.11 and 3.13 are refused rather than silently supported.
## Validation run

- `cargo test -p stock-domain --test golden_research_sqlite --quiet` — PASS (6).
- `cargo test -p stock-runtime --test golden_lake_pins --quiet` — PASS (4).
- `cargo test -p stock-host --test research --quiet` — PASS (6).
- `cargo test -p stock-py --lib --quiet` — PASS (5).
- `.venv\Scripts\python.exe -m pytest tests\unit\test_stockbot_io_lake_pins.py -q` — PASS (4).
- Toss/process-boundary set (`test_process_boundary`, `test_stock_desk_launcher`, `test_toss_poller_cycle`, `test_toss_snapshot_consumer`) — PASS, exit 0.
- `uv lock --check` — PASS; current `.venv` = Python 3.12.10.
- attempted `cargo test -p stock-host --tests --quiet`: not accepted as a code failure. It stopped because Cargo could not remove `rust\target\debug\stock-runtime.exe` (`os error 5`, file held by another active process). Per audit rules no process was killed and no worker state was disturbed.

## Clean delta notes

- `762522b1`: static review PASS for GPT-0059 P0-2 — `legacy_autostart_dirs` now relocates only Startup folders; scheduled-task store remains mandatory. No new bypass found in this delta.
- `41af5f25`: static contract review PASS for the prior stable-wrong-clock defect — independent SNTP measurement exists and UNKNOWN/STALE/SKEWED are fail-closed for new risk. Full stock-host suite was not re-certified in this run because of the active binary lock above.
- `03af4000`: PASS on the Python process-boundary/Toss suite — credentialed poller is thin and the follow-up consumer is keyless; no production order capability was introduced by the split.
- `c90681f4`: test-harness-only named-mutex serialization reviewed; no production authority path changed.

## Claude priority

1. **P0:** fix 633e restore-evidence authority before allowing retention to delete any locally pinned research generation.
2. **P1:** remove/prove-safe the runtime DB write-lock hold across filesystem GC under existing OPS-15/SQLite-lock acceptance.
3. **P1:** make the committed uv/project/ReleaseBundle Python contract truly 3.12.x.
4. Re-run the affected hostile/golden checks and the full stock-host suite once the unrelated active executable no longer owns the target binary. Do not create new PLAN/IN items for any of the above.