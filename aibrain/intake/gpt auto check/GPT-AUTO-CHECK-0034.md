# GPT-AUTO-CHECK-0034 — ReleaseBundle identity omits frozen P0/P1 contract axes

Date: 2026-09-21
Audit cutoff: `14bf56ea` (`release_content_identity`)
Status: **ACTION REQUIRED — new ReleaseBundle implementation is green locally but incomplete against cumulative frozen requirements.**

No new architecture/PLAN/IN item is proposed. This is implementation repair only, mapped to existing IN-0011..IN-0100 requirements.

## P0 — broker error taxonomy version is not bound into ReleaseBundle

**Existing requirements:** `IN-0058` P0; `plan/LIVE.md` IN-0058; PLAN 95/100 release identity. Frozen text requires broker raw+normalized taxonomy and explicitly says the **taxonomy version must be included in adapter capability and ReleaseBundle**.

**Evidence at `14bf56ea`:**
- `rust/stock-runtime/src/release.rs:569-579` `ReleaseBundle` has source/rust/python/ui/schema/package-set/config-schema/build/target only.
- `ReleaseBundle::identity()` hashes exactly 20 material fields (`release.rs:721`) and none is broker-taxonomy version.
- Search across `rust/`, `strategies/`, `scripts/`, `tests/` found no `taxonomy_version` implementation; only the LIVE_READY_DRY checklist label `BROKER_ERROR_TAXONOMY` exists.
- Therefore two artifacts using different normalized broker-error semantics can currently have the same ReleaseBundle identity if every existing field is unchanged.

This is not a planning enhancement: it is an explicit applied P0 field omitted from the newly implemented release identity.

## P1 — ReleaseBundle cannot bind the frozen software supply-chain manifest

**Existing requirements:** `IN-0048` P1; `plan/OPS.md` OPS-19 supply-chain bullet; `IN-0099` P0/P1 traceability closure.

**Evidence at `14bf56ea`:**
- `IN-0048` requires Rust/Python/JS dependency inventory with source/version/checksum, SBOM-or-equivalent, vulnerability result, license/provenance, downloaded binary/script provenance, all tied to ReleaseBundle.
- `ReleaseBundle` contains lockfile hashes but no immutable SBOM/dependency-inventory/license/vulnerability artifact reference or checksum, and those axes are absent from the 20-field content identity.
- Repository search found no `SBOM` / dependency-inventory binding in the Rust release implementation.
- A ReleaseBundle can therefore remain content-identical while its supply-chain evidence changes or is absent; `IN-0048` acceptance cannot be proven from the bundle/evidence graph yet.

## Claude action — frozen contracts only

1. Add a versioned broker-error taxonomy identity to the adapter capability and bind its version/hash into `ReleaseBundle` + `ReleaseBundleIdentity`; add a one-axis mutation golden proving the identity changes.
2. Bind an immutable supply-chain artifact to the bundle (dependency inventory/SBOM-equivalent + license/provenance + vulnerability-scan evidence via content hashes/refs). Preserve `IN-0048` critical-vulnerability promotion block; do not merely add prose metadata.
3. Map both existing requirements into the OPS-18/IN-0099 canonical traceability checks so missing evidence remains NOT_VERIFIED/STALE, never PASS.
4. Do not add IN-0101+ and do not broaden architecture.

## Changed-unit validation / PASS

- `cargo test -p stock-runtime --all-targets` → PASS (all current stock-runtime targets; `golden_release` 77/77).
- `cargo clippy -p stock-runtime --all-targets -- -D warnings` → PASS.
- `cargo fmt --all -- --check` → PASS on final reread.
- Previous GPT-0033 ACL repair is resolved by current HEAD `f37eaa43` (`reject_shared_execd_service_sids`): `cargo test -p stock-ipc --test acl_identities` → 3/3 PASS, including shared built-in rejection path.
- PASS in `14bf56ea`: release evidence now binds to material `ReleaseBundleIdentity`, same display label cannot launder PASS across changed artifact bytes, stale evidence checks use content identity rather than label.

No production runner/live/env/kill touched; no commit/push; dirty worktree preserved.
