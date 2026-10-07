//! One research run of preregistered trials, and its restore
//! (`stock-research`, `plan/MEA.md` MEA-15 §1·§7 stage 1, `IMP-70` §6·§7·§12).
//!
//! # The run
//!
//! [`run`] takes a `research_request.v1` and an output directory that does not
//! exist yet, and drives, in one process on a scripted clock, exactly what
//! `tests/shadow_replay.rs` drives: a fresh state directory with the request's
//! packages registered and activated, the runtime and execd services of the
//! request's `shadow_config.v1`, the runner over its [`RunnerConfig`] and
//! execd's Shadow venue (the Realistic arm books the accounts). Before the
//! first tick every Shadow account's trials are preregistered
//! ([`Runner::preregister`]) — the runner's own declarations, pinning the lake
//! generations its inputs read as booted, the lineage axes the request states
//! — and each trial's attempt is started (`RUNNING`, runtime generation 18).
//! The clock then steps from the window's start to its end; each account's
//! run is sealed once, at the window's end (`runner.rs` "Research runs").
//!
//! Every trial ends in one attempt outcome, never an absence:
//!
//! | outcome | when |
//! |---|---|
//! | `SUCCEEDED` | its run sealed and the seal recorded the preregistered trial; its capsule is recorded first |
//! | `FAILED` `WINDOW_ENDED_HOLDING` | the account's run is still open at the window's end — a position or a working order (stage 2: a drain tail or a mark-to-market seal) |
//! | `FAILED` `TRIAL_DEVIATES` / `TRIAL_REFUSED` | the seal held the declaration to the preregistered spec and it departed, or the registry refused it |
//! | `FAILED` `RUN_ABORTED` | a tick, the venue or the host failed: the run stops there |
//! | `INSUFFICIENT_DATA` | no run opened in the window, or the run read no lake generation |
//!
//! The output directory holds `request.json` (the request's bytes),
//! `state/` (the runtime and execution databases: the journal, the tapes, the
//! trials, the attempts, the capsules), `capsules/<trial_spec_hash>.json`,
//! `unpinned_inputs.tsv` and `manifest.json` (`research_manifest.v1`): the
//! initial capital of every account, each trial's hash, attempt, outcome,
//! run, causal and accounting hashes, replay hash and capsule.
//!
//! # What is pinned, and what is only checked
//!
//! A trial pins the lake generations the runner's sources read as booted —
//! its `REPLAY` feeds, its daily feeds and its `S1` history warmup — and its
//! capsule names exactly those. Every other input the configuration reads is
//! a lake or file read **not pinned** in stage 1: the `D1` daily backfill,
//! the book (`quotes`), events and VI, the features lake, the analysis lake,
//! the ACCUMULATE inputs, the regime basis. [`run`] snapshots them instead —
//! the committed generation of every partition under each lake root the
//! configuration names, up to the window's last date, and the sha256 of each
//! input file it names — into `unpinned_inputs.tsv`, and [`restore`] refuses
//! (`INPUTS_MOVED`) when any of them moved, naming the partition and whether
//! the generation the run read was collected. Pinning them through the
//! trial's lake pins — `D1` first — is `plan/MEA.md` §7's stage-2 item. A
//! `TAIL` feed is refused: its generations are known only as they are read,
//! so it cannot be preregistered.
//!
//! # The restore
//!
//! [`restore`] reads an output directory, checks the request's bytes, the
//! files it names and the unpinned snapshot, runs the same request into a
//! fresh directory and holds every `SUCCEEDED` trial to its capsule: the
//! fresh run's sealed tape must match the capsule
//! ([`ReproCapsule::matches`]) and `DeterminismVerdict::check` of the two
//! runs under their replay hashes must be `Reproduced`.
//!
//! # The replay hash
//!
//! `IMP-70` §11's axes, as this driver states them: the market facts the
//! sealed tape read, in link order; the package set (the semantic fingerprint
//! the packages' ABI fixes); the no-randomness triple
//! ([`stock_runtime::replay::NO_RNG_SEED`] — the kernel consumes none);
//! [`ORDERING_RULE_V1`]; the engine build (the sha256 of the running
//! executable); the release bundle; [`NUMERIC_MODE`]; the trial's execution
//! and cost models, corporate-action and calendar revisions; the account's
//! opening; the venue profile ([`VENUE_PROFILE`]); the configuration's sha256.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use stock_domain::error::DomainError;
use stock_domain::market::MarketId;
use stock_domain::sqlite::research::AttemptRow;
use stock_domain::sqlite::{self, LeaseClock, LeasePolicy, WriterId};
use stock_execution::AccountKey;
use stock_runtime::event::EventId;
use stock_runtime::lifecycle::ServiceKind;
use stock_runtime::replay::{
    DeterminismVerdict, InputSnapshot, NO_RNG_ALGORITHM, NO_RNG_SEED, NO_RNG_STREAM_PARTITION,
    ORDERING_RULE_V1, ReplayHash, ReplayHashDraft, ReplayHashInput, ReplayMode, ReproCapsule,
    ReproCapsuleDraft,
};
use stock_runtime::tape::{DecisionTape, NumericTolerance};
use stock_runtime::{TrialSpec, TrialSpecHash};

use crate::clock_sync::{ClockSyncPolicy, ClockSyncVerdict};
use crate::composition::hot_set::HotSetPublisher;
use crate::composition::runner::{JsonlDecisionInputs, Runner, TickReport};
use crate::execution::driver::RECONCILE_INTERVAL_NS;
use crate::packages::{self, Member};
use crate::research::{self as store, ResearchError};
use crate::service::{Clock, HostError, HostService, Time};
use crate::shadow_config::{ShadowConfig, ShadowExecd};

/// The request's schema.
pub const REQUEST_SCHEMA: &str = "research_request.v1";
/// The manifest's schema.
pub const MANIFEST_SCHEMA: &str = "research_manifest.v1";
/// The replay hash's numeric contract: every amount a raw integer at its
/// declared scale (`stock_domain::numeric`), no float on the decision path.
pub const NUMERIC_MODE: &str = "fixed_raw_scaled.v1";
/// The replay hash's adapter profile: execd's Shadow venue, its Realistic arm
/// booking the accounts (`shadow_adapter.rs`), under the configuration's
/// venue section.
pub const VENUE_PROFILE: &str = "shadow_venue.realistic_arm.v1";

const ACTOR: &str = "stock-research";
const NS: i64 = 1_000_000_000;
const DAY: i64 = 86_400 * NS;
/// The scripted clock's synchronization statement: a replay's clock is the
/// script, so it is synchronized by construction.
const SCRIPT_CLOCK: &str = "research-script";

/// Why a run or a restore stopped.
#[derive(Debug, thiserror::Error)]
pub enum ResearchRunError {
    /// The request, a file it names or the output directory is refused.
    #[error("research request refused: {0}")]
    Refused(String),
    /// A file could not be read or written.
    #[error("{path}: {error}")]
    Io {
        /// The file.
        path: String,
        /// What failed.
        error: std::io::Error,
    },
    /// The host refused or failed.
    #[error("host: {0}")]
    Host(#[from] HostError),
    /// The research store refused or failed.
    #[error("research store: {0}")]
    Store(#[from] ResearchError),
    /// An input the run read but did not pin moved since the run
    /// (`INPUTS_MOVED`), one line per partition or file.
    #[error("INPUTS_MOVED: {}", .0.join("; "))]
    InputsMoved(Vec<String>),
    /// The fresh run did not reproduce a capsule.
    #[error("NOT_REPRODUCED: {}", .0.join("; "))]
    NotReproduced(Vec<String>),
}

/// The result type of this module.
pub type Result<T> = std::result::Result<T, ResearchRunError>;

fn refused(reason: impl Into<String>) -> ResearchRunError {
    ResearchRunError::Refused(reason.into())
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> ResearchRunError + '_ {
    move |error| ResearchRunError::Io {
        path: path.display().to_string(),
        error,
    }
}

// ── the request ─────────────────────────────────────────────────────────────

/// A file the request names and the digest its bytes must have.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileRef {
    /// Absolute path.
    pub path: PathBuf,
    /// sha256 of its bytes, 64 lower-case hex.
    pub sha256: String,
}

/// The packages the fresh state directory registers and activates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Packages {
    /// Every `strategy.toml` registered.
    pub sources: Vec<PathBuf>,
    /// The active set, `<strategy>@<version>` each.
    pub members: Vec<String>,
}

/// The window: the boot at `from`, the last step at `until` (RFC 3339).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Window {
    /// The boot and the data window's start.
    pub from: String,
    /// The last step and the data window's end, outside a session.
    pub until: String,
}

/// The lineage axes of one trial: what the runner cannot declare.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrialLineage {
    /// The Shadow account.
    pub account_id: String,
    /// The active package's strategy.
    pub strategy_id: String,
    /// The trial's stable id.
    pub trial_id: String,
    /// The hypothesis under test.
    pub hypothesis_id: String,
    /// The strategy version it descends from.
    pub parent_strategy_version: Option<String>,
    /// How many variants were tried under this specification.
    pub variants_tested: u32,
}

/// `research_request.v1`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchRequest {
    /// [`REQUEST_SCHEMA`].
    pub schema: String,
    /// The `shadow_config.v1` the services are built from. Its feeds are
    /// `REPLAY` feeds.
    pub shadow_config: FileRef,
    /// The release bundle the run executes under.
    pub release_bundle_id: String,
    /// The packages.
    pub packages: Packages,
    /// Injected decision inputs (`JsonlDecisionInputs`) in place of the
    /// configuration's discovery planner; `null` keeps the planner.
    pub decision_inputs: Option<FileRef>,
    /// The window.
    pub window: Window,
    /// The scripted clock's step, ms.
    pub step_ms: i64,
    /// One lineage per Shadow account and active package.
    pub trials: Vec<TrialLineage>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn read(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).map_err(io(path))
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::write(path, bytes).map_err(io(path))
}

/// The bytes of a named file, held to its digest.
fn pinned_bytes(file: &FileRef, what: &str) -> Result<Vec<u8>> {
    let bytes = read(&file.path)?;
    if sha256_hex(&bytes) != file.sha256 {
        return Err(refused(format!(
            "{what} {} is not the sha256 the request states",
            file.path.display()
        )));
    }
    Ok(bytes)
}

fn instant(text: &str) -> Result<i64> {
    chrono::DateTime::parse_from_rfc3339(text)
        .map_err(|error| refused(format!("{text}: {error}")))?
        .timestamp_nanos_opt()
        .ok_or_else(|| refused(format!("{text}: out of range")))
}

struct Parsed {
    request: ResearchRequest,
    bytes: Vec<u8>,
    from: i64,
    until: i64,
    step: i64,
}

fn parse_request(bytes: Vec<u8>) -> Result<Parsed> {
    let request: ResearchRequest = serde_json::from_slice(&bytes)
        .map_err(|error| refused(format!("not a {REQUEST_SCHEMA}: {error}")))?;
    if request.schema != REQUEST_SCHEMA {
        return Err(refused(format!("schema is not {REQUEST_SCHEMA}")));
    }
    let from = instant(&request.window.from)?;
    let until = instant(&request.window.until)?;
    if from >= until {
        return Err(refused("the window does not run forwards"));
    }
    if request.step_ms <= 0 {
        return Err(refused("step_ms is positive"));
    }
    // Execd restates broker truth per pair every `RECONCILE_INTERVAL_NS` and
    // the runtime holds an answer valid for `RECONCILE_VALIDITY_NS`; a step
    // coarser than the interval lets a near-entry pair's answer lapse between
    // the step it was given and the decision that reads it — a candidate the
    // deployment would have entered is refused SAFETY_DENY (broker truth not
    // MATCHED), and the replay is no longer the deployment's.
    if request.step_ms * 1_000_000 > RECONCILE_INTERVAL_NS {
        return Err(refused(format!(
            "step_ms {} is coarser than execd's reconcile interval ({} ms): broker truth would lapse between steps",
            request.step_ms,
            RECONCILE_INTERVAL_NS / 1_000_000
        )));
    }
    if request.release_bundle_id.trim().is_empty() {
        return Err(refused("release_bundle_id is named"));
    }
    if request.trials.is_empty() {
        return Err(refused("a research run preregisters at least one trial"));
    }
    let step = request.step_ms * 1_000_000;
    Ok(Parsed {
        request,
        bytes,
        from,
        until,
        step,
    })
}

// ── clocks ──────────────────────────────────────────────────────────────────

struct Script(Time);

impl Clock for Script {
    fn sample(&mut self) -> crate::service::Result<Time> {
        Ok(self.0)
    }
}

struct At(i64);

impl LeaseClock for At {
    fn now_ns(&self) -> std::result::Result<i64, DomainError> {
        Ok(self.0)
    }
}

fn script_policy() -> ClockSyncPolicy {
    ClockSyncPolicy {
        servers: vec![SCRIPT_CLOCK.to_owned()],
        timeout_ns: 1_000_000,
        max_rtt_ns: 1_000_000,
        skew_budget_ns: 1_000,
        max_age_ns: i64::MAX,
    }
}

fn synchronized(now: Time) -> ClockSyncVerdict {
    ClockSyncVerdict {
        source: SCRIPT_CLOCK.to_owned(),
        offset_ns: 0,
        rtt_ns: 1,
        measured_mono_ns: now.monotonic_ns,
        measured_unix_ns: now.unix_ns,
    }
}

// ── the manifest ────────────────────────────────────────────────────────────

/// One account's opening.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountOpening {
    /// The account.
    pub account_id: String,
    /// Its market code.
    pub market: String,
    /// The opening cash, raw.
    pub opening_raw: i64,
    /// Its scale.
    pub opening_scale: u8,
    /// sha256 of the capital view's opening as recorded: the replay hash's
    /// initial account state.
    pub initial_account_state_hash: String,
}

/// One trial's outcome.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrialOutcome {
    /// The account.
    pub account_id: String,
    /// The strategy.
    pub strategy_id: String,
    /// The preregistered trial.
    pub trial_spec_hash: String,
    /// The attempt.
    pub attempt_id: String,
    /// `SUCCEEDED`, `FAILED` or `INSUFFICIENT_DATA`.
    pub status: String,
    /// Why it did not succeed.
    pub reason: Option<String>,
    /// The sealed run.
    pub run_id: Option<String>,
    /// Its causal hash.
    pub causal_hash: Option<String>,
    /// Its accounting hash.
    pub accounting_hash: Option<String>,
    /// The replay hash it ran under.
    pub replay_hash: Option<String>,
    /// The capsule file, relative to the output directory.
    pub capsule: Option<String>,
}

/// `research_manifest.v1`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// [`MANIFEST_SCHEMA`].
    pub schema: String,
    /// sha256 of `request.json`.
    pub request_sha256: String,
    /// The configuration's sha256.
    pub shadow_config_sha256: String,
    /// The release bundle.
    pub release_bundle_id: String,
    /// sha256 of the executable that ran.
    pub engine_build: String,
    /// The package set hash the capsules name.
    pub package_set_hash: String,
    /// The injected decision inputs' sha256, when the request names them.
    pub decision_inputs_sha256: Option<String>,
    /// `SHADOW_REPLAY`.
    pub replay_mode: String,
    /// The window, as requested.
    pub window: Window,
    /// The accounts' openings.
    pub accounts: Vec<AccountOpening>,
    /// The trials, in preregistration order.
    pub trials: Vec<TrialOutcome>,
    /// What the trials pin and what is only snapshot-checked (module doc).
    pub pinned: String,
    /// sha256 of `unpinned_inputs.tsv`.
    pub unpinned_inputs_sha256: String,
    /// Lines in it.
    pub unpinned_inputs: usize,
}

const PINNED_STATEMENT: &str = "trials pin the lake generations of the REPLAY feeds, the daily feeds and the S1 \
history read as booted; the D1 backfill, quotes, events, VI, the features and analysis lakes, the \
ACCUMULATE inputs and the regime basis are not pinned and are only snapshot-checked \
(unpinned_inputs.tsv, INPUTS_MOVED on restore)";

// ── the unpinned snapshot ───────────────────────────────────────────────────

/// The lake roots and input files the configuration names beyond its pinned
/// sources, read from the document itself.
fn unpinned_sources(config_bytes: &[u8]) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let document: serde_json::Value = serde_json::from_slice(config_bytes)
        .map_err(|error| refused(format!("shadow config: {error}")))?;
    let text = |pointer: &str| {
        document
            .pointer(pointer)
            .and_then(serde_json::Value::as_str)
            .map(PathBuf::from)
    };
    let mut roots: Vec<PathBuf> = [
        "/lake_root",
        "/runner/quotes/lake_root",
        "/runner/derivations/features_lake",
        "/runner/derivations/analysis_lake",
    ]
    .into_iter()
    .filter_map(text)
    .collect();
    roots.sort();
    roots.dedup();
    let mut files = Vec::new();
    // Every file below the ACCUMULATE inputs directory (one folder per
    // market).
    if let Some(dir) = text("/runner/derivations/acc_inputs") {
        let mut stack = vec![dir];
        while let Some(dir) = stack.pop() {
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(io(&dir)(error)),
            };
            for entry in entries {
                let path = entry.map_err(io(&dir))?.path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    files.push(path);
                }
            }
        }
    }
    files.extend(text("/runner/derivations/regime_basis/path"));
    files.sort();
    Ok((roots, files))
}

/// The date a partition path names (`date=YYYY-MM-DD`, or the first day of
/// `period=YYYY-MM`), when it names one.
fn partition_date(partition: &str) -> Option<chrono::NaiveDate> {
    partition.split('/').find_map(|segment| {
        if let Some(day) = segment.strip_prefix("date=") {
            day.parse().ok()
        } else {
            segment
                .strip_prefix("period=")
                .and_then(|month| format!("{month}-01").parse().ok())
        }
    })
}

/// Every partition directory below `root` holding a `CURRENT`, with its
/// committed generation, up to `last` (a dated partition after it is left
/// out: the run could not have read it).
fn committed_partitions(root: &Path, last: chrono::NaiveDate, out: &mut Vec<String>) -> Result<()> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(io(&dir)(error)),
        };
        for entry in entries {
            let entry = entry.map_err(io(&dir))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            if entry.file_type().map_err(io(&path))?.is_dir() {
                if !name.starts_with('_') && !name.starts_with("gen-") {
                    stack.push(path);
                }
            } else if name == stock_lake::layout::CURRENT_FILE {
                let partition = dir
                    .strip_prefix(root)
                    .unwrap_or(&dir)
                    .to_string_lossy()
                    .replace('\\', "/");
                if partition_date(&partition).is_some_and(|date| date > last) {
                    continue;
                }
                let generation = stock_lake::layout::read_current(&dir)
                    .map_err(|error| refused(format!("{}: {error}", dir.display())))?
                    .unwrap_or(0);
                out.push(format!(
                    "lake\t{}\t{partition}\t{generation}",
                    root.display()
                ));
            }
        }
    }
    Ok(())
}

/// The unpinned snapshot's lines, sorted.
fn unpinned_snapshot(config_bytes: &[u8], until_ns: i64) -> Result<Vec<String>> {
    let (roots, files) = unpinned_sources(config_bytes)?;
    // The last date any market's session in the window can be: the UTC date
    // of the window's end, plus one for a market east of UTC.
    let last = chrono::DateTime::from_timestamp_nanos(until_ns).date_naive() + chrono::Days::new(1);
    let mut lines = Vec::new();
    for root in &roots {
        committed_partitions(root, last, &mut lines)?;
    }
    for file in &files {
        lines.push(format!(
            "file\t{}\t\t{}",
            file.display(),
            sha256_hex(&read(file)?)
        ));
    }
    lines.sort();
    Ok(lines)
}

/// What moved between the run's snapshot and now; a partition whose read
/// generation is gone says "collected".
fn moved(recorded: &[String], now: &[String]) -> Vec<String> {
    let key = |line: &str| {
        let mut fields = line.splitn(4, '\t');
        let kind = fields.next().unwrap_or_default().to_owned();
        let root = fields.next().unwrap_or_default().to_owned();
        let partition = fields.next().unwrap_or_default().to_owned();
        let value = fields.next().unwrap_or_default().to_owned();
        ((kind, root, partition), value)
    };
    let then: BTreeMap<_, _> = recorded.iter().map(|line| key(line)).collect();
    let current: BTreeMap<_, _> = now.iter().map(|line| key(line)).collect();
    let mut out = Vec::new();
    for ((kind, root, partition), value) in &then {
        let place = if kind == "lake" {
            format!("{root}/{partition}")
        } else {
            root.clone()
        };
        match current.get(&(kind.clone(), root.clone(), partition.clone())) {
            None => out.push(format!("{place}: gone")),
            Some(now_value) if now_value != value => {
                let collected = kind == "lake"
                    && value.parse::<u64>().is_ok_and(|generation| {
                        !Path::new(root)
                            .join(partition)
                            .join(format!("gen-{generation}"))
                            .is_dir()
                    });
                out.push(format!(
                    "{place}: {value} -> {now_value}{}",
                    if collected { " (collected)" } else { "" }
                ));
            }
            Some(_) => {}
        }
    }
    for (kind, root, partition) in current.keys() {
        if !then.contains_key(&(kind.clone(), root.clone(), partition.clone())) {
            out.push(format!("{root}/{partition}: appeared"));
        }
    }
    out
}

// ── one execution ───────────────────────────────────────────────────────────

/// One trial as the execution left it.
struct Executed {
    outcome: TrialOutcome,
    tape: Option<DecisionTape>,
    replay_hash: Option<ReplayHash>,
}

fn host<T>(result: crate::service::Result<T>) -> Result<T> {
    result.map_err(ResearchRunError::Host)
}

/// Every frame both services committed, moved to the other and acknowledged.
fn pump(runtime: &mut HostService, execd: &mut HostService, now: Time) -> Result<()> {
    for _ in 0..256 {
        let mut moved = false;
        for frame in host(runtime.replay(now))? {
            moved = true;
            if let Some(ack) = host(execd.receive_frame(frame, now))? {
                host(runtime.receive_frame(ack, now))?;
            }
        }
        for frame in host(execd.replay(now))? {
            moved = true;
            if let Some(ack) = host(runtime.receive_frame(frame, now))? {
                host(execd.receive_frame(ack, now))?;
            }
        }
        if !moved {
            return Ok(());
        }
    }
    Err(refused("execution frames never settled"))
}

/// The package set hash the capsules name: sha256 over the active members'
/// `<strategy>@<version> <package_hash>` lines, sorted.
fn package_set_hash(specs: &[TrialSpec]) -> String {
    let lines: BTreeSet<String> = specs
        .iter()
        .map(|spec| {
            let package = spec.strategy_package();
            format!(
                "{}@{} {}",
                package.strategy_package_id(),
                package.package_version(),
                package.package_hash()
            )
        })
        .collect();
    sha256_hex(lines.into_iter().collect::<Vec<_>>().join("\n").as_bytes())
}

/// The running executable's sha256 — the replay hash's engine build.
fn engine_build() -> Result<String> {
    let exe = std::env::current_exe().map_err(io(Path::new("current_exe")))?;
    Ok(sha256_hex(&read(&exe)?))
}

struct Context<'a> {
    parsed: &'a Parsed,
    config_sha256: String,
    engine_build: String,
    package_set_hash: String,
}

/// The replay hash of one sealed trial (module doc, "The replay hash").
fn replay_hash(
    context: &Context<'_>,
    spec: &TrialSpec,
    tape: &DecisionTape,
    initial_account_state_hash: &str,
) -> Result<ReplayHash> {
    // The input tape: the generations the trial pinned, then the market
    // facts its links read, in link order — a run that decided nothing still
    // replayed its pins.
    let mut seen = BTreeSet::new();
    let mut event_tape_ids = Vec::new();
    for id in spec.data_generations() {
        if seen.insert(id.as_str().to_owned()) {
            event_tape_ids.push(
                EventId::new(id.as_str())
                    .map_err(|error| refused(format!("replay hash: {error}")))?,
            );
        }
    }
    event_tape_ids.extend(
        tape.links()
            .iter()
            .flat_map(|link| link.market_fact_ids.iter())
            .filter(|id| seen.insert(id.as_str().to_owned()))
            .cloned(),
    );
    let input = ReplayHashInput::try_from(ReplayHashDraft {
        event_tape_ids,
        semantic_fingerprint: context.package_set_hash.clone(),
        seed: NO_RNG_SEED,
        rng_algorithm_version: NO_RNG_ALGORITHM.to_owned(),
        stream_partition_version: NO_RNG_STREAM_PARTITION.to_owned(),
        ordering_rule: ORDERING_RULE_V1,
        engine_build: context.engine_build.clone(),
        release_bundle_id: Some(context.parsed.request.release_bundle_id.clone()),
        numeric_mode: NUMERIC_MODE.to_owned(),
        fill_model_version: spec.execution_model_version().as_str().to_owned(),
        cost_model_version: spec.cost_model_version().as_str().to_owned(),
        corporate_action_revision: spec.corporate_action_revision().as_str().to_owned(),
        calendar_revision: spec.calendar_revision().as_str().to_owned(),
        initial_account_state_hash: initial_account_state_hash.to_owned(),
        adapter_capability_profile_hash: sha256_hex(VENUE_PROFILE.as_bytes()),
        runtime_config_hash: context.config_sha256.clone(),
    })
    .map_err(|error| refused(format!("replay hash: {error}")))?;
    Ok(ReplayHash::derive(&input))
}

/// The capsule of one sealed trial.
fn capsule(
    context: &Context<'_>,
    spec: &TrialSpec,
    causal_hash: &str,
    accounting_hash: &str,
) -> Result<ReproCapsule> {
    ReproCapsule::try_from(ReproCapsuleDraft {
        release_bundle_id: context.parsed.request.release_bundle_id.clone(),
        trial_spec_hash: TrialSpecHash::derive(spec).as_str().to_owned(),
        package_set_hash: context.package_set_hash.clone(),
        config_hash: context.config_sha256.clone(),
        dataset_generation_ids: spec
            .data_generations()
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect(),
        dataset_restores: Vec::new(),
        input_snapshot: InputSnapshot::Fixed,
        universe_snapshot_id: spec.universe_snapshot().as_str().to_owned(),
        calendar_revision: spec.calendar_revision().as_str().to_owned(),
        corporate_action_revision: spec.corporate_action_revision().as_str().to_owned(),
        fill_model_version: spec.execution_model_version().as_str().to_owned(),
        cost_model_version: spec.cost_model_version().as_str().to_owned(),
        seed: NO_RNG_SEED,
        rng_algorithm_version: NO_RNG_ALGORITHM.to_owned(),
        stream_partition_version: NO_RNG_STREAM_PARTITION.to_owned(),
        replay_mode: ReplayMode::Shadow,
        decision_tape_hash: causal_hash.to_owned(),
        terminal_accounting_hash: accounting_hash.to_owned(),
    })
    .map_err(|error| refused(format!("capsule: {error}")))
}

/// Runs `parsed` into the fresh directory `out` (module doc, "The run").
fn execute(parsed: &Parsed, out: &Path) -> Result<(Manifest, Vec<Executed>)> {
    let request = &parsed.request;
    if out.exists() {
        return Err(refused(format!("{} exists already", out.display())));
    }
    let config_bytes = pinned_bytes(&request.shadow_config, "shadow_config")?;
    let decision_text = request
        .decision_inputs
        .as_ref()
        .map(|file| pinned_bytes(file, "decision_inputs"))
        .transpose()?
        .map(|bytes| String::from_utf8(bytes).map_err(|_| refused("decision_inputs is not UTF-8")))
        .transpose()?;
    let unpinned = unpinned_snapshot(&config_bytes, parsed.until)?;

    let state = out.join("state");
    fs::create_dir_all(out.join("capsules")).map_err(io(out))?;
    fs::create_dir_all(&state).map_err(io(&state))?;
    write(&out.join("request.json"), &parsed.bytes)?;
    let unpinned_text = unpinned.join("\n");
    write(&out.join("unpinned_inputs.tsv"), unpinned_text.as_bytes())?;

    let from = parsed.from;
    let time = |unix_ns: i64| Time {
        monotonic_ns: unix_ns - from + NS,
        unix_ns,
    };
    // What `stockctl deploy init` and `stockctl packages register/activate`
    // leave behind: runtime.sqlite with the packages deployed.
    sqlite::open_with_wal_at(
        &state.join(packages::RUNTIME_DATABASE),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        sqlite::durability_for(WriterId::StockRuntime),
        from - 60 * NS,
        LeasePolicy::DEFAULT,
    )
    .and_then(|mut db| db.release_lease())
    .map_err(|error| refused(format!("runtime.sqlite: {error}")))?;
    packages::register(
        &state,
        &request.packages.sources,
        &At(from - 50 * NS),
        ACTOR,
    )
    .map_err(|error| refused(format!("packages register: {error}")))?;
    let members = request
        .packages
        .members
        .iter()
        .map(|member| Member::parse(member))
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|error| refused(format!("packages: {error}")))?;
    packages::activate(&state, &members, 0, &At(from - 40 * NS), ACTOR)
        .map_err(|error| refused(format!("packages activate: {error}")))?;

    let now = time(from);
    let mut execd = host(HostService::open(
        &state,
        ServiceKind::Execd,
        ACTOR,
        now,
        LeasePolicy::DEFAULT,
        DAY,
    ))?;
    let mut runtime = host(HostService::open(
        &state,
        ServiceKind::Runtime,
        ACTOR,
        now,
        LeasePolicy::DEFAULT,
        DAY,
    ))?;
    runtime.note_clock_sync(Ok(synchronized(now)), &script_policy(), now);
    let hello_runtime = host(runtime.begin_connection(now))?;
    let hello_execd = host(execd.begin_connection(now))?;
    host(runtime.receive_frame(hello_execd, now))?;
    host(execd.receive_frame(hello_runtime, now))?;

    let config = host(ShadowConfig::load(
        &request.shadow_config.path,
        &request.shadow_config.sha256,
    ))?;
    host(config.initialize_accounts(&mut runtime, now))?;
    let mut runner_config = host(config.runner_config(&request.release_bundle_id, now))?;
    if !runner_config.tails.is_empty() {
        return Err(refused(
            "a TAIL feed cannot be preregistered: research feeds are REPLAY feeds",
        ));
    }
    if let Some(text) = &decision_text {
        runner_config.inputs = Box::new(host(JsonlDecisionInputs::parse(text))?);
    }
    let accounts: Vec<AccountKey> = runner_config
        .accounts
        .iter()
        .map(|account| account.key.clone())
        .collect();
    let budget = config.budget();
    let mut runner = host(Runner::boot(&mut runtime, runner_config, now))?;
    runner.place_instruments(config.instrument_markets());

    // Everything that can refuse the request is settled before the first
    // attempt starts: the venue, the engine build, each account's specs and
    // the lineages' match. Once an attempt is RUNNING, every way out records
    // its outcome.
    let venue_config = host(ShadowConfig::load(
        &request.shadow_config.path,
        &request.shadow_config.sha256,
    ))?;
    let mut venue = host(ShadowExecd::new(venue_config, &execd, now))?.following_demand(&state);
    let mut demand = HotSetPublisher::new(&state, ACTOR);
    let engine = engine_build()?;
    let mut openings = Vec::new();
    let mut planned: Vec<(AccountKey, Vec<TrialSpec>)> = Vec::new();
    let mut named: BTreeSet<(String, String)> = BTreeSet::new();
    for key in &accounts {
        let account = key.account_id();
        let opening = host(runtime.capital_view(key, now))?.opening;
        openings.push(AccountOpening {
            account_id: account.to_owned(),
            market: key.market().code().to_owned(),
            opening_raw: opening.raw(),
            opening_scale: opening.scale(),
            initial_account_state_hash: sha256_hex(
                format!("{account}	{}	{}", opening.raw(), opening.scale()).as_bytes(),
            ),
        });
        let lineages: Vec<&TrialLineage> = request
            .trials
            .iter()
            .filter(|lineage| lineage.account_id == account)
            .collect();
        if lineages.is_empty() {
            continue;
        }
        let pins: Vec<String> = runner.input_generations(key.market()).into_iter().collect();
        let drafts = host(runner.trial_drafts(account, from, parsed.until, &pins))?;
        let mut specs = Vec::with_capacity(drafts.len());
        for mut draft in drafts {
            let strategy = draft.strategy_package.strategy_package_id.clone();
            let Some(lineage) = lineages.iter().find(|l| l.strategy_id == strategy) else {
                return Err(refused(format!(
                    "{account}: the active package {strategy} has no trial lineage"
                )));
            };
            named.insert((account.to_owned(), strategy));
            draft.trial_id = lineage.trial_id.clone();
            draft.hypothesis_id = lineage.hypothesis_id.clone();
            draft.parent_strategy_version = lineage.parent_strategy_version.clone();
            draft.variants_tested = lineage.variants_tested;
            specs.push(
                TrialSpec::try_from(draft)
                    .map_err(|error| refused(format!("{account}: {error}")))?,
            );
        }
        planned.push((key.clone(), specs));
    }
    if let Some(stray) = request
        .trials
        .iter()
        .find(|lineage| !named.contains(&(lineage.account_id.clone(), lineage.strategy_id.clone())))
    {
        return Err(refused(format!(
            "{} {}: a lineage for no Shadow account's active package",
            stray.account_id, stray.strategy_id
        )));
    }
    let all_specs: Vec<TrialSpec> = planned
        .iter()
        .flat_map(|(_, specs)| specs.iter().cloned())
        .collect();
    let context = Context {
        parsed,
        config_sha256: config.sha256().to_owned(),
        engine_build: engine,
        package_set_hash: package_set_hash(&all_specs),
    };

    // The preregistration and the attempts' starts.
    let attempt_prefix = &sha256_hex(&parsed.bytes)[..16];
    let mut preregistered: Vec<(AccountKey, TrialSpec, String)> = Vec::new();
    for (key, specs) in planned {
        let account = key.account_id();
        for (hash, _) in host(runner.preregister(&mut runtime, account, specs.clone(), now))? {
            let spec = specs
                .iter()
                .find(|spec| TrialSpecHash::derive(spec) == hash)
                .cloned()
                .ok_or_else(|| refused("a preregistered hash names no spec"))?;
            let attempt_id = format!("{attempt_prefix}:{}", &hash.as_str()[..16]);
            host(runtime.record_attempt(
                &AttemptRow {
                    attempt_id: attempt_id.clone(),
                    seq: 0,
                    trial_spec_hash: hash.as_str().to_owned(),
                    status: "RUNNING".to_owned(),
                    reason: None,
                    replay_mode: None,
                    at_ns: from,
                },
                now,
            ))?;
            preregistered.push((key.clone(), spec, attempt_id));
        }
    }

    // The window.
    let mut clock = Script(now);
    let mut sealed: BTreeMap<String, (String, String, String)> = BTreeMap::new();
    let mut recorded: BTreeSet<String> = BTreeSet::new();
    let mut refusals: Vec<String> = Vec::new();
    let mut aborted: Option<String> = None;
    // `ticks.jsonl`: every tick that did something, as `stock-host`'s
    // `tests/shadow_replay.rs` reports a day.
    let mut ticks_log = String::new();
    let mut at = from;
    let mut last_sync = from;
    while at <= parsed.until {
        let now = time(at);
        clock.0 = now;
        if at - last_sync >= 60 * NS {
            runtime.note_clock_sync(Ok(synchronized(now)), &script_policy(), now);
            last_sync = at;
        }
        let step = (|| -> Result<(TickReport, serde_json::Value)> {
            let tick = host(runner.tick(&mut runtime, &mut clock, budget))?;
            demand.publish(&runner, at);
            pump(&mut runtime, &mut execd, now)?;
            let rolled = host(venue.roll(&execd, now))?;
            let driven = host(venue.tick(&mut execd, now))?;
            pump(&mut runtime, &mut execd, now)?;
            let notable = tick.entries > 0
                || tick.exits > 0
                || !tick.refusals.is_empty()
                || !tick.skipped.is_empty()
                || !tick.candidates_closed.is_empty()
                || tick.refused.is_some()
                || !tick.escalations.is_empty()
                || !tick.sealed.is_empty()
                || !tick.trials.is_empty()
                || driven.submissions > 0
                || driven.fills > 0
                || !driven.refused.is_empty()
                || !driven.reconcile_refused.is_empty()
                || driven.demand_fault.is_some()
                || rolled.is_some();
            let line = if notable {
                serde_json::json!({
                    "at_ns": at,
                    "tick_seq": tick.tick_seq,
                    "entries": tick.entries, "exits": tick.exits, "no_trades": tick.no_trades,
                    "refused": tick.refused,
                    "refusals": tick.refusals,
                    "skipped": tick.skipped.iter()
                        .map(|s| format!("{} {} {}", s.candidate.as_str(), s.code, s.detail))
                        .collect::<Vec<_>>(),
                    "closed": tick.candidates_closed.iter()
                        .map(|c| format!("{c:?}")).collect::<Vec<_>>(),
                    "escalations": tick.escalations.iter()
                        .map(|e| format!("{e:?}")).collect::<Vec<_>>(),
                    "admitted": tick.receipt.as_ref().map(|r| r.admitted.clone()),
                    "sealed": tick.sealed.iter().map(|s| s.run_id.clone()).collect::<Vec<_>>(),
                    "submissions": driven.submissions, "fills": driven.fills,
                    "reconcile_scope": driven.reconcile_scope,
                    "reconciled": driven.reconciled.len(),
                    "reconcile_deferred": driven.reconcile_deferred,
                    "reconcile_refused": driven.reconcile_refused.iter()
                        .map(|r| format!("{r:?}")).collect::<Vec<_>>(),
                    "demand_fault": driven.demand_fault,
                    "drive_refused": driven.refused.iter()
                        .map(|r| format!("{r:?}")).collect::<Vec<_>>(),
                    "rolled": rolled.map(|r| format!("{r:?}")),
                })
            } else {
                serde_json::Value::Null
            };
            Ok((tick, line))
        })();
        match step {
            Ok((tick, line)) => {
                if !line.is_null() {
                    ticks_log.push_str(&line.to_string());
                    ticks_log.push('\n');
                }
                for run in &tick.sealed {
                    sealed.insert(
                        run.account_id.clone(),
                        (
                            run.run_id.clone(),
                            run.causal_hash.clone(),
                            run.accounting_hash.clone(),
                        ),
                    );
                }
                recorded.extend(tick.trials.iter().map(|t| t.trial_spec_hash.clone()));
                refusals.extend(
                    tick.refusals
                        .iter()
                        .filter(|r| r.starts_with("record_trial") || r.starts_with("seal_run"))
                        .cloned(),
                );
            }
            Err(error) => {
                aborted = Some(format!("at {at}: {error}"));
                break;
            }
        }
        at += parsed.step;
    }
    let end = time(at.min(parsed.until).max(from));
    write(&out.join("ticks.jsonl"), ticks_log.as_bytes())?;

    // The outcomes.
    let mut executed = Vec::with_capacity(preregistered.len());
    for (key, spec, attempt_id) in &preregistered {
        let account = key.account_id();
        let hash = TrialSpecHash::derive(spec).as_str().to_owned();
        let opening = openings
            .iter()
            .find(|opening| opening.account_id == account)
            .ok_or_else(|| refused("an account without its opening"))?;
        let mut outcome = TrialOutcome {
            account_id: account.to_owned(),
            strategy_id: spec.strategy_package().strategy_package_id().to_owned(),
            trial_spec_hash: hash.clone(),
            attempt_id: attempt_id.clone(),
            status: "FAILED".to_owned(),
            reason: None,
            run_id: None,
            causal_hash: None,
            accounting_hash: None,
            replay_hash: None,
            capsule: None,
        };
        let mut tape = None;
        let mut replay = None;
        if let Some(reason) = &aborted {
            outcome.reason = Some(format!("RUN_ABORTED: {reason}"));
        } else if let Some((run_id, causal, accounting)) = sealed.get(account) {
            outcome.run_id = Some(run_id.clone());
            outcome.causal_hash = Some(causal.clone());
            outcome.accounting_hash = Some(accounting.clone());
            if recorded.contains(&hash) {
                // What the sealed trial leaves; a refusal here is the
                // attempt's outcome, never a missing one.
                let sealed = (|| -> Result<(DecisionTape, ReplayHash, String)> {
                    let sealed_tape = store::sealed_tape(&state_reader(&state)?, run_id)?;
                    let derived = replay_hash(
                        &context,
                        spec,
                        &sealed_tape,
                        &opening.initial_account_state_hash,
                    )?;
                    let capsule = capsule(&context, spec, causal, accounting)?;
                    host(runtime.record_capsule(&capsule, end.unix_ns, end))?;
                    let file = format!("capsules/{hash}.json");
                    write(
                        &out.join(&file),
                        &serde_json::to_vec_pretty(&capsule)
                            .map_err(|error| refused(format!("capsule: {error}")))?,
                    )?;
                    Ok((sealed_tape, derived, file))
                })();
                match sealed {
                    Ok((sealed_tape, derived, file)) => {
                        outcome.status = "SUCCEEDED".to_owned();
                        outcome.replay_hash = Some(derived.as_str().to_owned());
                        outcome.capsule = Some(file);
                        tape = Some(sealed_tape);
                        replay = Some(derived);
                    }
                    Err(error) => outcome.reason = Some(format!("CAPSULE_REFUSED: {error}")),
                }
            } else {
                let strategy = &outcome.strategy_id;
                let why = refusals
                    .iter()
                    .find(|r| r.contains(run_id.as_str()) && r.contains(strategy.as_str()))
                    .or_else(|| refusals.iter().find(|r| r.contains(run_id.as_str())))
                    .cloned()
                    .unwrap_or_else(|| "the seal recorded no trial".to_owned());
                if why.contains("NO_GENERATION_READ") {
                    outcome.status = "INSUFFICIENT_DATA".to_owned();
                }
                outcome.reason = Some(why);
            }
        } else if runner.run_of(account).is_some() {
            outcome.reason = Some(
                "WINDOW_ENDED_HOLDING: the account's run is still open at the window's end \
                 (a position or a working order)"
                    .to_owned(),
            );
        } else {
            outcome.status = "INSUFFICIENT_DATA".to_owned();
            outcome.reason = Some("no run opened in the window".to_owned());
        }
        host(runtime.record_attempt(
            &AttemptRow {
                attempt_id: attempt_id.clone(),
                seq: 1,
                trial_spec_hash: hash,
                status: outcome.status.clone(),
                reason: outcome.reason.clone(),
                replay_mode:
                    (outcome.status == "SUCCEEDED").then(|| ReplayMode::Shadow.code().to_owned()),
                at_ns: end.unix_ns,
            },
            end,
        ))?;
        executed.push(Executed {
            outcome,
            tape,
            replay_hash: replay,
        });
    }

    let manifest = Manifest {
        schema: MANIFEST_SCHEMA.to_owned(),
        request_sha256: sha256_hex(&parsed.bytes),
        shadow_config_sha256: context.config_sha256.clone(),
        release_bundle_id: request.release_bundle_id.clone(),
        engine_build: context.engine_build.clone(),
        package_set_hash: context.package_set_hash.clone(),
        decision_inputs_sha256: request.decision_inputs.as_ref().map(|f| f.sha256.clone()),
        replay_mode: ReplayMode::Shadow.code().to_owned(),
        window: request.window.clone(),
        accounts: openings,
        trials: executed.iter().map(|e| e.outcome.clone()).collect(),
        pinned: PINNED_STATEMENT.to_owned(),
        unpinned_inputs_sha256: sha256_hex(unpinned_text.as_bytes()),
        unpinned_inputs: unpinned.len(),
    };
    write(
        &out.join("manifest.json"),
        &serde_json::to_vec_pretty(&manifest)
            .map_err(|error| refused(format!("manifest: {error}")))?,
    )?;
    Ok((manifest, executed))
}

/// A read-only connection on the state directory's `runtime.sqlite`.
fn state_reader(state: &Path) -> Result<Connection> {
    let path = state.join(packages::RUNTIME_DATABASE);
    Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|error| refused(format!("{}: {error}", path.display())))
}

// ── the commands ────────────────────────────────────────────────────────────

/// Runs the request at `request_path` into `out`, which must not exist
/// (module doc, "The run"). The manifest is returned whatever the trials'
/// outcomes; an error is a run that could not be carried out at all.
///
/// # Errors
///
/// [`ResearchRunError`] for a refused request, a file that is not its
/// digest, an existing output directory, a host or store failure outside the
/// window's ticks.
pub fn run(request_path: &Path, out: &Path) -> Result<Manifest> {
    let parsed = parse_request(read(request_path)?)?;
    Ok(execute(&parsed, out)?.0)
}

/// What a restore established.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RestoreReport {
    /// The trials whose capsule the fresh run reproduced.
    pub reproduced: Vec<String>,
    /// The trials with no capsule (not `SUCCEEDED`), not compared.
    pub not_compared: Vec<String>,
}

/// Restores the run in `out` into the fresh directory `fresh` (module doc,
/// "The restore").
///
/// # Errors
///
/// [`ResearchRunError::InputsMoved`] when an unpinned input moved;
/// [`ResearchRunError::NotReproduced`] when a capsule is not reproduced;
/// any error of [`run`].
pub fn restore(out: &Path, fresh: &Path) -> Result<RestoreReport> {
    let manifest: Manifest = serde_json::from_slice(&read(&out.join("manifest.json"))?)
        .map_err(|error| refused(format!("manifest: {error}")))?;
    if manifest.schema != MANIFEST_SCHEMA {
        return Err(refused(format!("manifest schema is not {MANIFEST_SCHEMA}")));
    }
    let bytes = read(&out.join("request.json"))?;
    if sha256_hex(&bytes) != manifest.request_sha256 {
        return Err(refused("request.json is not the request the manifest ran"));
    }
    let parsed = parse_request(bytes)?;
    let config_bytes = pinned_bytes(&parsed.request.shadow_config, "shadow_config")?;
    let recorded_text = String::from_utf8(read(&out.join("unpinned_inputs.tsv"))?)
        .map_err(|_| refused("unpinned_inputs.tsv is not UTF-8"))?;
    if sha256_hex(recorded_text.as_bytes()) != manifest.unpinned_inputs_sha256 {
        return Err(refused("unpinned_inputs.tsv is not the manifest's"));
    }
    let recorded: Vec<String> = recorded_text
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    let now = unpinned_snapshot(&config_bytes, parsed.until)?;
    let moved = moved(&recorded, &now);
    if !moved.is_empty() {
        return Err(ResearchRunError::InputsMoved(moved));
    }

    let (_, fresh_run) = execute(&parsed, fresh)?;
    let original = state_reader(&out.join("state"))?;
    let mut report = RestoreReport {
        reproduced: Vec::new(),
        not_compared: Vec::new(),
    };
    let mut failures = Vec::new();
    for trial in &manifest.trials {
        let (Some(capsule_file), Some(run_id), Some(replay_text)) =
            (&trial.capsule, &trial.run_id, &trial.replay_hash)
        else {
            report.not_compared.push(trial.trial_spec_hash.clone());
            continue;
        };
        let capsule: ReproCapsule = serde_json::from_slice(&read(&out.join(capsule_file))?)
            .map_err(|error| refused(format!("{capsule_file}: {error}")))?;
        let original_tape = store::sealed_tape(&original, run_id)?;
        let original_hash = ReplayHash::parse(replay_text)
            .map_err(|error| refused(format!("replay hash: {error}")))?;
        let Some(again) = fresh_run
            .iter()
            .find(|e| e.outcome.trial_spec_hash == trial.trial_spec_hash)
        else {
            failures.push(format!(
                "{}: not preregistered again",
                trial.trial_spec_hash
            ));
            continue;
        };
        let (Some(tape), Some(hash)) = (&again.tape, &again.replay_hash) else {
            failures.push(format!(
                "{}: the fresh run ended {} {}",
                trial.trial_spec_hash,
                again.outcome.status,
                again.outcome.reason.clone().unwrap_or_default()
            ));
            continue;
        };
        if !capsule.matches(tape) {
            failures.push(format!(
                "{}: the fresh tape is not the capsule's",
                trial.trial_spec_hash
            ));
            continue;
        }
        match DeterminismVerdict::check(
            &original_hash,
            &original_tape,
            hash,
            tape,
            &NumericTolerance::exact(),
        ) {
            DeterminismVerdict::Reproduced => {
                report.reproduced.push(trial.trial_spec_hash.clone());
            }
            verdict => failures.push(format!("{}: {verdict:?}", trial.trial_spec_hash)),
        }
    }
    if !failures.is_empty() {
        return Err(ResearchRunError::NotReproduced(failures));
    }
    Ok(report)
}

/// The market of a `MarketId` code, for a manifest reader.
pub fn market_of(code: &str) -> Option<MarketId> {
    [MarketId::Kr, MarketId::Us]
        .into_iter()
        .find(|market| market.code() == code)
}
