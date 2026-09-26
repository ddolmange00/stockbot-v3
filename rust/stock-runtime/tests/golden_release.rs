//! Release identity, rollback and platform-100 acceptance goldens
//! (`plan/impl/IMP-95-100-RELEASE.md` §1, §3, §6~§11, §14, `PLAN.md` S8 §95/§100).
//!
//! The rows worth pinning are the ones a reviewer cannot check by reading: that
//! a dirty build is refused rather than warned about, that a rollback cannot be
//! talked into restoring a freshly built artifact, that `NOT_RUN` and `STALE`
//! each fail the platform on their own, that a check belonging to another
//! bundle arrives as `NOT_RUN` **with its evidence left behind**, that each of
//! §9's eleven stages needs its own canonical evidence, that every §8 change
//! class stales exactly what it reaches and `DocOnly` stales nothing, and that
//! one real submit fails `LIVE_READY_DRY` whatever else it achieved.

use stock_runtime::error::ReleaseError;
use stock_runtime::promotion::ReleaseBundleId;
use stock_runtime::release::verification::{
    INTAKE_RANGE, IntakeDisposition, P1_POLICY_CHECKS, REQUIREMENT_GRAPH_JSON, RequirementGraph,
    RequirementSeverity, VERIFY_REPO_STEPS, registry_template,
};
use stock_runtime::release::{
    AcceptanceStatus, ArtifactEvidence, ArtifactName, ChangeKind, CheckId, CheckOutcome,
    CheckRecord, CheckRecordDraft, CheckRegistry, CheckStatus, DeploymentRevision, EvidenceRef,
    GateReport, ImpactAxis, ImpactGraph, ImplementationPath, LadderStage, LiveReadyDryFailure,
    LiveReadyDryItem, PLATFORM_ACCEPTANCE_SCHEMA_ID, Platform100Item, PlatformAcceptance,
    PlatformAcceptanceWire, ROLLBACK_STEPS, ReleaseBundle, ReleaseBundleDraft, RollbackAction,
    RollbackPlan, RollbackStep, ShadowCompleteItem,
};

#[path = "support/supply_chain.rs"]
mod supply_chain;
use supply_chain::Fixture;

// ── fixtures ─────────────────────────────────────────────────────────────────

// Opaque supplied identity; runtime must neither recompute nor replace it.
// The execution tests exercise the actual producer-to-ReleaseBundle round trip.
const TAXONOMY_IDENTITY: &str =
    "broker-error.v1:sha256:000000000000000000000000000000000000000000000000000000000000000e";

/// A distinct 64-lower-case-hex digest per tag.
fn hex(tag: u32) -> String {
    format!("{tag:064x}")
}

fn bundle(id: &str) -> ReleaseBundleId {
    ReleaseBundleId::new(id).expect("release bundle id")
}

fn release(id: &str) -> ReleaseBundle {
    let mut draft = bundle_draft(false);
    draft.release_bundle_id = id.to_string();
    draft.built_at_ns = 0;
    // Existing goldens use rb-1/rb-2 as shorthand for different releases.
    // Make that semantic real now that the display label is not evidence identity.
    // A commit id derived from the label: a well-formed Git object id (B-0030).
    draft.source.git_commit = {
        use sha2::Digest as _;
        hex::encode(sha2::Sha256::digest(format!("test-release-{id}")))[..40].to_string()
    };
    verified_release(draft)
}

fn verified_release(mut draft: ReleaseBundleDraft) -> ReleaseBundle {
    let mut fixture = Fixture::new();
    draft.rust.cargo_lock_sha256 = fixture.data["locks"]["cargo"].as_str().unwrap().into();
    draft.python.uv_lock_sha256 = fixture.data["locks"]["python"].as_str().unwrap().into();
    draft.ui.pnpm_lock_sha256 = fixture.data["locks"]["pnpm"].as_str().unwrap().into();
    // Retarget fixture provenance to this test release, then address the actual
    // canonical bytes. All referenced lock, inventory and scanner bytes remain
    // the producer's fixture objects and must pass the production Rust verifier.
    let mut artifact = fixture.artifact();
    let mut provenance = fixture.document(artifact["provenance"].as_str().unwrap());
    provenance["source"] = serde_json::json!({
        "git_commit": draft.source.git_commit,
        "git_tree": draft.source.git_tree,
        "dirty": draft.source.dirty,
    });
    artifact["provenance"] = fixture.put(provenance).into();
    fixture.set_artifact(artifact);
    draft.supply_chain = Some(fixture.binding.clone());
    let mut bundle = ReleaseBundle::try_from(draft).expect("release manifest");
    let identity = bundle.identity();
    fixture
        .verify(&mut bundle)
        .expect("verified supply-chain bytes");
    assert_eq!(bundle.identity(), identity);
    assert_eq!(bundle.promotable(), Ok(()));
    bundle
}

fn passes<I: Copy>(items: &[I]) -> Vec<(I, CheckStatus)> {
    items
        .iter()
        .copied()
        .map(|item| (item, CheckStatus::Pass))
        .collect()
}

fn check(id: &str) -> CheckId {
    CheckId::new(id).expect("check id")
}

fn path(value: &str) -> ImplementationPath {
    ImplementationPath::new(value).expect("implementation path")
}

fn evidence_ref(value: &str) -> EvidenceRef {
    EvidenceRef::new(value).expect("evidence ref")
}

/// §1's manifest, every digest distinct so a mix-up is visible.
fn bundle_draft(dirty: bool) -> ReleaseBundleDraft {
    ReleaseBundleDraft {
        release_bundle_id: "rb-20260920-001".to_string(),
        source: stock_runtime::release::SourceDraft {
            git_tree: "4e1f0a9b2c3d4e5f60718293a4b5c6d7e8f90123".to_string(),
            git_commit: "0123456789abcdef0123456789abcdef01234567".to_string(),
            dirty,
        },
        rust: stock_runtime::release::RustArtifactsDraft {
            toolchain: "1.97.1".to_string(),
            cargo_lock_sha256: hex(1),
            stock_runtime_sha256: hex(2),
            stock_execd_sha256: hex(3),
            stock_surface_sha256: hex(4),
        },
        python: stock_runtime::release::PythonArtifactsDraft {
            version: "3.12.7".to_string(),
            uv_lock_sha256: hex(5),
            stockcore_wheel_sha256: hex(6),
        },
        ui: stock_runtime::release::UiArtifactsDraft {
            pnpm_lock_sha256: hex(7),
            asset_manifest_sha256: hex(8),
        },
        schemas: stock_runtime::release::SchemaHashesDraft {
            semantic_abi_sha256: hex(9),
            strategy_package_schema_sha256: hex(10),
            proto_sha256: hex(11),
        },
        broker_error_taxonomy_identity: TAXONOMY_IDENTITY.to_string(),
        supply_chain: None,
        package_set_hash: hex(12),
        config_schema_hash: hex(13),
        built_at_ns: 1_758_000_000_000_000_000,
        target: "x86_64-pc-windows-msvc".to_string(),
    }
}

/// The dotted field path of an `InvalidField`, or a panic naming what came
/// instead.
fn invalid_field(err: ReleaseError) -> String {
    match err {
        ReleaseError::InvalidField { field, .. } => field,
        other => panic!("expected InvalidField, got {other:?}"),
    }
}

/// One §7 row. `PASS` rows cite evidence; everything else cites none.
fn record_draft(
    check_id: &str,
    stage: LadderStage,
    status: CheckStatus,
    bundle_id: &str,
) -> CheckRecordDraft {
    let evidence_refs = if status == CheckStatus::Pass {
        vec![format!("evidence://{check_id}")]
    } else {
        Vec::new()
    };
    CheckRecordDraft {
        check_id: check_id.to_string(),
        requirement_refs: vec!["IMP-95-100 §6".to_string()],
        ladder_stage: stage.code().to_string(),
        implementation_paths: vec!["rust/stock-runtime/src/release.rs".to_string()],
        test_ids: vec!["golden_release".to_string()],
        evidence_refs,
        release_bundle_id: bundle_id.to_string(),
        release_bundle_identity: release(bundle_id).identity().as_str().to_string(),
        status: status.code().to_string(),
        owner: "lead".to_string(),
        last_verified_at_ns: 1_000,
        required: true,
    }
}

fn record(check_id: &str, stage: LadderStage, status: CheckStatus, bundle_id: &str) -> CheckRecord {
    CheckRecord::try_from(record_draft(check_id, stage, status, bundle_id)).expect("check record")
}

/// The id §9's stage `n` gets in [`full_registry`].
fn stage_check_id(stage: LadderStage) -> String {
    format!("P100.{}.001", stage.number())
}

/// One required, passing, evidence-carrying check per §9 stage — the smallest
/// registry [`PlatformAcceptance::evaluate`] will accept a document from.
fn full_registry(bundle_id: &str) -> CheckRegistry {
    let mut registry = CheckRegistry::new(ImpactGraph::new());
    for stage in LadderStage::ALL {
        registry
            .append(record(
                &stage_check_id(stage),
                stage,
                CheckStatus::Pass,
                bundle_id,
            ))
            .expect("append");
    }
    registry
}

#[test]
fn same_label_cannot_transfer_pass_to_different_release_content() {
    let registry = full_registry("rb-same-id");
    let original = release("rb-same-id");
    assert_eq!(
        PlatformAcceptance::evaluate(&original, &registry)
            .expect("original acceptance")
            .status(),
        AcceptanceStatus::Pass
    );

    let mut changed: ReleaseBundleDraft =
        serde_json::from_value(serde_json::to_value(&original).unwrap()).unwrap();
    changed.rust.stock_runtime_sha256 = hex(99);
    let changed = verified_release(changed);

    assert_eq!(
        PlatformAcceptance::evaluate(&changed, &registry).unwrap_err(),
        ReleaseError::MissingGroupEvidence {
            stage: LadderStage::ALL[0].code()
        },
        "same textual bundle id must not transfer PASS evidence to different artifact bytes"
    );
}

#[test]
fn broker_taxonomy_version_or_policy_change_requires_fresh_release_evidence() {
    let original = release("rb-taxonomy");
    let registry = full_registry("rb-taxonomy");
    let pass = PlatformAcceptance::evaluate(&original, &registry).unwrap();
    assert_eq!(pass.status(), AcceptanceStatus::Pass);
    let manifest = serde_json::to_value(&original).unwrap();
    let base: ReleaseBundleDraft = serde_json::from_value(manifest).unwrap();
    let identical = verified_release(base.clone());
    assert_eq!(identical.identity(), original.identity());
    assert_eq!(
        PlatformAcceptance::evaluate(&identical, &registry).unwrap(),
        pass
    );

    // Only the taxonomy changes: every other manifest byte and label match.
    for identity in [
        base.broker_error_taxonomy_identity
            .replacen(".v1:", ".v2:", 1),
        format!("broker-error.v1:sha256:{}", hex(999)),
    ] {
        let mut changed = base.clone();
        changed.broker_error_taxonomy_identity = identity;
        let changed = verified_release(changed);
        assert_eq!(changed.release_bundle_id(), original.release_bundle_id());
        assert_ne!(changed.identity(), original.identity());
        assert_eq!(
            PlatformAcceptance::evaluate(&changed, &registry).unwrap_err(),
            ReleaseError::MissingGroupEvidence {
                stage: LadderStage::ALL[0].code()
            }
        );
        let stored: PlatformAcceptanceWire =
            serde_json::from_value(serde_json::to_value(&pass).unwrap()).unwrap();
        assert!(stored.verify(&changed, &registry).is_err());

        // Fresh verification under the changed identity is required and works.
        let mut fresh = CheckRegistry::new(ImpactGraph::new());
        for stage in LadderStage::ALL {
            let mut draft = record_draft(
                &stage_check_id(stage),
                stage,
                CheckStatus::Pass,
                "rb-taxonomy",
            );
            draft.release_bundle_identity = changed.identity().as_str().to_string();
            draft.evidence_refs = vec![format!("evidence://fresh/{}", stage.code())];
            fresh.append(CheckRecord::try_from(draft).unwrap()).unwrap();
        }
        assert_eq!(
            PlatformAcceptance::evaluate(&changed, &fresh)
                .unwrap()
                .status(),
            AcceptanceStatus::Pass
        );
        let stored: PlatformAcceptanceWire =
            serde_json::from_value(serde_json::to_value(&pass).unwrap()).unwrap();
        assert!(stored.verify(&changed, &fresh).is_err());
    }
}

#[test]
fn broker_taxonomy_identity_is_required_and_malformed_values_fail_closed() {
    let original = ReleaseBundle::try_from(bundle_draft(false)).unwrap();
    let mut missing = serde_json::to_value(&original).unwrap();
    missing
        .as_object_mut()
        .unwrap()
        .remove("broker_error_taxonomy_identity");
    assert!(serde_json::from_value::<ReleaseBundleDraft>(missing).is_err());
    for identity in [
        String::new(),
        " \t\n".to_string(),
        "broker-error.v1".to_string(),
        format!("broker-error.v0:sha256:{}", hex(1)),
        format!("broker-error.v01:sha256:{}", hex(1)),
        format!("broker-error.v+1:sha256:{}", hex(1)),
        format!("broker-error.v4294967296:sha256:{}", hex(1)),
        format!("broker-error.v1:sha256:{}", "A".repeat(64)),
        format!("broker-error.v1:sha256:{}", "z".repeat(64)),
        format!("broker-error.v1:sha256:{}", "a".repeat(63)),
        format!("broker-error.v1:sha256:{}", "a".repeat(65)),
        format!(" broker-error.v1:sha256:{}", hex(1)),
        format!("broker-error.v1:sha256:{} ", hex(1)),
    ] {
        let mut draft = bundle_draft(false);
        draft.broker_error_taxonomy_identity = identity.clone();
        assert_eq!(
            invalid_field(ReleaseBundle::try_from(draft).unwrap_err()),
            "release_bundle.broker_error_taxonomy_identity",
            "{identity:?}"
        );
    }
}

#[test]
fn release_identity_covers_every_material_manifest_axis_but_not_the_display_label() {
    let base = bundle_draft(false);
    let base_identity = ReleaseBundle::try_from(base.clone()).unwrap().identity();

    let mut relabelled = base.clone();
    relabelled.release_bundle_id = "purely-a-display-label".to_string();
    assert_eq!(
        ReleaseBundle::try_from(relabelled).unwrap().identity(),
        base_identity
    );

    let mut variants = Vec::new();
    macro_rules! changed {
        ($body:expr) => {{
            let mut draft = base.clone();
            $body(&mut draft);
            variants.push(draft);
        }};
    }
    changed!(|d: &mut ReleaseBundleDraft| d.source.git_tree = "f".repeat(40));
    changed!(|d: &mut ReleaseBundleDraft| d.source.git_commit = "e".repeat(40));
    changed!(|d: &mut ReleaseBundleDraft| d.source.dirty = !d.source.dirty);
    changed!(|d: &mut ReleaseBundleDraft| d.rust.toolchain.push_str("-other"));
    changed!(|d: &mut ReleaseBundleDraft| d.rust.cargo_lock_sha256 = hex(101));
    changed!(|d: &mut ReleaseBundleDraft| d.rust.stock_runtime_sha256 = hex(102));
    changed!(|d: &mut ReleaseBundleDraft| d.rust.stock_execd_sha256 = hex(103));
    changed!(|d: &mut ReleaseBundleDraft| d.rust.stock_surface_sha256 = hex(104));
    changed!(|d: &mut ReleaseBundleDraft| d.python.version.push_str("-other"));
    changed!(|d: &mut ReleaseBundleDraft| d.python.uv_lock_sha256 = hex(105));
    changed!(|d: &mut ReleaseBundleDraft| d.python.stockcore_wheel_sha256 = hex(106));
    changed!(|d: &mut ReleaseBundleDraft| d.ui.pnpm_lock_sha256 = hex(107));
    changed!(|d: &mut ReleaseBundleDraft| d.ui.asset_manifest_sha256 = hex(108));
    changed!(|d: &mut ReleaseBundleDraft| d.schemas.semantic_abi_sha256 = hex(109));
    changed!(|d: &mut ReleaseBundleDraft| d.schemas.strategy_package_schema_sha256 = hex(110));
    changed!(|d: &mut ReleaseBundleDraft| d.schemas.proto_sha256 = hex(111));
    changed!(
        |d: &mut ReleaseBundleDraft| d.broker_error_taxonomy_identity =
            format!("broker-error.v1:sha256:{}", hex(114))
    );
    changed!(|d: &mut ReleaseBundleDraft| d.package_set_hash = hex(112));
    changed!(|d: &mut ReleaseBundleDraft| d.config_schema_hash = hex(113));
    changed!(|d: &mut ReleaseBundleDraft| d.built_at_ns += 1);
    changed!(|d: &mut ReleaseBundleDraft| d.target.push_str("-other"));

    assert_eq!(variants.len(), 21);
    for (axis, variant) in variants.into_iter().enumerate() {
        let identity = ReleaseBundle::try_from(variant).unwrap().identity();
        assert_ne!(
            identity, base_identity,
            "material manifest axis {axis} was omitted"
        );
    }
    assert_eq!(
        ReleaseBundle::try_from(base.clone()).unwrap().identity(),
        ReleaseBundle::try_from(base).unwrap().identity(),
        "identical manifests must have deterministic identity"
    );
}

fn artifact_evidence(bundle_id: &str, expected: u32, observed: u32) -> ArtifactEvidence {
    ArtifactEvidence::new(
        ArtifactName::new("stock-runtime.exe").expect("artifact name"),
        bundle(bundle_id),
        hex(expected),
        hex(observed),
    )
    .expect("artifact evidence")
}

fn rollback_plan() -> RollbackPlan {
    RollbackPlan::new(DeploymentRevision::new(41), bundle("rb-20260919-007"))
}

/// The seven §3 actions in order, with a matching checksum at step three.
fn rollback_actions() -> Vec<RollbackAction> {
    vec![
        RollbackAction::NewRiskDrain,
        RollbackAction::CompatibilityReconcile,
        RollbackAction::ArtifactChecksum(artifact_evidence("rb-20260919-007", 77, 77)),
        RollbackAction::ActivePointerSwap,
        RollbackAction::ServiceRestartIfRequired,
        RollbackAction::BrokerReconcile,
        RollbackAction::Ready,
    ]
}

// ── §1 release bundle ────────────────────────────────────────────────────────

/// A clean manifest still needs IN-0048 evidence; every §1 axis survives.
#[test]
fn a_clean_manifest_without_supply_chain_is_not_verified() {
    let manifest = ReleaseBundle::try_from(bundle_draft(false)).expect("release bundle");
    assert_eq!(
        manifest.promotable(),
        Err(ReleaseError::SupplyChainNotVerified)
    );
    assert!(!manifest.is_dirty());
    assert_eq!(manifest.release_bundle_id().as_str(), "rb-20260920-001");
    assert_eq!(manifest.rust().toolchain(), "1.97.1");
    assert_eq!(manifest.rust().cargo_lock_sha256(), hex(1));
    assert_eq!(manifest.rust().stock_runtime_sha256(), hex(2));
    assert_eq!(manifest.rust().stock_execd_sha256(), hex(3));
    assert_eq!(manifest.rust().stock_surface_sha256(), hex(4));
    assert_eq!(manifest.python().version(), "3.12.7");
    assert_eq!(manifest.python().uv_lock_sha256(), hex(5));
    assert_eq!(manifest.python().stockcore_wheel_sha256(), hex(6));
    assert_eq!(manifest.ui().pnpm_lock_sha256(), hex(7));
    assert_eq!(manifest.ui().asset_manifest_sha256(), hex(8));
    assert_eq!(manifest.schemas().semantic_abi_sha256(), hex(9));
    assert_eq!(manifest.schemas().strategy_package_schema_sha256(), hex(10));
    assert_eq!(manifest.schemas().proto_sha256(), hex(11));
    assert_eq!(
        manifest.broker_error_taxonomy_identity().as_str(),
        TAXONOMY_IDENTITY
    );
    assert_eq!(manifest.package_set_hash(), hex(12));
    assert_eq!(manifest.config_schema_hash(), hex(13));
    assert_eq!(manifest.built_at_ns(), 1_758_000_000_000_000_000);
    assert_eq!(manifest.target(), "x86_64-pc-windows-msvc");
}

#[test]
fn acceptance_rejects_missing_and_unverified_supply_chain() {
    let original = release("rb-1");
    let registry = full_registry("rb-1");
    for missing in [false, true] {
        let mut draft: ReleaseBundleDraft =
            serde_json::from_value(serde_json::to_value(&original).unwrap()).unwrap();
        if missing {
            draft.supply_chain = None;
        }
        let bundle = ReleaseBundle::try_from(draft).unwrap();
        assert_eq!(
            PlatformAcceptance::evaluate(&bundle, &registry).unwrap_err(),
            ReleaseError::SupplyChainNotVerified
        );
    }
}

#[test]
fn changed_supply_chain_fixture_cannot_transfer_verification_or_acceptance() {
    let original = release("rb-1");
    let registry = full_registry("rb-1");
    let accepted = PlatformAcceptance::evaluate(&original, &registry).unwrap();
    assert_eq!(accepted.status(), AcceptanceStatus::Pass);

    let mut fixture = Fixture::new();
    let mut artifact = fixture.artifact();
    let mut provenance = fixture.document(artifact["provenance"].as_str().unwrap());
    provenance["source"] = serde_json::to_value(original.source()).unwrap();
    artifact["provenance"] = fixture.put(provenance).into();
    fixture.set_artifact(artifact.clone());
    assert_eq!(original.supply_chain(), Some(&fixture.binding));

    let mut draft: ReleaseBundleDraft =
        serde_json::from_value(serde_json::to_value(&original).unwrap()).unwrap();
    let mut restored = ReleaseBundle::try_from(draft.clone()).unwrap();
    assert_eq!(restored.identity(), original.identity());
    assert_eq!(
        restored.promotable(),
        Err(ReleaseError::SupplyChainNotVerified)
    );
    fixture.verify(&mut restored).unwrap();
    assert_eq!(
        PlatformAcceptance::evaluate(&restored, &registry).unwrap(),
        accepted
    );

    // Only captured scanner bytes change; the source, locks and summary match.
    let mut scan = fixture.document(artifact["scans"]["cargo"].as_str().unwrap());
    scan["stderr"] = fixture.put_bytes(b"new scan diagnostics\n".to_vec()).into();
    artifact["scans"]["cargo"] = fixture.put(scan).into();
    fixture.set_artifact(artifact);
    assert_eq!(
        original.supply_chain().unwrap().summary,
        fixture.binding.summary
    );

    let mut revoked = original.clone();
    assert_eq!(
        fixture.verify(&mut revoked),
        Err(ReleaseError::InvalidField {
            field: "release_bundle.supply_chain".into(),
            reason: "artifact/object hash mismatch".into(),
        })
    );
    assert_eq!(revoked.identity(), original.identity());
    assert_eq!(
        revoked.promotable(),
        Err(ReleaseError::SupplyChainNotVerified)
    );
    assert_eq!(original.promotable(), Ok(()));

    draft.supply_chain = Some(fixture.binding.clone());
    let mut changed = ReleaseBundle::try_from(draft).unwrap();
    let identity = changed.identity();
    assert_eq!(changed.release_bundle_id(), original.release_bundle_id());
    assert_ne!(identity, original.identity());
    assert_eq!(
        changed.promotable(),
        Err(ReleaseError::SupplyChainNotVerified)
    );
    fixture.verify(&mut changed).unwrap();
    assert_eq!(changed.identity(), identity);
    assert_eq!(changed.promotable(), Ok(()));
    let missing = ReleaseError::MissingGroupEvidence {
        stage: LadderStage::ALL[0].code(),
    };
    assert_eq!(
        PlatformAcceptance::evaluate(&changed, &registry).unwrap_err(),
        missing
    );
    let stored: PlatformAcceptanceWire =
        serde_json::from_value(serde_json::to_value(&accepted).unwrap()).unwrap();
    assert_eq!(stored.verify(&changed, &registry).unwrap_err(), missing);
}

/// §1: *dirty build는 promotion 불가*. The manifest still builds — it is a real
/// build — but it will not be promoted.
#[test]
fn a_dirty_build_is_refused_promotion() {
    let manifest = ReleaseBundle::try_from(bundle_draft(true)).expect("release bundle");
    assert!(manifest.is_dirty());
    assert!(manifest.source().is_dirty());
    assert_eq!(
        manifest.promotable(),
        Err(ReleaseError::DirtyBuild {
            release_bundle_id: "rb-20260920-001".to_string(),
        })
    );
}

/// A digest that is too short is not a digest.
#[test]
fn a_short_digest_is_refused() {
    let mut draft = bundle_draft(false);
    draft.rust.cargo_lock_sha256 = "abc123".to_string();
    let err = ReleaseBundle::try_from(draft).expect_err("short digest");
    assert_eq!(invalid_field(err), "release_bundle.rust.cargo_lock_sha256");
}

/// Upper-case hex is refused: one digest with two spellings is two digests.
#[test]
fn an_upper_case_digest_is_refused() {
    let mut draft = bundle_draft(false);
    draft.schemas.proto_sha256 = hex(11).to_uppercase();
    let err = ReleaseBundle::try_from(draft).expect_err("upper-case digest");
    assert_eq!(invalid_field(err), "release_bundle.schemas.proto_sha256");
}

/// Sixty-four characters that are not hex are still not a digest.
#[test]
fn a_non_hex_digest_is_refused() {
    let mut draft = bundle_draft(false);
    draft.package_set_hash = "z".repeat(64);
    let err = ReleaseBundle::try_from(draft).expect_err("non-hex digest");
    assert_eq!(invalid_field(err), "release_bundle.package_set_hash");
}

/// One way to blank a manifest digest, and the field path that must be
/// reported when it is blanked.
type DigestCase = (&'static str, fn(&mut ReleaseBundleDraft));

/// Every digest axis is checked, not just the first one.
#[test]
fn each_digest_axis_is_checked_on_its_own() {
    let cases: [DigestCase; 11] = [
        ("release_bundle.rust.cargo_lock_sha256", |d| {
            d.rust.cargo_lock_sha256.clear();
        }),
        ("release_bundle.rust.stock_runtime_sha256", |d| {
            d.rust.stock_runtime_sha256.clear();
        }),
        ("release_bundle.rust.stock_execd_sha256", |d| {
            d.rust.stock_execd_sha256.clear();
        }),
        ("release_bundle.rust.stock_surface_sha256", |d| {
            d.rust.stock_surface_sha256.clear();
        }),
        ("release_bundle.python.uv_lock_sha256", |d| {
            d.python.uv_lock_sha256.clear();
        }),
        ("release_bundle.python.stockcore_wheel_sha256", |d| {
            d.python.stockcore_wheel_sha256.clear();
        }),
        ("release_bundle.ui.pnpm_lock_sha256", |d| {
            d.ui.pnpm_lock_sha256.clear();
        }),
        ("release_bundle.ui.asset_manifest_sha256", |d| {
            d.ui.asset_manifest_sha256.clear();
        }),
        ("release_bundle.schemas.semantic_abi_sha256", |d| {
            d.schemas.semantic_abi_sha256.clear();
        }),
        (
            "release_bundle.schemas.strategy_package_schema_sha256",
            |d| {
                d.schemas.strategy_package_schema_sha256.clear();
            },
        ),
        ("release_bundle.config_schema_hash", |d| {
            d.config_schema_hash.clear();
        }),
    ];
    for (field, break_it) in cases {
        let mut draft = bundle_draft(false);
        break_it(&mut draft);
        let err = ReleaseBundle::try_from(draft).expect_err(field);
        assert_eq!(invalid_field(err), field);
    }
}

/// A build with no target triple identifies no bytes.
#[test]
fn a_blank_target_is_refused() {
    let mut draft = bundle_draft(false);
    draft.target = "   ".to_string();
    let err = ReleaseBundle::try_from(draft).expect_err("blank target");
    assert_eq!(invalid_field(err), "release_bundle.target");
}

/// A build cannot have happened before the epoch.
#[test]
fn a_negative_build_instant_is_refused() {
    let mut draft = bundle_draft(false);
    draft.built_at_ns = -1;
    let err = ReleaseBundle::try_from(draft).expect_err("negative instant");
    assert_eq!(invalid_field(err), "release_bundle.built_at_ns");
}

/// The git object ids are checked for presence, not for the sha256 shape: git
/// prints forty hex characters here, and the manifest must accept them.
#[test]
fn a_forty_character_git_id_is_accepted_and_a_blank_one_is_not() {
    let manifest = ReleaseBundle::try_from(bundle_draft(false)).expect("release bundle");
    assert_eq!(manifest.source().git_commit().len(), 40);
    let mut draft = bundle_draft(false);
    draft.source.git_commit = String::new();
    let err = ReleaseBundle::try_from(draft).expect_err("blank commit");
    assert_eq!(invalid_field(err), "release_bundle.source.git_commit");
}

/// GPT-AUTO-CHECK B-0030 P1-1: the source ids name Git objects, so text that
/// is not a 40- or 64-hex object id names no commit and is refused.
#[test]
fn source_ids_must_be_git_object_ids() {
    for (tree, commit, accepted) in [
        ("a".repeat(40), "b".repeat(40), true),
        ("a".repeat(64), "b".repeat(64), true),
        ("tree".to_string(), "b".repeat(40), false),
        ("a".repeat(40), "HEAD".to_string(), false),
        ("A".repeat(40), "b".repeat(40), false),
        ("a".repeat(39), "b".repeat(40), false),
        ("a".repeat(40), "g".repeat(40), false),
    ] {
        let mut draft = bundle_draft(false);
        draft.source.git_tree = tree.clone();
        draft.source.git_commit = commit.clone();
        assert_eq!(
            ReleaseBundle::try_from(draft).is_ok(),
            accepted,
            "{tree} / {commit}"
        );
    }
}

/// GPT-AUTO-CHECK B-0030 P1-2: freshness is per check. A linked change
/// reported late — stamped before an unrelated check's newer verification —
/// still stales the pass it reaches, instead of being refused as a whole and
/// leaving that pass standing. A pass verified after the change outlives it.
#[test]
fn a_late_linked_change_still_stales_what_it_reaches() {
    let mut registry = CheckRegistry::new(ImpactGraph::new());
    registry
        .append(record(
            "P100.OLD.001",
            LadderStage::Kernel,
            CheckStatus::Pass,
            "rb-1",
        ))
        .expect("verified at 1_000");
    let mut newer = record_draft("P100.NEW.001", LadderStage::Data, CheckStatus::Pass, "rb-1");
    newer.last_verified_at_ns = 5_000;
    registry
        .append(CheckRecord::try_from(newer).expect("record"))
        .expect("verified at 5_000");
    let staled = registry
        .stale_on(
            &ChangeKind::Code(path("rust/stock-runtime/src/release.rs")),
            2_000,
        )
        .expect("a late change is recorded, not refused");
    assert_eq!(staled, vec![check("P100.OLD.001")]);
    assert_eq!(status_of(&registry, "P100.OLD.001"), CheckStatus::Stale);
    assert_eq!(status_of(&registry, "P100.NEW.001"), CheckStatus::Pass);
    assert!(
        registry.stale_on(&ChangeKind::ReleaseBundle, -1).is_err(),
        "a negative instant is still refused"
    );
}

/// GPT-AUTO-CHECK B-0030 P2: a Windows producer's casing of a Git path reaches
/// the same checks — folding can only stale more, never less.
#[test]
fn path_casing_does_not_hide_a_linked_change() {
    let mut registry = freshness_registry();
    let stale = registry
        .stale_on(
            &ChangeKind::Code(path(r"Rust\Stock-Domain\SRC\lib.rs")),
            2_000,
        )
        .expect("invalidate");
    assert_eq!(stale, vec![check("P100.SCHEMA.001")]);
}

/// An unknown manifest key is refused rather than ignored: a field nobody reads
/// is a field whose meaning was never agreed.
#[test]
fn an_unknown_manifest_field_is_refused() {
    let json = r#"{
        "release_bundle_id": "rb-1",
        "source": {"git_tree": "a", "git_commit": "b", "dirty": false},
        "rust": {"toolchain": "1.97.1", "cargo_lock_sha256": "0", "stock_runtime_sha256": "0",
                 "stock_execd_sha256": "0", "stock_surface_sha256": "0"},
        "python": {"version": "3.12", "uv_lock_sha256": "0", "stockcore_wheel_sha256": "0"},
        "ui": {"pnpm_lock_sha256": "0", "asset_manifest_sha256": "0"},
        "schemas": {"semantic_abi_sha256": "0", "strategy_package_schema_sha256": "0",
                    "proto_sha256": "0"},
        "package_set_hash": "0",
        "config_schema_hash": "0",
        "built_at_ns": 0,
        "target": "x86_64-pc-windows-msvc",
        "signed_off_by": "me"
    }"#;
    let err = serde_json::from_str::<ReleaseBundleDraft>(json).expect_err("unknown field");
    assert!(err.to_string().contains("signed_off_by"), "{err}");
}

// ── §3 rollback ──────────────────────────────────────────────────────────────

/// §3's seven steps, in order, from the previous bundle's artifact.
#[test]
fn a_rollback_runs_the_seven_steps_in_order() {
    let mut plan = rollback_plan();
    assert_eq!(plan.next_step(), Some(RollbackStep::NewRiskDrain));
    assert_eq!(plan.remaining_steps().len(), 7);
    for (index, action) in rollback_actions().into_iter().enumerate() {
        let step = action.step();
        let progress = plan.complete(action).expect("step");
        assert_eq!(progress.completed, step);
        assert_eq!(progress.remaining, 6 - index);
        assert_eq!(progress.next, ROLLBACK_STEPS.get(index + 1).copied());
    }
    assert!(plan.is_ready());
    assert_eq!(plan.next_step(), None);
    assert_eq!(plan.completed_steps(), &ROLLBACK_STEPS);
    assert_eq!(plan.verified_artifacts().len(), 1);
    assert_eq!(plan.previous_revision(), DeploymentRevision::new(41));
    assert_eq!(
        plan.previous_release_bundle_id().as_str(),
        "rb-20260919-007"
    );
}

/// Swapping the active pointer before the checksum is a swap onto bytes nobody
/// verified.
#[test]
fn a_skipped_rollback_step_is_refused() {
    let mut plan = rollback_plan();
    plan.complete(RollbackAction::NewRiskDrain).expect("drain");
    let err = plan
        .complete(RollbackAction::ActivePointerSwap)
        .expect_err("skipped");
    assert_eq!(
        err,
        ReleaseError::RollbackOrder {
            expected: "COMPATIBILITY_RECONCILE",
            attempted: "ACTIVE_POINTER_SWAP",
        }
    );
}

/// Repeating a completed step is the same refusal as skipping one: there is no
/// redo.
#[test]
fn a_repeated_rollback_step_is_refused() {
    let mut plan = rollback_plan();
    plan.complete(RollbackAction::NewRiskDrain).expect("drain");
    let err = plan
        .complete(RollbackAction::NewRiskDrain)
        .expect_err("repeat");
    assert_eq!(
        err,
        ReleaseError::RollbackOrder {
            expected: "COMPATIBILITY_RECONCILE",
            attempted: "NEW_RISK_DRAIN",
        }
    );
}

/// After `READY` there is no next step, and `expected` says so.
#[test]
fn nothing_follows_ready() {
    let mut plan = rollback_plan();
    for action in rollback_actions() {
        plan.complete(action).expect("step");
    }
    let err = plan.complete(RollbackAction::Ready).expect_err("finished");
    assert_eq!(
        err,
        ReleaseError::RollbackOrder {
            expected: "NONE",
            attempted: "READY",
        }
    );
}

/// The artifact on disk is not the artifact that was deployed.
#[test]
fn a_checksum_mismatch_stops_the_rollback() {
    let mut plan = rollback_plan();
    plan.complete(RollbackAction::NewRiskDrain).expect("drain");
    plan.complete(RollbackAction::CompatibilityReconcile)
        .expect("reconcile");
    let err = plan
        .complete(RollbackAction::ArtifactChecksum(artifact_evidence(
            "rb-20260919-007",
            77,
            78,
        )))
        .expect_err("mismatch");
    assert_eq!(
        err,
        ReleaseError::ChecksumMismatch {
            artifact: "stock-runtime.exe".to_string(),
            expected: hex(77),
            observed: hex(78),
        }
    );
}

/// §3: *새 build를 만들어 "rollback"하지 않는다*. A freshly built artifact has a
/// new bundle id, and a new bundle id cannot be rolled back **to**.
#[test]
fn a_newly_built_artifact_cannot_be_rolled_back_to() {
    let mut plan = rollback_plan();
    plan.complete(RollbackAction::NewRiskDrain).expect("drain");
    plan.complete(RollbackAction::CompatibilityReconcile)
        .expect("reconcile");
    let err = plan
        .complete(RollbackAction::ArtifactChecksum(artifact_evidence(
            "rb-20260921-hotfix",
            77,
            77,
        )))
        .expect_err("foreign bundle");
    assert_eq!(
        err,
        ReleaseError::ForeignBundle {
            previous: "rb-20260919-007".to_string(),
            attempted: "rb-20260921-hotfix".to_string(),
        }
    );
}

/// A malformed digest never reaches the comparison.
#[test]
fn a_malformed_artifact_digest_is_refused() {
    let err = ArtifactEvidence::new(
        ArtifactName::new("stock-execd.exe").expect("artifact name"),
        bundle("rb-20260919-007"),
        "not-a-digest",
        hex(77),
    )
    .expect_err("malformed digest");
    assert_eq!(invalid_field(err), "artifact_evidence.expected_sha256");
}

/// Every refusal leaves the plan exactly where it was — including the artifact
/// it has already verified.
#[test]
fn a_refused_rollback_step_leaves_the_plan_unchanged() {
    let mut plan = rollback_plan();
    plan.complete(RollbackAction::NewRiskDrain).expect("drain");
    plan.complete(RollbackAction::CompatibilityReconcile)
        .expect("reconcile");
    let before = plan.clone();
    plan.complete(RollbackAction::Ready).expect_err("order");
    assert_eq!(plan, before);
    plan.complete(RollbackAction::ArtifactChecksum(artifact_evidence(
        "rb-20260919-007",
        1,
        2,
    )))
    .expect_err("mismatch");
    assert_eq!(plan, before);
    plan.complete(RollbackAction::ArtifactChecksum(artifact_evidence(
        "rb-other", 1, 1,
    )))
    .expect_err("foreign");
    assert_eq!(plan, before);
    assert!(plan.verified_artifacts().is_empty());
}

/// The step vocabulary round-trips, and an unknown code is refused.
#[test]
fn rollback_step_codes_round_trip() {
    for step in ROLLBACK_STEPS {
        assert_eq!(RollbackStep::from_code(step.code()), Ok(step));
        assert_eq!(step.to_string(), step.code());
    }
    assert_eq!(
        RollbackStep::from_code("ROLL_FORWARD"),
        Err(ReleaseError::UnknownCode("ROLL_FORWARD".to_string()))
    );
}

// ── §7 traceability registry ─────────────────────────────────────────────────

/// Every §7 field survives the boundary, and `required` rides with the row.
#[test]
fn a_check_record_keeps_all_ten_axes_and_required() {
    let row = record(
        "P100.CONTRACT.001",
        LadderStage::Contract,
        CheckStatus::Pass,
        "rb-1",
    );
    assert_eq!(row.check_id().as_str(), "P100.CONTRACT.001");
    assert_eq!(row.requirement_refs().len(), 1);
    assert_eq!(row.ladder_stage(), LadderStage::Contract);
    assert_eq!(
        row.implementation_paths(),
        &[path("rust/stock-runtime/src/release.rs")]
    );
    assert_eq!(row.test_ids().len(), 1);
    assert_eq!(
        row.evidence_refs(),
        &[evidence_ref("evidence://P100.CONTRACT.001")]
    );
    assert_eq!(row.release_bundle_id().as_str(), "rb-1");
    assert_eq!(row.status(), CheckStatus::Pass);
    assert_eq!(row.owner().as_str(), "lead");
    assert_eq!(row.last_verified_at_ns(), 1_000);
    assert!(row.is_required());
}

/// A `PASS` that cites nothing is the "대충 다 됨" declaration in a file.
#[test]
fn a_pass_without_evidence_is_refused() {
    let mut draft = record_draft("P100.X.001", LadderStage::Shadow, CheckStatus::Pass, "rb-1");
    draft.evidence_refs.clear();
    let err = CheckRecord::try_from(draft).expect_err("pass without evidence");
    assert_eq!(invalid_field(err), "check_record.evidence_refs");
}

/// A check that discharges no requirement traces to nothing.
#[test]
fn a_check_without_a_requirement_is_refused() {
    let mut draft = record_draft("P100.X.001", LadderStage::Data, CheckStatus::NotRun, "rb-1");
    draft.requirement_refs.clear();
    let err = CheckRecord::try_from(draft).expect_err("no requirement");
    assert_eq!(invalid_field(err), "check_record.requirement_refs");
}

/// Unknown stage and status codes are refused, never coerced to a default.
#[test]
fn unknown_stage_and_status_codes_are_refused() {
    let mut draft = record_draft("P100.X.001", LadderStage::Data, CheckStatus::NotRun, "rb-1");
    draft.ladder_stage = "55_ALMOST".to_string();
    assert_eq!(
        CheckRecord::try_from(draft).expect_err("stage"),
        ReleaseError::UnknownCode("55_ALMOST".to_string())
    );
    let mut draft = record_draft("P100.X.001", LadderStage::Data, CheckStatus::NotRun, "rb-1");
    draft.status = "MOSTLY_PASS".to_string();
    assert_eq!(
        CheckRecord::try_from(draft).expect_err("status"),
        ReleaseError::UnknownCode("MOSTLY_PASS".to_string())
    );
}

/// An unknown registry key is refused rather than dropped.
#[test]
fn an_unknown_check_record_field_is_refused() {
    let json = r#"{
        "check_id": "P100.CONTRACT.001",
        "requirement_refs": ["IMP-95-100 §6"],
        "ladder_stage": "10_CONTRACT",
        "implementation_paths": [],
        "test_ids": [],
        "evidence_refs": [],
        "release_bundle_id": "rb-1",
        "status": "NOT_RUN",
        "owner": "lead",
        "last_verified_at_ns": 0,
        "required": true,
        "waived": true
    }"#;
    let err = serde_json::from_str::<CheckRecordDraft>(json).expect_err("unknown field");
    assert!(err.to_string().contains("waived"), "{err}");
}

/// Two rows under one id would be one row whose history vanished.
#[test]
fn a_duplicate_check_id_is_refused() {
    let mut registry = CheckRegistry::new(ImpactGraph::new());
    registry
        .append(record(
            "P100.CONTRACT.001",
            LadderStage::Contract,
            CheckStatus::Pass,
            "rb-1",
        ))
        .expect("append");
    let err = registry
        .append(record(
            "P100.CONTRACT.001",
            LadderStage::Kernel,
            CheckStatus::Fail,
            "rb-1",
        ))
        .expect_err("duplicate");
    assert_eq!(
        err,
        ReleaseError::DuplicateCheck("P100.CONTRACT.001".to_string())
    );
    assert_eq!(registry.len(), 1);
    assert_eq!(
        registry
            .get(&check("P100.CONTRACT.001"))
            .map(CheckRecord::status),
        Some(CheckStatus::Pass)
    );
}

/// A result for a check nobody registered is a wiring fault, not a new row.
#[test]
fn a_result_for_an_unregistered_check_is_refused() {
    let mut registry = CheckRegistry::new(ImpactGraph::new());
    let err = registry
        .update(
            &check("P100.GHOST.001"),
            CheckOutcome {
                release_bundle_id: bundle("rb-1"),
                release_bundle_identity: release("rb-1").identity(),
                status: CheckStatus::Pass,
                evidence_refs: vec![evidence_ref("evidence://ghost")],
                verified_at_ns: 10,
            },
        )
        .expect_err("unknown check");
    assert_eq!(
        err,
        ReleaseError::UnknownCheck("P100.GHOST.001".to_string())
    );
    assert!(registry.is_empty());
}

/// A re-verification records the new bundle, status, evidence and instant.
#[test]
fn a_re_verification_rebinds_the_row_to_its_bundle() {
    let mut registry = CheckRegistry::new(ImpactGraph::new());
    registry
        .append(record(
            "P100.SOAK.005",
            LadderStage::FaultSoak,
            CheckStatus::NotRun,
            "rb-1",
        ))
        .expect("append");
    registry
        .update(
            &check("P100.SOAK.005"),
            CheckOutcome {
                release_bundle_id: bundle("rb-2"),
                release_bundle_identity: release("rb-2").identity(),
                status: CheckStatus::Pass,
                evidence_refs: vec![evidence_ref("evidence://soak-5day")],
                verified_at_ns: 5_000,
            },
        )
        .expect("update");
    let row = registry.get(&check("P100.SOAK.005")).expect("row");
    assert_eq!(row.release_bundle_id().as_str(), "rb-2");
    assert_eq!(row.status(), CheckStatus::Pass);
    assert_eq!(row.evidence_refs(), &[evidence_ref("evidence://soak-5day")]);
    assert_eq!(row.last_verified_at_ns(), 5_000);
}

/// A result stamped before the one on the row cannot say whether it predates
/// the change that would stale it.
#[test]
fn a_verification_that_moves_backwards_is_refused() {
    let mut registry = CheckRegistry::new(ImpactGraph::new());
    registry
        .append(record(
            "P100.CONTRACT.001",
            LadderStage::Contract,
            CheckStatus::Pass,
            "rb-1",
        ))
        .expect("append");
    let err = registry
        .update(
            &check("P100.CONTRACT.001"),
            CheckOutcome {
                release_bundle_id: bundle("rb-1"),
                release_bundle_identity: release("rb-1").identity(),
                status: CheckStatus::Pass,
                evidence_refs: vec![evidence_ref("evidence://old")],
                verified_at_ns: 999,
            },
        )
        .expect_err("regression");
    assert_eq!(
        err,
        ReleaseError::VerificationRegression {
            check_id: "P100.CONTRACT.001".to_string(),
            verified_at_ns: 999,
            previous_ns: 1_000,
        }
    );
}

/// Every refused update leaves the registry byte-identical.
#[test]
fn a_refused_update_leaves_the_registry_unchanged() {
    let mut registry = CheckRegistry::new(ImpactGraph::new());
    registry
        .append(record(
            "P100.CONTRACT.001",
            LadderStage::Contract,
            CheckStatus::Pass,
            "rb-1",
        ))
        .expect("append");
    let before = registry.clone();
    registry
        .update(
            &check("P100.CONTRACT.001"),
            CheckOutcome {
                release_bundle_id: bundle("rb-2"),
                release_bundle_identity: release("rb-2").identity(),
                status: CheckStatus::Pass,
                evidence_refs: Vec::new(),
                verified_at_ns: 9_000,
            },
        )
        .expect_err("pass without evidence");
    assert_eq!(registry, before);
    registry
        .update(
            &check("P100.CONTRACT.001"),
            CheckOutcome {
                release_bundle_id: bundle("rb-2"),
                release_bundle_identity: release("rb-2").identity(),
                status: CheckStatus::Fail,
                evidence_refs: Vec::new(),
                verified_at_ns: -1,
            },
        )
        .expect_err("negative instant");
    assert_eq!(registry, before);
    registry
        .update(
            &check("P100.CONTRACT.001"),
            CheckOutcome {
                release_bundle_id: bundle("rb-2"),
                release_bundle_identity: release("rb-2").identity(),
                status: CheckStatus::Fail,
                evidence_refs: Vec::new(),
                verified_at_ns: 1,
            },
        )
        .expect_err("regression");
    assert_eq!(registry, before);
}

/// Rows come back in `check_id` order whatever order they arrived in, so two
/// builds produce diffable documents.
#[test]
fn rows_are_read_back_in_check_id_order() {
    let mut registry = CheckRegistry::new(ImpactGraph::new());
    for id in ["P100.C.003", "P100.A.001", "P100.B.002"] {
        registry
            .append(record(
                id,
                LadderStage::Contract,
                CheckStatus::NotRun,
                "rb-1",
            ))
            .expect("append");
    }
    let ids: Vec<&str> = registry
        .records()
        .map(|row| row.check_id().as_str())
        .collect();
    assert_eq!(ids, ["P100.A.001", "P100.B.002", "P100.C.003"]);
}

// ── §8 evidence freshness ────────────────────────────────────────────────────

/// Three passing checks on three different paths, with declared axes.
fn freshness_registry() -> CheckRegistry {
    let mut graph = ImpactGraph::new();
    graph.declare(
        check("P100.EXEC.001"),
        [ImpactAxis::ExecutionModel, ImpactAxis::CostModel],
        [path("rust/stock-execution/src")],
    );
    graph.declare(check("P100.SCHEMA.001"), [ImpactAxis::Schema], []);
    graph.declare(
        check("P100.PROVIDER.001"),
        [ImpactAxis::ProviderContract, ImpactAxis::PackageCompiler],
        [],
    );
    let mut registry = CheckRegistry::new(graph);
    for (id, stage, path_value) in [
        (
            "P100.EXEC.001",
            LadderStage::Validation,
            "rust/stock-runtime/src/release.rs",
        ),
        (
            "P100.SCHEMA.001",
            LadderStage::Contract,
            "rust/stock-domain/src/lib.rs",
        ),
        (
            "P100.PROVIDER.001",
            LadderStage::Data,
            "python/stockbot_io/manifest.py",
        ),
    ] {
        let mut draft = record_draft(id, stage, CheckStatus::Pass, "rb-1");
        draft.implementation_paths = vec![path_value.to_string()];
        registry
            .append(CheckRecord::try_from(draft).expect("record"))
            .expect("append");
    }
    registry
}

fn status_of(registry: &CheckRegistry, id: &str) -> CheckStatus {
    registry.get(&check(id)).expect("row").status()
}

/// §7: a code change reaches the checks whose `implementation_paths` name it —
/// and only those.
#[test]
fn a_code_change_stales_only_the_checks_that_declare_the_path() {
    let mut registry = freshness_registry();
    let stale = registry
        .stale_on(
            &ChangeKind::Code(path("rust/stock-domain/src/lib.rs")),
            2_000,
        )
        .expect("invalidate");
    assert_eq!(stale, vec![check("P100.SCHEMA.001")]);
    assert_eq!(status_of(&registry, "P100.SCHEMA.001"), CheckStatus::Stale);
    assert_eq!(status_of(&registry, "P100.EXEC.001"), CheckStatus::Pass);
    assert_eq!(status_of(&registry, "P100.PROVIDER.001"), CheckStatus::Pass);
}

/// A declared directory catches the files under it, and a declared file is
/// caught when its directory is rewritten. Both directions, because missing
/// either one is a pass that outlived the code it described.
#[test]
fn path_containment_reaches_in_both_directions() {
    let mut registry = freshness_registry();
    let stale = registry
        .stale_on(
            &ChangeKind::Code(path("rust/stock-execution/src/fill_model.rs")),
            2_000,
        )
        .expect("invalidate");
    assert_eq!(stale, vec![check("P100.EXEC.001")]);

    let mut registry = freshness_registry();
    let stale = registry
        .stale_on(&ChangeKind::Code(path("rust/stock-domain/src")), 2_000)
        .expect("invalidate");
    assert_eq!(stale, vec![check("P100.SCHEMA.001")]);

    let mut registry = freshness_registry();
    assert!(
        registry
            .stale_on(
                &ChangeKind::Code(path("rust/stock-domain-extra/src/lib.rs")),
                2_000
            )
            .expect("invalidate")
            .is_empty(),
        "a sibling directory with a shared prefix is not the same directory"
    );
}

/// Windows and POSIX spellings of one path are one path.
#[test]
fn separators_are_normalised_before_matching() {
    let mut registry = freshness_registry();
    let stale = registry
        .stale_on(
            &ChangeKind::Code(path(r"rust\stock-domain\src\lib.rs")),
            2_000,
        )
        .expect("invalidate");
    assert_eq!(stale, vec![check("P100.SCHEMA.001")]);
}

/// Each of §8's five non-code axes reaches exactly what the graph declares.
#[test]
fn each_declared_axis_stales_only_its_dependents() {
    let cases: [(ChangeKind, &[&str]); 5] = [
        (ChangeKind::Schema, &["P100.SCHEMA.001"]),
        (ChangeKind::PackageCompiler, &["P100.PROVIDER.001"]),
        (ChangeKind::ExecutionModel, &["P100.EXEC.001"]),
        (ChangeKind::CostModel, &["P100.EXEC.001"]),
        (ChangeKind::ProviderContract, &["P100.PROVIDER.001"]),
    ];
    for (change, expected) in cases {
        let mut registry = freshness_registry();
        let stale = registry.stale_on(&change, 2_000).expect("invalidate");
        let expected: Vec<CheckId> = expected.iter().map(|id| check(id)).collect();
        assert_eq!(stale, expected, "{change:?}");
    }
}

/// §8: a new `ReleaseBundle` stales every pass, declared or not — each row
/// names the bundle it was verified under.
#[test]
fn a_new_release_bundle_stales_every_pass() {
    let mut registry = freshness_registry();
    let stale = registry
        .stale_on(&ChangeKind::ReleaseBundle, 2_000)
        .expect("invalidate");
    assert_eq!(
        stale,
        vec![
            check("P100.EXEC.001"),
            check("P100.PROVIDER.001"),
            check("P100.SCHEMA.001"),
        ]
    );
    for row in registry.records() {
        assert_eq!(row.status(), CheckStatus::Stale);
    }
}

/// §8's carve-out: *문서 typo만 바꿨다고 execution soak stale로 만들지는 않음*.
#[test]
fn a_doc_only_change_stales_nothing() {
    let mut registry = freshness_registry();
    let before = registry.clone();
    assert!(
        registry
            .stale_on(&ChangeKind::DocOnly, 2_000)
            .expect("invalidate")
            .is_empty()
    );
    assert_eq!(registry, before);
}

/// Staling twice finds nothing left to stale.
#[test]
fn staling_is_idempotent() {
    let mut registry = freshness_registry();
    assert_eq!(
        registry
            .stale_on(&ChangeKind::Schema, 2_000)
            .expect("invalidate")
            .len(),
        1
    );
    let after_first = registry.clone();
    assert!(
        registry
            .stale_on(&ChangeKind::Schema, 2_000)
            .expect("invalidate")
            .is_empty()
    );
    assert_eq!(registry, after_first);
}

/// The evidence still exists and was still taken when it was taken; what
/// changed is that it no longer describes the current system.
#[test]
fn staling_preserves_the_evidence_and_the_instant() {
    let mut registry = freshness_registry();
    registry
        .stale_on(&ChangeKind::Schema, 2_000)
        .expect("invalidate");
    let row = registry.get(&check("P100.SCHEMA.001")).expect("row");
    assert_eq!(row.status(), CheckStatus::Stale);
    assert_eq!(
        row.evidence_refs(),
        &[evidence_ref("evidence://P100.SCHEMA.001")]
    );
    assert_eq!(row.last_verified_at_ns(), 1_000);
    assert_eq!(row.release_bundle_id().as_str(), "rb-1");
}

/// A `FAIL` or a `NOT_RUN` is already not a pass; re-labelling it would lose
/// why.
#[test]
fn staling_does_not_touch_fail_or_not_run() {
    let mut graph = ImpactGraph::new();
    graph.declare(check("P100.A.001"), [ImpactAxis::Schema], []);
    graph.declare(check("P100.B.001"), [ImpactAxis::Schema], []);
    let mut registry = CheckRegistry::new(graph);
    registry
        .append(record(
            "P100.A.001",
            LadderStage::Contract,
            CheckStatus::Fail,
            "rb-1",
        ))
        .expect("append");
    registry
        .append(record(
            "P100.B.001",
            LadderStage::Contract,
            CheckStatus::NotRun,
            "rb-1",
        ))
        .expect("append");
    assert!(
        registry
            .stale_on(&ChangeKind::Schema, 2_000)
            .expect("invalidate")
            .is_empty()
    );
    assert_eq!(status_of(&registry, "P100.A.001"), CheckStatus::Fail);
    assert_eq!(status_of(&registry, "P100.B.001"), CheckStatus::NotRun);
}

/// Missing impact metadata must not preserve a PASS on a semantic change.
#[test]
fn an_undeclared_check_is_invalidated_conservatively() {
    let mut registry = CheckRegistry::new(ImpactGraph::new());
    registry
        .append(record(
            "P100.LONE.001",
            LadderStage::Kernel,
            CheckStatus::Pass,
            "rb-1",
        ))
        .expect("append");
    assert_eq!(
        registry
            .stale_on(&ChangeKind::CostModel, 2_000)
            .expect("invalidate"),
        vec![check("P100.LONE.001")]
    );
    assert_eq!(
        registry
            .stale_on(
                &ChangeKind::Code(path("rust/stock-runtime/src/release.rs")),
                2_000
            )
            .expect("invalidate"),
        Vec::<CheckId>::new()
    );
}

/// Repeated declarations union rather than replace.
#[test]
fn declaring_a_check_twice_unions_its_edges() {
    let mut graph = ImpactGraph::new();
    graph.declare(check("P100.A.001"), [ImpactAxis::Schema], []);
    graph.declare(
        check("P100.A.001"),
        [ImpactAxis::CostModel],
        [path("rust/stock-lake/src")],
    );
    assert_eq!(graph.len(), 1);
    let impact = graph.impact_of(&check("P100.A.001")).expect("declared");
    assert_eq!(impact.axes().len(), 2);
    assert_eq!(impact.paths().len(), 1);
    assert!(graph.impact_of(&check("P100.B.001")).is_none());
}

/// Changing both the check id and bundle must not launder another build's evidence.
#[test]
fn foreign_bundle_evidence_cannot_be_reused_by_append_or_update() {
    for updating in [false, true] {
        let mut registry = CheckRegistry::new(ImpactGraph::new());
        registry
            .append(record(
                "source",
                LadderStage::FaultSoak,
                CheckStatus::Pass,
                "rb-1",
            ))
            .expect("source");
        if updating {
            registry
                .append(record(
                    "target",
                    LadderStage::FaultSoak,
                    CheckStatus::NotRun,
                    "rb-2",
                ))
                .expect("target");
        }
        let before = registry.clone();
        let refs = vec![
            evidence_ref("evidence://new"),
            evidence_ref("evidence://source"),
        ];
        let err = if updating {
            registry
                .update(
                    &check("target"),
                    CheckOutcome {
                        release_bundle_id: bundle("rb-2"),
                        release_bundle_identity: release("rb-2").identity(),
                        status: CheckStatus::Pass,
                        evidence_refs: refs,
                        verified_at_ns: 2_000,
                    },
                )
                .expect_err("foreign evidence in update")
        } else {
            let mut draft =
                record_draft("target", LadderStage::FaultSoak, CheckStatus::Pass, "rb-2");
            draft.evidence_refs = refs.iter().map(ToString::to_string).collect();
            draft.last_verified_at_ns = 2_000;
            registry
                .append(CheckRecord::try_from(draft).expect("record"))
                .expect_err("foreign evidence in append")
        };
        assert_eq!(
            invalid_field(err),
            if updating {
                "check_outcome.evidence_refs"
            } else {
                "check_record.evidence_refs"
            }
        );
        assert_eq!(registry, before, "updating={updating}");
    }
}

/// A new id with unrelated paths cannot reclaim evidence invalidated under its old id.
#[test]
fn stale_evidence_cannot_be_reused_by_append_or_update() {
    for explicit_stale in [false, true] {
        for updating in [false, true] {
            let mut registry = CheckRegistry::new(ImpactGraph::new());
            let mut source =
                record_draft("source", LadderStage::FaultSoak, CheckStatus::Pass, "rb-1");
            if explicit_stale {
                source.status = CheckStatus::Stale.code().to_string();
            }
            registry
                .append(CheckRecord::try_from(source).expect("source"))
                .expect("append source");
            if !explicit_stale {
                assert_eq!(
                    registry
                        .stale_on(
                            &ChangeKind::Code(path("rust/stock-runtime/src/release.rs")),
                            2_000
                        )
                        .expect("invalidate"),
                    vec![check("source")]
                );
            }
            let mut target = record_draft("target", LadderStage::Kernel, CheckStatus::Pass, "rb-1");
            target.implementation_paths = vec!["rust/stock-domain/src/lib.rs".to_string()];
            target.last_verified_at_ns = 3_000;
            target.evidence_refs = vec!["evidence://source".to_string()];
            if updating {
                let mut pending = target.clone();
                pending.status = CheckStatus::NotRun.code().to_string();
                pending.evidence_refs.clear();
                pending.last_verified_at_ns = 2_000;
                registry
                    .append(CheckRecord::try_from(pending).expect("pending"))
                    .expect("append pending");
            }
            let before = registry.clone();
            let err = if updating {
                registry
                    .update(
                        &check("target"),
                        CheckOutcome {
                            release_bundle_id: bundle("rb-1"),
                            release_bundle_identity: release("rb-1").identity(),
                            status: CheckStatus::Pass,
                            evidence_refs: vec![evidence_ref("evidence://source")],
                            verified_at_ns: 3_000,
                        },
                    )
                    .expect_err("stale evidence in update")
            } else {
                registry
                    .append(CheckRecord::try_from(target).expect("target"))
                    .expect_err("stale evidence in append")
            };
            assert_eq!(
                invalid_field(err),
                if updating {
                    "check_outcome.evidence_refs"
                } else {
                    "check_record.evidence_refs"
                }
            );
            assert_eq!(
                registry, before,
                "explicit_stale={explicit_stale}, updating={updating}"
            );
        }
    }
}

/// FAIL rows keep their status on invalidation, but their evidence is still out of date.
#[test]
fn invalidated_failure_evidence_cannot_be_reused_by_append_or_update() {
    for updating in [false, true] {
        let mut graph = ImpactGraph::new();
        graph.declare(check("target"), [], []);
        let mut registry = CheckRegistry::new(graph);
        let mut source = record_draft("source", LadderStage::FaultSoak, CheckStatus::Fail, "rb-1");
        source.evidence_refs = vec!["evidence://failed-soak".to_string()];
        registry
            .append(CheckRecord::try_from(source).expect("source"))
            .expect("append source");
        assert!(
            registry
                .stale_on(&ChangeKind::CostModel, 2_000)
                .expect("invalidate")
                .is_empty()
        );
        assert_eq!(status_of(&registry, "source"), CheckStatus::Fail);
        if updating {
            registry
                .append(record(
                    "target",
                    LadderStage::FaultSoak,
                    CheckStatus::NotRun,
                    "rb-1",
                ))
                .expect("target");
        }
        let before = registry.clone();
        let err = if updating {
            registry
                .update(
                    &check("target"),
                    CheckOutcome {
                        release_bundle_id: bundle("rb-1"),
                        release_bundle_identity: release("rb-1").identity(),
                        status: CheckStatus::Pass,
                        evidence_refs: vec![evidence_ref("evidence://failed-soak")],
                        verified_at_ns: 3_000,
                    },
                )
                .expect_err("invalidated failure evidence in update")
        } else {
            let mut target =
                record_draft("target", LadderStage::FaultSoak, CheckStatus::Pass, "rb-1");
            target.evidence_refs = vec!["evidence://failed-soak".to_string()];
            target.last_verified_at_ns = 3_000;
            registry
                .append(CheckRecord::try_from(target).expect("target"))
                .expect_err("invalidated failure evidence in append")
        };
        assert_eq!(
            invalid_field(err),
            if updating {
                "check_outcome.evidence_refs"
            } else {
                "check_record.evidence_refs"
            }
        );
        assert_eq!(registry, before);
    }
}

/// Replacing the current row cannot erase a previous use of the same evidence.
#[test]
fn historical_evidence_cannot_be_reused_after_the_current_row_replaces_it() {
    for intermediate in [CheckStatus::Pass, CheckStatus::Fail, CheckStatus::NotRun] {
        let mut registry = CheckRegistry::new(ImpactGraph::new());
        registry
            .append(record(
                "source",
                LadderStage::FaultSoak,
                CheckStatus::Pass,
                "rb-1",
            ))
            .expect("source");
        registry
            .update(
                &check("source"),
                CheckOutcome {
                    release_bundle_id: bundle("rb-1"),
                    release_bundle_identity: release("rb-1").identity(),
                    status: intermediate,
                    evidence_refs: if intermediate.is_pass() {
                        vec![evidence_ref("evidence://replacement")]
                    } else {
                        Vec::new()
                    },
                    verified_at_ns: 2_000,
                },
            )
            .expect("replace current evidence");
        assert!(
            !registry
                .get(&check("source"))
                .expect("source")
                .evidence_refs()
                .contains(&evidence_ref("evidence://source"))
        );
        let before = registry.clone();
        for target_bundle in ["rb-1", "rb-2"] {
            let err = registry
                .update(
                    &check("source"),
                    CheckOutcome {
                        release_bundle_id: bundle(target_bundle),
                        release_bundle_identity: release(target_bundle).identity(),
                        status: CheckStatus::Pass,
                        evidence_refs: vec![
                            evidence_ref("evidence://new"),
                            evidence_ref("evidence://source"),
                        ],
                        verified_at_ns: 3_000,
                    },
                )
                .expect_err("historical evidence mixed with new evidence");
            assert_eq!(invalid_field(err), "check_outcome.evidence_refs");
            assert_eq!(
                registry, before,
                "intermediate={intermediate:?}, bundle={target_bundle}"
            );
        }
        assert_eq!(registry.history().len(), 2);
        assert_eq!(
            registry.history()[0].evidence_refs(),
            &[evidence_ref("evidence://source")]
        );
    }
}

/// A current source row on the new bundle cannot hide its old bundle's evidence history.
#[test]
fn foreign_evidence_in_history_cannot_be_laundered_through_another_check() {
    let mut registry = CheckRegistry::new(ImpactGraph::new());
    registry
        .append(record(
            "source",
            LadderStage::FaultSoak,
            CheckStatus::Pass,
            "rb-1",
        ))
        .expect("source");
    registry
        .update(
            &check("source"),
            CheckOutcome {
                release_bundle_id: bundle("rb-2"),
                release_bundle_identity: release("rb-2").identity(),
                status: CheckStatus::Pass,
                evidence_refs: vec![evidence_ref("evidence://replacement")],
                verified_at_ns: 2_000,
            },
        )
        .expect("source reverified for new bundle");
    registry
        .append(record(
            "target",
            LadderStage::FaultSoak,
            CheckStatus::NotRun,
            "rb-2",
        ))
        .expect("target");
    let before = registry.clone();
    let mut draft = record_draft("new-id", LadderStage::FaultSoak, CheckStatus::Pass, "rb-2");
    draft.evidence_refs = vec!["evidence://source".to_string()];
    draft.last_verified_at_ns = 3_000;
    assert_eq!(
        invalid_field(
            registry
                .append(CheckRecord::try_from(draft).expect("record"))
                .expect_err("historical foreign evidence in append")
        ),
        "check_record.evidence_refs"
    );
    assert_eq!(registry, before);
    assert_eq!(
        invalid_field(
            registry
                .update(
                    &check("target"),
                    CheckOutcome {
                        release_bundle_id: bundle("rb-2"),
                        release_bundle_identity: release("rb-2").identity(),
                        status: CheckStatus::Pass,
                        evidence_refs: vec![evidence_ref("evidence://source")],
                        verified_at_ns: 3_000,
                    }
                )
                .expect_err("historical foreign evidence in update")
        ),
        "check_outcome.evidence_refs"
    );
    assert_eq!(registry, before);
}

/// One current build's artifact may cover multiple checks until a linked change occurs.
#[test]
fn fresh_same_bundle_evidence_can_be_shared_by_append_and_update() {
    let mut registry = CheckRegistry::new(ImpactGraph::new());
    registry
        .append(record(
            "source",
            LadderStage::FaultSoak,
            CheckStatus::Pass,
            "rb-1",
        ))
        .expect("source");
    assert!(
        registry
            .stale_on(&ChangeKind::DocOnly, 2_000)
            .expect("doc change")
            .is_empty()
    );
    assert!(
        registry
            .stale_on(
                &ChangeKind::Code(path("rust/stock-domain/src/lib.rs")),
                2_000
            )
            .expect("unrelated change")
            .is_empty()
    );
    let mut draft = record_draft("shared", LadderStage::Validation, CheckStatus::Pass, "rb-1");
    draft.evidence_refs = vec!["evidence://source".to_string()];
    draft.last_verified_at_ns = 3_000;
    registry
        .append(CheckRecord::try_from(draft).expect("shared record"))
        .expect("fresh shared evidence");
    registry
        .append(record(
            "pending",
            LadderStage::Kernel,
            CheckStatus::NotRun,
            "rb-1",
        ))
        .expect("pending");
    registry
        .update(
            &check("pending"),
            CheckOutcome {
                release_bundle_id: bundle("rb-1"),
                release_bundle_identity: release("rb-1").identity(),
                status: CheckStatus::Pass,
                evidence_refs: vec![evidence_ref("evidence://source")],
                verified_at_ns: 3_000,
            },
        )
        .expect("fresh shared evidence in update");
    assert!(registry.records().all(|row| row.status().is_pass()));
    assert_eq!(registry.history().len(), 4);
}

/// A rebuilt platform stays failed until every group supplies new evidence.
#[test]
fn new_evidence_after_rebuild_restores_acceptance_without_rewriting_history() {
    let mut registry = full_registry("rb-1");
    let original = registry.history().to_vec();
    assert_eq!(
        registry
            .stale_on(&ChangeKind::ReleaseBundle, 2_000)
            .expect("rebuild")
            .len(),
        11
    );
    assert_eq!(
        PlatformAcceptance::evaluate(&release("rb-1"), &registry)
            .expect("report")
            .status(),
        AcceptanceStatus::Fail
    );
    for stage in LadderStage::ALL {
        let id = stage_check_id(stage);
        let before = registry.clone();
        let err = registry
            .update(
                &check(&id),
                CheckOutcome {
                    release_bundle_id: bundle("rb-2"),
                    release_bundle_identity: release("rb-2").identity(),
                    status: CheckStatus::Pass,
                    evidence_refs: vec![evidence_ref(&format!("evidence://{id}"))],
                    verified_at_ns: 3_000,
                },
            )
            .expect_err("rebuild cannot relabel old evidence");
        assert_eq!(invalid_field(err), "check_outcome.evidence_refs");
        assert_eq!(registry, before);
        registry
            .update(
                &check(&id),
                CheckOutcome {
                    release_bundle_id: bundle("rb-2"),
                    release_bundle_identity: release("rb-2").identity(),
                    status: CheckStatus::Pass,
                    evidence_refs: vec![evidence_ref(&format!("evidence://rb-2/{id}"))],
                    verified_at_ns: 3_000,
                },
            )
            .expect("new evidence after rebuild");
    }
    assert_eq!(
        PlatformAcceptance::evaluate(&release("rb-2"), &registry)
            .expect("report")
            .status(),
        AcceptanceStatus::Pass
    );
    assert_eq!(&registry.history()[..original.len()], original.as_slice());
    assert_eq!(registry.history().len(), 33);
    assert_eq!(registry.changes(), &[(ChangeKind::ReleaseBundle, 2_000)]);
}

// ── §6 / §9 platform acceptance ──────────────────────────────────────────────

/// Eleven stages, eleven required passes, one `PASS` document.
#[test]
fn every_required_pass_is_a_platform_pass() {
    let registry = full_registry("rb-1");
    let document = PlatformAcceptance::evaluate(&release("rb-1"), &registry).expect("document");
    assert_eq!(document.status(), AcceptanceStatus::Pass);
    assert_eq!(document.checks().len(), 11);
    assert_eq!(document.release_bundle_id().as_str(), "rb-1");
    for entry in document.checks() {
        assert_eq!(entry.status(), CheckStatus::Pass);
        assert_eq!(entry.artifact().map(ReleaseBundleId::as_str), Some("rb-1"));
    }
}

/// §5: `NOT_RUN != PASS`. One required check that never ran fails the platform.
#[test]
fn a_not_run_required_check_fails_the_platform() {
    let mut registry = full_registry("rb-1");
    registry
        .append(record(
            "P100.SOAK.005",
            LadderStage::FaultSoak,
            CheckStatus::NotRun,
            "rb-1",
        ))
        .expect("append");
    let document = PlatformAcceptance::evaluate(&release("rb-1"), &registry).expect("document");
    assert_eq!(document.status(), AcceptanceStatus::Fail);
    let entry = document
        .checks()
        .iter()
        .find(|entry| entry.check_id().as_str() == "P100.SOAK.005")
        .expect("entry");
    assert_eq!(entry.status(), CheckStatus::NotRun);
    assert!(entry.evidence().is_empty());
    assert!(entry.artifact().is_none());
}

/// §8: a pass that went stale is not a pass.
#[test]
fn a_stale_required_check_fails_the_platform() {
    let mut registry = full_registry("rb-1");
    registry
        .append(record(
            "P100.EXEC.002",
            LadderStage::Validation,
            CheckStatus::Pass,
            "rb-1",
        ))
        .expect("append");
    let staled = registry
        .stale_on(
            &ChangeKind::Code(path("rust/stock-runtime/src/release.rs")),
            2_000,
        )
        .expect("invalidate");
    assert!(staled.contains(&check("P100.EXEC.002")));
    let document = PlatformAcceptance::evaluate(&release("rb-1"), &registry).expect("document");
    assert_eq!(document.status(), AcceptanceStatus::Fail);
    let entry = document
        .checks()
        .iter()
        .find(|entry| entry.check_id().as_str() == "P100.EXEC.002")
        .expect("entry");
    assert_eq!(entry.status(), CheckStatus::Stale);
    assert_eq!(entry.evidence().len(), 1, "stale keeps what it recorded");
}

/// A required `FAIL` fails the platform, and says so in the entry.
#[test]
fn a_failed_required_check_fails_the_platform() {
    let mut registry = full_registry("rb-1");
    registry
        .append(record(
            "P100.SHADOW.002",
            LadderStage::Shadow,
            CheckStatus::Fail,
            "rb-1",
        ))
        .expect("append");
    let document = PlatformAcceptance::evaluate(&release("rb-1"), &registry).expect("document");
    assert_eq!(document.status(), AcceptanceStatus::Fail);
}

/// §6 fails on *required* only: an optional failure is reported, not fatal.
#[test]
fn an_optional_failure_does_not_fail_the_platform() {
    let mut registry = full_registry("rb-1");
    let mut draft = record_draft(
        "P100.NICE.001",
        LadderStage::HumanOps,
        CheckStatus::Fail,
        "rb-1",
    );
    draft.required = false;
    registry
        .append(CheckRecord::try_from(draft).expect("record"))
        .expect("append");
    let document = PlatformAcceptance::evaluate(&release("rb-1"), &registry).expect("document");
    assert_eq!(document.status(), AcceptanceStatus::Pass);
    assert_eq!(document.checks().len(), 12);
}

/// A check verified under another bundle is `NOT_RUN` here, and its evidence
/// stays behind — the 금지 *soak 후 rebuild하고 같은 evidence 사용*.
#[test]
fn a_check_from_another_bundle_counts_as_not_run() {
    let mut registry = full_registry("rb-1");
    registry
        .append(record(
            "P100.SOAK.009",
            LadderStage::FaultSoak,
            CheckStatus::Pass,
            "rb-0",
        ))
        .expect("append");
    let document = PlatformAcceptance::evaluate(&release("rb-1"), &registry).expect("document");
    assert_eq!(document.status(), AcceptanceStatus::Fail);
    let entry = document
        .checks()
        .iter()
        .find(|entry| entry.check_id().as_str() == "P100.SOAK.009")
        .expect("entry");
    assert_eq!(entry.status(), CheckStatus::NotRun);
    assert!(entry.evidence().is_empty());
    assert!(entry.artifact().is_none());
    assert_eq!(
        registry
            .get(&check("P100.SOAK.009"))
            .expect("row")
            .evidence_refs()
            .len(),
        1,
        "the registry keeps what rb-0 recorded; this document just does not claim it"
    );
}

/// §9: each of the eleven groups needs its own canonical evidence artifact, and
/// the refusal names which group is empty.
#[test]
fn every_ladder_stage_needs_its_own_evidence() {
    for missing in LadderStage::ALL {
        let mut registry = CheckRegistry::new(ImpactGraph::new());
        for stage in LadderStage::ALL {
            if stage == missing {
                continue;
            }
            registry
                .append(record(
                    &stage_check_id(stage),
                    stage,
                    CheckStatus::Pass,
                    "rb-1",
                ))
                .expect("append");
        }
        let err =
            PlatformAcceptance::evaluate(&release("rb-1"), &registry).expect_err(missing.code());
        assert_eq!(
            err,
            ReleaseError::MissingGroupEvidence {
                stage: missing.code(),
            }
        );
    }
}

/// A stage covered only by a check that never ran has no canonical evidence.
#[test]
fn a_stage_covered_only_by_a_not_run_check_is_refused() {
    let mut registry = CheckRegistry::new(ImpactGraph::new());
    for stage in LadderStage::ALL {
        let status = if stage == LadderStage::Composite {
            CheckStatus::NotRun
        } else {
            CheckStatus::Pass
        };
        registry
            .append(record(&stage_check_id(stage), stage, status, "rb-1"))
            .expect("append");
    }
    assert_eq!(
        PlatformAcceptance::evaluate(&release("rb-1"), &registry).expect_err("empty group"),
        ReleaseError::MissingGroupEvidence {
            stage: "100_COMPOSITE",
        }
    );
}

/// A stage covered only by an optional check has no *required* canonical
/// evidence.
#[test]
fn a_stage_covered_only_by_an_optional_check_is_refused() {
    let mut registry = CheckRegistry::new(ImpactGraph::new());
    for stage in LadderStage::ALL {
        let mut draft = record_draft(&stage_check_id(stage), stage, CheckStatus::Pass, "rb-1");
        draft.required = stage != LadderStage::Kernel;
        registry
            .append(CheckRecord::try_from(draft).expect("record"))
            .expect("append");
    }
    assert_eq!(
        PlatformAcceptance::evaluate(&release("rb-1"), &registry).expect_err("optional only"),
        ReleaseError::MissingGroupEvidence { stage: "20_KERNEL" }
    );
}

/// A stage covered only by another bundle's evidence is empty for this one.
#[test]
fn a_stage_covered_only_by_another_bundle_is_refused() {
    let mut registry = CheckRegistry::new(ImpactGraph::new());
    for stage in LadderStage::ALL {
        let bundle_id = if stage == LadderStage::Shadow {
            "rb-0"
        } else {
            "rb-1"
        };
        registry
            .append(record(
                &stage_check_id(stage),
                stage,
                CheckStatus::Pass,
                bundle_id,
            ))
            .expect("append");
    }
    assert_eq!(
        PlatformAcceptance::evaluate(&release("rb-1"), &registry).expect_err("foreign only"),
        ReleaseError::MissingGroupEvidence { stage: "80_SHADOW" }
    );
}

/// The ladder numbers and codes are §9's own, and round-trip.
#[test]
fn ladder_stage_codes_round_trip() {
    let numbers: Vec<u16> = LadderStage::ALL.iter().map(|s| s.number()).collect();
    assert_eq!(numbers, [10, 20, 30, 40, 50, 60, 70, 80, 90, 95, 100]);
    for stage in LadderStage::ALL {
        assert_eq!(LadderStage::from_code(stage.code()), Ok(stage));
        assert!(stage.code().starts_with(&stage.number().to_string()));
    }
    assert_eq!(
        LadderStage::from_code("110_EXTRA"),
        Err(ReleaseError::UnknownCode("110_EXTRA".to_string()))
    );
}

/// The four statuses round-trip, and exactly one of them is a pass.
#[test]
fn check_status_codes_round_trip_and_only_pass_passes() {
    let passes: Vec<CheckStatus> = CheckStatus::ALL
        .into_iter()
        .filter(|status| status.is_pass())
        .collect();
    assert_eq!(passes, vec![CheckStatus::Pass]);
    for status in CheckStatus::ALL {
        assert_eq!(CheckStatus::from_code(status.code()), Ok(status));
    }
    assert_eq!(
        CheckStatus::from_code("SKIPPED"),
        Err(ReleaseError::UnknownCode("SKIPPED".to_string()))
    );
}

// ── §6 document ──────────────────────────────────────────────────────────────

/// §6's example document, verbatim.
const SECTION_SIX_EXAMPLE: &str = r#"{
  "release_bundle_id": "rb-...",
  "status": "FAIL",
  "checks": [
    {
      "check_id": "P100.CONTRACT.001",
      "status": "PASS",
      "evidence": ["..."],
      "artifact": "rb-..."
    },
    {
      "check_id": "P100.SOAK.005",
      "status": "NOT_RUN",
      "evidence": []
    }
  ]
}"#;

/// The document in §6 parses, and serialising it back produces §6 again.
#[test]
fn the_section_six_example_round_trips() {
    let wire: PlatformAcceptanceWire =
        serde_json::from_str(SECTION_SIX_EXAMPLE).expect("parse example");
    let document = PlatformAcceptance::try_from(wire).expect("document");
    assert_eq!(document.status(), AcceptanceStatus::Fail);
    assert_eq!(document.release_bundle_id().as_str(), "rb-...");
    assert_eq!(document.checks().len(), 2);
    assert_eq!(document.checks()[0].status(), CheckStatus::Pass);
    assert_eq!(document.checks()[1].status(), CheckStatus::NotRun);
    assert!(document.checks()[1].artifact().is_none());

    let emitted = serde_json::to_value(&document).expect("serialize");
    let expected: serde_json::Value =
        serde_json::from_str(SECTION_SIX_EXAMPLE).expect("parse example");
    assert_eq!(emitted, expected);
    assert_eq!(PLATFORM_ACCEPTANCE_SCHEMA_ID, "platform_acceptance.v1");
}

/// A document an `evaluate` produced re-reads as the same document.
#[test]
fn an_evaluated_document_re_reads_identically() {
    let registry = full_registry("rb-1");
    let document = PlatformAcceptance::evaluate(&release("rb-1"), &registry).expect("document");
    let json = serde_json::to_string(&document).expect("serialize");
    let wire: PlatformAcceptanceWire = serde_json::from_str(&json).expect("parse");
    assert_eq!(
        wire.verify(&release("rb-1"), &registry).expect("document"),
        document
    );
}

/// An unknown key in the acceptance document is refused.
#[test]
fn an_unknown_acceptance_field_is_refused() {
    let json = r#"{"release_bundle_id": "rb-1", "status": "PASS", "checks": [], "note": "ok"}"#;
    let err = serde_json::from_str::<PlatformAcceptanceWire>(json).expect_err("unknown field");
    assert!(err.to_string().contains("note"), "{err}");

    let json = r#"{"release_bundle_id": "rb-1", "status": "PASS",
                   "checks": [{"check_id": "c", "status": "NOT_RUN", "evidence": [],
                               "waived": true}]}"#;
    let err = serde_json::from_str::<PlatformAcceptanceWire>(json).expect_err("unknown field");
    assert!(err.to_string().contains("waived"), "{err}");
}

/// A document claiming a `PASS` with no evidence is refused on read, by the
/// same rule the registry applies on write.
#[test]
fn a_document_pass_without_evidence_is_refused() {
    let json = r#"{"release_bundle_id": "rb-1", "status": "PASS",
                   "checks": [{"check_id": "c", "status": "PASS", "evidence": []}]}"#;
    let wire: PlatformAcceptanceWire = serde_json::from_str(json).expect("parse");
    let err = PlatformAcceptance::try_from(wire).expect_err("pass without evidence");
    assert_eq!(invalid_field(err), "platform_acceptance.checks.evidence");
}

/// An artifact named beside an empty evidence list claims a binding nothing
/// recorded; evidence with no artifact loses which build produced it.
#[test]
fn artifact_and_evidence_must_agree() {
    let json = r#"{"release_bundle_id": "rb-1", "status": "FAIL",
                   "checks": [{"check_id": "c", "status": "NOT_RUN", "evidence": [],
                               "artifact": "rb-1"}]}"#;
    let wire: PlatformAcceptanceWire = serde_json::from_str(json).expect("parse");
    let err = PlatformAcceptance::try_from(wire).expect_err("artifact without evidence");
    assert_eq!(invalid_field(err), "platform_acceptance.checks.artifact");

    let json = r#"{"release_bundle_id": "rb-1", "status": "FAIL",
                   "checks": [{"check_id": "c", "status": "FAIL", "evidence": ["e://1"]}]}"#;
    let wire: PlatformAcceptanceWire = serde_json::from_str(json).expect("parse");
    let err = PlatformAcceptance::try_from(wire).expect_err("evidence without artifact");
    assert_eq!(invalid_field(err), "platform_acceptance.checks.artifact");
}

// ── §10 / §11 / §14 gates ────────────────────────────────────────────────────

/// §10's eleven items, in §10's order.
#[test]
fn live_ready_dry_has_section_tens_eleven_items() {
    let codes: Vec<&str> = LiveReadyDryItem::ALL.iter().map(|i| i.code()).collect();
    assert_eq!(
        codes,
        [
            "BROKER_AUTH_READ",
            "BALANCES",
            "BUYING_POWER",
            "ORDERS_FILLS_CANCEL_READ",
            "PREFLIGHT",
            "WOULD_SUBMIT_PAYLOAD",
            "RECONCILE",
            "EXECUTION_MODE_APPROVAL_GUARD",
            "PROTECTIVE_POLICY",
            "BROKER_ERROR_TAXONOMY",
            "MARKET_SESSION_MATRIX",
        ]
    );
}

/// §11's ten items, in §11's order.
#[test]
fn shadow_complete_has_section_elevens_ten_items() {
    let codes: Vec<&str> = ShadowCompleteItem::ALL.iter().map(|i| i.code()).collect();
    assert_eq!(
        codes,
        [
            "KR_E2E",
            "US_E2E",
            "RESTART",
            "DUPLICATE",
            "PACKAGE_INSTALL",
            "PACKAGE_DISABLE",
            "OLD_POSITION_PIN",
            "CAPABILITY_MISSING_ISOLATION",
            "WHY_NOT_PROVENANCE_SURFACE",
            "REALISTIC_STRESSED_FILL",
        ]
    );
}

/// §14's twelve conditions, in §14's order.
#[test]
fn platform_100_has_section_fourteens_twelve_items() {
    let codes: Vec<&str> = Platform100Item::ALL.iter().map(|i| i.code()).collect();
    assert_eq!(
        codes,
        [
            "CANONICAL_P0_UNRESOLVED_ZERO",
            "REQUIRED_P1_POLICY_SATISFIED",
            "VERIFY_REPO_PASS",
            "RELEASE_BUNDLE_FIXED",
            "TRACEABILITY_COMPLETE",
            "FIVE_DAY_SOAK_PASS",
            "SHADOW_COMPLETE_PASS",
            "LIVE_READY_DRY_PASS",
            "LEGACY_PATH_AUTHORITY_ZERO",
            "REQUIRED_CAPABILITY_READY",
            "S0_S1_S2_DEFECTS_ZERO",
            "BROKER_WRITE_PHYSICALLY_LOCKED",
        ]
    );
}

/// An empty gate reports every item, in document order — not a boolean.
#[test]
fn an_empty_gate_lists_every_missing_item() {
    assert_eq!(
        GateReport::evaluate::<LiveReadyDryItem>(&[]).expect_err("missing"),
        LiveReadyDryItem::ALL.to_vec()
    );
    assert_eq!(
        GateReport::evaluate::<ShadowCompleteItem>(&[]).expect_err("missing"),
        ShadowCompleteItem::ALL.to_vec()
    );
    assert_eq!(
        GateReport::evaluate::<Platform100Item>(&[]).expect_err("missing"),
        Platform100Item::ALL.to_vec()
    );
}

/// One item short is one item reported.
#[test]
fn a_gate_one_item_short_names_that_item() {
    let passed: Vec<Platform100Item> = Platform100Item::ALL
        .into_iter()
        .filter(|item| *item != Platform100Item::BrokerWritePhysicallyLocked)
        .collect();
    assert_eq!(
        GateReport::evaluate(&passes(&passed)).expect_err("missing"),
        vec![Platform100Item::BrokerWritePhysicallyLocked]
    );
}

/// The full list passes, for all three gates.
#[test]
fn a_complete_gate_passes() {
    assert_eq!(
        GateReport::evaluate(&passes(&ShadowCompleteItem::ALL)),
        Ok(())
    );
    assert_eq!(GateReport::evaluate(&passes(&Platform100Item::ALL)), Ok(()));
    assert_eq!(
        GateReport::live_ready_dry(&passes(&LiveReadyDryItem::ALL), 0),
        Ok(())
    );
}

/// §10: *실 submit count 0*. One real submit fails the dry gate whatever else
/// it achieved.
#[test]
fn one_real_submit_fails_live_ready_dry() {
    assert_eq!(
        GateReport::live_ready_dry(&passes(&LiveReadyDryItem::ALL), 1),
        Err(LiveReadyDryFailure::RealSubmits(1))
    );
    assert_eq!(
        GateReport::live_ready_dry(&[], 3),
        Err(LiveReadyDryFailure::RealSubmits(3)),
        "the submit count is answered before the checklist"
    );
}

/// With no submits, the dry gate reports its missing items.
#[test]
fn a_dry_gate_with_no_submits_reports_missing_items() {
    let passed = [
        LiveReadyDryItem::BrokerAuthRead,
        LiveReadyDryItem::Balances,
        LiveReadyDryItem::BuyingPower,
    ];
    let err = GateReport::live_ready_dry(&passes(&passed), 0).expect_err("missing");
    assert_eq!(
        err,
        LiveReadyDryFailure::Missing(vec![
            LiveReadyDryItem::OrdersFillsCancelRead,
            LiveReadyDryItem::Preflight,
            LiveReadyDryItem::WouldSubmitPayload,
            LiveReadyDryItem::Reconcile,
            LiveReadyDryItem::ExecutionModeApprovalGuard,
            LiveReadyDryItem::ProtectivePolicy,
            LiveReadyDryItem::BrokerErrorTaxonomy,
            LiveReadyDryItem::MarketSessionMatrix,
        ])
    );
}

/// An item passed twice is passed once: duplicates neither invent a pass nor
/// break one.
#[test]
fn duplicate_passes_are_harmless() {
    let mut passed = ShadowCompleteItem::ALL.to_vec();
    passed.push(ShadowCompleteItem::KrE2e);
    passed.push(ShadowCompleteItem::KrE2e);
    assert_eq!(GateReport::evaluate(&passes(&passed)), Ok(()));

    let repeated = [ShadowCompleteItem::KrE2e; 4];
    assert_eq!(
        GateReport::evaluate(&passes(&repeated))
            .expect_err("missing")
            .len(),
        9
    );
}

/// Every gate code round-trips, and an unknown code is refused rather than
/// mapped to the nearest item.
#[test]
fn gate_codes_round_trip() {
    for item in LiveReadyDryItem::ALL {
        assert_eq!(LiveReadyDryItem::from_code(item.code()), Ok(item));
        assert_eq!(item.to_string(), item.code());
    }
    for item in ShadowCompleteItem::ALL {
        assert_eq!(ShadowCompleteItem::from_code(item.code()), Ok(item));
    }
    for item in Platform100Item::ALL {
        assert_eq!(Platform100Item::from_code(item.code()), Ok(item));
    }
    assert_eq!(
        LiveReadyDryItem::from_code("MOSTLY_READY"),
        Err(ReleaseError::UnknownCode("MOSTLY_READY".to_string()))
    );
    assert_eq!(
        ShadowCompleteItem::from_code("KR_E2E_ISH"),
        Err(ReleaseError::UnknownCode("KR_E2E_ISH".to_string()))
    );
    assert_eq!(
        Platform100Item::from_code("ALMOST_DONE"),
        Err(ReleaseError::UnknownCode("ALMOST_DONE".to_string()))
    );
}

// ── canonical requirement graph (§7 / §14) ───────────────────────────────────

/// The graph is the authority a candidate registry is judged against, so it
/// must be exactly §9/§10/§11/§14's checks — once each, in document order —
/// and no requirement sentence may be claimed by two checks.
#[test]
fn canonical_requirement_graph_is_the_frozen_check_set() {
    let graph = RequirementGraph::canonical().expect("frozen requirement graph");
    let ids: Vec<String> = graph
        .rows()
        .map(|row| row.check_id().as_str().to_owned())
        .collect();
    let mut expected: Vec<String> = LadderStage::ALL
        .iter()
        .map(|stage| format!("P100.GROUP.{}", stage.code()))
        .collect();
    expected.extend(
        LiveReadyDryItem::ALL
            .iter()
            .map(|item| format!("P100.LIVE_READY_DRY.{item}")),
    );
    expected.extend(
        ShadowCompleteItem::ALL
            .iter()
            .map(|item| format!("P100.SHADOW_COMPLETE.{item}")),
    );
    expected.extend(
        Platform100Item::ALL
            .iter()
            .map(|item| format!("P100.PLATFORM_100.{item}")),
    );
    // Then the P1 policy rows (IN-0099: required P1 policy has rows to judge).
    expected.extend(P1_POLICY_CHECKS.iter().map(|(id, _)| (*id).to_owned()));
    assert_eq!(ids, expected);
    assert_eq!(ids.len(), 44 + P1_POLICY_CHECKS.len());
    assert!(
        graph
            .rows()
            .any(|row| row.severity() == RequirementSeverity::P1),
        "a P1 policy with no P1 row is satisfied vacuously (B-0057)"
    );

    let mut requirements = std::collections::BTreeSet::new();
    for row in graph.rows() {
        assert!(!row.requirement_refs().is_empty(), "{}", row.check_id());
        assert!(!row.implementation_paths().is_empty(), "{}", row.check_id());
        assert!(!row.test_ids().is_empty(), "{}", row.check_id());
        for reference in row.requirement_refs() {
            assert!(
                requirements.insert(reference.as_str().to_owned()),
                "{} repeats {reference}",
                row.check_id()
            );
        }
    }

    let derived: Vec<String> = graph
        .rows()
        .filter(|row| row.is_derived())
        .map(|row| row.check_id().as_str().to_owned())
        .collect();
    assert_eq!(
        derived,
        [
            "P100.PLATFORM_100.CANONICAL_P0_UNRESOLVED_ZERO",
            "P100.PLATFORM_100.REQUIRED_P1_POLICY_SATISFIED",
            "P100.PLATFORM_100.TRACEABILITY_COMPLETE",
        ]
    );
}

/// GPT-AUTO-CHECK 0045 P0-A / B-0057 P0-1: the graph carries the `IN-0099`
/// intake map, and it is the intake files' own map — every `IN-0011` …
/// `IN-0099` once, its severity the intake's `priority`, an `applied` intake
/// mapped to a check or recorded as unresolved, a `superseded` one recorded as
/// superseded. The supply-chain intake (IN-0048) has its P1 row.
#[test]
fn intake_map_mirrors_the_intake_files_without_orphans() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("repository root")
        .to_path_buf();
    let graph = RequirementGraph::canonical().expect("frozen requirement graph");
    let intakes = graph.intakes();
    assert_eq!(intakes.len(), INTAKE_RANGE.count());
    for intake in intakes {
        let text = std::fs::read_to_string(root.join(format!("aibrain/intake/{}.md", intake.id())))
            .unwrap_or_else(|error| panic!("{}: {error}", intake.id()));
        let field = |name: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(&format!("{name}: ")))
                .unwrap_or_else(|| panic!("{} has no {name}", intake.id()))
                .trim()
                .to_owned()
        };
        assert_eq!(
            field("priority"),
            intake.severity().code(),
            "{}",
            intake.id()
        );
        match (field("status").as_str(), intake.disposition()) {
            ("applied", IntakeDisposition::Check(_) | IntakeDisposition::Unresolved(_))
            | ("superseded", IntakeDisposition::Superseded { .. }) => {}
            (status, disposition) => {
                panic!("{} is {status} but mapped as {disposition:?}", intake.id())
            }
        }
    }
    let supply_chain = intakes
        .iter()
        .find(|intake| intake.id() == "IN-0048")
        .expect("IN-0048");
    assert!(matches!(
        supply_chain.disposition(),
        IntakeDisposition::Check(check) if check.as_str() == "P100.P1.IN-0048"
    ));
}

/// The intake map is validated, not believed: a copy of the frozen graph that
/// drops an intake, leaves a P1 row with no P1 intake, sends an intake to a
/// check of another severity or cites an intake its row is not the home of is
/// refused before anything is judged against it.
#[test]
fn an_incomplete_intake_map_is_refused() {
    let original: serde_json::Value =
        serde_json::from_str(REQUIREMENT_GRAPH_JSON).expect("graph json");
    assert!(RequirementGraph::parse(original.to_string().as_bytes()).is_ok());
    let intake = |document: &mut serde_json::Value, id: &str| -> usize {
        document["intakes"]
            .as_array()
            .unwrap()
            .iter()
            .position(|entry| entry["id"] == id)
            .unwrap()
    };
    type Mutation = fn(&mut serde_json::Value, usize);
    let mutations: [(&str, Mutation); 4] = [
        ("dropped IN-0048", |document, at| {
            document["intakes"].as_array_mut().unwrap().remove(at);
        }),
        (
            "IN-0048 unmapped: its P1 row is an orphan",
            |document, at| {
                document["intakes"][at] = serde_json::json!({
                "id": "IN-0048", "severity": "P1", "unresolved": "not yet"});
            },
        ),
        ("P1 intake sent to a P0 check", |document, at| {
            document["intakes"][at]["check_id"] = "P100.GROUP.95_LEGACY_RELEASE".into();
        }),
        ("unknown check", |document, at| {
            document["intakes"][at]["check_id"] = "P100.P1.IN-9999".into();
        }),
    ];
    for (label, mutate) in mutations {
        let mut document = original.clone();
        let at = intake(&mut document, "IN-0048");
        mutate(&mut document, at);
        assert!(
            RequirementGraph::parse(document.to_string().as_bytes()).is_err(),
            "{label}"
        );
    }
}

/// A traceability graph that names files and tests which do not exist traces
/// nothing. Every declared implementation path and `<crate>::<target>` test id
/// is resolved against this working tree.
#[test]
fn canonical_requirement_graph_points_at_real_implementations_and_tests() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("repository root")
        .to_path_buf();
    let graph = RequirementGraph::canonical().expect("frozen requirement graph");
    for row in graph.rows() {
        for implementation in row.implementation_paths() {
            assert!(
                root.join(implementation.as_str()).exists(),
                "{} declares missing implementation {implementation}",
                row.check_id()
            );
        }
        for test in row.test_ids() {
            let (crate_name, target) = test
                .as_str()
                .split_once("::")
                .unwrap_or_else(|| panic!("{} test id is not <crate>::<target>", row.check_id()));
            let file = root
                .join("rust")
                .join(crate_name)
                .join("tests")
                .join(format!("{target}.rs"));
            assert!(
                file.exists(),
                "{} declares missing test {test}",
                row.check_id()
            );
        }
    }
}

/// `--init-registry` hands the operator the canonical traceability already
/// filled in, so the only thing left to supply is evidence.
#[test]
fn registry_template_restates_the_canonical_graph_verbatim() {
    let release = release("rb-template");
    let document = registry_template(&release).expect("registry template");
    let graph = RequirementGraph::canonical().expect("frozen requirement graph");
    assert_eq!(document.schema, "platform_check_registry.v1");
    assert_eq!(document.checks.len(), graph.rows().count());
    for (declared, canonical) in document.checks.iter().zip(graph.rows()) {
        assert_eq!(declared.check_id, canonical.check_id().as_str());
        assert_eq!(declared.ladder_stage, canonical.ladder_stage().code());
        let refs: Vec<&str> = canonical
            .requirement_refs()
            .iter()
            .map(|value| value.as_str())
            .collect();
        assert_eq!(declared.requirement_refs, refs);
        let paths: Vec<&str> = canonical
            .implementation_paths()
            .iter()
            .map(|value| value.as_str())
            .collect();
        assert_eq!(declared.implementation_paths, paths);
        let tests: Vec<&str> = canonical
            .test_ids()
            .iter()
            .map(|value| value.as_str())
            .collect();
        assert_eq!(declared.test_ids, tests);
        assert!(declared.required);
        assert_eq!(declared.status, CheckStatus::NotRun.code());
        assert!(declared.evidence_refs.is_empty());
    }
}

/// The `verify_repo.v1` name contract is a mirror of a producer this pure
/// crate cannot read. Pin the mirror to the producer so the two cannot drift
/// into a verifier that accepts step names nothing emits.
#[test]
fn verify_repo_step_contract_mirrors_the_producer() {
    let producer = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("repository root")
        .join("scripts/verify_repo.py");
    let source = std::fs::read_to_string(&producer).expect("scripts/verify_repo.py");
    let declared: Vec<(u8, String)> = source
        .lines()
        .filter_map(|line| line.trim().strip_prefix("StepSpec("))
        .filter_map(|rest| {
            let (id, rest) = rest.split_once(", ")?;
            let name = rest.strip_prefix('"')?.split('"').next()?;
            Some((id.parse().ok()?, name.to_owned()))
        })
        .collect();
    let mirrored: Vec<(u8, String)> = VERIFY_REPO_STEPS
        .iter()
        .map(|(id, name)| (*id, (*name).to_owned()))
        .collect();
    assert_eq!(declared, mirrored);
}
