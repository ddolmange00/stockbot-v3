//! Release identity, rollback and platform-100 acceptance
//! (`plan/impl/IMP-95-100-RELEASE.md`, ladder 95/100).
//!
//! The section's whole purpose is one sentence: *"이 빌드가 이 증거로
//! 검증됐다"를 machine-readable하게 확정한다*. Four things have to be objects
//! for that sentence to be checkable rather than asserted:
//!
//! - [`ReleaseBundle`] — §1's manifest. Which bytes are "this build". A build
//!   from a dirty tree corresponds to no commit, so [`ReleaseBundle::promotable`]
//!   refuses it outright (§1, 금지 *dirty tree artifact promote*).
//! - [`RollbackPlan`] — §3's fixed procedure. Rollback is *restoring a previous
//!   deployment*, not shipping a repair: the plan will only accept an artifact
//!   belonging to the previous bundle, which is what makes *"새 build를 만들어
//!   rollback하지 않는다"* a refusal instead of a convention.
//! - [`CheckRegistry`] — §7's traceability rows and §8's freshness. A `PASS` is
//!   not permanent: [`CheckRegistry::stale_on`] walks an [`ImpactGraph`] and
//!   turns the affected passes back into [`CheckStatus::Stale`].
//! - [`PlatformAcceptance`] — §6's `platform_acceptance.v1` document and §9's
//!   eleven-stage grouping. One required check that is `FAIL`, `NOT_RUN` or
//!   `STALE` makes the whole platform `FAIL`.
//!
//! §10, §11 and §14 are the three human-readable gates, and they are enums
//! rather than prose ([`LiveReadyDryItem`], [`ShadowCompleteItem`],
//! [`Platform100Item`]) for the reason the 금지 list opens with: *사람이 문서
//! 읽고 "대충 다 됨" 선언*. A gate that is a list of variants cannot be passed
//! by reading it.
//!
//! Purity matches the rest of the crate: no clock, no I/O, no floating point,
//! no `unwrap`. Every instant is an `i64` nanosecond **argument** — §1's
//! `built_at` and §7's `last_verified_at` are `built_at_ns` and
//! `last_verified_at_ns` here, supplied by whoever built the artifact, never
//! read from a clock this module owns.
//!
//! What is **not** here: §2's `DeploymentSet` CAS activation, §4's legacy-path
//! probes, §5's `verify_repo` runner, §12's `stockctl` surface and §13's
//! post-100 change classes. Each of those needs a filesystem, a process table
//! or a database; this module is the half of §95~§100 that a test can decide.
//! [`DeploymentRevision`] appears only because §3's rollback input is one.
//!
//! # SPEC_CONFLICT — where "required" lives
//!
//! §6 fails the platform when *하나라도 required FAIL/NOT_RUN이면* — but §7's
//! `CheckRecord` has ten fields and none of them is `required`, and the §6
//! document's check entries do not carry it either. Required-ness is therefore
//! an eleventh field on [`CheckRecord`] ([`CheckRecord::is_required`]), and the
//! emitted §6 document does not repeat it.
//!
//! The rejected alternative was passing a required-set alongside the registry
//! into [`PlatformAcceptance::evaluate`]: two sources of truth about the same
//! fact, which can disagree, and a check that is required in one call and
//! optional in the next is exactly the "대충 다 됨" the section forbids. The
//! registry is where a check is *declared*, so it is where the declaration that
//! it must pass belongs.
//!
//! # SPEC_CONFLICT — the shape of the impact graph
//!
//! §8 says freshness is computed *영향 graph로* and fixes no shape for it. Two
//! halves of the graph are decided differently here:
//!
//! - **Code.** §7 states the edge itself — *코드 변경이 implementation path를
//!   건드리면 연결 evidence를 STALE로 되돌린다* — so a
//!   [`ChangeKind::Code`] is matched against each row's own
//!   [`CheckRecord::implementation_paths`], unioned with any extra paths the
//!   graph declares. A path matches a change in **either** direction
//!   ([`ImplementationPath::touched_by`]): a changed directory stales the files
//!   under it, and a changed file stales a row that declared its directory.
//!   Over-staling is safe here (a `STALE` check is re-run); under-staling is
//!   the failure §8 exists to prevent.
//! - **The five non-code axes** ([`ImpactAxis`]) are edges no path expresses,
//!   so they are declared explicitly by the caller through
//!   [`ImpactGraph::declare`] and the graph is a constructor input of the
//!   registry ([`CheckRegistry::new`]) — that is what lets `stale_on` take a
//!   change and nothing else.
//! - **`ReleaseBundle`** is deliberately *not* an [`ImpactAxis`]: every
//!   [`CheckRecord`] already names the bundle it was verified under, so a new
//!   bundle invalidates every pass without any declaration
//!   ([`ChangeKind::ReleaseBundle`]). Gating it on the graph would let an
//!   undeclared check survive a rebuild, which is the 금지 *soak 후 rebuild하고
//!   같은 evidence 사용*.
//!
//! Missing non-code dependency declarations invalidate conservatively; an
//! explicitly declared empty set is distinct from missing metadata.
//! `DocOnly` is the one change that stales nothing, which is §8's own carve-out:
//! *문서 typo만 바꿨다고 execution soak stale로 만들지는 않음*.
//!
//! # SPEC_CONFLICT — the gate item codes
//!
//! §10, §11 and §14 are bullet lists in prose (*broker auth/read*, *KR E2E*,
//! *broker write still physically locked*), not contract strings. The codes on
//! [`LiveReadyDryItem`], [`ShadowCompleteItem`] and [`Platform100Item`] are a
//! mechanical `SCREAMING_SNAKE` of those bullets, in document order, one
//! variant per bullet — eleven, ten and twelve. Nothing is merged and nothing
//! is added, so a reader can put the enum next to the section and count.
//!
//! §10's twelfth line, *실 submit count 0*, is not a twelfth variant: it is an
//! invariant about the run rather than an item that can be checked off, so it
//! is a separate argument to [`GateReport::live_ready_dry`] and its own
//! [`LiveReadyDryFailure::RealSubmits`] failure. A dry gate that submitted a
//! real order did not "miss an item"; it did the one thing it exists to prove
//! it does not do.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};
use stock_domain::execution::BrokerErrorTaxonomyIdentity;

use crate::error::ReleaseError;
use crate::promotion::ReleaseBundleId;
use crate::supply_chain::{self, SupplyChainBinding, SupplyChainStatus};

pub mod verification;

/// Schema id of the §6 acceptance document.
///
/// Carried by the file name and by whatever writes it, not by a field: §6's
/// example document has exactly three keys, and adding a fourth would make the
/// document in the section unparseable by the code that claims to implement it.
pub const PLATFORM_ACCEPTANCE_SCHEMA_ID: &str = "platform_acceptance.v1";

// ── shared validators ────────────────────────────────────────────────────────

/// Rejects a blank or whitespace-only value.
///
/// The same rule `tape::non_blank` applies, re-stated for [`ReleaseError`] for
/// the reason `holdout` and `promotion` re-state it: those copies are
/// module-private and this module may not widen another module's surface. The
/// message is identical, so the copies cannot drift into different notions of
/// "blank".
fn non_blank(field: &str, value: String) -> Result<String, ReleaseError> {
    if value.trim().is_empty() {
        return Err(ReleaseError::invalid(field, "must not be blank"));
    }
    Ok(value)
}

/// Rejects anything that is not 64 lower-case hex characters — the shape every
/// sha256 in this system has, and the same rule `tape::sha256_hex`,
/// `trial::sha256_hex` and `stock_domain::package`'s `required_sha256_hex`
/// enforce.
fn sha256_hex(field: &str, value: String) -> Result<String, ReleaseError> {
    let looks_right = value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !looks_right {
        return Err(ReleaseError::invalid(
            field,
            "must be 64 lower-case hex characters",
        ));
    }
    Ok(value)
}

/// Rejects a negative instant.
fn instant(field: &str, value: i64) -> Result<i64, ReleaseError> {
    if value < 0 {
        return Err(ReleaseError::invalid(field, "must not be negative"));
    }
    Ok(value)
}

/// Re-validates a [`ReleaseBundleId`] with this module's error type.
///
/// `ReleaseBundleId::new` refuses exactly one thing — a blank value — and
/// reports it as a `TrialError`. The blank check runs here first, so the
/// mapped arm is unreachable rather than a swallowed refusal.
fn bundle_id(field: &str, value: String) -> Result<ReleaseBundleId, ReleaseError> {
    let value = non_blank(field, value)?;
    ReleaseBundleId::new(value).map_err(|_| ReleaseError::invalid(field, "must not be blank"))
}

/// Declares a validated string identifier: non-blank, `as_str`, `Display` and
/// transparent `Serialize`.
///
/// The same shape `holdout::holdout_id!` generates, with [`ReleaseError`] in
/// place of `TrialError`. The macro is local because `macro_rules!` in the
/// other modules is not exported.
macro_rules! release_id {
    ($(#[$meta:meta])* $name:ident, $field:literal) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            #[doc = concat!("Rejects a blank `", $field, "`.")]
            ///
            /// # Errors
            ///
            /// [`ReleaseError::InvalidField`] for an empty or whitespace-only
            /// value.
            pub fn new(value: impl Into<String>) -> Result<$name, ReleaseError> {
                Ok($name(non_blank($field, value.into())?))
            }

            /// The validated value.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl core::fmt::Display for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

release_id!(
    /// One row of §7's traceability registry, by its id (`P100.CONTRACT.001`).
    CheckId,
    "check_record.check_id"
);
release_id!(
    /// What requirement a check discharges (§7 `requirement_refs`).
    RequirementRef,
    "check_record.requirement_refs"
);
release_id!(
    /// A test that runs the check (§7 `test_ids`).
    TestId,
    "check_record.test_ids"
);
release_id!(
    /// Where the evidence for a check is recorded (§6 `evidence`, §7
    /// `evidence_refs`).
    ///
    /// A reference, not a copy: §6 stores paths into the evidence root, and
    /// copying a soak result into the registry would put a second, divergeable
    /// copy of it in a file nobody re-derives.
    EvidenceRef,
    "check_record.evidence_refs"
);
release_id!(
    /// Who owns a check (§7 `owner`).
    ///
    /// A person or a named job. "The system" is not an owner: the point of the
    /// field is that a `FAIL` has somebody to go back to.
    CheckOwner,
    "check_record.owner"
);
release_id!(
    /// The artifact a rollback checksums (§3 *old artifact 존재/checksum*).
    ArtifactName,
    "artifact_evidence.artifact"
);

// ── §1 release bundle ────────────────────────────────────────────────────────

/// The commit §1's manifest was built from.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SourceRef {
    git_tree: String,
    git_commit: String,
    dirty: bool,
}

impl SourceRef {
    /// The `git_tree` object id, as git printed it.
    pub fn git_tree(&self) -> &str {
        &self.git_tree
    }

    /// The `git_commit` object id, as git printed it.
    pub fn git_commit(&self) -> &str {
        &self.git_commit
    }

    /// Whether the working tree had uncommitted changes at build time.
    pub const fn is_dirty(&self) -> bool {
        self.dirty
    }
}

/// Untrusted on-the-wire shape of [`SourceRef`].
///
/// One struct serves both roles, as `replay::ReproCapsuleDraft` does: a
/// manifest read from JSON and one built in Rust go through the same literal
/// and the same validation, so the two paths cannot accept different documents.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceDraft {
    /// Tree object id.
    pub git_tree: String,
    /// Commit object id.
    pub git_commit: String,
    /// Whether the tree was dirty.
    pub dirty: bool,
}

impl TryFrom<SourceDraft> for SourceRef {
    type Error = ReleaseError;

    /// # Errors
    ///
    /// [`ReleaseError::InvalidField`] for a blank object id, or one that is not
    /// a Git object id: 40 lower-case hex (SHA-1, what this repository uses)
    /// or 64 lower-case hex (a SHA-256 repository), exactly as `git rev-parse`
    /// prints it (GPT-AUTO-CHECK B-0030 P1-1 — arbitrary text named no commit).
    fn try_from(draft: SourceDraft) -> Result<SourceRef, ReleaseError> {
        Ok(SourceRef {
            git_tree: git_object_id("release_bundle.source.git_tree", draft.git_tree)?,
            git_commit: git_object_id("release_bundle.source.git_commit", draft.git_commit)?,
            dirty: draft.dirty,
        })
    }
}

/// A Git object id as `git rev-parse` prints it.
fn git_object_id(field: &str, value: String) -> Result<String, ReleaseError> {
    let value = non_blank(field, value)?;
    let hex = value
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !hex || !(value.len() == 40 || value.len() == 64) {
        return Err(ReleaseError::invalid(
            field,
            "must be a Git object id: 40 or 64 lower-case hex characters",
        ));
    }
    Ok(value)
}

/// §1's `rust` block: the toolchain and the four digests it produced.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct RustArtifacts {
    toolchain: String,
    cargo_lock_sha256: String,
    stock_runtime_sha256: String,
    stock_execd_sha256: String,
    stock_surface_sha256: String,
}

impl RustArtifacts {
    /// Toolchain version string.
    pub fn toolchain(&self) -> &str {
        &self.toolchain
    }

    /// Digest of `Cargo.lock`.
    pub fn cargo_lock_sha256(&self) -> &str {
        &self.cargo_lock_sha256
    }

    /// Digest of the `stock-runtime` executable.
    pub fn stock_runtime_sha256(&self) -> &str {
        &self.stock_runtime_sha256
    }

    /// Digest of the `stock-execd` executable.
    pub fn stock_execd_sha256(&self) -> &str {
        &self.stock_execd_sha256
    }

    /// Digest of the `stock-surface` executable.
    pub fn stock_surface_sha256(&self) -> &str {
        &self.stock_surface_sha256
    }
}

/// Untrusted on-the-wire shape of [`RustArtifacts`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RustArtifactsDraft {
    /// Toolchain version string.
    pub toolchain: String,
    /// Digest of `Cargo.lock`.
    pub cargo_lock_sha256: String,
    /// Digest of the `stock-runtime` executable.
    pub stock_runtime_sha256: String,
    /// Digest of the `stock-execd` executable.
    pub stock_execd_sha256: String,
    /// Digest of the `stock-surface` executable.
    pub stock_surface_sha256: String,
}

impl TryFrom<RustArtifactsDraft> for RustArtifacts {
    type Error = ReleaseError;

    /// # Errors
    ///
    /// [`ReleaseError::InvalidField`] for a blank toolchain or any digest that
    /// is not 64 lower-case hex characters.
    fn try_from(draft: RustArtifactsDraft) -> Result<RustArtifacts, ReleaseError> {
        Ok(RustArtifacts {
            toolchain: non_blank("release_bundle.rust.toolchain", draft.toolchain)?,
            cargo_lock_sha256: sha256_hex(
                "release_bundle.rust.cargo_lock_sha256",
                draft.cargo_lock_sha256,
            )?,
            stock_runtime_sha256: sha256_hex(
                "release_bundle.rust.stock_runtime_sha256",
                draft.stock_runtime_sha256,
            )?,
            stock_execd_sha256: sha256_hex(
                "release_bundle.rust.stock_execd_sha256",
                draft.stock_execd_sha256,
            )?,
            stock_surface_sha256: sha256_hex(
                "release_bundle.rust.stock_surface_sha256",
                draft.stock_surface_sha256,
            )?,
        })
    }
}

/// §1's `python` block.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PythonArtifacts {
    version: String,
    uv_lock_sha256: String,
    stockcore_wheel_sha256: String,
}

impl PythonArtifacts {
    /// Interpreter version string.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Digest of `uv.lock`.
    pub fn uv_lock_sha256(&self) -> &str {
        &self.uv_lock_sha256
    }

    /// Digest of the `stockcore` wheel.
    pub fn stockcore_wheel_sha256(&self) -> &str {
        &self.stockcore_wheel_sha256
    }
}

/// Untrusted on-the-wire shape of [`PythonArtifacts`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PythonArtifactsDraft {
    /// Interpreter version string.
    pub version: String,
    /// Digest of `uv.lock`.
    pub uv_lock_sha256: String,
    /// Digest of the `stockcore` wheel.
    pub stockcore_wheel_sha256: String,
}

impl TryFrom<PythonArtifactsDraft> for PythonArtifacts {
    type Error = ReleaseError;

    /// # Errors
    ///
    /// [`ReleaseError::InvalidField`] for a blank version or a malformed digest.
    fn try_from(draft: PythonArtifactsDraft) -> Result<PythonArtifacts, ReleaseError> {
        Ok(PythonArtifacts {
            version: non_blank("release_bundle.python.version", draft.version)?,
            uv_lock_sha256: sha256_hex(
                "release_bundle.python.uv_lock_sha256",
                draft.uv_lock_sha256,
            )?,
            stockcore_wheel_sha256: sha256_hex(
                "release_bundle.python.stockcore_wheel_sha256",
                draft.stockcore_wheel_sha256,
            )?,
        })
    }
}

/// §1's `ui` block.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct UiArtifacts {
    pnpm_lock_sha256: String,
    asset_manifest_sha256: String,
}

impl UiArtifacts {
    /// Digest of `pnpm-lock.yaml`.
    pub fn pnpm_lock_sha256(&self) -> &str {
        &self.pnpm_lock_sha256
    }

    /// Digest of the built asset manifest.
    pub fn asset_manifest_sha256(&self) -> &str {
        &self.asset_manifest_sha256
    }
}

/// Untrusted on-the-wire shape of [`UiArtifacts`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiArtifactsDraft {
    /// Digest of `pnpm-lock.yaml`.
    pub pnpm_lock_sha256: String,
    /// Digest of the built asset manifest.
    pub asset_manifest_sha256: String,
}

impl TryFrom<UiArtifactsDraft> for UiArtifacts {
    type Error = ReleaseError;

    /// # Errors
    ///
    /// [`ReleaseError::InvalidField`] for a malformed digest.
    fn try_from(draft: UiArtifactsDraft) -> Result<UiArtifacts, ReleaseError> {
        Ok(UiArtifacts {
            pnpm_lock_sha256: sha256_hex(
                "release_bundle.ui.pnpm_lock_sha256",
                draft.pnpm_lock_sha256,
            )?,
            asset_manifest_sha256: sha256_hex(
                "release_bundle.ui.asset_manifest_sha256",
                draft.asset_manifest_sha256,
            )?,
        })
    }
}

/// §1's `schemas` block — the three contract digests a build is bound to.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SchemaHashes {
    semantic_abi_sha256: String,
    strategy_package_schema_sha256: String,
    proto_sha256: String,
}

impl SchemaHashes {
    /// Digest of the semantic ABI.
    pub fn semantic_abi_sha256(&self) -> &str {
        &self.semantic_abi_sha256
    }

    /// Digest of the strategy package schema.
    pub fn strategy_package_schema_sha256(&self) -> &str {
        &self.strategy_package_schema_sha256
    }

    /// Digest of the protobuf contract.
    pub fn proto_sha256(&self) -> &str {
        &self.proto_sha256
    }
}

/// Untrusted on-the-wire shape of [`SchemaHashes`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchemaHashesDraft {
    /// Digest of the semantic ABI.
    pub semantic_abi_sha256: String,
    /// Digest of the strategy package schema.
    pub strategy_package_schema_sha256: String,
    /// Digest of the protobuf contract.
    pub proto_sha256: String,
}

impl TryFrom<SchemaHashesDraft> for SchemaHashes {
    type Error = ReleaseError;

    /// # Errors
    ///
    /// [`ReleaseError::InvalidField`] for a malformed digest.
    fn try_from(draft: SchemaHashesDraft) -> Result<SchemaHashes, ReleaseError> {
        Ok(SchemaHashes {
            semantic_abi_sha256: sha256_hex(
                "release_bundle.schemas.semantic_abi_sha256",
                draft.semantic_abi_sha256,
            )?,
            strategy_package_schema_sha256: sha256_hex(
                "release_bundle.schemas.strategy_package_schema_sha256",
                draft.strategy_package_schema_sha256,
            )?,
            proto_sha256: sha256_hex("release_bundle.schemas.proto_sha256", draft.proto_sha256)?,
        })
    }
}

/// §1's manifest: what "this build" means, in full.
///
/// Fields are private and [`TryFrom<ReleaseBundleDraft>`] is the only
/// construction path, so a bundle in hand is a bundle whose every digest has
/// the shape of a digest. What that buys is [`ReleaseBundle::promotable`]: the
/// one question §1 asks of a manifest is whether it may be promoted, and the
/// answer is a refusal type rather than a boolean so the reason travels with
/// it.
///
/// §1's `built_at` is [`ReleaseBundle::built_at_ns`] here — an `i64`
/// nanosecond argument supplied by the builder, for the purity reason the
/// module doc gives.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ReleaseBundle {
    release_bundle_id: ReleaseBundleId,
    source: SourceRef,
    rust: RustArtifacts,
    python: PythonArtifacts,
    ui: UiArtifacts,
    schemas: SchemaHashes,
    broker_error_taxonomy_identity: BrokerErrorTaxonomyIdentity,
    supply_chain: Option<SupplyChainBinding>,
    #[serde(skip)]
    supply_chain_verified: bool,
    package_set_hash: String,
    config_schema_hash: String,
    built_at_ns: i64,
    target: String,
}

/// SHA-256 of the complete material manifest, independent of its display label.
///
/// The v3 encoding adds supply-chain content identity and summary to v2.
/// It is domain-separated, with each field prefixed by its byte
/// length as a big-endian u64. Fields follow manifest declaration order, omit
/// only `release_bundle_id`, and encode strings as UTF-8, dirty as one 0/1 byte,
/// and the build instant as a big-endian i64. It has no delimiter ambiguities,
/// JSON ordering dependence, platform-native integers or caller-chosen labels.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(transparent)]
pub struct ReleaseBundleIdentity(String);

impl ReleaseBundleIdentity {
    /// Restores a digest recorded with evidence; ownership is checked against
    /// [`ReleaseBundle::identity`], not established by parsing alone.
    ///
    /// # Errors
    ///
    /// [`ReleaseError::InvalidField`] for anything but 64 lower-case hex digits.
    pub fn new(value: impl Into<String>) -> Result<Self, ReleaseError> {
        Ok(Self(sha256_hex("release_bundle_identity", value.into())?))
    }

    /// The canonical lower-case SHA-256 digest.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Untrusted on-the-wire shape of [`ReleaseBundle`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseBundleDraft {
    /// §1 `release_bundle_id`.
    pub release_bundle_id: String,
    /// §1 `source`.
    pub source: SourceDraft,
    /// §1 `rust`.
    pub rust: RustArtifactsDraft,
    /// §1 `python`.
    pub python: PythonArtifactsDraft,
    /// §1 `ui`.
    pub ui: UiArtifactsDraft,
    /// §1 `schemas`.
    pub schemas: SchemaHashesDraft,
    /// IN-0058 identity supplied by the execution kernel, validated as a neutral
    /// [`BrokerErrorTaxonomyIdentity`] contract without recomputing its semantics.
    /// Required even when reading older manifests; missing identity fails closed.
    pub broker_error_taxonomy_identity: String,
    /// IN-0048 immutable evidence identity. Older/missing evidence remains
    /// representable for audit, but can never be promoted.
    pub supply_chain: Option<SupplyChainBinding>,
    /// §1 `package_set_hash`.
    pub package_set_hash: String,
    /// §1 `config_schema_hash`.
    pub config_schema_hash: String,
    /// §1 `built_at`, in epoch nanoseconds.
    pub built_at_ns: i64,
    /// §1 `target` triple.
    pub target: String,
}

impl TryFrom<ReleaseBundleDraft> for ReleaseBundle {
    type Error = ReleaseError;

    /// # Errors
    ///
    /// [`ReleaseError::InvalidField`] for a blank id or target, any of the
    /// digests that is not 64 lower-case hex characters, a malformed broker-error
    /// taxonomy identity, or a negative
    /// `built_at_ns`. A dirty tree is **not** refused here — a dirty build is a
    /// real build that may be described, tested and archived; what it may not
    /// be is promoted ([`ReleaseBundle::promotable`]).
    fn try_from(draft: ReleaseBundleDraft) -> Result<ReleaseBundle, ReleaseError> {
        if let Some(binding) = &draft.supply_chain
            && !supply_chain::valid_digest(&binding.sha256)
        {
            return Err(ReleaseError::invalid(
                "release_bundle.supply_chain",
                "invalid SHA-256",
            ));
        }
        Ok(ReleaseBundle {
            release_bundle_id: bundle_id(
                "release_bundle.release_bundle_id",
                draft.release_bundle_id,
            )?,
            source: SourceRef::try_from(draft.source)?,
            rust: RustArtifacts::try_from(draft.rust)?,
            python: PythonArtifacts::try_from(draft.python)?,
            ui: UiArtifacts::try_from(draft.ui)?,
            schemas: SchemaHashes::try_from(draft.schemas)?,
            supply_chain: draft.supply_chain,
            supply_chain_verified: false,
            broker_error_taxonomy_identity: BrokerErrorTaxonomyIdentity::new(
                draft.broker_error_taxonomy_identity,
            )
            .map_err(|err| {
                ReleaseError::invalid(
                    "release_bundle.broker_error_taxonomy_identity",
                    &err.to_string(),
                )
            })?,
            package_set_hash: sha256_hex(
                "release_bundle.package_set_hash",
                draft.package_set_hash,
            )?,
            config_schema_hash: sha256_hex(
                "release_bundle.config_schema_hash",
                draft.config_schema_hash,
            )?,
            built_at_ns: instant("release_bundle.built_at_ns", draft.built_at_ns)?,
            target: non_blank("release_bundle.target", draft.target)?,
        })
    }
}

impl ReleaseBundle {
    /// §1 `release_bundle_id`, for display/reference only.
    pub const fn release_bundle_id(&self) -> &ReleaseBundleId {
        &self.release_bundle_id
    }

    /// Deterministic evidence identity of every material manifest field.
    pub fn identity(&self) -> ReleaseBundleIdentity {
        // Exhaustive patterns deliberately make adding a manifest field a
        // compile error here until its identity encoding is considered.
        let Self {
            release_bundle_id: _,
            source:
                SourceRef {
                    git_tree,
                    git_commit,
                    dirty,
                },
            rust:
                RustArtifacts {
                    toolchain,
                    cargo_lock_sha256,
                    stock_runtime_sha256,
                    stock_execd_sha256,
                    stock_surface_sha256,
                },
            python:
                PythonArtifacts {
                    version,
                    uv_lock_sha256,
                    stockcore_wheel_sha256,
                },
            ui:
                UiArtifacts {
                    pnpm_lock_sha256,
                    asset_manifest_sha256,
                },
            schemas:
                SchemaHashes {
                    semantic_abi_sha256,
                    strategy_package_schema_sha256,
                    proto_sha256,
                },
            package_set_hash,
            config_schema_hash,
            built_at_ns,
            target,
            broker_error_taxonomy_identity,
            supply_chain,
            supply_chain_verified: _,
        } = self;
        let dirty = [u8::from(*dirty)];
        let built_at_ns = built_at_ns.to_be_bytes();
        let (supply_sha, supply_status, component_count, vulnerability_count) = match supply_chain {
            Some(binding) => (
                binding.sha256.as_str(),
                binding.summary.status.code(),
                binding.summary.component_count,
                binding.summary.vulnerability_count,
            ),
            None => ("", "NOT_VERIFIED", 0, 0),
        };
        let component_count = component_count.to_be_bytes();
        let vulnerability_count = vulnerability_count.to_be_bytes();
        let fields: [&[u8]; 25] = [
            git_tree.as_bytes(),
            git_commit.as_bytes(),
            &dirty,
            toolchain.as_bytes(),
            cargo_lock_sha256.as_bytes(),
            stock_runtime_sha256.as_bytes(),
            stock_execd_sha256.as_bytes(),
            stock_surface_sha256.as_bytes(),
            version.as_bytes(),
            uv_lock_sha256.as_bytes(),
            stockcore_wheel_sha256.as_bytes(),
            pnpm_lock_sha256.as_bytes(),
            asset_manifest_sha256.as_bytes(),
            semantic_abi_sha256.as_bytes(),
            strategy_package_schema_sha256.as_bytes(),
            proto_sha256.as_bytes(),
            broker_error_taxonomy_identity.as_str().as_bytes(),
            supply_sha.as_bytes(),
            supply_status.as_bytes(),
            &component_count,
            &vulnerability_count,
            package_set_hash.as_bytes(),
            config_schema_hash.as_bytes(),
            &built_at_ns,
            target.as_bytes(),
        ];
        let mut hash = Sha256::new();
        hash.update(b"stock-runtime.release-bundle.v3\0");
        for field in fields {
            hash.update((field.len() as u64).to_be_bytes());
            hash.update(field);
        }
        ReleaseBundleIdentity(hex::encode(hash.finalize()))
    }

    /// §1 `source`.
    pub const fn source(&self) -> &SourceRef {
        &self.source
    }

    /// §1 `rust`.
    pub const fn rust(&self) -> &RustArtifacts {
        &self.rust
    }

    /// §1 `python`.
    pub const fn python(&self) -> &PythonArtifacts {
        &self.python
    }

    /// §1 `ui`.
    pub const fn ui(&self) -> &UiArtifacts {
        &self.ui
    }

    /// §1 `schemas`.
    pub const fn schemas(&self) -> &SchemaHashes {
        &self.schemas
    }

    /// IN-0058 broker-error contract bound to this release's evidence.
    pub const fn broker_error_taxonomy_identity(&self) -> &BrokerErrorTaxonomyIdentity {
        &self.broker_error_taxonomy_identity
    }

    /// §1 `package_set_hash`.
    pub fn package_set_hash(&self) -> &str {
        &self.package_set_hash
    }

    /// §1 `config_schema_hash`.
    pub fn config_schema_hash(&self) -> &str {
        &self.config_schema_hash
    }

    /// §1 `built_at`, in epoch nanoseconds.
    pub const fn built_at_ns(&self) -> i64 {
        self.built_at_ns
    }

    /// §1 `target` triple.
    pub fn target(&self) -> &str {
        &self.target
    }

    /// Whether the tree was dirty at build time.
    pub const fn is_dirty(&self) -> bool {
        self.source.dirty
    }

    /// Verify the versioned artifact and every referenced object's bytes.
    /// The host resolves SHA-256 addresses; this pure kernel performs no I/O.
    /// A failed attempt clears any previous verification.
    ///
    /// # Errors
    /// Missing, tampered, foreign, malformed evidence or a forged summary.
    pub fn verify_supply_chain<'a>(
        &mut self,
        artifact: &[u8],
        resolve: impl Fn(&str) -> Option<&'a [u8]>,
    ) -> Result<(), ReleaseError> {
        self.supply_chain_verified = false;
        let binding = self
            .supply_chain
            .as_ref()
            .ok_or(ReleaseError::SupplyChainNotVerified)?;
        supply_chain::verify(self, binding, artifact, resolve)?;
        self.supply_chain_verified = true;
        Ok(())
    }

    /// Immutable evidence identity and summary; verification is process-local.
    pub const fn supply_chain(&self) -> Option<&SupplyChainBinding> {
        self.supply_chain.as_ref()
    }

    /// Clean build and complete, vulnerability-free IN-0048 evidence are required.
    ///
    /// # Errors
    ///
    /// [`ReleaseError::DirtyBuild`] when the manifest records a dirty tree.
    /// Missing evidence is NOT_VERIFIED; vulnerability results block promotion.
    pub fn promotable(&self) -> Result<(), ReleaseError> {
        if self.source.dirty {
            return Err(ReleaseError::DirtyBuild {
                release_bundle_id: self.release_bundle_id.as_str().to_string(),
            });
        }
        let binding = self
            .supply_chain
            .as_ref()
            .ok_or(ReleaseError::SupplyChainNotVerified)?;
        if !self.supply_chain_verified {
            return Err(ReleaseError::SupplyChainNotVerified);
        }
        if binding.summary.status == SupplyChainStatus::Blocked {
            return Err(ReleaseError::SupplyChainVulnerabilities {
                count: binding.summary.vulnerability_count,
            });
        }
        if binding.summary.status != SupplyChainStatus::Verified {
            return Err(ReleaseError::SupplyChainNotVerified);
        }
        Ok(())
    }
}

// ── §3 rollback ──────────────────────────────────────────────────────────────

/// Which deployment set is active (§2 `revision`).
///
/// §2's CAS activation is out of scope for this module; the revision is here
/// because §3's rollback input is *previous deployment revision*. A number
/// rather than a name, because §2 compares it (`expected_revision ==
/// current_revision`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct DeploymentRevision(u64);

impl DeploymentRevision {
    /// Wraps a revision number.
    pub const fn new(revision: u64) -> DeploymentRevision {
        DeploymentRevision(revision)
    }

    /// The revision number.
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl core::fmt::Display for DeploymentRevision {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// §3's procedure, one variant per line, in the order it is written.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
pub enum RollbackStep {
    /// *new risk drain* — stop authorizing new risk before anything moves.
    #[serde(rename = "NEW_RISK_DRAIN")]
    NewRiskDrain,
    /// *compatibility/reconcile* — the old set still understands live state.
    #[serde(rename = "COMPATIBILITY_RECONCILE")]
    CompatibilityReconcile,
    /// *old artifact 존재/checksum* — the bytes to go back to are there and are
    /// the recorded bytes.
    #[serde(rename = "ARTIFACT_CHECKSUM")]
    ArtifactChecksum,
    /// *active pointer swap*.
    #[serde(rename = "ACTIVE_POINTER_SWAP")]
    ActivePointerSwap,
    /// *service restart if required*.
    #[serde(rename = "SERVICE_RESTART_IF_REQUIRED")]
    ServiceRestartIfRequired,
    /// *broker reconcile* — the broker's truth is re-read under the old set.
    #[serde(rename = "BROKER_RECONCILE")]
    BrokerReconcile,
    /// *Ready*.
    #[serde(rename = "READY")]
    Ready,
}

/// §3's procedure in order. Fixed: a rollback that reorders these is a
/// different procedure.
pub const ROLLBACK_STEPS: [RollbackStep; 7] = [
    RollbackStep::NewRiskDrain,
    RollbackStep::CompatibilityReconcile,
    RollbackStep::ArtifactChecksum,
    RollbackStep::ActivePointerSwap,
    RollbackStep::ServiceRestartIfRequired,
    RollbackStep::BrokerReconcile,
    RollbackStep::Ready,
];

impl RollbackStep {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            RollbackStep::NewRiskDrain => "NEW_RISK_DRAIN",
            RollbackStep::CompatibilityReconcile => "COMPATIBILITY_RECONCILE",
            RollbackStep::ArtifactChecksum => "ARTIFACT_CHECKSUM",
            RollbackStep::ActivePointerSwap => "ACTIVE_POINTER_SWAP",
            RollbackStep::ServiceRestartIfRequired => "SERVICE_RESTART_IF_REQUIRED",
            RollbackStep::BrokerReconcile => "BROKER_RECONCILE",
            RollbackStep::Ready => "READY",
        }
    }

    /// Parses a contract string.
    ///
    /// # Errors
    ///
    /// [`ReleaseError::UnknownCode`] for anything else.
    pub fn from_code(code: &str) -> Result<RollbackStep, ReleaseError> {
        ROLLBACK_STEPS
            .into_iter()
            .find(|step| step.code() == code)
            .ok_or_else(|| ReleaseError::UnknownCode(code.to_string()))
    }
}

impl core::fmt::Display for RollbackStep {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// What [`RollbackStep::ArtifactChecksum`] has to be handed: the artifact, the
/// bundle it belongs to, and the two digests that must agree.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ArtifactEvidence {
    artifact: ArtifactName,
    release_bundle_id: ReleaseBundleId,
    expected_sha256: String,
    observed_sha256: String,
}

impl ArtifactEvidence {
    /// Records one artifact's expected and observed digest.
    ///
    /// # Errors
    ///
    /// [`ReleaseError::InvalidField`] when either digest is not 64 lower-case
    /// hex characters. The two are **not** compared here — an artifact whose
    /// bytes changed is a fact worth constructing and reporting; what it may
    /// not do is let the rollback continue ([`RollbackPlan::complete`]).
    pub fn new(
        artifact: ArtifactName,
        release_bundle_id: ReleaseBundleId,
        expected_sha256: impl Into<String>,
        observed_sha256: impl Into<String>,
    ) -> Result<ArtifactEvidence, ReleaseError> {
        Ok(ArtifactEvidence {
            artifact,
            release_bundle_id,
            expected_sha256: sha256_hex(
                "artifact_evidence.expected_sha256",
                expected_sha256.into(),
            )?,
            observed_sha256: sha256_hex(
                "artifact_evidence.observed_sha256",
                observed_sha256.into(),
            )?,
        })
    }

    /// Which artifact was checked.
    pub const fn artifact(&self) -> &ArtifactName {
        &self.artifact
    }

    /// Which release bundle the artifact belongs to.
    pub const fn release_bundle_id(&self) -> &ReleaseBundleId {
        &self.release_bundle_id
    }

    /// The digest the previous deployment recorded.
    pub fn expected_sha256(&self) -> &str {
        &self.expected_sha256
    }

    /// The digest observed on disk.
    pub fn observed_sha256(&self) -> &str {
        &self.observed_sha256
    }

    /// Whether the two digests agree.
    pub fn matches(&self) -> bool {
        self.expected_sha256 == self.observed_sha256
    }
}

/// One §3 step, carrying the evidence that step needs.
///
/// The evidence rides on the step rather than sitting in an `Option` argument
/// so that the one step §3 gives a precondition to —
/// [`RollbackStep::ArtifactChecksum`] — cannot be completed without it, and the
/// six that have none cannot be handed evidence that would go unchecked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RollbackAction {
    /// Stop authorizing new risk.
    NewRiskDrain,
    /// Compatibility and reconcile pass under the old set.
    CompatibilityReconcile,
    /// The old artifact exists and checksums (§3).
    ArtifactChecksum(ArtifactEvidence),
    /// Swap the active pointer.
    ActivePointerSwap,
    /// Restart the services that need it.
    ServiceRestartIfRequired,
    /// Re-read the broker's truth.
    BrokerReconcile,
    /// Ready.
    Ready,
}

impl RollbackAction {
    /// Which step this action completes.
    pub const fn step(&self) -> RollbackStep {
        match self {
            RollbackAction::NewRiskDrain => RollbackStep::NewRiskDrain,
            RollbackAction::CompatibilityReconcile => RollbackStep::CompatibilityReconcile,
            RollbackAction::ArtifactChecksum(_) => RollbackStep::ArtifactChecksum,
            RollbackAction::ActivePointerSwap => RollbackStep::ActivePointerSwap,
            RollbackAction::ServiceRestartIfRequired => RollbackStep::ServiceRestartIfRequired,
            RollbackAction::BrokerReconcile => RollbackStep::BrokerReconcile,
            RollbackAction::Ready => RollbackStep::Ready,
        }
    }
}

/// How far along §3's sequence a rollback is.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RollbackProgress {
    /// The step just completed.
    pub completed: RollbackStep,
    /// The next step, or `None` once `READY` is reached.
    pub next: Option<RollbackStep>,
    /// How many steps remain after this one.
    pub remaining: usize,
}

/// §3's rollback: restore the previous deployment, in a fixed order, from the
/// artifact that deployment shipped.
///
/// Two refusals carry the section's two rules:
///
/// - Order. [`RollbackPlan::complete`] compares the attempted step against the
///   one step that is next, so skipping ahead, repeating a finished step and
///   continuing after `READY` are the same [`ReleaseError::RollbackOrder`].
///   There is no skip, no redo and no back.
/// - Identity. [`RollbackStep::ArtifactChecksum`] must be handed evidence for
///   the **previous bundle's** artifact; anything else is
///   [`ReleaseError::ForeignBundle`]. That is §3's *새 build를 만들어
///   "rollback"하지 않는다* made mechanical: a freshly built artifact has a new
///   `release_bundle_id`, and a new `release_bundle_id` cannot be rolled back
///   *to*.
///
/// Every refusal leaves the plan byte-identical.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RollbackPlan {
    previous_revision: DeploymentRevision,
    previous_release_bundle_id: ReleaseBundleId,
    completed: usize,
    verified_artifacts: Vec<ArtifactEvidence>,
}

impl RollbackPlan {
    /// A rollback to `previous_revision`, which shipped
    /// `previous_release_bundle_id`, with nothing completed yet.
    pub const fn new(
        previous_revision: DeploymentRevision,
        previous_release_bundle_id: ReleaseBundleId,
    ) -> RollbackPlan {
        RollbackPlan {
            previous_revision,
            previous_release_bundle_id,
            completed: 0,
            verified_artifacts: Vec::new(),
        }
    }

    /// The revision being restored.
    pub const fn previous_revision(&self) -> DeploymentRevision {
        self.previous_revision
    }

    /// The bundle that revision shipped — the only bundle this plan will
    /// checksum.
    pub const fn previous_release_bundle_id(&self) -> &ReleaseBundleId {
        &self.previous_release_bundle_id
    }

    /// Every step of the sequence, in order.
    pub const fn steps(&self) -> &'static [RollbackStep] {
        &ROLLBACK_STEPS
    }

    /// Steps completed so far, in order.
    pub fn completed_steps(&self) -> &'static [RollbackStep] {
        &ROLLBACK_STEPS[..self.completed]
    }

    /// Steps not yet completed, in order.
    pub fn remaining_steps(&self) -> &'static [RollbackStep] {
        &ROLLBACK_STEPS[self.completed..]
    }

    /// The step that must be completed next, or `None` once finished.
    pub fn next_step(&self) -> Option<RollbackStep> {
        ROLLBACK_STEPS.get(self.completed).copied()
    }

    /// Whether the sequence reached `READY`.
    pub const fn is_ready(&self) -> bool {
        self.completed == ROLLBACK_STEPS.len()
    }

    /// The artifact evidence this rollback accepted, in the order it arrived.
    pub fn verified_artifacts(&self) -> &[ArtifactEvidence] {
        &self.verified_artifacts
    }

    /// Completes the next step.
    ///
    /// # Errors
    ///
    /// [`ReleaseError::RollbackOrder`] when `action` is not the next step —
    /// which covers skipping ahead, repeating a completed step and completing
    /// anything after `READY` (`expected` is then `"NONE"`);
    /// [`ReleaseError::ForeignBundle`] when the checksum step is handed an
    /// artifact from another release bundle;
    /// [`ReleaseError::ChecksumMismatch`] when the expected and observed
    /// digests differ. The plan is unchanged in every case.
    pub fn complete(&mut self, action: RollbackAction) -> Result<RollbackProgress, ReleaseError> {
        let attempted = action.step();
        let Some(expected) = self.next_step() else {
            return Err(ReleaseError::RollbackOrder {
                expected: "NONE",
                attempted: attempted.code(),
            });
        };
        if attempted != expected {
            return Err(ReleaseError::RollbackOrder {
                expected: expected.code(),
                attempted: attempted.code(),
            });
        }
        if let RollbackAction::ArtifactChecksum(evidence) = &action {
            if evidence.release_bundle_id != self.previous_release_bundle_id {
                return Err(ReleaseError::ForeignBundle {
                    previous: self.previous_release_bundle_id.as_str().to_string(),
                    attempted: evidence.release_bundle_id.as_str().to_string(),
                });
            }
            if !evidence.matches() {
                return Err(ReleaseError::ChecksumMismatch {
                    artifact: evidence.artifact.as_str().to_string(),
                    expected: evidence.expected_sha256.clone(),
                    observed: evidence.observed_sha256.clone(),
                });
            }
        }
        if let RollbackAction::ArtifactChecksum(evidence) = action {
            self.verified_artifacts.push(evidence);
        }
        self.completed += 1;
        Ok(RollbackProgress {
            completed: attempted,
            next: self.next_step(),
            remaining: ROLLBACK_STEPS.len() - self.completed,
        })
    }
}

// ── §7 traceability registry ─────────────────────────────────────────────────

/// §5's three outcomes plus §8's fourth.
///
/// `NOT_RUN != PASS` is §5's own line and `STALE` is §8's: a check that passed
/// against code that has since changed is not a check that passed. Both are
/// separate variants rather than an absent row, because *why* a check is not a
/// pass is what a reader needs.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
pub enum CheckStatus {
    /// Ran, and the evidence is here.
    #[serde(rename = "PASS")]
    Pass,
    /// Ran, and did not pass.
    #[serde(rename = "FAIL")]
    Fail,
    /// Has not run. Never a pass.
    #[serde(rename = "NOT_RUN")]
    NotRun,
    /// Passed once, against something that has since changed (§8). Never a
    /// pass.
    #[serde(rename = "STALE")]
    Stale,
}

impl CheckStatus {
    /// Every status, in declaration order.
    pub const ALL: [CheckStatus; 4] = [
        CheckStatus::Pass,
        CheckStatus::Fail,
        CheckStatus::NotRun,
        CheckStatus::Stale,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            CheckStatus::Pass => "PASS",
            CheckStatus::Fail => "FAIL",
            CheckStatus::NotRun => "NOT_RUN",
            CheckStatus::Stale => "STALE",
        }
    }

    /// Parses a contract string.
    ///
    /// # Errors
    ///
    /// [`ReleaseError::UnknownCode`] for anything else.
    pub fn from_code(code: &str) -> Result<CheckStatus, ReleaseError> {
        CheckStatus::ALL
            .into_iter()
            .find(|status| status.code() == code)
            .ok_or_else(|| ReleaseError::UnknownCode(code.to_string()))
    }

    /// Whether this status counts as a pass. Exactly one of the four does.
    pub const fn is_pass(self) -> bool {
        matches!(self, CheckStatus::Pass)
    }
}

impl core::fmt::Display for CheckStatus {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// §9's eleven acceptance groups, by their ladder number.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
pub enum LadderStage {
    /// 10 Contract.
    #[serde(rename = "10_CONTRACT")]
    Contract,
    /// 20 Kernel.
    #[serde(rename = "20_KERNEL")]
    Kernel,
    /// 30 Strategy.
    #[serde(rename = "30_STRATEGY")]
    Strategy,
    /// 40 Lifecycle.
    #[serde(rename = "40_LIFECYCLE")]
    Lifecycle,
    /// 50 Data.
    #[serde(rename = "50_DATA")]
    Data,
    /// 60 Human/Ops.
    #[serde(rename = "60_HUMAN_OPS")]
    HumanOps,
    /// 70 Validation.
    #[serde(rename = "70_VALIDATION")]
    Validation,
    /// 80 Shadow.
    #[serde(rename = "80_SHADOW")]
    Shadow,
    /// 90 Fault/Soak.
    #[serde(rename = "90_FAULT_SOAK")]
    FaultSoak,
    /// 95 Legacy/Release.
    #[serde(rename = "95_LEGACY_RELEASE")]
    LegacyRelease,
    /// 100 Composite.
    #[serde(rename = "100_COMPOSITE")]
    Composite,
}

impl LadderStage {
    /// Every stage, in ladder order.
    pub const ALL: [LadderStage; 11] = [
        LadderStage::Contract,
        LadderStage::Kernel,
        LadderStage::Strategy,
        LadderStage::Lifecycle,
        LadderStage::Data,
        LadderStage::HumanOps,
        LadderStage::Validation,
        LadderStage::Shadow,
        LadderStage::FaultSoak,
        LadderStage::LegacyRelease,
        LadderStage::Composite,
    ];

    /// The ladder number §9 names the group by.
    pub const fn number(self) -> u16 {
        match self {
            LadderStage::Contract => 10,
            LadderStage::Kernel => 20,
            LadderStage::Strategy => 30,
            LadderStage::Lifecycle => 40,
            LadderStage::Data => 50,
            LadderStage::HumanOps => 60,
            LadderStage::Validation => 70,
            LadderStage::Shadow => 80,
            LadderStage::FaultSoak => 90,
            LadderStage::LegacyRelease => 95,
            LadderStage::Composite => 100,
        }
    }

    /// Stable contract string: the ladder number and the group's name.
    pub const fn code(self) -> &'static str {
        match self {
            LadderStage::Contract => "10_CONTRACT",
            LadderStage::Kernel => "20_KERNEL",
            LadderStage::Strategy => "30_STRATEGY",
            LadderStage::Lifecycle => "40_LIFECYCLE",
            LadderStage::Data => "50_DATA",
            LadderStage::HumanOps => "60_HUMAN_OPS",
            LadderStage::Validation => "70_VALIDATION",
            LadderStage::Shadow => "80_SHADOW",
            LadderStage::FaultSoak => "90_FAULT_SOAK",
            LadderStage::LegacyRelease => "95_LEGACY_RELEASE",
            LadderStage::Composite => "100_COMPOSITE",
        }
    }

    /// Parses a contract string.
    ///
    /// # Errors
    ///
    /// [`ReleaseError::UnknownCode`] for anything else.
    pub fn from_code(code: &str) -> Result<LadderStage, ReleaseError> {
        LadderStage::ALL
            .into_iter()
            .find(|stage| stage.code() == code)
            .ok_or_else(|| ReleaseError::UnknownCode(code.to_string()))
    }
}

impl core::fmt::Display for LadderStage {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// A source path a check is bound to (§7 `implementation_paths`).
///
/// Separators are normalised to `/` at construction so a path recorded on
/// Windows and the same path recorded in CI compare equal — without that,
/// §8's staleness would silently miss on one of the two platforms.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct ImplementationPath(String);

impl ImplementationPath {
    /// Rejects a blank path and normalises separators to `/`.
    ///
    /// # Errors
    ///
    /// [`ReleaseError::InvalidField`] for an empty or whitespace-only value.
    pub fn new(value: impl Into<String>) -> Result<ImplementationPath, ReleaseError> {
        let value = non_blank("check_record.implementation_paths", value.into())?;
        let value = value.replace('\\', "/");
        if value.starts_with('/') || value.contains(':') {
            return Err(ReleaseError::invalid(
                "check_record.implementation_paths",
                "must be repository-relative",
            ));
        }
        let mut components = Vec::new();
        for component in value.split('/') {
            match component {
                "" | "." => {}
                ".." => {
                    return Err(ReleaseError::invalid(
                        "check_record.implementation_paths",
                        "parent traversal is not allowed",
                    ));
                }
                component => components.push(component),
            }
        }
        let canonical = non_blank("check_record.implementation_paths", components.join("/"))?;
        Ok(ImplementationPath(canonical))
    }

    /// The normalised path.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether a change to `changed` touches this declared path.
    ///
    /// True when the two are equal, when `changed` is a directory containing
    /// this path, **and** when this path is a directory containing `changed`.
    /// Both directions on purpose: a row that declared a directory must go
    /// stale when a file inside it changes, and a row that declared a file must
    /// go stale when its whole directory is rewritten.
    pub fn touched_by(&self, changed: &ImplementationPath) -> bool {
        contains_path(&self.0, &changed.0) || contains_path(&changed.0, &self.0)
    }
}

impl core::fmt::Display for ImplementationPath {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Whether `outer` is `inner` or a directory prefix of it.
fn contains_path(outer: &str, inner: &str) -> bool {
    // ASCII case is folded: a Windows producer may report `Rust/Stock-Host/...`
    // for the file Git calls `rust/stock-host/...` (GPT-AUTO-CHECK B-0030 P2).
    // Folding can only reach more checks, never fewer — the stale direction.
    let (outer, inner) = (outer.to_ascii_lowercase(), inner.to_ascii_lowercase());
    if outer == inner {
        return true;
    }
    match inner.strip_prefix(outer.as_str()) {
        Some(rest) => outer.ends_with('/') || rest.starts_with('/'),
        None => false,
    }
}

/// §7's traceability row, plus the `required` flag §6 needs (see the module's
/// first `SPEC_CONFLICT`).
///
/// Fields are private and [`TryFrom<CheckRecordDraft>`] is the only
/// construction path. One invariant is enforced beyond the field shapes: a
/// [`CheckStatus::Pass`] must carry at least one [`EvidenceRef`]. A pass with
/// no evidence is the 금지 list's first line — *사람이 문서 읽고 "대충 다 됨"
/// 선언* — written into a file.
///
/// `requirement_refs` must be non-empty for the same reason §14 asks for
/// *traceability complete*: a check that discharges no stated requirement
/// cannot be traced to anything, and a registry full of them would report
/// completeness it does not have.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct CheckRecord {
    check_id: CheckId,
    requirement_refs: Vec<RequirementRef>,
    ladder_stage: LadderStage,
    implementation_paths: Vec<ImplementationPath>,
    test_ids: Vec<TestId>,
    evidence_refs: Vec<EvidenceRef>,
    release_bundle_id: ReleaseBundleId,
    release_bundle_identity: ReleaseBundleIdentity,
    status: CheckStatus,
    owner: CheckOwner,
    last_verified_at_ns: i64,
    required: bool,
}

/// Untrusted on-the-wire shape of [`CheckRecord`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct CheckRecordDraft {
    /// §7 `check_id`.
    pub check_id: String,
    /// §7 `requirement_refs`.
    pub requirement_refs: Vec<String>,
    /// §7 `ladder_stage`, as a [`LadderStage`] contract string.
    pub ladder_stage: String,
    /// §7 `implementation_paths`.
    pub implementation_paths: Vec<String>,
    /// §7 `test_ids`.
    pub test_ids: Vec<String>,
    /// §7 `evidence_refs`.
    pub evidence_refs: Vec<String>,
    /// §7 `release_bundle_id`.
    pub release_bundle_id: String,
    /// Content identity of the manifest the check ran against; never defaulted
    /// from the label when reading old evidence.
    pub release_bundle_identity: String,
    /// §7 `status`, as a [`CheckStatus`] contract string.
    pub status: String,
    /// §7 `owner`.
    pub owner: String,
    /// §7 `last_verified_at`, in epoch nanoseconds.
    pub last_verified_at_ns: i64,
    /// Whether §6 fails the platform on this check (module `SPEC_CONFLICT`).
    pub required: bool,
}

impl TryFrom<CheckRecordDraft> for CheckRecord {
    type Error = ReleaseError;

    /// # Errors
    ///
    /// [`ReleaseError::InvalidField`] for a blank id, an empty
    /// `requirement_refs`, a negative `last_verified_at_ns` or a `PASS` with no
    /// evidence; [`ReleaseError::UnknownCode`] for an unknown stage or status.
    fn try_from(draft: CheckRecordDraft) -> Result<CheckRecord, ReleaseError> {
        let status = CheckStatus::from_code(&draft.status)?;
        let mut requirement_refs = Vec::with_capacity(draft.requirement_refs.len());
        for value in draft.requirement_refs {
            requirement_refs.push(RequirementRef::new(value)?);
        }
        if requirement_refs.is_empty() {
            return Err(ReleaseError::invalid(
                "check_record.requirement_refs",
                "must name at least one requirement",
            ));
        }
        let mut implementation_paths = Vec::with_capacity(draft.implementation_paths.len());
        for value in draft.implementation_paths {
            implementation_paths.push(ImplementationPath::new(value)?);
        }
        let mut test_ids = Vec::with_capacity(draft.test_ids.len());
        for value in draft.test_ids {
            test_ids.push(TestId::new(value)?);
        }
        let mut evidence_refs = Vec::with_capacity(draft.evidence_refs.len());
        for value in draft.evidence_refs {
            evidence_refs.push(EvidenceRef::new(value)?);
        }
        if status.is_pass() && evidence_refs.is_empty() {
            return Err(ReleaseError::invalid(
                "check_record.evidence_refs",
                "a PASS must cite at least one evidence ref",
            ));
        }
        if status == CheckStatus::NotRun && !evidence_refs.is_empty() {
            return Err(ReleaseError::invalid(
                "check_record.evidence_refs",
                "NOT_RUN cannot claim evidence",
            ));
        }
        Ok(CheckRecord {
            check_id: CheckId::new(draft.check_id)?,
            requirement_refs,
            ladder_stage: LadderStage::from_code(&draft.ladder_stage)?,
            implementation_paths,
            test_ids,
            evidence_refs,
            release_bundle_id: bundle_id(
                "check_record.release_bundle_id",
                draft.release_bundle_id,
            )?,
            release_bundle_identity: ReleaseBundleIdentity::new(draft.release_bundle_identity)?,
            status,
            owner: CheckOwner::new(draft.owner)?,
            last_verified_at_ns: instant(
                "check_record.last_verified_at_ns",
                draft.last_verified_at_ns,
            )?,
            required: draft.required,
        })
    }
}

impl CheckRecord {
    /// §7 `check_id`.
    pub const fn check_id(&self) -> &CheckId {
        &self.check_id
    }

    /// §7 `requirement_refs`.
    pub fn requirement_refs(&self) -> &[RequirementRef] {
        &self.requirement_refs
    }

    /// §7 `ladder_stage`.
    pub const fn ladder_stage(&self) -> LadderStage {
        self.ladder_stage
    }

    /// §7 `implementation_paths`.
    pub fn implementation_paths(&self) -> &[ImplementationPath] {
        &self.implementation_paths
    }

    /// §7 `test_ids`.
    pub fn test_ids(&self) -> &[TestId] {
        &self.test_ids
    }

    /// §7 `evidence_refs`.
    pub fn evidence_refs(&self) -> &[EvidenceRef] {
        &self.evidence_refs
    }

    /// §7 `release_bundle_id`, retained as a display/reference label.
    pub const fn release_bundle_id(&self) -> &ReleaseBundleId {
        &self.release_bundle_id
    }

    /// Material manifest identity this row's evidence belongs to.
    pub const fn release_bundle_identity(&self) -> &ReleaseBundleIdentity {
        &self.release_bundle_identity
    }

    /// §7 `status`.
    pub const fn status(&self) -> CheckStatus {
        self.status
    }

    /// §7 `owner`.
    pub const fn owner(&self) -> &CheckOwner {
        &self.owner
    }

    /// §7 `last_verified_at`, in epoch nanoseconds.
    pub const fn last_verified_at_ns(&self) -> i64 {
        self.last_verified_at_ns
    }

    /// Whether §6 fails the platform on this check.
    pub const fn is_required(&self) -> bool {
        self.required
    }
}

/// One re-verification of an existing row.
///
/// Carries the bundle as well as the status: a check re-run under a new build
/// is the same check with a new answer, and leaving the bundle behind would
/// leave a row claiming a pass for bytes it never saw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckOutcome {
    /// Display/reference label of the bundle the check ran against.
    pub release_bundle_id: ReleaseBundleId,
    /// Content identity of the manifest the check actually ran against.
    pub release_bundle_identity: ReleaseBundleIdentity,
    /// What it produced.
    pub status: CheckStatus,
    /// Where the result is recorded.
    pub evidence_refs: Vec<EvidenceRef>,
    /// When it ran, in epoch nanoseconds.
    pub verified_at_ns: i64,
}

// ── §8 evidence freshness ────────────────────────────────────────────────────

/// The five non-code axes of §8 a check can depend on.
///
/// `ReleaseBundle` is §8's sixth bullet and is deliberately absent — see the
/// module's impact-graph `SPEC_CONFLICT`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
pub enum ImpactAxis {
    /// §8 *schema*.
    #[serde(rename = "SCHEMA")]
    Schema,
    /// §8 *package compiler*.
    #[serde(rename = "PACKAGE_COMPILER")]
    PackageCompiler,
    /// §8 *execution model*.
    #[serde(rename = "EXECUTION_MODEL")]
    ExecutionModel,
    /// §8 *cost model*.
    #[serde(rename = "COST_MODEL")]
    CostModel,
    /// §8 *provider semantic contract*.
    #[serde(rename = "PROVIDER_CONTRACT")]
    ProviderContract,
}

impl ImpactAxis {
    /// Every axis, in §8's order.
    pub const ALL: [ImpactAxis; 5] = [
        ImpactAxis::Schema,
        ImpactAxis::PackageCompiler,
        ImpactAxis::ExecutionModel,
        ImpactAxis::CostModel,
        ImpactAxis::ProviderContract,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            ImpactAxis::Schema => "SCHEMA",
            ImpactAxis::PackageCompiler => "PACKAGE_COMPILER",
            ImpactAxis::ExecutionModel => "EXECUTION_MODEL",
            ImpactAxis::CostModel => "COST_MODEL",
            ImpactAxis::ProviderContract => "PROVIDER_CONTRACT",
        }
    }

    /// Parses a contract string.
    ///
    /// # Errors
    ///
    /// [`ReleaseError::UnknownCode`] for anything else.
    pub fn from_code(code: &str) -> Result<ImpactAxis, ReleaseError> {
        ImpactAxis::ALL
            .into_iter()
            .find(|axis| axis.code() == code)
            .ok_or_else(|| ReleaseError::UnknownCode(code.to_string()))
    }
}

impl core::fmt::Display for ImpactAxis {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// One change, as §8 classifies it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    /// Linked code changed, at this path.
    Code(ImplementationPath),
    /// A schema changed.
    Schema,
    /// The strategy package compiler changed.
    PackageCompiler,
    /// The execution model changed.
    ExecutionModel,
    /// The cost model changed.
    CostModel,
    /// A provider's semantic contract changed.
    ProviderContract,
    /// A new release bundle was built. Stales every pass, with no declaration
    /// needed: each row names the bundle it was verified under.
    ReleaseBundle,
    /// Documentation only. §8's carve-out: stales nothing.
    DocOnly,
}

impl ChangeKind {
    /// The declared axis this change travels on, if it is one of the five.
    pub const fn axis(&self) -> Option<ImpactAxis> {
        match self {
            ChangeKind::Schema => Some(ImpactAxis::Schema),
            ChangeKind::PackageCompiler => Some(ImpactAxis::PackageCompiler),
            ChangeKind::ExecutionModel => Some(ImpactAxis::ExecutionModel),
            ChangeKind::CostModel => Some(ImpactAxis::CostModel),
            ChangeKind::ProviderContract => Some(ImpactAxis::ProviderContract),
            ChangeKind::Code(_) | ChangeKind::ReleaseBundle | ChangeKind::DocOnly => None,
        }
    }
}

/// What one check depends on, beyond the paths its own row declares.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImpactSet {
    axes: BTreeSet<ImpactAxis>,
    paths: BTreeSet<ImplementationPath>,
}

impl ImpactSet {
    /// Declared non-code axes.
    pub const fn axes(&self) -> &BTreeSet<ImpactAxis> {
        &self.axes
    }

    /// Extra paths, beyond [`CheckRecord::implementation_paths`].
    pub const fn paths(&self) -> &BTreeSet<ImplementationPath> {
        &self.paths
    }
}

/// §8's *영향 graph*: which checks a change reaches.
///
/// An explicit caller-supplied map rather than something derived, for the
/// reason the module's `SPEC_CONFLICT` gives: §8 names axes that no source path
/// expresses. Missing declarations invalidate conservatively on any non-code
/// change. An explicit declaration, including an empty set, supplies the edges.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImpactGraph {
    edges: BTreeMap<CheckId, ImpactSet>,
}

impl ImpactGraph {
    /// An empty graph.
    pub fn new() -> ImpactGraph {
        ImpactGraph {
            edges: BTreeMap::new(),
        }
    }

    /// Declares dependencies for one check. Repeated calls union.
    pub fn declare(
        &mut self,
        check_id: CheckId,
        axes: impl IntoIterator<Item = ImpactAxis>,
        paths: impl IntoIterator<Item = ImplementationPath>,
    ) {
        let entry = self.edges.entry(check_id).or_default();
        entry.axes.extend(axes);
        entry.paths.extend(paths);
    }

    /// What this check depends on, if anything was declared.
    pub fn impact_of(&self, check_id: &CheckId) -> Option<&ImpactSet> {
        self.edges.get(check_id)
    }

    /// How many checks have declarations.
    pub fn len(&self) -> usize {
        self.edges.len()
    }

    /// Whether nothing is declared.
    pub fn is_empty(&self) -> bool {
        self.edges.is_empty()
    }
}

// ── registry ─────────────────────────────────────────────────────────────────

/// §7's traceability registry: every check, its status, and what it is bound
/// to.
///
/// Rows are keyed by [`CheckId`] in a `BTreeMap`, so the §6 document this
/// registry produces lists its checks in one order for one registry, whatever
/// order the rows arrived in — a document whose check order depended on
/// insertion could not be diffed between two builds.
///
/// There is no `remove` and no `clear`: a check that stops applying is a change
/// to the registry's contents that should be visible in the registry's history,
/// not a row that quietly disappears before an acceptance run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckRegistry {
    graph: ImpactGraph,
    records: BTreeMap<CheckId, CheckRecord>,
    history: Vec<CheckRecord>,
    changes: Vec<(ChangeKind, i64)>,
}

impl CheckRegistry {
    /// An empty registry over an impact graph.
    pub fn new(graph: ImpactGraph) -> CheckRegistry {
        CheckRegistry {
            graph,
            records: BTreeMap::new(),
            history: Vec::new(),
            changes: Vec::new(),
        }
    }

    /// The freshness graph this registry computes §8 against.
    pub const fn graph(&self) -> &ImpactGraph {
        &self.graph
    }

    /// How many checks are registered.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether nothing is registered.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// One row, by id.
    pub fn get(&self, check_id: &CheckId) -> Option<&CheckRecord> {
        self.records.get(check_id)
    }

    /// Every row, in `check_id` order.
    pub fn records(&self) -> impl Iterator<Item = &CheckRecord> {
        self.records.values()
    }

    /// Every accepted row version, including invalidations, in append order.
    pub fn history(&self) -> &[CheckRecord] {
        &self.history
    }

    /// Accepted impact events and their injected instants, in append order.
    pub fn changes(&self) -> &[(ChangeKind, i64)] {
        &self.changes
    }

    fn invalidated_at(&self, record: &CheckRecord) -> Option<i64> {
        self.changes
            .iter()
            .filter(|(change, _)| reached_by(change, &record.check_id, record, &self.graph))
            .map(|(_, at)| *at)
            .max()
    }

    fn evidence_was_used(
        &self,
        check_id: &CheckId,
        release_bundle_identity: &ReleaseBundleIdentity,
        evidence_refs: &[EvidenceRef],
    ) -> bool {
        self.history.iter().any(|prior| {
            prior
                .evidence_refs
                .iter()
                .any(|evidence| evidence_refs.contains(evidence))
                && (&prior.check_id == check_id
                    || &prior.release_bundle_identity != release_bundle_identity
                    || prior.status == CheckStatus::Stale
                    || self
                        .invalidated_at(prior)
                        .is_some_and(|at| prior.last_verified_at_ns <= at))
        })
    }

    /// Registers a new check.
    ///
    /// # Errors
    ///
    /// [`ReleaseError::DuplicateCheck`] when the id is already registered. The
    /// registry is unchanged.
    pub fn append(&mut self, record: CheckRecord) -> Result<(), ReleaseError> {
        if self.records.contains_key(&record.check_id) {
            return Err(ReleaseError::DuplicateCheck(
                record.check_id.as_str().to_string(),
            ));
        }
        if record.status.is_pass()
            && self
                .invalidated_at(&record)
                .is_some_and(|at| record.last_verified_at_ns <= at)
        {
            return Err(ReleaseError::invalid(
                "check_record.last_verified_at_ns",
                "PASS must be verified after the latest linked change",
            ));
        }
        if record.status.is_pass()
            && self.evidence_was_used(
                &record.check_id,
                &record.release_bundle_identity,
                &record.evidence_refs,
            )
        {
            return Err(ReleaseError::invalid(
                "check_record.evidence_refs",
                "a PASS cannot reuse stale or foreign-bundle evidence under a new check id",
            ));
        }
        self.history.push(record.clone());
        self.records.insert(record.check_id.clone(), record);
        Ok(())
    }

    /// Records a re-verification of an existing check.
    ///
    /// Verification instants strictly increase past both the previous result
    /// and every linked change. A PASS must cite new evidence references;
    /// changing only the timestamp or bundle cannot refresh old evidence.
    ///
    /// # Errors
    ///
    /// [`ReleaseError::UnknownCheck`] for an unregistered id;
    /// [`ReleaseError::InvalidField`] for a negative instant or a
    /// [`CheckStatus::Pass`] with no evidence;
    /// [`ReleaseError::VerificationRegression`] for an instant before the
    /// recorded one or a linked change. Equal instants also refuse. The
    /// registry is unchanged in every case.
    pub fn update(
        &mut self,
        check_id: &CheckId,
        outcome: CheckOutcome,
    ) -> Result<(), ReleaseError> {
        let Some(record) = self.records.get(check_id) else {
            return Err(ReleaseError::UnknownCheck(check_id.as_str().to_string()));
        };
        let verified_at_ns = instant("check_outcome.verified_at_ns", outcome.verified_at_ns)?;
        let previous_ns = self
            .invalidated_at(record)
            .map_or(record.last_verified_at_ns, |at| {
                at.max(record.last_verified_at_ns)
            });
        if verified_at_ns <= previous_ns {
            return Err(ReleaseError::VerificationRegression {
                check_id: check_id.as_str().to_string(),
                verified_at_ns,
                previous_ns,
            });
        }
        if outcome.status.is_pass() && outcome.evidence_refs.is_empty() {
            return Err(ReleaseError::invalid(
                "check_outcome.evidence_refs",
                "a PASS must cite at least one evidence ref",
            ));
        }
        if outcome.status == CheckStatus::NotRun && !outcome.evidence_refs.is_empty() {
            return Err(ReleaseError::invalid(
                "check_outcome.evidence_refs",
                "NOT_RUN cannot claim evidence",
            ));
        }
        if outcome.status.is_pass()
            && self.evidence_was_used(
                check_id,
                &outcome.release_bundle_identity,
                &outcome.evidence_refs,
            )
        {
            return Err(ReleaseError::invalid(
                "check_outcome.evidence_refs",
                "a new PASS must cite new evidence, not relabel historical evidence",
            ));
        }
        let Some(record) = self.records.get_mut(check_id) else {
            return Err(ReleaseError::UnknownCheck(check_id.as_str().to_string()));
        };
        record.release_bundle_id = outcome.release_bundle_id;
        record.release_bundle_identity = outcome.release_bundle_identity;
        record.status = outcome.status;
        record.evidence_refs = outcome.evidence_refs;
        record.last_verified_at_ns = verified_at_ns;
        self.history.push(record.clone());
        Ok(())
    }

    /// §8: turns every pass this change reaches back into
    /// [`CheckStatus::Stale`], and returns their ids in `check_id` order.
    ///
    /// Only [`CheckStatus::Pass`] rows move — a `FAIL` or a `NOT_RUN` is
    /// already not a pass, and re-labelling it would lose why. `evidence_refs`
    /// and `last_verified_at_ns` are left exactly as they were: the evidence
    /// still exists and was still taken when it was taken; what changed is that
    /// it no longer describes the current system. Idempotent — a second call
    /// with the same change finds no passes left to stale and returns an empty
    /// list. The change instant is retained even when no row currently passes,
    /// so a delayed pre-change result cannot restore freshness.
    ///
    /// Freshness is judged per check (GPT-AUTO-CHECK B-0030 P1-2): a change
    /// reported late — stamped before some *other* check's latest verification
    /// — still stales every reached pass that was verified at or before it.
    /// Only a pass verified after the change outlives it. There used to be one
    /// global barrier (the newest verification of any row), and a delayed
    /// change was refused as a whole, leaving the passes it reached standing.
    ///
    /// # Errors
    ///
    /// [`ReleaseError::InvalidField`] for a negative change instant. Refusal
    /// leaves both the rows and the history unchanged.
    pub fn stale_on(
        &mut self,
        change: &ChangeKind,
        changed_at_ns: i64,
    ) -> Result<Vec<CheckId>, ReleaseError> {
        instant("check_registry.changed_at_ns", changed_at_ns)?;
        if matches!(change, ChangeKind::DocOnly) {
            return Ok(Vec::new());
        }
        let affected: Vec<CheckId> = self
            .records
            .iter()
            .filter(|(_, record)| record.status.is_pass())
            .filter(|(_, record)| record.last_verified_at_ns <= changed_at_ns)
            .filter(|(check_id, record)| reached_by(change, check_id, record, &self.graph))
            .map(|(check_id, _)| check_id.clone())
            .collect();
        for check_id in &affected {
            if let Some(record) = self.records.get_mut(check_id) {
                record.status = CheckStatus::Stale;
                self.history.push(record.clone());
            }
        }
        if !self.changes.contains(&(change.clone(), changed_at_ns)) {
            self.changes.push((change.clone(), changed_at_ns));
        }
        Ok(affected)
    }
}

/// Whether `change` reaches this check.
fn reached_by(
    change: &ChangeKind,
    check_id: &CheckId,
    record: &CheckRecord,
    graph: &ImpactGraph,
) -> bool {
    match change {
        ChangeKind::DocOnly => false,
        ChangeKind::ReleaseBundle => true,
        ChangeKind::Code(changed) => {
            record
                .implementation_paths
                .iter()
                .any(|path| path.touched_by(changed))
                || graph
                    .impact_of(check_id)
                    .is_some_and(|impact| impact.paths.iter().any(|path| path.touched_by(changed)))
        }
        ChangeKind::Schema
        | ChangeKind::PackageCompiler
        | ChangeKind::ExecutionModel
        | ChangeKind::CostModel
        | ChangeKind::ProviderContract => match change.axis() {
            Some(axis) => graph
                .impact_of(check_id)
                .is_none_or(|impact| impact.axes.contains(&axis)),
            None => false,
        },
    }
}

// ── §6 / §9 platform acceptance ──────────────────────────────────────────────

/// The verdict of one acceptance run. Two values, because §6 has two.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize)]
pub enum AcceptanceStatus {
    /// Every required check passed under this bundle.
    #[serde(rename = "PASS")]
    Pass,
    /// At least one required check was `FAIL`, `NOT_RUN` or `STALE`.
    #[serde(rename = "FAIL")]
    Fail,
}

impl AcceptanceStatus {
    /// Every verdict.
    pub const ALL: [AcceptanceStatus; 2] = [AcceptanceStatus::Pass, AcceptanceStatus::Fail];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            AcceptanceStatus::Pass => "PASS",
            AcceptanceStatus::Fail => "FAIL",
        }
    }

    /// Parses a contract string.
    ///
    /// # Errors
    ///
    /// [`ReleaseError::UnknownCode`] for anything else.
    pub fn from_code(code: &str) -> Result<AcceptanceStatus, ReleaseError> {
        AcceptanceStatus::ALL
            .into_iter()
            .find(|status| status.code() == code)
            .ok_or_else(|| ReleaseError::UnknownCode(code.to_string()))
    }
}

impl core::fmt::Display for AcceptanceStatus {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// One entry of §6's `checks[]`.
///
/// `artifact` is present exactly when `evidence` is non-empty — §6's example
/// shows a `PASS` carrying both and a `NOT_RUN` carrying neither, and an
/// artifact named beside an empty evidence list would claim a binding nothing
/// recorded.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AcceptanceCheck {
    check_id: CheckId,
    status: CheckStatus,
    evidence: Vec<EvidenceRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    artifact: Option<ReleaseBundleId>,
}

impl AcceptanceCheck {
    /// §6 `check_id`.
    pub const fn check_id(&self) -> &CheckId {
        &self.check_id
    }

    /// §6 `status`, as this bundle sees it.
    pub const fn status(&self) -> CheckStatus {
        self.status
    }

    /// §6 `evidence`.
    pub fn evidence(&self) -> &[EvidenceRef] {
        &self.evidence
    }

    /// §6 `artifact` — the display/reference label recorded with the evidence.
    pub const fn artifact(&self) -> Option<&ReleaseBundleId> {
        self.artifact.as_ref()
    }
}

/// Untrusted on-the-wire shape of [`AcceptanceCheck`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcceptanceCheckWire {
    /// §6 `check_id`.
    pub check_id: String,
    /// §6 `status`.
    pub status: String,
    /// §6 `evidence`.
    pub evidence: Vec<String>,
    /// §6 `artifact`, absent when there is no evidence.
    #[serde(default)]
    pub artifact: Option<String>,
}

impl TryFrom<AcceptanceCheckWire> for AcceptanceCheck {
    type Error = ReleaseError;

    /// # Errors
    ///
    /// [`ReleaseError::UnknownCode`] for an unknown status;
    /// [`ReleaseError::InvalidField`] for a blank id or evidence ref, a `PASS`
    /// with no evidence, or an `artifact`/`evidence` pair that disagrees about
    /// whether anything was produced.
    fn try_from(wire: AcceptanceCheckWire) -> Result<AcceptanceCheck, ReleaseError> {
        let status = CheckStatus::from_code(&wire.status)?;
        let mut evidence = Vec::with_capacity(wire.evidence.len());
        for value in wire.evidence {
            evidence.push(EvidenceRef::new(value)?);
        }
        if status.is_pass() && evidence.is_empty() {
            return Err(ReleaseError::invalid(
                "platform_acceptance.checks.evidence",
                "a PASS must cite at least one evidence ref",
            ));
        }
        if status == CheckStatus::NotRun && !evidence.is_empty() {
            return Err(ReleaseError::invalid(
                "platform_acceptance.checks.evidence",
                "NOT_RUN cannot claim evidence",
            ));
        }
        let artifact = match wire.artifact {
            Some(value) => Some(bundle_id("platform_acceptance.checks.artifact", value)?),
            None => None,
        };
        if artifact.is_some() != !evidence.is_empty() {
            return Err(ReleaseError::invalid(
                "platform_acceptance.checks.artifact",
                "must be present exactly when evidence is",
            ));
        }
        Ok(AcceptanceCheck {
            check_id: CheckId::new(wire.check_id)?,
            status,
            evidence,
            artifact,
        })
    }
}

/// §6's `platform_acceptance.v1` document.
///
/// Built by [`PlatformAcceptance::evaluate`] from a clean manifest and the
/// canonical registry. Restoring a PASS requires
/// [`PlatformAcceptanceWire::verify`] against those same authorities. Plain
/// [`TryFrom<PlatformAcceptanceWire>`] only restores FAIL reports: the wire
/// lacks required flags, stage membership and freshness history.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PlatformAcceptance {
    release_bundle_id: ReleaseBundleId,
    #[serde(skip_serializing_if = "Option::is_none")]
    release_bundle_identity: Option<ReleaseBundleIdentity>,
    status: AcceptanceStatus,
    checks: Vec<AcceptanceCheck>,
}

/// Untrusted on-the-wire shape of [`PlatformAcceptance`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlatformAcceptanceWire {
    /// §6 `release_bundle_id`.
    pub release_bundle_id: String,
    /// Material manifest identity. Legacy FAIL reports can omit it, but an
    /// evaluated or verified report always binds to a manifest identity.
    #[serde(default)]
    pub release_bundle_identity: Option<String>,
    /// §6 `status`.
    pub status: String,
    /// §6 `checks`.
    pub checks: Vec<AcceptanceCheckWire>,
}

impl TryFrom<PlatformAcceptanceWire> for PlatformAcceptance {
    type Error = ReleaseError;

    /// # Errors
    ///
    /// Whatever the id, the verdict or any entry refuses; a claimed PASS also
    /// refuses because the wire alone cannot establish canonical acceptance.
    fn try_from(wire: PlatformAcceptanceWire) -> Result<PlatformAcceptance, ReleaseError> {
        let document = wire.into_report()?;
        if document.status == AcceptanceStatus::Pass {
            return Err(ReleaseError::invalid(
                "platform_acceptance.status",
                "PASS restoration requires the release manifest and canonical registry",
            ));
        }
        Ok(document)
    }
}

impl PlatformAcceptanceWire {
    fn into_report(self) -> Result<PlatformAcceptance, ReleaseError> {
        let wire = self;
        let mut checks = Vec::with_capacity(wire.checks.len());
        let mut ids = BTreeSet::new();
        for entry in wire.checks {
            let entry = AcceptanceCheck::try_from(entry)?;
            if !ids.insert(entry.check_id.clone()) {
                return Err(ReleaseError::DuplicateCheck(entry.check_id.to_string()));
            }
            checks.push(entry);
        }
        Ok(PlatformAcceptance {
            release_bundle_id: bundle_id(
                "platform_acceptance.release_bundle_id",
                wire.release_bundle_id,
            )?,
            release_bundle_identity: wire
                .release_bundle_identity
                .map(ReleaseBundleIdentity::new)
                .transpose()?,
            status: AcceptanceStatus::from_code(&wire.status)?,
            checks,
        })
    }

    /// Re-derives the report and checks every stored field against it.
    ///
    /// # Errors
    ///
    /// [`ReleaseError::InvalidField`] for forged, missing or reordered entries
    /// or a verdict that differs from the canonical evaluation; also returns
    /// any manifest, registry or wire validation error.
    pub fn verify(
        self,
        release: &ReleaseBundle,
        registry: &CheckRegistry,
    ) -> Result<PlatformAcceptance, ReleaseError> {
        let claimed = self.into_report()?;
        let evaluated = PlatformAcceptance::evaluate(release, registry)?;
        if claimed != evaluated {
            return Err(ReleaseError::invalid(
                "platform_acceptance",
                "stored report differs from canonical evaluation",
            ));
        }
        Ok(evaluated)
    }

    /// Verifies an audit report, including a refusal caused by missing evidence.
    ///
    /// # Errors
    /// Rejects any field that differs from the canonical audit evaluation.
    pub fn verify_report(
        self,
        release: &ReleaseBundle,
        registry: &CheckRegistry,
    ) -> Result<PlatformAcceptance, ReleaseError> {
        let claimed = self.into_report()?;
        let (evaluated, _) = PlatformAcceptance::report(release, registry);
        if claimed != evaluated {
            return Err(ReleaseError::invalid(
                "platform_acceptance",
                "stored report differs from canonical evaluation",
            ));
        }
        Ok(evaluated)
    }
}

impl PlatformAcceptance {
    /// §6 `release_bundle_id`.
    pub const fn release_bundle_id(&self) -> &ReleaseBundleId {
        &self.release_bundle_id
    }

    /// Evidence identity, present on every evaluated/verified report.
    /// Only an unverified legacy FAIL report can lack it.
    pub const fn release_bundle_identity(&self) -> Option<&ReleaseBundleIdentity> {
        self.release_bundle_identity.as_ref()
    }

    /// §6 `status`.
    pub const fn status(&self) -> AcceptanceStatus {
        self.status
    }

    /// §6 `checks`.
    pub fn checks(&self) -> &[AcceptanceCheck] {
        &self.checks
    }

    /// §6's verdict for one clean release bundle, over one registry.
    ///
    /// Three rules, in this order:
    ///
    /// 1. **§9 grouping.** Each of the eleven [`LadderStage`]s must have at
    ///    least one required check that carries evidence *under this bundle*.
    ///    A stage with none has no canonical evidence artifact, and the whole
    ///    document is refused rather than reported as a `FAIL` — a `FAIL` says
    ///    "this was checked and did not pass", which is not what an empty group
    ///    means.
    /// 2. **Foreign bundles.** A row verified under another bundle counts as
    ///    [`CheckStatus::NotRun`] here, and its evidence and artifact are left
    ///    out of the entry. Not skipped: a missing entry reads as "no such
    ///    check", while §5's *NOT_RUN != PASS* is exactly the statement that
    ///    wants making. Carrying its evidence forward would be the 금지 *soak
    ///    후 rebuild하고 같은 evidence 사용*.
    /// 3. **The verdict.** `FAIL` when any required check's status under this
    ///    bundle is not [`CheckStatus::Pass`]; `PASS` otherwise. A
    ///    non-required failure is reported in `checks[]` and does not fail the
    ///    platform — §6 fails on *required* only.
    ///
    /// # Errors
    ///
    /// [`ReleaseError::MissingGroupEvidence`] naming the first stage, in ladder
    /// order, with no required evidence under this bundle;
    /// [`ReleaseError::DirtyBuild`] for a dirty manifest.
    pub fn evaluate(
        release: &ReleaseBundle,
        registry: &CheckRegistry,
    ) -> Result<PlatformAcceptance, ReleaseError> {
        let (report, errors) = Self::report(release, registry);
        match errors.into_iter().next() {
            Some(error) => Err(error),
            None => Ok(report),
        }
    }

    /// Evaluates the same rules as [`Self::evaluate`], retaining a FAIL document
    /// and refusal reasons when promotion or group coverage is unavailable.
    /// This never upgrades a refusal into a promotable report.
    pub fn report(
        release: &ReleaseBundle,
        registry: &CheckRegistry,
    ) -> (PlatformAcceptance, Vec<ReleaseError>) {
        let mut errors: Vec<_> = release.promotable().err().into_iter().collect();
        let release_bundle_id = release.release_bundle_id();
        let release_bundle_identity = release.identity();
        for stage in LadderStage::ALL {
            let covered = registry.records().any(|record| {
                record.ladder_stage == stage
                    && record.required
                    && record.release_bundle_identity == release_bundle_identity
                    && !record.evidence_refs.is_empty()
            });
            if !covered {
                errors.push(ReleaseError::MissingGroupEvidence {
                    stage: stage.code(),
                });
            }
        }
        let mut checks = Vec::with_capacity(registry.len());
        let mut status = if errors.is_empty() {
            AcceptanceStatus::Pass
        } else {
            AcceptanceStatus::Fail
        };
        for record in registry.records() {
            let own = record.release_bundle_identity == release_bundle_identity;
            let effective = if own
                && record.status.is_pass()
                && record.last_verified_at_ns < release.built_at_ns()
            {
                CheckStatus::Stale
            } else if own {
                record.status
            } else {
                CheckStatus::NotRun
            };
            if record.required && !effective.is_pass() {
                status = AcceptanceStatus::Fail;
            }
            let evidence = if own {
                record.evidence_refs.clone()
            } else {
                Vec::new()
            };
            let artifact = if evidence.is_empty() {
                None
            } else {
                Some(record.release_bundle_id.clone())
            };
            checks.push(AcceptanceCheck {
                check_id: record.check_id.clone(),
                status: effective,
                evidence,
                artifact,
            });
        }
        (
            PlatformAcceptance {
                release_bundle_id: release_bundle_id.clone(),
                release_bundle_identity: Some(release_bundle_identity),
                status,
                checks,
            },
            errors,
        )
    }
}

// ── §10 / §11 / §14 gates ────────────────────────────────────────────────────

/// One item of a checklist gate.
///
/// The trait exists so [`GateReport::evaluate`] is written once: all three
/// gates are the same question — *is every item of this list present?* — and
/// three copies of that loop would be three places for it to drift.
pub trait GateItem: sealed::GateItem + Copy + Eq + Sized + 'static {
    /// The gate this item belongs to.
    const GATE: &'static str;

    /// Every required item, in document order.
    fn all() -> &'static [Self];
}

mod sealed {
    pub trait GateItem {}
}

/// Declares a gate checklist: the enum, its items in document order, `code`,
/// `from_code`, `Display` and [`GateItem`].
macro_rules! gate_enum {
    (
        $(#[$meta:meta])*
        $name:ident, $gate:literal, $count:literal,
        $(
            $(#[$vmeta:meta])*
            $variant:ident => $code:literal
        ),+ $(,)?
    ) => {
        $(#[$meta])*
        #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
        pub enum $name {
            $(
                $(#[$vmeta])*
                #[serde(rename = $code)]
                $variant,
            )+
        }

        impl $name {
            #[doc = concat!("Every ", $gate, " item, in document order.")]
            pub const ALL: [$name; $count] = [$($name::$variant),+];

            /// Stable contract string.
            pub const fn code(self) -> &'static str {
                match self {
                    $($name::$variant => $code,)+
                }
            }

            /// Parses a contract string.
            ///
            /// # Errors
            ///
            /// [`ReleaseError::UnknownCode`] for anything else.
            pub fn from_code(code: &str) -> Result<$name, ReleaseError> {
                $name::ALL
                    .into_iter()
                    .find(|item| item.code() == code)
                    .ok_or_else(|| ReleaseError::UnknownCode(code.to_string()))
            }
        }

        impl core::fmt::Display for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str(self.code())
            }
        }

        impl sealed::GateItem for $name {}

        impl GateItem for $name {
            const GATE: &'static str = $gate;

            fn all() -> &'static [$name] {
                &$name::ALL
            }
        }
    };
}

gate_enum!(
    /// §10's eleven `LIVE_READY_DRY` items, one variant per bullet.
    ///
    /// §10's twelfth line — *실 submit count 0* — is not here; see the module's
    /// gate-code `SPEC_CONFLICT`.
    LiveReadyDryItem, "LIVE_READY_DRY", 11,
    /// *broker auth/read*.
    BrokerAuthRead => "BROKER_AUTH_READ",
    /// *balances*.
    Balances => "BALANCES",
    /// *buying power*.
    BuyingPower => "BUYING_POWER",
    /// *orders/fills/cancel read*.
    OrdersFillsCancelRead => "ORDERS_FILLS_CANCEL_READ",
    /// *preflight*.
    Preflight => "PREFLIGHT",
    /// *would-submit payload*.
    WouldSubmitPayload => "WOULD_SUBMIT_PAYLOAD",
    /// *reconcile*.
    Reconcile => "RECONCILE",
    /// *execution mode/approval guard*.
    ExecutionModeApprovalGuard => "EXECUTION_MODE_APPROVAL_GUARD",
    /// *protective policy*.
    ProtectivePolicy => "PROTECTIVE_POLICY",
    /// *broker error taxonomy*.
    BrokerErrorTaxonomy => "BROKER_ERROR_TAXONOMY",
    /// *market/session matrix*.
    MarketSessionMatrix => "MARKET_SESSION_MATRIX",
);

gate_enum!(
    /// §11's ten `SHADOW_COMPLETE` items, one variant per bullet.
    ShadowCompleteItem, "SHADOW_COMPLETE", 10,
    /// *KR E2E*.
    KrE2e => "KR_E2E",
    /// *US E2E*.
    UsE2e => "US_E2E",
    /// *restart*.
    Restart => "RESTART",
    /// *duplicate*.
    Duplicate => "DUPLICATE",
    /// *package install*.
    PackageInstall => "PACKAGE_INSTALL",
    /// *package disable*.
    PackageDisable => "PACKAGE_DISABLE",
    /// *old position pin*.
    OldPositionPin => "OLD_POSITION_PIN",
    /// *capability missing isolation*.
    CapabilityMissingIsolation => "CAPABILITY_MISSING_ISOLATION",
    /// *why-not/provenance surface*.
    WhyNotProvenanceSurface => "WHY_NOT_PROVENANCE_SURFACE",
    /// *realistic/stressed fill*.
    RealisticStressedFill => "REALISTIC_STRESSED_FILL",
);

gate_enum!(
    /// §14's twelve final completion conditions, one variant per bullet.
    Platform100Item, "PLATFORM_100", 12,
    /// *canonical P0 unresolved 0*.
    CanonicalP0UnresolvedZero => "CANONICAL_P0_UNRESOLVED_ZERO",
    /// *required P1 policy satisfied*.
    RequiredP1PolicySatisfied => "REQUIRED_P1_POLICY_SATISFIED",
    /// *verify_repo PASS*.
    VerifyRepoPass => "VERIFY_REPO_PASS",
    /// *ReleaseBundle fixed*.
    ReleaseBundleFixed => "RELEASE_BUNDLE_FIXED",
    /// *traceability complete*.
    TraceabilityComplete => "TRACEABILITY_COMPLETE",
    /// *5-day soak PASS*.
    FiveDaySoakPass => "FIVE_DAY_SOAK_PASS",
    /// *SHADOW_COMPLETE PASS*.
    ShadowCompletePass => "SHADOW_COMPLETE_PASS",
    /// *LIVE_READY_DRY PASS*.
    LiveReadyDryPass => "LIVE_READY_DRY_PASS",
    /// *legacy path authority 0*.
    LegacyPathAuthorityZero => "LEGACY_PATH_AUTHORITY_ZERO",
    /// *required capability READY*.
    RequiredCapabilityReady => "REQUIRED_CAPABILITY_READY",
    /// *S0/S1/S2 defects 0*.
    S0S1S2DefectsZero => "S0_S1_S2_DEFECTS_ZERO",
    /// *broker write still physically locked*.
    BrokerWritePhysicallyLocked => "BROKER_WRITE_PHYSICALLY_LOCKED",
);

/// Why `LIVE_READY_DRY` did not pass.
///
/// Two shapes because §10 states two different things. A missing item is work
/// not done; a real submit is the dry run having done the one thing it exists
/// to prove it does not do, and reporting that as "item 12 missing" would put
/// it in a list a reader skims.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveReadyDryFailure {
    /// §10 *실 submit count 0* broke: this many orders were actually submitted.
    RealSubmits(u32),
    /// Required items with no pass, in document order.
    Missing(Vec<LiveReadyDryItem>),
}

/// The three §10/§11/§14 checklist gates.
///
/// Every item is required — none of the three sections marks anything optional
/// — so every item must have an explicit PASS. A conflicting duplicate FAIL,
/// NOT_RUN or STALE refuses the item regardless of input order. Results are
/// supplied by the caller's evidence runner; this module performs no I/O.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct GateReport;

impl GateReport {
    /// Every item of the gate, or the ones that are missing.
    ///
    /// # Errors
    ///
    /// The missing items, in document order.
    pub fn evaluate<I: GateItem>(outcomes: &[(I, CheckStatus)]) -> Result<(), Vec<I>> {
        let missing: Vec<I> = I::all()
            .iter()
            .copied()
            .filter(|item| {
                !outcomes
                    .iter()
                    .any(|(candidate, status)| candidate == item && status.is_pass())
                    || outcomes
                        .iter()
                        .any(|(candidate, status)| candidate == item && !status.is_pass())
            })
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(missing)
    }

    /// §10's gate: the eleven items **and** the submit count.
    ///
    /// # Errors
    ///
    /// [`LiveReadyDryFailure::RealSubmits`] when any real order was submitted —
    /// checked first, because a dry gate that submitted is failed whatever else
    /// it achieved; otherwise [`LiveReadyDryFailure::Missing`] with the items
    /// that have no pass.
    pub fn live_ready_dry(
        outcomes: &[(LiveReadyDryItem, CheckStatus)],
        real_submit_count: u32,
    ) -> Result<(), LiveReadyDryFailure> {
        if real_submit_count != 0 {
            return Err(LiveReadyDryFailure::RealSubmits(real_submit_count));
        }
        GateReport::evaluate(outcomes).map_err(LiveReadyDryFailure::Missing)
    }
}
