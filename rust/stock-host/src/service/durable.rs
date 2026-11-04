use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
pub(crate) mod control;

use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};
use sha2::{Digest, Sha256};
use stock_domain::error::DomainError;
use stock_domain::sqlite::{self, LeaseHealth, LeasePolicy, WriterConnection, ipc};
use stock_ipc::session::SessionCheckpoint;
use stock_ipc::{
    Channel, Execution, Frame, FrameHeader, HEADER_BYTES, Handshake, Health, Session, SessionEvent,
};
use stock_runtime::lifecycle::{PendingWork, ServiceKind};

use super::{HostError, Result, Time, Wire};
mod backup_stops;
mod chain;
// The judgment layer's display (`judge_view`, generation 26): the desk's reader builds on its read.
pub(crate) mod judge_view;
// How long execd may send a withdrawn attempt again (`chain.rs`), read by the
// live venue to tell an operator of a protective sell held past it (re-audit 6b).
pub(crate) use chain::BROKER_RESEND_WINDOW_NS;
mod runner;
mod runner_facts;
mod telemetry;
mod tick;
mod valuation;

const CHANNEL: ipc::Channel = ipc::Channel::Execution;
/// The runtime's second execution link's storage channel
/// (`plan/impl/STAGE-BOUNDARIES.md` §9-5, `runtime.sqlite` generation 27).
const LIVE_CHANNEL: ipc::Channel = ipc::Channel::ExecutionLive;

/// Which execution link a frame travels: the one every service has, or the
/// runtime's second — to the live accounts' execd (§9-5, `crate::live_config`).
/// An execd has the primary alone, whichever accounts it owns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Link {
    /// The execution link: the Shadow/paper execd's, or an execd's own.
    Primary,
    /// The runtime's link to the live execd.
    Live,
}

impl Link {
    /// The link's storage channel.
    const fn channel(self) -> ipc::Channel {
        match self {
            Link::Primary => CHANNEL,
            Link::Live => LIVE_CHANNEL,
        }
    }
}
const SCOPE: &str = "stock-host.reconcile.v1";
/// How long an acknowledged outbox frame is kept: one trading day, the last
/// 24 hours (FIX-1025 B9, 정민님 2026-10-25; seven days since 2026-09-29). An
/// acknowledged frame is never replayed — every (re)connect replays only above
/// the peer's durable watermark — so a day is the evidence window, not a
/// safety bound.
const OUTBOX_ACKED_RETENTION_NS: i64 = 86_400 * 1_000_000_000;
/// How often, once caught up, acknowledged frames past retention are pruned.
const OUTBOX_PRUNE_INTERVAL_NS: i64 = 3_600 * 1_000_000_000;
/// Frames deleted per prune transaction.
const OUTBOX_PRUNE_CHUNK: u32 = 2_000;
/// How long a broker-truth restatement's receipt (`idempotency_keys`, outcome
/// `EXECUTION_TRUTH`) is kept, in the file that sent it and in the one that
/// received it: the acknowledged-outbox retention, so the receipt lives as
/// long as the frame it names may.
///
/// A receipt is what a frame replayed at or below the receive watermark is
/// checked against (`receive`). Such a replay is only a frame the sender sent
/// before it learnt of the acknowledgement: every (re)connect hands the sender
/// the receiver's durable watermark and it replays only above it
/// (`connect` → `ipc::acknowledge_peer`, `ipc::load_unacked`). A receipt a day
/// old names no frame a sender can still have in flight. The truth
/// itself stays where it always was — `execution_truth` (current) and
/// `execution_reconcile` (each episode); the receipt holds a hash and a class.
const RECEIPT_RETENTION_NS: i64 = OUTBOX_ACKED_RETENTION_NS;
/// Receipts deleted per prune transaction. On copies of the 2026-10-01 files
/// (release build, 2.76 M receipts each) a chunk took 9.5 ms (execd) and
/// 11.8 ms (runtime) median, 49 ms at most, and the whole backlog 22 s of
/// chunks — far inside the lease keeper's heartbeat.
const RECEIPT_PRUNE_CHUNK: u32 = 2_000;
/// Bound outstanding execution memory and durable admission independently of
/// telemetry. Historical ACK evidence is retained by the existing store.
const MAX_UNACKED: u64 = 64;
/// The `runtime.sqlite` generation whose migration split `execution_accounts.fees_raw`
/// into `open_fee_basis_raw` and `accrued_fee_raw`
/// (`stock_domain::sqlite::migrate`'s `RUNTIME_ACCOUNT_FEES_6_TO_7`). The step that
/// writes this generation sets `open_fee_basis_raw` to the cumulative total — the only
/// value generation 6 kept — which over-states the fee basis of every account that has
/// already reduced a lot, so that step is the one whose repair restates the accounts
/// from the lot journal.
const FEE_BASIS_SPLIT_GENERATION: i64 = 7;

pub(super) struct DurableExecution {
    writer: WriterConnection,
    /// When (unix ns) acknowledged outbox frames were last pruned; `0` = not yet this process.
    last_prune_ns: i64,
    session: Session<Execution>,
    /// Runtime: the live link's session ([`Self::open_live_link`]); `None`
    /// until it is opened — every deployment without a live account.
    live: Option<Session<Execution>>,
    kind: ServiceKind,
    /// Execd: when (engine monotonic ns) the venue was last asked to cancel
    /// each order still in `PENDING_CANCEL` — the re-drive backoff
    /// (`chain::CANCEL_REDRIVE_INTERVAL_NS`). A process's own memory: a
    /// restart turns every `PENDING_CANCEL` into `UNKNOWN_RECOVERY` anyway.
    cancel_asked: BTreeMap<String, i64>,
    /// Execd: when (engine monotonic ns) the venue was last polled for each
    /// working order's news — the poll interval
    /// (`chain::PROGRESS_INTERVAL_NS`). A process's own memory: a restart polls
    /// every working order at once, which only repeats an answer.
    progress_asked: BTreeMap<String, i64>,
    /// Execd: the `(account, instrument)` pairs whose current `MATCHED`
    /// episode this process has already written its reconcile rows for. A
    /// restatement that only repeats that answer is then a confirmation: it
    /// moves the truth's freshness and writes no copy of rows already on file
    /// (`reconcile_observation`). A process's own memory, so the first reconcile
    /// after a restart writes its rows again.
    recorded: BTreeSet<(String, String)>,
    /// The file this writer owns; the integrity monitor opens its own
    /// read-only connection on it (`service::integrity`).
    path: std::path::PathBuf,
    /// The open's integrity read (stage `host_integrity`): the one boot
    /// `quick_check`, which seeds the monitor.
    boot_integrity: super::integrity::IntegrityCheck,
    /// When (unix ns) retained restatement receipts were last pruned; `0` = not
    /// yet this process.
    last_receipt_prune_ns: i64,
    /// Runtime: the OPS-15 counts of what this process's commits and receipts
    /// decided (`observability::HostTally`). A process's own memory, which is
    /// what a sample run is (one run per boot).
    tally: crate::observability::HostTally,
    /// Execd: the capital actions a broker holding is reconciled against, read from the
    /// lake's ledger (`plan/LIVE.md` LIVE-12, `execution::share_actions`); `None` = no
    /// lake named — every holding is the plain signed sum of fills, as before.
    share_actions: Option<crate::execution::share_actions::ShareActionBook>,
    /// Runtime: the accounts the deployment declares live (`[[live]]`,
    /// `plan/impl/STAGE-BOUNDARIES.md` §9-1) — the only accounts whose plans
    /// may be handed off in a live mode ([`Self::declare_live_accounts`]).
    /// Empty — the default — and no plan ever goes out live, as before live
    /// existed. Execd's own send still needs the account's ON (check 5).
    live_accounts: BTreeSet<String>,
    /// Execd: how many times this process asked a broker to take or cancel an order
    /// (`chain::drive_broker_with`, the broker cancels) — the driver charges its one send a
    /// tick only to a drive that asked (O-30). A process's own count.
    broker_calls: u64,
    /// Execd: the intent whose last preflight could not state its market, and the adapter's
    /// own words for why (`chain::PREFLIGHT_UNOBSERVED`, O-30: the words were dropped, and
    /// LXP's exit was refused 145,088 times as "observation unavailable"). The driver takes
    /// it right after the drive.
    unobserved: Option<(String, String)>,
    /// Runtime: each account's cost schedule as its venue books fills
    /// ([`Self::declare_account_fees`]): the handoffs of its plans carry it
    /// (`IntentHandoff::fees`). Empty — the default — and no handoff carries one, as before.
    account_fees: BTreeMap<String, crate::execution::HandoffFees>,
}

impl DurableExecution {
    /// Runtime: the cost schedule each account's venue books its fills with, replacing any
    /// earlier set: every handoff of the account's plans from now on carries it, and an
    /// unnamed step of the order is charged it (`storage::step_fee`, owner 2026-10-28).
    pub(super) fn declare_account_fees(
        &mut self,
        fees: BTreeMap<String, crate::execution::HandoffFees>,
    ) {
        self.account_fees = fees;
    }

    /// The cost schedule the handoffs of `account`'s plans carry, if the runtime declared one.
    pub(super) fn account_fees(&self, account: &str) -> Option<crate::execution::HandoffFees> {
        self.account_fees.get(account).cloned()
    }

    /// Runtime: the accounts whose plans may be handed off in `LIMITED_LIVE`
    /// (the operator file's `[[live]]` entries), replacing any earlier set.
    pub(super) fn declare_live_accounts(&mut self, accounts: BTreeSet<String>) {
        self.live_accounts = accounts;
    }

    /// Whether `account` is one the deployment declares live.
    pub(super) fn is_live_account(&self, account: &str) -> bool {
        self.live_accounts.contains(account)
    }

    /// Execd: reconcile broker holdings across the capital actions of the canonical
    /// lake at `root` (`plan/LIVE.md` LIVE-12), the accounts of `settlements` on their
    /// venue's settlement profile.
    pub(super) fn enable_share_actions(
        &mut self,
        root: std::path::PathBuf,
        settlements: std::collections::BTreeMap<
            String,
            crate::execution::share_actions::AccountSettlement,
        >,
    ) {
        self.share_actions = Some(crate::execution::share_actions::ShareActionBook::from_lake(
            root,
            settlements,
        ));
    }

    /// Execd: the share actions of `instrument` that `account`'s holding has begun at
    /// `now_ns`, as `(identity, boundary_ns)` (`ShareActionBook::begun`, 8th audit part B),
    /// or why the ledger did not read; `None` when no lake is named.
    pub(crate) fn share_actions_begun(
        &mut self,
        account: &str,
        market: stock_domain::market::MarketId,
        instrument: &str,
        now_ns: i64,
    ) -> Option<std::result::Result<Vec<(String, i64)>, String>> {
        let book = self.share_actions.as_mut()?;
        Some(
            book.begun(account, market, instrument, now_ns)
                .map_err(|error| error.to_string()),
        )
    }

    /// Opens `kind`'s file and claims its writer lease at `now`.
    ///
    /// `claimed` runs the moment the lease is held, before anything else this
    /// open does — the integrity read over the whole file, the IPC checkpoint,
    /// the recovery of every recorded intent. Those grow with the file (~600 MB
    /// on 2026-09-29) and must run under a heartbeat already going
    /// (`HostService::open_keeping_lease`). `trace` names each stage as it
    /// completes.
    pub fn open(
        directory: &Path,
        kind: ServiceKind,
        id: &str,
        now: Time,
        policy: LeasePolicy,
        claimed: &mut dyn FnMut(&WriterConnection) -> Result<()>,
        trace: &mut dyn FnMut(&str),
    ) -> Result<(Self, bool)> {
        let (path, ddl, version) = Self::file(directory, kind)?;
        let dirty = Self::prior_lease(&path, kind)?;
        let mut repair =
            |tx: &Transaction<'_>, from: i64, to: i64| Self::repair(kind, tx, from, to);
        let mut writer = sqlite::open_with_wal_repairing(
            &path,
            kind.writer_id(),
            ddl,
            version,
            sqlite::durability_for(kind.writer_id()),
            now.unix_ns,
            policy,
            &mut repair,
        )?;
        claimed(&writer)?;
        trace("host_claim");
        // The boot integrity read (`plan/OPS.md` OPS-16, IN-0043), once: it is
        // also the read `SCHEMA_MIGRATION_DONE` rests on at boot and the first
        // result the integrity monitor holds. The open used to run a second
        // whole-file `quick_check` after the recovery below (stage
        // `host_verify`, 96 s beside this one's 91 s on a cold 2.19 GB file).
        // `host_verify` now reads the generation only: the open's own writes
        // after this read are judged by the next one — the first host sample's
        // inline read, or the integrity monitor's first check, which starts the
        // moment the process watches the file (`HostService::watch_integrity`).
        let timer = std::time::Instant::now();
        writer.read(|conn| {
            let check: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
            if check != "ok" {
                return Err(invalid("SQLite quick_check failed"));
            }
            Ok(())
        })?;
        let boot_integrity = super::integrity::IntegrityCheck {
            // Stamped at the claim, before the read began: never younger than
            // the snapshot the read judged.
            started_mono_ns: now.monotonic_ns,
            started_unix_ns: now.unix_ns,
            elapsed_ns: i64::try_from(timer.elapsed().as_nanos()).unwrap_or(i64::MAX),
            verdict: super::integrity::IntegrityVerdict::Pass,
        };
        trace("host_integrity");
        // A connection's first checkpoint read walks every retained acknowledged
        // frame (`ipc::load_session`'s watermark is per connection): 2,764,608
        // frames / 916 MB in execd's file on 2026-10-01. Inside `initialize`'s
        // write transaction that walk held the write lock the lease keeper
        // renews under — 29.5 s of `host_recover` at the 09-30 12:4x restart,
        // 40.6 s at the 10-01 03:05 one, past the 30 s TTL: the restarted execd
        // fenced itself (`LEASE_HEARTBEAT_FAILED`) and the handshake never came
        // back. Here, under a read snapshot, it takes no write lock, and the
        // watermark it leaves makes the transaction below read only the tail.
        writer.read(|conn| ipc::load_session(conn, CHANNEL).map(|_| ()))?;
        let state = writer.write_transaction(|tx| ipc::initialize(tx, CHANNEL, id, now.unix_ns))?;
        let session = Session::restore(SessionCheckpoint::new(
            Channel::Execution,
            state.session_id(),
            state.last_sent_seq(),
            state.last_acked_seq(),
            state.peer_last_acked(),
            state.last_received_seq(),
        )?)?;
        let mut host = Self {
            writer,
            last_prune_ns: 0,
            session,
            live: None,
            kind,
            cancel_asked: BTreeMap::new(),
            progress_asked: BTreeMap::new(),
            recorded: BTreeSet::new(),
            path,
            boot_integrity,
            last_receipt_prune_ns: 0,
            tally: crate::observability::HostTally::default(),
            share_actions: None,
            live_accounts: BTreeSet::new(),
            broker_calls: 0,
            unobserved: None,
            account_fees: BTreeMap::new(),
        };
        {
            // Shares broker rows counted before 2026-10-21 got no lot (lead D3):
            // booked once, idempotently, before anything reads the lots — the
            // runtime's lots and both files' allocators.
            let lots = kind == ServiceKind::Runtime;
            let backlog = host
                .writer
                .write_transaction(|tx| crate::execution::book_unnamed_backlog(tx, lots))?;
            if !backlog.booked.is_empty() || !backlog.refused.is_empty() {
                eprintln!(
                    "{}",
                    serde_json::json!({
                        "event": "UNNAMED_LOTS_BOOKED",
                        "service": kind.code(),
                        "booked": backlog.booked,
                        "refused": backlog.refused,
                    })
                );
            }
        }
        host.recover_chain(now)?;
        if host.unacked_on(Link::Primary)? > MAX_UNACKED {
            return Err(HostError::Contract("recovered outbox exceeds host bound"));
        }
        trace("host_recover");
        Ok((host, dirty))
    }

    /// Migrates `kind`'s file to this build's generation, if it is a known
    /// older one, and does nothing else: no DDL, no lease. The caller runs it
    /// before it samples the instant it claims the lease at — a migration over
    /// a grown file takes tens of seconds (`sqlite::migrate_file`). A file that
    /// does not exist yet is bootstrapped by [`DurableExecution::open`].
    pub fn migrate(directory: &Path, kind: ServiceKind, policy: LeasePolicy) -> Result<()> {
        let (path, _, version) = Self::file(directory, kind)?;
        if !path.exists() {
            return Ok(());
        }
        // The same ownership refusal the open makes, before any step rewrites
        // the file: a file whose lease names another role is not this role's
        // to migrate.
        Self::prior_lease(&path, kind)?;
        let mut repair =
            |tx: &Transaction<'_>, from: i64, to: i64| Self::repair(kind, tx, from, to);
        sqlite::migrate_file(
            &path,
            kind.writer_id(),
            version,
            sqlite::durability_for(kind.writer_id()),
            policy,
            &mut repair,
        )?;
        Ok(())
    }

    fn file(
        directory: &Path,
        kind: ServiceKind,
    ) -> Result<(std::path::PathBuf, &'static str, i64)> {
        let (filename, ddl, version) = match kind {
            ServiceKind::Runtime => (
                "runtime.sqlite",
                sqlite::RUNTIME_DDL,
                sqlite::RUNTIME_SCHEMA_VERSION,
            ),
            ServiceKind::Execd => (
                "execution.sqlite",
                sqlite::EXECUTION_DDL,
                sqlite::EXECUTION_SCHEMA_VERSION,
            ),
            ServiceKind::Surface => return Err(HostError::Contract("unsupported host")),
        };
        Ok((directory.join(filename), ddl, version))
    }

    /// Whether the file's lease row names a live owner (`pid != 0`) — the last
    /// writer did not release it, so this open is a dirty restart. A row that
    /// names another role is refused.
    fn prior_lease(path: &Path, kind: ServiceKind) -> Result<bool> {
        if !path.exists() {
            return Ok(false);
        }
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(DomainError::from)?;
        let has_lease: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='writer_lease')",
                [],
                |r| r.get(0),
            )
            .map_err(DomainError::from)?;
        if !has_lease {
            return Ok(false);
        }
        let owner: Option<String> = conn
            .query_row(
                "SELECT writer FROM writer_lease WHERE lease_id='singleton'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(DomainError::from)?;
        if owner
            .as_deref()
            .is_some_and(|owner| owner != kind.writer_id().code())
        {
            return Err(HostError::Contract("database writer ownership mismatch"));
        }
        Ok(conn
            .query_row(
                "SELECT pid != 0 FROM writer_lease WHERE lease_id='singleton'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(DomainError::from)?
            .unwrap_or(false))
    }

    /// A migration can only carry what the old generation stored, and generation 6
    /// stored one fee column for two meanings. The lot journal crosses the step
    /// intact and is the authority for both, so the accounts are restated from it
    /// *inside the migration transaction*: generation 7 and the restated rows commit
    /// together. Anything else — a second transaction after the open, a boot-time
    /// guard on the version found on disk — leaves a window where a crash publishes
    /// the generation without the repair and the next boot sees a current file with
    /// a fee basis the migration guessed (GPT-AUTO-CHECK-0063 P0-2, IN-0023).
    /// `revalue_account` advances the account revision, which is why this is keyed to
    /// the step actually crossed and not run on every open.
    fn repair(
        kind: ServiceKind,
        tx: &Transaction<'_>,
        _from: i64,
        to: i64,
    ) -> std::result::Result<(), DomainError> {
        if kind == ServiceKind::Runtime && to == FEE_BASIS_SPLIT_GENERATION {
            crate::execution::revalue_migrated_accounts(tx)?;
        }
        Ok(())
    }

    pub fn token(&self) -> u64 {
        self.writer.token()
    }

    /// The generation this build writes for this file.
    pub fn schema_version(&self) -> i64 {
        if self.kind == ServiceKind::Runtime {
            sqlite::RUNTIME_SCHEMA_VERSION
        } else {
            sqlite::EXECUTION_SCHEMA_VERSION
        }
    }

    /// The schema/integrity read on the writer's own connection: generation
    /// and a whole-file `quick_check`. A service without an integrity monitor
    /// (the deterministic drivers) runs it per host sample.
    pub fn verify_storage(&self) -> Result<()> {
        let expected = self.schema_version();
        self.writer.read(|conn| {
            let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            let check: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
            if version != expected || check != "ok" {
                return Err(invalid("host SQLite schema/integrity changed"));
            }
            Ok(())
        })?;
        Ok(())
    }

    /// The generation alone, on the writer's own connection: one header read.
    pub fn verify_schema(&self) -> Result<()> {
        let expected = self.schema_version();
        self.writer.read(|conn| {
            let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            if version != expected {
                return Err(invalid("host SQLite schema/integrity changed"));
            }
            Ok(())
        })?;
        Ok(())
    }

    /// The open's integrity read (`host_integrity`).
    pub fn boot_integrity(&self) -> super::integrity::IntegrityCheck {
        self.boot_integrity
    }

    /// A read-only connection of the integrity monitor's own on this file.
    pub fn integrity_reader(&self) -> Result<Connection> {
        Ok(super::integrity::reader(&self.path).map_err(DomainError::from)?)
    }
    pub fn policy(&self) -> LeasePolicy {
        self.writer.policy()
    }
    pub fn lease_health(&self, now: Time) -> Result<LeaseHealth> {
        Ok(self.writer.lease_health_at(now.unix_ns)?)
    }
    pub fn heartbeat(&self, now: Time) -> Result<()> {
        Ok(self.writer.renew_lease_at(now.unix_ns)?)
    }
    /// A second connection that renews this writer's lease and nothing else.
    pub fn lease_keeper(&self) -> Result<sqlite::LeaseKeeper> {
        Ok(self.writer.keeper()?)
    }
    /// Whether the lease row still names this writer (ownership only).
    pub fn holds_lease(&self) -> Result<bool> {
        Ok(self.writer.holds_lease()?)
    }
    pub fn release(&mut self) -> Result<()> {
        Ok(self.writer.release_lease()?)
    }
    pub fn session_id(&self) -> &str {
        self.session.session_id()
    }
    pub fn connected(&self) -> bool {
        self.session.health() == Health::Connected
    }
    pub fn handshake(&self) -> Handshake {
        self.session.handshake()
    }
    pub fn disconnected(&mut self, now_ns: i64) {
        self.session.disconnected(now_ns);
    }

    /// Runtime: opens the live link's session (§9-5) — channel
    /// `EXECUTION_LIVE`, session `<id>.live` (`live_config::live_session_id`),
    /// initialised at zero the first time and restored as stored after. Once.
    pub fn open_live_link(&mut self, now: Time) -> Result<()> {
        if self.kind != ServiceKind::Runtime {
            return Err(HostError::Contract(
                "the live execution link is the runtime's",
            ));
        }
        if self.live.is_some() {
            return Err(HostError::Contract(
                "the live execution link is already open",
            ));
        }
        let id = crate::live_config::live_session_id(self.session.session_id());
        // As at the open: the first checkpoint read walks the acknowledged
        // frames under a read snapshot, so the write below reads the tail only.
        self.writer
            .read(|conn| ipc::load_session(conn, LIVE_CHANNEL).map(|_| ()))?;
        let state = self
            .writer
            .write_transaction(|tx| ipc::initialize(tx, LIVE_CHANNEL, &id, now.unix_ns))?;
        self.live = Some(Session::restore(SessionCheckpoint::new(
            Channel::Execution,
            state.session_id(),
            state.last_sent_seq(),
            state.last_acked_seq(),
            state.peer_last_acked(),
            state.last_received_seq(),
        )?)?);
        if self.unacked_on(Link::Live)? > MAX_UNACKED {
            return Err(HostError::Contract(
                "recovered live outbox exceeds host bound",
            ));
        }
        Ok(())
    }

    /// Whether the live link's session is open.
    pub fn has_live_link(&self) -> bool {
        self.live.is_some()
    }

    fn session_on(&self, link: Link) -> Result<&Session<Execution>> {
        match link {
            Link::Primary => Ok(&self.session),
            Link::Live => self
                .live
                .as_ref()
                .ok_or(HostError::Contract("no live execution link")),
        }
    }

    fn adopt_on(&mut self, link: Link, staged: Session<Execution>) {
        match link {
            Link::Primary => self.session = staged,
            Link::Live => self.live = Some(staged),
        }
    }

    /// `link`'s session id.
    pub fn session_id_on(&self, link: Link) -> Result<&str> {
        Ok(self.session_on(link)?.session_id())
    }

    /// Whether `link`'s peer is connected; `false` for a link not open.
    pub fn connected_on(&self, link: Link) -> bool {
        self.session_on(link)
            .is_ok_and(|session| session.health() == Health::Connected)
    }

    /// `link`'s handshake.
    pub fn handshake_on(&self, link: Link) -> Result<Handshake> {
        Ok(self.session_on(link)?.handshake())
    }

    /// `link`'s peer is gone.
    pub fn disconnected_on(&mut self, link: Link, now_ns: i64) {
        match link {
            Link::Primary => self.session.disconnected(now_ns),
            Link::Live => {
                if let Some(live) = self.live.as_mut() {
                    live.disconnected(now_ns);
                }
            }
        }
    }

    pub fn connect(&mut self, peer: &Handshake, now: Time) -> Result<()> {
        self.connect_on(Link::Primary, peer, now)
    }

    /// [`Self::connect`] on `link`.
    pub fn connect_on(&mut self, link: Link, peer: &Handshake, now: Time) -> Result<()> {
        let mut staged = self.session_on(link)?.clone();
        staged.connect(peer)?;
        self.writer.write_transaction(|tx| {
            ipc::acknowledge_peer(
                tx,
                link.channel(),
                staged.session_id(),
                staged.peer_last_acked(),
                now.unix_ns,
            )
        })?;
        self.adopt_on(link, staged);
        Ok(())
    }

    pub fn acknowledge_peer(&mut self, seq: u64, now: Time) -> Result<()> {
        self.acknowledge_peer_on(Link::Primary, seq, now)
    }

    /// [`Self::acknowledge_peer`] on `link`.
    pub fn acknowledge_peer_on(&mut self, link: Link, seq: u64, now: Time) -> Result<()> {
        let mut staged = self.session_on(link)?.clone();
        staged.acknowledge_peer(seq)?;
        self.writer.write_transaction(|tx| {
            ipc::acknowledge_peer(tx, link.channel(), staged.session_id(), seq, now.unix_ns)
        })?;
        self.adopt_on(link, staged);
        self.prune_outbox(now)?;
        self.prune_receipts(now)
    }

    /// Runtime: the link `wire` travels (§9-5) — the live link for an intent,
    /// a cancel or a human handoff of a declared live account while the live
    /// link is open, the primary for everything else (an operator `Reconcile`
    /// request included). An execd, and a runtime that declares no live
    /// account, uses the primary alone.
    ///
    /// # Errors
    ///
    /// The intent a cancel names could not be read.
    pub(super) fn link_of(&self, wire: &Wire) -> Result<Link> {
        if self.kind != ServiceKind::Runtime || self.live_accounts.is_empty() {
            return Ok(Link::Primary);
        }
        let account = match wire {
            Wire::Intent { handoff } => handoff.order.account_id().to_owned(),
            Wire::HumanHandoff { handoff } => handoff.account().as_str().to_owned(),
            Wire::Cancel { intent_id, .. } => match self.intent_account(intent_id)? {
                Some(account) => account,
                None => return Ok(Link::Primary),
            },
            _ => return Ok(Link::Primary),
        };
        Ok(self.link_for_account(&account))
    }

    /// The link `account`'s frames travel: the live link for a declared live
    /// account while it is open; otherwise the primary — a runtime without a
    /// live link has one execd, which owns whatever venue the account has (the
    /// goldens' single-execd world). In a deployment the two always come
    /// together (`deploy`: `[[live]]` gives the runtime `--live-pipe`), and a
    /// live account's frame that still reached the Shadow/paper execd finds no
    /// venue there: the account is isolated and nothing is sent.
    pub(super) fn link_for_account(&self, account: &str) -> Link {
        if self.live.is_some() && self.live_accounts.contains(account) {
            Link::Live
        } else {
            Link::Primary
        }
    }

    /// The account of `intent_id` as this file holds it.
    fn intent_account(&self, intent_id: &str) -> Result<Option<String>> {
        Ok(self.writer.read(|conn| {
            Ok(conn
                .query_row(
                    "SELECT account_id FROM execution_intents WHERE intent_id=?1",
                    [intent_id],
                    |r| r.get(0),
                )
                .optional()?)
        })?)
    }

    /// Receipts past [`RECEIPT_RETENTION_NS`] are deleted — the restatements
    /// (`EXECUTION_TRUTH`) and, FIX-1025 B9, the order chain's own (intent,
    /// execution event and cancel receipts) of an order already terminal
    /// ([`prune_chain_receipts`]) — at most one [`RECEIPT_PRUNE_CHUNK`] per
    /// call and at most once per
    /// [`OUTBOX_PRUNE_INTERVAL_NS`] once caught up — the outbox's cadence, so a
    /// backlog (2.76 M rows a file on 2026-10-01) drains a chunk per
    /// acknowledgement or receipt and no write transaction grows long enough to
    /// starve the lease keeper. Run by both peers: execd prunes the receipts of
    /// the truths it sent, the runtime those of the truths it received.
    fn prune_receipts(&mut self, now: Time) -> Result<()> {
        if now.unix_ns - self.last_receipt_prune_ns < OUTBOX_PRUNE_INTERVAL_NS {
            return Ok(());
        }
        let cutoff = now.unix_ns - RECEIPT_RETENTION_NS;
        if cutoff <= 0 {
            return Ok(());
        }
        let deleted = self.writer.write_transaction(|tx| {
            let truths = prune_truth_receipts(tx, cutoff, RECEIPT_PRUNE_CHUNK)?;
            let left =
                RECEIPT_PRUNE_CHUNK.saturating_sub(u32::try_from(truths).unwrap_or(u32::MAX));
            Ok(truths + prune_chain_receipts(tx, cutoff, left)?)
        })?;
        if deleted < RECEIPT_PRUNE_CHUNK as usize {
            self.last_receipt_prune_ns = now.unix_ns;
        }
        Ok(())
    }

    /// Owner decision 2026-09-29: acknowledged outbox frames are kept
    /// [`OUTBOX_ACKED_RETENTION_NS`] and then deleted (the table grew ~920 rows a minute and its
    /// size was the 09-28 execd restart loop's root). At most one short chunk per call, at most
    /// once per [`OUTBOX_PRUNE_INTERVAL_NS`] once caught up, so no write transaction grows long
    /// enough to starve the lease keeper.
    fn prune_outbox(&mut self, now: Time) -> Result<()> {
        if now.unix_ns - self.last_prune_ns < OUTBOX_PRUNE_INTERVAL_NS {
            return Ok(());
        }
        let cutoff = now.unix_ns - OUTBOX_ACKED_RETENTION_NS;
        if cutoff <= 0 {
            return Ok(());
        }
        let deleted = self
            .writer
            .write_transaction(|tx| ipc::prune_acknowledged(tx, cutoff, OUTBOX_PRUNE_CHUNK))?;
        // A full chunk means more are due: the next acknowledgement takes the next chunk.
        if deleted < OUTBOX_PRUNE_CHUNK as usize {
            self.last_prune_ns = now.unix_ns;
        }
        Ok(())
    }

    pub fn enqueue_reconcile(&mut self, request_id: &str, now: Time) -> Result<()> {
        validate_id(request_id)?;
        let body = serde_json::to_vec(&Wire::Reconcile {
            request_id: request_id.into(),
        })?;
        // Semantic retries do not allocate another transport sequence.
        if self
            .writer
            .read(|conn| already_recorded(conn, request_id, &body))?
        {
            return Ok(());
        }
        if self.unacked_on(Link::Primary)? >= MAX_UNACKED {
            return Err(HostError::Contract("execution outbox backpressure"));
        }
        let mut staged = self.session.clone();
        let frame = staged.send(&body)?;
        self.writer.write_transaction(|tx| {
            record(tx, request_id, &body, now.unix_ns)?;
            ipc::enqueue(
                tx,
                CHANNEL,
                staged.session_id(),
                frame.header().seq,
                &stock_ipc::encode(&frame),
                now.unix_ns,
            )
        })?;
        self.session = staged;
        Ok(())
    }

    pub fn local_reconcile(&mut self, request_id: &str, now: Time) -> Result<()> {
        validate_id(request_id)?;
        let body = serde_json::to_vec(&Wire::Reconcile {
            request_id: request_id.into(),
        })?;
        self.writer
            .write_transaction(|tx| record(tx, request_id, &body, now.unix_ns))?;
        Ok(())
    }

    /// The OPS-15 counts of this process ([`crate::observability::HostTally`]).
    pub fn tally_mut(&mut self) -> &mut crate::observability::HostTally {
        &mut self.tally
    }

    /// [`Self::tally_mut`], read-only: what the health snapshot publishes.
    pub const fn tally(&self) -> &crate::observability::HostTally {
        &self.tally
    }

    pub fn receive(&mut self, frame: Frame, now: Time) -> Result<u64> {
        self.receive_on(Link::Primary, frame, now)
    }

    /// [`Self::receive`] on `link`.
    pub fn receive_on(&mut self, link: Link, frame: Frame, now: Time) -> Result<u64> {
        let body = frame.payload().to_vec();
        let wire: Wire = serde_json::from_slice(&body)?;
        let request_id = Self::wire_identity(&wire)?;
        let canonical = serde_json::to_vec(&wire)?;
        let seq = frame.header().seq;
        let acked_before = self.session_on(link)?.last_acked_seq();
        // A frame at or below the receive watermark is a replay: its effect
        // was counted when it first arrived.
        let fresh = seq > acked_before;
        let mut staged = self.session_on(link)?.clone();
        if let SessionEvent::Reject(reason) = staged.receive(frame) {
            return Err(reason.into());
        }
        // Includes Duplicate and AmbiguousReplay. Neither is authorization to
        // repeat an effect: verify the durable logical key and request hash.
        staged.ack(staged.last_acked_seq().max(seq))?;
        let checkpoint = ipc::SessionState::new(
            link.channel(),
            staged.session_id(),
            staged.last_sent_seq(),
            staged.last_acked_seq(),
            staged.peer_last_acked(),
            staged.last_received_seq(),
            now.unix_ns,
        )?;
        if fresh && self.kind == ServiceKind::Runtime {
            self.tally_identity(&wire);
        }
        self.writer.write_transaction(|tx| {
            // A replay below the durable receive watermark must already have
            // its semantic receipt. Missing evidence is corruption, not a retry.
            if seq <= acked_before && !already_recorded(tx, &request_id, &canonical)? {
                return Err(invalid("replayed sequence changed its logical identity"));
            }
            record(tx, &request_id, &canonical, now.unix_ns)?;
            Self::consume_wire(tx, self.kind, &wire, now)?;
            ipc::persist_inbound(tx, &checkpoint)
        })?;
        self.adopt_on(link, staged);
        // Observation never fails the frame: it is committed, and a count
        // that could not be read back is a gap the sampler reports, never a
        // refused frame on the execution link.
        if fresh && self.kind == ServiceKind::Runtime && self.tally_received(&wire, now).is_err() {
            self.tally.note_read_failure();
        }
        // In its own transaction, after the frame's: a receiver that sends
        // little (the runtime, for execd's truths) would otherwise prune only
        // when one of its own rare frames is acknowledged.
        self.prune_receipts(now)?;
        Ok(self.session_on(link)?.last_acked_seq())
    }

    /// OPS-15 duplicate orders on the runtime's side: an execution event that
    /// names a broker order id for an intent whose record here already holds
    /// another ([`crate::observability::HostTally::note_broker_identity`]).
    ///
    /// Judged before the frame is applied, because the reducer refuses such
    /// an event and the frame never commits — so a count taken after the
    /// commit would never see the one case it exists for. A record that
    /// cannot be read is skipped: the write that follows reads the same row
    /// and refuses the frame, so no event reaches the book unjudged.
    fn tally_identity(&mut self, wire: &Wire) {
        let Wire::ExecutionUpdate { update } = wire else {
            return;
        };
        if !matches!(
            update.event,
            stock_execution::OrderEvent::Submitted { .. }
                | stock_execution::OrderEvent::ReconcileResolved {
                    order_id: Some(_),
                    ..
                }
        ) {
            return;
        }
        if let Ok((_, record)) = self
            .writer
            .read(|conn| crate::execution::load(conn, &update.intent_id))
        {
            self.tally
                .note_broker_identity(&update.intent_id, record.order_id(), &update.event);
        }
    }

    /// Counts what one committed execution frame decided: an execution event
    /// (a fill, a terminal state, the trace of its intent) and the runtime's
    /// broker-truth verdict of every pair a truth frame named, read back as
    /// committed.
    fn tally_received(&mut self, wire: &Wire, now: Time) -> Result<()> {
        let pairs: Vec<(String, String)> = match wire {
            Wire::ExecutionUpdate { update } => {
                let fill = matches!(update.event, stock_execution::OrderEvent::Fill { .. });
                let terminal = matches!(
                    update.event,
                    stock_execution::OrderEvent::PreflightDenied { .. }
                        | stock_execution::OrderEvent::Rejected { .. }
                        | stock_execution::OrderEvent::CancelAck { .. }
                );
                // The execution deadline's answer (OPS-15): the broker's ACK,
                // or before one a fill or a terminal refusal / UNKNOWN.
                let answers = fill
                    || matches!(
                        update.event,
                        stock_execution::OrderEvent::Ack
                            | stock_execution::OrderEvent::PreflightDenied { .. }
                            | stock_execution::OrderEvent::Rejected { .. }
                            | stock_execution::OrderEvent::Unknown { .. }
                            | stock_execution::OrderEvent::CancelAck { .. }
                    );
                self.tally.note_execution_event(
                    &update.intent_id,
                    fill,
                    terminal,
                    answers,
                    now.monotonic_ns,
                );
                return Ok(());
            }
            Wire::ExecutionTruth { observation } => vec![(
                observation.account_id.clone(),
                observation.instrument_id.as_str().to_owned(),
            )],
            Wire::ExecutionTruthRenewal { renewal } => renewal
                .entries
                .iter()
                .map(|entry| {
                    (
                        entry.account_id.clone(),
                        entry.instrument_id.as_str().to_owned(),
                    )
                })
                .collect(),
            _ => return Ok(()),
        };
        for (account, instrument) in pairs {
            let state: Option<String> = self.writer.read(|conn| {
                Ok(conn
                    .query_row(
                        "SELECT state FROM execution_truth WHERE account_id=?1 AND instrument_id=?2",
                        params![account, instrument],
                        |r| r.get(0),
                    )
                    .optional()?)
            })?;
            match state.as_deref() {
                Some("MATCHED") => self.tally.note_truth(&account, &instrument, true),
                Some("DIVERGED_UNKNOWN") => self.tally.note_truth(&account, &instrument, false),
                // Any other state was not this frame's verdict.
                _ => {}
            }
        }
        Ok(())
    }

    pub fn replay(&self) -> Result<Vec<Frame>> {
        self.replay_on(Link::Primary)
    }

    /// [`Self::replay`] on `link`.
    pub fn replay_on(&self, link: Link) -> Result<Vec<Frame>> {
        if !self.connected_on(link) {
            return Err(HostError::Contract("replay requires handshake"));
        }
        let id = self.session_id_on(link)?;
        self.writer
            .read(|conn| ipc::load_unacked(conn, link.channel(), id))?
            .into_iter()
            .map(|row| {
                let header = FrameHeader::decode_exact(Channel::Execution, &row.frame)?;
                Ok(Frame::new(
                    Channel::Execution,
                    header.seq,
                    &row.frame[HEADER_BYTES..],
                )?)
            })
            .collect()
    }

    pub fn counts(&self) -> Result<(PendingWork, u64, u64)> {
        Ok(self.writer.read(|conn| {
            let (orders, reservations): (u32, u32) = match self.kind {
                ServiceKind::Runtime => (
                    conn.query_row("SELECT (SELECT count(*) FROM open_orders WHERE state NOT IN ('FILLED','CANCELLED','REJECTED')) + (SELECT count(*) FROM pending_buys)", [], |r| r.get(0))?,
                    conn.query_row("SELECT count(*) FROM capital_reservations WHERE state NOT IN ('REJECT','COMMITTED','RELEASED','EXPIRED')", [], |r| r.get(0))?),
                ServiceKind::Execd => (
                    // A reconcile finding is evidence, not work (FIX-1025 A1): only orders count.
                    conn.query_row("SELECT count(*) FROM orders WHERE state NOT IN ('FILLED','CANCELLED','REJECTED')", [], |r| r.get(0))?, 0),
                ServiceKind::Surface => return Err(invalid("unsupported service")),
            };
            // Both execution links' (the runtime's live link, §9-5): a drain
            // waits for every frame a peer still has to take.
            let unacked: u32 = conn.query_row("SELECT count(*) FROM ipc_outbox WHERE channel IN ('EXECUTION','EXECUTION_LIVE') AND acked_at_ns IS NULL", [], |r| r.get(0))?;
            let requests: u32 = conn.query_row("SELECT count(*) FROM idempotency_keys WHERE scope=?1 AND outcome='RECONCILE_REQUESTED'", [SCOPE], |r| r.get(0))?;
            Ok((PendingWork::new(orders, reservations), u64::from(unacked), u64::from(requests)))
        })?)
    }

    /// The frames `link`'s peer has not acknowledged: what that link's
    /// backpressure counts — a live peer that is down never holds the
    /// primary's frames back, nor the other way round.
    pub fn unacked_on(&self, link: Link) -> Result<u64> {
        let channel = link.channel().code();
        Ok(self.writer.read(|conn| {
            let unacked: u32 = conn.query_row(
                "SELECT count(*) FROM ipc_outbox WHERE channel=?1 AND acked_at_ns IS NULL",
                [channel],
                |r| r.get(0),
            )?;
            Ok(u64::from(unacked))
        })?)
    }

    /// What a drain must still finish (SB-48 3(a), `service::drain_left`):
    /// [`DurableExecution::counts`] without the orders a drain leaves working
    /// — a working **sell** (`SUBMITTED`/`ACK`/`PARTIAL`: it keeps protecting
    /// the lot) and, once `cancel_window_over`, a `PENDING_CANCEL` the broker
    /// has not answered — nor, in the runtime, the reservations of the buys so
    /// left (kept, never released, just not waited on). A sell in
    /// `UNKNOWN_RECOVERY`, a buy still working, an order not yet sent and a
    /// pending buy still hold the drain. A reconcile finding never does
    /// (FIX-1025 A1, 2026-10-25): it is evidence of a past answer, not an
    /// order in flight — four unresolved position rows with no order held
    /// the 10-25 stop past `stop_timeout_ms`.
    ///
    /// One working sell is not left at once (safety audit #6 MED-2, lead
    /// 2026-10-15): a live account's take-profit touch order (`HUMAN_TP`, its
    /// intent `pm:<lot>:HUMAN_TP:<ns>`, `composition::manage::is_take_profit_intent`)
    /// rests only while management watches its line, and while it works the
    /// lot's broker-side backup stop is reduced by it. The live venue cancels
    /// it at the drain and restates its end in this book as it is, and the
    /// drain holds on it while it works — until the cancel window is over, as
    /// on an unanswered cancel; past it one still working is left, written
    /// down as a protection gap (`drain_left`, safety audit #7 F1). A Shadow
    /// or paper one is left working as any sell.
    ///
    /// The wait for the lot's backup stop to stand again after such an order
    /// ended is the live venue's own flag, not an order of this book:
    /// `backup_restore_waiting` is how many of its symbols the drain still
    /// holds on (`HostService::note_backup_restore_pending`, each within its
    /// grace), counted with the orders (safety audit #7 F1). The runtime's
    /// count never holds one.
    pub fn drain_counts(
        &self,
        cancel_window_over: bool,
        backup_restore_waiting: u32,
    ) -> Result<PendingWork> {
        let over = i64::from(cancel_window_over);
        Ok(self.writer.read(|conn| {
            let (orders, reservations): (u32, u32) = match self.kind {
                ServiceKind::Runtime => (
                    conn.query_row(
                        "SELECT (SELECT count(*) FROM open_orders WHERE state NOT IN ('FILLED','CANCELLED','REJECTED') \
                         AND NOT ((side='SELL' AND state IN ('SUBMITTED','ACK','PARTIAL')) OR (state='PENDING_CANCEL' AND ?1=1))) \
                         + (SELECT count(*) FROM pending_buys)",
                        [over],
                        |r| r.get(0),
                    )?,
                    // A reservation is its intent's (`reservation_id` = `intent_id`):
                    // only the left buy's own claim is not waited on, and a claim
                    // in UNKNOWN or RECOVERY_LOCK always holds — a sibling leg's
                    // recovery is never released by another leg's timeout.
                    conn.query_row(
                        "SELECT count(*) FROM capital_reservations r WHERE r.state NOT IN ('REJECT','COMMITTED','RELEASED','EXPIRED') \
                         AND NOT (?1=1 AND r.state NOT IN ('UNKNOWN','RECOVERY_LOCK') \
                         AND EXISTS (SELECT 1 FROM open_orders o WHERE o.intent_id=r.reservation_id \
                         AND o.side='BUY' AND o.state='PENDING_CANCEL'))",
                        [over],
                        |r| r.get(0),
                    )?,
                ),
                ServiceKind::Execd => {
                    let held: u32 = conn.query_row(
                        "SELECT count(*) FROM orders WHERE state NOT IN ('FILLED','CANCELLED','REJECTED') \
                         AND NOT ((side='SELL' AND state IN ('SUBMITTED','ACK','PARTIAL')) OR (state='PENDING_CANCEL' AND ?1=1))",
                        [over],
                        |r| r.get(0),
                    )?;
                    // A live take-profit touch order still working is not left
                    // inside the cancel window (above): its intent's spelling
                    // is management's own, read by the one predicate that
                    // spells it.
                    let touch = if cancel_window_over {
                        0
                    } else {
                        let mut stmt = conn.prepare(
                            "SELECT intent_id FROM orders WHERE side='SELL' \
                             AND state IN ('SUBMITTED','ACK','PARTIAL') \
                             AND execution_mode IN ('LIMITED_LIVE','PRODUCTION_LIVE')",
                        )?;
                        let intents = stmt
                            .query_map([], |r| r.get::<_, String>(0))?
                            .collect::<std::result::Result<Vec<_>, _>>()?;
                        intents
                            .iter()
                            .filter(|intent| {
                                crate::composition::manage::is_take_profit_intent(intent)
                            })
                            .count()
                    };
                    (
                        held.saturating_add(u32::try_from(touch).unwrap_or(u32::MAX))
                            .saturating_add(backup_restore_waiting),
                        0,
                    )
                }
                ServiceKind::Surface => return Err(invalid("unsupported service")),
            };
            Ok(PendingWork::new(orders, reservations))
        })?)
    }

    /// Execd: the orders a drain leaves working (see [`Self::drain_counts`]),
    /// each with why — `SELL_LEFT_WORKING` or `CANCEL_TIMEOUT_60S`. A live
    /// take-profit touch order still working past the cancel window is the
    /// latter, a protection gap: the drain's cancel of it did not end it, and
    /// its lot's backup stays reduced by it (safety audit #7 F1).
    pub fn drain_left_working(
        &self,
        cancel_window_over: bool,
    ) -> Result<Vec<crate::service::drain_left::LeftOrder>> {
        use crate::service::drain_left::{
            CANCEL_TIMEOUT_60S, LeftOrder, SELL_LEFT_WORKING, note_of, touch_note,
        };
        if self.kind != ServiceKind::Execd {
            return Ok(Vec::new());
        }
        let over = i64::from(cancel_window_over);
        Ok(self.writer.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT order_id, broker_order_id, intent_id, account_id, instrument_id, side, order_kind, \
                 qty_raw, qty_scale, limit_price_raw, price_scale, filled_qty_raw, state, execution_mode FROM orders \
                 WHERE (side='SELL' AND state IN ('SUBMITTED','ACK','PARTIAL')) OR (state='PENDING_CANCEL' AND ?1=1) \
                 ORDER BY order_id",
            )?;
            let rows = stmt
                .query_map([over], |r| {
                    let side: String = r.get(5)?;
                    let state: String = r.get(12)?;
                    let intent: String = r.get(2)?;
                    let mode: String = r.get(13)?;
                    let touch = cancel_window_over
                        && side == "SELL"
                        && state != "PENDING_CANCEL"
                        && matches!(mode.as_str(), "LIMITED_LIVE" | "PRODUCTION_LIVE")
                        && crate::composition::manage::is_take_profit_intent(&intent);
                    let reason = if state == "PENDING_CANCEL" || touch {
                        CANCEL_TIMEOUT_60S
                    } else {
                        SELL_LEFT_WORKING
                    };
                    Ok(LeftOrder {
                        protection_gap: side == "SELL" && (state == "PENDING_CANCEL" || touch),
                        order_id: r.get(0)?,
                        broker_order_id: r.get(1)?,
                        intent_id: intent,
                        account_id: r.get(3)?,
                        instrument_id: r.get(4)?,
                        note: if touch {
                            touch_note()
                        } else {
                            note_of(reason, &side)
                        },
                        side,
                        order_kind: r.get(6)?,
                        qty_raw: r.get(7)?,
                        qty_scale: r.get(8)?,
                        limit_price_raw: r.get(9)?,
                        price_scale: r.get(10)?,
                        filled_qty_raw: r.get(11)?,
                        state,
                        reason: reason.to_owned(),
                    })
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(rows)
        })?)
    }

    /// Execd: whether `order_id` is a row of its book.
    pub fn knows_order(&self, order_id: &str) -> Result<bool> {
        Ok(self.writer.read(|conn| {
            Ok(conn.query_row(
                "SELECT count(*) FROM orders WHERE order_id=?1",
                [order_id],
                |r| r.get::<_, i64>(0),
            )? > 0)
        })?)
    }

    /// Unacknowledged execution frames that carry more than a broker-truth
    /// restatement (`Wire::ExecutionTruth`, `Wire::ExecutionTruthRenewal`): the execution events, requests
    /// and handoffs a peer still has to act on. A frame that cannot be read
    /// back as a wire is counted — an unknown frame is never taken for a
    /// restatement.
    pub fn unacked_beyond_truth(&self) -> Result<u64> {
        let frames: Vec<Vec<u8>> = self.writer.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT frame FROM ipc_outbox WHERE channel IN ('EXECUTION','EXECUTION_LIVE') \
                 AND acked_at_ns IS NULL",
            )?;
            let rows = stmt
                .query_map([], |r| r.get::<_, Vec<u8>>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(rows)
        })?;
        let restatement = |frame: &[u8]| {
            FrameHeader::decode_exact(Channel::Execution, frame).is_ok()
                && frame.get(HEADER_BYTES..).is_some_and(|payload| {
                    matches!(
                        serde_json::from_slice::<Wire>(payload),
                        Ok(Wire::ExecutionTruth { .. }
                            | Wire::ExecutionTruthRenewal { .. }
                            | Wire::BrokerCash { .. })
                    )
                })
        };
        let held = frames.iter().filter(|frame| !restatement(frame)).count();
        Ok(u64::try_from(held).unwrap_or(u64::MAX))
    }

    /// Whether this file holds no state a process has to recover before it
    /// may act on it. For the runtime that includes the runner's rows —
    /// candidates, Families, position states and an issued sequence — because a
    /// runner that did not restore them would decide again what it already decided.
    pub fn empty_domain(&self) -> Result<bool> {
        Ok(self.writer.read(|conn| {
            let sql = match self.kind {
                ServiceKind::Runtime => "SELECT (SELECT count(*) FROM open_positions) + (SELECT count(*) FROM open_orders) + (SELECT count(*) FROM capital_reservations) + (SELECT count(*) FROM pending_buys) + (SELECT count(*) FROM candidate_record) + (SELECT count(*) FROM instrument_family) + (SELECT count(*) FROM position_state) + (SELECT count(*) FROM engine_sequence)",
                ServiceKind::Execd => "SELECT (SELECT count(*) FROM orders) + (SELECT count(*) FROM fills) + (SELECT count(*) FROM execution_reconcile)",
                ServiceKind::Surface => return Err(invalid("unsupported service")),
            };
            Ok(conn.query_row(sql, [], |r| r.get::<_, i64>(0))? == 0)
        })?)
    }

    /// The drain's flush: every domain/IPC effect is already committed, and a
    /// FULL checkpoint moves the WAL into the database file. Whether it
    /// completed: `false` when it stayed busy over [`FLUSH_CHECKPOINT_TRIES`]
    /// tries (each waits the writer's busy timeout) — a reader on an older
    /// snapshot, not damage (FIX-1025, 2026-10-25: execd fenced
    /// `DURABLE_STATE_FAILED` on a busy checkpoint at its drain). Every commit
    /// is already fsynced into the WAL (`Durability::Full`), so the next open
    /// reads it whole; only a failed statement is an error.
    pub fn flush(&mut self) -> Result<bool> {
        self.writer.write_transaction(|_| Ok(()))?;
        for _ in 0..FLUSH_CHECKPOINT_TRIES {
            let complete = self.writer.read(|conn| {
                let (busy, log, done): (i64, i64, i64) =
                    conn.query_row("PRAGMA wal_checkpoint(FULL)", [], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                    })?;
                Ok(busy == 0 && log == done)
            })?;
            if complete {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// How many FULL checkpoints the drain's flush tries before it takes the WAL
/// as the flush ([`DurableExecution::flush`]); each waits the writer's busy
/// timeout (5 s in service), so the drain waits at most 15 s on a reader.
const FLUSH_CHECKPOINT_TRIES: u32 = 3;

fn invalid(reason: &str) -> DomainError {
    DomainError::InvalidField {
        field: "host durable execution".into(),
        reason: reason.into(),
    }
}

/// Allocates the next outbound frame for `body` on a staged copy of the
/// session; the caller commits the frame and then adopts the copy.
///
/// Durable admission is legal before a (re)connect: without an authenticated
/// peer the same checkpoint advances without pretending one is present, and
/// the frame goes out as replay after the next handshake.
fn stage(staged: &mut Session<Execution>, body: &[u8]) -> Result<Frame> {
    if staged.health() == Health::Connected {
        return Ok(staged.send(body)?);
    }
    let seq = staged
        .last_sent_seq()
        .checked_add(1)
        .ok_or(HostError::Contract("sequence exhausted"))?;
    let frame = Frame::new(Channel::Execution, seq, body)?;
    *staged = Session::restore(SessionCheckpoint::new(
        Channel::Execution,
        staged.session_id(),
        seq,
        staged.last_acked_seq(),
        staged.peer_last_acked(),
        staged.last_received_seq(),
    )?)?;
    Ok(frame)
}

fn validate_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_:".contains(&b))
    {
        return Err(HostError::Contract("invalid reconcile request id"));
    }
    Ok(())
}

fn key(id: &str) -> String {
    format!("{SCOPE}:{id}")
}

fn already_recorded(
    conn: &Connection,
    id: &str,
    body: &[u8],
) -> std::result::Result<bool, DomainError> {
    let old: Option<(String, String)> = conn
        .query_row(
            "SELECT scope, request_hash FROM idempotency_keys WHERE idempotency_key=?1",
            [key(id)],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match old {
        Some((scope, hash)) if scope == SCOPE && hash == hex::encode(Sha256::digest(body)) => {
            Ok(true)
        }
        Some(_) => Err(invalid("logical request conflicts with durable receipt")),
        None => Ok(false),
    }
}

/// Deletes at most `limit` restatement receipts (`EXECUTION_TRUTH`, this
/// module's scope) created before `cutoff_ns`, oldest first, through the
/// generation-13/7 range index (`ix_idempotency_truth_retention`); the
/// predicate repeats the index's own so the planner may use it. Returns how
/// many were deleted.
fn prune_truth_receipts(
    tx: &Transaction<'_>,
    cutoff_ns: i64,
    limit: u32,
) -> std::result::Result<usize, DomainError> {
    // The scope is spliced as a literal: a partial index serves only a query
    // whose WHERE names its predicate's terms, and `INDEXED BY` turns a
    // mismatch (or a file without the index) into an error, never a scan.
    Ok(tx.execute(
        &format!(
            "DELETE FROM idempotency_keys WHERE rowid IN (\
               SELECT rowid FROM idempotency_keys INDEXED BY ix_idempotency_truth_retention \
               WHERE outcome = 'EXECUTION_TRUTH' AND scope = '{SCOPE}' \
                 AND created_at_ns < ?1 \
               ORDER BY created_at_ns LIMIT ?2)"
        ),
        params![cutoff_ns, limit],
    )?)
}

/// Deletes at most `limit` of the order chain's receipts created before
/// `cutoff_ns` (FIX-1025 B9): an intent's (`intent:<id>`), an execution
/// event's (`event:<id>`) and a cancel attempt's (`cancel:<id>:<n>`) — each
/// only once its order is terminal in this file (`FILLED`, `CANCELLED`,
/// `REJECTED`), so a working order's cancel and its markers, and anything of
/// an order this file does not hold as terminal, stay. Read through the
/// receipt key's own index (a key range per class); an event receipt is tied
/// to its order through `execution_events`. Returns how many were deleted.
fn prune_chain_receipts(
    tx: &Transaction<'_>,
    cutoff_ns: i64,
    limit: u32,
) -> std::result::Result<usize, DomainError> {
    const TERMINAL: &str =
        "json_extract(i.record_json,'$.state') IN ('FILLED','CANCELLED','REJECTED')";
    let mut deleted = 0_usize;
    for (class, order_of) in [
        // The intent id is the rest of the key.
        ("intent", "substr(k.idempotency_key, ?4)"),
        // A cancel's key ends in `:<attempt>`.
        (
            "cancel",
            "rtrim(rtrim(substr(k.idempotency_key, ?4), '0123456789'), ':')",
        ),
    ] {
        let left = limit.saturating_sub(u32::try_from(deleted).unwrap_or(u32::MAX));
        if left == 0 {
            return Ok(deleted);
        }
        let (low, high, start) = chain_key_range(class);
        deleted += tx.execute(
            &format!(
                "DELETE FROM idempotency_keys WHERE rowid IN (\
                   SELECT k.rowid FROM idempotency_keys k \
                   JOIN execution_intents i ON i.intent_id = {order_of} \
                   WHERE k.idempotency_key >= ?1 AND k.idempotency_key < ?2 \
                     AND k.created_at_ns < ?3 AND {TERMINAL} \
                   LIMIT ?5)"
            ),
            params![low, high, cutoff_ns, start, left],
        )?;
    }
    let left = limit.saturating_sub(u32::try_from(deleted).unwrap_or(u32::MAX));
    if left == 0 {
        return Ok(deleted);
    }
    let (low, high, start) = chain_key_range("event");
    deleted += tx.execute(
        &format!(
            "DELETE FROM idempotency_keys WHERE rowid IN (\
               SELECT k.rowid FROM idempotency_keys k \
               JOIN execution_events e ON e.event_id = substr(k.idempotency_key, ?4) \
               JOIN execution_intents i ON i.intent_id = e.intent_id \
               WHERE k.idempotency_key >= ?1 AND k.idempotency_key < ?2 \
                 AND k.created_at_ns < ?3 AND {TERMINAL} \
               LIMIT ?5)"
        ),
        params![low, high, cutoff_ns, start, left],
    )?;
    Ok(deleted)
}

/// The receipt keys of one chain class, `<scope>:<class>:…`: the half-open
/// key range and the 1-based position where the class's own id starts.
fn chain_key_range(class: &str) -> (String, String, i64) {
    let low = key(&format!("{class}:"));
    // ';' is the byte after ':'.
    let high = key(&format!("{class};"));
    let start = i64::try_from(low.len()).unwrap_or(i64::MAX) + 1;
    (low, high, start)
}

fn record(
    tx: &Transaction<'_>,
    id: &str,
    body: &[u8],
    now: i64,
) -> std::result::Result<(), DomainError> {
    if !already_recorded(tx, id, body)? {
        let wire: Wire = serde_json::from_slice(body).map_err(crate::human::invalid)?;
        let outcome = match wire {
            Wire::Reconcile { .. }
            | Wire::HumanHandoff {
                handoff: stock_runtime::human::HumanHandoff::Reconcile { .. },
            } => "RECONCILE_REQUESTED",
            Wire::HumanHandoff {
                handoff:
                    stock_runtime::human::HumanHandoff::Protect {
                        account,
                        position,
                        quantity,
                        expires_at_ns,
                        ..
                    },
            } => {
                if account != position.account
                    || quantity.raw() <= 0
                    || quantity.scale() != position.quantity.scale()
                    || quantity.raw() > position.quantity.raw()
                {
                    return Err(invalid("invalid controlled protective handoff"));
                }
                if now > expires_at_ns {
                    "HUMAN_PROTECTION_EXPIRED"
                } else {
                    "HUMAN_PROTECTION_DRY_HANDOFF"
                }
            }
            // A person's order (§9-3): the runner places it through the tick commit and this
            // execd's preflight; the request itself is kept as evidence, as a protective one.
            Wire::HumanHandoff {
                handoff:
                    stock_runtime::human::HumanHandoff::Entry { expires_at_ns, .. }
                    | stock_runtime::human::HumanHandoff::Add { expires_at_ns, .. }
                    | stock_runtime::human::HumanHandoff::Cancel { expires_at_ns, .. }
                    | stock_runtime::human::HumanHandoff::Modify { expires_at_ns, .. }
                    | stock_runtime::human::HumanHandoff::StopRaise { expires_at_ns, .. }
                    | stock_runtime::human::HumanHandoff::TpLine { expires_at_ns, .. }
                    | stock_runtime::human::HumanHandoff::LotLines { expires_at_ns, .. },
            } => {
                if now > expires_at_ns {
                    "HUMAN_ORDER_EXPIRED"
                } else {
                    "HUMAN_ORDER_DRY_HANDOFF"
                }
            }
            // Execution chain messages carry their semantic receipt in the chain
            // tables (`consume_wire`); the idempotency row only names the class.
            Wire::Intent { .. } => "EXECUTION_INTENT",
            Wire::ExecutionUpdate { .. } => "EXECUTION_EVENT",
            // A renewal is a restatement too: the same receipt class, and so
            // the same bounded retention.
            // A broker cash statement restates broker truth too.
            Wire::ExecutionTruth { .. }
            | Wire::ExecutionTruthRenewal { .. }
            | Wire::BrokerCash { .. } => "EXECUTION_TRUTH",
            // Open until execd settles it with what answered it
            // (`chain::settle_cancel`); the runtime's copy only proves it was sent.
            Wire::Cancel { .. } => "CANCEL_REQUESTED",
            _ => return Err(invalid("unsupported durable operation")),
        };
        // A durable request is not a successful broker read/reconcile. No
        // settled timestamp is invented; the health surface exposes the queue.
        tx.execute("INSERT INTO idempotency_keys (idempotency_key,scope,request_hash,outcome,created_at_ns) VALUES (?1,?2,?3,?4,?5)",
            params![key(id), SCOPE, hex::encode(Sha256::digest(body)), outcome, now])?;
    }
    Ok(())
}
