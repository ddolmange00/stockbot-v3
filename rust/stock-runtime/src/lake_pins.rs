//! Evidence-derived `lake_pins.v1` (S8 E/G). Pure: no filesystem or providers.
//!
//! Historical generation ids are opaque; guessing a partition from `gen-bars-7`
//! is unsafe. New lake reads record [`LakeGenerationRef::generation_id`] in BOTH
//! the trial and capsule. This binds the full address into the existing trial
//! hash without changing historical trial identities. Unmapped legacy ids fail.
//!
//! The caller supplies a complete, current registry for ONE lake root and its
//! capsules, as a `lake_pin_evidence.v1` document. A digest binds the snapshot;
//! it is not a signature or proof of freshness. No store holds trials or
//! capsules since runtime generation 29 (FIX-1025 B7: `trial_registry`,
//! `trial_lake_pin` and `repro_capsules` dropped), so no process produces that
//! document today; lake GC of the collector's datasets reads none
//! (`stock-stream` `lake_gc`, retention windows and reader grace).
//!
//! A generation leaves the local pin set only when every trial that read it is
//! covered by capsules whose restore evidence for it passes
//! [`ReproCapsule::retention_may_delete`] (`IN-0098`, `ARCHITECTURE.md` §6
//! ⓒ/ⓔ: local deletion follows *verified* archive evidence). A recorded
//! location and checksum is not verification, and no verified-restore producer
//! exists yet, so today nothing a trial read is ever released (GPT-AUTO-CHECK
//! 0065-A P0-1). When release does become possible, a partition whose
//! generations are all archived is emitted as an explicit empty entry — that is
//! a decision, and it is not the same fact as an absent entry.
//!
//! **No reads in flight.** The runner's journal carry used to name the lake
//! generations an open run had read before its trial registered, and they were
//! pinned as in-flight reads. The runner journals nothing since FIX-1025 (B3),
//! so the evidence is the registry and its capsules alone (B5).

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU64;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::replay::{NO_RNG_ALGORITHM, NO_RNG_SEED, NO_RNG_STREAM_PARTITION};
use crate::{ReproCapsule, TrialRegistry, TrialSpec, TrialSpecHash};

/// Existing consumer schema. No evidence fields may be added to this document.
pub const LAKE_PINS_SCHEMA: &str = "lake_pins.v1";
/// Typed generation id encoding carried by the existing trial/capsule fields.
pub const LAKE_GENERATION_SCHEMA: &str = "lake_generation.v1";
/// Transport of authoritative trial rows and capsules, not a pin mapping table.
pub const LAKE_PIN_EVIDENCE_SCHEMA: &str = "lake_pin_evidence.v1";

/// Refusal to produce or trust pins; callers must skip GC on every error.
#[derive(Debug, thiserror::Error)]
pub enum LakePinsError {
    /// Malformed or unknown wire fields/types.
    #[error("invalid lake pin JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// Incomplete or conflicting authoritative evidence.
    #[error("invalid lake pin evidence: {0}")]
    Evidence(String),
}

fn refuse(reason: impl Into<String>) -> LakePinsError {
    LakePinsError::Evidence(reason.into())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GenerationWire {
    schema_version: String,
    dataset: String,
    partition: String,
    generation: NonZeroU64,
}

/// A complete partition-scoped lake address, recorded as evidence before hashing
/// a trial. Private fields prevent a mapping from changing after validation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LakeGenerationRef(GenerationWire);

impl LakeGenerationRef {
    /// Makes a reference to an actual read. The caller must supply its address;
    /// no dataset, partition or generation is inferred.
    ///
    /// # Errors
    /// Rejects generation zero, missing mappings and nonportable path segments.
    pub fn new(dataset: &str, partition: &str, generation: u64) -> Result<Self, LakePinsError> {
        // A deliberately narrow, portable address grammar. No glob, traversal,
        // separator aliases, drive names, reserved lake paths or whitespace.
        fn segment(value: &str) -> bool {
            let stem = value
                .split('.')
                .next()
                .unwrap_or_default()
                .to_ascii_uppercase();
            !value.is_empty()
                && value != "."
                && value != ".."
                && !value.ends_with('.')
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_=-.".contains(&b))
                && ![
                    "CURRENT",
                    "_lock",
                    "_lock.tmp",
                    "_manifests",
                    "_tmp",
                    "_quarantine",
                ]
                .iter()
                .any(|name| value.eq_ignore_ascii_case(name))
                && !value.to_ascii_lowercase().starts_with("gen-")
                && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                && !((stem.starts_with("COM") || stem.starts_with("LPT"))
                    && stem.len() == 4
                    && matches!(stem.as_bytes()[3], b'1'..=b'9'))
        }
        if !segment(dataset)
            || !partition.split('/').all(segment)
            || partition.split('/').next() == Some(dataset)
        {
            return Err(refuse("missing or unsafe dataset/partition mapping"));
        }
        Ok(Self(GenerationWire {
            schema_version: LAKE_GENERATION_SCHEMA.into(),
            dataset: dataset.into(),
            partition: partition.into(),
            generation: NonZeroU64::new(generation)
                .ok_or_else(|| refuse("generation must be positive"))?,
        }))
    }

    /// Strictly reads a recorded generation id. Opaque legacy ids are rejected.
    ///
    /// # Errors
    /// Rejects unknown fields/schema, malformed numbers and noncanonical ids.
    pub fn parse(id: &str) -> Result<Self, LakePinsError> {
        let wire: GenerationWire = serde_json::from_str(id)?;
        if wire.schema_version != LAKE_GENERATION_SCHEMA {
            return Err(refuse("unknown lake generation schema"));
        }
        let reference = Self::new(&wire.dataset, &wire.partition, wire.generation.get())?;
        if reference.generation_id()? != id {
            return Err(refuse("generation id must use canonical serialization"));
        }
        Ok(reference)
    }

    /// Canonical id to put into `TrialSpecDraft.data_generations` and
    /// `ReproCapsuleDraft.dataset_generation_ids` before registering the trial.
    ///
    /// # Errors
    /// Propagates serialization errors.
    pub fn generation_id(&self) -> Result<String, LakePinsError> {
        Ok(serde_json::to_string(&self.0)?)
    }
}

/// Serialization/copy boundary for a complete authoritative snapshot. All
/// semantic validation is in [`produce_lake_pins`], also used by native callers.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LakePinEvidence {
    schema_version: String,
    trials: Vec<TrialSpec>,
    capsules: Vec<ReproCapsule>,
}

impl LakePinEvidence {
    /// Copies the entire registry, never a selected subset of its rows.
    pub fn new(registry: &TrialRegistry, capsules: Vec<ReproCapsule>) -> Self {
        Self {
            schema_version: LAKE_PIN_EVIDENCE_SCHEMA.into(),
            trials: registry.iter().map(|(_, spec)| spec.clone()).collect(),
            capsules,
        }
    }

    /// Reconstitutes the registry and calls the canonical typed producer.
    ///
    /// # Errors
    /// Rejects unknown schemas or invalid/conflicting/missing evidence.
    pub fn produce(&self) -> Result<LakePins, LakePinsError> {
        if self.schema_version != LAKE_PIN_EVIDENCE_SCHEMA {
            return Err(refuse("unknown lake pin evidence schema"));
        }
        let mut registry = TrialRegistry::new();
        for trial in &self.trials {
            registry.register(trial.clone());
        }
        produce_from_registry(&registry, &self.capsules)
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PinEntry {
    dataset: String,
    partition: String,
    pinned_generations: Vec<u64>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PinRegistry {
    schema_version: String,
    entries: Vec<PinEntry>,
}

/// A producer result bound to the complete trial/repro evidence snapshot.
/// Cannot be deserialized or constructed from an operator-authored pin list.
#[derive(Debug)]
pub struct LakePins {
    registry: PinRegistry,
    binding_sha256: String,
}

impl LakePins {
    /// Existing `lake_pins.v1` bytes: fixed field order, sorted partitions and
    /// numerically sorted, deduplicated generations. No trailing newline.
    ///
    /// # Errors
    /// Propagates serialization errors.
    pub fn canonical_json(&self) -> Result<String, LakePinsError> {
        Ok(serde_json::to_string(&self.registry)?)
    }

    /// SHA-256 of the domain-separated output AND full authoritative evidence.
    /// Retain this alongside exported bytes; a file's own hash is not authority.
    pub fn binding_sha256(&self) -> &str {
        &self.binding_sha256
    }

    /// Binds the snapshot to the host's canonical lake root. The authority
    /// owner must deliver this checkpoint independently of untrusted exports.
    /// A self-supplied digest cannot establish freshness or completeness.
    ///
    /// # Errors
    /// Refuses a missing root identity.
    pub fn binding_for_root(&self, canonical_root: &str) -> Result<String, LakePinsError> {
        if canonical_root.trim().is_empty() {
            return Err(refuse("missing lake root identity"));
        }
        let bytes = serde_json::to_vec(&(
            "lake_pins_root_binding.v1",
            canonical_root,
            &self.binding_sha256,
        ))?;
        Ok(hex::encode(Sha256::digest(bytes)))
    }

    /// Checks a separately trusted, current authority checkpoint before GC.
    ///
    /// # Errors
    /// Refuses foreign roots, stale snapshots and tampering, including changes
    /// that leave the resulting generation list unchanged.
    pub fn verify_binding_for_root(
        &self,
        canonical_root: &str,
        expected_binding: &str,
    ) -> Result<(), LakePinsError> {
        if self.binding_for_root(canonical_root)? != expected_binding {
            return Err(refuse(
                "stale, foreign or tampered lake pin evidence binding",
            ));
        }
        Ok(())
    }

    /// Compares an export with pins freshly produced from current authority.
    ///
    /// # Errors
    /// Rejects unknown fields/schema, tampering, noncanonical output, or stale
    /// evidence even when the old and new snapshots happen to pin the same data.
    pub fn verify_export(&self, json: &str, binding_sha256: &str) -> Result<(), LakePinsError> {
        let wire: PinRegistry = serde_json::from_str(json)?;
        if wire != self.registry
            || json != self.canonical_json()?
            || binding_sha256 != self.binding_sha256
        {
            return Err(refuse(
                "pin export does not match current trial/repro evidence",
            ));
        }
        Ok(())
    }

    /// Pins for exactly one partition. `None` means unknown — no registered
    /// trial named this partition — and is never permission to collect it or
    /// another one. `Some([])` is the opposite: the partition is accounted for
    /// and every generation a trial read has a verified restore.
    pub fn pinned(&self, dataset: &str, partition: &str) -> Option<&[u64]> {
        self.registry
            .entries
            .iter()
            .find(|entry| entry.dataset == dataset && entry.partition == partition)
            .map(|entry| entry.pinned_generations.as_slice())
    }
}

/// The pin semantics: every generation a registered trial read stays pinned
/// until the archive can give it back. Registration order and duplicate
/// identical refs or capsules do not affect the output. Distinct generations of
/// one partition are judged separately; the same number in different partitions
/// is independent.
///
/// Release is the narrow case and it is a conjunction, not a vote: a generation
/// is dropped from the pin set only when **every** trial that read it has at
/// least one capsule and **all** of that trial's capsules answer
/// [`ReproCapsule::retention_may_delete`] with `Ok` — a verified restore — for
/// that generation (no capsule can yet; see that method). A trial with no capsule, or one capsule out of two
/// missing the reference, keeps the generation pinned — the fail-closed
/// direction, because the cost of a wrong release is data a replay still needs.
///
/// # Errors
/// Fails closed on empty authority, unmapped refs, foreign/stale capsules,
/// mismatched reference sets or shared replay axes. No partial output escapes.
pub fn produce_lake_pins(
    registry: &TrialRegistry,
    capsules: &[ReproCapsule],
) -> Result<LakePins, LakePinsError> {
    if registry.rows() == 0 {
        return Err(refuse(
            "empty trial registry is not evidence of unpinned partitions",
        ));
    }
    produce_from_registry(registry, capsules)
}

/// [`produce_lake_pins`] without its refusal of an empty registry: the producer
/// of a snapshot read whole from the durable store ([`LakePinEvidence::produce`]).
///
/// # Errors
/// As [`produce_lake_pins`].
fn produce_from_registry(
    registry: &TrialRegistry,
    capsules: &[ReproCapsule],
) -> Result<LakePins, LakePinsError> {
    // An empty registry read whole from the durable store (`LakePinEvidence`)
    // is the answer "no trial read anything": nothing is pinned.
    // The typed `produce_lake_pins` keeps refusing an empty registry
    // (정민님 2026-10-23: a Shadow-less paper runner registers no trial, and the
    // refusal kept every superseded US S1/M1 generation — 67 GB in one session).
    // Generation id → the address it decodes to, and the trials that read it.
    // Both keep every referenced partition addressable after the release step,
    // so a partition that loses its last pinned generation is still reported.
    let mut addresses: BTreeMap<String, (String, String, u64)> = BTreeMap::new();
    let mut readers: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut portable_paths = BTreeMap::new();
    let mut trial_evidence = Vec::new();
    let mut trial_ids = BTreeMap::new();
    for (hash, trial) in registry.iter() {
        if trial_ids.insert(trial.trial_id().as_str(), hash).is_some() {
            return Err(refuse("conflicting specifications for one trial id"));
        }
        for id in trial.data_generations() {
            let reference = LakeGenerationRef::parse(id.as_str())?.0;
            let path = (reference.dataset.clone(), reference.partition.clone());
            let folded = (
                reference.dataset.to_ascii_lowercase(),
                reference.partition.to_ascii_lowercase(),
            );
            if portable_paths
                .insert(folded, path.clone())
                .is_some_and(|seen| seen != path)
            {
                return Err(refuse("conflicting case aliases for one lake partition"));
            }
            addresses.insert(
                id.as_str().to_owned(),
                (
                    reference.dataset,
                    reference.partition,
                    reference.generation.get(),
                ),
            );
            readers
                .entry(id.as_str().to_owned())
                .or_default()
                .insert(hash.as_str().to_owned());
        }
        trial_evidence.push((hash.as_str(), trial));
    }
    // Trial → the generations *all* of its capsules can restore. Intersected
    // per capsule, so a second capsule that has not been archived yet takes the
    // generation back out; a trial absent from this map has no capsule at all.
    let mut restorable: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut capsule_evidence = BTreeMap::new();
    for capsule in capsules {
        let hash = TrialSpecHash::parse(capsule.trial_spec_hash())
            .map_err(|err| refuse(err.to_string()))?;
        let trial = registry
            .get(&hash)
            .ok_or_else(|| refuse("foreign or stale capsule trial hash"))?;
        let trial_refs: BTreeSet<_> = trial
            .data_generations()
            .iter()
            .map(|id| id.as_str())
            .collect();
        let capsule_refs: BTreeSet<_> = capsule
            .dataset_generation_ids()
            .iter()
            .map(String::as_str)
            .collect();
        if trial_refs != capsule_refs {
            return Err(refuse(
                "capsule dataset/partition/generation references conflict with trial",
            ));
        }
        if trial.universe_snapshot().as_str() != capsule.universe_snapshot_id()
            || trial.calendar_revision().as_str() != capsule.calendar_revision()
            || trial.corporate_action_revision().as_str() != capsule.corporate_action_revision()
            || trial.cost_model_version().as_str() != capsule.cost_model_version()
            || trial
                .random_seed()
                .is_some_and(|seed| seed != capsule.seed())
            || trial
                .rng_algorithm_version()
                .is_some_and(|rng| rng.as_str() != capsule.rng_algorithm_version())
            || trial
                .stream_partition_version()
                .is_some_and(|stream| stream.as_str() != capsule.stream_partition_version())
        {
            return Err(refuse("capsule shared replay axes conflict with trial"));
        }
        if !capsule_rng_pairs(trial, capsule) {
            return Err(refuse("capsule randomness axes do not pair with the trial"));
        }
        // What this capsule proves can be restored, intersected with what the
        // trial's other capsules prove. `retention_may_delete` is the gate; it
        // is an error whenever there is no *verified* restore, which is the
        // reason retention must keep the local copy.
        let proven: BTreeSet<String> = capsule_refs
            .iter()
            .filter(|id| capsule.retention_may_delete(id).is_ok())
            .map(|id| (*id).to_owned())
            .collect();
        restorable
            .entry(capsule.trial_spec_hash().to_owned())
            .and_modify(|seen| seen.retain(|id| proven.contains(id)))
            .or_insert(proven);
        // The entire capsule (including restore evidence, release, config and
        // both tape hashes) participates, even axes not present in TrialSpec.
        // Reference/restore order is not capsule identity. Keep every other
        // axis, including future serialized fields, in the binding.
        let mut normalized = serde_json::to_value(capsule)?;
        normalized["dataset_generation_ids"] = serde_json::to_value(capsule_refs)?;
        let mut restores: Vec<_> = capsule.dataset_restores().iter().collect();
        restores.sort_by_key(|restore| restore.generation_id());
        normalized["dataset_restores"] = serde_json::to_value(restores)?;
        let encoded = serde_json::to_string(&normalized)?;
        let key = (capsule.trial_spec_hash(), capsule.replay_mode());
        if let Some(previous) = capsule_evidence.insert(key, encoded.clone())
            && previous != encoded
        {
            return Err(refuse("conflicting capsules for one trial and replay mode"));
        }
    }
    let mut pins: BTreeMap<(String, String), BTreeSet<u64>> = BTreeMap::new();
    for (id, (dataset, partition, generation)) in addresses {
        let archived = readers.get(&id).is_some_and(|trials| {
            trials
                .iter()
                .all(|trial| archive_covers(&restorable, trial, &id))
        });
        let entry = pins.entry((dataset, partition)).or_default();
        if !archived {
            entry.insert(generation);
        }
    }
    let document = PinRegistry {
        schema_version: LAKE_PINS_SCHEMA.into(),
        entries: pins
            .into_iter()
            .map(|((dataset, partition), generations)| PinEntry {
                dataset,
                partition,
                pinned_generations: generations.into_iter().collect(),
            })
            .collect(),
    };
    let capsule_evidence: Vec<_> = capsule_evidence.into_values().collect();
    let binding = serde_json::to_vec(&(
        "lake_pins_binding.v1",
        &document,
        trial_evidence,
        capsule_evidence,
    ))?;
    Ok(LakePins {
        registry: document,
        binding_sha256: hex::encode(Sha256::digest(binding)),
    })
}

/// Whether one trial's capsules all carry verified restore evidence for one
/// generation.
///
/// A trial absent from `restorable` has no capsule at all, which is `false`:
/// "nobody said it cannot be restored" is not evidence that it can be. The
/// local original may only be deleted after the archive is verified
/// (`ARCHITECTURE.md` §6 ⓔ). A capsule's `dataset_restores` entry — a location
/// plus a checksum — is what the archive *claims*; it is not the verification
/// (GPT-AUTO-CHECK 0065-A P0-1), and [`ReproCapsule::retention_may_delete`]
/// refuses it until a verified-restore producer exists, so `restorable` holds
/// no generation today.
fn archive_covers(
    restorable: &BTreeMap<String, BTreeSet<String>>,
    trial_spec_hash: &str,
    generation_id: &str,
) -> bool {
    restorable
        .get(trial_spec_hash)
        .is_some_and(|proven| proven.contains(generation_id))
}

/// Whether a capsule's randomness axes pair with its trial's: a trial that
/// declares no seed ⇔ the capsule states exactly the no-randomness triple
/// ([`NO_RNG_SEED`], [`NO_RNG_ALGORITHM`], [`NO_RNG_STREAM_PARTITION`]); a
/// trial that declares RNG ⇒ the capsule states that same triple and never
/// claims [`NO_RNG_ALGORITHM`].
pub fn capsule_rng_pairs(trial: &TrialSpec, capsule: &ReproCapsule) -> bool {
    match (
        trial.random_seed(),
        trial.rng_algorithm_version(),
        trial.stream_partition_version(),
    ) {
        (None, None, None) => {
            capsule.seed() == NO_RNG_SEED
                && capsule.rng_algorithm_version() == NO_RNG_ALGORITHM
                && capsule.stream_partition_version() == NO_RNG_STREAM_PARTITION
        }
        (Some(seed), Some(rng), Some(stream)) => {
            capsule.rng_algorithm_version() != NO_RNG_ALGORITHM
                && capsule.seed() == seed
                && capsule.rng_algorithm_version() == rng.as_str()
                && capsule.stream_partition_version() == stream.as_str()
        }
        // `TrialSpec` refuses a partly declared triple.
        _ => false,
    }
}
