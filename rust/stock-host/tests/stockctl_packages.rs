//! Golden: `stockctl packages` — the operator path that puts strategy packages
//! into `runtime.sqlite` and moves the active pointer (`plan/S8.md` §C,
//! IMP-30 §5/§6, IMP-95 §2/§3).
//!
//! The store's own gates are defended in `stock-strategy`'s
//! `golden_registry_activation.rs`. What is defended here is the composition
//! onto the runtime's file:
//!
//! 1. **Registration** compiles under the one production context
//!    (`packages::context`, which reproduces the pinned artifact digests), is
//!    content-addressed, and a replay — the same file later, or a comment-only
//!    edit — writes nothing. A batch is all-or-nothing: a later source that is
//!    refused, including by a registered row that does not reproduce, leaves
//!    every earlier one unwritten.
//! 2. **Activation** deploys the full desired set, one state per token, and is
//!    exactly what `list` prints and what the runtime reads back with
//!    `store::load_active` under the same context; a stale expectation, an
//!    unregistered package and a registered row that does not prove the package
//!    it names are refused with the pointer where it was, and `list` does not
//!    print a ledger that contradicts itself.
//! 3. **The membership gates**: a strategy dropped or re-versioned while it has
//!    open lots or open candidates (`OPEN_OWNERS`), a retired package deployed
//!    again (`RETIRED_TERMINAL`), and `RETIRED` while lots are open
//!    (`RETIRE_WITH_OPEN_POSITIONS`) — for `activate` and `rollback` alike.
//! 4. **The file stays the runtime's**: a missing or uninitialised
//!    `runtime.sqlite` is never created, another schema generation is never
//!    migrated, a lease that names a process — live or left by a crash — is
//!    never taken over, the lease is released after every command, and an
//!    unreadable clock refuses before anything is claimed.
//! 5. **The command line** prints one JSON line per outcome and exits 1 unless
//!    it is `ok` (the `stockctl` binary itself, driven as a process).
//! 6. **Supersession**: the deployed version's open candidates close
//!    `SUPERSEDED` through the lifecycle kernel's own transition, linked to
//!    the new version's registered package with who decided it; nothing else
//!    is written, the rows restore as the runner restores them, the handover
//!    then reads clear, and a second run writes nothing. An open lot
//!    (`OPEN_LOTS`) or anything working toward an order (`WORKING_ORDERS`)
//!    refuses it, as do an unregistered version and a strategy the active set
//!    does not deploy at either version (`NOT_CURRENT`).
//!
//! Every test owns a temporary state directory; nothing reads or writes
//! `data/`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::{Value, json};
use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::entry::EntryState;
use stock_domain::error::DomainError;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::Price;
use stock_domain::scenario::{
    Horizon, Invalidation, InvalidationKind, ScenarioCoordinates, ScenarioEnvelope,
};
use stock_domain::sqlite::{self, LeaseClock, LeasePolicy, WriterConnection, WriterId};
use stock_domain::time::Pit4;
use stock_host::packages::{
    self, ACTIVATE_REASON, ActivateReport, DeploymentView, ListReport, Member, MemberView,
    OpenLots, PackageRef, PackagesError, Registration, RollbackReport, SUPERSEDE_REASON,
    SupersedeReport, SupersededGroup,
};
use stock_strategy::ir::{RawIdentity, RuntimeState};
use stock_strategy::lifecycle::{
    CandidateRecordWire, CandidateRegistry, DiscoverySignal, OrderMark,
};
use stock_strategy::registry::store::{self, OpenPositionCount};

const STOCKCTL: &str = env!("CARGO_BIN_EXE_stockctl");

/// The fixed timeline of the library-level tests: the runtime "booted" at T0.
const T0: i64 = 1_758_400_000_000_000_000;
const SECOND: i64 = 1_000_000_000;
const ACTOR: &str = "golden";

const S04: &str = "S04_SWING_BREAKOUT@1.0.0";
const S04_V2: &str = "S04_SWING_BREAKOUT@2.0.0";
const ACC: &str = "ACC_HIDDEN_GEM@1.0.0";
const HUMAN: &str = "HUMAN_MANUAL@1.0.0";

// ------------------------------------------------------------------ fixtures

fn repository(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(relative)
}

/// The declared-only S04 variant: compiles, because every input it reads has
/// a producer.
fn s04() -> PathBuf {
    repository("../stock-strategy/tests/fixtures/accept/S04_SWING_BREAKOUT_declared_only.toml")
}

fn acc() -> PathBuf {
    repository("../stock-strategy/tests/fixtures/accept/ACC_HIDDEN_GEM_declared_only.toml")
}

/// The package of every lot a person opens (`plan/impl/STAGE-BOUNDARIES.md` §9-3).
fn human_manual() -> PathBuf {
    repository("../../strategies/packages/HUMAN_MANUAL/1.0.0/strategy.toml")
}

/// A deterministic compile refusal: a guard reads a name no producer answers
/// to (the stock-strategy reject corpus). The canonical packages both compile.
fn refused_source() -> PathBuf {
    repository("../stock-strategy/tests/fixtures/reject/undeclared_input_guard_identifier.toml")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).expect("fixture is readable")
}

/// The S04 source under identity version 2.0.0 — a different package of the
/// same strategy (the first `version = "1.0.0"` is `[identity]`'s).
fn s04_v2_text() -> String {
    let text = read(&s04());
    let v2 = text.replacen("version = \"1.0.0\"", "version = \"2.0.0\"", 1);
    assert_ne!(v2, text, "the fixture names its identity version");
    v2
}

/// A clock that always reads one instant.
struct At(i64);

impl LeaseClock for At {
    fn now_ns(&self) -> Result<i64, DomainError> {
        Ok(self.0)
    }
}

/// A clock that cannot be read.
struct Broken;

impl LeaseClock for Broken {
    fn now_ns(&self) -> Result<i64, DomainError> {
        Err(DomainError::SystemClock("the clock is broken".to_owned()))
    }
}

/// `T0 + seconds`.
fn at(seconds: i64) -> At {
    At(T0 + seconds * SECOND)
}

fn member(token: &str) -> Member {
    Member::parse(token).expect("a valid member token")
}

/// A temporary state directory, removed on drop.
struct State(PathBuf);

impl State {
    fn empty(tag: &str) -> State {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "stockctl-packages-{tag}-{}-{}-{nanos}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).expect("temporary state directory");
        State(path)
    }

    /// What `stock-runtime`'s first boot and a clean stop leave behind: the
    /// schema at this build's generation and a released writer lease.
    fn booted(tag: &str) -> State {
        let state = State::empty(tag);
        state
            .runtime(T0)
            .release_lease()
            .expect("a clean stop releases");
        state
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn db(&self) -> PathBuf {
        self.0.join("runtime.sqlite")
    }

    /// The runtime holding its writer lease (this process stands in for it).
    fn runtime(&self, now: i64) -> WriterConnection {
        sqlite::open_with_wal_at(
            &self.db(),
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            sqlite::durability_for(WriterId::StockRuntime),
            now,
            LeasePolicy::DEFAULT,
        )
        .expect("the runtime opens its file")
    }

    /// A raw connection for arranging what a runtime would have written.
    fn raw(&self) -> Connection {
        Connection::open(self.db()).expect("raw connection")
    }

    fn read_only(&self) -> Connection {
        Connection::open_with_flags(self.db(), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("read-only connection")
    }

    fn count(&self, table: &str) -> i64 {
        self.read_only()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .expect("countable")
    }

    /// `(writer, pid, lease_token)` of the lease row.
    fn lease(&self) -> (String, i64, i64) {
        self.read_only()
            .query_row(
                "SELECT writer, pid, lease_token FROM writer_lease",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("one lease row")
    }

    /// `(created_at_ns, actor, reason)` of one deployment revision.
    fn decision(&self, revision: i64) -> (i64, String, String) {
        self.read_only()
            .query_row(
                "SELECT created_at_ns, actor, reason FROM deployment_set WHERE revision = ?1",
                [revision],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("the revision exists")
    }

    fn user_version(&self) -> i64 {
        self.read_only()
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("readable header")
    }

    /// Whether `strategy_id@version` is registered.
    fn registered(&self, strategy_id: &str, version: &str) -> bool {
        self.read_only()
            .query_row(
                "SELECT count(*) FROM package_record WHERE strategy_id = ?1 AND version = ?2",
                [strategy_id, version],
                |row| row.get::<_, i64>(0),
            )
            .expect("countable")
            == 1
    }

    fn source(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, text).expect("source written");
        path
    }

    /// A lot the runtime would have written for `strategy_id`.
    fn open_lot(&self, position_id: &str, strategy_id: &str, package_hash: &str, qty: i64) {
        self.raw()
            .execute(
                "INSERT INTO open_positions (position_id, account_id, market, instrument_id,
                   qty_raw, qty_scale, avg_price_raw, price_scale, management_owner_strategy,
                   strategy_package_id, package_hash, package_version, originating_scenario_id,
                   originating_scenario_revision, position_policy_version, entry_decision_id,
                   opened_at_ns, updated_at_ns)
                 VALUES (?1, 'KR-1', 'KR', '005930', ?2, 0, 70000, 0, ?3, ?4, ?4, '1.0.0',
                   'SC-1', 1, '1.0.0', 'D-1', ?5, ?5)",
                params![position_id, qty, strategy_id, package_hash, T0],
            )
            .expect("lot arranged");
    }

    /// A lot `strategy_id`'s management holds in `phase` — its `position_state`
    /// row, as the runner's tick writes one from the lot's opening, before any
    /// share is held (no `open_positions` row yet).
    fn managed_lot(&self, position_id: &str, strategy_id: &str, phase: &str) {
        let state = json!({
            "instrument_id": "005930",
            "pin": {"management_owner_strategy": strategy_id},
            "phase": phase,
        });
        self.raw()
            .execute(
                "INSERT INTO position_state (position_id, account_id, instrument_id, lot_id,
                   applied_cursor, row_version, updated_at_ns, state_json, sidecar_json)
                 VALUES (?1, 'KR-1', '005930', ?1, 0, 1, ?2, ?3, '{}')",
                params![position_id, T0, state.to_string()],
            )
            .expect("managed lot arranged");
    }

    /// The managed lot moved to `phase`, its pin as it was.
    fn settle_managed_lot(&self, position_id: &str, phase: &str) {
        let changed = self
            .raw()
            .execute(
                "UPDATE position_state SET row_version = row_version + 1,
                   state_json = json_set(state_json, '$.phase', ?2)
                 WHERE position_id = ?1",
                params![position_id, phase],
            )
            .expect("managed lot moved");
        assert_eq!(changed, 1);
    }

    /// The lot sold out: the row stays, at zero shares, as the lot ledger
    /// leaves every closed lot.
    fn close_lot(&self, position_id: &str) {
        let changed = self
            .raw()
            .execute(
                "UPDATE open_positions SET qty_raw = 0, state_revision = state_revision + 1
                 WHERE position_id = ?1",
                [position_id],
            )
            .expect("lot closed");
        assert_eq!(changed, 1);
    }

    /// A `DISCOVERED` candidate of `strategy_id@version`, as the Shadow runner
    /// writes one; its id.
    fn open_candidate(&self, strategy_id: &str, version: &str) -> String {
        let id = format!("005930:{strategy_id}@{version}:BASE:DAYS:1");
        let record = json!({
            "id": id,
            "state": "DISCOVERED",
            "entry": null,
            "discovery_axis": "STRUCTURAL",
            "created": {"decision_at_ns": T0},
            "revision": 0,
            "terminal": null,
        });
        self.raw()
            .execute(
                "INSERT INTO candidate_record (candidate_id, instrument_id, strategy_id,
                   strategy_version, structural_scope, horizon, discovery_epoch, state,
                   entry_state, discovery_axis, created_at_ns, revision, row_version,
                   terminal_reason, ended_at_ns, record_json)
                 VALUES (?1, '005930', ?2, ?3, 'BASE', 'DAYS', 1, 'DISCOVERED', NULL,
                   'STRUCTURAL', ?4, 0, 1, NULL, NULL, ?5)",
                params![id, strategy_id, version, T0, record.to_string()],
            )
            .expect("candidate arranged");
        id
    }

    /// The candidate closed as the kernel closes one: its reason, its instant,
    /// one more revision.
    fn close_candidate(&self, candidate_id: &str) {
        let changed = self
            .raw()
            .execute(
                "UPDATE candidate_record
                    SET state = 'CLOSED', terminal_reason = 'HORIZON_EXPIRED',
                        ended_at_ns = ?2, revision = revision + 1,
                        row_version = row_version + 1,
                        record_json = json_set(record_json, '$.state', 'CLOSED',
                          '$.revision', revision + 1,
                          '$.terminal', json_object('reason', 'HORIZON_EXPIRED', 'at_ns', ?2))
                  WHERE candidate_id = ?1",
                params![candidate_id, T0 + SECOND],
            )
            .expect("candidate closed");
        assert_eq!(changed, 1);
    }

    /// A record the lifecycle kernel produced, inserted as the durable tick
    /// inserts a candidate (row version 1).
    fn record(&self, wire: &CandidateRecordWire) {
        let id = &wire.id;
        self.raw()
            .execute(
                "INSERT INTO candidate_record (candidate_id, instrument_id, strategy_id,
                   strategy_version, structural_scope, horizon, discovery_epoch, state,
                   entry_state, discovery_axis, created_at_ns, revision, row_version,
                   terminal_reason, ended_at_ns, record_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 1, ?13, ?14, ?15)",
                params![
                    id.as_str(),
                    id.instrument_id(),
                    id.strategy_id(),
                    id.strategy_version(),
                    id.structural_scope(),
                    id.horizon().code(),
                    id.discovery_epoch(),
                    wire.state.code(),
                    wire.entry.map(|entry| entry.code()),
                    wire.discovery_axis.code(),
                    wire.created.decision_at_ns(),
                    wire.revision,
                    wire.terminal.map(|end| end.reason.code()),
                    wire.terminal.map(|end| end.at_ns),
                    serde_json::to_string(wire).expect("the record encodes"),
                ],
            )
            .expect("candidate recorded");
    }

    /// `(state, terminal_reason, ended_at_ns, revision, row_version)` of one
    /// candidate row.
    fn candidate_row(&self, candidate_id: &str) -> (String, Option<String>, Option<i64>, i64, i64) {
        self.read_only()
            .query_row(
                "SELECT state, terminal_reason, ended_at_ns, revision, row_version
                   FROM candidate_record WHERE candidate_id = ?1",
                [candidate_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .expect("the candidate row")
    }

    /// `(from_version, to_version, to_package_id, decided_at_ns, actor,
    /// reason)` of a candidate's supersession link, if it has one.
    fn supersession(
        &self,
        candidate_id: &str,
    ) -> Option<(String, String, String, i64, String, String)> {
        self.read_only()
            .query_row(
                "SELECT from_version, to_version, to_package_id, decided_at_ns, actor, reason
                   FROM candidate_supersession WHERE candidate_id = ?1",
                [candidate_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )
            .optional()
            .expect("readable")
    }

    /// Every candidate document, as the runner reads them back.
    fn candidate_wires(&self) -> Vec<CandidateRecordWire> {
        let conn = self.read_only();
        let mut statement = conn
            .prepare("SELECT record_json FROM candidate_record ORDER BY candidate_id")
            .expect("prepared");
        statement
            .query_map([], |row| row.get::<_, String>(0))
            .expect("queried")
            .map(|json| serde_json::from_str(&json.expect("a row")).expect("a record"))
            .collect()
    }

    /// A raw writer with the foreign keys turned off — the hostile or broken
    /// writer the ledger checks exist for.
    fn hostile(&self) -> Connection {
        let conn = self.raw();
        conn.pragma_update(None, "foreign_keys", "OFF")
            .expect("pragma applies");
        conn
    }

    /// A `package_record` row that did not come through `store::register`.
    fn plant(
        &self,
        strategy_id: &str,
        version: &str,
        package_id: &str,
        spkg: &[u8],
        manifest: &str,
    ) {
        self.hostile()
            .execute(
                "INSERT INTO package_record (package_id, strategy_id, version, package_hash,
                   fingerprint, ir_hash, manifest_json, spkg_pb, created_at_ns)
                 VALUES (?1, ?2, ?3, ?1, 'planted', 'planted', ?4, ?5, ?6)",
                params![package_id, strategy_id, version, manifest, spkg, T0],
            )
            .expect("planted");
    }

    /// A revision that did not come through `store::activate`, made active.
    fn plant_revision(&self, revision: i64, members: &[(&str, &str, &str)]) {
        let hostile = self.hostile();
        hostile
            .execute(
                "INSERT INTO deployment_set (revision, created_at_ns, actor, reason)
                 VALUES (?1, ?2, 'hostile', 'planted')",
                params![revision, T0],
            )
            .expect("a revision");
        for (strategy_id, package_id, state) in members {
            hostile
                .execute(
                    "INSERT INTO deployment_member (revision, strategy_id, package_id,
                       runtime_state) VALUES (?1, ?2, ?3, ?4)",
                    params![revision, strategy_id, package_id, state],
                )
                .expect("a member");
        }
        hostile
            .execute(
                "UPDATE active_pointer SET revision = ?1 WHERE id = 1",
                [revision],
            )
            .expect("pointed at it");
    }
}

impl Drop for State {
    fn drop(&mut self) {
        if self.0.parent() == Some(std::env::temp_dir().as_path()) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

/// The Shadow runner's lifecycle kernel: candidates exactly as
/// `CandidateRegistry` discovers, observes, readies and closes them, at
/// `T0 + seconds`.
struct Kernel(CandidateRegistry);

impl Kernel {
    fn new() -> Kernel {
        Kernel(CandidateRegistry::new())
    }

    /// A `DISCOVERED` candidate of `token` (`strategy_id@version`) on
    /// `instrument` in `scope`.
    fn discover(
        &mut self,
        token: &str,
        instrument: &str,
        scope: &str,
        seconds: i64,
    ) -> CandidateId {
        let package = PackageRef::parse(token).expect("a token");
        let at = T0 + seconds * SECOND;
        let signal = DiscoverySignal::new(
            InstrumentId::new(instrument).expect("an instrument"),
            scope,
            Horizon::Days,
            Pit4::new(at, at, at, at).expect("four clocks"),
        )
        .expect("a signal");
        let identity = RawIdentity {
            strategy_id: package.strategy_id,
            version: package.version,
        };
        self.0
            .discover(&signal, &identity, DiscoveryAxis::Structural)
            .expect("discovered")
            .candidate_id
    }

    fn observe(&mut self, id: &CandidateId, seconds: i64) {
        self.0
            .advance(id, CandidateState::Observing, T0 + seconds * SECOND)
            .expect("observing");
    }

    /// `SCENARIO_READY` at `WATCH` at `T0 + seconds`, under scenario
    /// `scenario_id`, which expires at `T0 + expires`.
    fn ready(&mut self, id: &CandidateId, scenario_id: &str, seconds: i64, expires: i64) {
        let at = T0 + seconds * SECOND;
        let price = |raw| Price::new(raw, 0).expect("a price");
        let scenario = ScenarioEnvelope::new(
            scenario_id.to_owned(),
            1,
            id.clone(),
            Horizon::Days,
            String::new(),
            vec!["BREAKOUT_RETEST".to_owned()],
            ScenarioCoordinates::new(
                price(10_000),
                Some(price(9_500)),
                Some(price(11_000)),
                "M15 close above the base".to_owned(),
                T0 + expires * SECOND,
            )
            .expect("coordinates"),
            vec![Invalidation {
                kind: InvalidationKind::Thesis,
                spec: "base lost".to_owned(),
            }],
            "S04.pm.v1".to_owned(),
            vec![],
        )
        .expect("a scenario");
        self.0
            .attach_scenario(id, scenario, at)
            .expect("scenario ready");
    }

    fn expire(&mut self, id: &CandidateId, seconds: i64) {
        self.0
            .close(
                id,
                CandidateTerminalReason::HorizonExpired,
                T0 + seconds * SECOND,
            )
            .expect("expired");
    }

    fn wire(&self, id: &CandidateId) -> CandidateRecordWire {
        self.0
            .records()
            .into_iter()
            .find(|wire| wire.id == *id)
            .expect("recorded")
    }
}

fn group(state: &str, entry_state: &str, count: u64) -> SupersededGroup {
    SupersededGroup {
        state: state.to_owned(),
        entry_state: entry_state.to_owned(),
        count,
    }
}

fn supersede(
    state: &State,
    token: &str,
    by: &str,
    seconds: i64,
) -> Result<SupersedeReport, PackagesError> {
    let superseded = PackageRef::parse(token).expect("a token");
    packages::supersede(state.path(), &superseded, by, &at(seconds), ACTOR)
}

/// Registers `sources` at `T0 + seconds`; their hashes by strategy token.
fn register(state: &State, sources: &[PathBuf], seconds: i64) -> BTreeMap<String, String> {
    packages::register(state.path(), sources, &at(seconds), ACTOR)
        .expect("the fixtures register")
        .packages
        .into_iter()
        .map(|registered| (registered.strategy, registered.package_hash))
        .collect()
}

/// Registers S04 1.0.0, S04 2.0.0 and ACC.
fn register_all(state: &State) -> BTreeMap<String, String> {
    let v2 = state.source("s04-v2.toml", &s04_v2_text());
    register(state, &[s04(), v2, acc()], 1)
}

/// Activates `set` — space-separated member tokens — at `T0 + seconds`.
fn activate(
    state: &State,
    set: &str,
    expected: u64,
    seconds: i64,
) -> Result<ActivateReport, PackagesError> {
    let members: Vec<Member> = set.split_whitespace().map(member).collect();
    packages::activate(state.path(), &members, expected, &at(seconds), ACTOR)
}

fn rollback(
    state: &State,
    target: u64,
    expected: u64,
    seconds: i64,
) -> Result<RollbackReport, PackagesError> {
    packages::rollback(state.path(), target, expected, &at(seconds), ACTOR)
}

fn active(state: &State) -> Option<DeploymentView> {
    packages::list(state.path()).expect("listable").active
}

fn view(revision: u64, members: &[(&str, &str, &str)]) -> DeploymentView {
    DeploymentView {
        revision,
        members: members
            .iter()
            .map(|(strategy, state, hash)| MemberView {
                strategy: (*strategy).to_owned(),
                state: (*state).to_owned(),
                package_hash: (*hash).to_owned(),
                held: false,
            })
            .collect(),
    }
}

// ------------------------------------------------------------ ① registration

/// The production context reproduces the artifact digests `stock-strategy`
/// pins for the S04 fixture, so `COMPILER_VERSION` / `ENGINE_VERSION` cannot
/// move without that fixture moving too.
#[test]
fn the_production_context_reproduces_the_pinned_artifact_digests() {
    let ctx = packages::context(T0).expect("the builtin registries build");
    let (compiled, artifacts) =
        stock_strategy::compile_and_lower(&read(&s04()), &ctx).expect("the fixture compiles");
    let pinned = read(&repository(
        "../stock-strategy/tests/fixtures/accept/S04_SWING_BREAKOUT_declared_only.manifest.json",
    ));
    assert_eq!(
        artifacts.manifest_json,
        pinned.trim_end_matches(['\r', '\n'])
    );
    let pinned: Value = serde_json::from_str(&pinned).expect("json");
    assert_eq!(pinned["package_id"], compiled.package_hash.as_str());
    assert_eq!(pinned["compiler_version"], stock_strategy::COMPILER_VERSION);
    assert_eq!(
        pinned["engine_compatibility"],
        stock_strategy::ENGINE_VERSION
    );
}

/// Every package version under `strategies/packages` compiles under the production context
/// (lead 6e 2026-10-14, after 085acfbe3 broke six packages unseen): the registry keeps every
/// version — replays, and the lots and candidates opened under it — and step o registers the
/// release set from these files, so an edit that breaks any of them fails here, every refusal
/// named at once. The text is compiled as git stores it (LF).
#[test]
fn every_package_version_in_the_repository_compiles_under_the_production_context() {
    let ctx = packages::context(T0).expect("the builtin registries build");
    let root = repository("../../strategies/packages");
    let dirs = |path: &Path| -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = std::fs::read_dir(path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
            .map(|entry| entry.expect("a directory entry").path())
            .filter(|entry| entry.is_dir())
            .collect();
        found.sort();
        found
    };
    let mut compiled = 0_usize;
    let mut refused = Vec::new();
    for strategy in dirs(&root) {
        for version in dirs(&strategy) {
            let path = version.join("strategy.toml");
            if !path.is_file() {
                continue;
            }
            let source = read(&path).replace("\r\n", "\n");
            match stock_strategy::compile(&source, &ctx) {
                Ok(_) => compiled += 1,
                Err(error) => refused.push(format!("{}: {error:?}", path.display())),
            }
        }
    }
    assert!(
        refused.is_empty(),
        "{} package version(s) refused:\n{}",
        refused.len(),
        refused.join("\n")
    );
    assert!(
        compiled >= 30,
        "only {compiled} package versions under {}",
        root.display()
    );
}

/// The same file later, and a comment-only edit of it, are the package that is
/// already registered: nothing is written, and the row keeps the provenance of
/// the first registration.
///
/// The replay is compiled an hour later on purpose: `manifest.json` records the
/// instant it was compiled at, so a replay compiled "now" is byte-different
/// from the stored one and only the content address says it is the same
/// package.
#[test]
fn a_registration_is_content_addressed_and_a_replay_writes_nothing() {
    let state = State::booted("register");
    let first = packages::register(state.path(), &[s04()], &at(1), ACTOR).expect("registers");
    assert_eq!(first.compiler_version, stock_strategy::COMPILER_VERSION);
    assert_eq!(first.engine_version, stock_strategy::ENGINE_VERSION);
    assert_eq!(first.packages.len(), 1);
    let registered = &first.packages[0];
    assert_eq!(registered.strategy, S04);
    assert_eq!(registered.outcome, Registration::Registered);
    assert_eq!(
        registered.package_hash.len(),
        64,
        "a sha256 content address"
    );
    assert_eq!(state.count("package_record"), 1);
    assert_eq!(state.count("package_research_event"), 1);
    assert_eq!(
        state.lease().1,
        0,
        "the lease is released after the command"
    );

    let replay = packages::register(state.path(), &[s04()], &at(3_600), "someone-else")
        .expect("a replay is not a conflict");
    assert_eq!(replay.packages[0].outcome, Registration::AlreadyRegistered);
    assert_eq!(replay.packages[0].package_hash, registered.package_hash);

    let commented = state.source(
        "s04-commented.toml",
        &format!("# operator note: same strategy\n{}", read(&s04())),
    );
    let edited = packages::register(state.path(), &[commented], &at(7_200), ACTOR)
        .expect("a comment-only edit is the same package");
    assert_eq!(edited.packages[0].outcome, Registration::AlreadyRegistered);
    assert_eq!(edited.packages[0].package_hash, registered.package_hash);

    assert_eq!(state.count("package_record"), 1);
    assert_eq!(state.count("package_research_event"), 1);
    let (created, actor): (i64, String) = state
        .read_only()
        .query_row(
            "SELECT r.created_at_ns, e.actor FROM package_record r
             JOIN package_research_event e ON e.package_id = r.package_id",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("one registration");
    assert_eq!((created, actor.as_str()), (T0 + SECOND, ACTOR));
    assert_eq!(state.lease().1, 0);
}

/// One `strategy_id@version` names one package. A changed package under a
/// registered identity is refused — and so is the whole command: every
/// identity is checked before the first row is written.
#[test]
fn a_different_package_under_a_registered_identity_refuses_the_whole_command() {
    let state = State::booted("duplicate");
    let incumbent = register(&state, &[s04()], 1)[S04].clone();

    let text = read(&s04());
    let edited = text.replace("warmup_bars = 200", "warmup_bars = 201");
    assert_ne!(edited, text, "the fixture must contain the edited field");
    let changed = state.source("s04-changed.toml", &edited);

    let refusal = packages::register(state.path(), &[acc(), changed], &at(2), ACTOR)
        .expect_err("one identity cannot name two packages");
    assert_eq!(refusal.code(), "DUPLICATE_PACKAGE");
    assert!(
        refusal
            .to_string()
            .contains(&format!("registered package {incumbent}")),
        "the refusal names the incumbent: {refusal}"
    );
    assert_eq!(
        state.count("package_record"),
        1,
        "ACC came first and compiled, and still nothing of the command was written"
    );

    // Two sources of one command that disagree about one new identity are
    // refused before the lease is even claimed.
    let token = state.lease().2;
    let v2 = s04_v2_text();
    let a = state.source("s04-v2-a.toml", &v2);
    let b = state.source(
        "s04-v2-b.toml",
        &v2.replace("warmup_bars = 200", "warmup_bars = 201"),
    );
    let refusal = packages::register(state.path(), &[a, b], &at(3), ACTOR)
        .expect_err("two packages for one new identity");
    assert_eq!(refusal.code(), "DUPLICATE_PACKAGE");
    assert!(
        refusal.to_string().contains("in the same command"),
        "{refusal}"
    );
    assert_eq!(state.count("package_record"), 1);
    assert_eq!(state.lease().2, token, "no claim was made");
}

/// A registered row that its content address does not reproduce refuses the
/// command before any source is written — the valid source ahead of it
/// included. A manifest without its creation instant cannot even be replayed;
/// a manifest with it but other bytes does not reproduce.
#[test]
fn a_registered_row_that_does_not_reproduce_refuses_the_whole_batch() {
    let ctx = packages::context(T0).expect("context");
    let (acc_package, acc_artifacts) =
        stock_strategy::compile_and_lower(&read(&acc()), &ctx).expect("ACC compiles");
    let (_, s04_artifacts) =
        stock_strategy::compile_and_lower(&read(&s04()), &ctx).expect("S04 compiles");

    for (tag, spkg, manifest, why) in [
        (
            "no-instant",
            acc_artifacts.spkg_pb.as_slice(),
            "{}",
            "no integer created_at_ns",
        ),
        (
            "other-bytes",
            s04_artifacts.spkg_pb.as_slice(),
            acc_artifacts.manifest_json.as_str(),
            "does not reproduce",
        ),
    ] {
        let state = State::booted(tag);
        state.plant(
            "ACC_HIDDEN_GEM",
            "1.0.0",
            &acc_package.package_hash,
            spkg,
            manifest,
        );
        let refusal = packages::register(state.path(), &[s04(), acc()], &at(1), ACTOR)
            .expect_err("the registered ACC row does not reproduce");
        assert_eq!(refusal.code(), "CORRUPT", "{tag}: {refusal}");
        assert!(refusal.to_string().contains(why), "{tag}: {refusal}");
        assert!(
            !state.registered("S04_SWING_BREAKOUT", "1.0.0"),
            "{tag}: S04 came first and was not written"
        );
        assert_eq!(
            state.count("package_record"),
            1,
            "{tag}: only the planted row"
        );
        assert_eq!(state.lease().1, 0, "{tag}: released");
    }
}

/// A source whose guard reads an unbound name is a deterministic compile
/// refusal. Compilation precedes the lease: the command writes nothing and
/// claims nothing, the valid source before it included.
#[test]
fn a_compile_refusal_takes_no_lease() {
    let state = State::booted("canonical");
    let before = state.lease();
    let refusal = packages::register(state.path(), &[s04(), refused_source()], &at(1), ACTOR)
        .expect_err("the source does not compile");
    assert_eq!(refusal.code(), "COMPILE_REFUSED");
    match &refusal {
        PackagesError::CompileRefused { origin, error } => {
            assert!(
                origin.ends_with("undeclared_input_guard_identifier.toml"),
                "{origin}"
            );
            assert_eq!(error.code(), "UNDECLARED_INPUT");
            assert_eq!(error.stage().code(), "CAPABILITY_CHECK");
        }
        other => panic!("expected CompileRefused, got {other:?}"),
    }
    assert!(
        refusal
            .to_string()
            .contains("CAPABILITY_CHECK/UNDECLARED_INPUT")
    );
    assert_eq!(state.count("package_record"), 0);
    assert_eq!(state.lease(), before, "the lease was never claimed");

    let unreadable = packages::register(
        state.path(),
        &[state.path().join("absent.toml")],
        &at(1),
        ACTOR,
    )
    .expect_err("a source that does not exist");
    assert_eq!(unreadable.code(), "SOURCE_UNREADABLE");
    let not_text = state.path().join("not-utf8.toml");
    std::fs::write(&not_text, [0xff, 0xfe, 0x00]).expect("written");
    let refusal = packages::register(state.path(), &[not_text], &at(1), ACTOR)
        .expect_err("bytes that are not UTF-8");
    match refusal {
        PackagesError::CompileRefused { error, .. } => {
            assert_eq!(error.code(), "SOURCE_NOT_UTF8");
        }
        other => panic!("expected SOURCE_NOT_UTF8, got {other:?}"),
    }
    assert_eq!(state.lease(), before);
}

// ------------------------------------------------------------- ② activation

/// What `activate` writes — each token in its own state — is what `list`
/// prints and what the runtime reads back at boot under the same context: the
/// same revision, the same packages in the same states, each verified from its
/// stored bytes.
#[test]
fn an_activation_is_what_list_prints_and_what_the_runtime_loads() {
    let state = State::booted("activate");
    let hashes = register(&state, &[s04(), acc()], 1);
    assert_eq!(
        active(&state),
        None,
        "nothing activated is null, not an empty revision"
    );

    let activated = activate(&state, &format!("{S04}=NO_NEW {ACC}"), 0, 2).expect("activates");
    let expected = view(
        1,
        &[
            (ACC, "ACTIVE", hashes[ACC].as_str()),
            (S04, "NO_NEW", hashes[S04].as_str()),
        ],
    );
    assert_eq!(activated.previous_revision, None);
    assert_eq!(activated.revision, 1);
    assert_eq!(activated.active, Some(expected.clone()));
    assert_eq!(activated.readback_error, None);
    assert_eq!(active(&state), Some(expected.clone()));
    assert_eq!(
        state.decision(1),
        (
            T0 + 2 * SECOND,
            ACTOR.to_owned(),
            ACTIVATE_REASON.to_owned()
        )
    );
    assert_eq!(state.lease().1, 0, "released before the runtime starts");

    let runtime = state.runtime(T0 + 3 * SECOND);
    let ctx = packages::context(T0 + 3 * SECOND).expect("the builtin registries build");
    let loaded = store::load_active(&runtime, &ctx)
        .expect("the runtime can verify what was activated")
        .expect("something is active");
    assert_eq!(loaded.revision, expected.revision);
    assert_eq!(loaded.members.len(), expected.members.len());
    for (shown, state_code) in expected
        .members
        .iter()
        .zip([RuntimeState::Active, RuntimeState::NoNew])
    {
        let wanted = PackageRef::parse(&shown.strategy).expect("a package token");
        let loaded = &loaded.members[&wanted.strategy_id];
        assert_eq!(loaded.package_id, shown.package_hash);
        assert_eq!(loaded.runtime_state, state_code);
        assert_eq!(loaded.verified.compiled.package_hash, shown.package_hash);
        assert_eq!(loaded.verified.compiled.manifest.version, wanted.version);
    }
}

/// Only the active revision is accepted as the expectation. One below and one
/// above are refused — before any gate, so a stale plan is reported as stale —
/// the pointer does not move and no revision number is spent; the active one
/// is accepted.
#[test]
fn only_the_active_revision_is_accepted_as_the_expectation() {
    let state = State::booted("stale");
    let hashes = register(&state, &[s04(), acc()], 1);
    activate(&state, &format!("{S04} {ACC}"), 0, 2).expect("revision 1");
    let first = view(
        1,
        &[
            (ACC, "ACTIVE", hashes[ACC].as_str()),
            (S04, "ACTIVE", hashes[S04].as_str()),
        ],
    );
    // A dropped owner would be OPEN_OWNERS; planned against the wrong revision
    // it is STALE_REVISION first.
    state.open_lot("KR-1:lot-acc", "ACC_HIDDEN_GEM", &hashes[ACC], 5);

    for expected in [0, 2] {
        let refusal = activate(&state, &format!("{S04}=NO_NEW"), expected, 3)
            .expect_err("a stale expectation");
        match refusal {
            PackagesError::StaleRevision {
                expected: planned,
                actual,
            } => assert_eq!((planned, actual), (expected, 1)),
            other => panic!("expected StaleRevision, got {other:?}"),
        }
        assert_eq!(active(&state), Some(first.clone()));
        assert_eq!(state.count("deployment_set"), 1);
        assert_eq!(state.lease().1, 0, "a refusal releases the lease too");
    }

    let second = activate(&state, &format!("{S04}=NO_NEW {ACC}"), 1, 4).expect("revision 2");
    assert_eq!(second.previous_revision, Some(1));
    assert_eq!(second.revision, 2);
    assert_eq!(
        second.active,
        Some(view(
            2,
            &[
                (ACC, "ACTIVE", hashes[ACC].as_str()),
                (S04, "NO_NEW", hashes[S04].as_str()),
            ]
        ))
    );
}

/// A package that was never registered cannot be activated, alone or beside a
/// registered one — a second version of a strategy too (FIX-1025 C6(c): two
/// versions are a held pair, read past the parse); a set must name at least one
/// package, and each package once.
#[test]
fn an_unregistered_package_or_a_malformed_set_cannot_be_activated() {
    let state = State::booted("unregistered");
    register(&state, &[s04()], 1);
    for set in [
        "S04_SWING_BREAKOUT@9.9.9".to_owned(),
        format!("{S04} {ACC}"),
        format!("{S04} S04_SWING_BREAKOUT@2.0.0"),
    ] {
        let refusal = activate(&state, &set, 0, 2).expect_err("not registered");
        assert_eq!(refusal.code(), "NOT_REGISTERED", "{refusal}");
        assert_eq!(active(&state), None);
    }
    for set in [String::new(), format!("{S04} {S04}=NO_NEW")] {
        let refusal = activate(&state, &set, 0, 2).expect_err("a malformed set");
        assert_eq!(refusal.code(), "USAGE", "{set:?}: {refusal}");
    }
    assert_eq!(state.count("deployment_set"), 0);
}

/// Activation proves the stored bytes with `load_spkg` and then checks *which*
/// package they prove. A row registered as S04@2.0.0 that holds ACC's honest
/// artifact would otherwise deploy ACC — which is registered and would pass
/// every later check — in place of what the operator named. Bytes that no
/// longer verify are `NOT_READY`. Either way the pointer does not move.
#[test]
fn activation_verifies_the_stored_bytes_and_which_package_they_prove() {
    let state = State::booted("planted");
    let hashes = register(&state, &[s04(), acc()], 1);
    let (spkg, manifest): (Vec<u8>, String) = state
        .read_only()
        .query_row(
            "SELECT spkg_pb, manifest_json FROM package_record WHERE package_id = ?1",
            [&hashes[ACC]],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("ACC is registered");

    state.plant(
        "S04_SWING_BREAKOUT",
        "2.0.0",
        &"a".repeat(64),
        &spkg,
        &manifest,
    );
    let refusal =
        activate(&state, S04_V2, 0, 2).expect_err("the row does not hold the package it names");
    assert_eq!(refusal.code(), "CORRUPT", "{refusal}");
    assert!(
        refusal.to_string().contains("proves ACC_HIDDEN_GEM@1.0.0"),
        "{refusal}"
    );

    let mut tampered = spkg.clone();
    let last = tampered.len() - 1;
    tampered[last] ^= 0x01;
    state.plant(
        "S04_SWING_BREAKOUT",
        "3.0.0",
        &"b".repeat(64),
        &tampered,
        &manifest,
    );
    let refusal = activate(&state, "S04_SWING_BREAKOUT@3.0.0", 0, 3)
        .expect_err("the stored bytes no longer verify");
    assert_eq!(refusal.code(), "NOT_READY", "{refusal}");
    assert!(
        refusal.to_string().contains("no longer verifies"),
        "{refusal}"
    );

    assert_eq!(active(&state), None);
    assert_eq!(state.count("deployment_set"), 0);
}

/// `list` does not print a ledger that contradicts itself: a pointer naming a
/// revision that was never activated, or a member deploying another strategy's
/// package, is `CORRUPT`, as `store::load_active` reports it.
#[test]
fn list_refuses_a_ledger_that_contradicts_itself() {
    let state = State::booted("corrupt");
    let hashes = register(&state, &[s04(), acc()], 1);
    state
        .hostile()
        .execute(
            "INSERT INTO active_pointer (id, revision) VALUES (1, 7)",
            [],
        )
        .expect("a dangling pointer");
    let refusal = packages::list(state.path()).expect_err("the pointer names nothing");
    assert_eq!(refusal.code(), "CORRUPT");
    assert!(refusal.to_string().contains("revision 7"), "{refusal}");

    state.plant_revision(1, &[("S04_SWING_BREAKOUT", &hashes[ACC], "ACTIVE")]);
    let refusal = packages::list(state.path()).expect_err("S04 deploys ACC's package");
    assert_eq!(refusal.code(), "CORRUPT");
    assert!(refusal.to_string().contains("deploys package"), "{refusal}");
}

// ------------------------------------------------------ ③ membership gates

/// A strategy the new set drops while it still owns an open lot is refused
/// with the pointer where it was; once the lot is closed — its row left at
/// zero shares — the same set is accepted. Another strategy's lot is not
/// counted.
#[test]
fn dropping_a_strategy_that_still_owns_a_lot_is_refused_until_the_lot_closes() {
    let state = State::booted("drop");
    let hashes = register(&state, &[s04(), acc()], 1);
    activate(&state, &format!("{S04} {ACC}"), 0, 2).expect("revision 1");
    state.open_lot("KR-1:lot-acc", "ACC_HIDDEN_GEM", &hashes[ACC], 5);
    state.open_lot("KR-1:lot-s04", "S04_SWING_BREAKOUT", &hashes[S04], 7);

    let refusal = activate(&state, S04, 1, 3).expect_err("ACC still owns a lot");
    match &refusal {
        PackagesError::OpenOwners {
            strategy_id,
            change,
            open_lots,
            open_candidates,
        } => {
            assert_eq!(strategy_id, "ACC_HIDDEN_GEM");
            assert!(change.contains("dropped"), "{change}");
            assert_eq!((*open_lots, *open_candidates), (1, 0));
        }
        other => panic!("expected OpenOwners, got {other:?}"),
    }
    assert_eq!(refusal.code(), "OPEN_OWNERS");
    assert_eq!(active(&state).expect("active").revision, 1);
    assert_eq!(state.count("deployment_set"), 1);

    state.close_lot("KR-1:lot-acc");
    let dropped = activate(&state, S04, 1, 4).expect("ACC owns nothing now");
    assert_eq!(
        dropped.active,
        Some(view(2, &[(S04, "ACTIVE", hashes[S04].as_str())]))
    );
}

/// A strategy the new set re-versions while it still has an open candidate is
/// refused; a state change at the same version is not a re-version; once the
/// candidate is closed the new version is accepted. Another strategy's open
/// candidate is not counted.
#[test]
fn re_versioning_a_strategy_with_an_open_candidate_is_refused_until_it_closes() {
    let state = State::booted("re-version");
    let hashes = register_all(&state);
    activate(&state, &format!("{S04} {ACC}"), 0, 2).expect("revision 1");
    let candidate = state.open_candidate("S04_SWING_BREAKOUT", "1.0.0");
    state.open_candidate("ACC_HIDDEN_GEM", "1.0.0");

    let refusal =
        activate(&state, &format!("{S04_V2} {ACC}"), 1, 3).expect_err("S04 has an open candidate");
    match &refusal {
        PackagesError::OpenOwners {
            strategy_id,
            change,
            open_lots,
            open_candidates,
        } => {
            assert_eq!(strategy_id, "S04_SWING_BREAKOUT");
            assert!(
                change.contains("re-versioned") && change.contains("from 1.0.0 to 2.0.0"),
                "{change}"
            );
            assert_eq!((*open_lots, *open_candidates), (0, 1));
        }
        other => panic!("expected OpenOwners, got {other:?}"),
    }
    assert_eq!(active(&state).expect("active").revision, 1);

    let same_version = activate(&state, &format!("{S04}=NO_NEW {ACC}"), 1, 4)
        .expect("a state change keeps the package");
    assert_eq!(same_version.revision, 2);

    state.close_candidate(&candidate);
    let re_versioned = activate(&state, &format!("{S04_V2} {ACC}"), 2, 5)
        .expect("S04 has nothing open; ACC keeps its package");
    assert_eq!(
        re_versioned.active,
        Some(view(
            3,
            &[
                (ACC, "ACTIVE", hashes[ACC].as_str()),
                (S04_V2, "ACTIVE", hashes[S04_V2].as_str()),
            ]
        ))
    );
}

/// `packages handover` reads — claiming nothing — where a strategy stands on
/// the handover the canon defines (module doc, "Handing a strategy to a new
/// version"): while the old version owns an open candidate the re-version alone
/// is `OPEN_OWNERS` and the step is the old version held `NO_NEW` beside the new
/// one (FIX-1025 C6(c)), which goes through; the held version is then reported
/// with what it still owns, and once it owns nothing the set leaves it out. The
/// path the canon leaves to 대표님 is named, never taken.
#[test]
fn the_handover_report_reads_where_the_drain_stands() {
    let state = State::booted("handover");
    register_all(&state);
    activate(&state, &format!("{S04} {ACC}"), 0, 2).expect("revision 1");
    let candidate = state.open_candidate("S04_SWING_BREAKOUT", "1.0.0");
    let target = PackageRef::parse(S04_V2).expect("a token");

    let report = packages::handover(state.path(), &target).expect("read");
    assert_eq!(report.target, S04_V2);
    assert!(report.target_registered);
    assert_eq!(report.active_revision, Some(1));
    assert_eq!(
        report
            .current
            .as_ref()
            .map(|member| member.strategy.as_str()),
        Some(S04)
    );
    assert_eq!(report.open_lots, 0);
    assert_eq!(report.open_candidates.len(), 1);
    assert_eq!(report.open_candidates[0].version, "1.0.0");
    assert_eq!(report.open_candidates[0].state, "DISCOVERED");
    assert_eq!(report.open_candidates[0].count, 1);
    assert_eq!(report.open_candidates[0].oldest_created_at_ns, T0);
    assert_eq!(report.blocked_by.len(), 1, "{:?}", report.blocked_by);
    assert!(
        report.blocked_by[0].starts_with("OPEN_OWNERS"),
        "{:?}",
        report.blocked_by
    );
    assert_eq!(report.steps.len(), 1, "{:?}", report.steps);
    assert!(
        report.steps[0].contains(&format!(
            "activate <state-dir> {S04}=NO_NEW {S04_V2} {ACC}=ACTIVE --expected-revision 1"
        )),
        "{}",
        report.steps[0]
    );
    assert!(report.held.is_empty());
    // No lot is open: the candidates can be superseded instead.
    assert_eq!(report.alternatives.len(), 1, "{:?}", report.alternatives);
    assert!(
        report.alternatives[0].contains(&format!("supersede <state-dir> {S04} --by 2.0.0")),
        "{}",
        report.alternatives[0]
    );
    assert_eq!(report.owner_decisions.len(), 1);
    assert!(
        report
            .owner_decisions
            .iter()
            .all(|decision| decision.starts_with("NOT_READY")),
        "{:?}",
        report.owner_decisions
    );
    // Read only: the pointer did not move.
    assert_eq!(active(&state).expect("active").revision, 1);

    // The step the report named goes through: the old version held beside the new one.
    activate(&state, &format!("{S04}=NO_NEW {S04_V2} {ACC}=ACTIVE"), 1, 3)
        .expect("the step the report named");
    let report = packages::handover(state.path(), &target).expect("read");
    assert!(
        report.blocked_by[0].starts_with("ALREADY_DEPLOYED"),
        "{:?}",
        report.blocked_by
    );
    assert_eq!(report.held.len(), 1, "{:?}", report.held);
    assert_eq!(
        (
            report.held[0].strategy.as_str(),
            report.held[0].open_lots,
            report.held[0].open_candidates
        ),
        (S04, 0, 1)
    );

    // Nothing open: the held version owns nothing, and the set leaves it out.
    state.close_candidate(&candidate);
    let report = packages::handover(state.path(), &target).expect("read");
    assert!(report.open_candidates.is_empty());
    assert_eq!(
        (report.held[0].open_lots, report.held[0].open_candidates),
        (0, 0)
    );
    activate(&state, &format!("{S04_V2} {ACC}"), 2, 4).expect("the drained version leaves");

    // An unregistered target says so.
    let unknown = PackageRef::parse("S04_SWING_BREAKOUT@9.9.9").expect("a token");
    let report = packages::handover(state.path(), &unknown).expect("read");
    assert!(!report.target_registered);
    assert!(
        report.blocked_by[0].starts_with("TARGET_NOT_REGISTERED"),
        "{:?}",
        report.blocked_by
    );
}

/// FIX-1025 C6(c) acceptance (owner 2026-10-25): S04 1.0.0 owns an open lot and its candidate
/// when 2.0.0 is to take over. The re-version alone is `OPEN_OWNERS`; the old version held
/// `NO_NEW` beside the new `ACTIVE` one is admitted, listed as held, and read back by the
/// runtime with both packages verified — the member (new entries) at 2.0.0, the held version
/// (the lot's rules) at 1.0.0. Two `ACTIVE` versions are refused; dropping the held version is
/// refused while it owns the lot and admitted once it owns nothing.
#[test]
fn a_held_version_manages_its_lot_while_the_new_version_takes_new_entries() {
    let state = State::booted("held");
    let hashes = register_all(&state);
    activate(&state, &format!("{S04} {ACC}"), 0, 2).expect("revision 1");
    state.open_lot("KR-1:lot-s04", "S04_SWING_BREAKOUT", &hashes[S04], 7);
    let candidate = state.open_candidate("S04_SWING_BREAKOUT", "1.0.0");

    let refusal = activate(&state, &format!("{S04_V2} {ACC}"), 1, 3)
        .expect_err("the lot would lose its package");
    match &refusal {
        PackagesError::OpenOwners {
            strategy_id,
            change,
            open_lots,
            open_candidates,
        } => {
            assert_eq!(strategy_id, "S04_SWING_BREAKOUT");
            assert!(change.contains("from 1.0.0 to 2.0.0"), "{change}");
            assert_eq!((*open_lots, *open_candidates), (1, 1));
        }
        other => panic!("expected OpenOwners, got {other:?}"),
    }
    let report =
        packages::handover(state.path(), &PackageRef::parse(S04_V2).expect("token")).expect("read");
    assert_eq!(report.open_lots, 1);
    assert!(
        report.alternatives.is_empty(),
        "a lot is open: no supersession"
    );
    assert!(
        report.steps[0].contains(&format!("{S04}=NO_NEW {S04_V2} {ACC}=ACTIVE")),
        "{}",
        report.steps[0]
    );

    let refusal =
        activate(&state, &format!("{S04} {S04_V2} {ACC}"), 1, 3).expect_err("two ACTIVE versions");
    assert_eq!(refusal.code(), "NOT_READY", "{refusal}");
    let refusal = activate(&state, &format!("{S04_V2} {S04_V2}=NO_NEW {ACC}"), 1, 3)
        .expect_err("one package named twice");
    assert_eq!(refusal.code(), "USAGE", "{refusal}");
    assert_eq!(active(&state).expect("active").revision, 1);

    let pair = activate(&state, &format!("{S04}=NO_NEW {S04_V2} {ACC}"), 1, 4)
        .expect("the old version held beside the new one");
    let mut expected = view(
        2,
        &[
            (ACC, "ACTIVE", hashes[ACC].as_str()),
            (S04_V2, "ACTIVE", hashes[S04_V2].as_str()),
            (S04, "NO_NEW", hashes[S04].as_str()),
        ],
    );
    expected.members[2].held = true;
    assert_eq!(pair.active, Some(expected.clone()));
    assert_eq!(active(&state), Some(expected.clone()));
    assert_eq!(state.count("deployment_held"), 1);
    let line = serde_json::to_value(&expected).expect("serializes");
    assert_eq!(line["members"][2]["held"], true);
    assert!(
        line["members"][0].get("held").is_none(),
        "a member prints as before"
    );

    let mut runtime = state.runtime(T0 + 5 * SECOND);
    let ctx = packages::context(T0 + 5 * SECOND).expect("the builtin registries build");
    let loaded = store::load_active(&runtime, &ctx)
        .expect("the runtime verifies both versions")
        .expect("something is active");
    let member = &loaded.members["S04_SWING_BREAKOUT"];
    assert_eq!(member.package_id, hashes[S04_V2]);
    assert_eq!(member.runtime_state, RuntimeState::Active);
    assert_eq!(member.verified.compiled.manifest.version, "2.0.0");
    let held = &loaded.held[&hashes[S04]];
    assert_eq!(held.runtime_state, RuntimeState::NoNew);
    assert_eq!(held.verified.compiled.manifest.version, "1.0.0");
    let mut managing: Vec<&str> = loaded
        .loaded()
        .map(|member| member.package_id.as_str())
        .collect();
    managing.sort_unstable();
    let mut wanted = vec![
        hashes[ACC].as_str(),
        hashes[S04].as_str(),
        hashes[S04_V2].as_str(),
    ];
    wanted.sort_unstable();
    assert_eq!(managing, wanted, "management loads the lot's own version");
    runtime.release_lease().expect("released");

    let refusal = activate(&state, &format!("{S04_V2} {ACC}"), 2, 6)
        .expect_err("the held version still owns the lot");
    match &refusal {
        PackagesError::OpenOwners {
            change, open_lots, ..
        } => {
            assert!(change.contains("held"), "{change}");
            assert_eq!(*open_lots, 1);
        }
        other => panic!("expected OpenOwners, got {other:?}"),
    }
    state.close_lot("KR-1:lot-s04");
    state.close_candidate(&candidate);
    let drained =
        activate(&state, &format!("{S04_V2} {ACC}"), 2, 7).expect("the held version owns nothing");
    assert_eq!(
        drained.active,
        Some(view(
            3,
            &[
                (ACC, "ACTIVE", hashes[ACC].as_str()),
                (S04_V2, "ACTIVE", hashes[S04_V2].as_str()),
            ]
        ))
    );
}

/// OVERHAUL-1103 O-18, the install's step o on tonight's registry (revision 10, read-only
/// 2026-11-03): S09 1.9.0 is the member and owns lots (096770 · 161890 · CHYM), S09 1.5.0 is held
/// `NO_NEW` beside it and owns one (047050). The repository's real package files: the round's set
/// (`package-set.ps1` `Get-PackageSetTokens` — the target `ACTIVE`, the re-versioned member held
/// for its lots, the already-held version kept for its own) activates, and the runtime loads all
/// three — 1.10.0 reads the D3 filter in KR, the held versions keep their own rules. A set that
/// drops 1.9.0 while it owns a lot is refused with nothing written; once its lots close it leaves.
/// The tokens are in the script's order: `packages list` prints the members before the held
/// versions, so the re-versioned member comes as `1.9.0=NO_NEW 1.10.0=ACTIVE` and the held one
/// after them (the draft holds a second version only beside an `ACTIVE` one — a held version named
/// before its strategy's `ACTIVE` member is refused).
#[test]
fn the_o18_round_holds_s09_1_9_0_beside_1_10_0_while_its_lots_are_open() {
    const OLD: &str = "S09_VALUE_PULLBACK_BUY@1.5.0";
    const CUR: &str = "S09_VALUE_PULLBACK_BUY@1.9.0";
    const NEW: &str = "S09_VALUE_PULLBACK_BUY@1.10.0";
    let file = |version: &str| {
        repository(&format!(
            "../../strategies/packages/S09_VALUE_PULLBACK_BUY/{version}/strategy.toml"
        ))
    };
    let state = State::booted("o18-s09");
    let hashes = register(&state, &[file("1.5.0"), file("1.9.0"), file("1.10.0")], 1);
    activate(&state, OLD, 0, 2).expect("revision 1: 1.5.0");
    state.open_lot(
        "KR-1:lot-047050",
        "S09_VALUE_PULLBACK_BUY",
        &hashes[OLD],
        138,
    );
    activate(&state, &format!("{OLD}=NO_NEW {CUR}"), 1, 3).expect("revision 2: 1.9.0, 1.5.0 held");
    state.open_lot(
        "KR-1:lot-096770",
        "S09_VALUE_PULLBACK_BUY",
        &hashes[CUR],
        30,
    );
    state.open_lot(
        "KR-1:lot-161890",
        "S09_VALUE_PULLBACK_BUY",
        &hashes[CUR],
        42,
    );

    // Re-versioning 1.9.0 away while it owns lots: refused, nothing written.
    let refusal = activate(&state, &format!("{OLD}=NO_NEW {NEW}"), 2, 4)
        .expect_err("1.9.0's lots would lose their package");
    match &refusal {
        PackagesError::OpenOwners { open_lots, .. } => assert_eq!(*open_lots, 2, "{refusal}"),
        other => panic!("expected OpenOwners, got {other:?}"),
    }
    assert_eq!(active(&state).expect("active").revision, 2);

    // The script's listing order: the member, then the held version.
    let listed: Vec<String> = active(&state)
        .expect("active")
        .members
        .iter()
        .map(|member| member.strategy.clone())
        .collect();
    assert_eq!(listed, [CUR, OLD], "members first, held after");
    // The round's set: 1.10.0 takes the new entries, 1.9.0 and 1.5.0 held for their lots.
    let round = activate(&state, &format!("{CUR}=NO_NEW {NEW} {OLD}=NO_NEW"), 2, 5)
        .expect("the new version beside both held ones");
    let view = round.active.expect("an active revision");
    assert_eq!(view.revision, 3);
    let state_of = |token: &str| {
        view.members
            .iter()
            .find(|member| member.strategy == token)
            .map(|member| (member.state.as_str(), member.held))
    };
    assert_eq!(state_of(NEW), Some(("ACTIVE", false)));
    assert_eq!(state_of(CUR), Some(("NO_NEW", true)));
    assert_eq!(state_of(OLD), Some(("NO_NEW", true)));

    let mut runtime = state.runtime(T0 + 6 * SECOND);
    let ctx = packages::context(T0 + 6 * SECOND).expect("the builtin registries build");
    let loaded = store::load_active(&runtime, &ctx)
        .expect("the runtime verifies the three versions")
        .expect("something is active");
    let member = &loaded.members["S09_VALUE_PULLBACK_BUY"];
    assert_eq!(member.package_id, hashes[NEW]);
    assert_eq!(member.runtime_state, RuntimeState::Active);
    let entry = &member.verified.compiled.frozen.ir.entry;
    assert!(entry.d3_filter_in("KR") && !entry.d3_filter_in("US"));
    for held in [CUR, OLD] {
        let kept = &loaded.held[&hashes[held]];
        assert_eq!(kept.runtime_state, RuntimeState::NoNew, "{held}");
        assert!(
            !kept.verified.compiled.frozen.ir.entry.d3_filter_in("KR"),
            "{held} keeps its own rules"
        );
    }
    runtime.release_lease().expect("released");

    // 1.9.0's lots closed: the next set leaves it out, 1.5.0 still held for its own.
    state.close_lot("KR-1:lot-096770");
    state.close_lot("KR-1:lot-161890");
    let drained =
        activate(&state, &format!("{NEW} {OLD}=NO_NEW"), 3, 7).expect("1.9.0 owns nothing now");
    let view = drained.active.expect("an active revision");
    assert!(view.members.iter().all(|member| member.strategy != CUR));
}

/// OVERHAUL-1103 O-27 (정민님 2026-11-02 "무효화는 셋업 조건 미달로, 가격은 손절선만"): S12 1.6.0 owns a
/// US lot; the round's set (`package-set.ps1`'s order: `1.6.0=NO_NEW 1.7.0=ACTIVE`) activates and
/// the runtime loads both — 1.7.0, the new entries' version, does not judge a US lot on the X
/// close break; 1.6.0, held `NO_NEW` for its lot, still does (its lot keeps its own rule, never
/// changed in silence). The repository's real package files.
#[test]
fn the_o27_round_holds_s12_1_6_0_and_its_us_lot_keeps_the_close_break() {
    const CUR: &str = "S12_STRUCTURE_PULLBACK@1.6.0";
    const NEW: &str = "S12_STRUCTURE_PULLBACK@1.7.0";
    let file = |version: &str| {
        repository(&format!(
            "../../strategies/packages/S12_STRUCTURE_PULLBACK/{version}/strategy.toml"
        ))
    };
    let state = State::booted("o27-s12");
    let hashes = register(&state, &[file("1.6.0"), file("1.7.0")], 1);
    activate(&state, CUR, 0, 2).expect("revision 1: 1.6.0");
    state.open_lot("US-1:lot-o27", "S12_STRUCTURE_PULLBACK", &hashes[CUR], 10);
    let round = activate(&state, &format!("{CUR}=NO_NEW {NEW}"), 1, 3)
        .expect("the new version beside the held one");
    let view = round.active.expect("an active revision");
    let state_of = |token: &str| {
        view.members
            .iter()
            .find(|member| member.strategy == token)
            .map(|member| (member.state.as_str(), member.held))
    };
    assert_eq!(state_of(NEW), Some(("ACTIVE", false)));
    assert_eq!(state_of(CUR), Some(("NO_NEW", true)));

    let mut runtime = state.runtime(T0 + 4 * SECOND);
    let ctx = packages::context(T0 + 4 * SECOND).expect("the builtin registries build");
    let loaded = store::load_active(&runtime, &ctx)
        .expect("the runtime verifies both versions")
        .expect("something is active");
    let member = &loaded.members["S12_STRUCTURE_PULLBACK"];
    assert_eq!(member.package_id, hashes[NEW]);
    let scenario = &member.verified.compiled.frozen.ir.scenario;
    assert!(scenario.judges_close_break_in("KR") && !scenario.judges_close_break_in("US"));
    let kept = &loaded.held[&hashes[CUR]];
    assert_eq!(kept.runtime_state, RuntimeState::NoNew);
    let scenario = &kept.verified.compiled.frozen.ir.scenario;
    assert!(
        scenario.judges_close_break_in("KR") && scenario.judges_close_break_in("US"),
        "1.6.0 keeps its own rule for its lot"
    );
    runtime.release_lease().expect("released");
}

/// `RETIRED` is terminal: a package any revision ever deployed `RETIRED` is not
/// deployed `ACTIVE` or `NO_NEW` again — not directly, not after the set
/// dropped it, and not by a rollback to a revision from before. Keeping it
/// `RETIRED`, dropping it, and deploying a new version of the strategy are all
/// accepted.
#[test]
fn a_retired_package_is_never_deployed_again() {
    let state = State::booted("terminal");
    let hashes = register_all(&state);
    activate(&state, &format!("{S04} {ACC}"), 0, 2).expect("revision 1");
    activate(&state, &format!("{S04}=RETIRED {ACC}"), 1, 3).expect("revision 2 retires S04");

    for token in [S04.to_owned(), format!("{S04}=NO_NEW")] {
        let refusal =
            activate(&state, &format!("{token} {ACC}"), 2, 4).expect_err("RETIRED is terminal");
        match &refusal {
            PackagesError::RetiredTerminal {
                package,
                retired_in,
                ..
            } => assert_eq!((package.as_str(), *retired_in), (S04, 2)),
            other => panic!("expected RetiredTerminal, got {other:?}"),
        }
        assert_eq!(refusal.code(), "RETIRED_TERMINAL");
    }

    activate(&state, &format!("{S04}=RETIRED {ACC}"), 2, 5).expect("revision 3 keeps it");
    activate(&state, ACC, 3, 6).expect("revision 4 drops it; it owns nothing");
    let refusal =
        activate(&state, &format!("{S04} {ACC}"), 4, 7).expect_err("dropping did not revive it");
    assert_eq!(refusal.code(), "RETIRED_TERMINAL");
    let refusal = rollback(&state, 1, 4, 8).expect_err("revision 1 deploys it ACTIVE");
    assert_eq!(refusal.code(), "RETIRED_TERMINAL");
    assert_eq!(active(&state).expect("active").revision, 4);

    let next =
        activate(&state, &format!("{S04_V2} {ACC}"), 4, 9).expect("a new version is a new package");
    assert_eq!(
        next.active,
        Some(view(
            5,
            &[
                (ACC, "ACTIVE", hashes[ACC].as_str()),
                (S04_V2, "ACTIVE", hashes[S04_V2].as_str()),
            ]
        ))
    );
}

/// `RETIRED` is terminal only at zero owners (IMP-30 §6). A lot the strategy
/// still manages refuses it; the same lot closed does not.
#[test]
fn a_strategy_that_still_owns_an_open_lot_cannot_retire_until_the_lot_is_closed() {
    let state = State::booted("retire");
    let hashes = register(&state, &[s04(), acc()], 1);
    activate(&state, &format!("{S04} {ACC}"), 0, 2).expect("revision 1");
    state.open_lot("KR-1:lot-s04", "S04_SWING_BREAKOUT", &hashes[S04], 10);
    state.open_lot("KR-1:lot-acc", "ACC_HIDDEN_GEM", &hashes[ACC], 5);

    let retire_s04 = format!("{S04}=RETIRED");
    let refusal = activate(&state, &format!("{retire_s04} {ACC}"), 1, 3)
        .expect_err("an owned lot blocks retirement");
    match refusal {
        PackagesError::RetireWithOpenPositions { strategy_id, count } => {
            assert_eq!((strategy_id.as_str(), count), ("S04_SWING_BREAKOUT", 1));
        }
        other => panic!("expected RetireWithOpenPositions, got {other:?}"),
    }
    assert_eq!(active(&state).expect("active").revision, 1);

    state.close_lot("KR-1:lot-s04");
    let retired = activate(&state, &format!("{retire_s04} {ACC}"), 1, 4)
        .expect("no open lot is left; ACC's is ACC's");
    assert_eq!(
        retired.active,
        Some(view(
            2,
            &[
                (ACC, "ACTIVE", hashes[ACC].as_str()),
                (S04, "RETIRED", hashes[S04].as_str()),
            ]
        ))
    );

    let refusal = activate(&state, &format!("{retire_s04} {ACC}=RETIRED"), 2, 5)
        .expect_err("ACC still owns its lot");
    assert_eq!(refusal.code(), "RETIRE_WITH_OPEN_POSITIONS");

    // The count answers only for the strategies it was asked about: an
    // uncounted strategy is an error, never zero.
    let runtime = state.runtime(T0 + 6 * SECOND);
    let counts =
        OpenLots::count(&runtime, ["S04_SWING_BREAKOUT", "ACC_HIDDEN_GEM"]).expect("countable");
    assert_eq!(
        counts
            .open_positions("S04_SWING_BREAKOUT")
            .expect("counted"),
        0
    );
    assert_eq!(counts.open_positions("ACC_HIDDEN_GEM").expect("counted"), 1);
    assert!(counts.open_positions("S99_UNCOUNTED").is_err());
}

/// §9-3 (lead 6e X4, 2026-10-14): `HUMAN_MANUAL` — the package every lot a person opens is
/// pinned to — is neither dropped, re-versioned nor retired while one of its lots is managed, a
/// working entry before its first fill included: a person's order has no candidate to hold the
/// package, so the lot's management state (`position_state`, not `CLOSED`) owns it as its shares
/// would. Once the lot is closed the same set is taken.
#[test]
fn human_manual_stays_in_the_set_while_a_persons_lot_is_managed_even_before_its_fill() {
    let state = State::booted("human-manual");
    let hashes = register(&state, &[s04(), human_manual()], 1);
    assert!(hashes.contains_key(HUMAN), "{hashes:?}");
    activate(&state, &format!("{S04} {HUMAN}"), 0, 2).expect("revision 1");
    let lot = "KR-1:lot:005930:HUMAN_MANUAL@1.0.0:CMD-1:DAYS:1#KR-1";
    state.managed_lot(lot, "HUMAN_MANUAL", "OPEN");

    let dropped = activate(&state, S04, 1, 3).expect_err("a person's working entry owns it");
    match &dropped {
        PackagesError::OpenOwners {
            strategy_id,
            change,
            open_lots,
            open_candidates,
        } => {
            assert_eq!(strategy_id, "HUMAN_MANUAL");
            assert!(change.contains("dropped"), "{change}");
            assert_eq!((*open_lots, *open_candidates), (1, 0));
        }
        other => panic!("expected OpenOwners, got {other:?}"),
    }
    let retired = activate(&state, &format!("{S04} {HUMAN}=RETIRED"), 1, 4)
        .expect_err("nor retired while the lot is managed");
    assert_eq!(retired.code(), "RETIRE_WITH_OPEN_POSITIONS");
    assert_eq!(active(&state).expect("active").revision, 1);

    // Filled, then sold out: its shares row at zero and its management CLOSED.
    state.open_lot(lot, "HUMAN_MANUAL", &hashes[HUMAN], 10);
    assert!(
        activate(&state, S04, 1, 5).is_err(),
        "the lot and its shares count once, and still hold it"
    );
    state.close_lot(lot);
    state.settle_managed_lot(lot, "CLOSED");
    let without = activate(&state, S04, 1, 6).expect("nothing of it is managed now");
    assert_eq!(
        without.active,
        Some(view(2, &[(S04, "ACTIVE", hashes[S04].as_str())]))
    );
}

/// X2 (lead 6e 2026-10-14): a reader without the runner's loaded set — the desk's preview — reads
/// the market buy's cap from the registry's active `HUMAN_MANUAL`, read-only, the package compiled
/// once and held until the active one changes; with no active `HUMAN_MANUAL` it is
/// `HUMAN_PACKAGE_NOT_ACTIVE`.
#[test]
fn the_desk_reads_the_market_buy_cap_of_the_active_human_manual() {
    use stock_host::composition::human::{
        ActiveChaseCap, HUMAN_ORDER_UNPLACEABLE, HUMAN_PACKAGE_NOT_ACTIVE,
    };
    let state = State::booted("human-cap");
    register(&state, &[s04(), human_manual()], 1);
    let mut cap = ActiveChaseCap::default();
    let refused = cap
        .read(&state.read_only(), T0)
        .expect_err("nothing active yet");
    assert_eq!(
        (refused.code, refused.cause.as_str()),
        (HUMAN_ORDER_UNPLACEABLE, HUMAN_PACKAGE_NOT_ACTIVE)
    );
    activate(&state, &format!("{S04} {HUMAN}"), 0, 2).expect("revision 1");
    assert_eq!(cap.read(&state.read_only(), T0), Ok(30_000));
    assert_eq!(cap.read(&state.read_only(), T0), Ok(30_000), "held");
    activate(&state, S04, 1, 3).expect("no lot of it: it may leave");
    let refused = cap
        .read(&state.read_only(), T0)
        .expect_err("not in the active set");
    assert_eq!(refused.cause, HUMAN_PACKAGE_NOT_ACTIVE);
}

// --------------------------------------------------------------- ④ rollback

/// A rollback re-activates the earlier membership as a new revision, which is
/// what `list` prints and the runtime loads; planned against the revision it
/// replaced, or aimed at a revision that never existed, it is refused and the
/// pointer stays.
#[test]
fn a_rollback_reactivates_the_earlier_membership_as_a_new_revision() {
    let state = State::booted("rollback");
    let hashes = register(&state, &[s04(), acc()], 1);
    let hash = hashes[S04].as_str();
    activate(&state, S04, 0, 2).expect("revision 1");
    activate(&state, &format!("{S04}=NO_NEW"), 1, 2).expect("revision 2");

    let rolled = rollback(&state, 1, 2, 3).expect("rolls back");
    let expected = view(3, &[(S04, "ACTIVE", hash)]);
    assert_eq!(rolled.previous_revision, Some(2));
    assert_eq!(rolled.target_revision, 1);
    assert_eq!(rolled.revision, 3);
    assert_eq!(rolled.active, Some(expected.clone()));
    assert_eq!(active(&state), Some(expected.clone()));
    assert_eq!(state.decision(3).2, "rollback to revision 1");

    let mut runtime = state.runtime(T0 + 4 * SECOND);
    let loaded = store::load_active(&runtime, &packages::context(T0).expect("context"))
        .expect("verifies")
        .expect("active");
    assert_eq!(loaded.revision, 3);
    assert_eq!(
        loaded.members["S04_SWING_BREAKOUT"].runtime_state,
        RuntimeState::Active
    );
    runtime.release_lease().expect("released");

    let refusal = rollback(&state, 1, 2, 5).expect_err("planned against the revision it replaced");
    match refusal {
        PackagesError::StaleRevision { expected, actual } => assert_eq!((expected, actual), (2, 3)),
        other => panic!("expected StaleRevision, got {other:?}"),
    }
    for target in [0, 9, u64::MAX] {
        let refusal = rollback(&state, target, 3, 5).expect_err("no such revision");
        match refusal {
            PackagesError::UnknownRevision { revision } => {
                assert_eq!(revision, target.to_string());
            }
            other => panic!("expected UnknownRevision, got {other:?}"),
        }
    }
    assert_eq!(active(&state), Some(expected));
    assert_eq!(state.count("deployment_set"), 3);
}

/// A rollback is an activation of the target set: re-versioning a strategy
/// that owns a lot is `OPEN_OWNERS`, and a target that retires an owner is the
/// store's `RETIRE_WITH_OPEN_POSITIONS` — here from a ledger whose history an
/// earlier writer made, since the gates above no longer let such a revision
/// follow a retirement.
#[test]
fn a_rollback_passes_the_gates_an_activation_passes() {
    let state = State::booted("rollback-gates");
    let hashes = register_all(&state);
    activate(&state, S04, 0, 2).expect("revision 1");
    activate(&state, S04_V2, 1, 3).expect("revision 2");
    state.open_lot("KR-1:lot-s04", "S04_SWING_BREAKOUT", &hashes[S04_V2], 3);
    let refusal = rollback(&state, 1, 2, 4).expect_err("the target re-versions an owner");
    assert_eq!(refusal.code(), "OPEN_OWNERS", "{refusal}");
    assert_eq!(active(&state).expect("active").revision, 2);
    state.close_lot("KR-1:lot-s04");
    rollback(&state, 1, 2, 5).expect("revision 3 = revision 1's set");

    let state = State::booted("rollback-retire");
    let hashes = register(&state, &[s04()], 1);
    activate(&state, S04, 0, 2).expect("revision 1");
    state.plant_revision(2, &[("S04_SWING_BREAKOUT", &hashes[S04], "RETIRED")]);
    state.plant_revision(3, &[("S04_SWING_BREAKOUT", &hashes[S04], "ACTIVE")]);
    state.open_lot("KR-1:lot-s04", "S04_SWING_BREAKOUT", &hashes[S04], 3);
    let refusal = rollback(&state, 2, 3, 3).expect_err("the target retires an owner");
    assert_eq!(refusal.code(), "RETIRE_WITH_OPEN_POSITIONS", "{refusal}");
    assert_eq!(active(&state).expect("active").revision, 3);
}

// ------------------------------------------------- ⑤ the file is the runtime's

/// A running runtime holds the lease: every writer is refused and the lease row
/// is left exactly as the runtime holds it. Reading needs no lease.
#[test]
fn a_running_runtime_refuses_every_writer_and_can_still_be_listed() {
    let state = State::booted("running");
    let hashes = register(&state, &[s04(), acc()], 1);
    activate(&state, S04, 0, 2).expect("revision 1");

    let runtime = state.runtime(T0 + 10 * SECOND);
    let held = state.lease();
    assert_eq!(held.1, i64::from(std::process::id()));
    let refusals = [
        packages::register(state.path(), &[acc()], &at(11), ACTOR).map(|_| ()),
        activate(&state, &format!("{S04}=NO_NEW"), 1, 11).map(|_| ()),
        rollback(&state, 1, 1, 11).map(|_| ()),
    ];
    for refusal in refusals {
        let refusal = refusal.expect_err("the runtime holds the lease");
        assert_eq!(refusal.code(), "LEASE_HELD", "{refusal}");
        assert!(
            refusal
                .to_string()
                .contains(&format!("pid {}", std::process::id()))
        );
    }
    assert_eq!(state.lease(), held, "no claim, no new token, no release");
    assert_eq!(
        active(&state),
        Some(view(1, &[(S04, "ACTIVE", hashes[S04].as_str())]))
    );
    assert_eq!(state.count("deployment_set"), 1);

    let mut runtime = runtime;
    runtime.release_lease().expect("the runtime stops cleanly");
    activate(&state, &format!("{S04}=NO_NEW"), 1, 12).expect("a stopped platform can change");
}

/// A lease whose holder died without releasing it is never taken over, however
/// old its heartbeat: `open_with_wal` alone would take it over and the release
/// that follows would erase the evidence of the unclean stop. Released, the
/// same row is claimed. A row naming another writer is not the runtime's file.
#[test]
fn a_lease_left_by_a_crashed_writer_is_never_taken_over() {
    let state = State::booted("crashed");
    state
        .raw()
        .execute(
            "UPDATE writer_lease SET pid = ?1, heartbeat_ns = ?2",
            params![424_242_i64, T0],
        )
        .expect("a crash arranged");
    let before = state.lease();
    let refusal = packages::register(state.path(), &[s04()], &at(3_600), ACTOR)
        .expect_err("the lease is expired but not released");
    assert_eq!(refusal.code(), "LEASE_HELD");
    assert!(
        refusal.to_string().contains("STOCK_RUNTIME pid 424242"),
        "{refusal}"
    );
    assert_eq!(state.lease(), before, "not taken over");
    assert_eq!(state.count("package_record"), 0);

    state
        .raw()
        .execute(
            "UPDATE writer_lease SET writer = 'STOCK_EXECD', pid = 0",
            [],
        )
        .expect("a foreign writer arranged");
    let refusal = packages::register(state.path(), &[s04()], &at(3_600), ACTOR)
        .expect_err("released, but by another writer");
    assert_eq!(refusal.code(), "LEASE_HELD");
    assert_eq!(state.lease().0, "STOCK_EXECD");

    state
        .raw()
        .execute(
            "UPDATE writer_lease SET writer = 'STOCK_RUNTIME', pid = 0",
            [],
        )
        .expect("released");
    packages::register(state.path(), &[s04()], &at(3_600), ACTOR)
        .expect("a released lease is claimed");
    let after = state.lease();
    assert_eq!(
        (after.1, after.2),
        (0, before.2 + 1),
        "claimed once, released"
    );
}

/// A clock that cannot be read refuses every writer before anything is
/// claimed: no instant, no lease and no row can be timestamped.
#[test]
fn an_unreadable_clock_refuses_before_anything_is_claimed() {
    let state = State::booted("clock");
    register(&state, &[s04()], 1);
    let before = state.lease();
    let refusals = [
        packages::register(state.path(), &[acc()], &Broken, ACTOR).map(|_| ()),
        packages::activate(state.path(), &[member(S04)], 0, &Broken, ACTOR).map(|_| ()),
        packages::rollback(state.path(), 1, 0, &Broken, ACTOR).map(|_| ()),
    ];
    for refusal in refusals {
        let refusal = refusal.expect_err("no clock");
        assert_eq!(refusal.code(), "CLOCK", "{refusal}");
    }
    assert_eq!(state.lease(), before);
    assert_eq!(state.count("package_record"), 1);
    assert_eq!(state.count("deployment_set"), 0);
}

/// `runtime.sqlite` is a cutover artifact: only the runtime's first boot
/// creates it. Absent, never initialised, or in a directory that does not
/// exist, it is refused and left exactly as it was.
#[test]
fn a_state_directory_without_the_runtime_database_is_refused_and_left_alone() {
    let state = State::empty("missing");
    let absent = state.path().join("absent");
    for directory in [state.path(), absent.as_path()] {
        let outcomes = [
            packages::register(directory, &[s04()], &at(1), ACTOR).map(|_| ()),
            packages::activate(directory, &[member(S04)], 0, &at(1), ACTOR).map(|_| ()),
            packages::rollback(directory, 1, 0, &at(1), ACTOR).map(|_| ()),
            packages::list(directory).map(|_| ()),
        ];
        for outcome in outcomes {
            let refusal = outcome.expect_err("no runtime database");
            assert_eq!(refusal.code(), "RUNTIME_DB_MISSING", "{refusal}");
        }
        assert!(!directory.join("runtime.sqlite").exists(), "never created");
    }
    assert!(!absent.exists());

    std::fs::write(state.db(), b"").expect("an empty file");
    for outcome in [
        packages::register(state.path(), &[s04()], &at(1), ACTOR).map(|_| ()),
        packages::list(state.path()).map(|_| ()),
    ] {
        let refusal = outcome.expect_err("never initialised");
        assert_eq!(refusal.code(), "RUNTIME_DB_MISSING");
        assert!(
            refusal.to_string().contains("never initialised"),
            "{refusal}"
        );
    }
    assert_eq!(
        std::fs::metadata(state.db()).expect("still there").len(),
        0,
        "no schema was written into it"
    );
}

/// Only this build's generation is written or read. One older and one newer
/// are refused and left at their generation: the runtime migrates its own file,
/// with the repairs only it can supply.
#[test]
fn another_schema_generation_is_refused_and_not_migrated() {
    let state = State::booted("generation");
    let current = sqlite::RUNTIME_SCHEMA_VERSION;
    for found in [current - 1, current + 1] {
        state
            .raw()
            .pragma_update(None, "user_version", found)
            .expect("generation arranged");
        for outcome in [
            packages::register(state.path(), &[s04()], &at(1), ACTOR).map(|_| ()),
            packages::list(state.path()).map(|_| ()),
        ] {
            match outcome.expect_err("another generation") {
                PackagesError::SchemaGeneration {
                    found: seen,
                    expected,
                    ..
                } => assert_eq!((seen, expected), (found, current)),
                other => panic!("expected SchemaGeneration, got {other:?}"),
            }
        }
        assert_eq!(state.user_version(), found, "not migrated");
        assert_eq!(state.count("package_record"), 0);
    }
    state
        .raw()
        .pragma_update(None, "user_version", current)
        .expect("restored");
    packages::register(state.path(), &[s04()], &at(1), ACTOR).expect("this generation");
}

// ------------------------------------------------------------ ⑥ command line

#[test]
fn a_member_token_is_one_package_and_an_optional_state() {
    for (token, state) in [
        (S04.to_owned(), RuntimeState::Active),
        (format!("{S04}=ACTIVE"), RuntimeState::Active),
        (format!("{S04}=NO_NEW"), RuntimeState::NoNew),
        (format!("{S04}=RETIRED"), RuntimeState::Retired),
    ] {
        let parsed = member(&token);
        assert_eq!(parsed.package, PackageRef::parse(S04).expect("a package"));
        assert_eq!(parsed.state, state, "{token}");
    }
    assert_eq!(
        member(&format!("{S04}=NO_NEW")).to_string(),
        format!("{S04}=NO_NEW")
    );
    assert_eq!(
        PackageRef::parse("S04_SWING_BREAKOUT@1.0.0").expect("a package"),
        PackageRef {
            strategy_id: "S04_SWING_BREAKOUT".to_owned(),
            version: "1.0.0".to_owned(),
        }
    );
    for token in [
        "S04",
        "S04@",
        "@1.0.0",
        " @1.0.0",
        "S04@ ",
        "S04@1@2",
        "",
        "S04@1.0.0=",
        "S04@1.0.0=paused",
        "S04@1.0.0=ACTIVE=NO_NEW",
        "=ACTIVE",
        "S04=ACTIVE",
    ] {
        let refusal = Member::parse(token).expect_err(token);
        assert_eq!(refusal.code(), "USAGE", "{token}");
    }
}

#[test]
fn every_outcome_renders_as_one_json_line_with_a_reason_code() {
    let listed: Result<ListReport, PackagesError> = Ok(ListReport { active: None });
    assert_eq!(
        packages::render("packages.list", &listed).expect("renders"),
        r#"{"verb":"packages.list","ok":true,"active":null}"#
    );

    // After the swap a failed read-back is still `ok`: the pointer moved.
    let moved: Result<ActivateReport, PackagesError> = Ok(ActivateReport {
        previous_revision: Some(1),
        revision: 2,
        active: None,
        readback_error: Some("the active pointer moved to revision 2, but …".to_owned()),
    });
    let line = packages::render("packages.activate", &moved).expect("renders");
    let value: Value = serde_json::from_str(&line).expect("json");
    assert_eq!(value["ok"], true);
    assert_eq!(value["revision"], 2);
    assert_eq!(value["active"], Value::Null);
    assert!(
        value["readback_error"]
            .as_str()
            .expect("said")
            .contains("moved")
    );
    let settled: Result<ActivateReport, PackagesError> = Ok(ActivateReport {
        previous_revision: None,
        revision: 1,
        active: Some(view(1, &[])),
        readback_error: None,
    });
    let line = packages::render("packages.activate", &settled).expect("renders");
    assert!(!line.contains("readback_error"), "{line}");

    let refused: Result<ListReport, PackagesError> = Err(PackagesError::StaleRevision {
        expected: 1,
        actual: 2,
    });
    let line = packages::render("packages.activate", &refused).expect("renders");
    assert!(!line.contains('\n'));
    let value: Value = serde_json::from_str(&line).expect("json");
    assert_eq!(value["verb"], "packages.activate");
    assert_eq!(value["ok"], false);
    assert_eq!(value["reason"], "STALE_REVISION");
    assert!(
        value["detail"]
            .as_str()
            .expect("detail")
            .contains("expected revision 1")
    );
    let line = packages::render_failure(
        "packages.register",
        &PackagesError::Clock("stopped".to_owned()),
    )
    .expect("renders");
    assert!(line.contains(r#""reason":"CLOCK""#), "{line}");
}

/// Runs the `stockctl` binary; its exit code and its stdout lines, each JSON.
fn stockctl(args: &[&str]) -> (i32, Vec<Value>) {
    let output = Command::new(STOCKCTL)
        .args(args)
        .output()
        .expect("stockctl runs");
    let stdout = String::from_utf8(output.stdout).expect("utf-8 stdout");
    let lines = stdout
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("not json: {line}")))
        .collect();
    (output.status.code().expect("exit code"), lines)
}

/// One line and its exit code, for a command expected to print exactly one.
fn one(args: &[&str]) -> (i32, Value) {
    let (code, mut lines) = stockctl(args);
    assert_eq!(lines.len(), 1, "{args:?} printed {lines:?}");
    (code, lines.remove(0))
}

/// The binary end to end, on the host clock: every verb prints one JSON line,
/// `ok` decides the exit code, and a refusal carries its reason.
#[test]
fn the_cli_registers_activates_lists_and_rolls_back_with_one_json_line_each() {
    let state = State::empty("cli");
    let mut runtime = sqlite::open_with_wal(
        &state.db(),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        sqlite::durability_for(WriterId::StockRuntime),
    )
    .expect("the runtime's first boot");
    runtime.release_lease().expect("and a clean stop");
    let dir = state.path().to_str().expect("utf-8 path");
    let (s04, acc) = (s04(), acc());

    let (code, line) = one(&["packages", "list", dir]);
    assert_eq!(code, 0);
    assert_eq!(
        line,
        json!({"verb": "packages.list", "ok": true, "active": null})
    );

    let (code, line) = one(&[
        "packages",
        "register",
        dir,
        s04.to_str().expect("path"),
        acc.to_str().expect("path"),
    ]);
    assert_eq!(code, 0, "{line}");
    assert_eq!(line["verb"], "packages.register");
    assert_eq!(line["compiler_version"], stock_strategy::COMPILER_VERSION);
    assert_eq!(line["packages"][0]["strategy"], S04);
    assert_eq!(line["packages"][0]["outcome"], "REGISTERED");
    assert_eq!(line["packages"][1]["strategy"], ACC);
    let s04_hash = line["packages"][0]["package_hash"].clone();
    let acc_hash = line["packages"][1]["package_hash"].clone();

    let no_new = format!("{S04}=NO_NEW");
    let (code, line) = one(&[
        "packages",
        "activate",
        dir,
        &no_new,
        ACC,
        "--expected-revision",
        "0",
    ]);
    assert_eq!(code, 0, "{line}");
    assert_eq!(line["previous_revision"], Value::Null);
    assert_eq!(line["revision"], 1);
    assert_eq!(
        line["active"],
        json!({"revision": 1, "members": [
            {"strategy": ACC, "state": "ACTIVE", "package_hash": acc_hash},
            {"strategy": S04, "state": "NO_NEW", "package_hash": s04_hash},
        ]})
    );
    assert!(line.get("readback_error").is_none(), "{line}");

    let (code, line) = one(&[
        "packages",
        "activate",
        dir,
        S04,
        ACC,
        "--expected-revision",
        "1",
    ]);
    assert_eq!(code, 0, "{line}");
    assert_eq!(line["active"]["revision"], 2);

    let (code, line) = one(&[
        "packages",
        "activate",
        dir,
        S04,
        ACC,
        "--expected-revision",
        "1",
    ]);
    assert_eq!(code, 1);
    assert_eq!(line["ok"], false);
    assert_eq!(line["reason"], "STALE_REVISION");

    let (code, line) = one(&[
        "packages",
        "rollback",
        dir,
        "--to-revision",
        "1",
        "--expected-revision",
        "2",
    ]);
    assert_eq!(code, 0, "{line}");
    assert_eq!(line["verb"], "packages.rollback");
    assert_eq!(line["previous_revision"], 2);
    assert_eq!(line["target_revision"], 1);
    assert_eq!(line["revision"], 3);
    assert_eq!(line["active"]["members"][1]["state"], "NO_NEW");

    for target in ["9223372036854775808", "99999999999999999999999"] {
        let (code, line) = one(&[
            "packages",
            "rollback",
            dir,
            "--to-revision",
            target,
            "--expected-revision",
            "3",
        ]);
        assert_eq!(code, 1);
        assert_eq!(line["reason"], "UNKNOWN_REVISION", "{target}: {line}");
    }

    let (code, line) = one(&["packages", "list", dir]);
    assert_eq!(code, 0);
    assert_eq!(line["active"]["revision"], 3);
    let (_, actor, _) = state.decision(1);
    assert!(actor.starts_with("stockctl"), "{actor}");
    assert_eq!(state.lease().1, 0);
}

/// A refused command line is a `USAGE` line and exit 1, and changes nothing.
#[test]
fn a_refused_command_line_is_a_usage_line_and_exit_one() {
    let state = State::booted("cli-usage");
    let dir = state.path().to_str().expect("utf-8 path");
    let paused = format!("{S04}=PAUSED");
    let no_new = format!("{S04}=NO_NEW");
    let cases: [&[&str]; 19] = [
        &["packages"],
        &["packages", "bogus", dir],
        &[
            "packages",
            "activate",
            dir,
            "S04_SWING_BREAKOUT",
            "--expected-revision",
            "0",
        ],
        &["packages", "activate", dir, S04],
        &[
            "packages",
            "activate",
            dir,
            &paused,
            "--expected-revision",
            "0",
        ],
        &[
            "packages",
            "activate",
            dir,
            S04,
            "--state",
            "NO_NEW",
            "--expected-revision",
            "0",
        ],
        &[
            "packages",
            "activate",
            dir,
            S04,
            &no_new,
            "--expected-revision",
            "0",
        ],
        &[
            "packages",
            "activate",
            dir,
            S04,
            "--expected-revision",
            "-1",
        ],
        &["packages", "register", dir, "x.toml", "--force", "yes"],
        &["packages", "register", dir],
        &["packages", "list", dir, "extra"],
        &["packages", "rollback", dir, "--to-revision", "1"],
        &[
            "packages",
            "rollback",
            dir,
            "--to-revision",
            "one",
            "--expected-revision",
            "0",
        ],
        &["packages", "list"],
        &["packages", "supersede", dir, S04],
        &["packages", "supersede", dir, "--by", "2.0.0"],
        &["packages", "supersede", dir, S04, ACC, "--by", "2.0.0"],
        &["packages", "supersede", dir, S04, "--by", "1.0.0"],
        &["packages", "supersede", dir, S04, "--by", "2@0"],
    ];
    for args in cases {
        let (code, line) = one(args);
        assert_eq!(code, 1, "{args:?}");
        assert_eq!(line["ok"], false, "{args:?}");
        assert_eq!(line["reason"], "USAGE", "{args:?}: {line}");
    }
    assert_eq!(state.count("package_record"), 0);
    assert_eq!(state.count("deployment_set"), 0);
    assert_eq!(state.lease().1, 0);
}

/// The binary refuses to write while a runtime — here, this test process —
/// holds the lease, and still lists.
#[test]
fn the_cli_refuses_to_write_while_the_runtime_holds_the_lease() {
    let state = State::empty("cli-held");
    let mut runtime = sqlite::open_with_wal(
        &state.db(),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        sqlite::durability_for(WriterId::StockRuntime),
    )
    .expect("the runtime is up");
    let dir = state.path().to_str().expect("utf-8 path");
    let s04 = s04();

    let (code, line) = one(&["packages", "register", dir, s04.to_str().expect("path")]);
    assert_eq!(code, 1);
    assert_eq!(line["reason"], "LEASE_HELD");
    assert!(
        line["detail"]
            .as_str()
            .expect("detail")
            .contains(&format!("pid {}", std::process::id())),
        "{line}"
    );
    let (code, _) = one(&["packages", "list", dir]);
    assert_eq!(code, 0);

    runtime.release_lease().expect("the runtime stops");
    let (code, line) = one(&["packages", "register", dir, s04.to_str().expect("path")]);
    assert_eq!(code, 0, "{line}");
}

// ----------------------------------------------------------- ⑦ supersession

/// `supersede` closes every open candidate of the deployed version through
/// the lifecycle kernel's own transition — `SUPERSEDED` at the command's
/// instant, one more revision, the next row version, a link to the new
/// version's registered package with who decided it — and nothing else: a
/// candidate already closed and another strategy's keep their rows. One whose
/// scenario had already expired closes `SUPERSEDED` too, and the report counts
/// it. The rows restore as the runner restores them, the handover then reads
/// clear and the new version activates; a second run finds nothing open and
/// writes nothing.
#[test]
fn supersede_closes_the_deployed_versions_open_candidates_and_links_the_successor() {
    let state = State::booted("supersede");
    let hashes = register_all(&state);
    activate(&state, &format!("{S04} {ACC}"), 0, 2).expect("revision 1");
    let mut kernel = Kernel::new();
    let discovered = kernel.discover(S04, "KR:005930", "BASE_A", 3);
    let observing = kernel.discover(S04, "KR:000660", "BASE_B", 3);
    kernel.observe(&observing, 4);
    let ready = kernel.discover(S04, "KR:035420", "BASE_C", 3);
    kernel.observe(&ready, 4);
    kernel.ready(&ready, "scn-c", 5, 86_405);
    let stale = kernel.discover(S04, "KR:068270", "BASE_E", 3);
    kernel.observe(&stale, 4);
    kernel.ready(&stale, "scn-e", 5, 8);
    let expired = kernel.discover(S04, "KR:005380", "BASE_D", 3);
    kernel.expire(&expired, 6);
    let other = kernel.discover(ACC, "KR:005930", "BASE_A", 3);
    for id in [&discovered, &observing, &ready, &stale, &expired, &other] {
        state.record(&kernel.wire(id));
    }
    let instant = T0 + 10 * SECOND;

    let report = supersede(&state, S04, "2.0.0", 10).expect("superseded");
    assert_eq!(
        report,
        SupersedeReport {
            superseded: S04.to_owned(),
            by: S04_V2.to_owned(),
            by_package_hash: hashes[S04_V2].clone(),
            decided_at_ns: instant,
            closed: 4,
            closed_groups: vec![
                group("DISCOVERED", "", 1),
                group("OBSERVING", "", 1),
                group("SCENARIO_READY", "WATCH", 2),
            ],
            past_expiry: 1,
            previously_superseded: 0,
            kept_open: 0,
        }
    );
    for id in [&discovered, &observing, &ready, &stale] {
        let revision = i64::from(kernel.wire(id).revision) + 1;
        assert_eq!(
            state.candidate_row(id.as_str()),
            (
                "CLOSED".to_owned(),
                Some("SUPERSEDED".to_owned()),
                Some(instant),
                revision,
                2
            ),
            "{id}"
        );
        assert_eq!(
            state.supersession(id.as_str()),
            Some((
                "1.0.0".to_owned(),
                "2.0.0".to_owned(),
                hashes[S04_V2].clone(),
                instant,
                ACTOR.to_owned(),
                SUPERSEDE_REASON.to_owned()
            )),
            "{id}"
        );
    }
    let (_, reason, _, _, row_version) = state.candidate_row(expired.as_str());
    assert_eq!(
        (reason.as_deref(), row_version),
        (Some("HORIZON_EXPIRED"), 1)
    );
    let (other_state, _, _, _, row_version) = state.candidate_row(other.as_str());
    assert_eq!((other_state.as_str(), row_version), ("DISCOVERED", 1));
    assert_eq!(state.supersession(expired.as_str()), None);
    assert_eq!(state.count("candidate_supersession"), 4);
    let restored =
        CandidateRegistry::restore(state.candidate_wires()).expect("the runner restores them");
    assert_eq!(
        restored.get(&ready).and_then(|record| record.terminal()),
        Some((CandidateTerminalReason::Superseded, instant))
    );
    assert!(restored.get(&other).is_some_and(|record| record.is_open()));
    assert_eq!(state.lease().1, 0, "released");

    let target = PackageRef::parse(S04_V2).expect("a token");
    let report = packages::handover(state.path(), &target).expect("read");
    assert!(report.blocked_by.is_empty(), "{:?}", report.blocked_by);
    assert!(report.open_candidates.is_empty());
    assert!(report.alternatives.is_empty(), "{:?}", report.alternatives);
    assert_eq!(report.steps.len(), 1, "{:?}", report.steps);
    activate(&state, &format!("{S04_V2} {ACC}"), 1, 11).expect("the step the report named");

    let again = supersede(&state, S04, "2.0.0", 12).expect("a second run");
    assert_eq!(
        (again.closed, again.past_expiry, again.previously_superseded),
        (0, 0, 4)
    );
    assert!(again.closed_groups.is_empty());
    assert_eq!(state.count("candidate_supersession"), 4);
    assert_eq!(
        state.candidate_row(discovered.as_str()).4,
        2,
        "not written again"
    );
}

/// An open lot refuses the supersession — a lot stays on the version it
/// entered under — with nothing written and the lease released; once the lot
/// has closed, the same command goes through.
#[test]
fn supersede_is_refused_while_the_strategy_owns_a_lot() {
    let state = State::booted("supersede-lot");
    let hashes = register_all(&state);
    activate(&state, &format!("{S04} {ACC}"), 0, 2).expect("revision 1");
    let mut kernel = Kernel::new();
    let watched = kernel.discover(S04, "KR:005930", "BASE_A", 3);
    state.record(&kernel.wire(&watched));
    state.open_lot("KR-1:lot-s04", "S04_SWING_BREAKOUT", &hashes[S04], 10);

    let refusal = supersede(&state, S04, "2.0.0", 10).expect_err("a lot is open");
    assert_eq!(refusal.code(), "OPEN_LOTS", "{refusal}");
    assert_eq!(state.candidate_row(watched.as_str()).0, "DISCOVERED");
    assert_eq!(state.count("candidate_supersession"), 0);
    assert_eq!(state.lease().1, 0, "released");

    state.close_lot("KR-1:lot-s04");
    let report = supersede(&state, S04, "2.0.0", 11).expect("no lot is open");
    assert_eq!(report.closed, 1);
}

/// Install 20261028f step o ("supersede S06_SWING_TREND_FOLLOW@1.6.0: OPEN_LOTS"): the strategy's
/// one lot belongs to the version held `NO_NEW` beside the member, and the member owns candidates
/// and no lot. Re-versioning the member — superseding it by a third version — closes its waiting
/// candidate and refuses nothing for the held version's lot. Only the superseded version's own
/// lots refuse: one pinned to its package, and one whose pin names none (the member's, as the hold
/// path counts it); each refuses with nothing written until it closes.
#[test]
fn supersede_refuses_only_for_the_superseded_versions_own_lots() {
    let state = State::booted("supersede-own-lots");
    let mut hashes = register_all(&state);
    let v3 = state.source(
        "s04-v3.toml",
        &s04_v2_text().replacen("version = \"2.0.0\"", "version = \"3.0.0\"", 1),
    );
    hashes.extend(register(&state, &[v3], 2));
    activate(&state, &format!("{S04} {ACC}"), 0, 3).expect("revision 1");
    state.open_lot("KR-1:lot-held", "S04_SWING_BREAKOUT", &hashes[S04], 7);
    activate(&state, &format!("{S04}=NO_NEW {S04_V2} {ACC}"), 1, 4)
        .expect("the old version held beside the new one");
    let mut kernel = Kernel::new();
    let waiting = kernel.discover(S04_V2, "000660", "BASE_A", 5);
    state.record(&kernel.wire(&waiting));

    // The member's own lot, pinned to its package: refused.
    state.open_lot("KR-1:lot-member", "S04_SWING_BREAKOUT", &hashes[S04_V2], 3);
    let refusal = supersede(&state, S04_V2, "3.0.0", 10).expect_err("the member's own lot");
    assert_eq!(refusal.code(), "OPEN_LOTS", "{refusal}");
    assert!(refusal.to_string().contains("1 open lot(s)"), "{refusal}");
    assert_eq!(state.candidate_row(waiting.as_str()).0, "DISCOVERED");
    assert_eq!(state.count("candidate_supersession"), 0);
    state.close_lot("KR-1:lot-member");

    // A managed lot whose pin names no package is the member's: refused.
    state.managed_lot("KR-1:lot-unpinned", "S04_SWING_BREAKOUT", "OPEN");
    let refusal = supersede(&state, S04_V2, "3.0.0", 11).expect_err("an unpinned lot");
    assert_eq!(refusal.code(), "OPEN_LOTS", "{refusal}");
    assert_eq!(state.count("candidate_supersession"), 0);
    state.settle_managed_lot("KR-1:lot-unpinned", "CLOSED");

    // Only the held version's lot is open: the member is superseded.
    let report = supersede(&state, S04_V2, "3.0.0", 12).expect("the held version's lot is its own");
    assert_eq!(report.closed, 1);
    assert_eq!(
        state.candidate_row(waiting.as_str()).1.as_deref(),
        Some("SUPERSEDED")
    );
    assert_eq!(state.count("candidate_supersession"), 1);
    assert_eq!(state.lease().1, 0, "released");
}

/// Install 20261029a step o (06:39, "supersede S06_SWING_TREND_FOLLOW@1.6.0: WORKING_ORDERS — 1 of
/// them have an entry past its trigger (011200:S06_SWING_TREND_FOLLOW@1.5.0 …)"): the version held
/// `NO_NEW` beside the member owns a lot and its candidate is `ACTIVE` on it; the member owns no lot
/// and one waiting candidate. Superseding the member counts only its own entries past their
/// trigger: it passes, closes the member's waiting candidate, and leaves the held version's
/// `ACTIVE` candidate as it was.
#[test]
fn supersede_of_a_lotless_member_ignores_a_held_versions_active_candidate() {
    let state = State::booted("supersede-held-active");
    let mut hashes = register_all(&state);
    let v3 = state.source(
        "s04-v3.toml",
        &s04_v2_text().replacen("version = \"2.0.0\"", "version = \"3.0.0\"", 1),
    );
    hashes.extend(register(&state, &[v3], 2));
    activate(&state, &format!("{S04} {ACC}"), 0, 3).expect("revision 1");
    state.open_lot("KR-1:lot-held", "S04_SWING_BREAKOUT", &hashes[S04], 7);
    activate(&state, &format!("{S04}=NO_NEW {S04_V2} {ACC}"), 1, 4)
        .expect("the old version held beside the new one");
    let mut kernel = Kernel::new();
    let held_active = kernel.discover(S04, "KR:000660", "BASE_A", 5);
    kernel.observe(&held_active, 6);
    kernel.ready(&held_active, "scn-a", 7, 86_407);
    let mut active_row = kernel.wire(&held_active);
    active_row.entry = Some(EntryState::Active);
    active_row.last_step_at_ns = Some(T0 + 8 * SECOND);
    active_row.order = Some(OrderMark {
        intent_id: "INT-A".to_owned(),
        at_ns: T0 + 8 * SECOND,
    });
    active_row.revision = 6;
    state.record(&active_row);
    let before = state.candidate_row(held_active.as_str());
    let waiting = kernel.discover(S04_V2, "KR:035420", "BASE_B", 5);
    state.record(&kernel.wire(&waiting));

    let report = supersede(&state, S04_V2, "3.0.0", 10)
        .expect("the held version's ACTIVE candidate is not the member's");
    assert_eq!(report.closed, 1);
    assert_eq!(
        state.candidate_row(waiting.as_str()).1.as_deref(),
        Some("SUPERSEDED")
    );
    assert_eq!(
        state.candidate_row(held_active.as_str()),
        before,
        "the held version's candidate untouched"
    );
    assert_eq!(state.count("candidate_supersession"), 1);
}

/// A version held `NO_NEW` beside the member at the successor (owner 2026-10-26)
/// keeps its lot, its place in the set, and every candidate an order could
/// touch — an entry past its trigger, the lot's instrument, an instrument with
/// an order not final — while its other waiting candidates close `SUPERSEDED`.
/// The lots' own orders refuse nothing; a live reservation no order or pending
/// buy backs does, with nothing written.
#[test]
fn supersede_closes_a_held_versions_waiting_candidates_and_keeps_its_lots() {
    let state = State::booted("supersede-held");
    let hashes = register_all(&state);
    activate(&state, &format!("{S04} {ACC}"), 0, 2).expect("revision 1");
    state.open_lot("KR-1:lot-s04", "S04_SWING_BREAKOUT", &hashes[S04], 7);
    activate(&state, &format!("{S04}=NO_NEW {S04_V2} {ACC}"), 1, 3)
        .expect("the old version held beside the new one");
    let mut kernel = Kernel::new();
    let waiting = kernel.discover(S04, "000660", "BASE_A", 4);
    let ready = kernel.discover(S04, "035420", "BASE_B", 4);
    kernel.observe(&ready, 5);
    kernel.ready(&ready, "scn-b", 6, 86_406);
    let on_lot = kernel.discover(S04, "005930", "BASE_C", 4);
    let pending = kernel.discover(S04, "068270", "BASE_D", 4);
    kernel.observe(&pending, 5);
    kernel.ready(&pending, "scn-d", 6, 86_406);
    let working = kernel.discover(S04, "005380", "BASE_E", 4);
    let successor = kernel.discover(S04_V2, "000660", "BASE_A", 4);
    for id in [&waiting, &ready, &on_lot, &working, &successor] {
        state.record(&kernel.wire(id));
    }
    let mut ordered = kernel.wire(&pending);
    ordered.entry = Some(EntryState::OrderPending);
    ordered.last_step_at_ns = Some(T0 + 7 * SECOND);
    ordered.order = Some(OrderMark {
        intent_id: "INT-1".to_owned(),
        at_ns: T0 + 7 * SECOND,
    });
    ordered.revision = 5;
    state.record(&ordered);
    state
        .raw()
        .execute(
            "INSERT INTO open_orders VALUES ('INT-9', 'IDEM-9', 'KR-1', '005380', 'BUY', \
             'LIMIT', 10, 0, 70000, 0, 'SUBMITTED', 'SC-9', 1, NULL, ?1, ?1)",
            [T0],
        )
        .expect("a ladder leg at the venue");
    state
        .raw()
        .execute(
            "INSERT INTO capital_reservations VALUES ('INT-9', 'KR-1', 'S04_SWING_BREAKOUT', \
             'SC-9', 1, 700000, 0, 'KRW', 'HARD_RESERVED', 'BROKER_ACK', ?1, ?2)",
            params![T0, T0 + 3_600 * SECOND],
        )
        .expect("the leg's reservation");
    state
        .raw()
        .execute(
            "INSERT INTO capital_reservations VALUES ('R-7', 'KR-1', 'ACC_HIDDEN_GEM', 'SC-7', \
             1, 700000, 0, 'KRW', 'HARD_RESERVED', 'PREPARED', ?1, ?2)",
            params![T0, T0 + 3_600 * SECOND],
        )
        .expect("money held toward an order no row names");

    let refusal = supersede(&state, S04, "2.0.0", 10).expect_err("an unbacked reservation");
    assert_eq!(refusal.code(), "WORKING_ORDERS", "{refusal}");
    assert!(
        refusal
            .to_string()
            .contains("1 live capital reservation(s) no order"),
        "{refusal}"
    );
    assert_eq!(state.candidate_row(waiting.as_str()).0, "DISCOVERED");
    assert_eq!(state.count("candidate_supersession"), 0);
    assert_eq!(state.lease().1, 0, "released");
    state
        .raw()
        .execute(
            "UPDATE capital_reservations SET state = 'RELEASED' WHERE reservation_id = 'R-7'",
            [],
        )
        .expect("the reservation released");

    let report =
        supersede(&state, S04, "2.0.0", 11).expect("the held version's waiting candidates");
    assert_eq!(
        (
            report.closed,
            report.kept_open,
            report.closed_groups.clone()
        ),
        (
            2,
            3,
            vec![
                group("DISCOVERED", "", 1),
                group("SCENARIO_READY", "WATCH", 1)
            ]
        )
    );
    for id in [&waiting, &ready] {
        assert_eq!(
            state.candidate_row(id.as_str()).1.as_deref(),
            Some("SUPERSEDED"),
            "{id}"
        );
    }
    for id in [&on_lot, &pending, &working, &successor] {
        assert_ne!(state.candidate_row(id.as_str()).0, "CLOSED", "{id}");
    }
    assert_eq!(state.count("candidate_supersession"), 2);
    let target = PackageRef::parse(S04_V2).expect("a token");
    let handover = packages::handover(state.path(), &target).expect("read");
    assert_eq!(handover.open_lots, 1, "the lot stays");
    assert_eq!(handover.held.len(), 1, "{:?}", handover.held);
    assert_eq!(
        (handover.held[0].open_lots, handover.held[0].open_candidates),
        (1, 3)
    );
    assert_eq!(
        active(&state).expect("active").revision,
        2,
        "the set is not touched"
    );

    let again = supersede(&state, S04, "2.0.0", 12).expect("a second run");
    assert_eq!(
        (again.closed, again.kept_open, again.previously_superseded),
        (0, 3, 2)
    );
}

/// Anything working toward an order refuses the supersession, with nothing
/// written: a candidate of the strategy whose entry is past its trigger (it
/// holds an order intent), and the runtime's pending work — an order not
/// final, a live capital reservation. Once the order is final and the
/// reservation released, the same command goes through.
#[test]
fn supersede_is_refused_while_anything_works_toward_an_order() {
    let state = State::booted("supersede-entry");
    register_all(&state);
    activate(&state, &format!("{S04} {ACC}"), 0, 2).expect("revision 1");
    let mut kernel = Kernel::new();
    let pending = kernel.discover(S04, "KR:000660", "BASE_B", 3);
    kernel.observe(&pending, 4);
    kernel.ready(&pending, "scn-b", 5, 86_405);
    let mut ordered = kernel.wire(&pending);
    ordered.entry = Some(EntryState::OrderPending);
    ordered.last_step_at_ns = Some(T0 + 6 * SECOND);
    ordered.order = Some(OrderMark {
        intent_id: "INT-1".to_owned(),
        at_ns: T0 + 6 * SECOND,
    });
    ordered.revision = 5;
    state.record(&ordered);
    let refusal = supersede(&state, S04, "2.0.0", 10).expect_err("an entry is ordered");
    assert_eq!(refusal.code(), "WORKING_ORDERS", "{refusal}");
    assert!(refusal.to_string().contains(pending.as_str()), "{refusal}");
    assert_eq!(state.candidate_row(pending.as_str()).0, "SCENARIO_READY");
    assert_eq!(state.count("candidate_supersession"), 0);
    assert_eq!(state.lease().1, 0, "released");

    let state = State::booted("supersede-pending-work");
    register_all(&state);
    activate(&state, &format!("{S04} {ACC}"), 0, 2).expect("revision 1");
    let mut kernel = Kernel::new();
    let watched = kernel.discover(S04, "KR:005930", "BASE_A", 3);
    state.record(&kernel.wire(&watched));
    state
        .raw()
        .execute(
            "INSERT INTO open_orders VALUES ('INT-9', 'IDEM-9', 'KR-1', '005930', 'BUY', \
             'LIMIT', 10, 0, 70000, 0, 'SUBMITTED', 'SC-9', 1, NULL, ?1, ?1)",
            [T0],
        )
        .expect("an order at the venue");
    let refusal = supersede(&state, S04, "2.0.0", 10).expect_err("an order works");
    assert_eq!(refusal.code(), "WORKING_ORDERS", "{refusal}");
    assert!(
        refusal.to_string().contains("1 pending order(s)"),
        "{refusal}"
    );
    state
        .raw()
        .execute("UPDATE open_orders SET state = 'FILLED'", [])
        .expect("the order filled");
    state
        .raw()
        .execute(
            "INSERT INTO capital_reservations VALUES ('R-9', 'KR-1', 'ACC_HIDDEN_GEM', 'SC-8', \
             1, 700000, 0, 'KRW', 'HARD_RESERVED', 'PREPARED', ?1, ?2)",
            params![T0, T0 + 3_600 * SECOND],
        )
        .expect("a reservation");
    let refusal = supersede(&state, S04, "2.0.0", 11).expect_err("a reservation is live");
    assert_eq!(refusal.code(), "WORKING_ORDERS", "{refusal}");
    assert!(
        refusal
            .to_string()
            .contains("1 live capital reservation(s)"),
        "{refusal}"
    );
    assert_eq!(state.candidate_row(watched.as_str()).0, "DISCOVERED");
    state
        .raw()
        .execute("UPDATE capital_reservations SET state = 'RELEASED'", [])
        .expect("the reservation released");
    let report = supersede(&state, S04, "2.0.0", 12).expect("nothing works");
    assert_eq!(report.closed, 1);
}

/// A trigger works toward an order only under its registered order intent
/// (`buy:<candidate>@<decided>`): without one the runner's boot sends it back
/// to `WATCH`, and the supersession closes it; with one it refuses, nothing
/// written (2026-10-26 install: 247 such triggers of S04_SWING_RETEST, no
/// intent, refused the re-versioning).
#[test]
fn supersede_closes_a_trigger_no_order_intent_carries() {
    let triggered_at = T0 + 6 * SECOND;
    let trigger = |kernel: &mut Kernel, state: &State| {
        let id = kernel.discover(S04, "KR:000660", "BASE_B", 3);
        kernel.observe(&id, 4);
        kernel.ready(&id, "scn-b", 5, 86_405);
        let mut wire = kernel.wire(&id);
        wire.entry = Some(EntryState::Triggered);
        wire.last_step_at_ns = Some(triggered_at);
        wire.revision = 5;
        state.record(&wire);
        id
    };

    let state = State::booted("supersede-trigger-intent");
    register_all(&state);
    activate(&state, &format!("{S04} {ACC}"), 0, 2).expect("revision 1");
    let mut kernel = Kernel::new();
    let held = trigger(&mut kernel, &state);
    state
        .raw()
        .execute(
            "INSERT INTO execution_intents VALUES (?1, 'KR-1', 'KR:000660', '{}', '{}', NULL, ?2)",
            params![format!("buy:{}@{triggered_at}", held.as_str()), T0],
        )
        .expect("the trigger's intent");
    let refusal = supersede(&state, S04, "2.0.0", 10).expect_err("the intent is registered");
    assert_eq!(refusal.code(), "WORKING_ORDERS", "{refusal}");
    assert!(refusal.to_string().contains(held.as_str()), "{refusal}");
    assert_eq!(state.count("candidate_supersession"), 0);

    let state = State::booted("supersede-trigger-unplanned");
    register_all(&state);
    activate(&state, &format!("{S04} {ACC}"), 0, 2).expect("revision 1");
    let mut kernel = Kernel::new();
    let unplanned = trigger(&mut kernel, &state);
    let report = supersede(&state, S04, "2.0.0", 10).expect("no intent carries the trigger");
    assert_eq!(report.closed, 1);
    assert_eq!(state.candidate_row(unplanned.as_str()).0, "CLOSED");
}

/// The successor is a registered version of the same strategy, the superseded
/// version is registered, and the active set deploys the strategy at one of
/// the two; each refusal writes nothing.
#[test]
fn supersede_names_a_registered_successor_and_the_deployed_version() {
    let state = State::booted("supersede-names");
    register_all(&state);
    let mut kernel = Kernel::new();
    let watched = kernel.discover(S04, "KR:005930", "BASE_A", 3);
    state.record(&kernel.wire(&watched));

    let refusal = supersede(&state, S04, "2.0.0", 4).expect_err("nothing is deployed");
    assert_eq!(refusal.code(), "NOT_CURRENT", "{refusal}");
    activate(&state, &format!("{S04} {ACC}"), 0, 5).expect("revision 1");
    for (seconds, token, by, code) in [
        (6, S04, "9.9.9", "NOT_REGISTERED"),
        (7, "S04_SWING_BREAKOUT@0.9.0", "2.0.0", "NOT_REGISTERED"),
        (8, S04, "1.0.0", "USAGE"),
        (9, S04, " ", "USAGE"),
    ] {
        let refusal = supersede(&state, token, by, seconds).expect_err("refused");
        assert_eq!(refusal.code(), code, "{token} --by {by}: {refusal}");
    }
    assert_eq!(state.candidate_row(watched.as_str()).0, "DISCOVERED");
    assert_eq!(state.count("candidate_supersession"), 0);
    assert_eq!(state.lease().1, 0, "released");
}

/// The binary supersedes on the host clock with one JSON line, records the
/// operator's principal as the actor, and a second run closes nothing.
#[test]
fn the_cli_supersedes_with_one_json_line_and_the_operator_as_actor() {
    let state = State::booted("cli-supersede");
    let hashes = register_all(&state);
    activate(&state, &format!("{S04} {ACC}"), 0, 2).expect("revision 1");
    let mut kernel = Kernel::new();
    let watched = kernel.discover(S04, "KR:005930", "BASE_A", 3);
    state.record(&kernel.wire(&watched));
    let dir = state.path().to_str().expect("utf-8 path");

    let (code, line) = one(&["packages", "supersede", dir, S04, "--by", "2.0.0"]);
    assert_eq!(code, 0, "{line}");
    assert_eq!(line["verb"], "packages.supersede");
    assert_eq!(line["superseded"], S04);
    assert_eq!(line["by"], S04_V2);
    assert_eq!(line["by_package_hash"], hashes[S04_V2].as_str());
    assert_eq!(line["closed"], 1);
    assert_eq!(
        line["closed_groups"],
        json!([{"state": "DISCOVERED", "entry_state": "", "count": 1}])
    );
    assert_eq!(line["past_expiry"], 0);
    let (.., actor, reason) = state.supersession(watched.as_str()).expect("linked");
    assert!(actor.starts_with("stockctl"), "{actor}");
    assert_eq!(reason, SUPERSEDE_REASON);

    let (code, line) = one(&["packages", "supersede", dir, S04, "--by", "2.0.0"]);
    assert_eq!(code, 0, "{line}");
    assert_eq!(line["closed"], 0);
    assert_eq!(line["previously_superseded"], 1);
    assert_eq!(state.lease().1, 0);
}
