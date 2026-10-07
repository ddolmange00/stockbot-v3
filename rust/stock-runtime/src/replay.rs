//! Replay modes, replay hash and reproducibility capsule
//! (`plan/impl/IMP-70-VALIDATION.md` §9, §11, §12).
//!
//! A [`DecisionTape`] says what a run decided. This
//! module says *which run it was*: [`ReplayHashInput`] enumerates every axis
//! that can change a decision, [`ReplayHash`] collapses them into one digest,
//! and [`ReproCapsule`] is the manifest that lets a fresh workspace run the
//! same experiment again (§12).
//!
//! The pair is what makes `PLAN.md` S8 §G's acceptance checkable: "동일 Tape +
//! ABI/seed → 동일 intent hash" and "divergence 0 또는 사유 설명 100%". §11
//! states the rule in one sentence — *같은 replay hash인데 결과가 다르면
//! determinism failure* — and [`DeterminismVerdict`] is that sentence as a
//! type: the failure variant cannot be constructed unless the two replay
//! hashes were equal, so "the inputs differed" can never be filed as a
//! determinism bug and a determinism bug can never be explained away as
//! different inputs.
//!
//! # Framing
//!
//! Every digest here uses the project's `<utf8 byte length>:<value>` framing —
//! see [`crate::tape`]'s module docs for why it is re-implemented rather than
//! called. Field order is fixed by the code below and pinned by
//! `golden_tape_replay::replay_hash_pinned_digest`.

use sha2::{Digest, Sha256};

use crate::error::TapeError;
use crate::event::EventId;
use crate::tape::{
    DecisionTape, NumericTolerance, TapeDiff, framed, framed_option, non_blank, sha256_hex,
};

/// Rule id that leads every [`ReplayHash`] input.
pub const REPLAY_HASH_RULE_ID: &str = "replay_hash.v2";

/// The seed of a replay that consumes no randomness. [`ReplayHash`] and
/// [`ReproCapsule`] name a seed, a generator and a stream rule for every run;
/// a run whose trial declares none (`TrialSpec::random_seed` `None` — the
/// runner's kernel drives no seeded component) states exactly these three
/// ([`NO_RNG_SEED`], [`NO_RNG_ALGORITHM`], [`NO_RNG_STREAM_PARTITION`]), and
/// `lake_pins::capsule_rng_pairs` holds the pairing both ways: no other
/// triple for such a trial, never this one for a trial that declares RNG.
pub const NO_RNG_SEED: u64 = 0;
/// The generator of a replay that consumes no randomness ([`NO_RNG_SEED`]).
pub const NO_RNG_ALGORITHM: &str = "NO_RNG.v1";
/// The stream rule of a replay that consumes no randomness ([`NO_RNG_SEED`]).
pub const NO_RNG_STREAM_PARTITION: &str = "SINGLE_STREAM.v1";

/// The ordering rule `IN-0021` froze, as the string a replay hash records.
///
/// It names the sort `stock_domain::time::OrderingKey` implements. If that sort
/// ever changes, this string changes with it and every replay hash moves —
/// which is the point: a run ordered by a different rule is a different run,
/// even when every other input is identical.
pub const ORDERING_RULE_V1: &str =
    "ordering_key.v1:engine_delivery_seq>priority_class>source_seq>stable_id";

// ── replay modes ─────────────────────────────────────────────────────────────

/// The three replay modes of `IMP-70` §9.
///
/// §9 requires the mode to be engraved in the result and in the manifest, which
/// is why [`ReproCapsule`] carries one: the same tape replayed under
/// [`ReplayMode::IdealPit`] and under [`ReplayMode::Delivery`] answers two
/// different questions, and a capsule that did not name the mode could restore
/// into the wrong one.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum ReplayMode {
    /// Decisions taken on `available_at`, with provider and network delay
    /// removed. Answers "was the logic right, given what was knowable?".
    #[serde(rename = "IDEAL_PIT_REPLAY")]
    IdealPit,
    /// The real ingest/delivery sequence, delays included.
    #[serde(rename = "DELIVERY_REPLAY")]
    Delivery,
    /// Scheduler, deadlines and adapter shape reproduced, broker side effects
    /// zero.
    #[serde(rename = "SHADOW_REPLAY")]
    Shadow,
}

impl ReplayMode {
    /// Every mode, in declaration order.
    pub const ALL: [ReplayMode; 3] = [
        ReplayMode::IdealPit,
        ReplayMode::Delivery,
        ReplayMode::Shadow,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            ReplayMode::IdealPit => "IDEAL_PIT_REPLAY",
            ReplayMode::Delivery => "DELIVERY_REPLAY",
            ReplayMode::Shadow => "SHADOW_REPLAY",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    ///
    /// # Errors
    ///
    /// [`TapeError::UnknownCode`] for anything that is not one of the three.
    pub fn from_code(code: &str) -> Result<ReplayMode, TapeError> {
        ReplayMode::ALL
            .into_iter()
            .find(|mode| mode.code() == code)
            .ok_or_else(|| TapeError::UnknownCode(code.to_string()))
    }
}

impl core::fmt::Display for ReplayMode {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

// ── replay hash ──────────────────────────────────────────────────────────────

/// Named, unvalidated inputs for a [`ReplayHashInput`].
///
/// A struct literal rather than a sixteen-argument constructor: the fields are
/// interchangeable `String`s, so positional construction is exactly the shape
/// where a `cost_model_version` silently lands in `fill_model_version`. Nothing
/// consumes a draft except [`ReplayHashInput::try_from`], which validates every
/// axis.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayHashDraft {
    /// Ids of the events this replay consumed, in tape order.
    pub event_tape_ids: Vec<EventId>,
    /// `decision_semantic_fingerprint.v1` of the strategy ABI under replay.
    pub semantic_fingerprint: String,
    /// Seed handed to every stochastic component.
    pub seed: u64,
    /// The named, portable generator the seed drives (`IN-0083`: a seed
    /// alone reproduces nothing if the algorithm behind it may change).
    pub rng_algorithm_version: String,
    /// How stochastic streams are partitioned across components/workers
    /// (`IN-0083` stable stream partitioning), so worker count or order
    /// cannot move a sample.
    pub stream_partition_version: String,
    /// The ordering rule in force — normally [`ORDERING_RULE_V1`].
    pub ordering_rule: &'static str,
    /// Engine build identity.
    pub engine_build: String,
    /// Release bundle this replay ran under, when it ran under one.
    pub release_bundle_id: Option<String>,
    /// Numeric contract the engine computed under.
    pub numeric_mode: String,
    /// Fill model version (`IMP-80` §3).
    pub fill_model_version: String,
    /// Cost model version.
    pub cost_model_version: String,
    /// Corporate-action revision.
    pub corporate_action_revision: String,
    /// Calendar revision.
    pub calendar_revision: String,
    /// Hash of the account state the replay started from.
    pub initial_account_state_hash: String,
    /// Hash of the adapter capability profile.
    pub adapter_capability_profile_hash: String,
    /// Hash of the runtime configuration.
    pub runtime_config_hash: String,
}

/// Every axis `IMP-70` §11 says can change a replay's result.
///
/// Fields are private and [`ReplayHashInput::try_from`] is the only way to
/// build one, so a hash cannot be derived from a blank engine build or a
/// truncated config hash — an under-specified identity is the one failure a
/// replay hash cannot recover from, because two genuinely different runs would
/// then agree and the determinism check would pass by accident.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayHashInput {
    event_tape_ids: Vec<EventId>,
    semantic_fingerprint: String,
    seed: u64,
    rng_algorithm_version: String,
    stream_partition_version: String,
    ordering_rule: &'static str,
    engine_build: String,
    release_bundle_id: Option<String>,
    numeric_mode: String,
    fill_model_version: String,
    cost_model_version: String,
    corporate_action_revision: String,
    calendar_revision: String,
    initial_account_state_hash: String,
    adapter_capability_profile_hash: String,
    runtime_config_hash: String,
}

impl TryFrom<ReplayHashDraft> for ReplayHashInput {
    type Error = TapeError;

    /// # Errors
    ///
    /// [`TapeError::InvalidField`] for an empty event tape, a blank version or
    /// revision string, a blank `Some` release bundle, or any of the four hash
    /// axes that is not 64 lower-case hex.
    fn try_from(draft: ReplayHashDraft) -> Result<Self, Self::Error> {
        if draft.event_tape_ids.is_empty() {
            return Err(TapeError::invalid(
                "replay_hash.event_tape_ids",
                "must name at least one event",
            ));
        }
        if draft.ordering_rule.trim().is_empty() {
            return Err(TapeError::invalid(
                "replay_hash.ordering_rule",
                "must not be blank",
            ));
        }
        let ordering_rule = draft.ordering_rule;
        let release_bundle_id = match draft.release_bundle_id {
            None => None,
            Some(value) => Some(non_blank("replay_hash.release_bundle_id", value)?),
        };
        Ok(ReplayHashInput {
            event_tape_ids: draft.event_tape_ids,
            semantic_fingerprint: sha256_hex(
                "replay_hash.semantic_fingerprint",
                draft.semantic_fingerprint,
            )?,
            seed: draft.seed,
            rng_algorithm_version: non_blank(
                "replay_hash.rng_algorithm_version",
                draft.rng_algorithm_version,
            )?,
            stream_partition_version: non_blank(
                "replay_hash.stream_partition_version",
                draft.stream_partition_version,
            )?,
            ordering_rule,
            engine_build: non_blank("replay_hash.engine_build", draft.engine_build)?,
            release_bundle_id,
            numeric_mode: non_blank("replay_hash.numeric_mode", draft.numeric_mode)?,
            fill_model_version: non_blank(
                "replay_hash.fill_model_version",
                draft.fill_model_version,
            )?,
            cost_model_version: non_blank(
                "replay_hash.cost_model_version",
                draft.cost_model_version,
            )?,
            corporate_action_revision: non_blank(
                "replay_hash.corporate_action_revision",
                draft.corporate_action_revision,
            )?,
            calendar_revision: non_blank("replay_hash.calendar_revision", draft.calendar_revision)?,
            initial_account_state_hash: sha256_hex(
                "replay_hash.initial_account_state_hash",
                draft.initial_account_state_hash,
            )?,
            adapter_capability_profile_hash: sha256_hex(
                "replay_hash.adapter_capability_profile_hash",
                draft.adapter_capability_profile_hash,
            )?,
            runtime_config_hash: sha256_hex(
                "replay_hash.runtime_config_hash",
                draft.runtime_config_hash,
            )?,
        })
    }
}

impl ReplayHashInput {
    /// Ids of the events this replay consumed.
    pub fn event_tape_ids(&self) -> &[EventId] {
        &self.event_tape_ids
    }

    /// The strategy ABI fingerprint under replay.
    pub fn semantic_fingerprint(&self) -> &str {
        &self.semantic_fingerprint
    }

    /// The seed.
    pub const fn seed(&self) -> u64 {
        self.seed
    }

    /// The named generator the seed drives.
    pub fn rng_algorithm_version(&self) -> &str {
        &self.rng_algorithm_version
    }

    /// The stream partitioning rule.
    pub fn stream_partition_version(&self) -> &str {
        &self.stream_partition_version
    }

    /// The ordering rule in force.
    pub const fn ordering_rule(&self) -> &'static str {
        self.ordering_rule
    }

    /// Engine build identity.
    pub fn engine_build(&self) -> &str {
        &self.engine_build
    }

    /// Release bundle, if any.
    pub fn release_bundle_id(&self) -> Option<&str> {
        self.release_bundle_id.as_deref()
    }

    /// Numeric contract.
    pub fn numeric_mode(&self) -> &str {
        &self.numeric_mode
    }

    /// Fill model version.
    pub fn fill_model_version(&self) -> &str {
        &self.fill_model_version
    }

    /// Cost model version.
    pub fn cost_model_version(&self) -> &str {
        &self.cost_model_version
    }

    /// Corporate-action revision.
    pub fn corporate_action_revision(&self) -> &str {
        &self.corporate_action_revision
    }

    /// Calendar revision.
    pub fn calendar_revision(&self) -> &str {
        &self.calendar_revision
    }

    /// Hash of the starting account state.
    pub fn initial_account_state_hash(&self) -> &str {
        &self.initial_account_state_hash
    }

    /// Hash of the adapter capability profile.
    pub fn adapter_capability_profile_hash(&self) -> &str {
        &self.adapter_capability_profile_hash
    }

    /// Hash of the runtime configuration.
    pub fn runtime_config_hash(&self) -> &str {
        &self.runtime_config_hash
    }

    /// The framed hash input, in the fixed field order.
    fn hash_input(&self) -> String {
        let mut buf = String::new();
        buf.push_str(REPLAY_HASH_RULE_ID);
        buf.push('\n');
        buf.push_str("event_tape_count=");
        framed(&mut buf, &self.event_tape_ids.len().to_string());
        buf.push('\n');
        for id in &self.event_tape_ids {
            buf.push_str("event_tape_id=");
            framed(&mut buf, id.as_str());
            buf.push('\n');
        }
        for (field, value) in [
            ("semantic_fingerprint", self.semantic_fingerprint.as_str()),
            ("seed", &self.seed.to_string()),
            ("rng_algorithm_version", self.rng_algorithm_version.as_str()),
            (
                "stream_partition_version",
                self.stream_partition_version.as_str(),
            ),
            ("ordering_rule", self.ordering_rule),
            ("engine_build", self.engine_build.as_str()),
        ] {
            buf.push_str(field);
            buf.push('=');
            framed(&mut buf, value);
            buf.push('\n');
        }
        buf.push_str("release_bundle_id=");
        framed_option(&mut buf, self.release_bundle_id.as_deref());
        buf.push('\n');
        for (field, value) in [
            ("numeric_mode", self.numeric_mode.as_str()),
            ("fill_model_version", self.fill_model_version.as_str()),
            ("cost_model_version", self.cost_model_version.as_str()),
            (
                "corporate_action_revision",
                self.corporate_action_revision.as_str(),
            ),
            ("calendar_revision", self.calendar_revision.as_str()),
            (
                "initial_account_state_hash",
                self.initial_account_state_hash.as_str(),
            ),
            (
                "adapter_capability_profile_hash",
                self.adapter_capability_profile_hash.as_str(),
            ),
            ("runtime_config_hash", self.runtime_config_hash.as_str()),
        ] {
            buf.push_str(field);
            buf.push('=');
            framed(&mut buf, value);
            buf.push('\n');
        }
        buf
    }
}

/// The digest of a [`ReplayHashInput`] — 64 lower-case hex characters.
///
/// The field is private and serde routes through [`ReplayHash::parse`], so a
/// truncated or upper-case digest cannot arrive from a struct literal or a JSON
/// document.
#[derive(
    Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "String")]
pub struct ReplayHash(String);

impl ReplayHash {
    /// Derives the hash from every §11 axis.
    pub fn derive(input: &ReplayHashInput) -> ReplayHash {
        ReplayHash(hex::encode(Sha256::digest(input.hash_input().as_bytes())))
    }

    /// Accepts a previously derived hash.
    ///
    /// # Errors
    ///
    /// [`TapeError::InvalidField`] for anything that is not 64 lower-case hex.
    pub fn parse(value: impl Into<String>) -> Result<ReplayHash, TapeError> {
        Ok(ReplayHash(sha256_hex("replay_hash", value.into())?))
    }

    /// The validated digest.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for ReplayHash {
    type Error = TapeError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        ReplayHash::parse(value)
    }
}

impl core::fmt::Display for ReplayHash {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

// ── reproducibility capsule ──────────────────────────────────────────────────

/// Named, unvalidated inputs for a [`ReproCapsule`] — and the capsule's wire
/// shape.
///
/// One struct serves both roles: a capsule read from JSON and a capsule built
/// in Rust go through the same sixteen-field literal and the same validation,
/// so the two paths cannot accept different documents.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReproCapsuleDraft {
    /// Release bundle this run used.
    pub release_bundle_id: String,
    /// Hash of the immutable `TrialSpec` (`IMP-70` §1).
    pub trial_spec_hash: String,
    /// Hash of the strategy package set.
    pub package_set_hash: String,
    /// Hash of the configuration.
    pub config_hash: String,
    /// Dataset generations the run read.
    pub dataset_generation_ids: Vec<String>,
    /// Where a dataset generation can be restored from once retention has
    /// removed it (`IN-0098`: *input artifact가 retention로 삭제될 경우 restore
    /// location/checksum을 capsule에 기록*). One entry per generation at most;
    /// a generation without one is not yet deletable.
    pub dataset_restores: Vec<DatasetRestoreDraft>,
    /// Whether every input was snapshotted before the run, or the run reached a
    /// live provider (`IN-0098`: *외부 provider live call이 필요한 trial은
    /// reproducible로 표시 금지*).
    pub input_snapshot: InputSnapshot,
    /// Universe snapshot the run ran against.
    pub universe_snapshot_id: String,
    /// Calendar revision.
    pub calendar_revision: String,
    /// Corporate-action revision.
    pub corporate_action_revision: String,
    /// Fill model version.
    pub fill_model_version: String,
    /// Cost model version.
    pub cost_model_version: String,
    /// Seed.
    pub seed: u64,
    /// The named generator the seed drives (`IN-0083`).
    pub rng_algorithm_version: String,
    /// The stream partitioning rule (`IN-0083`).
    pub stream_partition_version: String,
    /// Which replay mode produced the tape (`IMP-70` §9: the mode is engraved
    /// in the result *and* the manifest).
    pub replay_mode: ReplayMode,
    /// [`DecisionTape::causal_hash`] of the run.
    pub decision_tape_hash: String,
    /// `TerminalAccounting::accounting_hash` of the run.
    pub terminal_accounting_hash: String,
}

/// Untrusted on-the-wire shape of [`DatasetRestore`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatasetRestoreDraft {
    /// The generation this reference restores.
    pub generation_id: String,
    /// Immutable restore location (archive path/URI); never a live provider.
    pub location: String,
    /// SHA-256 of the archived artifact, 64 lower-case hex.
    pub sha256: String,
}

/// Where a retained-then-deleted dataset generation can be restored from, with
/// the checksum that proves the restored bytes are the ones the run read
/// (`IN-0098` restore location/checksum).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "DatasetRestoreDraft")]
pub struct DatasetRestore {
    generation_id: String,
    location: String,
    sha256: String,
}

impl TryFrom<DatasetRestoreDraft> for DatasetRestore {
    type Error = TapeError;

    fn try_from(draft: DatasetRestoreDraft) -> Result<Self, Self::Error> {
        Ok(DatasetRestore {
            generation_id: non_blank(
                "repro_capsule.dataset_restores[].generation_id",
                draft.generation_id,
            )?,
            location: non_blank("repro_capsule.dataset_restores[].location", draft.location)?,
            sha256: sha256_hex("repro_capsule.dataset_restores[].sha256", draft.sha256)?,
        })
    }
}

impl DatasetRestore {
    /// The generation this reference restores.
    pub fn generation_id(&self) -> &str {
        &self.generation_id
    }

    /// Immutable restore location.
    pub fn location(&self) -> &str {
        &self.location
    }

    /// Checksum of the archived artifact.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
}

/// Whether a run's inputs were fixed before it ran (`IN-0098`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum InputSnapshot {
    /// Every input came from a snapshotted generation.
    #[serde(rename = "FIXED")]
    Fixed,
    /// The run reached a live provider; it cannot be called reproducible.
    #[serde(rename = "LIVE_PROVIDER")]
    LiveProvider,
}

/// Everything a fresh temp workspace needs to re-run one trial
/// (`IMP-70` §12).
///
/// Fields are private and [`ReproCapsule::try_from`] is the only way to build
/// one — including from serde — so a capsule cannot be stored with a blank
/// dataset generation or a decision-tape hash that is not a digest. §12's
/// acceptance is "capsule fresh restore 동일 decision hash"; a capsule that
/// could hold a half-specified identity would fail that silently.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ReproCapsuleDraft")]
pub struct ReproCapsule {
    release_bundle_id: String,
    trial_spec_hash: String,
    package_set_hash: String,
    config_hash: String,
    dataset_generation_ids: Vec<String>,
    dataset_restores: Vec<DatasetRestore>,
    input_snapshot: InputSnapshot,
    universe_snapshot_id: String,
    calendar_revision: String,
    corporate_action_revision: String,
    fill_model_version: String,
    cost_model_version: String,
    seed: u64,
    rng_algorithm_version: String,
    stream_partition_version: String,
    replay_mode: ReplayMode,
    decision_tape_hash: String,
    terminal_accounting_hash: String,
}

impl TryFrom<ReproCapsuleDraft> for ReproCapsule {
    type Error = TapeError;

    /// # Errors
    ///
    /// [`TapeError::InvalidField`] for a blank id or version, an empty dataset
    /// generation list, or any of the five hash axes that is not 64 lower-case
    /// hex.
    fn try_from(draft: ReproCapsuleDraft) -> Result<Self, Self::Error> {
        if draft.dataset_generation_ids.is_empty() {
            return Err(TapeError::invalid(
                "repro_capsule.dataset_generation_ids",
                "must name at least one dataset generation",
            ));
        }
        let dataset_generation_ids = draft
            .dataset_generation_ids
            .into_iter()
            .map(|id| non_blank("repro_capsule.dataset_generation_ids[]", id))
            .collect::<Result<Vec<String>, TapeError>>()?;
        let mut dataset_restores: Vec<DatasetRestore> =
            Vec::with_capacity(draft.dataset_restores.len());
        for restore in draft.dataset_restores {
            let restore = DatasetRestore::try_from(restore)?;
            if !dataset_generation_ids
                .iter()
                .any(|id| id == &restore.generation_id)
            {
                return Err(TapeError::invalid(
                    "repro_capsule.dataset_restores[].generation_id",
                    "must name a generation this capsule read",
                ));
            }
            if dataset_restores
                .iter()
                .any(|seen| seen.generation_id == restore.generation_id)
            {
                return Err(TapeError::invalid(
                    "repro_capsule.dataset_restores[].generation_id",
                    "one restore reference per generation",
                ));
            }
            dataset_restores.push(restore);
        }
        Ok(ReproCapsule {
            release_bundle_id: non_blank(
                "repro_capsule.release_bundle_id",
                draft.release_bundle_id,
            )?,
            trial_spec_hash: sha256_hex("repro_capsule.trial_spec_hash", draft.trial_spec_hash)?,
            package_set_hash: sha256_hex("repro_capsule.package_set_hash", draft.package_set_hash)?,
            config_hash: sha256_hex("repro_capsule.config_hash", draft.config_hash)?,
            dataset_generation_ids,
            dataset_restores,
            input_snapshot: draft.input_snapshot,
            universe_snapshot_id: non_blank(
                "repro_capsule.universe_snapshot_id",
                draft.universe_snapshot_id,
            )?,
            calendar_revision: non_blank(
                "repro_capsule.calendar_revision",
                draft.calendar_revision,
            )?,
            corporate_action_revision: non_blank(
                "repro_capsule.corporate_action_revision",
                draft.corporate_action_revision,
            )?,
            fill_model_version: non_blank(
                "repro_capsule.fill_model_version",
                draft.fill_model_version,
            )?,
            cost_model_version: non_blank(
                "repro_capsule.cost_model_version",
                draft.cost_model_version,
            )?,
            seed: draft.seed,
            rng_algorithm_version: non_blank(
                "repro_capsule.rng_algorithm_version",
                draft.rng_algorithm_version,
            )?,
            stream_partition_version: non_blank(
                "repro_capsule.stream_partition_version",
                draft.stream_partition_version,
            )?,
            replay_mode: draft.replay_mode,
            decision_tape_hash: sha256_hex(
                "repro_capsule.decision_tape_hash",
                draft.decision_tape_hash,
            )?,
            terminal_accounting_hash: sha256_hex(
                "repro_capsule.terminal_accounting_hash",
                draft.terminal_accounting_hash,
            )?,
        })
    }
}

impl ReproCapsule {
    /// Release bundle this run used.
    pub fn release_bundle_id(&self) -> &str {
        &self.release_bundle_id
    }

    /// Hash of the immutable `TrialSpec`.
    pub fn trial_spec_hash(&self) -> &str {
        &self.trial_spec_hash
    }

    /// Hash of the strategy package set.
    pub fn package_set_hash(&self) -> &str {
        &self.package_set_hash
    }

    /// Hash of the configuration.
    pub fn config_hash(&self) -> &str {
        &self.config_hash
    }

    /// Dataset generations the run read.
    pub fn dataset_generation_ids(&self) -> &[String] {
        &self.dataset_generation_ids
    }

    /// Restore references recorded so far, in capsule order.
    pub fn dataset_restores(&self) -> &[DatasetRestore] {
        &self.dataset_restores
    }

    /// The restore reference for one generation, when one was recorded.
    pub fn restore_ref(&self, generation_id: &str) -> Option<&DatasetRestore> {
        self.dataset_restores
            .iter()
            .find(|restore| restore.generation_id == generation_id)
    }

    /// Generations this capsule read that carry no restore reference yet — the
    /// ones retention must not delete (`IN-0098`).
    pub fn restore_gaps(&self) -> Vec<&str> {
        self.dataset_generation_ids
            .iter()
            .filter(|id| self.restore_ref(id).is_none())
            .map(String::as_str)
            .collect()
    }

    /// The gate a retention/GC job consults before removing `generation_id`.
    ///
    /// Local deletion follows a **verified** archive (`ARCHITECTURE.md` §6 ⓒ/ⓔ:
    /// checksum recomputed on the archived artifact, a restore-test that replays
    /// the same decision, upload verified — *보관 성공 기준 = 복원 후 같은 판단을
    /// 재생할 수 있는가*). A [`DatasetRestore`] is where the archive says the bytes
    /// are and what they hash to; it is a claim written by whoever built the
    /// capsule, and a well-formed claim is not a verification (GPT-AUTO-CHECK
    /// 0065-A P0-1). No producer of restore verification exists yet — the OPS-16
    /// archive pipeline has not been built — so this gate has no passing branch:
    /// every generation a capsule read is retained. When that evidence exists it
    /// is bound here, and only here.
    ///
    /// # Errors
    ///
    /// Always [`TapeError::InvalidField`], naming why retention must retain:
    /// the capsule never read the generation (`dataset_generation_ids`), it has
    /// no restore reference (`dataset_restores`), or the reference is not
    /// verified (`dataset_restores[].verification`).
    pub fn retention_may_delete(&self, generation_id: &str) -> Result<(), TapeError> {
        if !self
            .dataset_generation_ids
            .iter()
            .any(|id| id == generation_id)
        {
            return Err(TapeError::invalid(
                "repro_capsule.dataset_generation_ids",
                "capsule did not read this generation",
            ));
        }
        if self.restore_ref(generation_id).is_none() {
            return Err(TapeError::invalid(
                "repro_capsule.dataset_restores",
                "no restore location/checksum recorded; retention must retain",
            ));
        }
        Err(TapeError::invalid(
            "repro_capsule.dataset_restores[].verification",
            "a recorded location and checksum is not a verified restore (no archive checksum \
             recompute or restore-test replay evidence exists yet, OPS-16); retention must retain",
        ))
    }

    /// How the inputs were fixed.
    pub const fn input_snapshot(&self) -> InputSnapshot {
        self.input_snapshot
    }

    /// Whether this capsule may be called reproducible: every input was
    /// snapshotted before the run (`IN-0098`). A run that reached a live
    /// provider is never reproducible, whatever else it recorded.
    pub const fn reproducible(&self) -> bool {
        matches!(self.input_snapshot, InputSnapshot::Fixed)
    }

    /// Universe snapshot the run ran against.
    pub fn universe_snapshot_id(&self) -> &str {
        &self.universe_snapshot_id
    }

    /// Calendar revision.
    pub fn calendar_revision(&self) -> &str {
        &self.calendar_revision
    }

    /// Corporate-action revision.
    pub fn corporate_action_revision(&self) -> &str {
        &self.corporate_action_revision
    }

    /// Fill model version.
    pub fn fill_model_version(&self) -> &str {
        &self.fill_model_version
    }

    /// Cost model version.
    pub fn cost_model_version(&self) -> &str {
        &self.cost_model_version
    }

    /// Seed.
    pub const fn seed(&self) -> u64 {
        self.seed
    }

    /// The named generator the seed drives.
    pub fn rng_algorithm_version(&self) -> &str {
        &self.rng_algorithm_version
    }

    /// The stream partitioning rule.
    pub fn stream_partition_version(&self) -> &str {
        &self.stream_partition_version
    }

    /// Replay mode that produced the tape.
    pub const fn replay_mode(&self) -> ReplayMode {
        self.replay_mode
    }

    /// [`DecisionTape::causal_hash`] of the run.
    pub fn decision_tape_hash(&self) -> &str {
        &self.decision_tape_hash
    }

    /// Terminal accounting hash of the run.
    pub fn terminal_accounting_hash(&self) -> &str {
        &self.terminal_accounting_hash
    }

    /// Whether `tape` is the tape this capsule pins.
    ///
    /// Both hashes are checked, because §12 carries them separately: a rerun
    /// that reproduces every decision but ends with different books has not
    /// reproduced the run.
    pub fn matches(&self, tape: &DecisionTape) -> bool {
        let terminal_matches = match tape.terminal() {
            Some(terminal) => terminal.accounting_hash() == self.terminal_accounting_hash,
            None => false,
        };
        terminal_matches && tape.causal_hash() == self.decision_tape_hash
    }
}

// ── determinism verdict ──────────────────────────────────────────────────────

/// Two runs that shared a replay hash and did not share a decision tape.
///
/// This is `IMP-70` §11's "determinism failure" and nothing else: it cannot be
/// constructed from two runs whose replay hashes differ, because that is not a
/// determinism claim at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeterminismFailure {
    /// The replay hash both runs derived.
    pub replay_hash: ReplayHash,
    /// Always `true`. The field is kept so a serialized or logged failure
    /// states its own precondition instead of leaving a reader to assume it.
    pub replay_hash_equal: bool,
    /// The five §10 axes, as they diverged.
    pub diff: TapeDiff,
}

/// Why two runs could not be compared as a determinism claim.
///
/// Reported rather than swallowed: a determinism suite that quietly compared
/// two different experiments, or two runs that never finished, would report
/// success for the wrong reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotComparableReason {
    /// The replay hashes differ, so the two runs were not the same experiment
    /// and their tapes are not expected to agree.
    DifferentReplayHash {
        /// Hash of the left run.
        left: ReplayHash,
        /// Hash of the right run.
        right: ReplayHash,
    },
    /// At least one run never closed its books
    /// (`GPT-AUTO-CHECK-0016` P0-2, IN-0023). An unsealed tape carries no
    /// proved terminal accounting, so §10's fifth axis has nothing to compare
    /// and "the decisions matched" is not a reproduction.
    Unsealed {
        /// Whether the left run was sealed.
        left: bool,
        /// Whether the right run was sealed.
        right: bool,
    },
}

/// The outcome of comparing two replays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeterminismVerdict {
    /// Same replay hash, both runs closed, and the tapes agree within
    /// tolerance.
    Reproduced,
    /// The two runs are not a determinism claim at all.
    NotComparable {
        /// Which precondition was missing.
        reason: NotComparableReason,
    },
    /// Same replay hash, different result — §11's determinism failure.
    Failure(DeterminismFailure),
}

impl DeterminismVerdict {
    /// Applies §11's rule to two runs.
    ///
    /// Two preconditions come before the comparison, and neither can be
    /// satisfied by the comparison itself:
    ///
    /// 1. the replay hashes must be equal — otherwise the two runs are
    ///    different experiments;
    /// 2. both tapes must be sealed — otherwise at least one run never closed
    ///    its books, and an unfinished run cannot be reproduced
    ///    (`GPT-AUTO-CHECK-0016` P0-2, IN-0023).
    ///
    /// Only then are the tapes compared on all five §10 axes; `tolerance` is
    /// what axis 4 allows. For a determinism check that tolerance is normally
    /// [`NumericTolerance::exact`] — a tolerance exists for comparing a Rust
    /// run against the Python one (`PLAN.md` S8 §G divergence tracking), not
    /// for comparing a build against itself.
    pub fn check(
        left_hash: &ReplayHash,
        left_tape: &DecisionTape,
        right_hash: &ReplayHash,
        right_tape: &DecisionTape,
        tolerance: &NumericTolerance,
    ) -> DeterminismVerdict {
        if left_hash != right_hash {
            return DeterminismVerdict::NotComparable {
                reason: NotComparableReason::DifferentReplayHash {
                    left: left_hash.clone(),
                    right: right_hash.clone(),
                },
            };
        }
        if !left_tape.is_sealed() || !right_tape.is_sealed() {
            return DeterminismVerdict::NotComparable {
                reason: NotComparableReason::Unsealed {
                    left: left_tape.is_sealed(),
                    right: right_tape.is_sealed(),
                },
            };
        }
        let diff = left_tape.compare(right_tape, tolerance);
        if diff.is_identical() {
            DeterminismVerdict::Reproduced
        } else {
            DeterminismVerdict::Failure(DeterminismFailure {
                replay_hash: left_hash.clone(),
                replay_hash_equal: true,
                diff,
            })
        }
    }

    /// Whether this verdict is [`DeterminismVerdict::Reproduced`].
    pub const fn is_reproduced(&self) -> bool {
        matches!(self, DeterminismVerdict::Reproduced)
    }
}
