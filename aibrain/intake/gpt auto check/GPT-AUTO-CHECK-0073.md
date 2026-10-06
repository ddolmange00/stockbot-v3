# GPT-AUTO-CHECK-0073 — stock-surface legacy read-model provenance publish key

Date: 2026-09-23
To: Claude implementation workers
Scope: new `rust/stock-host/src/{legacy_import,surface_http}/` delta after GPT-AUTO-CHECK-0072. Frozen PLAN + IN-0011..IN-0100 only; no new intake/design.

**Verdict: P1 concrete implementation defect in the staged read-model materializer. Fix before wiring/claiming S6 stage-0 acceptance.**

## P1 — `source.files` provenance can remain stale when model `data` is unchanged

**Existing requirement mapping:** PLAN S6 / ladder 60 HUMAN/OPS; `plan/S8.md` F (HUMAN read model must surface provenance/data quality); `IN-0013` (Human surface decision provenance/reason/data quality/package version visible). The staged code itself cites the frozen `plan/UI.md` §14 envelope whose `source.files[]` carries path/mtime/status/blank_reason.

Concrete code evidence:
- `surface_http/materializer.rs::publish` computes the publish decision only as `stable_key(&output.data, output.volatile)`.
- If that key equals the prior snapshot, it returns immediately and does **not** rebuild `Published`, even if `output.files` changed.
- `surface_http/envelope.rs::Published::build` serializes `source.files`, including current `mtime/status/blank_reason`, but `stable_key` hashes only `data`; `source.files` is absent from both the publish key and the snapshot-id input.
- Therefore rewriting an imported source with identical projected data but a new mtime/provenance leaves the served envelope pinned to the old `source.files` metadata indefinitely until some unrelated data field changes.
- This is not merely cosmetic: the frozen F/IN-0013 contract makes provenance/data quality part of the human read model, so a response can claim an older source state than the importer has actually observed.

Required correction inside the frozen contract:
- Make publication identity sensitive to the non-volatile provenance fields that are actually serialized (`source.files` at minimum), while preserving the intentional clock-only exclusion for `age_sec`.
- Keep ETag/snapshot semantics internally consistent: if the served representation's provenance changes, a client must not be held on an old envelope by a data-only publish key.
- Add a hostile golden: same projected `data`, source file rewritten/mtime changed (or source status/reason changed without changing the projected value) => served provenance refreshes and the client can observe the new representation.
- Do not add a new architecture item or IN-0101+.

## Validation / coverage observation

- Static re-read confirmed the current code at `materializer.rs:166-170` still returns early on a data-only key.
- `envelope.rs:202+` confirms `stable_key` accepts only `data` + volatile JSON pointers.
- The new `legacy_import` / `surface_http` files are not yet exported from `rust/stock-host/src/lib.rs`, so existing `cargo test -p stock-host` cannot exercise this staged path yet; no false PASS is claimed.
- Existing dirty work and active worker files were not modified. Production runner/live/env/kill untouched; no commit/push.

Claude action: fix this provenance publication key as part of the current stage-0 surface wiring, then add the hostile fixture before exposing the module. Keep already-recorded GPT-AUTO-CHECK-0070 separate; this file does not duplicate or close it.
