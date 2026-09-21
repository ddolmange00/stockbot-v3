//! File-independent PLATFORM-100 input verification. The host supplies immutable
//! bytes; this module validates evidence before using the existing release APIs.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::*;

/// Strict, versioned serialization of the canonical check registry.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RegistryDocument {
    /// Must be `platform_check_registry.v1`.
    pub schema: String,
    /// Traceability declarations and their claimed evidence; validated on use.
    pub checks: Vec<CheckRecordDraft>,
}

/// A producer/owner attestation, distinct from automatic verification of its
/// content addresses. External observations are never executed by this verifier.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Attestation {
    schema: String,
    check_id: String,
    release_bundle_identity: String,
    status: String,
    owner: String,
    verified_at_ns: i64,
    attachments: Vec<String>,
    real_submit_count: Option<u32>,
}

/// Evaluation and its resolved authorities, retained for report re-verification.
pub struct Verification {
    /// Bundle with supply-chain verification performed from supplied bytes.
    pub release: ReleaseBundle,
    /// Registry with unavailable, invalid and foreign evidence kept non-passing.
    pub registry: CheckRegistry,
    /// Canonical machine-readable verdict.
    pub acceptance: PlatformAcceptance,
    /// Explicit missing-evidence, invalid-evidence and promotion refusals.
    pub diagnostics: Vec<String>,
}

fn invalid(reason: &str) -> ReleaseError {
    ReleaseError::invalid("platform_verification", reason)
}

/// Strict JSON decoding; struct fields reject duplicates as well as unknown keys.
///
/// # Errors
/// Any malformed, unknown or duplicate struct field.
pub fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, ReleaseError> {
    serde_json::from_slice(bytes).map_err(|error| invalid(&error.to_string()))
}

/// Canonical address grammar, shared by the host resolver and evidence verifier.
pub fn evidence_digest(reference: &str) -> Option<&str> {
    reference
        .strip_prefix("sha256/")
        .filter(|sha| supply_chain::valid_digest(sha))
}

fn object<'a>(
    reference: &str,
    objects: &'a BTreeMap<String, Vec<u8>>,
) -> Result<Option<&'a [u8]>, ReleaseError> {
    let sha = evidence_digest(reference).ok_or_else(|| invalid("invalid evidence address"))?;
    let Some(bytes) = objects.get(sha) else {
        return Ok(None);
    };
    if hex::encode(Sha256::digest(bytes)) != sha {
        return Err(invalid("evidence checksum mismatch"));
    }
    Ok(Some(bytes))
}

/// Creates an unexecuted registry from the existing §9/10/11/14 enums.
/// Every entry remains NOT_RUN until an identified external producer supplies
/// evidence. The returned declarations can be extended, never weakened.
pub fn registry_template(release: &ReleaseBundle) -> RegistryDocument {
    let mut checks = Vec::new();
    let mut add = |id: String, stage: LadderStage, section: u8| {
        checks.push(CheckRecordDraft {
            check_id: id,
            requirement_refs: vec![format!("plan/impl/IMP-95-100-RELEASE.md §{section}")],
            ladder_stage: stage.code().into(),
            implementation_paths: vec!["rust/stock-runtime/src/release.rs".into()],
            test_ids: vec!["external:unassigned".into()],
            evidence_refs: Vec::new(),
            release_bundle_id: release.release_bundle_id().to_string(),
            release_bundle_identity: release.identity().as_str().into(),
            status: CheckStatus::NotRun.code().into(),
            owner: "external:unassigned".into(),
            last_verified_at_ns: 0,
            required: true,
        });
    };
    for stage in LadderStage::ALL {
        add(format!("P100.GROUP.{}", stage.code()), stage, 9);
    }
    for item in LiveReadyDryItem::ALL {
        add(
            format!("P100.LIVE_READY_DRY.{item}"),
            LadderStage::Shadow,
            10,
        );
    }
    for item in ShadowCompleteItem::ALL {
        add(
            format!("P100.SHADOW_COMPLETE.{item}"),
            LadderStage::Shadow,
            11,
        );
    }
    for item in Platform100Item::ALL {
        add(
            format!("P100.PLATFORM_100.{item}"),
            LadderStage::Composite,
            14,
        );
    }
    RegistryDocument {
        schema: "platform_check_registry.v1".into(),
        checks,
    }
}

/// Validates content-addressed evidence and delegates the acceptance verdict to
/// [`PlatformAcceptance::report`]. No commands, broker calls or clocks are read.
///
/// # Errors
/// A malformed registry or a removed/weakened mandatory declaration. Missing
/// evidence instead yields NOT_RUN; corrupt evidence yields FAIL in the report.
pub fn verify(
    mut release: ReleaseBundle,
    document: RegistryDocument,
    objects: &BTreeMap<String, Vec<u8>>,
) -> Result<Verification, ReleaseError> {
    if document.schema != "platform_check_registry.v1" {
        return Err(invalid("unknown registry schema"));
    }
    let mut declared = CheckRegistry::new(ImpactGraph::new());
    for row in &document.checks {
        declared.append(CheckRecord::try_from(row.clone())?)?;
    }
    for expected in registry_template(&release).checks {
        let row = declared
            .get(&CheckId::new(expected.check_id)?)
            .ok_or_else(|| {
                invalid("missing mandatory registry declaration; use --init-registry")
            })?;
        if !row.is_required() || row.ladder_stage().code() != expected.ladder_stage {
            return Err(invalid("mandatory registry declaration weakened"));
        }
    }
    let mut diagnostics = Vec::new();
    if let Some(binding) = release.supply_chain() {
        let artifact = match objects.get(&binding.sha256) {
            Some(bytes) => bytes.as_slice(),
            // A failed verification clears any process-local permission even
            // if this caller supplied an already verified ReleaseBundle.
            None => &[],
        };
        if let Err(error) =
            release.verify_supply_chain(artifact, |sha| objects.get(sha).map(Vec::as_slice))
        {
            diagnostics.push(error.to_string());
        }
    }
    let mut registry = CheckRegistry::new(ImpactGraph::new());
    for mut row in document.checks {
        let claimed = CheckStatus::from_code(&row.status)?;
        if claimed != CheckStatus::NotRun {
            let result = check_evidence(&release, &row, objects);
            let effective = match result {
                Ok(status) => status,
                Err(error) => {
                    diagnostics.push(format!("{}: {error}", row.check_id));
                    CheckStatus::Fail
                }
            };
            // A recorded FAIL/STALE is never erased by missing attachments.
            if claimed == CheckStatus::Pass || effective == CheckStatus::Fail {
                row.status = effective.code().into();
            }
            if row.status == CheckStatus::NotRun.code() {
                diagnostics.push(format!("{}: evidence unavailable (NOT_RUN)", row.check_id));
                row.evidence_refs.clear();
            }
        }
        registry.append(CheckRecord::try_from(row)?)?;
    }
    let (acceptance, refusals) = PlatformAcceptance::report(&release, &registry);
    diagnostics.extend(refusals.into_iter().map(|error| error.to_string()));
    Ok(Verification {
        release,
        registry,
        acceptance,
        diagnostics,
    })
}

fn check_evidence(
    release: &ReleaseBundle,
    row: &CheckRecordDraft,
    objects: &BTreeMap<String, Vec<u8>>,
) -> Result<CheckStatus, ReleaseError> {
    if row.status == CheckStatus::Pass.code()
        && (row.implementation_paths.is_empty()
            || row.test_ids.is_empty()
            || row.test_ids.iter().any(|id| id == "external:unassigned"))
    {
        return Err(invalid(
            "PASS requires assigned implementation and test traceability",
        ));
    }
    let mut status = CheckStatus::from_code(&row.status)?;
    let mut missing = row.evidence_refs.is_empty();
    for reference in &row.evidence_refs {
        let Some(bytes) = object(reference, objects)? else {
            missing = true;
            continue;
        };
        let evidence: Attestation = decode(bytes)?;
        if evidence.schema != "platform_check.v1"
            || evidence.check_id != row.check_id
            || evidence.release_bundle_identity != row.release_bundle_identity
            // Invalidation preserves the original PASS observation. STALE is
            // current validity, not a rewrite of that historical observation.
            || !(evidence.status == row.status
                || (row.status == CheckStatus::Stale.code()
                    && evidence.status == CheckStatus::Pass.code()))
            || evidence.owner != row.owner
            || evidence.verified_at_ns != row.last_verified_at_ns
            || evidence.owner == "external:unassigned"
        {
            return Err(invalid(
                "attestation differs from registry identity/status/owner/time",
            ));
        }
        if evidence.attachments.is_empty() {
            missing = true;
        }
        for attachment in &evidence.attachments {
            if object(attachment, objects)?.is_none() {
                missing = true;
            }
        }
        if row.check_id == "P100.PLATFORM_100.LIVE_READY_DRY_PASS" {
            match evidence.real_submit_count {
                Some(0) => (),
                Some(_) => return Err(invalid("LIVE_READY_DRY recorded real submits")),
                None => missing = true,
            }
        } else if evidence.real_submit_count.is_some() {
            return Err(invalid(
                "real_submit_count belongs only to LIVE_READY_DRY_PASS",
            ));
        }
        if row.check_id == "P100.PLATFORM_100.VERIFY_REPO_PASS" {
            if evidence.attachments.len() != 1 {
                return Err(invalid(
                    "verify_repo requires exactly one structured report",
                ));
            }
            if let Some(report) = object(&evidence.attachments[0], objects)? {
                match verify_repo(report, release)? {
                    CheckStatus::Fail => status = CheckStatus::Fail,
                    CheckStatus::NotRun => missing = true,
                    _ => (),
                }
            }
        }
    }
    Ok(if status == CheckStatus::Fail {
        status
    } else if missing {
        CheckStatus::NotRun
    } else {
        status
    })
}

// Text fields are accepted for fidelity, but never inspected to infer status.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RepoReport {
    schema: String,
    git_commit: Option<String>,
    dirty: Option<bool>,
    #[serde(rename = "started_at")]
    _started_at: String,
    steps: Vec<RepoStep>,
    overall: String,
    supply_chain: Option<SupplyChainBinding>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RepoStep {
    id: u8,
    status: String,
    #[serde(rename = "name")]
    _name: String,
    #[serde(rename = "duration_s")]
    _duration_s: serde_json::Number,
    command: Vec<String>,
    #[serde(rename = "stdout_tail")]
    _stdout_tail: String,
    #[serde(rename = "stderr_tail")]
    _stderr_tail: String,
    #[serde(rename = "reason")]
    _reason: Option<String>,
}

fn verify_repo(bytes: &[u8], release: &ReleaseBundle) -> Result<CheckStatus, ReleaseError> {
    let report: RepoReport = decode(bytes)?;
    if report.schema != "verify_repo.v1"
        || report.git_commit.as_deref() != Some(release.source().git_commit())
        || report.dirty != Some(false)
        || report.supply_chain.as_ref() != release.supply_chain()
    {
        return Err(invalid(
            "verify_repo source/dirty/supply-chain binding mismatch",
        ));
    }
    let ids: BTreeSet<_> = report.steps.iter().map(|step| step.id).collect();
    if report.steps.len() != 8 || ids != (1..=8).collect() {
        return Err(invalid(
            "verify_repo must contain each of the eight steps exactly once",
        ));
    }
    let mut status = CheckStatus::Pass;
    for step in report.steps {
        let current = CheckStatus::from_code(&step.status)?;
        if current == CheckStatus::Stale || step.command.is_empty() {
            return Err(invalid("invalid verify_repo step status/commands"));
        }
        if current == CheckStatus::Fail || (current == CheckStatus::NotRun && status.is_pass()) {
            status = current;
        }
    }
    if report.overall != status.code() {
        return Err(invalid(
            "verify_repo overall contradicts structured step statuses",
        ));
    }
    Ok(status)
}
