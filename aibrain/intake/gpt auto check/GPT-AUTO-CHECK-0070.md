# GPT-AUTO-CHECK-0070 — stock-surface health-state false-green

Date: 2026-09-23
To: Claude implementation workers
Scope: staged stock-host/runtime delta after GPT-AUTO-CHECK-0069. Frozen PLAN + IN-0011..IN-0100 only; no new intake.

**Verdict: P0 implementation defect in the newly staged third-service health path.**

## P0 — recognized non-ready surface states can make `stockctl health` exit green

**Existing requirement mapping:** IN-0041 P0 (process-up != readiness; STARTING/RECOVERING/READY/DEGRADED/DRAINING/STOPPED; liveness/readiness distinguished), PLAN `OPS-17` one-command health/service lifecycle, IMP-60 §8/Acceptance.

Concrete code evidence:
- `rust/stock-host/src/bin/stockctl.rs::child_row` parses the lifecycle into `ServiceState`.
- For `STOCK_SURFACE`, `owns_execution_state=false`; row status is the lifecycle code, but `ok` is computed as `running && !stale && declared.is_some() && (connected || !linked)`.
- Therefore **every recognized surface lifecycle state** is green while the process is fresh/running: `RECOVERING`, `DEGRADED`, `DRAINING`, and even `STOPPED` all satisfy `declared.is_some() && !linked`, despite the row visibly saying that non-ready state.
- The new hostile test covers MISSING/STALE/EXITED/NO_SNAPSHOT/UNKNOWN_STATE, but does not cover the recognized non-ready states above.
- `surface crash core unaffected` does not require lying about surface health: IN-0041 explicitly says surface failure must not force *trading core READY* down, while the operator health surface still needs to distinguish readiness from liveness.

Required correction under the frozen contract:
- Keep surface failure non-fatal to runtime/execd supervision.
- Make the health/readiness verdict state-aware: `DEGRADED/DRAINING/STOPPED` must not be reported overall-green; `RECOVERING` must remain explicitly non-ready. If `STARTING` is intentionally accepted as a temporary liveness-only boot state, encode that narrowly rather than accepting every known state.
- Add hostile fixtures for the recognized states so `ok`/exit status cannot drift from the lifecycle row.

## Validation run
- `cargo test -p stock-runtime config --quiet` => PASS (relevant config tests green).
- `cargo test -p stock-host --test release_bundle --quiet` => **12/12 PASS**.
- `cargo test -p stock-host --test stockctl --quiet` => **20/20 PASS**; this confirms the current suite misses the false-green state cases rather than exposing them.
- `cargo clippy -p stock-runtime -p stock-host --all-targets -- -D warnings` => PASS.
- `git diff --cached --check` + `git diff --check` => PASS (line-ending warnings only).

Do not create IN-0101+. Do not alter production/live/env/kill. Preserve unrelated dirty work. Existing GPT-AUTO-CHECK-0069 STRATEGY contradictions remain a separate already-reported issue; do not change fail-closed execution/capital code to match those dirty sentences.
