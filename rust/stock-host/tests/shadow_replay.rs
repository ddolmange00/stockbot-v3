//! Offline replay of a Shadow session over the production composition — the
//! deployed `shadow_config.v1` (its boot document, lake root, accounts, feeds,
//! tails, bar lanes and derivations), the registered strategy packages, the
//! runner and execd's Shadow venue as the two services run them — in one
//! process, on a scripted clock, against a fresh state directory or a
//! prepared copy of one. Nothing is started: no pipe, no supervisor, no
//! collector; the lake is read only.
//!
//! What it answers is the operating question "how far did the day get": the
//! runner's candidates, scenarios, entry steps, No-Trade reasons, plans and
//! intents, and execd's submissions and Shadow fills, from the tape the
//! collector actually recorded. It never runs in the ordinary suite
//! (`#[ignore]`) and needs the operator's files:
//!
//! | variable | what |
//! |---|---|
//! | `SHADOW_REPLAY_CONFIG` | the deployed `shadow_config.json` (its sha256 is computed) |
//! | `SHADOW_REPLAY_OPERATOR` | the deployed operator file (`deploy.toml`): its `paths.packages` are registered and each source's `strategy_id@version` activated — what `stockctl deploy init` deployed |
//! | `SHADOW_REPLAY_PACKAGES` | instead of the operator file, `ID@VERSION,…` from this repository's `strategies/packages` |
//! | `SHADOW_REPLAY_STATE` | a directory that does not exist yet: the fresh state |
//! | `SHADOW_REPLAY_BASE` | instead of `SHADOW_REPLAY_STATE`, a prepared state directory (a copy of a deployed one): opened as it is, after its two files are brought to this build's generations ("Inherited state") |
//! | `SHADOW_REPLAY_ACTIVATE` | `1`: with `SHADOW_REPLAY_BASE`, the operator's packages are registered where not yet registered and the set activated over the base's active revision ("Inherited state") |
//! | `SHADOW_REPLAY_RETIRE` | with `SHADOW_REPLAY_ACTIVATE`, `STRATEGY_ID,…` whose deployed member goes `RETIRED` ("Inherited state") |
//! | `SHADOW_REPLAY_MIGRATE_ONLY` | `1`: with `SHADOW_REPLAY_BASE` and `SHADOW_REPLAY_FROM`, bring the two files to this build's generations and stop — the step a lot-memory conversion runs after |
//! | `SHADOW_REPLAY_FROM` / `SHADOW_REPLAY_UNTIL` | RFC 3339 instants (the boot, the last step) |
//! | `SHADOW_REPLAY_STEP_MS` | the scripted clock's step (default 1000) |
//! | `SHADOW_REPLAY_REPORT` | optional JSONL file of every step that did something |
//! | `SHADOW_REPLAY_OBSERVE` | optional SQLite file that does not exist yet: the lot observer ("The observer") |
//!
//! Exactly one of `SHADOW_REPLAY_OPERATOR` and `SHADOW_REPLAY_PACKAGES` for a
//! fresh state or an activation: the replay runs the deployment's packages,
//! never every version the repository holds — a version the deployment does
//! not run is not the day's decision, and one this build cannot compile yet
//! would refuse the register.
//!
//! ```text
//! SHADOW_REPLAY_CONFIG=C:/stock/deploy/shadow_config.json \
//! SHADOW_REPLAY_OPERATOR=C:/stock/etc/deploy.toml \
//! SHADOW_REPLAY_STATE=C:/stock/tmp/replay-kr \
//! SHADOW_REPLAY_FROM=2026-09-28T08:30:00+09:00 SHADOW_REPLAY_UNTIL=2026-09-28T15:45:00+09:00 \
//! cargo test --release -p stock-host --test shadow_replay -- --ignored --nocapture
//! ```
//!
//! The venue's quotes and prints and the runner's tape are what the lake holds
//! for the day — the collector's actual subscriptions, not what a different
//! deployment would have subscribed. The replay is therefore the recorded
//! day, re-decided by this build.
//!
//! # The clock
//!
//! Both axes of every instant come from the script: `unix_ns` is the step,
//! `monotonic_ns` the step's distance from `SHADOW_REPLAY_FROM` plus one
//! second, and [`Script`] hands the runner exactly that. The runner's
//! periodic probes (daily feeds, tails, valuation) measure their intervals on
//! `monotonic_ns`, so which lake generation a step reads is the script's, not
//! the machine's: two runs of one build over one lake step identically. The
//! `Instant` readings below time the parts of a step for the report only. The
//! clock sync is a verdict stated to the host ([`synchronized`]); no address
//! is dialled.
//!
//! # Inherited state
//!
//! With `SHADOW_REPLAY_BASE` the directory is a prepared copy — never a live
//! state directory or a backup (refused by path, as the deploy rehearsal
//! refuses live references): the runner resumes its candidates, scenarios,
//! open lots and their memory, its journal and its capital. The boot follows
//! the live one (`local.rs`): accounts initialized (every boot does it), the
//! runner booted, the instruments placed.
//!
//! Before the services open, `runtime.sqlite` and `execution.sqlite` are
//! brought to this build's generations — the migration `HostService::open`
//! runs (`host_migrate`) — and each file's lease is claimed and released at
//! the script's instant before the boot, so the package registry (which
//! refuses another generation and a held lease) can be used and the base's
//! last live owner leaves no pid behind. The host's one data repair (the
//! runtime's step to generation 7) is refused rather than skipped: every base
//! this replay is meant for is past it.
//!
//! With `SHADOW_REPLAY_ACTIVATE=1` the operator's packages are deployed the
//! way the deployment's registry step does it (`package-set.ps1`
//! `Invoke-PackageSetRegistry`): each target already deployed is kept, a
//! target that re-versions a deployed strategy first supersedes that
//! version's open candidates — or, while that version owns an open lot, keeps
//! it held `NO_NEW` beside the target (FIX-1025 C6(c)) — a held version that
//! owns nothing leaves the set, the targets not yet registered are registered,
//! and the active set — every member kept in its state, the targets `ACTIVE` —
//! is activated against the active revision. The deployment's retire list is
//! not in the operator file: `SHADOW_REPLAY_RETIRE=<strategy_id>,…` names it
//! (`package-set.ps1 -Retire`) — a deployed member of a listed strategy that
//! no target replaces goes `RETIRED`.
//!
//! # The observer
//!
//! `SHADOW_REPLAY_OBSERVE` keeps, after each step's second pump, every
//! `position_state` row whose `qty`, `stop`, `protection_due_ns`, `phase` or
//! `ladder` (the reducer's `PositionState`, `state_json`) changed since the
//! row was last kept — the first sight of a lot included — and the planner's
//! skipped drafts of the step (`TickReport::skipped`). The ledger keeps only
//! a lot's latest row; this is its history at step resolution. The runtime
//! file is read through a read-only connection; the observer file commits
//! every scripted minute, so a run that dies keeps what it saw.
//!
//! # The end
//!
//! The replay returns after its last step: no drain is asked of either
//! service (no `Request::Drain`/`Stop`, no `HostService::tick`), so execd's
//! shutdown plan and its broker evidence never come into it. Both services
//! are dropped and each file is checkpointed, so the directory is complete
//! without its write-ahead logs.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, params};
use sha2::{Digest, Sha256};
use stock_domain::error::DomainError;
use stock_domain::sqlite::{self, LeaseClock, LeasePolicy, WriterId};
use stock_host::clock_sync::{ClockSyncPolicy, ClockSyncVerdict};
use stock_host::composition::hot_set::HotSetPublisher;
use stock_host::composition::lake_daily::AsOfReads;
use stock_host::composition::runner::{Runner, TickReport};
use stock_host::deploy::OperatorFile;
use stock_host::packages::{self, Member, PackageRef};
use stock_host::service::{Clock, HostService, Result as HostResult, Time};
use stock_host::shadow_config::{ShadowConfig, ShadowExecd};
use stock_runtime::lifecycle::ServiceKind;

const NS: i64 = 1_000_000_000;
const DAY: i64 = 86_400 * NS;
const EXECUTION_DATABASE: &str = "execution.sqlite";
/// The runtime generation whose migration carries the host's data repair
/// (`service/durable.rs` `FEE_BASIS_SPLIT_GENERATION`).
const HOST_REPAIRED_GENERATION: i64 = 7;
/// Directories a replay never writes into (the deploy rehearsal's live
/// references, `rehearse.ps1`): the live state, its backups and the deployed
/// files.
const LIVE_ROOTS: [&str; 4] = [
    "c:/stock/state",
    "c:/stock/backup",
    "c:/stock/deploy",
    "c:/stock/etc",
];

struct Script(Time);

impl Clock for Script {
    fn sample(&mut self) -> HostResult<Time> {
        Ok(self.0)
    }
}

struct At(i64);

impl LeaseClock for At {
    fn now_ns(&self) -> Result<i64, DomainError> {
        Ok(self.0)
    }
}

/// The declared time source. No address is ever dialled: the verdict is
/// supplied directly, which is what `HostService` consumes in production too.
fn clock_policy() -> ClockSyncPolicy {
    ClockSyncPolicy {
        servers: vec!["127.0.0.1:123".to_string()],
        timeout_ns: 1_000_000,
        max_rtt_ns: 1_000_000,
        skew_budget_ns: 1_000,
        max_age_ns: i64::MAX,
    }
}

/// An external measurement taken now, agreeing with this host.
fn synchronized(now: Time) -> ClockSyncVerdict {
    ClockSyncVerdict {
        source: "127.0.0.1:123".to_string(),
        offset_ns: 0,
        rtt_ns: 1,
        measured_mono_ns: now.monotonic_ns,
        measured_unix_ns: now.unix_ns,
    }
}

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is required"))
}

fn flag(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| value == "1")
}

fn instant(text: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(text)
        .unwrap_or_else(|error| panic!("{text}: {error}"))
        .timestamp_nanos_opt()
        .expect("in range")
}

/// A path this replay writes into, refused under a live root ([`LIVE_ROOTS`]).
fn writable(name: &str, path: &Path) {
    let spelled = path.to_string_lossy().replace('\\', "/").to_lowercase();
    for root in LIVE_ROOTS {
        assert!(
            spelled != root && !spelled.starts_with(&format!("{root}/")),
            "{name} {} lies under {root}: a replay writes only into a copy",
            path.display()
        );
    }
}

/// The deployed strategy sources (module doc): the operator file's
/// `paths.packages`, read as `stockctl deploy init` reads them
/// ([`OperatorFile`]), or the repository's
/// `strategies/packages/<ID>/<VERSION>/strategy.toml` of each listed member.
fn deployed_sources() -> Vec<PathBuf> {
    let operator = std::env::var("SHADOW_REPLAY_OPERATOR").ok();
    let listed = std::env::var("SHADOW_REPLAY_PACKAGES").ok();
    match (operator, listed) {
        (Some(path), None) => {
            let text =
                std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
            let operator: OperatorFile =
                toml::from_str(&text).unwrap_or_else(|error| panic!("{path}: {error}"));
            assert!(
                !operator.paths.packages.is_empty(),
                "{path}: paths.packages names no strategy source"
            );
            operator.paths.packages
        }
        (None, Some(list)) => {
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../strategies/packages");
            let sources: Vec<PathBuf> = list
                .split(',')
                .map(str::trim)
                .filter(|member| !member.is_empty())
                .map(|member| {
                    let (id, version) = member
                        .split_once('@')
                        .unwrap_or_else(|| panic!("{member}: not ID@VERSION"));
                    let source = root.join(id).join(version).join("strategy.toml");
                    assert!(source.exists(), "{member}: no {}", source.display());
                    source
                })
                .collect();
            assert!(
                !sources.is_empty(),
                "SHADOW_REPLAY_PACKAGES names no member"
            );
            sources
        }
        (Some(_), Some(_)) => {
            panic!("SHADOW_REPLAY_OPERATOR and SHADOW_REPLAY_PACKAGES are exclusive")
        }
        (None, None) => panic!(
            "SHADOW_REPLAY_OPERATOR (the deployed deploy.toml) or SHADOW_REPLAY_PACKAGES \
             (ID@VERSION,...) is required: the replay runs the deployment's packages"
        ),
    }
}

/// One member per source, the `strategy_id@version` its `[identity]` states —
/// what deploy init activates for each source it registers. Two versions of
/// one strategy are refused: an active set holds one.
fn members(sources: &[PathBuf]) -> Vec<Member> {
    let mut seen = BTreeSet::new();
    sources
        .iter()
        .map(|source| {
            let text = std::fs::read_to_string(source)
                .unwrap_or_else(|error| panic!("{}: {error}", source.display()));
            let file: toml::Value = toml::from_str(&text)
                .unwrap_or_else(|error| panic!("{}: {error}", source.display()));
            let field = |name: &str| {
                file.get("identity")
                    .and_then(|identity| identity.get(name))
                    .and_then(toml::Value::as_str)
                    .unwrap_or_else(|| panic!("{}: no identity.{name}", source.display()))
                    .to_string()
            };
            let (id, version) = (field("strategy_id"), field("version"));
            assert!(
                seen.insert(id.clone()),
                "{id}: two versions in one deployment"
            );
            Member::parse(&format!("{id}@{version}")).expect("member")
        })
        .collect()
}

/// `PRAGMA user_version` through a read-only connection.
fn generation(path: &Path) -> i64 {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|db| db.query_row("PRAGMA user_version", [], |row| row.get(0)))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Brings a prepared state's two files to this build's generations, each
/// lease claimed and released at `at_ns` (module doc, "Inherited state").
fn migrate_base(state: &Path, at_ns: i64) {
    for (name, writer, ddl, version) in [
        (
            packages::RUNTIME_DATABASE,
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
        ),
        (
            EXECUTION_DATABASE,
            WriterId::StockExecd,
            sqlite::EXECUTION_DDL,
            sqlite::EXECUTION_SCHEMA_VERSION,
        ),
    ] {
        let path = state.join(name);
        assert!(
            path.is_file(),
            "SHADOW_REPLAY_BASE {} holds no {name}",
            state.display()
        );
        let found = generation(&path);
        let runtime = name == packages::RUNTIME_DATABASE;
        sqlite::open_with_wal_repairing(
            &path,
            writer,
            ddl,
            version,
            sqlite::durability_for(writer),
            at_ns,
            LeasePolicy::DEFAULT,
            &mut |_tx, from, to| {
                if runtime && to == HOST_REPAIRED_GENERATION {
                    Err(DomainError::Sqlite(format!(
                        "the runtime step {from} -> {to} carries the host's data repair: \
                         open this base once through the services, not the replay"
                    )))
                } else {
                    Ok(())
                }
            },
        )
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .release_lease()
        .unwrap_or_else(|error| panic!("{}: release: {error}", path.display()));
        eprintln!("{name}: generation {found} -> {version}, lease released");
    }
}

/// The deployment's registry step over a prepared state (module doc,
/// "Inherited state").
fn activate_base(state: &Path, from: i64) {
    let sources = deployed_sources();
    let targets = members(&sources);
    let listed = packages::list(state).expect("packages list");
    let (revision, current): (u64, Vec<(String, String, bool)>) = match &listed.active {
        Some(active) => (
            active.revision,
            active
                .members
                .iter()
                .map(|member| (member.strategy.clone(), member.state.clone(), member.held))
                .collect(),
        ),
        None => (0, Vec::new()),
    };
    eprintln!("registry revision {revision}: {current:?}");
    let mut unregistered = Vec::new();
    let mut supersede = Vec::new();
    let mut hold = BTreeSet::new();
    let mut drained = BTreeSet::new();
    for (source, target) in sources.iter().zip(&targets) {
        let handover = packages::handover(state, &target.package).expect("packages handover");
        let candidates: u64 = handover
            .open_candidates
            .iter()
            .map(|group| group.count)
            .sum();
        let deployed = handover
            .current
            .as_ref()
            .map(|member| member.strategy.clone());
        for version in &handover.held {
            if version.open_lots == 0 && version.open_candidates == 0 {
                drained.insert(version.strategy.clone());
            }
        }
        let own_lots = handover
            .open_lots
            .saturating_sub(handover.held.iter().map(|version| version.open_lots).sum());
        let own_candidates = candidates.saturating_sub(
            handover
                .held
                .iter()
                .map(|version| version.open_candidates)
                .sum(),
        );
        if deployed.as_deref() != Some(target.package.to_string().as_str()) {
            if own_lots > 0 {
                let deployed = deployed.unwrap_or_else(|| {
                    panic!(
                        "{}: {own_lots} open lot(s) and no deployed version",
                        target.package
                    )
                });
                eprintln!(
                    "{deployed} owns {own_lots} open lot(s): held NO_NEW beside {}",
                    target.package
                );
                hold.insert(deployed);
            } else if own_candidates > 0 {
                let deployed = deployed.unwrap_or_else(|| {
                    panic!(
                        "{}: {candidates} open candidate(s) and no deployed version",
                        target.package
                    )
                });
                supersede.push((
                    PackageRef::parse(&deployed).expect("deployed member"),
                    target.package.version.clone(),
                ));
            }
        }
        if !handover.target_registered {
            unregistered.push(source.clone());
        }
    }
    if !unregistered.is_empty() {
        let report = packages::register(state, &unregistered, &At(from - 50 * NS), "shadow-replay")
            .expect("packages register");
        eprintln!("registered {:?}", report.packages.len());
    }
    for (offset, (superseded, by)) in supersede.iter().enumerate() {
        let at = from - 45 * NS + i64::try_from(offset).expect("few") * NS / 1_000;
        let report = packages::supersede(state, superseded, by, &At(at), "shadow-replay")
            .expect("packages supersede");
        eprintln!(
            "superseded {superseded} by {by}: {} open candidate(s) closed",
            report.closed
        );
    }
    let retire: BTreeSet<String> = std::env::var("SHADOW_REPLAY_RETIRE")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect();
    let mut placed = BTreeSet::new();
    let mut tokens = Vec::new();
    for (strategy, member_state, held) in &current {
        if *held {
            if !drained.contains(strategy) {
                tokens.push(format!("{strategy}=NO_NEW"));
            }
            continue;
        }
        let id = strategy.split('@').next().unwrap_or_default();
        match targets.iter().find(|t| t.package.strategy_id == id) {
            Some(target) => {
                placed.insert(id.to_owned());
                if *strategy == target.package.to_string() {
                    tokens.push(format!("{strategy}={member_state}"));
                } else {
                    if hold.contains(strategy) {
                        tokens.push(format!("{strategy}=NO_NEW"));
                    }
                    tokens.push(format!("{}=ACTIVE", target.package));
                }
            }
            None if retire.contains(id) => tokens.push(format!("{strategy}=RETIRED")),
            None => tokens.push(format!("{strategy}={member_state}")),
        }
    }
    for target in &targets {
        if !placed.contains(&target.package.strategy_id) {
            tokens.push(format!("{}=ACTIVE", target.package));
        }
    }
    let set: Vec<Member> = tokens
        .iter()
        .map(|token| Member::parse(token).expect("member token"))
        .collect();
    let report = packages::activate(state, &set, revision, &At(from - 40 * NS), "shadow-replay")
        .expect("packages activate");
    eprintln!(
        "activated revision {:?} -> {}: {tokens:?}",
        report.previous_revision, report.revision
    );
}

/// The five fields of a lot the observer follows, each as its JSON text.
type Kept = [String; 5];

/// What the observer last saw of one position.
struct Seen {
    /// The row version last read.
    version: i64,
    /// The fields last kept.
    kept: Option<Kept>,
}

/// One `position_state` row as the observer reads it.
struct LotRow {
    account_id: String,
    instrument_id: String,
    lot_id: String,
    version: i64,
    updated_at_ns: i64,
    state_json: String,
}

/// The lot observer (module doc, "The observer").
struct Observer {
    out: Connection,
    runtime: Connection,
    /// Per position: what was last seen of it.
    seen: BTreeMap<String, Seen>,
    committed_at: i64,
}

impl Observer {
    fn open(path: &Path, state: &Path, meta: &[(&str, String)], at: i64) -> Observer {
        assert!(
            !path.exists(),
            "SHADOW_REPLAY_OBSERVE {} must not exist yet",
            path.display()
        );
        let out = Connection::open(path).expect("observer file");
        out.execute_batch(
            "CREATE TABLE meta (key TEXT NOT NULL PRIMARY KEY, value TEXT NOT NULL) STRICT;
             CREATE TABLE lot_step (
               step_ns INTEGER NOT NULL, position_id TEXT NOT NULL, account_id TEXT NOT NULL,
               instrument_id TEXT NOT NULL, lot_id TEXT NOT NULL, row_version INTEGER NOT NULL,
               updated_at_ns INTEGER NOT NULL, qty TEXT NOT NULL, stop TEXT NOT NULL,
               protection_due_ns TEXT NOT NULL, phase TEXT NOT NULL, ladder TEXT NOT NULL,
               PRIMARY KEY (step_ns, position_id)) STRICT;
             CREATE TABLE skipped (
               step_ns INTEGER NOT NULL, ordinal INTEGER NOT NULL, candidate_id TEXT NOT NULL,
               code TEXT NOT NULL, detail TEXT NOT NULL,
               PRIMARY KEY (step_ns, ordinal)) STRICT;",
        )
        .expect("observer schema");
        for (key, value) in meta {
            out.execute(
                "INSERT INTO meta (key, value) VALUES (?1, ?2)",
                params![key, value],
            )
            .expect("observer meta");
        }
        out.execute_batch("BEGIN").expect("observer begin");
        let runtime = Connection::open_with_flags(
            state.join(packages::RUNTIME_DATABASE),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("runtime.sqlite read-only");
        Observer {
            out,
            runtime,
            seen: BTreeMap::new(),
            committed_at: at,
        }
    }

    /// One field of a state document, as its JSON text (`null` when absent).
    fn field(state: &serde_json::Value, name: &str) -> String {
        state
            .get(name)
            .unwrap_or(&serde_json::Value::Null)
            .to_string()
    }

    fn step(&mut self, at: i64, tick: &TickReport) {
        let versions: Vec<(String, i64)> = {
            let mut stmt = self
                .runtime
                .prepare_cached("SELECT position_id, row_version FROM position_state")
                .expect("position_state");
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .expect("position_state")
                .collect::<Result<_, _>>()
                .expect("position_state")
        };
        for (position_id, row_version) in versions {
            if self
                .seen
                .get(&position_id)
                .is_some_and(|seen| seen.version == row_version)
            {
                continue;
            }
            let row = self
                .runtime
                .query_row(
                    "SELECT account_id, instrument_id, lot_id, row_version, updated_at_ns, \
                     state_json FROM position_state WHERE position_id = ?1",
                    params![position_id],
                    |row| {
                        Ok(LotRow {
                            account_id: row.get(0)?,
                            instrument_id: row.get(1)?,
                            lot_id: row.get(2)?,
                            version: row.get(3)?,
                            updated_at_ns: row.get(4)?,
                            state_json: row.get(5)?,
                        })
                    },
                )
                .expect("position_state row");
            let state: serde_json::Value =
                serde_json::from_str(&row.state_json).expect("position_state.state_json");
            let kept: Kept = [
                Self::field(&state, "qty"),
                Self::field(&state, "stop"),
                Self::field(&state, "protection_due_ns"),
                Self::field(&state, "phase"),
                Self::field(&state, "ladder"),
            ];
            let previous = self.seen.insert(
                position_id.clone(),
                Seen {
                    version: row.version,
                    kept: None,
                },
            );
            let changed = previous
                .and_then(|seen| seen.kept)
                .is_none_or(|last| last != kept);
            if changed {
                self.out
                    .execute(
                        "INSERT INTO lot_step (step_ns, position_id, account_id, instrument_id, \
                         lot_id, row_version, updated_at_ns, qty, stop, protection_due_ns, phase, \
                         ladder) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                        params![
                            at,
                            position_id,
                            row.account_id,
                            row.instrument_id,
                            row.lot_id,
                            row.version,
                            row.updated_at_ns,
                            kept[0],
                            kept[1],
                            kept[2],
                            kept[3],
                            kept[4]
                        ],
                    )
                    .expect("observer lot row");
            }
            if let Some(seen) = self.seen.get_mut(&position_id) {
                seen.kept = Some(kept);
            }
        }
        for (ordinal, skipped) in tick.skipped.iter().enumerate() {
            self.out
                .execute(
                    "INSERT INTO skipped (step_ns, ordinal, candidate_id, code, detail) \
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        at,
                        i64::try_from(ordinal).expect("few"),
                        skipped.candidate.as_str(),
                        skipped.code,
                        skipped.detail
                    ],
                )
                .expect("observer skipped row");
        }
        if at - self.committed_at >= 60 * NS {
            self.out
                .execute_batch("COMMIT; BEGIN")
                .expect("observer commit");
            self.committed_at = at;
        }
    }

    fn finish(self) {
        self.out.execute_batch("COMMIT").expect("observer commit");
    }
}

/// Every frame both services committed, moved to the other and acknowledged.
fn pump(runtime: &mut HostService, execd: &mut HostService, now: Time) {
    for _ in 0..256 {
        let mut moved = false;
        for frame in runtime.replay(now).expect("runtime replay") {
            moved = true;
            if let Some(ack) = execd.receive_frame(frame, now).expect("execd receives") {
                runtime
                    .receive_frame(ack, now)
                    .expect("runtime takes the ack");
            }
        }
        for frame in execd.replay(now).expect("execd replay") {
            moved = true;
            if let Some(ack) = runtime.receive_frame(frame, now).expect("runtime receives") {
                execd.receive_frame(ack, now).expect("execd takes the ack");
            }
        }
        if !moved {
            return;
        }
    }
    panic!("execution frames never settled");
}

fn count(db: &Connection, sql: &str) -> Vec<(String, i64)> {
    let mut stmt = db.prepare(sql).expect(sql);
    stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })
    .expect(sql)
    .collect::<Result<_, _>>()
    .expect(sql)
}

#[test]
#[ignore = "operator files and a long run; see the module doc"]
fn replay_a_shadow_session() {
    let from = instant(&env("SHADOW_REPLAY_FROM"));
    let base = std::env::var("SHADOW_REPLAY_BASE").ok().map(PathBuf::from);
    if let Some(base) = &base {
        writable("SHADOW_REPLAY_BASE", base);
        assert!(
            std::env::var("SHADOW_REPLAY_STATE").is_err(),
            "SHADOW_REPLAY_BASE and SHADOW_REPLAY_STATE are exclusive"
        );
    }
    if flag("SHADOW_REPLAY_MIGRATE_ONLY") {
        let base = base.expect("SHADOW_REPLAY_MIGRATE_ONLY needs SHADOW_REPLAY_BASE");
        migrate_base(&base, from - 60 * NS);
        return;
    }
    let config_path = PathBuf::from(env("SHADOW_REPLAY_CONFIG"));
    let until = instant(&env("SHADOW_REPLAY_UNTIL"));
    let step = std::env::var("SHADOW_REPLAY_STEP_MS")
        .ok()
        .map_or(1_000, |ms| ms.parse::<i64>().expect("step ms"))
        * 1_000_000;
    let mut report = std::env::var("SHADOW_REPLAY_REPORT")
        .ok()
        .map(|path| std::fs::File::create(path).expect("report file"));
    let sha256 = hex::encode(Sha256::digest(
        std::fs::read(&config_path).expect("shadow config"),
    ));
    // The monotonic frame starts one second before the boot (module doc, "The
    // clock").
    let time = |unix_ns: i64| Time {
        monotonic_ns: unix_ns - from + NS,
        unix_ns,
    };

    let state = match base {
        Some(base) => {
            migrate_base(&base, from - 60 * NS);
            if flag("SHADOW_REPLAY_ACTIVATE") {
                activate_base(&base, from);
            }
            base
        }
        None => {
            assert!(
                !flag("SHADOW_REPLAY_ACTIVATE"),
                "SHADOW_REPLAY_ACTIVATE needs SHADOW_REPLAY_BASE"
            );
            let state = PathBuf::from(env("SHADOW_REPLAY_STATE"));
            assert!(!state.exists(), "SHADOW_REPLAY_STATE must not exist yet");
            std::fs::create_dir_all(&state).expect("state dir");
            // What `stockctl deploy init` and `stockctl packages
            // register/activate` leave behind: runtime.sqlite with the
            // packages deployed.
            sqlite::open_with_wal_at(
                &state.join(packages::RUNTIME_DATABASE),
                WriterId::StockRuntime,
                sqlite::RUNTIME_DDL,
                sqlite::RUNTIME_SCHEMA_VERSION,
                sqlite::durability_for(WriterId::StockRuntime),
                from - 60 * NS,
                LeasePolicy::DEFAULT,
            )
            .expect("runtime.sqlite")
            .release_lease()
            .expect("released");
            let sources = deployed_sources();
            let members = members(&sources);
            eprintln!("replaying {members:?}");
            packages::register(&state, &sources, &At(from - 50 * NS), "shadow-replay")
                .expect("packages register");
            packages::activate(&state, &members, 0, &At(from - 40 * NS), "shadow-replay")
                .expect("packages activate");
            state
        }
    };
    let mut observer = std::env::var("SHADOW_REPLAY_OBSERVE").ok().map(|path| {
        let path = PathBuf::from(path);
        writable("SHADOW_REPLAY_OBSERVE", &path);
        Observer::open(
            &path,
            &state,
            &[
                ("schema", "shadow_replay.observer.v1".to_owned()),
                ("config_sha256", sha256.clone()),
                ("from_ns", from.to_string()),
                ("until_ns", until.to_string()),
                ("step_ns", step.to_string()),
                ("state", state.display().to_string()),
            ],
            from,
        )
    });

    let now = time(from);
    let mut execd = HostService::open(
        &state,
        ServiceKind::Execd,
        "replay",
        now,
        LeasePolicy::DEFAULT,
        DAY,
    )
    .expect("execd opens");
    let mut runtime = HostService::open(
        &state,
        ServiceKind::Runtime,
        "replay",
        now,
        LeasePolicy::DEFAULT,
        DAY,
    )
    .expect("runtime opens");
    runtime.note_clock_sync(Ok(synchronized(now)), &clock_policy(), now);
    let hello_runtime = runtime.begin_connection(now).expect("runtime hello");
    let hello_execd = execd.begin_connection(now).expect("execd hello");
    runtime
        .receive_frame(hello_execd, now)
        .expect("runtime takes hello");
    execd
        .receive_frame(hello_runtime, now)
        .expect("execd takes hello");

    let runtime_config = ShadowConfig::load(&config_path, &sha256).expect("shadow config");
    runtime_config
        .initialize_accounts(&mut runtime, now)
        .expect("accounts");
    let budget = runtime_config.budget();
    let boot_started = std::time::Instant::now();
    let mut runner_config = runtime_config
        .runner_config("shadow-replay", now)
        .expect("runner config");
    // The daily history as it stood at `SHADOW_REPLAY_FROM`, not as the lake was rewritten
    // since (`readiness_probe.rs`, "What the instant means"): under the commit clock a month the
    // lake rewrote after the instant reads as nothing knowable at `CURRENT`, so a replay run after
    // the evening's daily ingest would boot without that month's history.
    let as_of: AsOfReads = AsOfReads::default();
    if let Some(daily) = runner_config.daily.as_mut() {
        daily.read_as_of_generations(as_of.clone());
    }
    // The boot's stages on the wall clock, as the service logs them (`SHADOW_BOOT_STAGE`).
    let mut stage_at = std::time::Instant::now();
    let mut runner = Runner::boot_traced(&mut runtime, runner_config, now, &mut |stage| {
        eprintln!("boot stage {stage}: {} ms", stage_at.elapsed().as_millis());
        stage_at = std::time::Instant::now();
    })
    .expect("the runner boots");
    runner.place_instruments(runtime_config.instrument_markets());
    eprintln!("booted in {:?}", boot_started.elapsed());
    for read in as_of.lock().expect("as-of reads").iter() {
        eprintln!(
            "daily as of the instant: {} {} CURRENT gen {} -> read gen {:?}{}",
            read.market,
            read.partition,
            read.current_generation,
            read.read_generation,
            read.not_measured
                .as_deref()
                .map_or_else(String::new, |why| format!(" (not read: {why})"))
        );
    }
    let mut demand = HotSetPublisher::new(&state, "shadow-replay");
    let venue_config = ShadowConfig::load(&config_path, &sha256).expect("shadow config");
    let mut venue = ShadowExecd::new(venue_config, &execd, now)
        .expect("the venue opens")
        .following_demand(&state);

    let mut totals: BTreeMap<&str, i64> = BTreeMap::new();
    // Wall time of each part of a step, ms: the loop-blocking question.
    let mut runner_ms: Vec<u128> = Vec::new();
    let mut venue_ms: Vec<u128> = Vec::new();
    let mut pump_ms: Vec<u128> = Vec::new();
    // The desk's display passes, as the service loop runs them after each tick (`local.rs`).
    let mut display = stock_host::composition::valuation::DisplayPublisher::new(0);
    let mut display_ms: Vec<u128> = Vec::new();
    // The runner's own stages per step (`TickReport::stage_ns`, `tick.plan.*` included), ms.
    let mut stage_ms: BTreeMap<&'static str, Vec<u128>> = BTreeMap::new();
    // `SHADOW_REPLAY_MAX_WALL_S`: stop stepping after this much wall time — a measurement of a
    // slow build need not replay the whole window.
    let max_wall = std::env::var("SHADOW_REPLAY_MAX_WALL_S")
        .ok()
        .map(|s| std::time::Duration::from_secs(s.parse().expect("SHADOW_REPLAY_MAX_WALL_S")));
    let mut next_progress = from + 3_600 * NS;
    let mut at = from;
    let mut clock = Script(now);
    let started = std::time::Instant::now();
    let mut last_sync = from;
    while at <= until {
        let now = time(at);
        clock.0 = now;
        if at - last_sync >= 60 * NS {
            runtime.note_clock_sync(Ok(synchronized(now)), &clock_policy(), now);
            last_sync = at;
        }
        let part = std::time::Instant::now();
        let tick = runner
            .tick(&mut runtime, &mut clock, budget)
            .unwrap_or_else(|error| panic!("runner tick at {at}: {error:?}"));
        let step_ms = part.elapsed().as_millis();
        runner_ms.push(step_ms);
        // A step past a second says where it went (the wall stages over 100 ms).
        if step_ms >= 1_000 {
            let slow: Vec<String> = tick
                .stage_ns
                .iter()
                .filter(|(stage, ns)| stage.starts_with("wall.") && *ns >= 100_000_000)
                .map(|(stage, ns)| format!("{stage}={}ms", ns / 1_000_000))
                .collect();
            eprintln!("slow step at {at}: {step_ms} ms: {}", slow.join(" "));
        }
        let part = std::time::Instant::now();
        for line in display.step(&mut runner, &mut runtime, now) {
            if line.contains("DISPLAY_PASS_SLOW") {
                eprintln!("at {at}: {line}");
            }
        }
        display_ms.push(part.elapsed().as_millis());
        for &(stage, ns) in &tick.stage_ns {
            stage_ms
                .entry(stage)
                .or_default()
                .push(u128::from(ns) / 1_000_000);
        }
        if let Some(reason) = demand.publish(&runner, at) {
            eprintln!("{reason}");
        }
        let part = std::time::Instant::now();
        pump(&mut runtime, &mut execd, now);
        let pumped = part.elapsed().as_millis();
        let part = std::time::Instant::now();
        let rolled = venue.roll(&execd, now).expect("venue roll");
        let driven = venue
            .tick(&mut execd, now)
            .unwrap_or_else(|error| panic!("venue tick at {at}: {error:?}"));
        venue_ms.push(part.elapsed().as_millis());
        let part = std::time::Instant::now();
        pump(&mut runtime, &mut execd, now);
        pump_ms.push(pumped + part.elapsed().as_millis());
        if let Some(observer) = observer.as_mut() {
            observer.step(at, &tick);
        }
        if at >= next_progress {
            eprintln!("at {at}: {totals:?}");
            next_progress += 3_600 * NS;
        }

        *totals.entry("inputs").or_default() += tick.inputs as i64;
        *totals.entry("no_trades").or_default() += tick.no_trades as i64;
        *totals.entry("entries").or_default() += tick.entries as i64;
        *totals.entry("exits").or_default() += tick.exits as i64;
        *totals.entry("refusals").or_default() += tick.refusals.len() as i64;
        *totals.entry("skipped").or_default() += tick.skipped.len() as i64;
        *totals.entry("drives").or_default() += driven.drives as i64;
        *totals.entry("submissions").or_default() += driven.submissions as i64;
        *totals.entry("fills").or_default() += driven.fills as i64;
        *totals.entry("drive_refused").or_default() += driven.refused.len() as i64;
        let notable = tick.entries > 0
            || tick.exits > 0
            || !tick.refusals.is_empty()
            || !tick.skipped.is_empty()
            || !tick.candidates_closed.is_empty()
            || tick.refused.is_some()
            || !tick.escalations.is_empty()
            || driven.submissions > 0
            || driven.fills > 0
            || !driven.refused.is_empty()
            || rolled.is_some();
        if notable && let Some(file) = report.as_mut() {
            let line = serde_json::json!({
                "at_ns": at,
                "tick_seq": tick.tick_seq,
                "entries": tick.entries, "exits": tick.exits, "no_trades": tick.no_trades,
                "refused": tick.refused,
                "refusals": tick.refusals,
                "skipped": tick.skipped.iter().map(|s| format!("{} {} {}", s.candidate.as_str(), s.code, s.detail)).collect::<Vec<_>>(),
                "closed": tick.candidates_closed.iter().map(|c| format!("{c:?}")).collect::<Vec<_>>(),
                "escalations": tick.escalations.iter().map(|e| format!("{e:?}")).collect::<Vec<_>>(),
                "admitted": tick.receipt.as_ref().map(|r| r.admitted.clone()),
                "drives": driven.drives, "submissions": driven.submissions, "fills": driven.fills,
                "drive_refused": driven.refused.iter().map(|r| format!("{r:?}")).collect::<Vec<_>>(),
                "rolled": rolled.map(|r| format!("{r:?}")),
            });
            writeln!(file, "{line}").expect("report line");
        }
        at += step;
        if max_wall.is_some_and(|max| started.elapsed() >= max) {
            eprintln!("stopped at {at}: SHADOW_REPLAY_MAX_WALL_S reached");
            break;
        }
    }
    if let Some(observer) = observer.take() {
        observer.finish();
    }
    eprintln!("replayed in {:?}: {totals:?}", started.elapsed());
    for (stage, samples) in &mut stage_ms {
        samples.sort_unstable();
        let n = samples.len().max(1);
        let pick = |q: usize| samples.get((n * q / 1000).min(n - 1)).copied().unwrap_or(0);
        eprintln!(
            "stage {stage} ms: n {} p50 {} p99 {} max {} sum {}",
            samples.len(),
            pick(500),
            pick(990),
            samples.last().copied().unwrap_or(0),
            samples.iter().sum::<u128>()
        );
    }
    for (label, samples) in [
        ("runner", &mut runner_ms),
        ("display", &mut display_ms),
        ("venue", &mut venue_ms),
        ("pump", &mut pump_ms),
    ] {
        samples.sort_unstable();
        let n = samples.len().max(1);
        let pick = |q: usize| samples.get((n * q / 1000).min(n - 1)).copied().unwrap_or(0);
        eprintln!(
            "{label} step ms: p50 {} p99 {} p999 {} max {} (>=1000 ms: {})",
            pick(500),
            pick(990),
            pick(999),
            samples.last().copied().unwrap_or(0),
            samples.iter().filter(|ms| **ms >= 1000).count()
        );
    }

    // What common truth holds, at the last step, for every candidate with a
    // scenario: each capability's state, age and observation count.
    {
        let db = Connection::open_with_flags(
            state.join(packages::RUNTIME_DATABASE),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("runtime.sqlite");
        let ready: Vec<String> = {
            let mut stmt = db
                .prepare("SELECT instrument_id FROM candidate_record WHERE state = 'SCENARIO_READY' ORDER BY 1")
                .expect("ready");
            stmt.query_map([], |row| row.get::<_, String>(0))
                .expect("ready")
                .collect::<Result<_, _>>()
                .expect("ready")
        };
        let markets = runtime_config.instrument_markets();
        for instrument in ready.iter().take(12) {
            let Some(market) = markets.get(instrument) else {
                continue;
            };
            let view = runner
                .truth()
                .view(*market, instrument, 0, until)
                .expect("a view");
            let line: Vec<String> = view
                .capabilities
                .iter()
                .filter(|(id, _)| {
                    id.0.starts_with("OHLCV.")
                        || id.0.starts_with("STRUCTURE.")
                        || id.0.starts_with("SESSION.")
                })
                .map(|(id, capability)| {
                    format!(
                        "{}={:?}/age {}s/n {}",
                        id.0,
                        capability.quality,
                        (until - capability.observed_at_ns) / NS,
                        capability.observations
                    )
                })
                .collect();
            eprintln!("{instrument}: {}", line.join(" | "));
        }
        for (label, sql) in [
            (
                "candidates",
                "SELECT state || '/' || coalesce(entry_state,'-') || '/' || coalesce(terminal_reason,'-'), count(*) FROM candidate_record GROUP BY 1",
            ),
            // No-trade reasons are no longer kept (runtime generation 29 dropped `no_trade_*`,
            // FIX-1025 B7); the run's `no_trades` total above counts them.
            (
                "intents",
                "SELECT account_id, count(*) FROM execution_intents GROUP BY 1",
            ),
            (
                "positions",
                "SELECT account_id || ' ' || instrument_id, qty_raw FROM open_positions",
            ),
        ] {
            eprintln!("{label}: {:?}", count(&db, sql));
        }
        let db = Connection::open_with_flags(
            state.join(EXECUTION_DATABASE),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("execution.sqlite");
        for (label, sql) in [
            ("orders", "SELECT state, count(*) FROM orders GROUP BY 1"),
            ("fills", "SELECT side, count(*) FROM fills GROUP BY 1"),
            (
                "outbox",
                "SELECT channel, count(*) FROM ipc_outbox GROUP BY 1",
            ),
        ] {
            eprintln!("{label}: {:?}", count(&db, sql));
        }
    }

    // The end (module doc): no drain is asked; the services go, and each file
    // is checkpointed into itself.
    drop(venue);
    drop(demand);
    drop(runner);
    drop(execd);
    drop(runtime);
    for name in [packages::RUNTIME_DATABASE, EXECUTION_DATABASE] {
        let path = state.join(name);
        let busy: i64 = Connection::open(&path)
            .and_then(|db| db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0)))
            .unwrap_or_else(|error| panic!("{}: checkpoint: {error}", path.display()));
        assert_eq!(busy, 0, "{}: the checkpoint was blocked", path.display());
    }
}
