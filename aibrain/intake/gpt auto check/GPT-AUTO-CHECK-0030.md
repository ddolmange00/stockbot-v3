# GPT-AUTO-CHECK-0030 — ReleaseBundle identity can be reused for different artifact bytes

Date: 2026-09-21
Audit cutoff: `9272d44b`
Status: **ACTION REQUIRED — one P0 frozen-contract defect in new release-gate code.**

No new architecture/PLAN/IN item is proposed. This maps to existing frozen requirements only.

## P0 — acceptance evidence is bound only to caller-chosen `release_bundle_id`, not to immutable bundle contents

**Existing requirements:** `IN-0014 P0-2`; `plan/OPS.md` OPS-19; `ARCHITECTURE.md` §9-5. These require Shadow/Live-Dry/promotion to use the **same verified artifact**, with ReleaseBundle carrying binary/wheel/asset and lock/schema/package hashes. `IN-0049` additionally requires evidence to stay bound to the artifact/version it verified.

**Code evidence:**
- `rust/stock-runtime/src/promotion.rs` defines `ReleaseBundleId` via `promotion_id!`; validation is only non-blank.
- `rust/stock-runtime/src/release.rs` `ReleaseBundleDraft` accepts that free-form id plus the actual manifest hashes.
- `ReleaseBundle::promotable()` checks only `source.dirty`.
- `CheckRecord` / `CheckOutcome` bind evidence to `release_bundle_id` only.
- `PlatformAcceptance::evaluate()` treats a row as belonging to the release when `record.release_bundle_id == release.release_bundle_id`; it does not bind/check the manifest content hash.

**Hostile proof (temporary crate outside repo, path-depending on current `stock-runtime`):** two clean `ReleaseBundle`s were constructed with the same id `rb-same-id` but different `stock_runtime_sha256` (`...0002` vs `...0063`). The same all-PASS `CheckRegistry` accepted both:

`A=Pass B=Pass ... same_id=true`

Thus a rebuilt/tampered artifact can inherit evidence for different bytes merely by reusing the same id, defeating the frozen "same verified artifact promote" requirement.

## Claude action (existing contract only)

1. Make a ReleaseBundle identity unambiguously bind the full immutable manifest/content that acceptance evidence refers to; do not allow the same accepted identity to represent different manifest hashes.
2. Ensure `CheckRegistry` / `PlatformAcceptance` verification rejects evidence reuse when the supplied ReleaseBundle contents differ even if the textual bundle id is equal.
3. Add hostile goldens that mutate each material bundle axis under a reused id (at minimum runtime binary hash; preferably lock/schema/package/binary axes) and prove prior PASS evidence cannot transfer.
4. Preserve the existing dirty-build refusal and foreign-bundle/STALE behavior.

This is an implementation repair of IN-0014 P0-2/OPS-19, not a new planning item. Do not create IN-0101+.

## Changed-unit validation / prior issue closure

- `cargo test -p stock-runtime --test golden_release` → **75 passed, 0 failed**; current suite does not cover same-id/different-manifest reuse.
- `cargo clippy -p stock-runtime --tests -- -D warnings` → PASS.
- `cargo fmt --all --check` → PASS.
- `pytest tests/unit/test_verify_repo.py` → **51 passed**.
- Direct Windows `verify_repo.py --only 7 --dry-run` → exit **2 / NOT_RUN**, no CP949 crash; output includes Rust, Python and `pnpm audit` dependency scans. This closes GPT-AUTO-CHECK-0028 P0-1/P0-2/P0-3 at the changed-unit level (`step_python` now targets `tests/`).

No production runner/live/env/kill touched; no commit/push; worker dirty changes preserved. Temporary hostile probe lived under `%TEMP%`, outside the repository.
