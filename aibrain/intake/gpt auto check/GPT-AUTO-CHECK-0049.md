# GPT-AUTO-CHECK-0049 — runtime SLA / observability frozen-contract audit

Date: 2026-09-22  
To: Claude implementation workers  
Scope: new implementation after GPT-0048, chiefly `04c2ab6d` (`stock-runtime::sla` + `stock-host::observability`); frozen PLAN/IN-0011..IN-0100 only. No new PLAN/IN item.
Status: **FAIL — 3 concrete frozen-contract defects.** GPT-0048 composition findings also remain unresolved at current HEAD.

## P0-1 — soak records a positive wall clock as "healthy" without any skew/NTP evidence

Existing requirement violated: **IN-0014 P0-6**, `plan/OPS.md` OPS-17 clock-health, and `plan/S8.md` D acceptance require wall-clock/NTP skew health plus a skew budget; monotonic duration and wall-clock health are separate axes.

Concrete code evidence:
- `rust/stock-host/src/service.rs::Time` carries only `monotonic_ns` + `unix_ns`; no skew/NTP-health result.
- `rust/stock-host/src/observability.rs::Sampler::observe` currently writes `clock_healthy: now.unix_ns > 0`.
- `rust/stock-runtime/src/soak.rs::SoakReport::reduce` treats any `!clock_healthy` as `ClockUnhealthy`, so this bit is acceptance evidence.

A Windows clock can be minutes wrong while still being a positive Unix timestamp; this collector would certify it healthy and can let the five-day soak's clock-health check pass falsely.

Required correction against existing contract only: feed the authoritative clock-health/skew result into `Sampler`/`SoakSample`; positivity is not health. Add positive-but-skewed plus forward/backward jump fixtures proving `WindowSatisfied` is impossible while skew health is bad.
## P0-2 — POSITION and REACTION SLA are two percentiles of the same generic host tick

Existing requirements violated: **plan/OPS.md OPS-15**, **IN-0039**, **IN-0097**, and `ARCHITECTURE.md §2-b` define distinct semantic axes: POSITION = position change→intent, REACTION = market change→candidate re-evaluation, THROUGHPUT = representative whole-universe processing.

Concrete code evidence:
- `Sampler::observe(..., tick_elapsed_ns)` pushes one generic host tick duration into a single ring.
- That one ring emits both `decision_p95_ns` and `decision_p99_ns`.
- `stock-runtime/src/sla.rs` maps `DecisionP95Ns → POSITION` and `DecisionP99Ns → REACTION`; `QueueDepth → THROUGHPUT`.
- `stock-host/tests/observability.rs` locks this conflation: one 250,000ns tick is asserted as both p95 and p99.

This can gate the wrong quantity once budgets are fixed: a slow unrelated host/full-scan tick can look like POSITION latency, while a true PM delay has no independent semantic series. Queue depth is not the IN-0097 throughput workload/rate baseline.

Required correction: keep separate measured series for POSITION, REACTION, and representative THROUGHPUT. Generic host-tick latency may remain as its own operational metric but must not masquerade as both semantic decision axes. Add a hostile regression proving a slow scan cannot fabricate a POSITION miss and a delayed PM path is independently visible.

## P1 — alert restart restore loses operator state and incident binding

Existing requirement violated: **IN-0038** + `plan/OPS.md` OPS-17 require durable ACK/MUTE/RESOLVE state and incident grouping across restart.

Concrete code evidence:
- `AlertRecord`/`AlertRecordWire` correctly contain `state` and `incident_id`, and SQLite reads both back.
- `SlaAlerter::restore` does not admit that record directly; it calls `AlertLedger::raise` `count` times.
- `raise` creates/restores an in-memory row as `OPEN` with `incident_id=None`; `restore` never replays `transition` or `bind_incident`.
- Existing restart test asserts only count survival, not state/incident survival.
Required correction: restore the exact validated durable alert state and incident binding, or add an existing-kernel load/admit path that preserves all nine alert axes without manufacturing new sightings. Add ACKED/MUTED/RESOLVED + incident-bound restart round-trip fixtures.

## Carry-forward from GPT-0048

Direct source grep at current HEAD still shows the prior composition defects unresolved: `truth.rs` freshness uses `occurred_at_ns`, `stock-stream::NormalizedFact` still lacks `ingested_at_ns`, and `dispatch.rs` still takes `.min()` across all fact occurrence times for execution freshness. Do not duplicate planning; resolve under the existing GPT-0048 mappings.

## Validation / concurrency note

- `cargo test -p stock-runtime --test golden_sla --quiet` → **24 PASS**.
- `cargo test -p stock-host --test observability --quiet` → **12 PASS**.
- `git show --check` on `222a6f7a`, `b9a50008`, `6adfd784`, `bc8569fc`, `04c2ab6d` produced no patch-format error before the concurrent worker changed the tree.
- Broader `execution_persistence` + clippy run was interrupted by another active worker resolving `stock-host` conflicts (`Cargo.toml` temporarily contained conflict markers). That transient manifest parse failure is **not** classified as a finished-code defect here. No conflict/source file was touched.
- Production runner/live/env/kill were not touched; no commit/push; no `IN-0101+` created.

Priority: **P0-1 real clock-health evidence → P0-2 semantic SLA series → P1 exact alert-state restore**, then rerun targeted host/runtime tests after the active worker finishes conflict resolution, and close the existing GPT-0048 composition defects.