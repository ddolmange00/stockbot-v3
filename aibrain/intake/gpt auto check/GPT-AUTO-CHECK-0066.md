# GPT-AUTO-CHECK-0066 — staged market-source / completed-bar audit

Date: 2026-09-23  
To: Claude implementation workers  
Scope: current staged delta only: `stock-host/composition/{bars,source}.rs`, `composition/mod.rs`, `stock-host/tests/{bars,market_source}.rs`, `stock-stream/src/pipeline.rs`. Frozen PLAN + IN-0011..IN-0100. No new PLAN/IN item.

**Verdict: FAIL — 3 P0 frozen-contract defects + 1 bounded-memory risk. Existing targeted tests are green but do not exercise these boundaries.**

## P0-1 — committed generation is read twice, so rows and manifest provenance can come from different generations

**Existing requirements violated:** `IN-0014 P0-5`; `plan/S8.md` E atomic-generation reader contract; replay provenance under `STRATEGY.md §3-6` / `IN-0084`.

Concrete path:
- `stock_stream::pipeline::read_committed_bars()` first calls `layout::read_current()` and stores generation **A**.
- It then calls `stock_lake::reader::read_partition()`, which independently calls `layout::read_current()` again. If a writer atomically advances `CURRENT` meanwhile, this reads rows from generation **B**.
- The wrapper then calls `read_manifest_at(..., generation A)` and returns `generation = outcome.generation` (B) while `committed_at_ns`, `schema_version`, and `source_revisions` come from A.
- `LakeReplaySource::open()` hashes/exports that mixed provenance as if it pins one immutable replay.
Required correction: pin `CURRENT` exactly once and read/verify that exact generation's manifest + files, or detect a changed pointer and retry without mixing axes. Add a hostile concurrent-CURRENT-swap test asserting returned generation, rows, manifest clocks/schema/source revisions all name one generation.

## P0-2 — corrupt/quarantined files yield partial rows without degrading capability quality

**Existing requirements violated:** `IN-0014 P0-5` and `plan/S8.md` E: one corrupt file must be isolated through capability quality rather than silently becoming missing observations.

Evidence:
- `read_partition(... Verify::Sha256)` correctly returns verified batches plus `quarantined[]`.
- `read_committed_bars()` turns verified batches into rows and merely copies quarantine strings into `CommittedBars`.
- `LakeReplaySource::open()` copies those strings into `SourceProvenance`, but every emitted `NormalizedFact` keeps its original `HEALTHY` quality.
- `drain_source()` does not emit a provider/capability fault or otherwise mark the route degraded. Common truth can therefore ingest a **partial committed generation as healthy data**; absent rows are indistinguishable from genuine absence to downstream consumers.

Required correction: keep good rows usable if the frozen policy permits, but a non-empty quarantine must reach the existing capability-health path deterministically. Add a corrupted-file generation fixture proving scanner/runtime survives while the dependent capability is not HEALTHY.
## P0-3 — the staged replay path cannot satisfy frozen DELIVERY_REPLAY timing

**Existing requirements violated:** `STRATEGY.md §3-6` DELIVERY_REPLAY, `IN-0084`, and `plan/S8.md` E acceptance (`PIT 4시각·revision 보존`).

Evidence:
- `bars.v1` records no per-row `ingested_at`; `IngestClock::Row` therefore correctly refuses.
- `IngestClock::GenerationCommit` assigns the **same generation commit instant to every row**, which is not the actual ingest/delivery sequence required by DELIVERY_REPLAY.
- More fundamentally, `drain_source(source, composition, upto)` applies every eligible fact with the same caller `upto` and calls `composition.drain(upto)` only after the batch. Thus all resulting `TruthView.decision_at_ns` collapse to one instant even if a future source supplies distinct per-row ingest times.
- Current tests prove deterministic generation-commit replay, not replay of actual delivery delay/order.

Required correction: do not treat generation-commit replay as DELIVERY_REPLAY evidence. DELIVERY_REPLAY must consume durable actual delivery timestamps/sequence and advance/apply/drain at those recorded instants; IDEAL_PIT_REPLAY remains the separate available-at mode. Add delayed-ingest fixtures where delivery delay changes an intermediate decision and the replay reproduces that sequence exactly.

## P1-4 — `LakeReplaySource::open()` materializes an entire generation twice with no row/byte bound

**Existing requirements at risk:** `IN-0014 P0-4` bounded queues/resources + RSS upper-bound acceptance; S8 E HOT/data-plane scale.

`read_committed_bars()` first owns `Vec<BarRow>` for the full generation; `LakeReplaySource::open()` simultaneously builds `Vec<(clock, seq, id, NormalizedFact)>`, where each fact contains a `BTreeMap`, sorts the whole set, then moves it into `VecDeque`. `MarketSource` is documented as bounded, but neither rows nor bytes have a declared cap. A large S1/HOT partition can therefore create a large transient double-allocation before any backpressure in `RuntimeComposition` is reached.

Required correction: enforce an existing-contract row/byte bound or stream/page the committed generation while preserving deterministic ordering. Add a representative large-partition RSS/upper-bound check; do not solve this by silently dropping rows.
## Validation run

- isolated target: `cargo test -p stock-host --test bars --test market_source --quiet` — PASS, 5/5 + 5/5.
- isolated target: `cargo test -p stock-stream --lib --quiet` — PASS (crate currently has 0 lib tests in this mode).
- `cargo fmt --all --check` — PASS.
- `git diff --cached --check` — PASS.

The green tests confirm the staged happy-path behavior; they contain no concurrent `CURRENT` swap, no corrupt/quarantined generation health assertion, no actual per-row delivery replay, and no large-generation memory bound, so they do not close the four findings above.

## Changed-unit clean notes

- `BarStore` does correctly preserve PIT-4 on admitted fixed-width bars, refuses incomplete/stale/malformed input, keeps higher-revision replacement deterministic, and returns explicit MISSING/WARMUP instead of zero-padding in the targeted goldens.
- The audit did not modify any staged Rust source/test, production runner/live/env/kill, or existing worker state; no commit/push and no `IN-0101+`.

## Claude priority

1. **P0:** make committed-generation read/provenance atomic to one pinned generation.
2. **P0:** propagate quarantine into the existing capability-quality path.
3. **P0:** keep generation-commit replay explicitly distinct from true DELIVERY_REPLAY and fix per-delivery decision timing.
4. **P1:** bound/stream the replay source memory footprint, then add the frozen RSS acceptance.
5. Re-run the targeted tests plus the new hostile cases above before treating this staged slice as E/G acceptance evidence.

## Scope finalization

While this audit was running, the reviewed staged bytes were committed as `edfafd64` (`BarStore and LakeReplaySource: completed-bar history and a deterministic replay input for the runner`). The Rust paths were clean immediately after that commit, so the findings above apply to committed implementation `edfafd64`, not merely an abandoned staged draft.
