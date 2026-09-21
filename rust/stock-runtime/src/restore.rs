//! Offline temporary-fixture restore verification (IMP-90 §14).
//!
//! This module has no filesystem, broker, process or production-state capability.
//! An adapter allocates a private temporary root, canonicalizes its paths, reads
//! the restored bytes, runs replay and mock reconcile, then supplies observations.
//! Checksums and replay verdicts are computed here, not accepted as PASS flags.

use std::path::{Component, PathBuf};

use sha2::{Digest, Sha256};

use crate::release::{EvidenceRef, ReleaseBundleIdentity};
use crate::replay::{DeterminismVerdict, ReplayHash};
use crate::tape::{DecisionTape, NumericTolerance};

/// Refusal of an invalid fixture contract before any report can be produced.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RestoreError {
    /// Missing/invalid scope, generation or evidence.
    #[error("invalid offline restore fixture: {0}")]
    Invalid(String),
    /// Backup, restored state or replay belongs to another artifact identity.
    #[error("foreign release in restore drill")]
    ForeignRelease,
}

/// Caller-owned temporary fixture scope. Pure lexical validation cannot resolve
/// symlinks: the adapter must supply canonical paths after opening its fixture.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct OfflineRestoreScope {
    temporary_root: PathBuf,
    restored_root: PathBuf,
    evidence: EvidenceRef,
}

impl OfflineRestoreScope {
    /// Requires an absolute, strict descendant without `..` or `.` components.
    /// No path is opened or created by this constructor.
    pub fn new(
        temporary_root: PathBuf,
        restored_root: PathBuf,
        evidence: EvidenceRef,
    ) -> Result<Self, RestoreError> {
        if !temporary_root.is_absolute()
            || !restored_root.is_absolute()
            || temporary_root == restored_root
            || !restored_root.starts_with(&temporary_root)
            || [&temporary_root, &restored_root].iter().any(|p| {
                p.components()
                    .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
            })
        {
            return Err(RestoreError::Invalid(
                "restore must be strictly inside the owned temporary root".into(),
            ));
        }
        Ok(Self {
            temporary_root,
            restored_root,
            evidence,
        })
    }
}

/// Summary emitted by an adapter after running the existing execution reconcile
/// classifier against a mock broker snapshot. This is evidence, not a second FSM.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct RestoreReconcileObservation {
    /// Exact build under which the mock reconciliation ran.
    pub release_identity: ReleaseBundleIdentity,
    /// Number of expected orders in the backup fixture.
    pub expected_orders: u64,
    /// Number of orders actually classified, including missing broker orders.
    pub classified_orders: u64,
    /// Unexplained divergence count from the existing classifier.
    pub unexplained_divergences: u64,
    /// Logical order sends duplicated during recovery.
    pub duplicate_orders: u64,
    /// Trace of mock snapshot and classification outputs.
    pub evidence_refs: Vec<EvidenceRef>,
}

/// Pinned inputs and observations for one offline drill. There is deliberately
/// no live target/mode; the only report this contract can create is offline.
pub struct RestoreDrillInput<'a> {
    /// Canonical owned temporary location, observed by the adapter.
    pub scope: OfflineRestoreScope,
    /// Selected backup generation, declared before restoring.
    pub backup_generation: String,
    /// Content identity embedded in the selected backup.
    pub backup_release: ReleaseBundleIdentity,
    /// Content identity embedded in the restored state.
    pub restored_release: ReleaseBundleIdentity,
    /// Identity used to run the replay.
    pub replay_release: ReleaseBundleIdentity,
    /// Expected digest from the backup manifest, not recomputed after restoring.
    pub backup_sha256: String,
    /// Actual selected backup bytes.
    pub backup_bytes: &'a [u8],
    /// Actual bytes read back from the restored fixture.
    pub restored_bytes: &'a [u8],
    /// Original replay inputs hash.
    pub baseline_replay_hash: &'a ReplayHash,
    /// Restored replay inputs hash.
    pub restored_replay_hash: &'a ReplayHash,
    /// Original sealed decision tape.
    pub baseline_tape: &'a DecisionTape,
    /// Sealed tape executed after restoring.
    pub restored_tape: &'a DecisionTape,
    /// Existing execution classifier's mock evidence.
    pub reconcile: RestoreReconcileObservation,
    /// Backup selection/checksum receipt.
    pub backup_evidence: EvidenceRef,
    /// Replay execution receipt.
    pub replay_evidence: EvidenceRef,
}

/// Named failures retained with the report and its evidence.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum RestoreFailure {
    /// Manifest checksum did not match the selected or restored bytes.
    Checksum,
    /// Replay changed inputs, decisions, accounting, or failed to seal.
    Replay,
    /// Mock snapshot did not account for all expected orders or diverged.
    Reconcile,
    /// Recovery repeated a logical order.
    DuplicateOrder,
}

/// Verified offline drill result, never a production restore claim. Private
/// fields and no Deserialize keep an input JSON PASS from becoming a verdict.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct RestoreDrillReport {
    release_identity: ReleaseBundleIdentity,
    scope: OfflineRestoreScope,
    backup_generation: String,
    backup_sha256: String,
    restored_sha256: String,
    replay_hash: ReplayHash,
    decision_hash: String,
    reconcile: RestoreReconcileObservation,
    failures: Vec<RestoreFailure>,
    evidence_refs: Vec<EvidenceRef>,
}

impl RestoreDrillReport {
    /// Verifies actual supplied bytes and exact replay with the existing tape
    /// comparator. Does not execute I/O or trust caller-provided success flags.
    pub fn verify(
        release_identity: &ReleaseBundleIdentity,
        input: RestoreDrillInput<'_>,
    ) -> Result<Self, RestoreError> {
        if [
            &input.backup_release,
            &input.restored_release,
            &input.replay_release,
            &input.reconcile.release_identity,
        ]
        .iter()
        .any(|identity| *identity != release_identity)
        {
            return Err(RestoreError::ForeignRelease);
        }
        if input.backup_generation.trim().is_empty()
            || input.backup_bytes.is_empty()
            || input.restored_bytes.is_empty()
            || input.reconcile.evidence_refs.is_empty()
            || input.backup_sha256.len() != 64
            || !input
                .backup_sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(RestoreError::Invalid(
                "generation, bytes, checksum or reconcile evidence missing".into(),
            ));
        }
        let backup_sha256 = hex::encode(Sha256::digest(input.backup_bytes));
        let restored_sha256 = hex::encode(Sha256::digest(input.restored_bytes));
        let mut failures = Vec::new();
        if backup_sha256 != input.backup_sha256 || restored_sha256 != input.backup_sha256 {
            failures.push(RestoreFailure::Checksum);
        }
        if input.baseline_tape.step_count() == 0
            || !DeterminismVerdict::check(
                input.baseline_replay_hash,
                input.baseline_tape,
                input.restored_replay_hash,
                input.restored_tape,
                &NumericTolerance::exact(),
            )
            .is_reproduced()
        {
            failures.push(RestoreFailure::Replay);
        }
        if input.reconcile.classified_orders != input.reconcile.expected_orders
            || input.reconcile.unexplained_divergences != 0
        {
            failures.push(RestoreFailure::Reconcile);
        }
        if input.reconcile.duplicate_orders != 0 {
            failures.push(RestoreFailure::DuplicateOrder);
        }
        let mut evidence_refs = vec![
            input.scope.evidence.clone(),
            input.backup_evidence,
            input.replay_evidence,
        ];
        evidence_refs.extend(input.reconcile.evidence_refs.iter().cloned());
        Ok(Self {
            release_identity: release_identity.clone(),
            scope: input.scope,
            backup_generation: input.backup_generation,
            backup_sha256,
            restored_sha256,
            replay_hash: input.restored_replay_hash.clone(),
            decision_hash: input.restored_tape.causal_hash(),
            reconcile: input.reconcile,
            failures,
            evidence_refs,
        })
    }

    /// All offline verification axes passed.
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }
    /// Exact artifacts whose fixture was restored and replayed.
    pub const fn release_identity(&self) -> &ReleaseBundleIdentity {
        &self.release_identity
    }
    /// Failed axes, retained even when others passed.
    pub fn failures(&self) -> &[RestoreFailure] {
        &self.failures
    }
    /// Scope, backup, replay and mock-reconcile evidence.
    pub fn evidence_refs(&self) -> &[EvidenceRef] {
        &self.evidence_refs
    }
    /// Reusing this report against another release is refused.
    pub fn verify_release(&self, identity: &ReleaseBundleIdentity) -> Result<(), RestoreError> {
        if identity != &self.release_identity {
            return Err(RestoreError::ForeignRelease);
        }
        Ok(())
    }
}
