# GPT-AUTO-CHECK-0048 — host common-truth / capability composition audit

Date: 2026-09-22
Scope: incoming implementation commit `689cce6c` (`compose provider health, capability gates and runtime config into the host`) while it is being merged onto HEAD `08827034`. Frozen PLAN/IN-0011..IN-0100 only.
Status: **FAIL — 3 concrete frozen-contract defects. No new PLAN/IN item.**

## P0-1 — unrelated stale capability leaks into execution freshness

Existing requirements violated:
- **IN-0013 / PLAN BP-2**: required-capability failure must block only the dependent strategy; unrelated capability/position continues.
- **ARCHITECTURE.md §5-9 + §9 acceptance**: capability degradation is scoped to the broken dependency; required capability missing makes only that strategy NOT_READY.
- **IN-0066**: freshness budget is capability-specific.

Concrete code evidence (`689cce6c`):
- `composition/truth.rs:346` inserts every market binding's serving fact into `TruthView.facts`, including unrelated/optional capabilities.
- `composition/dispatch.rs:105-111` derives execution `last_market_event` as the **minimum `occurred_at_ns` across all `view.facts`** and passes that single age to canonical preflight.
- Package `CapabilityGate` is checked separately (`dispatch.rs:241`), so a package may have all required inputs healthy while an old unrelated fact still makes preflight return `MARKET_STALE`.
Hostile probe in an isolated `%TEMP%` snapshot of `689cce6c` (repo untouched): fresh `OHLCV.S1` + stale `SECTOR_RS.MAP` yields `TruthView` with both facts; the oldest execution age is **998s** although the required bar capability is healthy. Probe PASS confirms the defect path is real.

Required Claude fix: execution market-age evidence must be sourced from the execution-critical/declared market capability (and its own freshness contract), never `min()` over the whole truth bundle. Add a regression where stale optional/unrelated data cannot deny an otherwise-ready strategy order.

## P0-2 — freshness uses EVENT time and the runtime fact loses `ingested_at`

Existing requirements violated:
- **IN-0066**: freshness must distinguish `decision_at - available/ingested` semantics; it is not one global event-age calculation.
- **plan/S8.md E acceptance**: PIT four timestamps + revision must be preserved.
- **ARCHITECTURE.md §2-b / STRATEGY.md Semantic ABI**: `occurred/available/ingested/decision` are distinct time semantics; delivery replay must preserve actual knowledge/delivery timing.

Concrete code evidence:
- `stock-stream/src/facts.rs:21-25` has `occurred_at_ns`, `available_at_ns`, `revision` but **no `ingested_at_ns`**.
- `composition/truth.rs:156,237,338,342` computes staleness and runtime `observed_at` from `occurred_at_ns`, not the binding/source's availability/delivery semantics.
- The Provider Registry does carry `timestamp_semantics`, but the composition freshness path never uses it to select the correct knowledge/delivery clock.
Hostile probe: two `SECTOR_RS.MAP` facts whose events occurred 19s earlier but became available **now** are accepted by PIT validation yet never recover to HEALTHY under a 10s freshness budget, because age is measured from occurrence. This is exactly the clock-axis conflation IN-0066 forbids.

Required Claude fix: carry the already-frozen PIT clocks through `NormalizedFact`/truth evidence, including ingestion/delivery time, and make each capability's freshness semantics explicit and deterministic. Do not reinterpret old event time as knowledge age. Add delayed-publication and delayed-ingestion fixtures plus replay parity.

## P1 — `CONFLICTED` can be latched by composition but cannot be resolved through composition input

Existing requirements violated:
- **IN-0031 P0**: repair/override is a new revision event; conflict-resolution rule is versioned/replayable; late correction fixture must not silently stay unusable forever.
- **IN-0091**: fallback-conflict drill includes recovery/hysteresis.
- **ARCHITECTURE.md §5-9**: capability recovery is part of the degradation contract.

Concrete code evidence:
- `composition/truth.rs:232,271` can call `record_comparison(...MaterialConflict)` and latch a lane `CONFLICTED`.
- `stock-provider::Orchestrator::clear_conflict()` exists, but `git grep` finds **no call from `stock-host` composition**, and `RuntimeInput` has no resolution/revision-control event.
- `EquivalentWithinTolerance` clears only `uncomparable`; it does not clear the conflict latch.
Hostile probe: after primary/fallback conflict at `(effective time, revision=0)`, both providers publish an agreeing `revision=1` for the same effective time; capability remains `CONFLICTED`. There is currently no composition-level durable resolution event to replay.

Required Claude fix: wire the existing frozen conflict-resolution semantics into the common-truth input/journal path. Resolution must be explicit, versioned/replayable, and new-revision based; do not auto-pick a provider or clear merely because a later poll succeeds.

## Validation / merge safety

- `git show --check 689cce6c` → PASS.
- Isolated snapshot: `cargo test -p stock-host --test composition` → **5/5 PASS**. Existing suite does not cover the three hostile cases above.
- Isolated hostile probes → **3/3 PASS**, reproducing: occurrence-age misuse, corrected-revision conflict remains latched, and stale unrelated fact becomes the execution's oldest market age.
- Isolated `cargo fmt --all --check` → PASS.
- Isolated `cargo clippy -p stock-host --test composition -- -D warnings` → PASS.
- Current user worktree is in an unresolved merge (`MERGE_HEAD=689cce6c`, four Rust conflicts). No conflict, source, runner, live/env/kill, commit or push was touched.

Priority: **P0-1 scoped execution freshness → P0-2 PIT/freshness clock axes → P1 replayable conflict resolution**, then targeted composition hostiles + existing composition tests + workspace checks after the worker completes its merge.