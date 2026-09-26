//! File-independent PLATFORM-100 input verification. The host supplies immutable
//! bytes; this module validates evidence before using the existing release APIs.
//!
//! The registry that arrives from the operator is *judged*, never *believed*:
//! every required row's requirement → implementation → test mapping is compared
//! against [`RequirementGraph::canonical`], a frozen artifact compiled into this
//! crate, and §14's three terminal meta-checks are derived from that graph's
//! coverage instead of from the attestations attached to them.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::*;

/// The frozen canonical requirement graph.
///
/// Compiled in, so the document being verified cannot supply, extend or
/// weaken the authority it is judged against. Changing it is a source change
/// that `stock-runtime::golden_release` re-checks against the real tree.
const REQUIREMENT_GRAPH: &str = include_str!("requirement_graph.v1.json");

/// `scripts/verify_repo.py::STEPS` — the id **and** name of each of §5's eight
/// steps, in the order the only canonical producer emits them.
///
/// Names are part of the contract: without them a report can carry eight
/// well-formed rows that name no step this repository actually runs. Public so
/// `stock-runtime::golden_release` can pin this mirror against the producer
/// itself, which this pure crate cannot read.
pub const VERIFY_REPO_STEPS: [(u8, &str); 8] = [
    (1, "git diff/check + dirty policy"),
    (2, "Rust build/test/clippy/fmt"),
    (3, "Python pytest/ruff/mypy"),
    (4, "schema/proto/DDL conformance"),
    (5, "UI typecheck/build"),
    (6, "doc/state validation"),
    (7, "dependency vulnerability scan"),
    (8, "impl-guide static checks"),
];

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

// ── canonical requirement graph ──────────────────────────────────────────────

/// How a canonical requirement is classified when §14's terminal meta-checks
/// are derived from graph coverage.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize)]
pub enum RequirementSeverity {
    /// Blocking: an unresolved row denies §14 *canonical P0 unresolved 0*.
    #[serde(rename = "P0")]
    P0,
    /// Required policy: an unresolved row denies §14 *required P1 policy
    /// satisfied*.
    #[serde(rename = "P1")]
    P1,
}

impl RequirementSeverity {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            RequirementSeverity::P0 => "P0",
            RequirementSeverity::P1 => "P1",
        }
    }
}

/// Which §14 terminal meta-check a graph row *is*.
///
/// Rows carrying a derivation are excluded from the coverage they summarise —
/// otherwise the three of them would grade each other — and their status is
/// computed, never taken from the attestation attached to them.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize)]
enum Derivation {
    #[serde(rename = "P0_UNRESOLVED_ZERO")]
    P0UnresolvedZero,
    #[serde(rename = "REQUIRED_P1_POLICY")]
    RequiredP1Policy,
    #[serde(rename = "TRACEABILITY")]
    Traceability,
}

impl Derivation {
    const ALL: [Derivation; 3] = [
        Derivation::P0UnresolvedZero,
        Derivation::RequiredP1Policy,
        Derivation::Traceability,
    ];

    /// The §14 item this derivation is the authority for.
    const fn item(self) -> Platform100Item {
        match self {
            Derivation::P0UnresolvedZero => Platform100Item::CanonicalP0UnresolvedZero,
            Derivation::RequiredP1Policy => Platform100Item::RequiredP1PolicySatisfied,
            Derivation::Traceability => Platform100Item::TraceabilityComplete,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GraphDocument {
    schema: String,
    document: String,
    requirements: Vec<GraphRowDraft>,
    intakes: Vec<IntakeDraft>,
}

/// The intake range `IN-0099` deduplicates into canonical checks: every
/// `IN-0011` … `IN-0099`, once each, in order (`plan/OPS.md` OPS-18).
pub const INTAKE_RANGE: std::ops::RangeInclusive<u16> = 11..=99;

/// The P1 policy checks, in document order after the §9/§10/§11/§14 rows.
///
/// One row per P1 intake whose implementation and tests are mapped. Frozen
/// here, like the checklist rows, so the graph cannot add a P1 row that
/// nothing requires or drop one that something does.
pub const P1_POLICY_CHECKS: [(&str, LadderStage); 10] = [
    ("P100.P1.IN-0034", LadderStage::Strategy),
    ("P100.P1.IN-0038", LadderStage::HumanOps),
    ("P100.P1.IN-0040", LadderStage::HumanOps),
    ("P100.P1.IN-0046", LadderStage::Data),
    ("P100.P1.IN-0048", LadderStage::LegacyRelease),
    ("P100.P1.IN-0083", LadderStage::Validation),
    ("P100.P1.IN-0088", LadderStage::Validation),
    ("P100.P1.IN-0089", LadderStage::Validation),
    ("P100.P1.IN-0091", LadderStage::Data),
    ("P100.P1.IN-0093", LadderStage::HumanOps),
];

/// One intake's disposition in the graph (`IN-0099`): mapped to exactly one
/// canonical check, left unresolved with the reason, or superseded with its
/// evidence and — once recorded — the check that supersedes it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IntakeDraft {
    id: String,
    severity: RequirementSeverity,
    #[serde(default)]
    check_id: Option<String>,
    #[serde(default)]
    unresolved: Option<String>,
    #[serde(default)]
    superseded: Option<String>,
    #[serde(default)]
    superseding_check: Option<String>,
}

/// Where one intake's requirement is discharged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IntakeDisposition {
    /// Deduplicated into this canonical check.
    Check(CheckId),
    /// Not mapped to an implementation and test yet; the reason is recorded.
    /// An unresolved intake keeps its severity's §14 meta-check from passing.
    Unresolved(String),
    /// Superseded, with the evidence of that; `superseding` is the check that
    /// took it over, `None` until one is recorded — which keeps §14
    /// *traceability complete* from passing (`IN-0099`: *abandoned/rejected
    /// requirement는 근거와 superseding check를 기록*).
    Superseded {
        /// Where the supersession is recorded.
        evidence: String,
        /// The check that took the requirement over.
        superseding: Option<CheckId>,
    },
}

/// One `IN-00xx` intake as the graph maps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntakeRequirement {
    id: String,
    severity: RequirementSeverity,
    disposition: IntakeDisposition,
}

impl IntakeRequirement {
    /// `IN-00xx`.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The intake's own priority.
    pub const fn severity(&self) -> RequirementSeverity {
        self.severity
    }

    /// Where it is discharged.
    pub const fn disposition(&self) -> &IntakeDisposition {
        &self.disposition
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GraphRowDraft {
    check_id: String,
    ladder_stage: String,
    severity: RequirementSeverity,
    #[serde(default)]
    derivation: Option<Derivation>,
    requirement_refs: Vec<String>,
    implementation_paths: Vec<String>,
    test_ids: Vec<String>,
}

/// One canonical requirement: what it is, where it is implemented and which
/// tests run it.
pub struct RequirementRow {
    check_id: CheckId,
    ladder_stage: LadderStage,
    severity: RequirementSeverity,
    derivation: Option<Derivation>,
    requirement_refs: Vec<RequirementRef>,
    implementation_paths: Vec<ImplementationPath>,
    test_ids: Vec<TestId>,
}

impl RequirementRow {
    /// The check this requirement is discharged by.
    pub const fn check_id(&self) -> &CheckId {
        &self.check_id
    }

    /// §9 acceptance group.
    pub const fn ladder_stage(&self) -> LadderStage {
        self.ladder_stage
    }

    /// P0/P1 classification used by the derived meta-checks.
    pub const fn severity(&self) -> RequirementSeverity {
        self.severity
    }

    /// Whether this row's status is derived from graph coverage rather than
    /// from an operator attestation.
    pub const fn is_derived(&self) -> bool {
        self.derivation.is_some()
    }

    /// The frozen requirement sentences this row discharges.
    pub fn requirement_refs(&self) -> &[RequirementRef] {
        &self.requirement_refs
    }

    /// Repository-relative implementation locations.
    pub fn implementation_paths(&self) -> &[ImplementationPath] {
        &self.implementation_paths
    }

    /// `<crate>::<test target>` identities that run this requirement.
    pub fn test_ids(&self) -> &[TestId] {
        &self.test_ids
    }
}

/// The immutable requirement → implementation → test graph a candidate
/// registry is judged against.
///
/// It is *not* produced from the registry under judgement: it is parsed from
/// bytes compiled into this crate and its rows must be exactly §9/§10/§11/§14's
/// checks, once each, in document order. A registry that omits a row, adds a
/// row, or restates a row's traceability differently is refused before any
/// acceptance document is produced.
pub struct RequirementGraph {
    rows: Vec<RequirementRow>,
    intakes: Vec<IntakeRequirement>,
}

/// The compiled graph's bytes, for a test that must judge a mutated copy with
/// [`RequirementGraph::parse`].
pub const REQUIREMENT_GRAPH_JSON: &str = REQUIREMENT_GRAPH;

fn canonical_checks() -> Vec<(String, LadderStage)> {
    let mut checks = Vec::new();
    for stage in LadderStage::ALL {
        checks.push((format!("P100.GROUP.{}", stage.code()), stage));
    }
    for item in LiveReadyDryItem::ALL {
        checks.push((format!("P100.LIVE_READY_DRY.{item}"), LadderStage::Shadow));
    }
    for item in ShadowCompleteItem::ALL {
        checks.push((format!("P100.SHADOW_COMPLETE.{item}"), LadderStage::Shadow));
    }
    for item in Platform100Item::ALL {
        checks.push((format!("P100.PLATFORM_100.{item}"), LadderStage::Composite));
    }
    for (check_id, stage) in P1_POLICY_CHECKS {
        checks.push((check_id.to_owned(), stage));
    }
    checks
}

/// `IN-00xx` for a number in [`INTAKE_RANGE`].
fn intake_id(number: u16) -> String {
    format!("IN-{number:04}")
}

/// Whether a requirement reference names an intake (`IN-` + four digits).
fn is_intake_ref(reference: &str) -> bool {
    reference
        .strip_prefix("IN-")
        .is_some_and(|digits| digits.len() == 4 && digits.bytes().all(|b| b.is_ascii_digit()))
}

fn unique<T: Ord>(values: &[T]) -> bool {
    values.iter().collect::<BTreeSet<_>>().len() == values.len()
}

impl RequirementGraph {
    /// Parses and validates the frozen graph.
    ///
    /// # Errors
    ///
    /// [`ReleaseError::InvalidField`] when the compiled document is not exactly
    /// §9/§10/§11/§14's checks in document order, when a row names no
    /// requirement, implementation or test, when a row repeats an entry, when
    /// two rows claim the same requirement sentence, or when the three §14
    /// derived meta-checks are not declared exactly once each — and when the
    /// intake map is incomplete ([`RequirementGraph::parse`]).
    pub fn canonical() -> Result<RequirementGraph, ReleaseError> {
        RequirementGraph::parse(REQUIREMENT_GRAPH.as_bytes())
    }

    /// [`RequirementGraph::canonical`]'s validation applied to any bytes. Public
    /// so a hostile copy of the frozen graph can be judged by the same rules.
    ///
    /// Besides the row rules, the intake map (`IN-0099`) must name every
    /// `IN-0011` … `IN-0099` once, in order, each either mapped to a check of
    /// its own severity, unresolved with a reason, or superseded with evidence;
    /// an intake id a row cites must be one mapped to that row, and a mapped
    /// intake must be cited by its row. Every P1 row must be the home of at
    /// least one P1 intake — no orphan requirement, no orphan check.
    ///
    /// # Errors
    ///
    /// [`ReleaseError::InvalidField`] for any violation.
    pub fn parse(bytes: &[u8]) -> Result<RequirementGraph, ReleaseError> {
        let document: GraphDocument = decode(bytes)?;
        if document.schema != "platform_requirement_graph.v1" {
            return Err(invalid("unknown requirement graph schema"));
        }
        if document.document.trim().is_empty() {
            return Err(invalid("requirement graph names no frozen document"));
        }
        let expected = canonical_checks();
        if document.requirements.len() != expected.len() {
            return Err(invalid(
                "requirement graph must declare every canonical check exactly once",
            ));
        }
        let mut rows = Vec::with_capacity(expected.len());
        let mut requirements = BTreeSet::new();
        for (draft, (check_id, stage)) in document.requirements.into_iter().zip(expected) {
            if draft.check_id != check_id || draft.ladder_stage != stage.code() {
                return Err(invalid(
                    "requirement graph row is not the canonical check/stage in document order",
                ));
            }
            let mut requirement_refs = Vec::with_capacity(draft.requirement_refs.len());
            for value in draft.requirement_refs {
                requirement_refs.push(RequirementRef::new(value)?);
            }
            let mut implementation_paths = Vec::with_capacity(draft.implementation_paths.len());
            for value in draft.implementation_paths {
                implementation_paths.push(ImplementationPath::new(value)?);
            }
            let mut test_ids = Vec::with_capacity(draft.test_ids.len());
            for value in draft.test_ids {
                test_ids.push(TestId::new(value)?);
            }
            if requirement_refs.is_empty() || implementation_paths.is_empty() || test_ids.is_empty()
            {
                return Err(invalid(
                    "requirement graph row needs a requirement, an implementation and a test",
                ));
            }
            if !unique(&requirement_refs) || !unique(&implementation_paths) || !unique(&test_ids) {
                return Err(invalid("requirement graph row repeats an entry"));
            }
            for reference in &requirement_refs {
                if !requirements.insert(reference.as_str().to_owned()) {
                    return Err(invalid(
                        "two requirement graph rows claim the same requirement",
                    ));
                }
            }
            rows.push(RequirementRow {
                check_id: CheckId::new(check_id)?,
                ladder_stage: stage,
                severity: draft.severity,
                derivation: draft.derivation,
                requirement_refs,
                implementation_paths,
                test_ids,
            });
        }
        for derivation in Derivation::ALL {
            let carriers: Vec<&RequirementRow> = rows
                .iter()
                .filter(|row| row.derivation == Some(derivation))
                .collect();
            let [row] = carriers.as_slice() else {
                return Err(invalid("a §14 derived meta-check is not declared once"));
            };
            if row.check_id.as_str() != format!("P100.PLATFORM_100.{}", derivation.item()) {
                return Err(invalid("a §14 derived meta-check is on the wrong row"));
            }
        }
        let intakes = intake_map(document.intakes, &rows)?;
        Ok(RequirementGraph { rows, intakes })
    }

    /// Every `IN-0011` … `IN-0099` intake and where it is discharged.
    pub fn intakes(&self) -> &[IntakeRequirement] {
        &self.intakes
    }

    /// Every canonical requirement, in document order.
    pub fn rows(&self) -> impl Iterator<Item = &RequirementRow> {
        self.rows.iter()
    }

    fn row(&self, check_id: &CheckId) -> Option<&RequirementRow> {
        self.rows.iter().find(|row| &row.check_id == check_id)
    }

    /// Whether `declared` states exactly this graph's traceability for `row`.
    fn matches(expected: &RequirementRow, declared: &CheckRecord) -> bool {
        fn same<T: Ord>(declared: &[T], expected: &[T]) -> bool {
            declared.len() == expected.len()
                && declared.iter().collect::<BTreeSet<_>>()
                    == expected.iter().collect::<BTreeSet<_>>()
        }
        same(declared.requirement_refs(), &expected.requirement_refs)
            && same(
                declared.implementation_paths(),
                &expected.implementation_paths,
            )
            && same(declared.test_ids(), &expected.test_ids)
    }
}

/// Validates the intake map against the rows (see [`RequirementGraph::parse`]).
fn intake_map(
    drafts: Vec<IntakeDraft>,
    rows: &[RequirementRow],
) -> Result<Vec<IntakeRequirement>, ReleaseError> {
    let expected: Vec<String> = INTAKE_RANGE.map(intake_id).collect();
    if drafts.len() != expected.len()
        || drafts
            .iter()
            .zip(&expected)
            .any(|(draft, id)| &draft.id != id)
    {
        return Err(invalid(
            "the intake map must name every IN-0011..IN-0099 exactly once, in order",
        ));
    }
    let row_of = |check_id: &str| rows.iter().find(|row| row.check_id.as_str() == check_id);
    let mut intakes = Vec::with_capacity(drafts.len());
    for draft in drafts {
        let disposition = match (
            draft.check_id,
            draft.unresolved,
            draft.superseded,
            draft.superseding_check,
        ) {
            (Some(check_id), None, None, None) => {
                let row = row_of(&check_id)
                    .ok_or_else(|| invalid("an intake maps to a check the graph does not have"))?;
                if row.severity != draft.severity
                    || row
                        .derivation
                        .is_some_and(|d| d != Derivation::Traceability)
                {
                    return Err(invalid(
                        "an intake maps to a check of another severity or to a derived verdict",
                    ));
                }
                if !row
                    .requirement_refs
                    .iter()
                    .any(|reference| reference.as_str() == draft.id)
                {
                    return Err(invalid("a mapped intake is not cited by its check"));
                }
                IntakeDisposition::Check(row.check_id.clone())
            }
            (None, Some(reason), None, None) if !reason.trim().is_empty() => {
                IntakeDisposition::Unresolved(reason)
            }
            (None, None, Some(evidence), superseding) if !evidence.trim().is_empty() => {
                let superseding = match superseding {
                    Some(check_id) => Some(
                        row_of(&check_id)
                            .ok_or_else(|| invalid("a superseding check is not in the graph"))?
                            .check_id
                            .clone(),
                    ),
                    None => None,
                };
                IntakeDisposition::Superseded {
                    evidence,
                    superseding,
                }
            }
            _ => {
                return Err(invalid(
                    "an intake needs exactly one of check_id, unresolved or superseded",
                ));
            }
        };
        intakes.push(IntakeRequirement {
            id: draft.id,
            severity: draft.severity,
            disposition,
        });
    }
    // Every intake a row cites must be one the map sends to that row.
    for row in rows {
        for reference in row.requirement_refs.iter().map(RequirementRef::as_str) {
            if !is_intake_ref(reference) {
                continue;
            }
            let homed = intakes.iter().any(|intake| {
                intake.id == reference
                    && intake.disposition == IntakeDisposition::Check(row.check_id.clone())
            });
            if !homed {
                return Err(invalid(
                    "a check cites an intake the intake map does not send to it",
                ));
            }
        }
        if row.severity == RequirementSeverity::P1
            && !intakes.iter().any(|intake| {
                intake.severity == RequirementSeverity::P1
                    && intake.disposition == IntakeDisposition::Check(row.check_id.clone())
            })
        {
            return Err(invalid("a P1 check discharges no P1 intake"));
        }
    }
    Ok(intakes)
}

/// Creates an unexecuted registry from [`RequirementGraph::canonical`].
///
/// Every entry carries the canonical traceability and remains NOT_RUN until an
/// identified external producer supplies evidence. The declarations can gain
/// evidence, never different requirements, implementations or tests.
///
/// # Errors
///
/// A malformed compiled requirement graph.
pub fn registry_template(release: &ReleaseBundle) -> Result<RegistryDocument, ReleaseError> {
    let graph = RequirementGraph::canonical()?;
    let checks = graph
        .rows()
        .map(|row| CheckRecordDraft {
            check_id: row.check_id.as_str().to_owned(),
            requirement_refs: row
                .requirement_refs
                .iter()
                .map(|value| value.as_str().to_owned())
                .collect(),
            ladder_stage: row.ladder_stage.code().into(),
            implementation_paths: row
                .implementation_paths
                .iter()
                .map(|value| value.as_str().to_owned())
                .collect(),
            test_ids: row
                .test_ids
                .iter()
                .map(|value| value.as_str().to_owned())
                .collect(),
            evidence_refs: Vec::new(),
            release_bundle_id: release.release_bundle_id().to_string(),
            release_bundle_identity: release.identity().as_str().into(),
            status: CheckStatus::NotRun.code().into(),
            owner: "external:unassigned".into(),
            last_verified_at_ns: 0,
            required: true,
        })
        .collect();
    Ok(RegistryDocument {
        schema: "platform_check_registry.v1".into(),
        checks,
    })
}

/// Validates content-addressed evidence and delegates the acceptance verdict to
/// [`PlatformAcceptance::report`]. No commands, broker calls or clocks are read.
///
/// # Errors
/// A malformed registry, a removed/weakened mandatory declaration, a row
/// outside the canonical graph, or a row whose traceability differs from it.
/// Missing evidence instead yields NOT_RUN; corrupt evidence yields FAIL in the
/// report.
pub fn verify(
    mut release: ReleaseBundle,
    document: RegistryDocument,
    objects: &BTreeMap<String, Vec<u8>>,
) -> Result<Verification, ReleaseError> {
    if document.schema != "platform_check_registry.v1" {
        return Err(invalid("unknown registry schema"));
    }
    let graph = RequirementGraph::canonical()?;
    let mut declared = CheckRegistry::new(ImpactGraph::new());
    for row in &document.checks {
        declared.append(CheckRecord::try_from(row.clone())?)?;
    }
    for expected in graph.rows() {
        let row = declared.get(expected.check_id()).ok_or_else(|| {
            invalid("missing mandatory registry declaration; use --init-registry")
        })?;
        if !row.is_required() || row.ladder_stage() != expected.ladder_stage() {
            return Err(invalid("mandatory registry declaration weakened"));
        }
        if !RequirementGraph::matches(expected, row) {
            return Err(invalid(
                "registry traceability differs from the canonical requirement graph",
            ));
        }
    }
    if declared.len() != graph.rows().count() {
        return Err(invalid(
            "registry declares a check outside the canonical requirement graph",
        ));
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
    let mut resolved = Vec::with_capacity(document.checks.len());
    for mut row in document.checks {
        let claimed = CheckStatus::from_code(&row.status)?;
        if claimed == CheckStatus::Pass
            && let EvidenceRule::Unverifiable(report) = EvidenceRule::of(&row.check_id)
        {
            diagnostics.push(format!(
                "{}: no {report} verifier exists in this build; an attestation cannot make \
                 this check PASS",
                row.check_id
            ));
        }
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
        resolved.push(row);
    }
    // The three §14 meta-checks are graded by this bundle's coverage of the
    // canonical graph. The probe runs the same acceptance rules the final
    // document uses, so "own bundle", staleness and evidence availability mean
    // exactly what they mean in the published report.
    for intake in graph.intakes() {
        match intake.disposition() {
            IntakeDisposition::Unresolved(reason) => diagnostics.push(format!(
                "{} ({}): unresolved intake — {reason}",
                intake.id(),
                intake.severity().code()
            )),
            IntakeDisposition::Superseded {
                evidence,
                superseding: None,
            } => diagnostics.push(format!(
                "{}: superseded ({evidence}) but no superseding check is recorded",
                intake.id()
            )),
            _ => {}
        }
    }
    let (probe, _) = PlatformAcceptance::report(&release, &build(&resolved)?);
    for row in &mut resolved {
        let Some(derivation) = graph
            .row(&CheckId::new(row.check_id.clone())?)
            .and_then(|canonical| canonical.derivation)
        else {
            continue;
        };
        let derived = derive(derivation, &graph, &probe);
        if let Some(reason) = lower(row, derived)? {
            diagnostics.push(reason);
        }
    }
    let registry = build(&resolved)?;
    let (acceptance, refusals) = PlatformAcceptance::report(&release, &registry);
    diagnostics.extend(refusals.into_iter().map(|error| error.to_string()));
    Ok(Verification {
        release,
        registry,
        acceptance,
        diagnostics,
    })
}

fn build(rows: &[CheckRecordDraft]) -> Result<CheckRegistry, ReleaseError> {
    let mut registry = CheckRegistry::new(ImpactGraph::new());
    for row in rows {
        registry.append(CheckRecord::try_from(row.clone())?)?;
    }
    Ok(registry)
}

/// §14's terminal meta-checks, computed from graph coverage.
///
/// FAIL when a covered requirement was observed and did not pass; NOT_RUN when
/// one was never observed under this bundle — §5's *NOT_RUN != PASS* applies to
/// the summary exactly as it applies to the rows it summarises.
fn derive(
    derivation: Derivation,
    graph: &RequirementGraph,
    probe: &PlatformAcceptance,
) -> CheckStatus {
    // The intake map first: an intake with no implementation and test keeps
    // its severity's verdict from passing, and a supersession without the
    // check that took it over leaves traceability incomplete (IN-0099).
    let open = graph.intakes().iter().any(|intake| match derivation {
        Derivation::P0UnresolvedZero => {
            intake.severity == RequirementSeverity::P0
                && matches!(intake.disposition, IntakeDisposition::Unresolved(_))
        }
        Derivation::RequiredP1Policy => {
            intake.severity == RequirementSeverity::P1
                && matches!(intake.disposition, IntakeDisposition::Unresolved(_))
        }
        Derivation::Traceability => matches!(
            intake.disposition,
            IntakeDisposition::Superseded {
                superseding: None,
                ..
            }
        ),
    });
    let mut observed = if open {
        CheckStatus::NotRun
    } else {
        CheckStatus::Pass
    };
    let mut covered = 0_usize;
    for row in graph.rows().filter(|row| row.derivation.is_none()) {
        match derivation {
            Derivation::P0UnresolvedZero if row.severity != RequirementSeverity::P0 => continue,
            Derivation::RequiredP1Policy if row.severity != RequirementSeverity::P1 => continue,
            _ => {}
        }
        covered += 1;
        let Some(entry) = probe
            .checks()
            .iter()
            .find(|entry| entry.check_id() == row.check_id())
        else {
            return CheckStatus::Fail;
        };
        let current = match derivation {
            // Traceability asks a different question of the same row: is this
            // requirement bound to evidence that belongs to this bundle?
            Derivation::Traceability if entry.evidence().is_empty() => CheckStatus::NotRun,
            Derivation::Traceability => CheckStatus::Pass,
            _ => entry.status(),
        };
        observed = match (observed, current) {
            (CheckStatus::Fail, _) | (_, CheckStatus::Fail) => CheckStatus::Fail,
            (CheckStatus::NotRun, _)
            | (_, CheckStatus::NotRun)
            | (CheckStatus::Stale, _)
            | (_, CheckStatus::Stale) => CheckStatus::NotRun,
            (CheckStatus::Pass, CheckStatus::Pass) => CheckStatus::Pass,
        };
    }
    // A summary of nothing is not a pass (GPT-AUTO-CHECK B-0057 P0-1: a graph
    // with no P1 row made the P1 policy PASS vacuously).
    if covered == 0 && observed == CheckStatus::Pass {
        return CheckStatus::NotRun;
    }
    observed
}

/// Applies a derived verdict to a declared row. Derivation only ever lowers:
/// it cannot turn an operator's FAIL or STALE into a pass, and it cannot
/// invent evidence.
fn lower(row: &mut CheckRecordDraft, derived: CheckStatus) -> Result<Option<String>, ReleaseError> {
    let claimed = CheckStatus::from_code(&row.status)?;
    match derived {
        CheckStatus::Fail if claimed != CheckStatus::Fail => {
            row.status = CheckStatus::Fail.code().into();
        }
        CheckStatus::NotRun if claimed == CheckStatus::Pass => {
            row.status = CheckStatus::NotRun.code().into();
            row.evidence_refs.clear();
        }
        _ => return Ok(None),
    }
    Ok(Some(format!(
        "{}: derived from canonical requirement graph coverage ({derived})",
        row.check_id
    )))
}

/// How a check's PASS is decided (GPT-AUTO-CHECK A-0002 P0-1).
///
/// An attestation binds a claim to a producer, a bundle and a time; it does not
/// say what was observed. A row may therefore only pass through the canonical
/// report its requirement is discharged by, checked by this module. A check
/// whose canonical report has no verifier in this build — the five-day soak,
/// the fault suite, the Shadow and live-ready-dry gates, the legacy-retire and
/// defect observations — cannot be declared PASS here by any payload: it stays
/// NOT_RUN until its verifier exists, and a FAIL it records is still a FAIL.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum EvidenceRule {
    /// Exactly one `verify_repo.v1` report (`scripts/verify_repo.py`).
    VerifyRepo,
    /// The row is discharged by its tests running green on this bundle's
    /// clean source: exactly one `verify_repo.v1` report whose eight steps
    /// resolve to PASS.
    TestSuite,
    /// The ReleaseBundle is its own evidence: [`ReleaseBundle::promotable`].
    BundleFixed,
    /// A §14 terminal meta-check, derived from graph coverage.
    Derived,
    /// No canonical verifier for this check's report exists in this build.
    Unverifiable(&'static str),
}

impl EvidenceRule {
    /// The rule for `check_id`. Unknown ids get no verifier.
    pub fn of(check_id: &str) -> EvidenceRule {
        const TESTED_GROUPS: [&str; 8] = [
            "10_CONTRACT",
            "20_KERNEL",
            "30_STRATEGY",
            "40_LIFECYCLE",
            "50_DATA",
            "60_HUMAN_OPS",
            "70_VALIDATION",
            "100_COMPOSITE",
        ];
        // A P1 policy row is one intake's implementation and tests.
        if check_id.starts_with("P100.P1.") {
            return EvidenceRule::TestSuite;
        }
        if let Some(group) = check_id.strip_prefix("P100.GROUP.") {
            return match group {
                "80_SHADOW" => EvidenceRule::Unverifiable("Shadow gate report"),
                "90_FAULT_SOAK" => EvidenceRule::Unverifiable("fault suite / soak report"),
                "95_LEGACY_RELEASE" => EvidenceRule::Unverifiable("legacy retire observation"),
                _ if TESTED_GROUPS.contains(&group) => EvidenceRule::TestSuite,
                _ => EvidenceRule::Unverifiable("no canonical report"),
            };
        }
        if check_id.starts_with("P100.LIVE_READY_DRY.") {
            return EvidenceRule::Unverifiable("live-ready dry probe report");
        }
        if check_id.starts_with("P100.SHADOW_COMPLETE.") {
            return EvidenceRule::Unverifiable("Shadow gate report");
        }
        match check_id.strip_prefix("P100.PLATFORM_100.") {
            Some("CANONICAL_P0_UNRESOLVED_ZERO")
            | Some("REQUIRED_P1_POLICY_SATISFIED")
            | Some("TRACEABILITY_COMPLETE") => EvidenceRule::Derived,
            Some("VERIFY_REPO_PASS") => EvidenceRule::VerifyRepo,
            Some("RELEASE_BUNDLE_FIXED") => EvidenceRule::BundleFixed,
            Some("FIVE_DAY_SOAK_PASS") => {
                EvidenceRule::Unverifiable("five-day soak report (recorded host samples)")
            }
            Some("SHADOW_COMPLETE_PASS") => EvidenceRule::Unverifiable("Shadow gate report"),
            Some("LIVE_READY_DRY_PASS") => {
                EvidenceRule::Unverifiable("live-ready dry probe report")
            }
            Some("LEGACY_PATH_AUTHORITY_ZERO") => {
                EvidenceRule::Unverifiable("legacy retire observation")
            }
            Some("REQUIRED_CAPABILITY_READY") => {
                EvidenceRule::Unverifiable("capability readiness report")
            }
            Some("S0_S1_S2_DEFECTS_ZERO") => EvidenceRule::Unverifiable("defect ledger"),
            Some("BROKER_WRITE_PHYSICALLY_LOCKED") => {
                EvidenceRule::Unverifiable("broker write lock observation")
            }
            _ => EvidenceRule::Unverifiable("no canonical report"),
        }
    }
}

fn check_evidence(
    release: &ReleaseBundle,
    row: &CheckRecordDraft,
    objects: &BTreeMap<String, Vec<u8>>,
) -> Result<CheckStatus, ReleaseError> {
    let rule = EvidenceRule::of(&row.check_id);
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
        match rule {
            EvidenceRule::VerifyRepo | EvidenceRule::TestSuite => {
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
            EvidenceRule::BundleFixed => match release.promotable() {
                Ok(()) => (),
                Err(ReleaseError::SupplyChainNotVerified) => missing = true,
                Err(_) => status = CheckStatus::Fail,
            },
            // Its own verdict is overwritten by graph coverage in `verify`.
            EvidenceRule::Derived => (),
            // Whatever is attached, it is not a report this build can check.
            EvidenceRule::Unverifiable(_) => missing = true,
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
    name: String,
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
    let named: Vec<(u8, &str)> = report
        .steps
        .iter()
        .map(|step| (step.id, step.name.as_str()))
        .collect();
    if named != VERIFY_REPO_STEPS {
        return Err(invalid(
            "verify_repo steps are not scripts/verify_repo.py::STEPS (id and name, in order)",
        ));
    }
    let mut status = CheckStatus::Pass;
    for step in &report.steps {
        let current = CheckStatus::from_code(&step.status)?;
        if current == CheckStatus::Stale || step.command.is_empty() {
            return Err(invalid("invalid verify_repo step status/commands"));
        }
        // The producer records either a rendered argv or one of its multi-word
        // labels, so an observed step always carries commands with arguments.
        // A bare token is a placeholder, not something this repository ran.
        if current != CheckStatus::NotRun
            && step
                .command
                .iter()
                .any(|command| !command.trim().contains(char::is_whitespace))
        {
            return Err(invalid(
                "verify_repo step reports an observation with a placeholder command",
            ));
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
