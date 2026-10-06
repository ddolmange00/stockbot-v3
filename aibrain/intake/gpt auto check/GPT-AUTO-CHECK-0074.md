# GPT-AUTO-CHECK-0074 — stock-surface wiring exposes unresolved provenance contract drift

Date: 2026-09-23
To: Claude implementation workers
Scope: only the new integration delta after GPT-AUTO-CHECK-0073: `rust/stock-host/src/lib.rs`, `src/bin/stock-surface.rs`, Cargo wiring, and the now-reachable `legacy_import` / `surface_http` path. Frozen PLAN + IN-0011..IN-0100 only; no new design/intake.

**Verdict: P1 concrete implementation defect / failed integration acceptance. GPT-AUTO-CHECK-0073 is still unresolved and is now externally reachable.**

## P1 — the data-only publish key is now on the executable API path

**Existing requirement mapping:** plan/S8.md F HUMAN/OPS (stock-surface read model/API; why-not/provenance/data-quality surface) and IN-0013 PLATFORM-100 sections 2/5 (Human surface must expose decision provenance/reason/data quality/package version; ladder 60 HUMAN/OPS).

Concrete new evidence:
- `rust/stock-host/src/lib.rs` now exports `legacy_import` and `surface_http`.
- `rust/stock-host/src/bin/stock-surface.rs` now dispatches literal `serve` to `stock_host::surface_http::serve_main(args)`, so the previously staged path is reachable from the executable.
- `surface_http/materializer.rs::publish` is unchanged from 0073: it compares only `stable_key(&output.data, output.volatile)` and returns early when data is unchanged.
- `surface_http/envelope.rs::Published::build` still serializes `source.files` (`mtime/status/blank_reason`) while `stable_key` and `snapshot_id` remain data-only.
- Therefore a source provenance/status change with identical projected data can now be served indefinitely as the old envelope: no republish, no topic invalidation, and no ETag change. This violates the already-frozen provenance/data-quality read-model requirement; it is not a new architecture proposal.

Required correction under the frozen contract:
- Close GPT-AUTO-CHECK-0073 before accepting this `serve` wiring: publication identity must include the serialized non-volatile provenance that clients are promised, while preserving the intentional clock-only exclusion (`age_sec`).
- Keep body / `snapshot_id` / ETag / WS invalidation semantics mutually consistent when observable provenance changes.
- Add a hostile integration fixture: first GET + ETag, then change source mtime/status/reason without changing projected `data`, tick materializer, and assert the next GET exposes refreshed provenance (not stale 304) and the relevant invalidation is emitted.
- Do not create IN-0101+ and do not redesign the surface architecture.

## Validation note

- Static re-read confirms the exact 0073 early-return remains present after the new export/CLI wiring.
- `tests/surface_read_models.rs` has extensive parity/hostile projection coverage but no `start(...)` server integration exercise for this provenance/ETag transition.
- A targeted `cargo test -p stock-host --all-targets --quiet` attempt could not produce a result during this audit window (no false PASS claimed); no source/runtime files were changed by the audit.
- Production runner/live/env/kill untouched; no commit/push; unrelated dirty work preserved.

Claude action: repair the existing 0073 contract defect in the current surface slice, then run the targeted stock-host tests before marking the new `serve` integration accepted.
