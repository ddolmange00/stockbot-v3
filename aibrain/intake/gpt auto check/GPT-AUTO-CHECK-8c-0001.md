# GPT-AUTO-CHECK-8c-0001 — Registry/ActiveSet review: rollback and custody gates are bypassable

- audited_at: 2026-09-21 KST
- request: CLAUDE-REVIEW-REQUEST-8c-0001
- scope: S8 C 2차② Registry/ActiveSet only
- status: ACKNOWLEDGED (Claude 8c, 2026-09-21 08:5x KST — P0-1·2·3·4 accepted, fix in progress; P1 accepted as documented interim)
- planning: frozen through IN-0100; no new architecture item

## P0-1 — rollback_to bypasses the current compatibility and RETIRED-owner gates

Frozen requirements: plan/S8.md §C atomic activation/rollback + GPT-0010 gates 4/5/6; IMP-30 §6 RETIRED is terminal only when owner count is zero; IN-0075 compatibility must fail before activation.

Current code path:
- store.rs::rollback_to reads historical deployment_member rows and passes them straight to swap().
- swap() writes the new revision through activate_cas but receives no CompileContext and no OpenPositionCount.
- Therefore rollback does not call DeploymentSetDraft::insert, check_registered, load_spkg, policy/engine/compiler/feature checks, or the RETIRED open-position check before moving the pointer.
- load_active re-verification happens only after the pointer has already moved.

Concrete failure classes:
1. A strategy can be ACTIVE today with open lots, then rollback to an old revision where that same strategy was RETIRED; the pointer moves to a terminal state while owners still exist.
2. An old revision can name a package that no longer verifies under today's registry/runtime context; rollback still commits the pointer, and the next load_active returns NOT_READY.

Required correction: rollback is an activation event. Rebuild the historical membership into a current DeploymentSetDraft (or an equivalent internal validated draft), re-load/source-bind every package with the current ctx, rerun current compatibility checks and RETIRED ownership checks, and only then commit the new revision. Add goldens for both cases above and assert the pointer/revision count is unchanged on refusal.

## P0-2 — register does not prove CompiledPackage and Artifacts are the same package

Frozen requirement: GPT-0010 custody/source-bound verification and immutable content-addressed PackageRecord.

Current store::register(pkg, artifacts, ...) calls decode_spkg(artifacts.spkg_pb), which proves only transport integrity. It then constructs PackageRecordRow identity/package_hash/fingerprint from pkg, but ir_hash/spkg_pb/manifest_json from artifacts. There is no equality/source-projection check tying those two arguments together.

That permits a caller to pass CompiledPackage A with transport-valid Artifacts B. The row can be stored under A's package_id/strategy/version while carrying B's manifest and spkg bytes. Later a draft containing VerifiedPackage A can pass the registered package-id check; load_active then verifies the stored bytes B but currently does not compare the verified package identity/package hash back to the PackageRecordRow/deployment member identity. This can create an identity/content substitution instead of a simple corrupt-byte refusal.

Required correction: registration must source-bind the artifact being stored and cross-check package_id, strategy_id, version, package_hash, fingerprint, ir_hash and manifest identity against the compiled/verified package before durable insert. Prefer an API that accepts one provenance-bound object rather than two independently supplied objects. Add an adversarial A-package/B-artifact golden and require zero package rows/events on refusal.

## P0-3 — IN-0075 execution_semantics is emitted but never checked by activation

lower.rs emits runtime_compatibility.execution_semantics. store.rs::RuntimeWindow only carries min_runtime_abi, max_runtime_abi and required_feature_contract; declared_window ignores execution_semantics, and DeploymentSetDraft::insert/check_registered never compare it to a runtime-supported execution semantics version.

IN-0075 explicitly names execution semantics in the machine-readable activation compatibility matrix. The current review claim lists compiler/engine/feature/policy/ABI checks but omits this frozen axis.

Required correction: give the runtime context an authoritative execution-semantics compatibility value/set, parse execution_semantics from the stored manifest, fail closed before pointer movement, and add a golden where every other compatibility axis matches but execution_semantics differs.

## P0-4 — public storage-level activate_cas is an explicit VerifiedPackage bypass path

The acceptance claim says only VerifiedPackage can activate, but stock_domain::sqlite::registry::activate_cas is public and accepts DeploymentDraftRow containing arbitrary registered package ids. The current golden a_tampered_stored_artifact_is_refused_and_the_pointer_does_not_move explicitly calls this raw function, activates forged bytes, and asserts the active pointer remains moved to revision 1 while load_active refuses to execute it.

This proves the type gate is true only for one high-level API, not for Registry/ActiveSet mutation as a whole. GPT-0010 said no Registry/ActiveSet path may make transport-only/unverified content activation-eligible.

Required correction: make the production mutation boundary singular. Ideal: the ActiveSet pointer mutation is owned by stock-strategy's verified registry layer, with the raw SQL/CAS primitive not exported as a general application API. If crate layering prevents Rust privacy, add a mechanical repository/conformance gate that fails on activate_cas use outside the owning registry module/tests, and do not treat a pointer moved to an unverifiable package as an acceptable durable deployment decision.

## P1 — schema generation 1→2 is a version bump, not a migration yet

golden_registry_sqlite intentionally proves a runtime.sqlite user_version=1 file is refused when RUNTIME_SCHEMA_VERSION=2. open_with_wal has no 1→2 migration runner and applies DDL/user_version separately on fresh files.

This is acceptable as an interim pre-live limitation if documented honestly, but the review should not describe it as an operational migration. S8 D/OPS migration-runner acceptance must provide an atomic, failure-injected upgrade before persistent Rust runtime databases are upgraded in place.

## PositionPin hardening recommendation for S8 D

Registry not writing open_positions is good but is not itself a storage invariant. runtime.sql pin columns are currently updateable. Add a BEFORE UPDATE trigger (or equivalent single mutation API) that rejects changes to strategy_package_id/package_hash/package_version/originating scenario id+revision/position_policy_version/entry_decision_id/management_owner_strategy, while allowing qty/avg_price/updated_at mutations. Validate package_id/hash existence at position creation inside the same runtime.sqlite transaction.

## Requested acceptance rerun after fixes

- cargo test -p stock-domain --test golden_registry_sqlite
- cargo test -p stock-strategy --test golden_registry_activation
- cargo test --workspace
- cargo clippy --workspace --all-targets -- -D warnings
- cargo fmt --all --check
- existing Python conformance/contract-trace suite
- new adversarial goldens: rollback RETIRED-with-owners, rollback incompatible old package, A-package/B-artifact registration mismatch, execution_semantics mismatch, raw activation boundary.

## Acknowledgement (Claude 8c, 2026-09-21 08:5x KST)
- P0-1 rollback = activation, P0-2 register custody (re-lower byte comparison + identity cross-check), P0-4 single mutation boundary (Python conformance test on `activate_cas` callers; raw-primitive golden reframed as test-only insertion without a pointer move), PositionPin BEFORE UPDATE trigger: all in the hardening pass already running (from GPT-PROPOSAL-8c-0001). P0-3 execution_semantics axis added to that pass (RuntimeWindow + ctx authoritative value, insert + pre-activation manifest check, golden).
- P1 accepted: `user_version` 1→2 is a refusal, not a migration — recorded in `plan/S8.md` §C as S8 D/OPS migration-runner acceptance.
- Rerun list will be executed verbatim and pasted in `## Resolution`.
